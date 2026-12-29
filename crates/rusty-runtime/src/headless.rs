use crate::AppConfig;
use crate::hooks::{Cx, HookStore};
use crate::layout::{LayoutTree, compute_layout};
use crate::renderer::{InteractionState, Renderer, SkiaSoftwareRenderer};
use crate::vdom::VNode;

const MAX_RENDER_SETTLE_PASSES: usize = 16;

/// Display-free test harness that executes hooks, routing, Taffy layout, and software rendering.
pub struct HeadlessApp {
    root: Box<dyn Fn(&mut Cx) -> VNode + Send + Sync + 'static>,
    store: HookStore,
    renderer: SkiaSoftwareRenderer,
    tree: LayoutTree,
    interaction: InteractionState,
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
        self.tree = compute_layout(
            &vnode,
            self.renderer.width() as f32,
            self.renderer.height() as f32,
            self.renderer.font_engine(),
        );
        self.interaction.scroll_y = self
            .interaction
            .scroll_y
            .clamp(0.0, self.tree.max_scroll_y());
        self.interaction.elapsed_time = self.store.elapsed_time();
        self.renderer.render_frame(&self.tree, &self.interaction);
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

    pub fn navigate(&mut self, path: &str) {
        self.store.router().push(path);
        self.render();
    }

    /// Update pointer position and hover state at logical coordinates `(x, y)`, then re-render.
    pub fn hover_at(&mut self, x: f32, y: f32) {
        self.interaction.mouse_pos = (x, y);
        self.interaction.hovered_node = self.tree.hit_test(x, y, self.interaction.scroll_y);
        self.renderer.render_frame(&self.tree, &self.interaction);
    }

    /// Scroll vertically by `delta_y` logical pixels (clamped to `[0, max_scroll_y]`),
    /// update hover state at the current pointer position, and re-render.
    pub fn scroll(&mut self, delta_y: f32) {
        self.interaction.scroll_y =
            (self.interaction.scroll_y + delta_y).clamp(0.0, self.tree.max_scroll_y());
        self.interaction.hovered_node = self.tree.hit_test(
            self.interaction.mouse_pos.0,
            self.interaction.mouse_pos.1,
            self.interaction.scroll_y,
        );
        self.renderer.render_frame(&self.tree, &self.interaction);
    }

    /// Resize the headless viewport and re-layout/re-render the frame.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.renderer.resize(width.max(1), height.max(1));
        self.render();
    }

    /// Click at logical coordinates `(x, y)`, resolving the topmost interactive ancestor.
    /// Returns `true` if an enabled interactive element or input was activated.
    pub fn click_at(&mut self, x: f32, y: f32) -> bool {
        self.interaction.mouse_pos = (x, y);
        let hit = self.tree.hit_test(x, y, self.interaction.scroll_y);
        let Some(target_id) = hit.and_then(|id| self.tree.find_interactive_ancestor(id)) else {
            let changed = self.interaction.focused_key.take().is_some();
            if changed {
                self.interaction.caret_pos = None;
                self.interaction.selection_all = false;
                self.renderer.render_frame(&self.tree, &self.interaction);
            }
            return false;
        };
        self.activate_node(target_id)
    }

    /// Dispatch a DOM key name (e.g. `"Enter"`, `"Escape"`, `"Tab"`, `"Backspace"`, `"a"`)
    /// to the currently focused element and handle basic input editing / focus cycling.
    pub fn press_key(&mut self, key: &str) -> bool {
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
            let submit = self
                .tree
                .find_enclosing_form(node.id)
                .and_then(|fid| self.tree.nodes[fid].on_submit.clone());
            Some((
                node.on_key_down.clone(),
                node.on_change.clone(),
                node.input_value.clone().unwrap_or_default(),
                submit,
                node.is_input(),
                node.tag() == Some("textarea"),
            ))
        });

        if let Some((Some(cb), ..)) = &focused_info {
            cb(key.to_string());
        }

        if key == "Tab" {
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
                Some(idx) => (idx + 1) % focusables.len(),
                None => 0,
            };
            self.interaction.focused_key = Some(focusables[next_idx].clone());
            self.interaction.caret_pos = None;
            self.interaction.selection_all = false;
            if self.store.is_dirty() {
                self.render();
            } else {
                self.renderer.render_frame(&self.tree, &self.interaction);
            }
            return true;
        }

        let Some((on_key_down_cb, on_change_cb, current_val, on_submit_cb, is_input, is_textarea)) =
            focused_info
        else {
            return false;
        };

        let mut handled = on_key_down_cb.is_some();
        if is_input {
            let char_len = current_val.chars().count();
            let caret = self.interaction.caret_pos.unwrap_or(char_len).min(char_len);
            match key {
                "Escape" => {
                    self.interaction.focused_key = None;
                    self.interaction.caret_pos = None;
                    self.interaction.selection_all = false;
                    handled = true;
                }
                "ArrowLeft" => {
                    self.interaction.caret_pos = Some(caret.saturating_sub(1));
                    self.interaction.selection_all = false;
                    handled = true;
                }
                "ArrowRight" => {
                    self.interaction.caret_pos = Some((caret + 1).min(char_len));
                    self.interaction.selection_all = false;
                    handled = true;
                }
                "Home" => {
                    self.interaction.caret_pos = Some(0);
                    self.interaction.selection_all = false;
                    handled = true;
                }
                "End" => {
                    self.interaction.caret_pos = Some(char_len);
                    self.interaction.selection_all = false;
                    handled = true;
                }
                "Enter" => {
                    if is_textarea {
                        let mut next = current_val;
                        let byte_idx = next
                            .char_indices()
                            .nth(caret)
                            .map(|(i, _)| i)
                            .unwrap_or(next.len());
                        next.insert(byte_idx, '\n');
                        self.interaction.caret_pos = Some(caret + 1);
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                    } else if let Some(cb) = on_submit_cb {
                        cb();
                    }
                    handled = true;
                }
                "Backspace" => {
                    if caret > 0 {
                        let mut next = current_val;
                        let start = next
                            .char_indices()
                            .nth(caret - 1)
                            .map(|(i, _)| i)
                            .unwrap_or(next.len());
                        let end = next
                            .char_indices()
                            .nth(caret)
                            .map(|(i, _)| i)
                            .unwrap_or(next.len());
                        next.replace_range(start..end, "");
                        self.interaction.caret_pos = Some(caret - 1);
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                    }
                    handled = true;
                }
                "Delete" => {
                    if caret < char_len {
                        let mut next = current_val;
                        let start = next
                            .char_indices()
                            .nth(caret)
                            .map(|(i, _)| i)
                            .unwrap_or(next.len());
                        let end = next
                            .char_indices()
                            .nth(caret + 1)
                            .map(|(i, _)| i)
                            .unwrap_or(next.len());
                        next.replace_range(start..end, "");
                        self.interaction.caret_pos = Some(caret);
                        if let Some(cb) = on_change_cb {
                            cb(next);
                        }
                    }
                    handled = true;
                }
                _ => {}
            }
        }

        if self.store.is_dirty() {
            self.render();
        } else if handled {
            self.renderer.render_frame(&self.tree, &self.interaction);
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
        self.activate_node(target_id)
    }

    fn activate_node(&mut self, target_id: usize) -> bool {
        let (on_click, on_submit, focus_key) = {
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
            let focus = node.is_input().then(|| node.focus_key.clone());
            (click_cb, submit_cb, focus)
        };

        if on_click.is_none() && on_submit.is_none() && focus_key.is_none() {
            return false;
        }
        let focus_changed = self.interaction.focused_key != focus_key;
        self.interaction.focused_key = focus_key;
        if focus_changed {
            self.interaction.caret_pos = None;
            self.interaction.selection_all = false;
        }
        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if self.store.is_dirty() {
            self.render();
        } else if focus_changed {
            self.renderer.render_frame(&self.tree, &self.interaction);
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
        let on_change = node.on_change.clone();
        self.interaction.focused_key = Some(node.focus_key.clone());
        self.interaction.caret_pos = Some(value.chars().count());
        self.interaction.selection_all = false;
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

fn collect_focusable_keys(tree: &LayoutTree, node_id: usize, out: &mut Vec<String>) {
    let Some(node) = tree.nodes.get(node_id) else {
        return;
    };
    if node.hidden || node.style.opacity.unwrap_or(1.0) <= 0.001 {
        return;
    }
    if !node.disabled && (node.is_input() || node.tag() == Some("button")) {
        out.push(node.focus_key.clone());
    }
    for &child in &node.children {
        collect_focusable_keys(tree, child, out);
    }
}
