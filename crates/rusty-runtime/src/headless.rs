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

    /// Find visible text matching `needle`, resolve the nearest clickable ancestor (supporting
    /// `on_click`, `<Link>` navigation, and `<button type="submit">` inside `<form>`), invoke it,
    /// and re-render if state or route changed.
    pub fn click_text(&mut self, needle: &str) -> bool {
        let Some(text_node_id) = self.tree.find_node_by_text(needle) else {
            return false;
        };
        let Some(target_id) = self.tree.find_interactive_ancestor(text_node_id) else {
            return false;
        };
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
        self.interaction.focused_key = focus_key;
        if let Some(cb) = on_click {
            cb();
        }
        if let Some(cb) = on_submit {
            cb();
        }
        if self.store.is_dirty() {
            self.render();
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
