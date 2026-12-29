use std::collections::{BTreeSet, HashMap, HashSet};

use rusty_ir::{
    AppIR, ArrowBody, AssignOp, BinaryOp, ElementNode, ExprIR, GeometryIR, MaterialIR,
    OptionalChainOp, ParamIR, SceneNodeIR, SpreadItem, StmtIR, TemplatePart, TypeDef, TypeIR,
    UnaryOp, Vec3IR, ViewNodeIR, sanitize_rust_ident,
};

use crate::emit_types::{collect_callback_types, is_dom_event_type_name, type_ir_to_rust};
use crate::util::{
    component_fn_name, const_fn_name, default_props_struct_name, escape_format_literal,
    escape_rust_string, format_f64, indent, indent_block, type_ident, var_ident,
};

#[derive(Debug, Clone)]
pub struct StructFieldInfo {
    pub js_name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub struct PropInfo {
    pub js_name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
    pub default_value: Option<ExprIR>,
}

#[derive(Debug, Clone)]
pub struct ComponentSig {
    pub fn_name: String,
    pub props_struct_name: Option<String>,
    pub props: Vec<PropInfo>,
}

/// Application-wide metadata shared across type, expression, view, and component emission.
#[derive(Debug, Clone)]
pub struct CodegenCtx {
    pub struct_fields: HashMap<String, Vec<StructFieldInfo>>,
    pub callback_types: HashSet<String>,
    pub constants: HashMap<String, (String, Option<TypeIR>)>,
    pub shaders: HashMap<String, String>,
    pub component_sigs: HashMap<String, ComponentSig>,
}

impl CodegenCtx {
    pub fn from_app(app: &AppIR) -> Self {
        let callback_types = collect_callback_types(app);
        let mut struct_fields = HashMap::new();

        for td in &app.types {
            if let TypeDef::Struct { name, fields, .. } = td {
                let infos: Vec<StructFieldInfo> = fields
                    .iter()
                    .map(|f| StructFieldInfo {
                        js_name: f.name.clone(),
                        rust_name: if f.rust_name.is_empty() {
                            var_ident(&f.name)
                        } else {
                            sanitize_rust_ident(&f.rust_name)
                        },
                        ty: f.ty.clone(),
                        optional: f.optional,
                    })
                    .collect();
                struct_fields.insert(name.clone(), infos);
            }
        }

        let mut constants = HashMap::new();
        for binding in &app.constants {
            let fn_name = const_fn_name(&binding.name);
            constants.insert(binding.name.clone(), (fn_name.clone(), binding.ty.clone()));
            constants.insert(var_ident(&binding.name), (fn_name, binding.ty.clone()));
        }

        let mut shaders = HashMap::new();
        for shader in &app.shaders {
            let rust_const = type_ident(&shader.const_name);
            shaders.insert(shader.const_name.clone(), rust_const.clone());
            shaders.insert(rust_const.clone(), rust_const);
        }

        let mut component_sigs = HashMap::new();
        for comp in &app.components {
            let fn_name = component_fn_name(&comp.name);
            if comp.props.is_empty() {
                component_sigs.insert(
                    comp.name.clone(),
                    ComponentSig {
                        fn_name,
                        props_struct_name: None,
                        props: Vec::new(),
                    },
                );
                continue;
            }

            let candidate_a = format!("{}Props", comp.name);
            let candidate_b = default_props_struct_name(&comp.name);
            let existing_name = if struct_fields.contains_key(&candidate_a) {
                Some(candidate_a)
            } else if struct_fields.contains_key(&candidate_b) {
                Some(candidate_b)
            } else {
                None
            };

            let props_struct_name = existing_name
                .as_deref()
                .map(type_ident)
                .unwrap_or_else(|| default_props_struct_name(&comp.name));

            let existing_fields = existing_name.as_deref().and_then(|n| struct_fields.get(n));
            let props = comp
                .props
                .iter()
                .map(|p| {
                    let matched_rust_name = existing_fields
                        .and_then(|fs| fs.iter().find(|f| f.js_name == p.name))
                        .map(|f| f.rust_name.clone());
                    PropInfo {
                        js_name: p.name.clone(),
                        rust_name: matched_rust_name.unwrap_or_else(|| {
                            if p.rust_name.is_empty() {
                                var_ident(&p.name)
                            } else {
                                sanitize_rust_ident(&p.rust_name)
                            }
                        }),
                        ty: p.ty.clone(),
                        optional: p.optional,
                        default_value: p.default_value.clone(),
                    }
                })
                .collect();

            component_sigs.insert(
                comp.name.clone(),
                ComponentSig {
                    fn_name,
                    props_struct_name: Some(props_struct_name),
                    props,
                },
            );
        }

        Self {
            struct_fields,
            callback_types,
            constants,
            shaders,
            component_sigs,
        }
    }

    pub fn lookup_struct_field(
        &self,
        struct_name: &str,
        js_prop: &str,
    ) -> Option<&StructFieldInfo> {
        let fields = self.struct_fields.get(struct_name)?;
        fields
            .iter()
            .find(|f| f.js_name == js_prop || f.rust_name == js_prop)
    }

    pub fn resolve_struct_fields(&self, name: &str) -> Option<&[StructFieldInfo]> {
        self.struct_fields.get(name).map(Vec::as_slice)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarKind {
    State,
    Setter,
    Ref,
    Memo,
    CallbackVar {
        param_count: usize,
    },
    Handler {
        param_count: usize,
        is_event_handler: bool,
    },
    Navigate,
    Params,
    Location,
    Prop,
    Local,
    LambdaParam,
}

#[derive(Debug, Clone)]
pub struct BindingInfo {
    pub rust_name: String,
    pub kind: VarKind,
    pub ty: Option<TypeIR>,
    pub is_fetch_response: bool,
}

/// Lexical scope tracking variables, types, and lowering context inside a component.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    bindings: HashMap<String, BindingInfo>,
    pub event_value_var: Option<String>,
    pub in_async: bool,
    pub in_try_block: bool,
    pub expected_type: Option<TypeIR>,
}

impl Scope {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, raw_name: impl Into<String>, info: BindingInfo) {
        let raw = raw_name.into();
        let snake = var_ident(&raw);
        self.bindings.insert(raw, info.clone());
        self.bindings.insert(snake, info);
    }

    pub fn get(&self, name: &str) -> Option<&BindingInfo> {
        self.bindings
            .get(name)
            .or_else(|| self.bindings.get(&var_ident(name)))
    }

    pub fn child(&self) -> Self {
        self.clone()
    }

    pub fn with_expected_type(&self, ty: Option<TypeIR>) -> Self {
        let mut s = self.clone();
        s.expected_type = ty;
        s
    }

    pub fn is_copy_binding(info: &BindingInfo) -> bool {
        if info.is_fetch_response
            || matches!(
                info.kind,
                VarKind::Setter
                    | VarKind::Ref
                    | VarKind::CallbackVar { .. }
                    | VarKind::Handler { .. }
                    | VarKind::Navigate
                    | VarKind::Params
                    | VarKind::Location
            )
        {
            return false;
        }
        matches!(
            info.ty,
            Some(TypeIR::Number | TypeIR::Bool | TypeIR::Void | TypeIR::Null)
        )
    }
}

/// Emit a Rust expression, cloning a bare non-Copy variable or member access so surrounding code keeps ownership.
pub fn emit_expr_owned(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                if Scope::is_copy_binding(binding) {
                    binding.rust_name.clone()
                } else {
                    format!("{}.clone()", binding.rust_name)
                }
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                format!("{shader_const}.to_string()")
            } else if let Some((const_fn, _)) = ctx.constants.get(name) {
                format!("{const_fn}()")
            } else {
                var_ident(name)
            }
        }
        ExprIR::Member { .. } => {
            let emitted = emit_expr(expr, ctx, scope);
            let is_copy = matches!(
                infer_expr_type(expr, ctx, scope),
                Some(TypeIR::Number | TypeIR::Bool | TypeIR::Void | TypeIR::Null)
            );
            if is_copy
                || emitted.ends_with(".clone()")
                || emitted.ends_with(".cloned()")
                || emitted.ends_with(".get()")
                || emitted.ends_with("as f64)")
                || emitted == "std::f64::consts::PI"
            {
                emitted
            } else {
                format!("{emitted}.clone()")
            }
        }
        _ => emit_expr(expr, ctx, scope),
    }
}

/// Emit a Rust expression guaranteed to evaluate to `&str` (works for both `&str` and `impl Into<String>`).
pub fn emit_expr_as_str(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::StringLit(s) => format!("\"{}\"", escape_rust_string(s)),
        ExprIR::Template(parts) => {
            if let Some(plain) = single_literal_template(parts) {
                format!("\"{}\"", escape_rust_string(plain))
            } else {
                format!("{}.as_str()", emit_template(parts, ctx, scope))
            }
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            if let (ExprIR::StringLit(a), ExprIR::StringLit(b)) =
                (consequent.as_ref(), alternate.as_ref())
            {
                format!(
                    "if {} {{ \"{}\" }} else {{ \"{}\" }}",
                    emit_bool_expr(test, ctx, scope),
                    escape_rust_string(a),
                    escape_rust_string(b),
                )
            } else {
                format!("({}).as_str()", emit_expr(expr, ctx, scope))
            }
        }
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                match binding.ty {
                    Some(TypeIR::String) => format!("{}.as_str()", binding.rust_name),
                    _ => format!("format!(\"{{}}\", {}).as_str()", binding.rust_name),
                }
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                shader_const.clone()
            } else {
                format!("{}.as_str()", emit_expr(expr, ctx, scope))
            }
        }
        ExprIR::NumberLit(_) | ExprIR::BoolLit(_) => {
            format!(
                "format!(\"{{}}\", {}).as_str()",
                emit_expr(expr, ctx, scope)
            )
        }
        _ => {
            if matches!(infer_expr_type(expr, ctx, scope), Some(TypeIR::String)) {
                format!("{}.as_str()", emit_expr(expr, ctx, scope))
            } else {
                format!(
                    "format!(\"{{}}\", {}).as_str()",
                    emit_expr(expr, ctx, scope)
                )
            }
        }
    }
}

/// Emit a Rust expression in boolean context (converting JS truthiness for String/Option/Number).
pub fn emit_bool_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::Unary {
            op: UnaryOp::Not,
            operand,
        } => {
            if is_option_expr(operand, ctx, scope) {
                format!("{}.is_none()", emit_expr(operand, ctx, scope))
            } else if matches!(infer_expr_type(operand, ctx, scope), Some(TypeIR::String)) {
                format!("{}.is_empty()", emit_expr(operand, ctx, scope))
            } else if matches!(infer_expr_type(operand, ctx, scope), Some(TypeIR::Number)) {
                format!("({} == 0.0_f64)", emit_expr(operand, ctx, scope))
            } else {
                format!("!{}", wrap_if_needed(operand, ctx, scope))
            }
        }
        ExprIR::Binary {
            op: BinaryOp::And,
            left,
            right,
        } => format!(
            "({} && {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        ExprIR::Binary {
            op: BinaryOp::Or,
            left,
            right,
        } => format!(
            "({} || {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        _ => {
            if is_option_expr(expr, ctx, scope) {
                format!("{}.is_some()", emit_expr(expr, ctx, scope))
            } else if matches!(infer_expr_type(expr, ctx, scope), Some(TypeIR::String)) {
                format!("!{}.is_empty()", emit_expr(expr, ctx, scope))
            } else if matches!(infer_expr_type(expr, ctx, scope), Some(TypeIR::Number)) {
                format!("({} != 0.0_f64)", emit_expr(expr, ctx, scope))
            } else {
                emit_expr(expr, ctx, scope)
            }
        }
    }
}

fn wrap_if_needed(operand: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match operand {
        ExprIR::Binary { .. } | ExprIR::Conditional { .. } => {
            format!("({})", emit_bool_expr(operand, ctx, scope))
        }
        _ => emit_expr(operand, ctx, scope),
    }
}

/// Emit any [`ExprIR`] as valid Rust expression syntax.
pub fn emit_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::StringLit(s) => format!("\"{}\".to_string()", escape_rust_string(s)),
        ExprIR::NumberLit(n) => format_f64(*n),
        ExprIR::BoolLit(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        ExprIR::NullLit => {
            if matches!(scope.expected_type, Some(TypeIR::JsonValue | TypeIR::Any)) {
                "serde_json::Value::Null".to_string()
            } else {
                "None".to_string()
            }
        }
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                binding.rust_name.clone()
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                format!("{shader_const}.to_string()")
            } else if let Some((const_fn, _)) = ctx.constants.get(name) {
                format!("{const_fn}()")
            } else {
                var_ident(name)
            }
        }
        ExprIR::Member { object, property } => emit_member(object, property, ctx, scope),
        ExprIR::Index { object, index } => {
            let raw_obj = emit_expr(object, ctx, scope);
            let obj = if matches!(object.as_ref(), ExprIR::Conditional { .. }) {
                format!("({raw_obj})")
            } else {
                raw_obj
            };
            let idx = emit_expr(index, ctx, scope);
            if matches!(infer_expr_type(object, ctx, scope), Some(TypeIR::Map(_, _))) {
                format!("{obj}.get(&{idx}).cloned()")
            } else {
                format!("{obj}[{idx} as usize].clone()")
            }
        }
        ExprIR::Binary { op, left, right } => emit_binary(*op, left, right, ctx, scope),
        ExprIR::Unary { op, operand } => match op {
            UnaryOp::Not => emit_bool_expr(expr, ctx, scope),
            UnaryOp::Neg => format!("(-{})", emit_expr(operand, ctx, scope)),
            UnaryOp::Plus => emit_expr(operand, ctx, scope),
            UnaryOp::TypeOf => format!(
                "std::any::type_name_of_val(&{}).to_string()",
                emit_expr(operand, ctx, scope)
            ),
        },
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let cons = emit_expr_owned(consequent, ctx, scope);
            let alt = emit_expr_owned(alternate, ctx, scope);
            format!("if {cond} {{ {cons} }} else {{ {alt} }}")
        }
        ExprIR::Template(parts) => emit_template(parts, ctx, scope),
        ExprIR::ArrayLit(items) => emit_array_lit(items, ctx, scope),
        ExprIR::ObjectLit {
            type_hint,
            spread,
            fields,
        } => emit_object_lit(type_hint.as_deref(), spread.as_deref(), fields, ctx, scope),
        ExprIR::Call { callee, args } => emit_call(callee, args, ctx, scope),
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => emit_method_call(receiver, method, args, ctx, scope),
        ExprIR::OptionalChain { object, op } => emit_optional_chain(object, op, ctx, scope),
        ExprIR::ArrowFn {
            params,
            body,
            is_async,
        } => emit_arrow_fn(params, body, *is_async, ctx, scope),
        ExprIR::Await(inner) => {
            if matches!(
                inner.as_ref(),
                ExprIR::MethodCall { method, .. } if method == "json"
            ) {
                // FetchResponse::json is synchronous in rusty-runtime.
                emit_expr(inner, ctx, scope)
            } else if matches!(inner.as_ref(), ExprIR::Fetch { .. }) {
                if scope.in_try_block {
                    format!("{}.await?", emit_expr(inner, ctx, scope))
                } else {
                    format!("{}.await", emit_expr(inner, ctx, scope))
                }
            } else {
                format!("{}.await", emit_expr(inner, ctx, scope))
            }
        }
        ExprIR::Fetch { url, method, body } => {
            let url_str = emit_expr_as_str(url, ctx, scope);
            let is_simple_get = method
                .as_deref()
                .map(|m| m.eq_ignore_ascii_case("GET"))
                .unwrap_or(true)
                && body.is_none();
            if is_simple_get {
                format!("fetch({url_str})")
            } else {
                let method_str = method.as_deref().unwrap_or("GET").to_ascii_uppercase();
                let body_expr = body
                    .as_deref()
                    .map(|b| format!("Some({})", emit_expr_owned(b, ctx, scope)))
                    .unwrap_or_else(|| "None".to_string());
                format!(
                    "fetch_with({url_str}, FetchOptions {{ method: \"{method_str}\".to_string(), headers: HashMap::new(), body: {body_expr} }})"
                )
            }
        }
        ExprIR::EventTargetValue => scope
            .event_value_var
            .as_ref()
            .map(|v| format!("{v}.clone()"))
            .unwrap_or_else(|| "String::new()".to_string()),
        ExprIR::NativeRust(code) => code.clone(),
        ExprIR::Unsupported { source, .. } => {
            format!(
                "unsupported_browser_api(\"{}\")",
                escape_rust_string(source)
            )
        }
    }
}

fn emit_member(object: &ExprIR, property: &str, ctx: &CodegenCtx, scope: &Scope) -> String {
    if matches!(object, ExprIR::Ident(name) if name == "Math") && property == "PI" {
        return "std::f64::consts::PI".to_string();
    }
    if let ExprIR::Ident(name) = object
        && let Some(binding) = scope.get(name)
    {
        if property == "current" && binding.kind == VarKind::Ref {
            return format!("{}.get()", binding.rust_name);
        }
        if binding.kind == VarKind::Params {
            return format!(
                "{}.get(\"{}\").cloned()",
                binding.rust_name,
                escape_rust_string(property)
            );
        }
        if binding.kind == VarKind::Location && matches!(property, "pathname" | "search" | "hash") {
            return format!("{}.{}.clone()", binding.rust_name, property);
        }
        if binding.is_fetch_response {
            if property == "ok" {
                return format!("{}.ok", binding.rust_name);
            }
            if property == "status" {
                return format!("({}.status as f64)", binding.rust_name);
            }
        }
    }

    let raw_obj = emit_expr(object, ctx, scope);
    let obj = if matches!(object, ExprIR::Conditional { .. }) {
        format!("({raw_obj})")
    } else {
        raw_obj
    };
    if property == "length" {
        return format!("({obj}.len() as f64)");
    }

    let field_name = match infer_expr_type(object, ctx, scope) {
        Some(TypeIR::Named(struct_name)) => ctx
            .lookup_struct_field(&struct_name, property)
            .map(|f| f.rust_name.clone())
            .unwrap_or_else(|| var_ident(property)),
        _ => var_ident(property),
    };
    format!("{obj}.{field_name}")
}

fn emit_binary(
    op: BinaryOp,
    left: &ExprIR,
    right: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    match op {
        BinaryOp::Add => {
            if is_string_expr(left, ctx, scope) || is_string_expr(right, ctx, scope) {
                format!(
                    "format!(\"{{}}{{}}\", {}, {})",
                    emit_expr(left, ctx, scope),
                    emit_expr(right, ctx, scope)
                )
            } else {
                format!(
                    "({} + {})",
                    emit_expr(left, ctx, scope),
                    emit_expr(right, ctx, scope)
                )
            }
        }
        BinaryOp::Sub => format!(
            "({} - {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Mul => format!(
            "({} * {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Div => format!(
            "({} / {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Mod => format!(
            "({} % {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Eq | BinaryOp::Ne => emit_equality(op, left, right, ctx, scope),
        BinaryOp::Lt => format!(
            "({} < {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Le => format!(
            "({} <= {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Gt => format!(
            "({} > {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::Ge => format!(
            "({} >= {})",
            emit_expr(left, ctx, scope),
            emit_expr(right, ctx, scope)
        ),
        BinaryOp::And => format!(
            "({} && {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        BinaryOp::Or => format!(
            "({} || {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        BinaryOp::NullishCoalesce => {
            if is_option_expr(left, ctx, scope) {
                let l = emit_expr(left, ctx, scope);
                let free = collect_free_vars_expr(right, ctx, scope, &HashSet::new());
                let clones = clone_preamble(&free, scope);
                let r = emit_expr_owned(right, ctx, scope);
                if clones.is_empty() {
                    format!("{l}.unwrap_or_else(|| {r})")
                } else {
                    format!("{l}.unwrap_or_else({{ {} move || {r} }})", clones.join(" "))
                }
            } else {
                emit_expr(left, ctx, scope)
            }
        }
    }
}

fn emit_equality(
    op: BinaryOp,
    left: &ExprIR,
    right: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let sym = if op == BinaryOp::Eq { "==" } else { "!=" };

    if matches!(right, ExprIR::NullLit) {
        let method = if op == BinaryOp::Eq {
            "is_none"
        } else {
            "is_some"
        };
        return format!("{}.{method}()", emit_expr(left, ctx, scope));
    }
    if matches!(left, ExprIR::NullLit) {
        let method = if op == BinaryOp::Eq {
            "is_none"
        } else {
            "is_some"
        };
        return format!("{}.{method}()", emit_expr(right, ctx, scope));
    }

    if let ExprIR::StringLit(s) = right {
        if is_option_expr(left, ctx, scope) {
            return format!(
                "({}.as_deref() {sym} Some(\"{}\"))",
                emit_expr(left, ctx, scope),
                escape_rust_string(s)
            );
        }
        return format!(
            "({}.as_str() {sym} \"{}\")",
            emit_expr(left, ctx, scope),
            escape_rust_string(s)
        );
    }
    if let ExprIR::StringLit(s) = left {
        if is_option_expr(right, ctx, scope) {
            return format!(
                "({}.as_deref() {sym} Some(\"{}\"))",
                emit_expr(right, ctx, scope),
                escape_rust_string(s)
            );
        }
        return format!(
            "(\"{}\" {sym} {}.as_str())",
            escape_rust_string(s),
            emit_expr(right, ctx, scope)
        );
    }

    format!(
        "({} {sym} {})",
        emit_expr(left, ctx, scope),
        emit_expr(right, ctx, scope)
    )
}

fn single_literal_template(parts: &[TemplatePart]) -> Option<&str> {
    match parts {
        [] => Some(""),
        [TemplatePart::Literal(s)] => Some(s.as_str()),
        _ => None,
    }
}

fn emit_template(parts: &[TemplatePart], ctx: &CodegenCtx, scope: &Scope) -> String {
    if let Some(plain) = single_literal_template(parts) {
        return format!("\"{}\".to_string()", escape_rust_string(plain));
    }

    let mut fmt = String::new();
    let mut args = Vec::new();
    for part in parts {
        match part {
            TemplatePart::Literal(s) => fmt.push_str(&escape_format_literal(s)),
            TemplatePart::Expr(e) => {
                fmt.push_str("{}");
                args.push(emit_expr(e, ctx, scope));
            }
        }
    }
    format!("format!(\"{fmt}\", {})", args.join(", "))
}

fn emit_array_lit(items: &[SpreadItem], ctx: &CodegenCtx, scope: &Scope) -> String {
    if items.is_empty() {
        return "Vec::new()".to_string();
    }

    let elem_ty = match &scope.expected_type {
        Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
        _ => None,
    };
    let elem_scope = scope.with_expected_type(elem_ty);

    let has_spread = items.iter().any(|i| matches!(i, SpreadItem::Spread(_)));
    if !has_spread {
        let emitted = items
            .iter()
            .filter_map(|i| match i {
                SpreadItem::Item(e) => Some(emit_expr_owned(e, ctx, &elem_scope)),
                SpreadItem::Spread(_) => None,
            })
            .collect::<Vec<_>>();
        return format!("vec![{}]", emitted.join(", "));
    }

    let mut stmts = vec!["let mut __v = Vec::new();".to_string()];
    for item in items {
        match item {
            SpreadItem::Spread(e) => {
                stmts.push(format!("__v.extend({});", emit_expr_owned(e, ctx, scope)));
            }
            SpreadItem::Item(e) => {
                stmts.push(format!(
                    "__v.push({});",
                    emit_expr_owned(e, ctx, &elem_scope)
                ));
            }
        }
    }
    stmts.push("__v".to_string());
    format!("{{ {} }}", stmts.join(" "))
}

fn emit_object_lit(
    type_hint: Option<&str>,
    spread: Option<&ExprIR>,
    fields: &[rusty_ir::ObjectFieldIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let resolved_name = type_hint
        .map(str::to_string)
        .or_else(|| match &scope.expected_type {
            Some(TypeIR::Named(n)) => Some(n.clone()),
            _ => None,
        })
        .or_else(|| {
            spread.and_then(|s| match infer_expr_type(s, ctx, scope) {
                Some(TypeIR::Named(n)) => Some(n),
                _ => None,
            })
        });

    if let Some(struct_name) = resolved_name {
        let rust_struct = type_ident(&struct_name);
        let struct_fields = ctx.resolve_struct_fields(&struct_name);
        let mut emitted_fields = Vec::new();
        let mut provided_keys = HashSet::new();

        for field in fields {
            let field_info = ctx.lookup_struct_field(&struct_name, &field.key);
            let rust_field = field_info
                .map(|f| f.rust_name.clone())
                .unwrap_or_else(|| var_ident(&field.key));
            provided_keys.insert(rust_field.clone());

            let field_scope = scope.with_expected_type(field_info.map(|f| f.ty.clone()));
            let raw_val = emit_expr_owned(&field.value, ctx, &field_scope);
            let val = if let Some(info) = field_info {
                wrap_optional_value(
                    &field.value,
                    raw_val,
                    info.optional,
                    &info.ty,
                    ctx,
                    &field_scope,
                )
            } else {
                raw_val
            };
            emitted_fields.push(format!("{rust_field}: {val}"));
        }

        if let Some(spread_expr) = spread {
            emitted_fields.push(format!("..{}", emit_expr_owned(spread_expr, ctx, scope)));
        } else if let Some(all_fields) = struct_fields {
            let missing_any = all_fields
                .iter()
                .any(|f| !provided_keys.contains(&f.rust_name));
            if missing_any && !ctx.callback_types.contains(&struct_name) {
                emitted_fields.push(format!("..{rust_struct}::default()"));
            }
        }

        if emitted_fields.is_empty() {
            return format!("{rust_struct}::default()");
        }
        return format!("{rust_struct} {{ {} }}", emitted_fields.join(", "));
    }

    let entries = fields
        .iter()
        .map(|f| {
            format!(
                "\"{}\": {}",
                escape_rust_string(&f.key),
                emit_expr(&f.value, ctx, scope)
            )
        })
        .collect::<Vec<_>>();
    format!("serde_json::json!({{ {} }})", entries.join(", "))
}

pub fn wrap_optional_value(
    expr: &ExprIR,
    emitted: String,
    optional: bool,
    ty: &TypeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if !optional || matches!(ty, TypeIR::Option(_)) {
        return emitted;
    }
    if matches!(expr, ExprIR::NullLit) || is_option_expr(expr, ctx, scope) {
        emitted
    } else {
        format!("Some({emitted})")
    }
}

fn emit_call(callee: &ExprIR, args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    if let ExprIR::Ident(name) = callee {
        if let Some(binding) = scope.get(name) {
            match &binding.kind {
                VarKind::Setter => {
                    if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                        let mut bound = HashSet::new();
                        let mut inner_scope = scope.child();
                        inner_scope.in_try_block = false;
                        inner_scope.expected_type = binding.ty.clone();
                        let param_setup = if let Some(p) = params.first() {
                            let rust_p = var_ident(&p.name);
                            bound.insert(p.name.clone());
                            bound.insert(rust_p.clone());
                            inner_scope.insert(
                                p.name.clone(),
                                BindingInfo {
                                    rust_name: rust_p.clone(),
                                    kind: VarKind::LambdaParam,
                                    ty: p.ty.clone().or_else(|| binding.ty.clone()),
                                    is_fetch_response: false,
                                },
                            );
                            Some(rust_p)
                        } else {
                            None
                        };
                        let free = match body {
                            ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
                            ArrowBody::Block(stmts) => {
                                collect_free_vars_stmts(stmts, ctx, scope, &bound)
                            }
                        };
                        let clones = clone_preamble(&free, scope);
                        let body_code = match body {
                            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
                            ArrowBody::Block(stmts) => {
                                emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                            }
                        };
                        let closure = match param_setup {
                            Some(rust_p) => format!(
                                "move |__{rust_p}| {{ let {rust_p} = __{rust_p}.clone(); {body_code} }}"
                            ),
                            None => format!("move |_| {body_code}"),
                        };
                        if clones.is_empty() {
                            return format!("{}.update({closure})", binding.rust_name);
                        }
                        return format!(
                            "{}.update({{ {} {closure} }})",
                            binding.rust_name,
                            clones.join(" ")
                        );
                    }
                    let arg = args
                        .first()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .unwrap_or_else(|| "()".to_string());
                    return format!("{}.set({arg})", binding.rust_name);
                }
                VarKind::Navigate => {
                    let target = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"/\"".to_string());
                    return format!("{}.push({target})", binding.rust_name);
                }
                VarKind::CallbackVar { param_count } => {
                    return emit_callback_call(&binding.rust_name, *param_count, args, ctx, scope);
                }
                VarKind::Handler {
                    param_count,
                    is_event_handler,
                } => {
                    if *is_event_handler || *param_count == 0 {
                        return format!("{}.call(())", binding.rust_name);
                    }
                    return emit_callback_call(&binding.rust_name, *param_count, args, ctx, scope);
                }
                _ => {}
            }
        }

        match name.as_str() {
            "Number" => {
                if let Some(arg) = args.first() {
                    if is_string_expr(arg, ctx, scope) {
                        return format!(
                            "{}.trim().parse::<f64>().unwrap_or(0.0_f64)",
                            emit_expr_as_str(arg, ctx, scope)
                        );
                    }
                    return format!("({} as f64)", emit_expr(arg, ctx, scope));
                }
                return "0.0_f64".to_string();
            }
            "String" => {
                if let Some(arg) = args.first() {
                    return format!("format!(\"{{}}\", {})", emit_expr(arg, ctx, scope));
                }
                return "String::new()".to_string();
            }
            "Boolean" => {
                if let Some(arg) = args.first() {
                    return emit_bool_expr(arg, ctx, scope);
                }
                return "false".to_string();
            }
            "parseInt" | "parseFloat" => {
                if let Some(arg) = args.first() {
                    return format!(
                        "{}.trim().parse::<f64>().unwrap_or(0.0_f64)",
                        emit_expr_as_str(arg, ctx, scope)
                    );
                }
                return "0.0_f64".to_string();
            }
            _ => {}
        }
    }

    let callee_str = emit_expr(callee, ctx, scope);
    let emitted_args = args
        .iter()
        .map(|a| emit_expr_owned(a, ctx, scope))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{callee_str}({emitted_args})")
}

fn emit_callback_call(
    rust_name: &str,
    param_count: usize,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if param_count == 0 || args.is_empty() {
        format!("{rust_name}.call(())")
    } else if args.len() == 1 {
        format!(
            "{rust_name}.call({})",
            emit_expr_owned(&args[0], ctx, scope)
        )
    } else {
        let tuple = args
            .iter()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{rust_name}.call(({tuple}))")
    }
}

fn emit_method_call(
    receiver: &ExprIR,
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if let ExprIR::Ident(name) = receiver {
        match name.as_str() {
            "Math" => {
                if let Some(code) = emit_math_method(method, args, ctx, scope) {
                    return code;
                }
            }
            "JSON" => {
                if method == "stringify" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr(a, ctx, scope))
                        .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                    return format!("serde_json::to_string(&{arg}).unwrap_or_default()");
                }
                if method == "parse" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"null\"".to_string());
                    return format!(
                        "serde_json::from_str::<serde_json::Value>({arg}).unwrap_or(serde_json::Value::Null)"
                    );
                }
            }
            "console" => {
                if matches!(method, "log" | "warn" | "error") {
                    let macro_name = if method == "log" {
                        "println"
                    } else {
                        "eprintln"
                    };
                    if args.is_empty() {
                        return format!("{macro_name}!()");
                    }
                    let placeholders = args
                        .iter()
                        .map(|a| {
                            if matches!(
                                infer_expr_type(a, ctx, scope),
                                Some(TypeIR::String | TypeIR::Number | TypeIR::Bool)
                            ) {
                                "{}"
                            } else {
                                "{:?}"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let emitted_args = args
                        .iter()
                        .map(|a| emit_expr(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("{macro_name}!(\"{placeholders}\", {emitted_args})");
                }
            }
            _ => {}
        }
    }

    if method == "call"
        && let ExprIR::Ident(name) = receiver
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::Setter
    {
        let arg = args
            .first()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .unwrap_or_else(|| "()".to_string());
        return format!("{}.set({arg})", binding.rust_name);
    }

    let raw_recv = emit_expr(receiver, ctx, scope);
    let recv = if matches!(receiver, ExprIR::Conditional { .. }) {
        format!("({raw_recv})")
    } else {
        raw_recv
    };
    let recv_ty = infer_expr_type(receiver, ctx, scope);

    match method {
        "trim" => format!("{recv}.trim().to_string()"),
        "toLowerCase" => format!("{recv}.to_lowercase()"),
        "toUpperCase" => format!("{recv}.to_uppercase()"),
        "toString" => format!("format!(\"{{}}\", {recv})"),
        "includes" => {
            let Some(arg) = args.first() else {
                return "false".to_string();
            };
            if matches!(recv_ty, Some(TypeIR::String)) {
                format!("{recv}.contains({})", emit_expr_as_str(arg, ctx, scope))
            } else {
                format!("{recv}.contains(&{})", emit_expr(arg, ctx, scope))
            }
        }
        "startsWith" => {
            let arg = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.starts_with({arg})")
        }
        "endsWith" => {
            let arg = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.ends_with({arg})")
        }
        "split" => {
            let sep = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.split({sep}).map(|s| s.to_string()).collect::<Vec<_>>()")
        }
        "join" => {
            let sep = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\",\"".to_string());
            format!("{recv}.join({sep})")
        }
        "push" => {
            let arg = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "()".to_string());
            format!("{recv}.push({arg})")
        }
        "filter" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, true, ctx, scope);
                format!(
                    "{recv}.iter().filter(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).cloned().collect::<Vec<_>>()"
                )
            } else {
                format!("{recv}.clone()")
            }
        }
        "map" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, false, ctx, scope);
                format!(
                    "{recv}.iter().map(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }}).collect::<Vec<_>>()"
                )
            } else {
                format!("{recv}.clone()")
            }
        }
        "find" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, true, ctx, scope);
                format!(
                    "{recv}.iter().find(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).cloned()"
                )
            } else {
                "None".to_string()
            }
        }
        "some" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, true, ctx, scope);
                format!(
                    "{recv}.iter().any(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }})"
                )
            } else {
                "false".to_string()
            }
        }
        "every" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, true, ctx, scope);
                format!(
                    "{recv}.iter().all(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }})"
                )
            } else {
                "true".to_string()
            }
        }
        "replace" => {
            let from = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            let to = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.replacen({from}, {to}, 1)")
        }
        "replaceAll" => {
            let from = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            let to = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.replace({from}, {to})")
        }
        "indexOf" => {
            let Some(arg) = args.first() else {
                return "(-1.0_f64)".to_string();
            };
            if matches!(recv_ty, Some(TypeIR::String)) {
                format!(
                    "{recv}.find({}).map(|i| i as f64).unwrap_or(-1.0_f64)",
                    emit_expr_as_str(arg, ctx, scope)
                )
            } else {
                format!(
                    "{recv}.iter().position(|__item| __item == &{}).map(|i| i as f64).unwrap_or(-1.0_f64)",
                    emit_expr(arg, ctx, scope)
                )
            }
        }
        "findIndex" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let (param_name, body_code) =
                    emit_iter_callback(params, body, &recv_ty, true, ctx, scope);
                format!(
                    "{recv}.iter().position(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).map(|i| i as f64).unwrap_or(-1.0_f64)"
                )
            } else {
                "(-1.0_f64)".to_string()
            }
        }
        "slice" => {
            let Some(start_expr) = args.first() else {
                return format!("{recv}.clone()");
            };
            let start = emit_expr(start_expr, ctx, scope);
            if matches!(recv_ty, Some(TypeIR::String)) {
                if let Some(end_expr) = args.get(1) {
                    let end = emit_expr(end_expr, ctx, scope);
                    format!(
                        "{{ let __s = {recv}.as_str(); let __start = ({start}).max(0.0_f64) as usize; let __end = ({end}).max(0.0_f64) as usize; __s.chars().skip(__start).take(__end.saturating_sub(__start)).collect::<String>() }}"
                    )
                } else {
                    format!(
                        "{recv}.chars().skip(({start}).max(0.0_f64) as usize).collect::<String>()"
                    )
                }
            } else if let Some(end_expr) = args.get(1) {
                let end = emit_expr(end_expr, ctx, scope);
                format!(
                    "{{ let __slice_src = &{recv}; let __start = (({start}).max(0.0_f64) as usize).min(__slice_src.len()); let __end = (({end}).max(0.0_f64) as usize).clamp(__start, __slice_src.len()); __slice_src[__start..__end].to_vec() }}"
                )
            } else {
                format!(
                    "{{ let __slice_src = &{recv}; let __start = (({start}).max(0.0_f64) as usize).min(__slice_src.len()); __slice_src[__start..].to_vec() }}"
                )
            }
        }
        "json" => {
            let target_ty = scope
                .expected_type
                .as_ref()
                .filter(|t| !matches!(t, TypeIR::Any | TypeIR::Void))
                .map(type_ir_to_rust)
                .unwrap_or_else(|| "serde_json::Value".to_string());
            if scope.in_try_block {
                format!("{recv}.json::<{target_ty}>()?")
            } else {
                format!("{recv}.json::<{target_ty}>().unwrap_or_default()")
            }
        }
        "text" => format!("{recv}.text().to_string()"),
        "toFixed" => {
            let prec = args
                .first()
                .map(|a| emit_expr(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            format!("format!(\"{{:.prec$}}\", {recv}, prec = ({prec}) as usize)")
        }
        "call" => {
            let arg = args
                .iter()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{recv}.call({arg})")
        }
        "set" => {
            let arg = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "()".to_string());
            format!("{recv}.set({arg})")
        }
        _ => {
            let emitted_args = args
                .iter()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{recv}.{}({emitted_args})", var_ident(method))
        }
    }
}

fn emit_math_method(
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    let unary = |fn_name: &str| {
        let x = args
            .first()
            .map(|a| emit_expr(a, ctx, scope))
            .unwrap_or_else(|| "0.0_f64".to_string());
        format!("({x}).{fn_name}()")
    };
    match method {
        "floor" => Some(unary("floor")),
        "ceil" => Some(unary("ceil")),
        "round" => Some(unary("round")),
        "abs" => Some(unary("abs")),
        "sqrt" => Some(unary("sqrt")),
        "sin" => Some(unary("sin")),
        "cos" => Some(unary("cos")),
        "tan" => Some(unary("tan")),
        "pow" => {
            let a = args
                .first()
                .map(|x| emit_expr(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            let b = args
                .get(1)
                .map(|x| emit_expr(x, ctx, scope))
                .unwrap_or_else(|| "1.0_f64".to_string());
            Some(format!("({a}).powf({b})"))
        }
        "min" | "max" => {
            let mut iter = args.iter().map(|x| emit_expr(x, ctx, scope));
            let first = iter.next().unwrap_or_else(|| "0.0_f64".to_string());
            let mut acc = format!("({first})");
            for next in iter {
                acc = format!("{acc}.{method}({next})");
            }
            Some(acc)
        }
        _ => None,
    }
}

fn emit_optional_chain(
    object: &ExprIR,
    op: &OptionalChainOp,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let obj_code = emit_expr(object, ctx, scope);
    let obj_ty = infer_expr_type(object, ctx, scope);
    let is_opt = is_option_expr(object, ctx, scope) || obj_ty.is_none();
    let inner_ty = match obj_ty {
        Some(TypeIR::Option(inner)) => Some(*inner),
        other => other,
    };

    let mut inner_scope = scope.child();
    inner_scope.insert(
        "__opt",
        BindingInfo {
            rust_name: "__opt".to_string(),
            kind: VarKind::Local,
            ty: inner_ty.clone(),
            is_fetch_response: false,
        },
    );
    let opt_ident = ExprIR::Ident("__opt".to_string());

    let (body_code, returns_option) = match op {
        OptionalChainOp::Member(prop) => {
            let member_expr = ExprIR::Member {
                object: Box::new(opt_ident),
                property: prop.clone(),
            };
            let returns_opt = is_option_expr(&member_expr, ctx, &inner_scope);
            (
                emit_expr_owned(&member_expr, ctx, &inner_scope),
                returns_opt,
            )
        }
        OptionalChainOp::Index(index) => {
            let idx_code = emit_expr(index, ctx, scope);
            if matches!(inner_ty, Some(TypeIR::Map(_, _))) {
                (format!("__opt.get(&{idx_code}).cloned()"), true)
            } else {
                (format!("__opt.get({idx_code} as usize).cloned()"), true)
            }
        }
        OptionalChainOp::MethodCall { method, args } => {
            let call_expr = ExprIR::MethodCall {
                receiver: Box::new(opt_ident.clone()),
                method: method.clone(),
                args: args.clone(),
            };
            let returns_opt = is_option_expr(&call_expr, ctx, &inner_scope);
            (
                emit_method_call(&opt_ident, method, args, ctx, &inner_scope),
                returns_opt,
            )
        }
        OptionalChainOp::Call(args) => {
            let body = if let Some(TypeIR::Callback { params, .. }) = &inner_ty {
                emit_callback_call("__opt", params.len(), args, ctx, scope)
            } else {
                let emitted_args = args
                    .iter()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("__opt({emitted_args})")
            };
            (body, false)
        }
    };

    if is_opt {
        let combinator = if returns_option { "and_then" } else { "map" };
        format!("{obj_code}.as_ref().{combinator}(|__opt| {body_code})")
    } else if returns_option {
        format!("{{ let __opt = &{obj_code}; {body_code} }}")
    } else {
        format!("{{ let __opt = &{obj_code}; Some({body_code}) }}")
    }
}

fn emit_iter_callback(
    params: &[ParamIR],
    body: &ArrowBody,
    recv_ty: &Option<TypeIR>,
    bool_result: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> (String, String) {
    let elem_ty = match recv_ty {
        Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
        _ => None,
    };
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    let param_name = if let Some(p) = params.first() {
        let rust_p = var_ident(&p.name);
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rust_p.clone(),
                kind: VarKind::Local,
                ty: p.ty.clone().or(elem_ty),
                is_fetch_response: false,
            },
        );
        rust_p
    } else {
        "item".to_string()
    };

    let body_code = match body {
        ArrowBody::Expr(e) => {
            if bool_result {
                emit_bool_expr(e, ctx, &inner_scope)
            } else {
                emit_expr_owned(e, ctx, &inner_scope)
            }
        }
        ArrowBody::Block(stmts) => emit_arrow_block(stmts, bool_result, ctx, &mut inner_scope),
    };

    (param_name, body_code)
}

pub fn emit_arrow_block(
    stmts: &[StmtIR],
    bool_result: bool,
    ctx: &CodegenCtx,
    scope: &mut Scope,
) -> String {
    let mut out = Vec::new();
    let mutables = find_reassigned_locals(stmts);
    for (idx, stmt) in stmts.iter().enumerate() {
        let is_last = idx + 1 == stmts.len();
        if is_last && let StmtIR::Return(Some(e)) = stmt {
            out.push(if bool_result {
                emit_bool_expr(e, ctx, scope)
            } else {
                emit_expr_owned(e, ctx, scope)
            });
            continue;
        }
        out.push(emit_stmt(stmt, ctx, scope, &mutables, 0));
    }
    format!("{{ {} }}", out.join(" "))
}

fn emit_arrow_fn(
    params: &[ParamIR],
    body: &ArrowBody,
    is_async: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let mut bound = HashSet::new();
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    inner_scope.in_async = is_async || scope.in_async;

    let param_list = params
        .iter()
        .map(|p| {
            let rust_p = var_ident(&p.name);
            bound.insert(p.name.clone());
            bound.insert(rust_p.clone());
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rust_p.clone(),
                    kind: VarKind::LambdaParam,
                    ty: p.ty.clone(),
                    is_fetch_response: false,
                },
            );
            if let Some(ty) = &p.ty {
                format!("{rust_p}: {}", type_ir_to_rust(ty))
            } else {
                rust_p
            }
        })
        .collect::<Vec<_>>()
        .join(", ");

    let free = match body {
        ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
        ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
    };
    let clones = clone_preamble(&free, scope);

    let body_str = match body {
        ArrowBody::Expr(e) => {
            let expr_code = emit_expr_owned(e, ctx, &inner_scope);
            if is_async {
                format!("async move {{ {expr_code} }}")
            } else {
                expr_code
            }
        }
        ArrowBody::Block(stmts) => {
            let mutables = find_reassigned_locals(stmts);
            let lines = emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 1);
            if is_async {
                format!("async move {{\n{lines}\n}}")
            } else {
                format!("{{\n{lines}\n}}")
            }
        }
    };

    if clones.is_empty() {
        format!("move |{param_list}| {body_str}")
    } else {
        format!("{{ {} move |{param_list}| {body_str} }}", clones.join(" "))
    }
}

/// Emit a sequence of statements at the given indentation depth.
pub fn emit_stmts(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    depth: usize,
) -> String {
    stmts
        .iter()
        .map(|s| emit_stmt(s, ctx, scope, mutables, depth))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Emit a single [`StmtIR`] at the given indentation depth.
pub fn emit_stmt(
    stmt: &StmtIR,
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    depth: usize,
) -> String {
    let pad = indent(depth);
    match stmt {
        StmtIR::Let {
            name,
            ty,
            init,
            mutable,
        } => {
            let rust_name = var_ident(name);
            let is_fetch = matches!(
                init,
                ExprIR::Await(inner) if matches!(inner.as_ref(), ExprIR::Fetch { .. })
            ) || matches!(init, ExprIR::Fetch { .. });

            let mut init_scope = scope.clone();
            if !is_fetch {
                init_scope.expected_type = ty.clone();
            }

            let is_mut = *mutable || mutables.contains(name) || mutables.contains(&rust_name);
            let mut_kw = if is_mut { "mut " } else { "" };

            // Handle `await fetch(...)` outside try/catch without panicking on network failure.
            if matches!(init, ExprIR::Await(inner) if matches!(inner.as_ref(), ExprIR::Fetch { .. }))
                && !scope.in_try_block
            {
                let fetch_call = emit_expr(init, ctx, &init_scope);
                scope.insert(
                    name.clone(),
                    BindingInfo {
                        rust_name: rust_name.clone(),
                        kind: VarKind::Local,
                        ty: ty.clone(),
                        is_fetch_response: true,
                    },
                );
                return format!(
                    "{pad}let Ok({mut_kw}{rust_name}) = {fetch_call} else {{ return; }};"
                );
            }

            let init_expr = emit_expr_owned(init, ctx, &init_scope);
            let inferred_ty = if is_fetch {
                None
            } else {
                ty.clone()
                    .filter(|t| !matches!(t, TypeIR::Any))
                    .or_else(|| infer_expr_type(init, ctx, scope))
            };

            let ty_ann = if is_fetch {
                String::new()
            } else if let Some(explicit) = ty.as_ref().filter(|t| !matches!(t, TypeIR::Any)) {
                format!(": {}", type_ir_to_rust(explicit))
            } else if matches!(init, ExprIR::ArrayLit(items) if items.is_empty()) {
                ": Vec<serde_json::Value>".to_string()
            } else {
                String::new()
            };

            scope.insert(
                name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Local,
                    ty: inferred_ty,
                    is_fetch_response: is_fetch,
                },
            );

            format!("{pad}let {mut_kw}{rust_name}{ty_ann} = {init_expr};")
        }
        StmtIR::Assign { target, op, value } => {
            if let ExprIR::Member { object, property } = target
                && property == "current"
                && let ExprIR::Ident(name) = object.as_ref()
                && let Some(binding) = scope.get(name)
                && binding.kind == VarKind::Ref
            {
                let val = emit_expr_owned(value, ctx, scope);
                return match op {
                    AssignOp::Assign => {
                        format!("{pad}{}.set({val});", binding.rust_name)
                    }
                    AssignOp::AddAssign => {
                        format!("{pad}{}.update(|v| *v += {val});", binding.rust_name)
                    }
                    AssignOp::SubAssign => {
                        format!("{pad}{}.update(|v| *v -= {val});", binding.rust_name)
                    }
                    AssignOp::MulAssign => {
                        format!("{pad}{}.update(|v| *v *= {val});", binding.rust_name)
                    }
                    AssignOp::DivAssign => {
                        format!("{pad}{}.update(|v| *v /= {val});", binding.rust_name)
                    }
                    AssignOp::ModAssign => {
                        format!("{pad}{}.update(|v| *v %= {val});", binding.rust_name)
                    }
                };
            }
            let op_str = match op {
                AssignOp::Assign => "=",
                AssignOp::AddAssign => "+=",
                AssignOp::SubAssign => "-=",
                AssignOp::MulAssign => "*=",
                AssignOp::DivAssign => "/=",
                AssignOp::ModAssign => "%=",
            };
            format!(
                "{pad}{} {op_str} {};",
                emit_place_expr(target, ctx, scope),
                emit_expr_owned(value, ctx, scope)
            )
        }
        StmtIR::Expr(expr) => format!("{pad}{};", emit_expr(expr, ctx, scope)),
        StmtIR::Return(opt) => match opt {
            None => {
                if scope.in_try_block {
                    format!("{pad}return Ok(());")
                } else {
                    format!("{pad}return;")
                }
            }
            Some(e) => {
                if scope.in_try_block {
                    format!(
                        "{pad}// return value inside try block\n{pad}let _ = {};\n{pad}return Ok(());",
                        emit_expr(e, ctx, scope)
                    )
                } else {
                    format!("{pad}return {};", emit_expr_owned(e, ctx, scope))
                }
            }
        },
        StmtIR::Throw(expr) => {
            let msg = emit_expr(expr, ctx, scope);
            if scope.in_try_block {
                format!("{pad}return Err(anyhow::anyhow!(\"{{}}\", {msg}));")
            } else {
                format!("{pad}// uncaught throw: {msg}")
            }
        }
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let mut then_scope = scope.child();
            let then_body = emit_stmts(consequent, ctx, &mut then_scope, mutables, depth + 1);
            if let Some(alt) = alternate {
                let mut else_scope = scope.child();
                let else_body = emit_stmts(alt, ctx, &mut else_scope, mutables, depth + 1);
                format!("{pad}if {cond} {{\n{then_body}\n{pad}}} else {{\n{else_body}\n{pad}}}")
            } else {
                format!("{pad}if {cond} {{\n{then_body}\n{pad}}}")
            }
        }
        StmtIR::TryCatch {
            try_body,
            catch_param,
            catch_body,
        } => {
            let use_async = scope.in_async || stmts_contain_await(try_body);
            let mut try_scope = scope.child();
            try_scope.in_try_block = true;
            try_scope.in_async = try_scope.in_async || use_async;
            let inner_muts = find_reassigned_locals(try_body);
            let try_code = emit_stmts(try_body, ctx, &mut try_scope, &inner_muts, depth + 1);

            let mut catch_scope = scope.child();
            let mut catch_lines = Vec::new();
            if let Some(param) = catch_param {
                let p_rust = var_ident(param);
                catch_scope.insert(
                    param.clone(),
                    BindingInfo {
                        rust_name: p_rust.clone(),
                        kind: VarKind::Local,
                        ty: Some(TypeIR::String),
                        is_fetch_response: false,
                    },
                );
                catch_lines.push(format!(
                    "{}let {p_rust} = __err.to_string();",
                    indent(depth + 1)
                ));
            }
            let catch_muts = find_reassigned_locals(catch_body);
            let rendered_catch =
                emit_stmts(catch_body, ctx, &mut catch_scope, &catch_muts, depth + 1);
            if !rendered_catch.is_empty() {
                catch_lines.push(rendered_catch);
            }
            let catch_code = catch_lines.join("\n");

            if use_async {
                format!(
                    "{pad}let __try_res: anyhow::Result<()> = async {{\n{try_code}\n{}Ok(())\n{pad}}}.await;\n{pad}if let Err(__err) = __try_res {{\n{catch_code}\n{pad}}}",
                    indent(depth + 1)
                )
            } else {
                format!(
                    "{pad}let __try_res: anyhow::Result<()> = (|| -> anyhow::Result<()> {{\n{try_code}\n{}Ok(())\n{pad}}})();\n{pad}if let Err(__err) = __try_res {{\n{catch_code}\n{pad}}}",
                    indent(depth + 1)
                )
            }
        }
        StmtIR::PreventDefault => format!("{pad}// preventDefault handled by native runtime"),
        StmtIR::NativeRust(code) => indent_block(code, depth),
    }
}

fn emit_place_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::Ident(name) => scope
            .get(name)
            .map(|b| b.rust_name.clone())
            .unwrap_or_else(|| var_ident(name)),
        ExprIR::Index { object, index } => {
            let obj = emit_place_expr(object, ctx, scope);
            let idx = emit_expr(index, ctx, scope);
            format!("{obj}[{idx} as usize]")
        }
        ExprIR::Member { object, property } => {
            let obj = emit_place_expr(object, ctx, scope);
            let field_name = match infer_expr_type(object, ctx, scope) {
                Some(TypeIR::Named(struct_name)) => ctx
                    .lookup_struct_field(&struct_name, property)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(property)),
                _ => var_ident(property),
            };
            format!("{obj}.{field_name}")
        }
        other => emit_expr(other, ctx, scope),
    }
}

fn root_ident_name(expr: &ExprIR) -> Option<&str> {
    match expr {
        ExprIR::Ident(name) => Some(name.as_str()),
        ExprIR::Member { object, .. } | ExprIR::Index { object, .. } => root_ident_name(object),
        _ => None,
    }
}

/// Find variables declared inside `stmts` that are later reassigned or mutated in place.
pub fn find_reassigned_locals(stmts: &[StmtIR]) -> HashSet<String> {
    let mut out = HashSet::new();
    for stmt in stmts {
        match stmt {
            StmtIR::Assign { target, .. } => {
                if let Some(name) = root_ident_name(target) {
                    out.insert(name.to_string());
                    out.insert(var_ident(name));
                }
            }
            StmtIR::Expr(ExprIR::MethodCall {
                receiver, method, ..
            }) if matches!(method.as_str(), "push" | "pop") => {
                if let Some(name) = root_ident_name(receiver) {
                    out.insert(name.to_string());
                    out.insert(var_ident(name));
                }
            }
            StmtIR::If {
                consequent,
                alternate,
                ..
            } => {
                out.extend(find_reassigned_locals(consequent));
                if let Some(alt) = alternate {
                    out.extend(find_reassigned_locals(alt));
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_body,
                ..
            } => {
                out.extend(find_reassigned_locals(try_body));
                out.extend(find_reassigned_locals(catch_body));
            }
            _ => {}
        }
    }
    out
}

pub fn stmts_contain_await(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(stmt_contains_await)
}

fn stmt_contains_await(stmt: &StmtIR) -> bool {
    match stmt {
        StmtIR::Let { init, .. } | StmtIR::Assign { value: init, .. } | StmtIR::Expr(init) => {
            expr_contains_await(init)
        }
        StmtIR::Return(Some(e)) | StmtIR::Throw(e) => expr_contains_await(e),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_await(test)
                || stmts_contain_await(consequent)
                || alternate.as_deref().is_some_and(stmts_contain_await)
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            ..
        } => stmts_contain_await(try_body) || stmts_contain_await(catch_body),
        StmtIR::Return(None) | StmtIR::PreventDefault | StmtIR::NativeRust(_) => false,
    }
}

fn expr_contains_await(expr: &ExprIR) -> bool {
    match expr {
        ExprIR::Await(_) => true,
        ExprIR::Member { object, .. } => expr_contains_await(object),
        ExprIR::Index { object, index } => {
            expr_contains_await(object) || expr_contains_await(index)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_contains_await(left) || expr_contains_await(right)
        }
        ExprIR::Unary { operand, .. } => expr_contains_await(operand),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_await(test)
                || expr_contains_await(consequent)
                || expr_contains_await(alternate)
        }
        ExprIR::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Expr(e) => expr_contains_await(e),
            TemplatePart::Literal(_) => false,
        }),
        ExprIR::ArrayLit(items) => items.iter().any(|i| match i {
            SpreadItem::Item(e) | SpreadItem::Spread(e) => expr_contains_await(e),
        }),
        ExprIR::ObjectLit { spread, fields, .. } => {
            spread.as_deref().is_some_and(expr_contains_await)
                || fields.iter().any(|f| expr_contains_await(&f.value))
        }
        ExprIR::Call { callee, args } => {
            expr_contains_await(callee) || args.iter().any(expr_contains_await)
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_contains_await(receiver) || args.iter().any(expr_contains_await)
        }
        ExprIR::OptionalChain { object, op } => {
            expr_contains_await(object)
                || match op {
                    OptionalChainOp::Member(_) => false,
                    OptionalChainOp::Index(idx) => expr_contains_await(idx),
                    OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                        args.iter().any(expr_contains_await)
                    }
                }
        }
        ExprIR::ArrowFn { .. } => false,
        ExprIR::Fetch { url, body, .. } => {
            expr_contains_await(url) || body.as_deref().is_some_and(expr_contains_await)
        }
        _ => false,
    }
}

/// Infer the IR type of an expression when determinable from the scope and context.
pub fn infer_expr_type(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> Option<TypeIR> {
    match expr {
        ExprIR::StringLit(_) | ExprIR::Template(_) | ExprIR::EventTargetValue => {
            Some(TypeIR::String)
        }
        ExprIR::NumberLit(_) => Some(TypeIR::Number),
        ExprIR::BoolLit(_) => Some(TypeIR::Bool),
        ExprIR::NullLit => Some(TypeIR::Option(Box::new(TypeIR::Any))),
        ExprIR::Ident(name) => scope
            .get(name)
            .and_then(|b| b.ty.clone())
            .or_else(|| ctx.shaders.get(name).map(|_| TypeIR::String))
            .or_else(|| ctx.constants.get(name).and_then(|(_, t)| t.clone())),
        ExprIR::Member { object, property } => {
            if matches!(object.as_ref(), ExprIR::Ident(name) if name == "Math") && property == "PI"
            {
                return Some(TypeIR::Number);
            }
            if property == "length" {
                return Some(TypeIR::Number);
            }
            if let ExprIR::Ident(name) = object.as_ref()
                && let Some(binding) = scope.get(name)
            {
                if property == "current" && binding.kind == VarKind::Ref {
                    return binding.ty.clone();
                }
                if binding.kind == VarKind::Params {
                    return Some(TypeIR::Option(Box::new(TypeIR::String)));
                }
                if binding.kind == VarKind::Location
                    && matches!(property.as_str(), "pathname" | "search" | "hash")
                {
                    return Some(TypeIR::String);
                }
                if binding.is_fetch_response {
                    return match property.as_str() {
                        "ok" => Some(TypeIR::Bool),
                        "status" => Some(TypeIR::Number),
                        _ => None,
                    };
                }
            }
            if let Some(TypeIR::Named(struct_name)) = infer_expr_type(object, ctx, scope) {
                return ctx.lookup_struct_field(&struct_name, property).map(|f| {
                    if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                        TypeIR::Option(Box::new(f.ty.clone()))
                    } else {
                        f.ty.clone()
                    }
                });
            }
            None
        }
        ExprIR::Index { object, .. } => match infer_expr_type(object, ctx, scope) {
            Some(TypeIR::Array(inner)) => Some(*inner),
            Some(TypeIR::Map(_, val)) => Some(TypeIR::Option(val)),
            _ => None,
        },
        ExprIR::Binary { op, left, right } => match op {
            BinaryOp::Add => {
                if is_string_expr(left, ctx, scope) || is_string_expr(right, ctx, scope) {
                    Some(TypeIR::String)
                } else {
                    Some(TypeIR::Number)
                }
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => Some(TypeIR::Number),
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge
            | BinaryOp::And
            | BinaryOp::Or => Some(TypeIR::Bool),
            BinaryOp::NullishCoalesce => infer_expr_type(right, ctx, scope),
        },
        ExprIR::Unary { op, .. } => match op {
            UnaryOp::Not => Some(TypeIR::Bool),
            UnaryOp::Neg | UnaryOp::Plus => Some(TypeIR::Number),
            UnaryOp::TypeOf => Some(TypeIR::String),
        },
        ExprIR::Conditional {
            consequent,
            alternate,
            ..
        } => infer_expr_type(consequent, ctx, scope)
            .or_else(|| infer_expr_type(alternate, ctx, scope)),
        ExprIR::ObjectLit {
            type_hint: Some(name),
            ..
        } => Some(TypeIR::Named(name.clone())),
        ExprIR::ObjectLit {
            spread: Some(s), ..
        } => infer_expr_type(s, ctx, scope),
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => {
            if let ExprIR::Ident(name) = receiver.as_ref() {
                if name == "Math"
                    && matches!(
                        method.as_str(),
                        "floor"
                            | "ceil"
                            | "round"
                            | "abs"
                            | "sqrt"
                            | "sin"
                            | "cos"
                            | "tan"
                            | "pow"
                            | "min"
                            | "max"
                    )
                {
                    return Some(TypeIR::Number);
                }
                if name == "JSON" {
                    return match method.as_str() {
                        "stringify" => Some(TypeIR::String),
                        "parse" => Some(TypeIR::JsonValue),
                        _ => None,
                    };
                }
            }
            match method.as_str() {
                "trim" | "toLowerCase" | "toUpperCase" | "join" | "text" | "toString"
                | "toFixed" | "replace" | "replaceAll" => Some(TypeIR::String),
                "indexOf" | "findIndex" => Some(TypeIR::Number),
                "slice" => infer_expr_type(receiver, ctx, scope),
                "includes" | "startsWith" | "endsWith" | "some" | "every" => Some(TypeIR::Bool),
                "split" => Some(TypeIR::Array(Box::new(TypeIR::String))),
                "filter" => infer_expr_type(receiver, ctx, scope),
                "find" => match infer_expr_type(receiver, ctx, scope) {
                    Some(TypeIR::Array(inner)) => Some(TypeIR::Option(inner)),
                    _ => None,
                },
                "map" => {
                    if let Some(ExprIR::ArrowFn {
                        params,
                        body: ArrowBody::Expr(e),
                        ..
                    }) = args.first()
                    {
                        let mut inner_scope = scope.child();
                        if let (Some(p), Some(TypeIR::Array(elem))) =
                            (params.first(), infer_expr_type(receiver, ctx, scope))
                        {
                            inner_scope.insert(
                                p.name.clone(),
                                BindingInfo {
                                    rust_name: var_ident(&p.name),
                                    kind: VarKind::Local,
                                    ty: p.ty.clone().or(Some(*elem)),
                                    is_fetch_response: false,
                                },
                            );
                        }
                        infer_expr_type(e, ctx, &inner_scope).map(|t| TypeIR::Array(Box::new(t)))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        ExprIR::OptionalChain { object, op } => {
            let inner_obj_ty = match infer_expr_type(object, ctx, scope) {
                Some(TypeIR::Option(inner)) => Some(*inner),
                other => other,
            };
            let mut inner_scope = scope.child();
            inner_scope.insert(
                "__opt",
                BindingInfo {
                    rust_name: "__opt".to_string(),
                    kind: VarKind::Local,
                    ty: inner_obj_ty.clone(),
                    is_fetch_response: false,
                },
            );
            let opt_ident = ExprIR::Ident("__opt".to_string());
            let result_ty = match op {
                OptionalChainOp::Member(prop) => infer_expr_type(
                    &ExprIR::Member {
                        object: Box::new(opt_ident),
                        property: prop.clone(),
                    },
                    ctx,
                    &inner_scope,
                ),
                OptionalChainOp::Index(_) => match inner_obj_ty {
                    Some(TypeIR::Array(inner)) => Some(*inner),
                    Some(TypeIR::Map(_, val)) => Some(*val),
                    _ => None,
                },
                OptionalChainOp::MethodCall { method, args } => infer_expr_type(
                    &ExprIR::MethodCall {
                        receiver: Box::new(opt_ident),
                        method: method.clone(),
                        args: args.clone(),
                    },
                    ctx,
                    &inner_scope,
                ),
                OptionalChainOp::Call(_) => match inner_obj_ty {
                    Some(TypeIR::Callback { ret, .. }) => Some(*ret),
                    _ => None,
                },
            };
            Some(match result_ty {
                Some(TypeIR::Option(inner)) => TypeIR::Option(inner),
                Some(inner) => TypeIR::Option(Box::new(inner)),
                None => TypeIR::Option(Box::new(TypeIR::Any)),
            })
        }
        ExprIR::Unsupported { .. } => Some(TypeIR::Option(Box::new(TypeIR::String))),
        ExprIR::Call { callee, .. } => {
            if let ExprIR::Ident(name) = callee.as_ref() {
                match name.as_str() {
                    "Number" | "parseInt" | "parseFloat" => Some(TypeIR::Number),
                    "String" => Some(TypeIR::String),
                    "Boolean" => Some(TypeIR::Bool),
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn is_string_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    matches!(infer_expr_type(expr, ctx, scope), Some(TypeIR::String))
}

pub fn is_option_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    matches!(
        expr,
        ExprIR::NullLit | ExprIR::OptionalChain { .. } | ExprIR::Unsupported { .. }
    ) || matches!(infer_expr_type(expr, ctx, scope), Some(TypeIR::Option(_)))
}

/// Build `let x = x.clone();` preamble statements for captured non-Copy outer variables.
pub fn clone_preamble(free_vars: &[String], scope: &Scope) -> Vec<String> {
    free_vars
        .iter()
        .filter_map(|rust_name| {
            let binding = scope.get(rust_name)?;
            if Scope::is_copy_binding(binding) {
                return None;
            }
            Some(format!(
                "let {} = {}.clone();",
                binding.rust_name, binding.rust_name
            ))
        })
        .collect()
}

/// Collect deterministic sorted Rust names of free variables referenced inside `expr`.
pub fn collect_free_vars_expr(
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    visit_expr_free(expr, ctx, scope, bound, &mut out);
    out.into_iter().collect()
}

/// Collect deterministic sorted Rust names of free variables referenced inside `stmts`.
pub fn collect_free_vars_stmts(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &Scope,
    initial_bound: &HashSet<String>,
) -> Vec<String> {
    let mut bound = initial_bound.clone();
    let mut out = BTreeSet::new();
    visit_stmts_free(stmts, ctx, scope, &mut bound, &mut out);
    out.into_iter().collect()
}

/// Collect deterministic sorted Rust names of free variables referenced inside `node`.
pub fn collect_free_vars_view(
    node: &ViewNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    visit_view_free(node, ctx, scope, bound, &mut out);
    out.into_iter().collect()
}

fn record_ident(name: &str, scope: &Scope, bound: &HashSet<String>, out: &mut BTreeSet<String>) {
    let snake = var_ident(name);
    if bound.contains(name) || bound.contains(&snake) {
        return;
    }
    if let Some(binding) = scope.get(name) {
        out.insert(binding.rust_name.clone());
    }
}

fn visit_expr_free(
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match expr {
        ExprIR::Ident(name) => record_ident(name, scope, bound, out),
        ExprIR::Member { object, .. } => visit_expr_free(object, ctx, scope, bound, out),
        ExprIR::Index { object, index } => {
            visit_expr_free(object, ctx, scope, bound, out);
            visit_expr_free(index, ctx, scope, bound, out);
        }
        ExprIR::Binary { left, right, .. } => {
            visit_expr_free(left, ctx, scope, bound, out);
            visit_expr_free(right, ctx, scope, bound, out);
        }
        ExprIR::Unary { operand, .. } => visit_expr_free(operand, ctx, scope, bound, out),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_free(test, ctx, scope, bound, out);
            visit_expr_free(consequent, ctx, scope, bound, out);
            visit_expr_free(alternate, ctx, scope, bound, out);
        }
        ExprIR::Template(parts) => {
            for part in parts {
                if let TemplatePart::Expr(e) = part {
                    visit_expr_free(e, ctx, scope, bound, out);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => {
                        visit_expr_free(e, ctx, scope, bound, out);
                    }
                }
            }
        }
        ExprIR::ObjectLit { spread, fields, .. } => {
            if let Some(s) = spread {
                visit_expr_free(s, ctx, scope, bound, out);
            }
            for f in fields {
                visit_expr_free(&f.value, ctx, scope, bound, out);
            }
        }
        ExprIR::Call { callee, args } => {
            visit_expr_free(callee, ctx, scope, bound, out);
            for a in args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            visit_expr_free(receiver, ctx, scope, bound, out);
            for a in args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            visit_expr_free(object, ctx, scope, bound, out);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(idx) => visit_expr_free(idx, ctx, scope, bound, out),
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        visit_expr_free(a, ctx, scope, bound, out);
                    }
                }
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            let mut inner = bound.clone();
            for p in params {
                inner.insert(p.name.clone());
                inner.insert(var_ident(&p.name));
            }
            match body {
                ArrowBody::Expr(e) => visit_expr_free(e, ctx, scope, &inner, out),
                ArrowBody::Block(stmts) => visit_stmts_free(stmts, ctx, scope, &mut inner, out),
            }
        }
        ExprIR::Await(inner) => visit_expr_free(inner, ctx, scope, bound, out),
        ExprIR::Fetch { url, body, .. } => {
            visit_expr_free(url, ctx, scope, bound, out);
            if let Some(b) = body {
                visit_expr_free(b, ctx, scope, bound, out);
            }
        }
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::EventTargetValue
        | ExprIR::NativeRust(_)
        | ExprIR::Unsupported { .. } => {}
    }
}

fn visit_stmts_free(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &mut HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    for stmt in stmts {
        match stmt {
            StmtIR::Let { name, init, .. } => {
                visit_expr_free(init, ctx, scope, bound, out);
                bound.insert(name.clone());
                bound.insert(var_ident(name));
            }
            StmtIR::Assign { target, value, .. } => {
                visit_expr_free(target, ctx, scope, bound, out);
                visit_expr_free(value, ctx, scope, bound, out);
            }
            StmtIR::Expr(e) | StmtIR::Return(Some(e)) | StmtIR::Throw(e) => {
                visit_expr_free(e, ctx, scope, bound, out);
            }
            StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                visit_expr_free(test, ctx, scope, bound, out);
                let mut then_bound = bound.clone();
                visit_stmts_free(consequent, ctx, scope, &mut then_bound, out);
                if let Some(alt) = alternate {
                    let mut else_bound = bound.clone();
                    visit_stmts_free(alt, ctx, scope, &mut else_bound, out);
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_param,
                catch_body,
            } => {
                let mut try_bound = bound.clone();
                visit_stmts_free(try_body, ctx, scope, &mut try_bound, out);
                let mut catch_bound = bound.clone();
                if let Some(p) = catch_param {
                    catch_bound.insert(p.clone());
                    catch_bound.insert(var_ident(p));
                }
                visit_stmts_free(catch_body, ctx, scope, &mut catch_bound, out);
            }
            StmtIR::Return(None) | StmtIR::PreventDefault | StmtIR::NativeRust(_) => {}
        }
    }
}

fn visit_view_free(
    node: &ViewNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match node {
        ViewNodeIR::Element(el) => visit_element_free(el, ctx, scope, bound, out),
        ViewNodeIR::ExprText(e) => visit_expr_free(e, ctx, scope, bound, out),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            if let Some(k) = key {
                visit_expr_free(k, ctx, scope, bound, out);
            }
            for (_, v) in props {
                visit_expr_free(v, ctx, scope, bound, out);
            }
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_free(test, ctx, scope, bound, out);
            visit_view_free(consequent, ctx, scope, bound, out);
            if let Some(alt) = alternate {
                visit_view_free(alt, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::List {
            iterable,
            item_var,
            index_var,
            key_expr,
            item_view,
        } => {
            visit_expr_free(iterable, ctx, scope, bound, out);
            let mut inner = bound.clone();
            inner.insert(item_var.clone());
            inner.insert(var_ident(item_var));
            if let Some(idx) = index_var {
                inner.insert(idx.clone());
                inner.insert(var_ident(idx));
            }
            if let Some(k) = key_expr {
                visit_expr_free(k, ctx, scope, &inner, out);
            }
            visit_view_free(item_view, ctx, scope, &inner, out);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                visit_view_free(&r.element, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Link {
            to,
            dynamic_class,
            children,
            ..
        } => {
            visit_expr_free(to, ctx, scope, bound, out);
            if let Some(dc) = dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Canvas3D(canvas) => {
            if let Some(dc) = &canvas.dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            if let Some(fov) = &canvas.camera.fov {
                visit_expr_free(fov, ctx, scope, bound, out);
            }
            if let Some(pos) = &canvas.camera.position {
                visit_vec3_free(pos, ctx, scope, bound, out);
            }
            if let Some(target) = &canvas.camera.target {
                visit_vec3_free(target, ctx, scope, bound, out);
            }
            for child in &canvas.children {
                visit_scene_node_free(child, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::WgslCanvas(wgsl) => {
            if let Some(dc) = &wgsl.dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            visit_expr_free(&wgsl.wgsl, ctx, scope, bound, out);
            for (_, val) in &wgsl.uniforms {
                visit_expr_free(val, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Text(_) | ViewNodeIR::EscapeHatch { .. } | ViewNodeIR::Empty => {}
    }
}

fn visit_vec3_free(
    vec: &Vec3IR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    visit_expr_free(&vec.x, ctx, scope, bound, out);
    visit_expr_free(&vec.y, ctx, scope, bound, out);
    visit_expr_free(&vec.z, ctx, scope, bound, out);
}

fn visit_scene_node_free(
    node: &SceneNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match node {
        SceneNodeIR::AmbientLight { color, intensity } => {
            if let Some(c) = color {
                visit_expr_free(c, ctx, scope, bound, out);
            }
            if let Some(i) = intensity {
                visit_expr_free(i, ctx, scope, bound, out);
            }
        }
        SceneNodeIR::DirectionalLight {
            color,
            intensity,
            position,
        }
        | SceneNodeIR::PointLight {
            color,
            intensity,
            position,
        } => {
            if let Some(c) = color {
                visit_expr_free(c, ctx, scope, bound, out);
            }
            if let Some(i) = intensity {
                visit_expr_free(i, ctx, scope, bound, out);
            }
            if let Some(p) = position {
                visit_vec3_free(p, ctx, scope, bound, out);
            }
        }
        SceneNodeIR::Mesh {
            geometry,
            material,
            position,
            rotation,
            scale,
            spin,
        } => {
            let geom_args = match geometry {
                GeometryIR::Box { args }
                | GeometryIR::Sphere { args }
                | GeometryIR::Plane { args }
                | GeometryIR::Torus { args }
                | GeometryIR::Cylinder { args } => args,
            };
            for a in geom_args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
            match material {
                MaterialIR::Standard {
                    color,
                    roughness,
                    metalness,
                    wireframe,
                } => {
                    if let Some(c) = color {
                        visit_expr_free(c, ctx, scope, bound, out);
                    }
                    if let Some(r) = roughness {
                        visit_expr_free(r, ctx, scope, bound, out);
                    }
                    if let Some(m) = metalness {
                        visit_expr_free(m, ctx, scope, bound, out);
                    }
                    if let Some(w) = wireframe {
                        visit_expr_free(w, ctx, scope, bound, out);
                    }
                }
                MaterialIR::Basic { color, wireframe } => {
                    if let Some(c) = color {
                        visit_expr_free(c, ctx, scope, bound, out);
                    }
                    if let Some(w) = wireframe {
                        visit_expr_free(w, ctx, scope, bound, out);
                    }
                }
                MaterialIR::Shader { wgsl, uniforms } => {
                    visit_expr_free(wgsl, ctx, scope, bound, out);
                    for (_, val) in uniforms {
                        visit_expr_free(val, ctx, scope, bound, out);
                    }
                }
            }
            for vec in [position, rotation, scale, spin].into_iter().flatten() {
                visit_vec3_free(vec, ctx, scope, bound, out);
            }
        }
        SceneNodeIR::Group {
            position,
            rotation,
            scale,
            children,
        } => {
            for vec in [position, rotation, scale].into_iter().flatten() {
                visit_vec3_free(vec, ctx, scope, bound, out);
            }
            for child in children {
                visit_scene_node_free(child, ctx, scope, bound, out);
            }
        }
    }
}

fn visit_element_free(
    el: &ElementNode,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    if let Some(dc) = &el.dynamic_class {
        visit_expr_free(dc, ctx, scope, bound, out);
    }
    for (_, v) in &el.dynamic_style {
        visit_expr_free(v, ctx, scope, bound, out);
    }
    if let Some(k) = &el.key {
        visit_expr_free(k, ctx, scope, bound, out);
    }
    for (_, attr) in &el.attrs {
        if let rusty_ir::AttrValue::Dynamic(e) = attr {
            visit_expr_free(e, ctx, scope, bound, out);
        }
    }
    for ev in &el.events {
        visit_expr_free(&ev.handler, ctx, scope, bound, out);
    }
    for c in &el.children {
        visit_view_free(c, ctx, scope, bound, out);
    }
}

/// Detect whether a handler should be lowered as a 0-arg event callback (e.g., `handleAdd(event)`).
pub fn handler_is_zero_arg_event(
    handler: &rusty_ir::HandlerIR,
    event_bound_handlers: &HashSet<String>,
) -> bool {
    if handler.params.is_empty() {
        return true;
    }
    if handler.params.len() == 1 {
        let p = &handler.params[0];
        let is_any_or_event = match p.ty.as_ref() {
            None | Some(TypeIR::Any | TypeIR::Void) => true,
            Some(TypeIR::Named(name)) => is_dom_event_type_name(name),
            _ => false,
        };
        let has_prevent_default = handler
            .body
            .iter()
            .any(|s| matches!(s, StmtIR::PreventDefault));
        let bound_to_zero_arg_event = event_bound_handlers.contains(&handler.name)
            || event_bound_handlers.contains(&var_ident(&handler.name));
        if is_any_or_event && (has_prevent_default || bound_to_zero_arg_event) {
            return true;
        }
    }
    false
}

/// Collect names of handlers referenced by `Click` or `Submit` events in a view subtree.
pub fn collect_zero_arg_event_handlers(node: &ViewNodeIR, out: &mut HashSet<String>) {
    match node {
        ViewNodeIR::Element(el) => {
            for ev in &el.events {
                if matches!(
                    ev.event,
                    rusty_ir::EventKind::Click | rusty_ir::EventKind::Submit
                ) && let ExprIR::Ident(name) = &ev.handler
                {
                    out.insert(name.clone());
                    out.insert(var_ident(name));
                }
            }
            for c in &el.children {
                collect_zero_arg_event_handlers(c, out);
            }
        }
        ViewNodeIR::ComponentCall { children, .. }
        | ViewNodeIR::Fragment(children)
        | ViewNodeIR::Router { children }
        | ViewNodeIR::Link { children, .. } => {
            for c in children {
                collect_zero_arg_event_handlers(c, out);
            }
        }
        ViewNodeIR::Conditional {
            consequent,
            alternate,
            ..
        } => {
            collect_zero_arg_event_handlers(consequent, out);
            if let Some(alt) = alternate {
                collect_zero_arg_event_handlers(alt, out);
            }
        }
        ViewNodeIR::List { item_view, .. } => {
            collect_zero_arg_event_handlers(item_view, out);
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                collect_zero_arg_event_handlers(&r.element, out);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::ExprText(_)
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::Empty => {}
    }
}
