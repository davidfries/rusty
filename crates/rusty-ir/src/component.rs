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
    UseReducer {
        state_var: String,
        dispatch_var: String,
        reducer: ExprIR,
        initial: ExprIR,
        state_type: TypeIR,
        action_type: TypeIR,
    },
    UseContext {
        var_name: String,
        context_name: String,
        value_type: TypeIR,
    },
    UseLayoutEffect {
        body: Vec<StmtIR>,
        deps: Option<Vec<ExprIR>>,
        is_async: bool,
    },
    UseId {
        var_name: String,
    },
    UseSearchParams {
        params_var: String,
        setter_var: Option<String>,
    },
    UseTransition {
        is_pending_var: String,
        start_var: String,
    },
    UseDeferredValue {
        var_name: String,
        value: ExprIR,
        value_type: TypeIR,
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
    #[serde(default)]
    pub return_type: Option<TypeIR>,
    pub body: Vec<StmtIR>,
    pub is_async: bool,
}

/// DOM/UI event kinds supported by the runtime and codegen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventKind {
    Click,
    DoubleClick,
    Change,
    Input,
    Submit,
    KeyDown,
    KeyUp,
    Focus,
    Blur,
    MouseDown,
    MouseUp,
    MouseEnter,
    MouseLeave,
    Scroll,
    PointerDown,
    PointerUp,
    PointerMove,
    PointerCancel,
    MouseMove,
    Wheel,
    ContextMenu,
    DragStart,
    DragOver,
    Drop,
    TouchStart,
    TouchMove,
    TouchEnd,
    KeyPress,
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
    #[serde(default)]
    pub static_class: Option<String>,
    pub dynamic_class: Option<ExprIR>,
    pub dynamic_style: Vec<(String, ExprIR)>,
    #[serde(default)]
    pub id_attr: Option<String>,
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
    #[serde(default)]
    pub children: Vec<RouteNode>,
    #[serde(default)]
    pub index: bool,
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
        #[serde(default)]
        item_stmts: Vec<StmtIR>,
        item_view: Box<ViewNodeIR>,
    },
    Block {
        stmts: Vec<StmtIR>,
        view: Box<ViewNodeIR>,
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
        #[serde(default)]
        dynamic_style: Vec<(String, ExprIR)>,
        children: Vec<ViewNodeIR>,
    },
    NavLink {
        to: ExprIR,
        style: NativeStyle,
        active_style: Option<NativeStyle>,
        dynamic_class: Option<ExprIR>,
        #[serde(default)]
        dynamic_style: Vec<(String, ExprIR)>,
        children: Vec<ViewNodeIR>,
    },
    ContextProvider {
        context_name: String,
        value: ExprIR,
        children: Vec<ViewNodeIR>,
    },
    Outlet,
    Navigate {
        to: ExprIR,
        replace: bool,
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
            | Self::Link { children, .. }
            | Self::NavLink { children, .. }
            | Self::ContextProvider { children, .. } => {
                children.iter().map(Self::count_escape_hatches).sum()
            }
            Self::Conditional {
                consequent,
                alternate,
                ..
            } => {
                consequent.count_escape_hatches()
                    + alternate.as_deref().map_or(0, Self::count_escape_hatches)
            }
            Self::List { item_view, .. }
            | Self::Block {
                view: item_view, ..
            } => item_view.count_escape_hatches(),
            Self::Routes { routes } => routes.iter().map(count_route_escape_hatches).sum(),
            Self::EscapeHatch { .. } => 1,
            Self::Text(_)
            | Self::ExprText(_)
            | Self::Outlet
            | Self::Navigate { .. }
            | Self::Canvas3D(_)
            | Self::WgslCanvas(_)
            | Self::Empty => 0,
        }
    }
}

fn count_route_escape_hatches(route: &RouteNode) -> usize {
    route.element.count_escape_hatches()
        + route
            .children
            .iter()
            .map(count_route_escape_hatches)
            .sum::<usize>()
}

/// Records declaration order of hooks, locals, and handlers inside a component body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComponentBodyItem {
    Hook(usize),
    Local(usize),
    Handler(usize),
}

/// Lowered React function component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentIR {
    pub name: String,
    pub source_file: String,
    pub exported: bool,
    pub is_default_export: bool,
    pub props: Vec<PropDef>,
    #[serde(default)]
    pub has_children: bool,
    pub hooks: Vec<HookIR>,
    pub locals: Vec<LocalBindingIR>,
    pub handlers: Vec<HandlerIR>,
    #[serde(default)]
    pub body_order: Vec<ComponentBodyItem>,
    pub native_directives: Vec<String>,
    pub body: ViewNodeIR,
}

/// Field definition inside a lowered TypeScript class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassFieldIR {
    pub name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub initial: Option<ExprIR>,
}

/// Method definition inside a lowered TypeScript class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassMethodIR {
    pub name: String,
    pub params: Vec<ParamIR>,
    pub return_type: Option<TypeIR>,
    pub body: Vec<StmtIR>,
    pub is_async: bool,
}

/// TypeScript class declaration lowered to a Rust struct with interior-mutable state and `impl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassDefIR {
    pub name: String,
    pub exported: bool,
    #[serde(default)]
    pub super_class: Option<String>,
    pub fields: Vec<ClassFieldIR>,
    pub constructor_params: Vec<ParamIR>,
    pub constructor_body: Vec<StmtIR>,
    pub methods: Vec<ClassMethodIR>,
}

/// Module-level helper function lowered from TypeScript/JavaScript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelperFnIR {
    pub name: String,
    pub params: Vec<ParamIR>,
    pub return_type: Option<TypeIR>,
    pub body: Vec<StmtIR>,
    pub is_async: bool,
    #[serde(default)]
    pub takes_cx: bool,
}

/// Module-level React context created via `createContext(defaultValue)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextDefIR {
    pub name: String,
    pub value_type: TypeIR,
    pub default_value: ExprIR,
}

/// Top-level route mapping extracted from the application router.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteIR {
    pub path: String,
    pub component: String,
}
