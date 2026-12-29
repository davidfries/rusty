use crate::types_ir::TypeIR;
use serde::{Deserialize, Serialize};

/// Binary operators supported in lowered expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    NullishCoalesce,
}

/// Unary operators supported in lowered expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnaryOp {
    Not,
    Neg,
    Plus,
    TypeOf,
}

/// Compound assignment operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    ModAssign,
}

/// Optional chaining operation (`?.prop`, `?.[index]`, `?.(args)`, `?.method(args)`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OptionalChainOp {
    Member(String),
    Index(Box<ExprIR>),
    Call(Vec<ExprIR>),
    MethodCall { method: String, args: Vec<ExprIR> },
}

/// Segment of a template literal expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TemplatePart {
    Literal(String),
    Expr(ExprIR),
}

/// Element inside an array literal, optionally spread from another iterable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SpreadItem {
    Item(ExprIR),
    Spread(ExprIR),
}

/// Key/value entry inside an object literal expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectFieldIR {
    pub key: String,
    pub value: ExprIR,
}

/// Function or closure parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamIR {
    pub name: String,
    pub ty: Option<TypeIR>,
}

/// Body of an arrow function expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArrowBody {
    Expr(Box<ExprIR>),
    Block(Vec<StmtIR>),
}

/// Expression IR lowered from TypeScript/JSX.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExprIR {
    StringLit(String),
    NumberLit(f64),
    BoolLit(bool),
    NullLit,
    Ident(String),
    Member {
        object: Box<ExprIR>,
        property: String,
    },
    Index {
        object: Box<ExprIR>,
        index: Box<ExprIR>,
    },
    Binary {
        op: BinaryOp,
        left: Box<ExprIR>,
        right: Box<ExprIR>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<ExprIR>,
    },
    Conditional {
        test: Box<ExprIR>,
        consequent: Box<ExprIR>,
        alternate: Box<ExprIR>,
    },
    Template(Vec<TemplatePart>),
    ArrayLit(Vec<SpreadItem>),
    ObjectLit {
        type_hint: Option<String>,
        spread: Option<Box<ExprIR>>,
        fields: Vec<ObjectFieldIR>,
    },
    Call {
        callee: Box<ExprIR>,
        args: Vec<ExprIR>,
    },
    MethodCall {
        receiver: Box<ExprIR>,
        method: String,
        args: Vec<ExprIR>,
    },
    ArrowFn {
        params: Vec<ParamIR>,
        body: ArrowBody,
        is_async: bool,
    },
    Await(Box<ExprIR>),
    Fetch {
        url: Box<ExprIR>,
        method: Option<String>,
        body: Option<Box<ExprIR>>,
    },
    /// Optional chaining expression (`a?.b`, `a?.[i]`, `a?.b()`, `fn?.()`).
    OptionalChain {
        object: Box<ExprIR>,
        op: OptionalChainOp,
    },
    /// Represents `e.target.value` from form/input events.
    EventTargetValue,
    /// Inline native Rust expression escape hatch.
    NativeRust(String),
    Unsupported {
        source: String,
        reason: String,
    },
}

/// Statement IR lowered from TypeScript event handlers, effects, and function bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StmtIR {
    Let {
        name: String,
        ty: Option<TypeIR>,
        init: ExprIR,
        mutable: bool,
    },
    Assign {
        target: ExprIR,
        op: AssignOp,
        value: ExprIR,
    },
    Expr(ExprIR),
    Return(Option<ExprIR>),
    Throw(ExprIR),
    If {
        test: ExprIR,
        consequent: Vec<StmtIR>,
        alternate: Option<Vec<StmtIR>>,
    },
    TryCatch {
        try_body: Vec<StmtIR>,
        catch_param: Option<String>,
        catch_body: Vec<StmtIR>,
    },
    /// Represents `e.preventDefault()`.
    PreventDefault,
    /// Inline native Rust statement escape hatch.
    NativeRust(String),
}
