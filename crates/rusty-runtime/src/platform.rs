use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rusty_style::Cursor;
use softbuffer::{Context as SoftContext, Surface as SoftSurface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::AppConfig;
use crate::gpu::{GpuSurface, GpuWindowPresenter};
use crate::hooks::{Cx, HookStore};
use crate::layout::{LayoutTree, compute_layout};
use crate::renderer::{GpuViewportLayer, InteractionState, Renderer, SkiaSoftwareRenderer};
use crate::vdom::VNode;

/// Platform backend abstraction.
///
/// [`DesktopPlatform`] implements desktop windowing via `winit` with native
/// hardware-accelerated `wgpu::Surface` presentation (Metal / Vulkan / DX12 / GL)
/// and automatic `softbuffer` CPU fallback.
/// Future mobile (`iOS`/`Android`) backends can implement this trait with native surface hooks.
pub trait Platform {
    fn run(self) -> Result<()>;
}

/// Custom event sent from any thread (including Tokio async tasks) to wake the UI event loop.
#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    Redraw,
}

enum DesktopBackend {
    Wgpu(Box<GpuWindowPresenter>),
    Softbuffer {
        surface: SoftSurface<Arc<Window>, Arc<Window>>,
        last_size: (u32, u32),
    },
}

/// Softbuffer does not block on vsync, so its animation loop is paced at 60 Hz
/// with a drift-free deadline schedule.
const SOFTBUFFER_FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);

/// Desktop windowing and event-dispatch backend powered by `winit` 0.30,
/// native `wgpu::Surface` presentation, and `softbuffer` 0.4 fallback.
pub struct DesktopPlatform<F> {
    config: AppConfig,
    root: F,
    store: HookStore,
    window: Option<Arc<Window>>,
    backend: Option<DesktopBackend>,
    renderer: SkiaSoftwareRenderer,
    tree: Option<LayoutTree>,
    ui_dirty: bool,
    gpu_viewports: Vec<GpuViewportLayer>,
    interaction: InteractionState,
    cursor_logical: (f32, f32),
    scale_factor: f32,
    last_frame: Instant,
    softbuffer_next_tick: Instant,
    redraw_pending: bool,
    occluded: bool,
    minimized: bool,
    dragging_orbit: bool,
    last_drag_pos: (f32, f32),
    uncontrolled_values: HashMap<String, String>,
    event_loop: Option<EventLoop<UserEvent>>,
    proxy: Option<EventLoopProxy<UserEvent>>,
    fatal_error: Option<anyhow::Error>,
}

impl<F> DesktopPlatform<F>
where
    F: Fn(&mut Cx) -> VNode + Send + Sync + 'static,
{
    pub fn new(config: AppConfig, root: F) -> Result<Self> {
        let store = HookStore::new(config.stylesheet.clone());
        let event_loop = EventLoop::<UserEvent>::with_user_event()
            .build()
            .context("failed to create winit event loop")?;
        let proxy = event_loop.create_proxy();
        let wake_proxy = proxy.clone();
        store.set_wakeup(move || {
            let _ = wake_proxy.send_event(UserEvent::Redraw);
        });

        let renderer = SkiaSoftwareRenderer::new(config.width.max(1), config.height.max(1));

        Ok(Self {
            config,
            root,
            store,
            window: None,
            backend: None,
            renderer,
            tree: None,
            ui_dirty: true,
            gpu_viewports: Vec::new(),
            interaction: InteractionState::default(),
            cursor_logical: (0.0, 0.0),
            scale_factor: 1.0,
            last_frame: Instant::now(),
            softbuffer_next_tick: Instant::now() + SOFTBUFFER_FRAME_INTERVAL,
            redraw_pending: false,
            occluded: false,
            minimized: false,
            dragging_orbit: false,
            last_drag_pos: (0.0, 0.0),
            uncontrolled_values: HashMap::new(),
            event_loop: Some(event_loop),
            proxy: Some(proxy),
            fatal_error: None,
        })
    }

    fn is_animated(&self) -> bool {
        self.tree.as_ref().is_some_and(LayoutTree::has_gpu_surface)
            || self.store.has_frame_callbacks()
    }

    fn is_wgpu(&self) -> bool {
        matches!(self.backend, Some(DesktopBackend::Wgpu(_)))
    }

    fn is_suspended(&self) -> bool {
        self.occluded || self.minimized
    }

    fn should_animate(&self) -> bool {
        self.is_animated() && !self.is_suspended()
    }

    fn request_redraw(&mut self) {
        if self.redraw_pending || self.is_suspended() {
            return;
        }
        if let Some(ref window) = self.window {
            self.redraw_pending = true;
            window.request_redraw();
        }
    }

    /// Force a redraw even if one was pending before suspension (the window may
    /// have dropped it while occluded/minimized).
    fn force_redraw(&mut self) {
        if let Some(ref window) = self.window {
            self.redraw_pending = true;
            window.request_redraw();
        }
    }

    fn reset_frame_clock(&mut self) {
        let now = Instant::now();
        self.last_frame = now;
        self.softbuffer_next_tick = now + SOFTBUFFER_FRAME_INTERVAL;
    }

    fn resume_after_suspend(&mut self) {
        self.reset_frame_clock();
        self.ui_dirty = true;
        self.force_redraw();
    }

    /// Advance the animation clock by real elapsed wall time, clamped so that a
    /// long stall or suspend/resume does not jump the animation.
    fn advance_animation_clock(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;
        self.store.advance_time(dt);
        self.interaction.elapsed_time = self.store.elapsed_time();
    }

    fn is_over_orbit_canvas(&self, x: f32, y: f32) -> bool {
        let Some(ref tree) = self.tree else {
            return false;
        };
        let mut cur = tree.hit_test(x, y, self.interaction.scroll_y);
        while let Some(id) = cur {
            let node = &tree.nodes[id];
            if let Some(GpuSurface::Scene3D(ref scene)) = node.gpu_surface {
                return scene.orbit_controls;
            }
            cur = node.parent;
        }
        false
    }

    fn rebuild_layout(&mut self) {
        let logical_w = (self.renderer.width() as f32 / self.scale_factor).max(1.0);
        let logical_h = (self.renderer.height() as f32 / self.scale_factor).max(1.0);

        self.store.take_dirty();
        let vnode = self.store.render_and_flush(&self.root);
        let tree = compute_layout(&vnode, logical_w, logical_h, self.renderer.font_engine());
        self.interaction.scroll_y = self.interaction.scroll_y.clamp(0.0, tree.max_scroll_y());
        self.interaction.elapsed_time = self.store.elapsed_time();
        self.tree = Some(tree);
        self.ui_dirty = true;
    }

    fn paint_and_present(&mut self) {
        self.interaction.elapsed_time = self.store.elapsed_time();
        if self.tree.is_none() || self.store.is_dirty() {
            self.rebuild_layout();
        }
        let Some(ref tree) = self.tree else {
            return;
        };

        let w = self.renderer.width();
        let h = self.renderer.height();
        match self.backend.as_mut() {
            Some(DesktopBackend::Wgpu(presenter)) => {
                let ui_upload = if self.ui_dirty {
                    self.gpu_viewports = self.renderer.render_ui_layer(tree, &self.interaction);
                    self.ui_dirty = false;
                    Some(self.renderer.pixels_rgba())
                } else {
                    None
                };
                if let Err(err) = presenter.present_frame(
                    tree.background_color,
                    ui_upload,
                    w,
                    h,
                    self.scale_factor,
                    &self.gpu_viewports,
                    tree,
                    &self.interaction,
                ) {
                    eprintln!("[rusty-gpu] present_frame error: {err}");
                }
            }
            Some(DesktopBackend::Softbuffer { surface, last_size }) => {
                self.renderer.render_frame(tree, &self.interaction);
                self.ui_dirty = false;
                if let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) {
                    let resized_ok = if *last_size != (w, h) {
                        if surface.resize(nw, nh).is_ok() {
                            *last_size = (w, h);
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    };
                    if resized_ok && let Ok(mut buffer) = surface.buffer_mut() {
                        let xrgb = self.renderer.pixels_xrgb_u32();
                        let copy_len = buffer.len().min(xrgb.len());
                        buffer[..copy_len].copy_from_slice(&xrgb[..copy_len]);
                        let _ = buffer.present();
                    }
                }
            }
            None => {}
        }

        if self.is_wgpu() && !self.is_suspended() {
            // Vsync-paced loop: one clock advance and one redraw request per
            // presented frame. The surface's FIFO/AutoVsync present blocks until
            // the next vblank, so this adapts to 60/120 Hz displays.
            self.advance_animation_clock();
            if self.should_animate() {
                self.request_redraw();
                return;
            }
        }
        if self.store.is_dirty() {
            self.request_redraw();
        }
    }

    fn update_hover(&mut self) {
        let Some(ref tree) = self.tree else {
            return;
        };
        let (x, y) = self.cursor_logical;
        let hit = tree.hit_test(x, y, self.interaction.scroll_y);
        let cursor = hit
            .and_then(|id| tree.nodes.get(id))
            .map(|n| {
                if n.disabled {
                    Cursor::NotAllowed
                } else {
                    n.inherited.cursor
                }
            })
            .unwrap_or(Cursor::Default);

        if let Some(ref window) = self.window {
            let icon = match cursor {
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::NotAllowed => CursorIcon::NotAllowed,
                Cursor::Default => CursorIcon::Default,
            };
            window.set_cursor(icon);
        }

        if self.interaction.hovered_node != hit {
            self.interaction.hovered_node = hit;
            self.ui_dirty = true;
            self.request_redraw();
        }
    }

    fn handle_click(&mut self) {
        let (x, y) = self.cursor_logical;
        let (on_click, on_submit, next_focus) = {
            let Some(ref tree) = self.tree else {
                return;
            };
            let hit = tree.hit_test(x, y, self.interaction.scroll_y);
            let interactive = hit.and_then(|id| tree.find_interactive_ancestor(id));
            let Some(id) = interactive else {
                let changed = self.interaction.focused_key.take().is_some();
                if changed {
                    self.ui_dirty = true;
                    self.request_redraw();
                }
                return;
            };
            let node = &tree.nodes[id];
            if node.disabled {
                return;
            }
            let focus = node.is_input().then(|| node.focus_key.clone());
            let click_cb = node.on_click.clone();
            let submit_cb = if tree.should_submit_form(id) {
                tree.find_enclosing_form(id)
                    .and_then(|fid| tree.nodes[fid].on_submit.clone())
            } else {
                None
            };
            (click_cb, submit_cb, focus)
        };

        let focus_changed = self.interaction.focused_key != next_focus;
        self.interaction.focused_key = next_focus;
        if focus_changed {
            self.ui_dirty = true;
        }

        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if focus_changed || self.store.is_dirty() {
            self.request_redraw();
        }
    }

    fn handle_keyboard(&mut self, event: &winit::event::KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }

        let focused_key = self.interaction.focused_key.clone();
        let (key_down_cb, on_change_cb, current_val, on_submit_cb, is_input, is_textarea) = {
            let Some(ref tree) = self.tree else {
                return;
            };
            let Some(ref fk) = focused_key else {
                return;
            };
            let Some(node) = tree.nodes.iter().find(|n| !n.hidden && &n.focus_key == fk) else {
                return;
            };
            if node.disabled {
                return;
            }
            let val = node
                .input_value
                .clone()
                .or_else(|| self.uncontrolled_values.get(fk).cloned())
                .unwrap_or_default();
            let submit = tree
                .find_enclosing_form(node.id)
                .and_then(|fid| tree.nodes[fid].on_submit.clone());
            (
                node.on_key_down.clone(),
                node.on_change.clone(),
                val,
                submit,
                node.is_input(),
                node.tag() == Some("textarea"),
            )
        };

        let key_name = match &event.logical_key {
            Key::Named(NamedKey::Enter) => "Enter".to_string(),
            Key::Named(NamedKey::Backspace) => "Backspace".to_string(),
            Key::Named(NamedKey::Escape) => "Escape".to_string(),
            Key::Named(NamedKey::Tab) => "Tab".to_string(),
            Key::Named(NamedKey::Space) => " ".to_string(),
            Key::Character(s) => s.to_string(),
            other => format!("{other:?}"),
        };

        if let Some(cb) = key_down_cb {
            cb(key_name);
        }

        if !is_input {
            return;
        }

        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.interaction.focused_key = None;
                self.ui_dirty = true;
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter) => {
                if is_textarea {
                    let mut next = current_val;
                    next.push('\n');
                    if let Some(ref fk) = focused_key {
                        self.uncontrolled_values.insert(fk.clone(), next.clone());
                    }
                    if let Some(cb) = on_change_cb {
                        cb(next);
                    }
                } else if let Some(cb) = on_submit_cb {
                    cb();
                }
                self.ui_dirty = true;
                self.request_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                let mut next = current_val;
                next.pop();
                if let Some(ref fk) = focused_key {
                    self.uncontrolled_values.insert(fk.clone(), next.clone());
                }
                if let Some(cb) = on_change_cb {
                    cb(next);
                }
                self.ui_dirty = true;
                self.request_redraw();
            }
            _ => {
                let inserted: String = if let Some(ref txt) = event.text {
                    txt.chars().filter(|c| !c.is_control()).collect()
                } else if matches!(event.logical_key, Key::Named(NamedKey::Space)) {
                    " ".to_string()
                } else {
                    String::new()
                };
                if !inserted.is_empty() {
                    let mut next = current_val;
                    next.push_str(&inserted);
                    if let Some(ref fk) = focused_key {
                        self.uncontrolled_values.insert(fk.clone(), next.clone());
                    }
                    if let Some(cb) = on_change_cb {
                        cb(next);
                    }
                    self.ui_dirty = true;
                    self.request_redraw();
                }
            }
        }
    }
}

impl<F> ApplicationHandler<UserEvent> for DesktopPlatform<F>
where
    F: Fn(&mut Cx) -> VNode + Send + Sync + 'static,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(self.config.width, self.config.height));

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                self.fatal_error =
                    Some(anyhow::Error::from(err).context("failed to create window"));
                event_loop.exit();
                return;
            }
        };

        self.scale_factor = window.scale_factor() as f32;
        self.renderer.set_scale_factor(self.scale_factor);
        let phys = window.inner_size();
        let phys_w = phys.width.max(1);
        let phys_h = phys.height.max(1);
        self.renderer.resize(phys_w, phys_h);

        match GpuWindowPresenter::new(window.clone(), phys_w, phys_h) {
            Ok(presenter) => {
                let info = presenter.adapter_info();
                eprintln!(
                    "[rusty-gpu] {} ({}, {}, hw_accel={}, native wgpu::Surface)",
                    info.name, info.backend, info.device_type, info.hardware_accelerated
                );
                self.backend = Some(DesktopBackend::Wgpu(Box::new(presenter)));
            }
            Err(reason) => {
                eprintln!(
                    "[rusty-gpu] native wgpu::Surface unavailable ({reason}); falling back to softbuffer"
                );
                let context = match SoftContext::new(window.clone()) {
                    Ok(c) => c,
                    Err(err) => {
                        self.fatal_error = Some(anyhow::anyhow!(
                            "failed to initialize softbuffer context: {err}"
                        ));
                        event_loop.exit();
                        return;
                    }
                };
                let surface = match SoftSurface::new(&context, window.clone()) {
                    Ok(s) => s,
                    Err(err) => {
                        self.fatal_error = Some(anyhow::anyhow!(
                            "failed to initialize softbuffer surface: {err}"
                        ));
                        event_loop.exit();
                        return;
                    }
                };
                self.backend = Some(DesktopBackend::Softbuffer {
                    surface,
                    last_size: (0, 0),
                });
            }
        }

        self.window = Some(window.clone());
        self.ui_dirty = true;
        self.store.mark_dirty();
        self.reset_frame_clock();
        self.redraw_pending = false;
        self.request_redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Redraw => self.request_redraw(),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                let was_suspended = self.is_suspended();
                self.minimized = size.width == 0 || size.height == 0;
                let w = size.width.max(1);
                let h = size.height.max(1);
                self.renderer.resize(w, h);
                if let Some(DesktopBackend::Wgpu(presenter)) = self.backend.as_mut() {
                    presenter.resize(w, h);
                }
                self.ui_dirty = true;
                self.store.mark_dirty();
                if was_suspended && !self.is_suspended() {
                    self.resume_after_suspend();
                } else {
                    self.request_redraw();
                }
            }
            WindowEvent::Occluded(occluded) => {
                if self.occluded != occluded {
                    self.occluded = occluded;
                    if occluded {
                        self.dragging_orbit = false;
                    } else if !self.is_suspended() {
                        self.resume_after_suspend();
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor as f32;
                self.renderer.set_scale_factor(self.scale_factor);
                if let Some(ref window) = self.window {
                    let phys = window.inner_size();
                    let w = phys.width.max(1);
                    let h = phys.height.max(1);
                    self.renderer.resize(w, h);
                    if let Some(DesktopBackend::Wgpu(presenter)) = self.backend.as_mut() {
                        presenter.resize(w, h);
                    }
                    self.ui_dirty = true;
                    self.store.mark_dirty();
                }
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_logical = (
                    position.x as f32 / self.scale_factor,
                    position.y as f32 / self.scale_factor,
                );
                self.interaction.mouse_pos = self.cursor_logical;
                if self.dragging_orbit {
                    let dx = self.cursor_logical.0 - self.last_drag_pos.0;
                    let dy = self.cursor_logical.1 - self.last_drag_pos.1;
                    self.last_drag_pos = self.cursor_logical;
                    self.interaction.orbit_yaw -= dx * 0.008;
                    self.interaction.orbit_pitch =
                        (self.interaction.orbit_pitch + dy * 0.008).clamp(-1.45, 1.45);
                    self.request_redraw();
                }
                self.update_hover();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.is_over_orbit_canvas(self.cursor_logical.0, self.cursor_logical.1) {
                    self.dragging_orbit = true;
                    self.last_drag_pos = self.cursor_logical;
                }
                self.handle_click();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.dragging_orbit = false;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
                    MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32) / self.scale_factor,
                };
                if self.is_over_orbit_canvas(self.cursor_logical.0, self.cursor_logical.1) {
                    let next_zoom =
                        (self.interaction.orbit_zoom * (1.0 + dy * 0.002)).clamp(0.2, 5.0);
                    if (next_zoom - self.interaction.orbit_zoom).abs() > 0.0005 {
                        self.interaction.orbit_zoom = next_zoom;
                        self.request_redraw();
                    }
                } else if let Some(ref tree) = self.tree {
                    let max_scroll = tree.max_scroll_y();
                    let next = (self.interaction.scroll_y + dy).clamp(0.0, max_scroll);
                    if (next - self.interaction.scroll_y).abs() > 0.1 {
                        self.interaction.scroll_y = next;
                        self.ui_dirty = true;
                        self.request_redraw();
                    }
                }
            }
            WindowEvent::KeyboardInput { ref event, .. } => {
                self.handle_keyboard(event);
            }
            WindowEvent::RedrawRequested => {
                self.redraw_pending = false;
                self.paint_and_present();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.should_animate() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if self.is_wgpu() {
            // wgpu surface presentation blocks on vsync (FIFO/AutoVsync). Poll
            // and schedule the next redraw immediately after each presented
            // frame so time advances exactly one vblank per frame.
            event_loop.set_control_flow(ControlFlow::Poll);
            if !self.redraw_pending {
                self.request_redraw();
            }
        } else {
            // Softbuffer present does not block on vsync, so pace it at 60 Hz
            // from absolute deadlines to avoid drift.
            let now = Instant::now();
            if now >= self.softbuffer_next_tick {
                self.advance_animation_clock();
                self.request_redraw();
                let behind = now.saturating_duration_since(self.softbuffer_next_tick);
                let steps = behind
                    .as_nanos()
                    .checked_div(SOFTBUFFER_FRAME_INTERVAL.as_nanos())
                    .unwrap_or(0)
                    .saturating_add(1)
                    .min(u32::MAX as u128) as u32;
                self.softbuffer_next_tick += SOFTBUFFER_FRAME_INTERVAL * steps;
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.softbuffer_next_tick));
        }
    }
}

impl<F> Platform for DesktopPlatform<F>
where
    F: Fn(&mut Cx) -> VNode + Send + Sync + 'static,
{
    fn run(mut self) -> Result<()> {
        let event_loop = self
            .event_loop
            .take()
            .context("desktop event loop already consumed")?;
        let _keep_proxy = self.proxy.take();
        event_loop
            .run_app(&mut self)
            .context("winit event loop exited with error")?;
        if let Some(err) = self.fatal_error {
            return Err(err);
        }
        Ok(())
    }
}
