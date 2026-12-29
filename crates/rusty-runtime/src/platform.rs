use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rusty_style::{Cursor, Overflow};
use softbuffer::{Context as SoftContext, Surface as SoftSurface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::AppConfig;
use crate::gpu::{GpuSurface, GpuWindowPresenter, OrbitState};
use crate::hooks::{Cx, HookStore};
use crate::layout::{ComputedNode, LayoutTree, compute_layout_with_state, is_bool_attr_open};
use crate::renderer::{
    GpuViewportLayer, InteractionState, Renderer, SELECT_OPTION_ROW_HEIGHT, SkiaSoftwareRenderer,
    active_selection_range, char_to_byte_idx, collect_select_options, effective_checked,
    format_range_value, hit_test_input_caret, is_checkbox_node, is_radio_node, is_range_node,
    move_textarea_caret_vertical, node_screen_origin, parse_range_params, select_dropdown_rect,
    update_input_scroll_for_caret,
};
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
const MAX_RENDER_SETTLE_PASSES: usize = 16;
const MAX_CONSECUTIVE_PRESENT_ERRORS: u32 = 5;
const DOUBLE_CLICK_MAX_INTERVAL: Duration = Duration::from_millis(400);
const DOUBLE_CLICK_MAX_DISTANCE: f32 = 5.0;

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
    modifiers: ModifiersState,
    last_frame: Instant,
    softbuffer_next_tick: Instant,
    redraw_pending: bool,
    occluded: bool,
    minimized: bool,
    dragging_orbit: bool,
    active_orbit_node: Option<usize>,
    orbit_drag_moved: bool,
    drag_start_pos: (f32, f32),
    last_drag_pos: (f32, f32),
    uncontrolled_values: HashMap<String, String>,
    uncontrolled_checked: HashMap<String, bool>,
    cursor_positions: HashMap<String, usize>,
    clipboard: String,
    last_click_time: Option<Instant>,
    last_click_pos: (f32, f32),
    consecutive_present_errors: u32,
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
            modifiers: ModifiersState::empty(),
            last_frame: Instant::now(),
            softbuffer_next_tick: Instant::now() + SOFTBUFFER_FRAME_INTERVAL,
            redraw_pending: false,
            occluded: false,
            minimized: false,
            dragging_orbit: false,
            active_orbit_node: None,
            orbit_drag_moved: false,
            drag_start_pos: (0.0, 0.0),
            last_drag_pos: (0.0, 0.0),
            uncontrolled_values: HashMap::new(),
            uncontrolled_checked: HashMap::new(),
            cursor_positions: HashMap::new(),
            clipboard: String::new(),
            last_click_time: None,
            last_click_pos: (0.0, 0.0),
            consecutive_present_errors: 0,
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
        self.is_animated()
            && !self.is_suspended()
            && self.consecutive_present_errors < MAX_CONSECUTIVE_PRESENT_ERRORS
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

    fn orbit_canvas_at(&self, x: f32, y: f32) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let mut cur = tree.hit_test(x, y, self.interaction.scroll_y);
        while let Some(id) = cur {
            let node = &tree.nodes[id];
            if let Some(GpuSurface::Scene3D(ref scene)) = node.gpu_surface {
                return scene.orbit_controls.then_some(id);
            }
            cur = node.parent;
        }
        None
    }

    fn rebuild_layout(&mut self) {
        let logical_w = (self.renderer.width() as f32 / self.scale_factor).max(1.0);
        let logical_h = (self.renderer.height() as f32 / self.scale_factor).max(1.0);

        let mut vnode = VNode::Empty;
        for _ in 0..MAX_RENDER_SETTLE_PASSES {
            self.store.take_dirty();
            vnode = self.store.render_and_flush(&self.root);
            if !self.store.is_dirty() {
                break;
            }
        }
        let tree = compute_layout_with_state(
            &vnode,
            logical_w,
            logical_h,
            self.renderer.font_engine(),
            Some(self.store.stylesheet()),
            &self.interaction.node_scrolls,
            &self.interaction.details_open,
        );

        self.uncontrolled_values.retain(|fk, _| {
            tree.nodes.iter().any(|n| {
                (n.is_input() || n.tag() == Some("select"))
                    && n.input_value.is_none()
                    && &n.focus_key == fk
            })
        });
        self.uncontrolled_checked.retain(|fk, _| {
            tree.nodes
                .iter()
                .any(|n| n.is_input() && n.checked.is_none() && &n.focus_key == fk)
        });
        self.interaction
            .node_scrolls
            .retain(|fk, _| tree.nodes.iter().any(|n| &n.focus_key == fk));
        self.interaction.input_scroll_x.retain(|fk, _| {
            tree.nodes
                .iter()
                .any(|n| n.is_input() && &n.focus_key == fk)
        });
        self.interaction.input_scroll_y.retain(|fk, _| {
            tree.nodes
                .iter()
                .any(|n| n.is_input() && &n.focus_key == fk)
        });
        self.interaction
            .details_open
            .retain(|fk, _| tree.nodes.iter().any(|n| &n.focus_key == fk));
        self.renderer
            .set_uncontrolled(&self.uncontrolled_values, &self.uncontrolled_checked);
        self.cursor_positions.retain(|fk, pos| {
            let Some(node) = tree
                .nodes
                .iter()
                .find(|n| n.is_input() && &n.focus_key == fk)
            else {
                return false;
            };
            if let Some(ref val) = node.input_value {
                *pos = (*pos).min(val.chars().count());
            } else if let Some(val) = self.uncontrolled_values.get(fk) {
                *pos = (*pos).min(val.chars().count());
            } else {
                *pos = 0;
            }
            true
        });
        if let Some(ref fk) = self.interaction.focused_key {
            self.interaction.caret_pos = self.cursor_positions.get(fk).copied();
            if let Some(anchor) = self.interaction.selection_anchor {
                let max_len = tree
                    .nodes
                    .iter()
                    .find(|n| !n.hidden && n.is_input() && &n.focus_key == fk)
                    .map(|n| {
                        n.input_value
                            .as_deref()
                            .or_else(|| self.uncontrolled_values.get(fk).map(String::as_str))
                            .unwrap_or("")
                            .chars()
                            .count()
                    })
                    .unwrap_or(0);
                self.interaction.selection_anchor = Some(anchor.min(max_len));
            }
        } else {
            self.interaction.caret_pos = None;
            self.interaction.selection_anchor = None;
            self.interaction.selection_all = false;
        }
        if let Some(ref open_key) = self.interaction.open_select_key
            && !tree
                .nodes
                .iter()
                .any(|n| !n.hidden && n.tag() == Some("select") && &n.focus_key == open_key)
        {
            self.interaction.open_select_key = None;
        }

        let prev_scroll = self.interaction.scroll_y;
        self.interaction.scroll_y = self.interaction.scroll_y.clamp(0.0, tree.max_scroll_y());
        self.interaction.elapsed_time = self.store.elapsed_time();
        self.tree = Some(tree);
        self.ui_dirty = true;
        if (self.interaction.scroll_y - prev_scroll).abs() > 0.01 {
            self.update_hover();
        }
    }

    fn paint_and_present(&mut self) {
        self.interaction.elapsed_time = self.store.elapsed_time();
        if self.tree.is_none() || self.store.is_dirty() {
            self.rebuild_layout();
        }
        let Some(ref tree) = self.tree else {
            return;
        };

        let should_animate = self.should_animate();
        self.renderer
            .set_uncontrolled(&self.uncontrolled_values, &self.uncontrolled_checked);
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
                match presenter.present_frame(
                    tree.background_color,
                    ui_upload,
                    w,
                    h,
                    self.scale_factor,
                    &self.gpu_viewports,
                    tree,
                    &self.interaction,
                ) {
                    Ok(()) => {
                        self.consecutive_present_errors = 0;
                    }
                    Err(err) => {
                        self.consecutive_present_errors =
                            self.consecutive_present_errors.saturating_add(1);
                        if self.consecutive_present_errors <= MAX_CONSECUTIVE_PRESENT_ERRORS {
                            eprintln!("[rusty-gpu] present_frame error: {err}");
                        }
                        if self.consecutive_present_errors == MAX_CONSECUTIVE_PRESENT_ERRORS {
                            eprintln!(
                                "[rusty-gpu] pausing automatic redraws after {} consecutive surface errors",
                                self.consecutive_present_errors
                            );
                        }
                    }
                }
            }
            Some(DesktopBackend::Softbuffer { surface, last_size }) => {
                if self.ui_dirty || should_animate {
                    self.renderer.render_frame(tree, &self.interaction);
                    self.ui_dirty = false;
                }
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
                        self.renderer.write_pixels_xrgb_u32(&mut buffer);
                        let _ = buffer.present();
                    }
                }
            }
            None => {}
        }

        if self.is_wgpu() && self.should_animate() {
            // Vsync-paced loop: one clock advance and one redraw request per
            // presented frame. The surface's FIFO/AutoVsync present blocks until
            // the next vblank, so this adapts to 60/120 Hz displays.
            self.advance_animation_clock();
            self.request_redraw();
            return;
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
            .map(|id| resolved_cursor(tree, id))
            .unwrap_or(Cursor::Default);

        if let Some(ref window) = self.window {
            let icon = match cursor {
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::NotAllowed => CursorIcon::NotAllowed,
                Cursor::Grab => CursorIcon::Grab,
                Cursor::Grabbing => CursorIcon::Grabbing,
                Cursor::Move => CursorIcon::Move,
                Cursor::Crosshair => CursorIcon::Crosshair,
                Cursor::Wait => CursorIcon::Wait,
                Cursor::Help => CursorIcon::Help,
                Cursor::ColResize => CursorIcon::ColResize,
                Cursor::RowResize => CursorIcon::RowResize,
                Cursor::NwseResize => CursorIcon::NwseResize,
                Cursor::NeswResize => CursorIcon::NeswResize,
                Cursor::ZoomIn => CursorIcon::ZoomIn,
                Cursor::ZoomOut => CursorIcon::ZoomOut,
                Cursor::Default => CursorIcon::Default,
            };
            window.set_cursor(icon);
        }

        if self.interaction.hovered_node != hit {
            let old_hit = self.interaction.hovered_node;
            self.interaction.hovered_node = hit;
            let (leave_cbs, enter_cbs) = collect_hover_transitions(tree, old_hit, hit);
            self.ui_dirty = true;
            for cb in leave_cbs {
                cb();
            }
            for cb in enter_cbs {
                cb();
            }
            self.request_redraw();
        }
    }

    fn set_focus(&mut self, next_focus: Option<String>) -> bool {
        if self.interaction.focused_key == next_focus {
            return false;
        }
        let (blur_cb, focus_cb, next_is_input) = match self.tree.as_ref() {
            Some(tree) => {
                let blur = self.interaction.focused_key.as_deref().and_then(|fk| {
                    tree.nodes
                        .iter()
                        .find(|n| !n.hidden && !n.disabled && n.focus_key == fk)
                        .and_then(|n| n.on_blur.clone())
                });
                let next_node = next_focus.as_deref().and_then(|fk| {
                    tree.nodes
                        .iter()
                        .find(|n| !n.hidden && !n.disabled && n.focus_key == fk)
                });
                let focus = next_node.and_then(|n| n.on_focus.clone());
                let is_input = next_node.is_some_and(|n| n.is_input());
                (blur, focus, is_input)
            }
            None => (None, None, false),
        };

        if self.interaction.open_select_key.as_deref() != next_focus.as_deref() {
            self.interaction.open_select_key = None;
        }
        self.interaction.focused_key = next_focus.clone();
        self.interaction.selection_anchor = None;
        self.interaction.selection_all = false;
        if let Some(ref fk) = next_focus
            && next_is_input
        {
            let end = self.input_char_len(fk);
            self.cursor_positions.insert(fk.clone(), end);
            self.interaction.caret_pos = Some(end);
        } else {
            self.interaction.caret_pos = None;
        }
        self.ui_dirty = true;

        if let Some(cb) = blur_cb {
            cb();
        }
        if let Some(cb) = focus_cb {
            cb();
        }
        true
    }

    fn scroll_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        let mut consumed = None;
        if let Some(ref tree) = self.tree {
            let mut cur = tree.hit_test(x, y, self.interaction.scroll_y);
            while let Some(id) = cur {
                let node = &tree.nodes[id];
                let scrolls_y = matches!(
                    node.style.overflow_y,
                    Some(Overflow::Scroll | Overflow::Auto)
                ) && node.content_scroll_height > node.height + 0.5;
                let scrolls_x = matches!(
                    node.style.overflow_x,
                    Some(Overflow::Scroll | Overflow::Auto)
                ) && node.content_scroll_width > node.width + 0.5;
                if scrolls_x || scrolls_y {
                    let (cur_x, cur_y) = self
                        .interaction
                        .node_scrolls
                        .get(&node.focus_key)
                        .copied()
                        .unwrap_or((node.scroll_offset_x, node.scroll_offset_y));
                    let max_x = (node.content_scroll_width - node.width).max(0.0);
                    let max_y = (node.content_scroll_height - node.height).max(0.0);
                    let next_x = if scrolls_x {
                        (cur_x + dx).clamp(0.0, max_x)
                    } else {
                        cur_x
                    };
                    let next_y = if scrolls_y {
                        (cur_y + dy).clamp(0.0, max_y)
                    } else {
                        cur_y
                    };
                    if (next_x - cur_x).abs() > 0.1 || (next_y - cur_y).abs() > 0.1 {
                        consumed = Some((
                            node.focus_key.clone(),
                            (next_x, next_y),
                            node.on_scroll.clone(),
                        ));
                        break;
                    }
                }
                cur = node.parent;
            }
        }

        if let Some((key, offsets, on_scroll)) = consumed {
            self.interaction.node_scrolls.insert(key, offsets);
            if let Some(cb) = on_scroll {
                cb(offsets.0, offsets.1);
            }
            self.rebuild_layout();
            self.update_hover();
            self.request_redraw();
            return true;
        }

        if let Some(ref tree) = self.tree {
            let max_scroll = tree.max_scroll_y();
            let next = (self.interaction.scroll_y + dy).clamp(0.0, max_scroll);
            if (next - self.interaction.scroll_y).abs() > 0.1 {
                self.interaction.scroll_y = next;
                self.ui_dirty = true;
                self.update_hover();
                self.request_redraw();
                return true;
            }
        }
        false
    }

    fn input_char_len(&self, focus_key: &str) -> usize {
        self.tree
            .as_ref()
            .and_then(|tree| {
                tree.nodes
                    .iter()
                    .find(|n| !n.hidden && n.focus_key == focus_key)
            })
            .map(|node| {
                node.input_value
                    .as_deref()
                    .or_else(|| self.uncontrolled_values.get(focus_key).map(String::as_str))
                    .unwrap_or("")
                    .chars()
                    .count()
            })
            .unwrap_or(0)
    }

    fn handle_click(&mut self) {
        let (x, y) = self.cursor_logical;

        // First check if an open <select> dropdown menu is clicked.
        if let Some(open_key) = self.interaction.open_select_key.clone() {
            let mut option_selection = None;
            let mut inside_select = false;
            if let Some(ref tree) = self.tree
                && let Some(sel) = tree
                    .nodes
                    .iter()
                    .find(|n| !n.hidden && n.tag() == Some("select") && n.focus_key == open_key)
            {
                let (sx, sy) = node_screen_origin(tree, sel.id, self.interaction.scroll_y);
                inside_select = x >= sx && x <= sx + sel.width && y >= sy && y <= sy + sel.height;
                let options = collect_select_options(tree, sel.id);
                if !options.is_empty() {
                    let drop = select_dropdown_rect(
                        tree,
                        sel.id,
                        options.len(),
                        self.interaction.scroll_y,
                    );
                    if x >= drop[0]
                        && x <= drop[0] + drop[2]
                        && y >= drop[1]
                        && y <= drop[1] + drop[3]
                    {
                        let idx = ((y - drop[1]) / SELECT_OPTION_ROW_HEIGHT).floor() as usize;
                        if let Some((val, _)) = options.get(idx) {
                            option_selection = Some((
                                sel.input_value.is_none(),
                                sel.on_change.clone(),
                                val.clone(),
                            ));
                        }
                    }
                }
            }

            if let Some((is_uncontrolled, on_change, val)) = option_selection {
                self.interaction.open_select_key = None;
                if is_uncontrolled {
                    self.uncontrolled_values.insert(open_key, val.clone());
                }
                if let Some(cb) = on_change {
                    cb(val);
                }
                self.ui_dirty = true;
                self.request_redraw();
                return;
            } else if !inside_select {
                self.interaction.open_select_key = None;
                self.ui_dirty = true;
            }
        }

        let hit = self
            .tree
            .as_ref()
            .and_then(|tree| tree.hit_test(x, y, self.interaction.scroll_y));
        let now = Instant::now();
        let is_double_click = self.last_click_time.is_some_and(|prev| {
            let dx = x - self.last_click_pos.0;
            let dy = y - self.last_click_pos.1;
            now.duration_since(prev) <= DOUBLE_CLICK_MAX_INTERVAL
                && (dx * dx + dy * dy).sqrt() <= DOUBLE_CLICK_MAX_DISTANCE
        });
        if is_double_click {
            self.last_click_time = None;
        } else {
            self.last_click_time = Some(now);
            self.last_click_pos = (x, y);
        }
        let dbl_click_cb = if is_double_click {
            self.tree
                .as_ref()
                .and_then(|tree| find_ancestor_callback(tree, hit, |n| n.on_double_click.clone()))
        } else {
            None
        };

        let click_action = {
            let Some(ref tree) = self.tree else {
                return;
            };
            let interactive = hit.and_then(|id| {
                let mut cur = Some(id);
                while let Some(nid) = cur {
                    let n = &tree.nodes[nid];
                    if !n.hidden {
                        let is_select = n.tag() == Some("select");
                        let is_summary_toggle = n.tag() == Some("summary")
                            && n.parent
                                .and_then(|pid| tree.nodes.get(pid))
                                .is_some_and(|p| p.tag() == Some("details"));
                        let is_disabled_control =
                            n.disabled && (n.tag() == Some("button") || n.is_input() || is_select);
                        if is_disabled_control
                            || n.on_click.is_some()
                            || n.is_input()
                            || is_select
                            || is_summary_toggle
                            || tree.should_submit_form(nid)
                            || n.tab_index.is_some_and(|t| t >= 0)
                        {
                            return Some(nid);
                        }
                    }
                    cur = n.parent;
                }
                None
            });
            let Some(id) = interactive else {
                let changed = self.set_focus(None);
                if let Some(cb) = dbl_click_cb {
                    cb();
                }
                if changed || self.ui_dirty || self.store.is_dirty() {
                    self.request_redraw();
                }
                return;
            };
            let node = &tree.nodes[id];
            if node.disabled {
                return;
            }
            let is_select = node.tag() == Some("select");
            let is_focusable = node.is_input()
                || is_select
                || matches!(node.tag(), Some("button" | "a"))
                || node.tab_index.is_some_and(|t| t >= 0);
            let focus = is_focusable.then(|| node.focus_key.clone());
            let click_cb = node.on_click.clone();
            let submit_cb = if tree.should_submit_form(id) {
                tree.find_enclosing_form(id)
                    .and_then(|fid| tree.nodes[fid].on_submit.clone())
            } else {
                None
            };
            let summary_toggle = if node.tag() == Some("summary") {
                node.parent
                    .and_then(|pid| tree.nodes.get(pid))
                    .filter(|p| p.tag() == Some("details"))
                    .map(|p| {
                        let cur_open = self
                            .interaction
                            .details_open
                            .get(&p.focus_key)
                            .copied()
                            .unwrap_or_else(|| is_bool_attr_open(&p.attrs));
                        (p.focus_key.clone(), !cur_open)
                    })
            } else {
                None
            };
            let input_caret_click = if node.is_input()
                && !is_checkbox_node(node)
                && !is_radio_node(node)
                && !is_range_node(node)
            {
                let (sx, sy) = node_screen_origin(tree, id, self.interaction.scroll_y);
                let val = node
                    .input_value
                    .as_deref()
                    .or_else(|| {
                        self.uncontrolled_values
                            .get(&node.focus_key)
                            .map(String::as_str)
                    })
                    .unwrap_or("");
                let caret = hit_test_input_caret(
                    self.renderer.font_engine(),
                    node,
                    val,
                    sx,
                    sy,
                    x,
                    y,
                    &self.interaction,
                );
                Some((node.focus_key.clone(), id, caret))
            } else {
                None
            };

            let control_action = if is_checkbox_node(node) {
                let cur = effective_checked(node, &self.uncontrolled_checked);
                let next = !cur;
                Some(ControlClickAction::Checkbox {
                    fk: node.focus_key.clone(),
                    is_uncontrolled: node.checked.is_none(),
                    next,
                    on_change_checked: node.on_change_checked.clone(),
                    on_change: node.on_change.clone(),
                })
            } else if is_radio_node(node) {
                let val = node
                    .input_value
                    .clone()
                    .or_else(|| node.attrs.get("value").cloned())
                    .unwrap_or_else(|| "on".to_string());
                Some(ControlClickAction::Radio {
                    fk: node.focus_key.clone(),
                    is_uncontrolled: node.checked.is_none(),
                    val,
                    on_change_checked: node.on_change_checked.clone(),
                    on_change: node.on_change.clone(),
                })
            } else if is_range_node(node) {
                let (min, max, _, step) = parse_range_params(node);
                let (sx, _) = node_screen_origin(tree, id, self.interaction.scroll_y);
                let thumb_r = 8.0_f32.min(node.height * 0.48);
                let travel = (node.width - thumb_r * 2.0).max(1.0);
                let ratio = ((x - (sx + thumb_r)) / travel).clamp(0.0, 1.0);
                let raw = min + ratio * (max - min);
                let val = match step {
                    Some(s) if s > 0.0 => (min + ((raw - min) / s).round() * s).clamp(min, max),
                    _ => raw.clamp(min, max),
                };
                Some(ControlClickAction::Range {
                    fk: node.focus_key.clone(),
                    is_uncontrolled: node.input_value.is_none(),
                    formatted: format_range_value(val),
                    on_change: node.on_change.clone(),
                })
            } else if is_select {
                Some(ControlClickAction::SelectToggle {
                    fk: node.focus_key.clone(),
                })
            } else {
                None
            };

            (
                click_cb,
                submit_cb,
                focus,
                control_action,
                summary_toggle,
                input_caret_click,
            )
        };

        let (on_click, on_submit, next_focus, control_action, summary_toggle, input_caret_click) =
            click_action;
        let focus_changed = self.set_focus(next_focus);

        if let Some((fk, node_id, caret)) = input_caret_click {
            self.cursor_positions.insert(fk.clone(), caret);
            self.interaction.caret_pos = Some(caret);
            self.interaction.selection_anchor = None;
            self.interaction.selection_all = false;
            if let Some(ref tree) = self.tree
                && let Some(node) = tree.nodes.get(node_id)
            {
                let val = node
                    .input_value
                    .as_deref()
                    .or_else(|| self.uncontrolled_values.get(&fk).map(String::as_str))
                    .unwrap_or("");
                update_input_scroll_for_caret(
                    self.renderer.font_engine(),
                    node,
                    val,
                    caret,
                    &mut self.interaction,
                );
            }
            self.ui_dirty = true;
        }

        if let Some((details_fk, next_open)) = summary_toggle {
            self.interaction.details_open.insert(details_fk, next_open);
            self.rebuild_layout();
            self.ui_dirty = true;
        }

        if let Some(action) = control_action {
            match action {
                ControlClickAction::Checkbox {
                    fk,
                    is_uncontrolled,
                    next,
                    on_change_checked,
                    on_change,
                } => {
                    if is_uncontrolled {
                        self.uncontrolled_checked.insert(fk, next);
                    }
                    if let Some(cb) = on_change_checked {
                        cb(next);
                    }
                    if let Some(cb) = on_change {
                        cb(next.to_string());
                    }
                    self.ui_dirty = true;
                }
                ControlClickAction::Radio {
                    fk,
                    is_uncontrolled,
                    val,
                    on_change_checked,
                    on_change,
                } => {
                    if is_uncontrolled {
                        self.uncontrolled_checked.insert(fk, true);
                    }
                    if let Some(cb) = on_change_checked {
                        cb(true);
                    }
                    if let Some(cb) = on_change {
                        cb(val);
                    }
                    self.ui_dirty = true;
                }
                ControlClickAction::Range {
                    fk,
                    is_uncontrolled,
                    formatted,
                    on_change,
                } => {
                    if is_uncontrolled {
                        self.uncontrolled_values.insert(fk, formatted.clone());
                    }
                    if let Some(cb) = on_change {
                        cb(formatted);
                    }
                    self.ui_dirty = true;
                }
                ControlClickAction::SelectToggle { fk } => {
                    if self.interaction.open_select_key.as_deref() == Some(fk.as_str()) {
                        self.interaction.open_select_key = None;
                    } else {
                        self.interaction.open_select_key = Some(fk);
                    }
                    self.ui_dirty = true;
                }
            }
        }

        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = dbl_click_cb {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if focus_changed || self.ui_dirty || self.store.is_dirty() {
            self.request_redraw();
        }
    }

    fn cycle_focus(&mut self, reverse: bool) {
        let focusables = match self.tree.as_ref() {
            Some(tree) => collect_focusable_keys(tree),
            None => return,
        };
        if focusables.is_empty() {
            return;
        }
        let next_idx = match self
            .interaction
            .focused_key
            .as_deref()
            .and_then(|fk| focusables.iter().position(|k| k == fk))
        {
            Some(idx) if reverse => (idx + focusables.len() - 1) % focusables.len(),
            Some(idx) => (idx + 1) % focusables.len(),
            None if reverse => focusables.len() - 1,
            None => 0,
        };
        let next_key = focusables[next_idx].clone();
        self.set_focus(Some(next_key));
        self.request_redraw();
    }

    fn set_clipboard(&mut self, text: String) {
        #[cfg(target_os = "macos")]
        {
            use std::io::Write;
            use std::process::{Command, Stdio};
            if let Ok(mut child) = Command::new("pbcopy").stdin(Stdio::piped()).spawn()
                && let Some(mut stdin) = child.stdin.take()
            {
                let _ = stdin.write_all(text.as_bytes());
                drop(stdin);
                let _ = child.wait();
            }
        }
        self.clipboard = text;
    }

    fn get_clipboard(&mut self) -> String {
        #[cfg(target_os = "macos")]
        {
            if let Ok(output) = std::process::Command::new("pbpaste").output()
                && output.status.success()
                && let Ok(text) = String::from_utf8(output.stdout)
                && !text.is_empty()
            {
                self.clipboard = text;
            }
        }
        self.clipboard.clone()
    }

    fn sync_input_scroll(&mut self, fk: &str, value: &str, caret: usize) {
        if let Some(ref tree) = self.tree
            && let Some(node) = tree
                .nodes
                .iter()
                .find(|n| !n.hidden && n.is_input() && n.focus_key == fk)
        {
            update_input_scroll_for_caret(
                self.renderer.font_engine(),
                node,
                value,
                caret,
                &mut self.interaction,
            );
        }
    }

    fn commit_text_to_focused_input(&mut self, raw_text: &str) {
        let Some(fk) = self.interaction.focused_key.clone() else {
            return;
        };
        let info = self.tree.as_ref().and_then(|tree| {
            let node = tree
                .nodes
                .iter()
                .find(|n| !n.hidden && !n.disabled && n.is_input() && n.focus_key == fk)?;
            if is_checkbox_node(node) || is_radio_node(node) || is_range_node(node) {
                return None;
            }
            let is_textarea = node.tag() == Some("textarea");
            let is_uncontrolled = node.input_value.is_none();
            let val = node
                .input_value
                .clone()
                .or_else(|| self.uncontrolled_values.get(&fk).cloned())
                .unwrap_or_default();
            Some((val, is_uncontrolled, is_textarea, node.on_change.clone()))
        });
        let Some((current_val, is_uncontrolled, is_textarea, on_change_cb)) = info else {
            return;
        };
        let inserted = sanitize_paste_text(raw_text, is_textarea);
        if inserted.is_empty() {
            return;
        }
        let char_len = current_val.chars().count();
        let caret = self
            .cursor_positions
            .get(&fk)
            .copied()
            .unwrap_or(char_len)
            .min(char_len);
        self.interaction.caret_pos = Some(caret);
        let mut next = current_val;
        let inserted_chars = inserted.chars().count();
        let next_caret = if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
            let sb = char_to_byte_idx(&next, s);
            let eb = char_to_byte_idx(&next, e);
            next.replace_range(sb..eb, &inserted);
            s + inserted_chars
        } else {
            let byte_idx = char_to_byte_idx(&next, caret);
            next.insert_str(byte_idx, &inserted);
            caret + inserted_chars
        };
        self.interaction.selection_anchor = None;
        self.interaction.selection_all = false;
        self.cursor_positions.insert(fk.clone(), next_caret);
        self.interaction.caret_pos = Some(next_caret);
        self.sync_input_scroll(&fk, &next, next_caret);
        if is_uncontrolled {
            self.uncontrolled_values.insert(fk, next.clone());
        }
        if let Some(cb) = on_change_cb {
            cb(next);
        }
        self.ui_dirty = true;
        self.request_redraw();
    }

    fn handle_keyboard(&mut self, event: &winit::event::KeyEvent) {
        let key_name = match &event.logical_key {
            Key::Named(NamedKey::Enter) => "Enter".to_string(),
            Key::Named(NamedKey::Backspace) => "Backspace".to_string(),
            Key::Named(NamedKey::Delete) => "Delete".to_string(),
            Key::Named(NamedKey::Escape) => "Escape".to_string(),
            Key::Named(NamedKey::Tab) => "Tab".to_string(),
            Key::Named(NamedKey::Space) => " ".to_string(),
            Key::Named(NamedKey::ArrowLeft) => "ArrowLeft".to_string(),
            Key::Named(NamedKey::ArrowRight) => "ArrowRight".to_string(),
            Key::Named(NamedKey::ArrowUp) => "ArrowUp".to_string(),
            Key::Named(NamedKey::ArrowDown) => "ArrowDown".to_string(),
            Key::Named(NamedKey::Home) => "Home".to_string(),
            Key::Named(NamedKey::End) => "End".to_string(),
            Key::Character(s) => s.to_string(),
            other => format!("{other:?}"),
        };

        if event.state == ElementState::Released {
            let on_key_up = self.interaction.focused_key.as_ref().and_then(|fk| {
                let tree = self.tree.as_ref()?;
                let node = tree
                    .nodes
                    .iter()
                    .find(|n| !n.hidden && !n.disabled && &n.focus_key == fk)?;
                node.on_key_up.clone()
            });
            if let Some(cb) = on_key_up {
                cb(key_name);
                if self.store.is_dirty() {
                    self.request_redraw();
                }
            }
            return;
        }

        if event.state != ElementState::Pressed {
            return;
        }

        if matches!(event.logical_key, Key::Named(NamedKey::Escape))
            && self.interaction.open_select_key.take().is_some()
        {
            self.ui_dirty = true;
            self.request_redraw();
            return;
        }

        let focused_key = self.interaction.focused_key.clone();
        let focused_info = focused_key.as_ref().and_then(|fk| {
            let tree = self.tree.as_ref()?;
            let node = tree
                .nodes
                .iter()
                .find(|n| !n.hidden && &n.focus_key == fk)?;
            if node.disabled {
                return None;
            }
            let is_uncontrolled = node.input_value.is_none();
            let val = node
                .input_value
                .clone()
                .or_else(|| self.uncontrolled_values.get(fk).cloned())
                .unwrap_or_default();
            let submit = if tree.should_submit_form(node.id) {
                tree.find_enclosing_form(node.id)
                    .and_then(|fid| tree.nodes[fid].on_submit.clone())
            } else if node.is_input() {
                tree.find_enclosing_form(node.id)
                    .and_then(|fid| tree.nodes[fid].on_submit.clone())
            } else {
                None
            };
            Some((
                node.on_key_down.clone(),
                node.on_change.clone(),
                node.on_change_checked.clone(),
                node.on_click.clone(),
                val,
                is_uncontrolled,
                node.checked,
                submit,
                node.is_input(),
                node.tag().map(str::to_string),
                is_checkbox_node(node),
                is_radio_node(node),
                node.attrs.get("value").cloned(),
                effective_checked(node, &self.uncontrolled_checked),
            ))
        });

        if let Some((Some(cb), ..)) = &focused_info {
            cb(key_name);
        }

        if matches!(event.logical_key, Key::Named(NamedKey::Tab)) {
            self.cycle_focus(self.modifiers.shift_key());
            return;
        }

        let Some(fk) = focused_key else {
            return;
        };
        let Some((
            _,
            on_change_cb,
            on_change_checked_cb,
            on_click_cb,
            current_val,
            is_uncontrolled,
            checked_prop,
            on_submit_cb,
            is_input,
            tag,
            is_checkbox,
            is_radio,
            attr_value,
            cur_checked,
        )) = focused_info
        else {
            return;
        };

        let is_enter = matches!(event.logical_key, Key::Named(NamedKey::Enter));
        let is_space = matches!(event.logical_key, Key::Named(NamedKey::Space));
        let is_textarea = tag.as_deref() == Some("textarea");

        if tag.as_deref() == Some("button") && (is_enter || is_space) {
            if let Some(cb) = on_click_cb {
                cb();
            }
            if let Some(cb) = on_submit_cb {
                cb();
            }
            self.request_redraw();
            return;
        }
        if tag.as_deref() == Some("a") && is_enter {
            if let Some(cb) = on_click_cb {
                cb();
            }
            self.request_redraw();
            return;
        }
        if tag.as_deref() == Some("select") && (is_enter || is_space) {
            if self.interaction.open_select_key.as_deref() == Some(fk.as_str()) {
                self.interaction.open_select_key = None;
            } else {
                self.interaction.open_select_key = Some(fk);
            }
            self.ui_dirty = true;
            self.request_redraw();
            return;
        }
        if is_checkbox && is_space {
            let next = !cur_checked;
            if checked_prop.is_none() {
                self.uncontrolled_checked.insert(fk, next);
            }
            if let Some(cb) = on_change_checked_cb {
                cb(next);
            }
            if let Some(cb) = on_change_cb {
                cb(next.to_string());
            }
            self.ui_dirty = true;
            self.request_redraw();
            return;
        }
        if is_radio && is_space {
            if checked_prop.is_none() {
                self.uncontrolled_checked.insert(fk, true);
            }
            if let Some(cb) = on_change_checked_cb {
                cb(true);
            }
            if let Some(cb) = on_change_cb {
                let val = if !current_val.is_empty() {
                    current_val
                } else {
                    attr_value.unwrap_or_else(|| "on".to_string())
                };
                cb(val);
            }
            self.ui_dirty = true;
            self.request_redraw();
            return;
        }

        if !is_input {
            return;
        }

        let char_len = current_val.chars().count();
        let mut caret = self
            .cursor_positions
            .get(&fk)
            .copied()
            .unwrap_or(char_len)
            .min(char_len);
        self.interaction.caret_pos = Some(caret);
        let shift = self.modifiers.shift_key();
        let cmd_or_ctrl = self.modifiers.super_key() || self.modifiers.control_key();

        if cmd_or_ctrl {
            if let Key::Character(ref s) = event.logical_key {
                if s.eq_ignore_ascii_case("a") {
                    self.interaction.selection_all = true;
                    self.interaction.selection_anchor = None;
                    self.ui_dirty = true;
                    self.request_redraw();
                } else if s.eq_ignore_ascii_case("c") {
                    if let Some((sel_s, sel_e)) =
                        active_selection_range(&self.interaction, char_len)
                    {
                        let sb = char_to_byte_idx(&current_val, sel_s);
                        let eb = char_to_byte_idx(&current_val, sel_e);
                        let copied = current_val[sb..eb].to_string();
                        self.set_clipboard(copied);
                    }
                } else if s.eq_ignore_ascii_case("x") {
                    if let Some((sel_s, sel_e)) =
                        active_selection_range(&self.interaction, char_len)
                    {
                        let mut next = current_val;
                        let sb = char_to_byte_idx(&next, sel_s);
                        let eb = char_to_byte_idx(&next, sel_e);
                        let copied = next[sb..eb].to_string();
                        self.set_clipboard(copied);
                        next.replace_range(sb..eb, "");
                        caret = sel_s;
                        self.interaction.selection_anchor = None;
                        self.interaction.selection_all = false;
                        self.cursor_positions.insert(fk.clone(), caret);
                        self.interaction.caret_pos = Some(caret);
                        self.sync_input_scroll(&fk, &next, caret);
                        if is_uncontrolled {
                            self.uncontrolled_values.insert(fk, next.clone());
                        }
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                        self.ui_dirty = true;
                        self.request_redraw();
                    }
                } else if s.eq_ignore_ascii_case("v") {
                    let clip = self.get_clipboard();
                    self.commit_text_to_focused_input(&clip);
                }
            }
            return;
        }

        let apply_caret_move =
            |this: &mut Self, fk: String, prev_caret: usize, next_caret: usize| {
                if shift {
                    if this.interaction.selection_all {
                        this.interaction.selection_anchor = Some(0);
                        this.interaction.selection_all = false;
                    } else if this.interaction.selection_anchor.is_none() {
                        this.interaction.selection_anchor = Some(prev_caret);
                    }
                    if this.interaction.selection_anchor == Some(next_caret) {
                        this.interaction.selection_anchor = None;
                    }
                } else {
                    this.interaction.selection_anchor = None;
                    this.interaction.selection_all = false;
                }
                this.cursor_positions.insert(fk.clone(), next_caret);
                this.interaction.caret_pos = Some(next_caret);
                this.sync_input_scroll(&fk, &current_val, next_caret);
                this.ui_dirty = true;
                this.request_redraw();
            };

        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                if self.set_focus(None) {
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                let next_caret = if !shift
                    && let Some((s, _)) = active_selection_range(&self.interaction, char_len)
                {
                    s
                } else {
                    caret.saturating_sub(1)
                };
                apply_caret_move(self, fk, caret, next_caret);
            }
            Key::Named(NamedKey::ArrowRight) => {
                let next_caret = if !shift
                    && let Some((_, e)) = active_selection_range(&self.interaction, char_len)
                {
                    e
                } else {
                    (caret + 1).min(char_len)
                };
                apply_caret_move(self, fk, caret, next_caret);
            }
            Key::Named(NamedKey::ArrowUp) if is_textarea => {
                let next_caret = self
                    .tree
                    .as_ref()
                    .and_then(|tree| {
                        tree.nodes
                            .iter()
                            .find(|n| !n.hidden && n.is_input() && n.focus_key == fk)
                    })
                    .map(|node| {
                        move_textarea_caret_vertical(
                            self.renderer.font_engine(),
                            node,
                            &current_val,
                            caret,
                            -1,
                        )
                    })
                    .unwrap_or(caret);
                apply_caret_move(self, fk, caret, next_caret);
            }
            Key::Named(NamedKey::ArrowDown) if is_textarea => {
                let next_caret = self
                    .tree
                    .as_ref()
                    .and_then(|tree| {
                        tree.nodes
                            .iter()
                            .find(|n| !n.hidden && n.is_input() && n.focus_key == fk)
                    })
                    .map(|node| {
                        move_textarea_caret_vertical(
                            self.renderer.font_engine(),
                            node,
                            &current_val,
                            caret,
                            1,
                        )
                    })
                    .unwrap_or(caret);
                apply_caret_move(self, fk, caret, next_caret);
            }
            Key::Named(NamedKey::Home) => {
                apply_caret_move(self, fk, caret, 0);
            }
            Key::Named(NamedKey::End) => {
                apply_caret_move(self, fk, caret, char_len);
            }
            Key::Named(NamedKey::Enter) => {
                if is_textarea {
                    let mut next = current_val;
                    if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                        let sb = char_to_byte_idx(&next, s);
                        let eb = char_to_byte_idx(&next, e);
                        next.replace_range(sb..eb, "\n");
                        caret = s + 1;
                    } else {
                        let byte_idx = char_to_byte_idx(&next, caret);
                        next.insert(byte_idx, '\n');
                        caret += 1;
                    }
                    self.interaction.selection_anchor = None;
                    self.interaction.selection_all = false;
                    self.cursor_positions.insert(fk.clone(), caret);
                    self.interaction.caret_pos = Some(caret);
                    self.sync_input_scroll(&fk, &next, caret);
                    if is_uncontrolled {
                        self.uncontrolled_values.insert(fk, next.clone());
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
                let mut changed = false;
                if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                    let sb = char_to_byte_idx(&next, s);
                    let eb = char_to_byte_idx(&next, e);
                    next.replace_range(sb..eb, "");
                    caret = s;
                    changed = true;
                } else if caret > 0 {
                    let start = char_to_byte_idx(&next, caret - 1);
                    let end = char_to_byte_idx(&next, caret);
                    next.replace_range(start..end, "");
                    caret -= 1;
                    changed = true;
                }
                self.interaction.selection_anchor = None;
                self.interaction.selection_all = false;
                self.cursor_positions.insert(fk.clone(), caret);
                self.interaction.caret_pos = Some(caret);
                self.sync_input_scroll(&fk, &next, caret);
                if changed {
                    if is_uncontrolled {
                        self.uncontrolled_values.insert(fk, next.clone());
                    }
                    if let Some(cb) = on_change_cb {
                        cb(next);
                    }
                }
                self.ui_dirty = true;
                self.request_redraw();
            }
            Key::Named(NamedKey::Delete) => {
                let mut next = current_val;
                let mut changed = false;
                if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                    let sb = char_to_byte_idx(&next, s);
                    let eb = char_to_byte_idx(&next, e);
                    next.replace_range(sb..eb, "");
                    caret = s;
                    changed = true;
                } else if caret < char_len {
                    let start = char_to_byte_idx(&next, caret);
                    let end = char_to_byte_idx(&next, caret + 1);
                    next.replace_range(start..end, "");
                    changed = true;
                }
                self.interaction.selection_anchor = None;
                self.interaction.selection_all = false;
                self.cursor_positions.insert(fk.clone(), caret);
                self.interaction.caret_pos = Some(caret);
                self.sync_input_scroll(&fk, &next, caret);
                if changed {
                    if is_uncontrolled {
                        self.uncontrolled_values.insert(fk, next.clone());
                    }
                    if let Some(cb) = on_change_cb {
                        cb(next);
                    }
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
                    let inserted_chars = inserted.chars().count();
                    let mut next = current_val;
                    if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                        let sb = char_to_byte_idx(&next, s);
                        let eb = char_to_byte_idx(&next, e);
                        next.replace_range(sb..eb, &inserted);
                        caret = s + inserted_chars;
                    } else {
                        let byte_idx = char_to_byte_idx(&next, caret);
                        next.insert_str(byte_idx, &inserted);
                        caret += inserted_chars;
                    }
                    self.interaction.selection_anchor = None;
                    self.interaction.selection_all = false;
                    self.cursor_positions.insert(fk.clone(), caret);
                    self.interaction.caret_pos = Some(caret);
                    self.sync_input_scroll(&fk, &next, caret);
                    if is_uncontrolled {
                        self.uncontrolled_values.insert(fk, next.clone());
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

enum ControlClickAction {
    Checkbox {
        fk: String,
        is_uncontrolled: bool,
        next: bool,
        on_change_checked: Option<Arc<dyn Fn(bool) + Send + Sync>>,
        on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    },
    Radio {
        fk: String,
        is_uncontrolled: bool,
        val: String,
        on_change_checked: Option<Arc<dyn Fn(bool) + Send + Sync>>,
        on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    },
    Range {
        fk: String,
        is_uncontrolled: bool,
        formatted: String,
        on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    },
    SelectToggle {
        fk: String,
    },
}

fn ancestor_chain_ids(tree: &LayoutTree, start: Option<usize>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut cur = start;
    while let Some(id) = cur {
        out.push(id);
        cur = tree.nodes.get(id).and_then(|n| n.parent);
    }
    out
}

#[allow(clippy::type_complexity)]
pub(crate) fn collect_hover_transitions(
    tree: &LayoutTree,
    old_hit: Option<usize>,
    new_hit: Option<usize>,
) -> (
    Vec<Arc<dyn Fn() + Send + Sync>>,
    Vec<Arc<dyn Fn() + Send + Sync>>,
) {
    let old_chain = ancestor_chain_ids(tree, old_hit);
    let new_chain = ancestor_chain_ids(tree, new_hit);

    let mut leave = Vec::new();
    for &id in &old_chain {
        if !new_chain.contains(&id)
            && let Some(node) = tree.nodes.get(id)
            && !node.disabled
            && let Some(ref cb) = node.on_mouse_leave
        {
            leave.push(cb.clone());
        }
    }
    let mut enter = Vec::new();
    for &id in &new_chain {
        if !old_chain.contains(&id)
            && let Some(node) = tree.nodes.get(id)
            && !node.disabled
            && let Some(ref cb) = node.on_mouse_enter
        {
            enter.push(cb.clone());
        }
    }
    (leave, enter)
}

pub(crate) fn find_ancestor_callback<F, T>(
    tree: &LayoutTree,
    hit: Option<usize>,
    pick: F,
) -> Option<T>
where
    F: Fn(&ComputedNode) -> Option<T>,
{
    let mut cur = hit;
    while let Some(id) = cur {
        let n = tree.nodes.get(id)?;
        if !n.hidden {
            let is_disabled_control = n.disabled
                && (n.tag() == Some("button") || n.is_input() || n.tag() == Some("select"));
            if is_disabled_control {
                return None;
            }
            if !n.disabled
                && let Some(cb) = pick(n)
            {
                return Some(cb);
            }
        }
        cur = n.parent;
    }
    None
}

pub(crate) fn sanitize_paste_text(raw: &str, is_textarea: bool) -> String {
    raw.chars()
        .filter(|&c| {
            if is_textarea {
                c == '\n' || !c.is_control()
            } else {
                !c.is_control()
            }
        })
        .collect()
}

fn resolved_cursor(tree: &LayoutTree, hit_id: usize) -> Cursor {
    let Some(node) = tree.nodes.get(hit_id) else {
        return Cursor::Default;
    };
    if node.disabled {
        return Cursor::NotAllowed;
    }
    let mut chain = Vec::new();
    let mut cur = Some(hit_id);
    while let Some(id) = cur {
        if let Some(n) = tree.nodes.get(id) {
            chain.push(n);
            cur = n.parent;
        } else {
            break;
        }
    }
    let mut cursor = Cursor::Default;
    for n in chain.into_iter().rev() {
        if let Some(c) = n.style.cursor {
            cursor = c;
        }
        if !n.disabled
            && let Some(ref hover) = n.style.hover
            && let Some(c) = hover.cursor
        {
            cursor = c;
        }
    }
    cursor
}

fn collect_focusable_keys(tree: &LayoutTree) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(root) = tree.root {
        collect_focusable_dfs(tree, root, &mut keys);
    }
    keys
}

fn collect_focusable_dfs(tree: &LayoutTree, node_id: usize, out: &mut Vec<String>) {
    let Some(node) = tree.nodes.get(node_id) else {
        return;
    };
    if node.hidden || node.style.opacity.unwrap_or(1.0) <= 0.001 {
        return;
    }
    let explicitly_negative = node.tab_index.is_some_and(|t| t < 0);
    let is_focusable = node.is_input()
        || matches!(node.tag(), Some("button" | "a" | "select"))
        || node.tab_index.is_some_and(|t| t >= 0);
    if !node.disabled && !explicitly_negative && is_focusable {
        out.push(node.focus_key.clone());
    }
    for &child in &node.children {
        collect_focusable_dfs(tree, child, out);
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
                if self.minimized {
                    self.dragging_orbit = false;
                    self.active_orbit_node = None;
                    return;
                }
                let w = size.width.max(1);
                let h = size.height.max(1);
                self.renderer.resize(w, h);
                self.consecutive_present_errors = 0;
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
                        self.active_orbit_node = None;
                    } else if !self.is_suspended() {
                        self.consecutive_present_errors = 0;
                        self.resume_after_suspend();
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor as f32;
                self.renderer.set_scale_factor(self.scale_factor);
                self.consecutive_present_errors = 0;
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
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
            }
            WindowEvent::Focused(false) => {
                self.dragging_orbit = false;
                self.active_orbit_node = None;
                self.orbit_drag_moved = false;
                if self.interaction.active_node.take().is_some() {
                    self.ui_dirty = true;
                    self.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_logical = (
                    position.x as f32 / self.scale_factor,
                    position.y as f32 / self.scale_factor,
                );
                self.interaction.mouse_pos = self.cursor_logical;
                if let Some(node_id) = self.active_orbit_node {
                    if !self.dragging_orbit {
                        let moved_x = self.cursor_logical.0 - self.drag_start_pos.0;
                        let moved_y = self.cursor_logical.1 - self.drag_start_pos.1;
                        if (moved_x * moved_x + moved_y * moved_y).sqrt() > 3.0 {
                            self.dragging_orbit = true;
                            self.orbit_drag_moved = true;
                            self.last_drag_pos = self.cursor_logical;
                        }
                    }
                    if self.dragging_orbit {
                        let dx = self.cursor_logical.0 - self.last_drag_pos.0;
                        let dy = self.cursor_logical.1 - self.last_drag_pos.1;
                        self.last_drag_pos = self.cursor_logical;
                        let current = self.interaction.orbit_for(node_id);
                        let next = OrbitState {
                            yaw: current.yaw - dx * 0.008,
                            pitch: (current.pitch + dy * 0.008).clamp(-1.45, 1.45),
                            zoom: current.zoom,
                        };
                        self.interaction.per_node_orbit.insert(node_id, next);
                        self.interaction.orbit_yaw = next.yaw;
                        self.interaction.orbit_pitch = next.pitch;
                        self.interaction.orbit_zoom = next.zoom;
                        self.request_redraw();
                    }
                }
                self.update_hover();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let mouse_down_cb = self.tree.as_ref().map(|tree| {
                    let next_active = tree.hit_test(
                        self.cursor_logical.0,
                        self.cursor_logical.1,
                        self.interaction.scroll_y,
                    );
                    let cb = find_ancestor_callback(tree, next_active, |n| n.on_mouse_down.clone());
                    (next_active, cb)
                });
                if let Some((next_active, cb)) = mouse_down_cb {
                    if self.interaction.active_node != next_active {
                        self.interaction.active_node = next_active;
                        self.ui_dirty = true;
                        self.request_redraw();
                    }
                    if let Some(cb) = cb {
                        cb();
                        if self.store.is_dirty() {
                            self.request_redraw();
                        }
                    }
                }
                if let Some(node_id) =
                    self.orbit_canvas_at(self.cursor_logical.0, self.cursor_logical.1)
                {
                    self.active_orbit_node = Some(node_id);
                    self.drag_start_pos = self.cursor_logical;
                    self.last_drag_pos = self.cursor_logical;
                    self.dragging_orbit = false;
                    self.orbit_drag_moved = false;
                } else {
                    self.handle_click();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let mouse_up_cb = self.tree.as_ref().and_then(|tree| {
                    let hit = tree.hit_test(
                        self.cursor_logical.0,
                        self.cursor_logical.1,
                        self.interaction.scroll_y,
                    );
                    find_ancestor_callback(tree, hit, |n| n.on_mouse_up.clone())
                });
                let had_orbit = self.active_orbit_node.take().is_some();
                let did_drag = self.orbit_drag_moved;
                self.dragging_orbit = false;
                self.orbit_drag_moved = false;
                if self.interaction.active_node.take().is_some() {
                    self.ui_dirty = true;
                    self.request_redraw();
                }
                if let Some(cb) = mouse_up_cb {
                    cb();
                    if self.store.is_dirty() {
                        self.request_redraw();
                    }
                }
                if had_orbit && !did_drag {
                    self.handle_click();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * 40.0, -y * 40.0),
                    MouseScrollDelta::PixelDelta(pos) => (
                        -(pos.x as f32) / self.scale_factor,
                        -(pos.y as f32) / self.scale_factor,
                    ),
                };
                if let Some(node_id) =
                    self.orbit_canvas_at(self.cursor_logical.0, self.cursor_logical.1)
                {
                    let current = self.interaction.orbit_for(node_id);
                    let next_zoom = (current.zoom * (1.0 + dy * 0.002)).clamp(0.2, 5.0);
                    if (next_zoom - current.zoom).abs() > 0.0005 {
                        let next = OrbitState {
                            zoom: next_zoom,
                            ..current
                        };
                        self.interaction.per_node_orbit.insert(node_id, next);
                        self.interaction.orbit_yaw = next.yaw;
                        self.interaction.orbit_pitch = next.pitch;
                        self.interaction.orbit_zoom = next.zoom;
                        self.request_redraw();
                    }
                } else {
                    self.scroll_at(self.cursor_logical.0, self.cursor_logical.1, dx, dy);
                }
            }
            WindowEvent::KeyboardInput { ref event, .. } => {
                self.handle_keyboard(event);
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.commit_text_to_focused_input(&text);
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
