use std::collections::HashMap;

use rusty_style::Overflow;

use crate::AppConfig;
use crate::hooks::{Cx, HookStore};
use crate::layout::{LayoutTree, compute_layout_with_state, is_bool_attr_open};
use crate::platform::{collect_hover_transitions, find_ancestor_callback, sanitize_paste_text};
use crate::renderer::{
    InteractionState, Renderer, SELECT_OPTION_ROW_HEIGHT, SkiaSoftwareRenderer,
    active_selection_range, char_to_byte_idx, collect_select_options, effective_checked,
    format_range_value, hit_test_input_caret, is_checkbox_node, is_radio_node, is_range_node,
    move_textarea_caret_vertical, node_screen_origin, parse_range_params, select_dropdown_rect,
    update_input_scroll_for_caret,
};
use crate::vdom::VNode;

const MAX_RENDER_SETTLE_PASSES: usize = 16;

/// Display-free test harness that executes hooks, routing, Taffy layout, and software rendering.
pub struct HeadlessApp {
    root: Box<dyn Fn(&mut Cx) -> VNode + Send + Sync + 'static>,
    store: HookStore,
    renderer: SkiaSoftwareRenderer,
    tree: LayoutTree,
    interaction: InteractionState,
    scale_factor: f32,
    uncontrolled_values: HashMap<String, String>,
    uncontrolled_checked: HashMap<String, bool>,
    clipboard: String,
}

impl HeadlessApp {
    pub fn new<F>(config: AppConfig, root: F) -> Self
    where
        F: Fn(&mut Cx) -> VNode + Send + Sync + 'static,
    {
        let width = config.width.max(1);
        let height = config.height.max(1);
        let store = HookStore::new(config.stylesheet);
        let renderer = SkiaSoftwareRenderer::new(width, height);
        let mut app = Self {
            root: Box::new(root),
            store,
            renderer,
            tree: LayoutTree::default(),
            interaction: InteractionState::default(),
            scale_factor: 1.0,
            uncontrolled_values: HashMap::new(),
            uncontrolled_checked: HashMap::new(),
            clipboard: String::new(),
        };
        app.render();
        app
    }

    /// Execute the component tree, flush effects (settling cascading state updates),
    /// recompute Taffy layout, and paint the RGBA frame buffer.
    pub fn render(&mut self) {
        let mut vnode = VNode::Empty;
        for _ in 0..MAX_RENDER_SETTLE_PASSES {
            self.store.take_dirty();
            vnode = self.store.render_and_flush(&self.root);
            if !self.store.is_dirty() {
                break;
            }
        }
        let logical_w = (self.renderer.width() as f32 / self.scale_factor).max(1.0);
        let logical_h = (self.renderer.height() as f32 / self.scale_factor).max(1.0);
        self.tree = compute_layout_with_state(
            &vnode,
            logical_w,
            logical_h,
            self.renderer.font_engine(),
            Some(self.store.stylesheet()),
            &self.interaction.node_scrolls,
            &self.interaction.details_open,
        );
        self.uncontrolled_values.retain(|fk, _| {
            self.tree.nodes.iter().any(|n| {
                (n.is_input() || n.tag() == Some("select"))
                    && n.input_value.is_none()
                    && &n.focus_key == fk
            })
        });
        self.uncontrolled_checked.retain(|fk, _| {
            self.tree
                .nodes
                .iter()
                .any(|n| n.is_input() && n.checked.is_none() && &n.focus_key == fk)
        });
        self.interaction
            .node_scrolls
            .retain(|fk, _| self.tree.nodes.iter().any(|n| &n.focus_key == fk));
        self.interaction.input_scroll_x.retain(|fk, _| {
            self.tree
                .nodes
                .iter()
                .any(|n| n.is_input() && &n.focus_key == fk)
        });
        self.interaction.input_scroll_y.retain(|fk, _| {
            self.tree
                .nodes
                .iter()
                .any(|n| n.is_input() && &n.focus_key == fk)
        });
        self.interaction
            .details_open
            .retain(|fk, _| self.tree.nodes.iter().any(|n| &n.focus_key == fk));
        if let Some(ref fk) = self.interaction.focused_key {
            let max_len = self
                .tree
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
            if let Some(pos) = self.interaction.caret_pos {
                self.interaction.caret_pos = Some(pos.min(max_len));
            }
            if let Some(anchor) = self.interaction.selection_anchor {
                self.interaction.selection_anchor = Some(anchor.min(max_len));
            }
        } else {
            self.interaction.caret_pos = None;
            self.interaction.selection_anchor = None;
            self.interaction.selection_all = false;
        }
        if let Some(ref open_key) = self.interaction.open_select_key
            && !self
                .tree
                .nodes
                .iter()
                .any(|n| !n.hidden && n.tag() == Some("select") && &n.focus_key == open_key)
        {
            self.interaction.open_select_key = None;
        }
        self.interaction.scroll_y = self
            .interaction
            .scroll_y
            .clamp(0.0, self.tree.max_scroll_y());
        self.interaction.elapsed_time = self.store.elapsed_time();
        self.renderer
            .set_uncontrolled(&self.uncontrolled_values, &self.uncontrolled_checked);
        self.renderer.render_frame(&self.tree, &self.interaction);
    }

    fn repaint_only(&mut self) {
        self.renderer
            .set_uncontrolled(&self.uncontrolled_values, &self.uncontrolled_checked);
        self.renderer.render_frame(&self.tree, &self.interaction);
    }

    /// Update the HiDPI scale factor, re-layout, and re-render.
    pub fn set_scale_factor(&mut self, scale: f32) {
        self.scale_factor = scale.max(0.5);
        self.renderer.set_scale_factor(self.scale_factor);
        self.render();
    }

    /// Advance the animation clock by `dt_secs`, run `use_frame` callbacks, and re-render.
    pub fn advance_time(&mut self, dt_secs: f32) {
        self.store.advance_time(dt_secs);
        self.interaction.elapsed_time = self.store.elapsed_time();
        self.render();
    }

    /// Active GPU backend name (`"wgpu"` or `"software-3d"`).
    pub fn gpu_backend_name(&self) -> &'static str {
        self.renderer.gpu_backend_name()
    }

    /// Detailed metadata for the selected GPU adapter (or software fallback).
    pub fn gpu_adapter_info(&self) -> crate::gpu::GpuAdapterInfo {
        self.renderer.gpu_adapter_info()
    }

    pub fn width(&self) -> u32 {
        self.renderer.width()
    }

    pub fn height(&self) -> u32 {
        self.renderer.height()
    }

    pub fn pixels(&self) -> &[u8] {
        self.renderer.pixels()
    }

    pub fn layout_node_count(&self) -> usize {
        self.tree.node_count()
    }

    pub fn text_content(&self) -> Vec<String> {
        self.tree.text_content()
    }

    pub fn current_path(&self) -> String {
        self.store.router().current_path()
    }

    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    pub fn set_clipboard(&mut self, text: &str) {
        self.clipboard = text.to_string();
    }

    /// Expose the current interaction state for inspection in tests.
    pub fn interaction_state(&self) -> &InteractionState {
        &self.interaction
    }

    pub fn navigate(&mut self, path: &str) {
        self.store.router().push(path);
        self.render();
    }

    fn apply_hover_hit(&mut self, hit: Option<usize>) {
        if self.interaction.hovered_node != hit {
            let old_hit = self.interaction.hovered_node;
            self.interaction.hovered_node = hit;
            let (leave_cbs, enter_cbs) = collect_hover_transitions(&self.tree, old_hit, hit);
            for cb in leave_cbs {
                cb();
            }
            for cb in enter_cbs {
                cb();
            }
        }
    }

    /// Update pointer position and hover state at logical coordinates `(x, y)`, then re-render.
    pub fn hover_at(&mut self, x: f32, y: f32) {
        self.interaction.mouse_pos = (x, y);
        let hit = self.tree.hit_test(x, y, self.interaction.scroll_y);
        self.apply_hover_hit(hit);
        if self.store.is_dirty() {
            self.render();
        } else {
            self.repaint_only();
        }
    }

    /// Scroll vertically by `delta_y` logical pixels (clamped to `[0, max_scroll_y]`),
    /// update hover state at the current pointer position, and re-render.
    pub fn scroll(&mut self, delta_y: f32) {
        self.interaction.scroll_y =
            (self.interaction.scroll_y + delta_y).clamp(0.0, self.tree.max_scroll_y());
        let hit = self.tree.hit_test(
            self.interaction.mouse_pos.0,
            self.interaction.mouse_pos.1,
            self.interaction.scroll_y,
        );
        self.apply_hover_hit(hit);
        if self.store.is_dirty() {
            self.render();
        } else {
            self.repaint_only();
        }
    }

    /// Scroll at logical coordinates `(x, y)` by `(dx, dy)` logical pixels, targeting the nearest
    /// scrollable ancestor (`Overflow::Scroll | Overflow::Auto`) with remaining room, falling back
    /// to root `scroll_y`.
    pub fn scroll_at(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        self.interaction.mouse_pos = (x, y);
        let mut consumed = None;
        let mut cur = self.tree.hit_test(x, y, self.interaction.scroll_y);
        while let Some(id) = cur {
            let node = &self.tree.nodes[id];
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

        if let Some((key, offsets, on_scroll)) = consumed {
            self.interaction.node_scrolls.insert(key, offsets);
            if let Some(cb) = on_scroll {
                cb(offsets.0, offsets.1);
            }
            self.render();
            let hit = self.tree.hit_test(x, y, self.interaction.scroll_y);
            self.apply_hover_hit(hit);
            if self.store.is_dirty() {
                self.render();
            } else {
                self.repaint_only();
            }
        } else {
            self.scroll(dy);
        }
    }

    /// Resize the headless viewport and re-layout/re-render the frame.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.renderer.resize(width.max(1), height.max(1));
        self.render();
    }

    fn input_char_len(&self, focus_key: &str) -> usize {
        self.tree
            .nodes
            .iter()
            .find(|n| !n.hidden && n.focus_key == focus_key)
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

    fn set_focus(&mut self, next_focus: Option<String>) -> bool {
        if self.interaction.focused_key == next_focus {
            return false;
        }
        let blur_cb = self.interaction.focused_key.as_deref().and_then(|fk| {
            self.tree
                .nodes
                .iter()
                .find(|n| !n.hidden && !n.disabled && n.focus_key == fk)
                .and_then(|n| n.on_blur.clone())
        });
        let next_node = next_focus.as_deref().and_then(|fk| {
            self.tree
                .nodes
                .iter()
                .find(|n| !n.hidden && !n.disabled && n.focus_key == fk)
        });
        let focus_cb = next_node.and_then(|n| n.on_focus.clone());
        let next_is_input = next_node.is_some_and(|n| n.is_input());

        if self.interaction.open_select_key.as_deref() != next_focus.as_deref() {
            self.interaction.open_select_key = None;
        }
        self.interaction.focused_key = next_focus.clone();
        self.interaction.selection_anchor = None;
        self.interaction.selection_all = false;
        if let Some(ref fk) = next_focus
            && next_is_input
        {
            self.interaction.caret_pos = Some(self.input_char_len(fk));
        } else {
            self.interaction.caret_pos = None;
        }

        if let Some(cb) = blur_cb {
            cb();
        }
        if let Some(cb) = focus_cb {
            cb();
        }
        true
    }

    fn cycle_focus(&mut self, reverse: bool) -> bool {
        let mut focusables = Vec::new();
        if let Some(root) = self.tree.root {
            collect_focusable_keys(&self.tree, root, &mut focusables);
        }
        if focusables.is_empty() {
            return false;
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
        self.set_focus(Some(focusables[next_idx].clone()));
        if self.store.is_dirty() {
            self.render();
        } else {
            self.repaint_only();
        }
        true
    }

    /// Cycle focus backward (`Shift+Tab`).
    pub fn press_shift_tab(&mut self) -> bool {
        self.cycle_focus(true)
    }

    /// Click at logical coordinates `(x, y)`, resolving the topmost interactive ancestor.
    /// Returns `true` if an enabled interactive element, input, `<select>` option, or form control
    /// was activated.
    pub fn click_at(&mut self, x: f32, y: f32) -> bool {
        self.interaction.mouse_pos = (x, y);

        // First check if an open <select> dropdown menu is clicked.
        if let Some(open_key) = self.interaction.open_select_key.clone() {
            let mut option_selection = None;
            let mut inside_select = false;
            if let Some(sel) = self
                .tree
                .nodes
                .iter()
                .find(|n| !n.hidden && n.tag() == Some("select") && n.focus_key == open_key)
            {
                let (sx, sy) = node_screen_origin(&self.tree, sel.id, self.interaction.scroll_y);
                inside_select = x >= sx && x <= sx + sel.width && y >= sy && y <= sy + sel.height;
                let options = collect_select_options(&self.tree, sel.id);
                if !options.is_empty() {
                    let drop = select_dropdown_rect(
                        &self.tree,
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
                if self.store.is_dirty() {
                    self.render();
                } else {
                    self.repaint_only();
                }
                return true;
            } else if !inside_select {
                self.interaction.open_select_key = None;
            }
        }

        let hit = self.tree.hit_test(x, y, self.interaction.scroll_y);
        let mouse_down_cb = find_ancestor_callback(&self.tree, hit, |n| n.on_mouse_down.clone());
        let mouse_up_cb = find_ancestor_callback(&self.tree, hit, |n| n.on_mouse_up.clone());
        let has_pointer_cb = mouse_down_cb.is_some() || mouse_up_cb.is_some();

        let target = hit.and_then(|id| {
            let mut cur = Some(id);
            while let Some(nid) = cur {
                let n = &self.tree.nodes[nid];
                if !n.hidden {
                    let is_select = n.tag() == Some("select");
                    let is_summary_toggle = n.tag() == Some("summary")
                        && n.parent
                            .and_then(|pid| self.tree.nodes.get(pid))
                            .is_some_and(|p| p.tag() == Some("details"));
                    let is_disabled_control =
                        n.disabled && (n.tag() == Some("button") || n.is_input() || is_select);
                    if is_disabled_control
                        || n.on_click.is_some()
                        || n.is_input()
                        || is_select
                        || is_summary_toggle
                        || self.tree.should_submit_form(nid)
                        || n.tab_index.is_some_and(|t| t >= 0)
                    {
                        return Some(nid);
                    }
                }
                cur = n.parent;
            }
            None
        });
        if let Some(cb) = mouse_down_cb {
            cb();
        }
        if let Some(cb) = mouse_up_cb {
            cb();
        }
        let Some(target_id) = target else {
            let changed = self.set_focus(None);
            if self.store.is_dirty() {
                self.render();
            } else if changed {
                self.repaint_only();
            }
            return has_pointer_cb;
        };
        let activated = self.activate_node_at(target_id, Some((x, y)));
        activated || has_pointer_cb
    }

    /// Dispatch a double-click at logical coordinates `(x, y)` to the topmost enabled ancestor
    /// with an `on_double_click` callback.
    pub fn double_click_at(&mut self, x: f32, y: f32) -> bool {
        self.interaction.mouse_pos = (x, y);
        let hit = self.tree.hit_test(x, y, self.interaction.scroll_y);
        let Some(cb) = find_ancestor_callback(&self.tree, hit, |n| n.on_double_click.clone())
        else {
            return false;
        };
        cb();
        if self.store.is_dirty() {
            self.render();
        }
        true
    }

    /// Dispatch a DOM key-up event (e.g. `"Enter"`, `"a"`) to the currently focused element.
    pub fn release_key(&mut self, key: &str) -> bool {
        let on_key_up = self.interaction.focused_key.as_ref().and_then(|fk| {
            let node = self
                .tree
                .nodes
                .iter()
                .find(|n| !n.hidden && !n.disabled && &n.focus_key == fk)?;
            node.on_key_up.clone()
        });
        let Some(cb) = on_key_up else {
            return false;
        };
        cb(key.to_string());
        if self.store.is_dirty() {
            self.render();
        }
        true
    }

    fn sync_input_scroll(&mut self, fk: &str, value: &str, caret: usize) {
        if let Some(node) = self
            .tree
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

    /// Dispatch a DOM key name (e.g. `"Enter"`, `"Escape"`, `"Tab"`, `"Shift+Tab"`, `"Backspace"`,
    /// `"a"`) to the currently focused element and handle input editing / focus cycling / control
    /// activation.
    pub fn press_key(&mut self, key: &str) -> bool {
        if key == "Shift+Tab" {
            return self.cycle_focus(true);
        }
        self.press_key_with_modifiers(key, false, false)
    }

    /// Dispatch a DOM key name with explicit `shift` and `ctrl_or_cmd` modifiers for selection
    /// ranges (`Shift+Arrow*`, `Shift+Home`, `Shift+End`) and clipboard/select-all shortcuts
    /// (`Ctrl/Cmd+A/C/X/V`).
    pub fn press_key_with_modifiers(&mut self, key: &str, shift: bool, ctrl_or_cmd: bool) -> bool {
        if key == "Shift+Tab" || (key == "Tab" && shift) {
            return self.cycle_focus(true);
        }

        if key == "Escape" && self.interaction.open_select_key.take().is_some() {
            self.repaint_only();
            return true;
        }

        let focused_key = self.interaction.focused_key.clone();
        let focused_info = focused_key.as_ref().and_then(|fk| {
            let node = self
                .tree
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
            let submit = if self.tree.should_submit_form(node.id) || node.is_input() {
                self.tree
                    .find_enclosing_form(node.id)
                    .and_then(|fid| self.tree.nodes[fid].on_submit.clone())
            } else {
                None
            };
            Some((
                node.id,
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

        if let Some((_, Some(cb), ..)) = &focused_info {
            cb(key.to_string());
        }

        if key == "Tab" {
            return self.cycle_focus(false);
        }

        let Some(fk) = focused_key else {
            return false;
        };
        let Some((
            node_id,
            on_key_down_cb,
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
            return false;
        };

        let mut handled = on_key_down_cb.is_some();
        let is_textarea = tag.as_deref() == Some("textarea");

        if tag.as_deref() == Some("button") && (key == "Enter" || key == " ") {
            if let Some(cb) = on_click_cb {
                cb();
            }
            if let Some(cb) = on_submit_cb {
                cb();
            }
            handled = true;
        } else if tag.as_deref() == Some("a") && key == "Enter" {
            if let Some(cb) = on_click_cb {
                cb();
            }
            handled = true;
        } else if tag.as_deref() == Some("select") && (key == "Enter" || key == " ") {
            if self.interaction.open_select_key.as_deref() == Some(fk.as_str()) {
                self.interaction.open_select_key = None;
            } else {
                self.interaction.open_select_key = Some(fk);
            }
            handled = true;
        } else if is_checkbox && key == " " {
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
            handled = true;
        } else if is_radio && key == " " {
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
            handled = true;
        } else if is_input {
            let char_len = current_val.chars().count();
            let caret = self.interaction.caret_pos.unwrap_or(char_len).min(char_len);
            self.interaction.caret_pos = Some(caret);

            if ctrl_or_cmd {
                if key.eq_ignore_ascii_case("a") {
                    self.interaction.selection_all = true;
                    self.interaction.selection_anchor = None;
                    handled = true;
                } else if key.eq_ignore_ascii_case("c") {
                    if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                        let sb = char_to_byte_idx(&current_val, s);
                        let eb = char_to_byte_idx(&current_val, e);
                        self.clipboard = current_val[sb..eb].to_string();
                    }
                    handled = true;
                } else if key.eq_ignore_ascii_case("x") {
                    if let Some((s, e)) = active_selection_range(&self.interaction, char_len) {
                        let mut next = current_val;
                        let sb = char_to_byte_idx(&next, s);
                        let eb = char_to_byte_idx(&next, e);
                        self.clipboard = next[sb..eb].to_string();
                        next.replace_range(sb..eb, "");
                        self.interaction.selection_anchor = None;
                        self.interaction.selection_all = false;
                        self.interaction.caret_pos = Some(s);
                        self.sync_input_scroll(&fk, &next, s);
                        if is_uncontrolled {
                            self.uncontrolled_values.insert(fk, next.clone());
                        }
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                    }
                    handled = true;
                } else if key.eq_ignore_ascii_case("v") {
                    let inserted = sanitize_paste_text(&self.clipboard, is_textarea);
                    if !inserted.is_empty() {
                        let mut next = current_val;
                        let inserted_chars = inserted.chars().count();
                        let next_caret = if let Some((s, e)) =
                            active_selection_range(&self.interaction, char_len)
                        {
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
                        self.interaction.caret_pos = Some(next_caret);
                        self.sync_input_scroll(&fk, &next, next_caret);
                        if is_uncontrolled {
                            self.uncontrolled_values.insert(fk, next.clone());
                        }
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                    }
                    handled = true;
                }
            } else {
                let apply_move = |this: &mut Self, next_caret: usize| {
                    if shift {
                        if this.interaction.selection_all {
                            this.interaction.selection_anchor = Some(0);
                            this.interaction.selection_all = false;
                        } else if this.interaction.selection_anchor.is_none() {
                            this.interaction.selection_anchor = Some(caret);
                        }
                        if this.interaction.selection_anchor == Some(next_caret) {
                            this.interaction.selection_anchor = None;
                        }
                    } else {
                        this.interaction.selection_anchor = None;
                        this.interaction.selection_all = false;
                    }
                    this.interaction.caret_pos = Some(next_caret);
                    this.sync_input_scroll(&fk, &current_val, next_caret);
                };

                match key {
                    "Escape" => {
                        self.set_focus(None);
                        handled = true;
                    }
                    "ArrowLeft" => {
                        let next_caret = if !shift
                            && let Some((s, _)) =
                                active_selection_range(&self.interaction, char_len)
                        {
                            s
                        } else {
                            caret.saturating_sub(1)
                        };
                        apply_move(self, next_caret);
                        handled = true;
                    }
                    "ArrowRight" => {
                        let next_caret = if !shift
                            && let Some((_, e)) =
                                active_selection_range(&self.interaction, char_len)
                        {
                            e
                        } else {
                            (caret + 1).min(char_len)
                        };
                        apply_move(self, next_caret);
                        handled = true;
                    }
                    "ArrowUp" if is_textarea => {
                        let next_caret = self
                            .tree
                            .nodes
                            .get(node_id)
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
                        apply_move(self, next_caret);
                        handled = true;
                    }
                    "ArrowDown" if is_textarea => {
                        let next_caret = self
                            .tree
                            .nodes
                            .get(node_id)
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
                        apply_move(self, next_caret);
                        handled = true;
                    }
                    "Home" => {
                        apply_move(self, 0);
                        handled = true;
                    }
                    "End" => {
                        apply_move(self, char_len);
                        handled = true;
                    }
                    "Enter" => {
                        if is_textarea {
                            let mut next = current_val;
                            let next_caret = if let Some((s, e)) =
                                active_selection_range(&self.interaction, char_len)
                            {
                                let sb = char_to_byte_idx(&next, s);
                                let eb = char_to_byte_idx(&next, e);
                                next.replace_range(sb..eb, "\n");
                                s + 1
                            } else {
                                let byte_idx = char_to_byte_idx(&next, caret);
                                next.insert(byte_idx, '\n');
                                caret + 1
                            };
                            self.interaction.selection_anchor = None;
                            self.interaction.selection_all = false;
                            self.interaction.caret_pos = Some(next_caret);
                            self.sync_input_scroll(&fk, &next, next_caret);
                            if is_uncontrolled {
                                self.uncontrolled_values.insert(fk, next.clone());
                            }
                            if let Some(cb) = on_change_cb {
                                cb(next);
                            }
                        } else if let Some(cb) = on_submit_cb {
                            cb();
                        }
                        handled = true;
                    }
                    "Backspace" => {
                        let mut next = current_val;
                        let mut changed = false;
                        let next_caret = if let Some((s, e)) =
                            active_selection_range(&self.interaction, char_len)
                        {
                            let sb = char_to_byte_idx(&next, s);
                            let eb = char_to_byte_idx(&next, e);
                            next.replace_range(sb..eb, "");
                            changed = true;
                            s
                        } else if caret > 0 {
                            let start = char_to_byte_idx(&next, caret - 1);
                            let end = char_to_byte_idx(&next, caret);
                            next.replace_range(start..end, "");
                            changed = true;
                            caret - 1
                        } else {
                            caret
                        };
                        self.interaction.selection_anchor = None;
                        self.interaction.selection_all = false;
                        self.interaction.caret_pos = Some(next_caret);
                        self.sync_input_scroll(&fk, &next, next_caret);
                        if changed {
                            if is_uncontrolled {
                                self.uncontrolled_values.insert(fk, next.clone());
                            }
                            if let Some(cb) = on_change_cb {
                                cb(next);
                            }
                        }
                        handled = true;
                    }
                    "Delete" => {
                        let mut next = current_val;
                        let mut changed = false;
                        let next_caret = if let Some((s, e)) =
                            active_selection_range(&self.interaction, char_len)
                        {
                            let sb = char_to_byte_idx(&next, s);
                            let eb = char_to_byte_idx(&next, e);
                            next.replace_range(sb..eb, "");
                            changed = true;
                            s
                        } else if caret < char_len {
                            let start = char_to_byte_idx(&next, caret);
                            let end = char_to_byte_idx(&next, caret + 1);
                            next.replace_range(start..end, "");
                            changed = true;
                            caret
                        } else {
                            caret
                        };
                        self.interaction.selection_anchor = None;
                        self.interaction.selection_all = false;
                        self.interaction.caret_pos = Some(next_caret);
                        self.sync_input_scroll(&fk, &next, next_caret);
                        if changed {
                            if is_uncontrolled {
                                self.uncontrolled_values.insert(fk, next.clone());
                            }
                            if let Some(cb) = on_change_cb {
                                cb(next);
                            }
                        }
                        handled = true;
                    }
                    _ => {
                        let mut chars = key.chars();
                        if let (Some(ch), None) = (chars.next(), chars.next())
                            && !ch.is_control()
                        {
                            let mut next = current_val;
                            let inserted = ch.to_string();
                            let next_caret = if let Some((s, e)) =
                                active_selection_range(&self.interaction, char_len)
                            {
                                let sb = char_to_byte_idx(&next, s);
                                let eb = char_to_byte_idx(&next, e);
                                next.replace_range(sb..eb, &inserted);
                                s + 1
                            } else {
                                let byte_idx = char_to_byte_idx(&next, caret);
                                next.insert(byte_idx, ch);
                                caret + 1
                            };
                            self.interaction.selection_anchor = None;
                            self.interaction.selection_all = false;
                            self.interaction.caret_pos = Some(next_caret);
                            self.sync_input_scroll(&fk, &next, next_caret);
                            if is_uncontrolled {
                                self.uncontrolled_values.insert(fk, next.clone());
                            }
                            if let Some(cb) = on_change_cb {
                                cb(next);
                            }
                            handled = true;
                        }
                    }
                }
            }
        }

        if self.store.is_dirty() {
            self.render();
        } else if handled {
            self.repaint_only();
        }
        handled
    }

    /// Find visible text matching `needle`, resolve the nearest clickable ancestor (supporting
    /// `on_click`, `<Link>` navigation, and `<button type="submit">` inside `<form>`), invoke it,
    /// and re-render if state, route, or focus changed.
    pub fn click_text(&mut self, needle: &str) -> bool {
        let Some(text_node_id) = self.tree.find_node_by_text(needle) else {
            return false;
        };
        let Some(target_id) = self.tree.find_interactive_ancestor(text_node_id) else {
            return false;
        };
        self.activate_node_at(target_id, None)
    }

    fn activate_node_at(&mut self, target_id: usize, click_pos: Option<(f32, f32)>) -> bool {
        let (on_click, on_submit, focus_key, control_action, summary_toggle, input_caret_click) = {
            let node = &self.tree.nodes[target_id];
            if node.disabled {
                return false;
            }
            let click_cb = node.on_click.clone();
            let submit_cb = if self.tree.should_submit_form(target_id) {
                self.tree
                    .find_enclosing_form(target_id)
                    .and_then(|fid| self.tree.nodes[fid].on_submit.clone())
            } else {
                None
            };
            let is_select = node.tag() == Some("select");
            let is_focusable = node.is_input()
                || is_select
                || matches!(node.tag(), Some("button" | "a"))
                || node.tab_index.is_some_and(|t| t >= 0);
            let focus = is_focusable.then(|| node.focus_key.clone());
            let summary_toggle = if node.tag() == Some("summary") {
                node.parent
                    .and_then(|pid| self.tree.nodes.get(pid))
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
            let input_caret_click = if let Some((x, y)) = click_pos
                && node.is_input()
                && !is_checkbox_node(node)
                && !is_radio_node(node)
                && !is_range_node(node)
            {
                let (sx, sy) = node_screen_origin(&self.tree, target_id, self.interaction.scroll_y);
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
                Some((node.focus_key.clone(), caret, val.to_string()))
            } else {
                None
            };

            let action = if is_checkbox_node(node) {
                let cur = effective_checked(node, &self.uncontrolled_checked);
                let next = !cur;
                Some(HeadlessControlAction::Checkbox {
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
                Some(HeadlessControlAction::Radio {
                    fk: node.focus_key.clone(),
                    is_uncontrolled: node.checked.is_none(),
                    val,
                    on_change_checked: node.on_change_checked.clone(),
                    on_change: node.on_change.clone(),
                })
            } else if is_range_node(node) {
                if let Some((x, _)) = click_pos {
                    let (min, max, _, step) = parse_range_params(node);
                    let (sx, _) =
                        node_screen_origin(&self.tree, target_id, self.interaction.scroll_y);
                    let thumb_r = 8.0_f32.min(node.height * 0.48);
                    let travel = (node.width - thumb_r * 2.0).max(1.0);
                    let ratio = ((x - (sx + thumb_r)) / travel).clamp(0.0, 1.0);
                    let raw = min + ratio * (max - min);
                    let val = match step {
                        Some(s) if s > 0.0 => (min + ((raw - min) / s).round() * s).clamp(min, max),
                        _ => raw.clamp(min, max),
                    };
                    Some(HeadlessControlAction::Range {
                        fk: node.focus_key.clone(),
                        is_uncontrolled: node.input_value.is_none(),
                        formatted: format_range_value(val),
                        on_change: node.on_change.clone(),
                    })
                } else {
                    None
                }
            } else if is_select {
                Some(HeadlessControlAction::SelectToggle {
                    fk: node.focus_key.clone(),
                })
            } else {
                None
            };

            (
                click_cb,
                submit_cb,
                focus,
                action,
                summary_toggle,
                input_caret_click,
            )
        };

        if on_click.is_none()
            && on_submit.is_none()
            && focus_key.is_none()
            && control_action.is_none()
            && summary_toggle.is_none()
        {
            return false;
        }
        let focus_changed = self.set_focus(focus_key);
        let mut control_dirty = false;
        let mut layout_dirty = false;
        if let Some((fk, caret, val)) = input_caret_click {
            self.interaction.caret_pos = Some(caret);
            self.interaction.selection_anchor = None;
            self.interaction.selection_all = false;
            self.sync_input_scroll(&fk, &val, caret);
            control_dirty = true;
        }
        if let Some((details_fk, next_open)) = summary_toggle {
            self.interaction.details_open.insert(details_fk, next_open);
            layout_dirty = true;
        }
        if let Some(action) = control_action {
            control_dirty = true;
            match action {
                HeadlessControlAction::Checkbox {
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
                }
                HeadlessControlAction::Radio {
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
                }
                HeadlessControlAction::Range {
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
                }
                HeadlessControlAction::SelectToggle { fk } => {
                    if self.interaction.open_select_key.as_deref() == Some(fk.as_str()) {
                        self.interaction.open_select_key = None;
                    } else {
                        self.interaction.open_select_key = Some(fk);
                    }
                }
            }
        }
        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if layout_dirty || self.store.is_dirty() {
            self.render();
        } else if focus_changed || control_dirty {
            self.repaint_only();
        }
        true
    }

    /// Locate an `<input>` or `<textarea>` matching `placeholder_hint` (by placeholder, `name`,
    /// `aria-label`, or `id`, case-insensitively), focus it, fire `on_change(value)`, and re-render.
    pub fn set_input_value(&mut self, placeholder_hint: &str, value: &str) -> bool {
        let needle = placeholder_hint.trim().to_ascii_lowercase();
        let target = self.tree.nodes.iter().find(|node| {
            if node.hidden || !node.is_input() || node.disabled {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            let haystacks = [
                node.placeholder.as_deref(),
                node.attrs.get("name").map(String::as_str),
                node.attrs.get("aria-label").map(String::as_str),
                node.attrs.get("id").map(String::as_str),
            ];
            haystacks
                .into_iter()
                .flatten()
                .any(|h| h.to_ascii_lowercase().contains(&needle))
        });

        let Some(node) = target else {
            return false;
        };
        let fk = node.focus_key.clone();
        let is_uncontrolled = node.input_value.is_none();
        let on_change = node.on_change.clone();
        self.set_focus(Some(fk.clone()));
        self.interaction.caret_pos = Some(value.chars().count());
        self.interaction.selection_anchor = None;
        self.interaction.selection_all = false;
        self.sync_input_scroll(&fk, value, value.chars().count());
        if is_uncontrolled {
            self.uncontrolled_values.insert(fk, value.to_string());
        }
        if let Some(cb) = on_change {
            cb(value.to_string());
        }
        self.render();
        true
    }

    /// Submit the focused input's enclosing `<form>`, or the first visible `<form>` with an
    /// `on_submit` handler, then re-render.
    pub fn submit_form(&mut self) -> bool {
        let form_from_focus = self
            .interaction
            .focused_key
            .as_deref()
            .and_then(|fk| {
                self.tree
                    .nodes
                    .iter()
                    .find(|n| !n.hidden && n.focus_key == fk)
            })
            .and_then(|n| self.tree.find_enclosing_form(n.id));

        let form_id = form_from_focus.or_else(|| {
            self.tree
                .nodes
                .iter()
                .find(|n| !n.hidden && n.tag() == Some("form") && n.on_submit.is_some())
                .map(|n| n.id)
        });

        let Some(fid) = form_id else {
            return false;
        };
        let Some(cb) = self.tree.nodes[fid].on_submit.clone() else {
            return false;
        };
        cb();
        self.render();
        true
    }
}

enum HeadlessControlAction {
    Checkbox {
        fk: String,
        is_uncontrolled: bool,
        next: bool,
        on_change_checked: Option<std::sync::Arc<dyn Fn(bool) + Send + Sync>>,
        on_change: Option<std::sync::Arc<dyn Fn(String) + Send + Sync>>,
    },
    Radio {
        fk: String,
        is_uncontrolled: bool,
        val: String,
        on_change_checked: Option<std::sync::Arc<dyn Fn(bool) + Send + Sync>>,
        on_change: Option<std::sync::Arc<dyn Fn(String) + Send + Sync>>,
    },
    Range {
        fk: String,
        is_uncontrolled: bool,
        formatted: String,
        on_change: Option<std::sync::Arc<dyn Fn(String) + Send + Sync>>,
    },
    SelectToggle {
        fk: String,
    },
}

fn collect_focusable_keys(tree: &LayoutTree, node_id: usize, out: &mut Vec<String>) {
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
        collect_focusable_keys(tree, child, out);
    }
}
