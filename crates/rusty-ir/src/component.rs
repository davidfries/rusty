use crate::expr::{ArrowBody, ExprIR, ParamIR, StmtIR};
use crate::gpu::{Canvas3DNode, WgslCanvasNode};
use crate::types_ir::TypeIR;
use rusty_style::NativeStyle;
use serde::{Deserialize, Serialize};

/// Component prop definition lowered from a TypeScript props interface or parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropDef {
    pub name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
    pub default_value: Option<ExprIR>,
}

/// Supported React and React Router hook calls lowered into IR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HookIR {
    UseState {
        state_var: String,
        setter_var: String,
        value_type: TypeIR,
        initial: ExprIR,
    },
    UseEffect {
        body: Vec<StmtIR>,
        deps: Option<Vec<ExprIR>>,
        is_async: bool,
    },
    UseMemo {
        var_name: String,
        value_type: TypeIR,
        body: ArrowBody,
        deps: Vec<ExprIR>,
    },
    UseCallback {
        var_name: String,
        params: Vec<ParamIR>,
        body: Vec<StmtIR>,
        deps: Vec<ExprIR>,
    },
    UseRef {
        var_name: String,
        value_type: TypeIR,
        initial: ExprIR,
    },
    UseNavigate {
        var_name: String,
    },
    UseParams {
        var_name: String,
    },
    UseLocation {
        var_name: String,
    },
    UseFrame {
        delta_var: String,
        elapsed_var: Option<String>,
        body: Vec<StmtIR>,
    },
}

/// Derived local variable binding declared inside a component body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalBindingIR {
    pub name: String,
    pub ty: Option<TypeIR>,
    pub init: ExprIR,
}

/// Named event or helper handler declared inside a component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandlerIR {
    pub name: String,
    pub params: Vec<ParamIR>,
    pub body: Vec<StmtIR>,
    pub is_async: bool,
}

/// DOM/UI event kinds supported by the runtime and codegen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventKind {
    Click,
    Change,
    Input,
    Submit,
    KeyDown,
}

/// Binding between an element event and its handler expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventBinding {
    pub event: EventKind,
    pub handler: ExprIR,
}

/// Attribute value on a native element node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AttrValue {
    Static(String),
    Dynamic(ExprIR),
    Bool(bool),
}

/// Lowered intrinsic HTML/UI element node with resolved static styles and dynamic bindings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementNode {
    pub tag: String,
    pub style: NativeStyle,
    pub dynamic_class: Option<ExprIR>,
    pub dynamic_style: Vec<(String, ExprIR)>,
    pub key: Option<ExprIR>,
    pub attrs: Vec<(String, AttrValue)>,
    pub events: Vec<EventBinding>,
    pub children: Vec<ViewNodeIR>,
}

/// Single `<Route path="..." element={...} />` entry inside a [`ViewNodeIR::Routes`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteNode {
    pub path: String,
    pub element: Box<ViewNodeIR>,
}

/// Lowered JSX view tree node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum ViewNodeIR {
    Element(ElementNode),
    Text(String),
    ExprText(ExprIR),
    ComponentCall {
        name: String,
        props: Vec<(String, ExprIR)>,
        children: Vec<ViewNodeIR>,
        key: Option<ExprIR>,
    },
    Conditional {
        test: ExprIR,
        consequent: Box<ViewNodeIR>,
        alternate: Option<Box<ViewNodeIR>>,
    },
    List {
        iterable: ExprIR,
        item_var: String,
        index_var: Option<String>,
        key_expr: Option<ExprIR>,
        item_view: Box<ViewNodeIR>,
    },
    Fragment(Vec<ViewNodeIR>),
    Router {
        children: Vec<ViewNodeIR>,
    },
    Routes {
        routes: Vec<RouteNode>,
    },
    Link {
        to: ExprIR,
        style: NativeStyle,
        dynamic_class: Option<ExprIR>,
        children: Vec<ViewNodeIR>,
    },
    EscapeHatch {
        label: String,
        rust_code: Option<String>,
        fallback_note: String,
    },
    Canvas3D(Canvas3DNode),
    WgslCanvas(WgslCanvasNode),
    Empty,
}

impl ViewNodeIR {
    /// Count [`ViewNodeIR::EscapeHatch`] nodes recursively within this subtree.
    pub fn count_escape_hatches(&self) -> usize {
        match self {
            Self::Element(el) => el.children.iter().map(Self::count_escape_hatches).sum(),
            Self::ComponentCall { children, .. }
            | Self::Fragment(children)
            | Self::Router { children }
            | Self::Link { children, .. } => children.iter().map(Self::count_escape_hatches).sum(),
            Self::Conditional {
                consequent,
                alternate,
                ..
            } => {
                consequent.count_escape_hatches()
                    + alternate.as_deref().map_or(0, Self::count_escape_hatches)
            }
            Self::List { item_view, .. } => item_view.count_escape_hatches(),
            Self::Routes { routes } => routes
                .iter()
                .map(|route| route.element.count_escape_hatches())
                .sum(),
            Self::EscapeHatch { .. } => 1,
            Self::Text(_)
            | Self::ExprText(_)
            | Self::Canvas3D(_)
            | Self::WgslCanvas(_)
            | Self::Empty => 0,
        }
    }
}

/// Lowered React function component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentIR {
    pub name: String,
    pub source_file: String,
    pub exported: bool,
    pub is_default_export: bool,
    pub props: Vec<PropDef>,
    pub hooks: Vec<HookIR>,
    pub locals: Vec<LocalBindingIR>,
    pub handlers: Vec<HandlerIR>,
    pub native_directives: Vec<String>,
    pub body: ViewNodeIR,
}

/// Top-level route mapping extracted from the application router.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteIR {
    pub path: String,
    pub component: String,
}
