use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use rusty_style::{Cursor, NativeStyle};

use crate::gpu::types::{Scene3D, WgslProgram};
use crate::hooks::Cx;
use crate::router::match_route;

pub use crate::gpu::types::GpuSurface;

/// Declarative native UI node produced by components.
#[allow(clippy::large_enum_variant)]
pub enum VNode {
    Element(VElement),
    Text(String),
    Fragment(Vec<VNode>),
    Empty,
}

impl fmt::Debug for VNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Element(el) => f.debug_tuple("Element").field(el).finish(),
            Self::Text(t) => f.debug_tuple("Text").field(t).finish(),
            Self::Fragment(children) => f.debug_tuple("Fragment").field(children).finish(),
            Self::Empty => f.write_str("Empty"),
        }
    }
}

impl From<ElementBuilder> for VNode {
    fn from(builder: ElementBuilder) -> Self {
        builder.build()
    }
}

impl From<String> for VNode {
    fn from(s: String) -> Self {
        VNode::Text(s)
    }
}

impl From<&str> for VNode {
    fn from(s: &str) -> Self {
        VNode::Text(s.to_string())
    }
}

/// Element node in the virtual tree.
pub struct VElement {
    pub tag: String,
    pub style: NativeStyle,
    pub attrs: HashMap<String, String>,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub input_type: Option<String>,
    pub disabled: bool,
    pub key: Option<String>,
    pub on_click: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_submit: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_key_down: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub gpu_surface: Option<GpuSurface>,
    pub children: Vec<VNode>,
}

impl fmt::Debug for VElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VElement")
            .field("tag", &self.tag)
            .field("value", &self.value)
            .field("placeholder", &self.placeholder)
            .field("input_type", &self.input_type)
            .field("disabled", &self.disabled)
            .field("key", &self.key)
            .field("gpu_surface", &self.gpu_surface.is_some())
            .field("children", &self.children)
            .finish()
    }
}

/// Fluent builder for constructing [`VNode::Element`] values.
pub struct ElementBuilder {
    elem: VElement,
}

impl ElementBuilder {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            elem: VElement {
                tag: tag.into(),
                style: NativeStyle::default(),
                attrs: HashMap::new(),
                value: None,
                placeholder: None,
                input_type: None,
                disabled: false,
                key: None,
                on_click: None,
                on_change: None,
                on_submit: None,
                on_key_down: None,
                gpu_surface: None,
                children: Vec::new(),
            },
        }
    }

    pub fn style(mut self, style: NativeStyle) -> Self {
        self.elem.style = style;
        self
    }

    pub fn merge_style(mut self, style: NativeStyle) -> Self {
        self.elem.style = self.elem.style.merge(&style);
        self
    }

    pub fn attr(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.elem.attrs.insert(key.into(), value.into());
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.elem.value = Some(value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.elem.placeholder = Some(placeholder.into());
        self
    }

    pub fn input_type(mut self, input_type: impl Into<String>) -> Self {
        self.elem.input_type = Some(input_type.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.elem.disabled = disabled;
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.elem.key = Some(key.into());
        self
    }

    pub fn on_click<F>(mut self, f: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.elem.on_click = Some(Arc::new(f));
        self
    }

    pub fn on_change<F>(mut self, f: F) -> Self
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        self.elem.on_change = Some(Arc::new(f));
        self
    }

    pub fn on_submit<F>(mut self, f: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.elem.on_submit = Some(Arc::new(f));
        self
    }

    pub fn on_key_down<F>(mut self, f: F) -> Self
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        self.elem.on_key_down = Some(Arc::new(f));
        self
    }

    pub fn gpu_surface(mut self, surface: GpuSurface) -> Self {
        self.elem.gpu_surface = Some(surface);
        self
    }

    pub fn child(mut self, child: impl Into<VNode>) -> Self {
        self.elem.children.push(child.into());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = VNode>) -> Self {
        self.elem.children.extend(children);
        self
    }

    pub fn build(self) -> VNode {
        VNode::Element(self.elem)
    }
}

/// Entry registered inside [`routes`].
pub struct RouteEntry {
    pub path: String,
    pub render: Box<dyn FnOnce(&mut Cx) -> VNode>,
}

/// Create a new [`ElementBuilder`] for the given HTML tag.
pub fn el(tag: impl Into<String>) -> ElementBuilder {
    ElementBuilder::new(tag)
}

/// Create a text [`VNode`].
pub fn text(content: impl Into<String>) -> VNode {
    VNode::Text(content.into())
}

/// Create a fragment grouping multiple sibling nodes without an extra wrapper box.
pub fn fragment(children: impl IntoIterator<Item = VNode>) -> VNode {
    VNode::Fragment(children.into_iter().collect())
}

/// Create an empty node that renders nothing.
pub fn empty() -> VNode {
    VNode::Empty
}

/// Router wrapper component. Routing state lives in [`crate::hooks::HookStore`], so this
/// groups its children into a fragment.
pub fn router(children: impl IntoIterator<Item = VNode>) -> VNode {
    fragment(children)
}

/// Declare a route entry rendered only when its pattern matches the current pathname.
pub fn route<F>(path: impl Into<String>, render: F) -> RouteEntry
where
    F: FnOnce(&mut Cx) -> VNode + 'static,
{
    RouteEntry {
        path: path.into(),
        render: Box::new(render),
    }
}

/// Match the current location against `entries` in order, invoking only the first matching
/// route closure with its extracted route parameters active on `cx`.
pub fn routes(cx: &mut Cx, entries: Vec<RouteEntry>) -> VNode {
    let pathname = cx.use_location().pathname;
    for entry in entries {
        if let Some(params) = match_route(&entry.path, &pathname) {
            return cx.with_params(params, entry.render);
        }
    }
    empty()
}

/// Navigation link element that pushes `to` onto router history when clicked.
pub fn link(
    cx: &mut Cx,
    to: impl Into<String>,
    mut style: NativeStyle,
    children: impl IntoIterator<Item = VNode>,
) -> VNode {
    let target = to.into();
    let nav = cx.use_navigate();
    if style.cursor.is_none() {
        style.cursor = Some(Cursor::Pointer);
    }
    let click_target = target.clone();
    el("a")
        .style(style)
        .attr("href", target)
        .on_click(move || nav.push(click_target.clone()))
        .children(children)
        .build()
}

/// Escape-hatch placeholder widget for unsupported web components/elements.
pub fn escape_hatch(label: impl Into<String>, note: impl Into<String>) -> VNode {
    let label = label.into();
    let note = note.into();
    let style = NativeStyle {
        display: Some(rusty_style::Display::Flex),
        flex_direction: Some(rusty_style::FlexDirection::Column),
        padding: rusty_style::Edges::all(rusty_style::Dimension::Px(12.0)),
        background_color: Some(rusty_style::Color::rgb(30, 41, 59)),
        border_width: Some(1.0),
        border_color: Some(rusty_style::Color::rgb(245, 158, 11)),
        border_radius: Some(8.0),
        color: Some(rusty_style::Color::rgb(253, 230, 138)),
        ..NativeStyle::default()
    };
    el("div")
        .style(style)
        .attr("data-escape-hatch", label.clone())
        .child(text(format!("[Native Escape Hatch: {label}] {note}")))
        .build()
}

fn default_canvas_style(mut style: NativeStyle) -> NativeStyle {
    if style.width.is_none() {
        style.width = Some(rusty_style::Dimension::Percent(100.0));
    }
    if style.height.is_none() && style.min_height.is_none() {
        style.min_height = Some(rusty_style::Dimension::Px(360.0));
    }
    style
}

/// GPU-accelerated 3D canvas element rendered natively via `wgpu`.
pub fn canvas_3d(style: NativeStyle, scene: Scene3D) -> VNode {
    el("canvas")
        .style(default_canvas_style(style))
        .gpu_surface(GpuSurface::Scene3D(scene))
        .build()
}

/// GPU-accelerated custom WGSL shader canvas rendered natively via `wgpu`.
pub fn wgsl_canvas(style: NativeStyle, program: WgslProgram) -> VNode {
    el("canvas")
        .style(default_canvas_style(style))
        .gpu_surface(GpuSurface::Wgsl(program))
        .build()
}
