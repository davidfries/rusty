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
use crate::gpu::GpuSurface;
use crate::hooks::{Cx, HookStore};
use crate::layout::{LayoutTree, compute_layout};
use crate::renderer::{InteractionState, Renderer, SkiaSoftwareRenderer};
use crate::vdom::VNode;

/// Platform backend abstraction.
///
/// [`DesktopPlatform`] implements desktop windowing via `winit` + `softbuffer`.
/// Future mobile (`iOS`/`Android`) backends can implement this trait with native surface hooks.
pub trait Platform {
    fn run(self) -> Result<()>;
}

/// Custom event sent from any thread (including Tokio async tasks) to wake the UI event loop.
#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    Redraw,
}

/// Desktop windowing and event-dispatch backend powered by `winit` 0.30 and `softbuffer` 0.4.
pub struct DesktopPlatform<F> {
    config: AppConfig,
    root: F,
    store: HookStore,
    window: Option<Arc<Window>>,
    surface: Option<SoftSurface<Arc<Window>, Arc<Window>>>,
    renderer: SkiaSoftwareRenderer,
    tree: Option<LayoutTree>,
    interaction: InteractionState,
    cursor_logical: (f32, f32),
    scale_factor: f32,
    last_frame: Instant,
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
            surface: None,
            renderer,
            tree: None,
            interaction: InteractionState::default(),
            cursor_logical: (0.0, 0.0),
            scale_factor: 1.0,
            last_frame: Instant::now(),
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

    fn tick_animation(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;
        self.store.advance_time(dt);
        self.interaction.elapsed_time = self.store.elapsed_time();
        if let Some(ref window) = self.window {
            window.request_redraw();
        }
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
    }

    fn paint_and_present(&mut self) {
        self.interaction.elapsed_time = self.store.elapsed_time();
        if self.tree.is_none() || self.store.is_dirty() {
            self.rebuild_layout();
        }
        let Some(ref tree) = self.tree else {
            return;
        };
        self.renderer.render_frame(tree, &self.interaction);

        let w = self.renderer.width();
        let h = self.renderer.height();
        if let (Some(surface), Some(nw), Some(nh)) = (
            self.surface.as_mut(),
            NonZeroU32::new(w),
            NonZeroU32::new(h),
        ) && surface.resize(nw, nh).is_ok()
            && let Ok(mut buffer) = surface.buffer_mut()
        {
            let xrgb = self.renderer.pixels_xrgb_u32();
            let copy_len = buffer.len().min(xrgb.len());
            buffer[..copy_len].copy_from_slice(&xrgb[..copy_len]);
            let _ = buffer.present();
        }

        if self.store.is_dirty()
            && let Some(ref window) = self.window
        {
            window.request_redraw();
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
            if let Some(ref window) = self.window {
                window.request_redraw();
            }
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
                if changed && let Some(ref window) = self.window {
                    window.request_redraw();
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

        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if (focus_changed || self.store.is_dirty())
            && let Some(ref window) = self.window
        {
            window.request_redraw();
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
                if let Some(ref window) = self.window {
                    window.request_redraw();
                }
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
                if let Some(ref window) = self.window {
                    window.request_redraw();
                }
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
                if let Some(ref window) = self.window {
                    window.request_redraw();
                }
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
                    if let Some(ref window) = self.window {
                        window.request_redraw();
                    }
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
        self.renderer.resize(phys.width.max(1), phys.height.max(1));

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

        self.surface = Some(surface);
        self.window = Some(window.clone());
        self.store.mark_dirty();
        window.request_redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Redraw => {
                if let Some(ref window) = self.window {
                    window.request_redraw();
                }
            }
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
                self.renderer.resize(size.width.max(1), size.height.max(1));
                self.store.mark_dirty();
                if let Some(ref window) = self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor as f32;
                self.renderer.set_scale_factor(self.scale_factor);
                if let Some(ref window) = self.window {
                    let phys = window.inner_size();
                    self.renderer.resize(phys.width.max(1), phys.height.max(1));
                    self.store.mark_dirty();
                    window.request_redraw();
                }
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
                    if let Some(ref window) = self.window {
                        window.request_redraw();
                    }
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
                        if let Some(ref window) = self.window {
                            window.request_redraw();
                        }
                    }
                } else if let Some(ref tree) = self.tree {
                    let max_scroll = tree.max_scroll_y();
                    let next = (self.interaction.scroll_y + dy).clamp(0.0, max_scroll);
                    if (next - self.interaction.scroll_y).abs() > 0.1 {
                        self.interaction.scroll_y = next;
                        if let Some(ref window) = self.window {
                            window.request_redraw();
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput { ref event, .. } => {
                self.handle_keyboard(event);
            }
            WindowEvent::RedrawRequested => {
                self.paint_and_present();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.is_animated() {
            let frame_interval = Duration::from_millis(16);
            let now = Instant::now();
            let target = self.last_frame + frame_interval;
            if now >= target {
                self.tick_animation();
                event_loop
                    .set_control_flow(ControlFlow::WaitUntil(Instant::now() + frame_interval));
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(target));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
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
