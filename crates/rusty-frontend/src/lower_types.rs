use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    BindingPatternKind, PropertyKey, TSEnumDeclaration, TSInterfaceDeclaration, TSLiteral,
    TSSignature, TSType, TSTypeAliasDeclaration, TSTypeName, TSTypeParameterDeclaration,
};
use rusty_ir::{
    ArrowBody, AttrValue, ExprIR, FieldDef, HookIR, OptionalChainOp, ParamIR, RouteNode,
    SpreadItem, StmtIR, SwitchCaseIR, TemplatePart, TypeDef, TypeIR, ViewNodeIR,
    sanitize_rust_ident, to_snake_case,
};

/// Collect declared TypeScript generic type parameter names (e.g. `<T, K>`).
pub fn collect_ts_type_params<'a>(
    decl: Option<&'a TSTypeParameterDeclaration<'a>>,
) -> HashSet<&'a str> {
    decl.map(|tp| tp.params.iter().map(|p| p.name.name.as_str()).collect())
        .unwrap_or_default()
}

/// Replace references to declared TS generic type parameters with `TypeIR::JsonValue`
/// since generated Rust functions/structs do not emit generic parameter lists.
pub fn erase_type_params(ty: TypeIR, params: &HashSet<&str>) -> TypeIR {
    if params.is_empty() {
        return ty;
    }
    match ty {
        TypeIR::Named(ref name) if params.contains(name.as_str()) => TypeIR::JsonValue,
        TypeIR::Array(inner) => TypeIR::Array(Box::new(erase_type_params(*inner, params))),
        TypeIR::Tuple(items) => TypeIR::Tuple(
            items
                .into_iter()
                .map(|t| erase_type_params(t, params))
                .collect(),
        ),
        TypeIR::Option(inner) => TypeIR::Option(Box::new(erase_type_params(*inner, params))),
        TypeIR::Map(k, v) => TypeIR::Map(
            Box::new(erase_type_params(*k, params)),
            Box::new(erase_type_params(*v, params)),
        ),
        TypeIR::Callback {
            params: cb_params,
            ret,
        } => TypeIR::Callback {
            params: cb_params
                .into_iter()
                .map(|p| erase_type_params(p, params))
                .collect(),
            ret: Box::new(erase_type_params(*ret, params)),
        },
        TypeIR::InlineStruct(fields) => TypeIR::InlineStruct(
            fields
                .into_iter()
                .map(|mut f| {
                    f.ty = erase_type_params(f.ty, params);
                    f
                })
                .collect(),
        ),
        other => other,
    }
}

/// Recursively erase declared TS generic type parameters across a sequence of statements.
pub fn erase_type_params_in_stmts(stmts: &mut [StmtIR], params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    for stmt in stmts {
        erase_type_params_in_stmt(stmt, params);
    }
}

/// Recursively erase declared TS generic type parameters inside a single statement.
pub fn erase_type_params_in_stmt(stmt: &mut StmtIR, params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    match stmt {
        StmtIR::Let { ty, init, .. } => {
            if let Some(existing) = ty.take() {
                *ty = Some(erase_type_params(existing, params));
            }
            erase_type_params_in_expr(init, params);
        }
        StmtIR::Assign { target, value, .. } => {
            erase_type_params_in_expr(target, params);
            erase_type_params_in_expr(value, params);
        }
        StmtIR::Expr(expr) | StmtIR::Return(Some(expr)) | StmtIR::Throw(expr) => {
            erase_type_params_in_expr(expr, params);
        }
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            erase_type_params_in_expr(test, params);
            erase_type_params_in_stmts(consequent, params);
            if let Some(alt) = alternate {
                erase_type_params_in_stmts(alt, params);
            }
        }
        StmtIR::While { test, body } => {
            erase_type_params_in_expr(test, params);
            erase_type_params_in_stmts(body, params);
        }
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            if let Some(init_stmt) = init {
                erase_type_params_in_stmt(init_stmt, params);
            }
            if let Some(test_expr) = test {
                erase_type_params_in_expr(test_expr, params);
            }
            if let Some(update_stmt) = update {
                erase_type_params_in_stmt(update_stmt, params);
            }
            erase_type_params_in_stmts(body, params);
        }
        StmtIR::ForOf { iterable, body, .. } => {
            erase_type_params_in_expr(iterable, params);
            erase_type_params_in_stmts(body, params);
        }
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            erase_type_params_in_expr(discriminant, params);
            for SwitchCaseIR { test, body } in cases {
                if let Some(test_expr) = test {
                    erase_type_params_in_expr(test_expr, params);
                }
                erase_type_params_in_stmts(body, params);
            }
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            erase_type_params_in_stmts(try_body, params);
            erase_type_params_in_stmts(catch_body, params);
            erase_type_params_in_stmts(finally_body, params);
        }
        StmtIR::Return(None)
        | StmtIR::Break
        | StmtIR::Continue
        | StmtIR::PreventDefault
        | StmtIR::NativeRust(_) => {}
    }
}

/// Recursively erase declared TS generic type parameters inside an expression.
pub fn erase_type_params_in_expr(expr: &mut ExprIR, params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    match expr {
        ExprIR::Member { object, .. } => erase_type_params_in_expr(object, params),
        ExprIR::Index { object, index } => {
            erase_type_params_in_expr(object, params);
            erase_type_params_in_expr(index, params);
        }
        ExprIR::Binary { left, right, .. }
        | ExprIR::Assign {
            target: left,
            value: right,
            ..
        } => {
            erase_type_params_in_expr(left, params);
            erase_type_params_in_expr(right, params);
        }
        ExprIR::Unary { operand: inner, .. }
        | ExprIR::Spread(inner)
        | ExprIR::InstanceOf { expr: inner, .. }
        | ExprIR::Await(inner)
        | ExprIR::Update { target: inner, .. }
        | ExprIR::Delete(inner) => erase_type_params_in_expr(inner, params),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            erase_type_params_in_expr(test, params);
            erase_type_params_in_expr(consequent, params);
            erase_type_params_in_expr(alternate, params);
        }
        ExprIR::Template(parts) => {
            for part in parts {
                if let TemplatePart::Expr(e) = part {
                    erase_type_params_in_expr(e, params);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => {
                        erase_type_params_in_expr(e, params);
                    }
                }
            }
        }
        ExprIR::ObjectLit {
            type_hint,
            spread,
            extra_spreads,
            fields,
            computed_fields,
        } => {
            if let Some(hint) = type_hint.as_deref()
                && params.contains(hint)
            {
                *type_hint = None;
            }
            if let Some(s) = spread {
                erase_type_params_in_expr(s, params);
            }
            for s in extra_spreads {
                erase_type_params_in_expr(s, params);
            }
            for f in fields {
                erase_type_params_in_expr(&mut f.value, params);
            }
            for (k, v) in computed_fields {
                erase_type_params_in_expr(k, params);
                erase_type_params_in_expr(v, params);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            erase_type_params_in_expr(callee, params);
            for arg in args {
                erase_type_params_in_expr(arg, params);
            }
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            erase_type_params_in_expr(receiver, params);
            for arg in args {
                erase_type_params_in_expr(arg, params);
            }
        }
        ExprIR::ArrowFn {
            params: fn_params,
            body,
            ..
        } => {
            for p in fn_params {
                if let Some(existing) = p.ty.take() {
                    p.ty = Some(erase_type_params(existing, params));
                }
                if let Some(default_val) = &mut p.default_value {
                    erase_type_params_in_expr(default_val, params);
                }
            }
            match body {
                ArrowBody::Expr(e) => erase_type_params_in_expr(e, params),
                ArrowBody::Block(stmts) => erase_type_params_in_stmts(stmts, params),
            }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            erase_type_params_in_expr(url, params);
            if let Some(h) = headers {
                erase_type_params_in_expr(h, params);
            }
            if let Some(b) = body {
                erase_type_params_in_expr(b, params);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            erase_type_params_in_expr(object, params);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(idx) => erase_type_params_in_expr(idx, params),
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for arg in args {
                        erase_type_params_in_expr(arg, params);
                    }
                }
            }
        }
        ExprIR::SuperCall(args) => {
            for arg in args {
                erase_type_params_in_expr(arg, params);
            }
        }
        ExprIR::Jsx(view) => erase_type_params_in_view(view, params),
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::Ident(_)
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => {}
    }
}

/// Recursively erase declared TS generic type parameters inside a `ParamIR`.
pub fn erase_type_params_in_param(param: &mut ParamIR, params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    if let Some(existing) = param.ty.take() {
        param.ty = Some(erase_type_params(existing, params));
    }
    if let Some(default_val) = &mut param.default_value {
        erase_type_params_in_expr(default_val, params);
    }
}

/// Recursively erase declared TS generic type parameters inside a `HookIR`.
pub fn erase_type_params_in_hook(hook: &mut HookIR, params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    match hook {
        HookIR::UseState {
            value_type,
            initial,
            ..
        }
        | HookIR::UseRef {
            value_type,
            initial,
            ..
        } => {
            let ty = std::mem::replace(value_type, TypeIR::Any);
            *value_type = erase_type_params(ty, params);
            erase_type_params_in_expr(initial, params);
        }
        HookIR::UseEffect { body, deps, .. } | HookIR::UseLayoutEffect { body, deps, .. } => {
            erase_type_params_in_stmts(body, params);
            if let Some(dep_exprs) = deps {
                for dep in dep_exprs {
                    erase_type_params_in_expr(dep, params);
                }
            }
        }
        HookIR::UseMemo {
            value_type,
            body,
            deps,
            ..
        } => {
            let ty = std::mem::replace(value_type, TypeIR::Any);
            *value_type = erase_type_params(ty, params);
            match body {
                ArrowBody::Expr(e) => erase_type_params_in_expr(e, params),
                ArrowBody::Block(stmts) => erase_type_params_in_stmts(stmts, params),
            }
            for dep in deps {
                erase_type_params_in_expr(dep, params);
            }
        }
        HookIR::UseCallback {
            params: cb_params,
            body,
            deps,
            ..
        } => {
            for p in cb_params {
                erase_type_params_in_param(p, params);
            }
            erase_type_params_in_stmts(body, params);
            for dep in deps {
                erase_type_params_in_expr(dep, params);
            }
        }
        HookIR::UseFrame { body, .. } => {
            erase_type_params_in_stmts(body, params);
        }
        HookIR::UseReducer {
            reducer,
            initial,
            state_type,
            action_type,
            ..
        } => {
            erase_type_params_in_expr(reducer, params);
            erase_type_params_in_expr(initial, params);
            let st = std::mem::replace(state_type, TypeIR::Any);
            *state_type = erase_type_params(st, params);
            let at = std::mem::replace(action_type, TypeIR::Any);
            *action_type = erase_type_params(at, params);
        }
        HookIR::UseContext { value_type, .. } => {
            let ty = std::mem::replace(value_type, TypeIR::Any);
            *value_type = erase_type_params(ty, params);
        }
        HookIR::UseDeferredValue {
            value, value_type, ..
        } => {
            erase_type_params_in_expr(value, params);
            let ty = std::mem::replace(value_type, TypeIR::Any);
            *value_type = erase_type_params(ty, params);
        }
        HookIR::UseNavigate { .. }
        | HookIR::UseParams { .. }
        | HookIR::UseLocation { .. }
        | HookIR::UseId { .. }
        | HookIR::UseSearchParams { .. }
        | HookIR::UseTransition { .. } => {}
    }
}

/// Recursively erase declared TS generic type parameters inside a `ViewNodeIR`.
pub fn erase_type_params_in_view(view: &mut ViewNodeIR, params: &HashSet<&str>) {
    if params.is_empty() {
        return;
    }
    match view {
        ViewNodeIR::Element(el) => {
            if let Some(cls) = &mut el.dynamic_class {
                erase_type_params_in_expr(cls, params);
            }
            for (_, val) in &mut el.dynamic_style {
                erase_type_params_in_expr(val, params);
            }
            if let Some(k) = &mut el.key {
                erase_type_params_in_expr(k, params);
            }
            for (_, attr) in &mut el.attrs {
                if let AttrValue::Dynamic(expr) = attr {
                    erase_type_params_in_expr(expr, params);
                }
            }
            for ev in &mut el.events {
                erase_type_params_in_expr(&mut ev.handler, params);
            }
            for child in &mut el.children {
                erase_type_params_in_view(child, params);
            }
        }
        ViewNodeIR::ExprText(expr) => erase_type_params_in_expr(expr, params),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            for (_, val) in props {
                erase_type_params_in_expr(val, params);
            }
            for child in children {
                erase_type_params_in_view(child, params);
            }
            if let Some(k) = key {
                erase_type_params_in_expr(k, params);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            erase_type_params_in_expr(test, params);
            erase_type_params_in_view(consequent, params);
            if let Some(alt) = alternate {
                erase_type_params_in_view(alt, params);
            }
        }
        ViewNodeIR::List {
            iterable,
            key_expr,
            item_stmts,
            item_view,
            ..
        } => {
            erase_type_params_in_expr(iterable, params);
            if let Some(k) = key_expr {
                erase_type_params_in_expr(k, params);
            }
            erase_type_params_in_stmts(item_stmts, params);
            erase_type_params_in_view(item_view, params);
        }
        ViewNodeIR::Block { stmts, view: inner } => {
            erase_type_params_in_stmts(stmts, params);
            erase_type_params_in_view(inner, params);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for child in children {
                erase_type_params_in_view(child, params);
            }
        }
        ViewNodeIR::Routes { routes } => {
            for route in routes {
                erase_type_params_in_route(route, params);
            }
        }
        ViewNodeIR::Link {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        }
        | ViewNodeIR::NavLink {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        } => {
            erase_type_params_in_expr(to, params);
            if let Some(cls) = dynamic_class {
                erase_type_params_in_expr(cls, params);
            }
            for (_, val) in dynamic_style {
                erase_type_params_in_expr(val, params);
            }
            for child in children {
                erase_type_params_in_view(child, params);
            }
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            erase_type_params_in_expr(value, params);
            for child in children {
                erase_type_params_in_view(child, params);
            }
        }
        ViewNodeIR::Navigate { to, .. } => erase_type_params_in_expr(to, params),
        ViewNodeIR::Text(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::Empty => {}
    }
}

fn erase_type_params_in_route(route: &mut RouteNode, params: &HashSet<&str>) {
    erase_type_params_in_view(&mut route.element, params);
    for child in &mut route.children {
        erase_type_params_in_route(child, params);
    }
}

/// Return `true` if `ty` is the TypeScript `const` type assertion marker (`as const`).
pub fn is_ts_const_type(ty: &TSType<'_>) -> bool {
    matches!(
        ty,
        TSType::TSTypeReference(type_ref)
            if type_ref.type_parameters.is_none()
                && ts_type_name(&type_ref.type_name) == "const"
    )
}

/// Lower a TypeScript `interface` declaration into a `TypeDef::Struct`.
pub fn lower_interface(decl: &TSInterfaceDeclaration<'_>, exported: bool) -> TypeDef {
    let empty = HashMap::new();
    lower_interface_with_extends(decl, exported, &empty)
}

/// Lower a TypeScript `interface` declaration, inheriting fields from `extends` bases when known.
pub fn lower_interface_with_extends(
    decl: &TSInterfaceDeclaration<'_>,
    exported: bool,
    known_structs: &HashMap<String, Vec<FieldDef>>,
) -> TypeDef {
    let tp = collect_ts_type_params(decl.type_parameters.as_deref());
    let own_fields: Vec<FieldDef> = lower_signatures(&decl.body.body)
        .into_iter()
        .map(|mut f| {
            f.ty = erase_type_params(f.ty, &tp);
            f
        })
        .collect();
    let Some(extends) = decl.extends.as_deref().filter(|e| !e.is_empty()) else {
        return TypeDef::Struct {
            name: decl.id.name.to_string(),
            fields: own_fields,
            exported,
        };
    };

    let own_names: std::collections::HashSet<&str> =
        own_fields.iter().map(|f| f.name.as_str()).collect();
    let mut fields = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for heritage in extends {
        let Some(base_name) = heritage_expr_name(&heritage.expression) else {
            continue;
        };
        if let Some(parent_fields) = known_structs.get(&base_name) {
            for pf in parent_fields {
                if !own_names.contains(pf.name.as_str()) && seen.insert(pf.name.clone()) {
                    fields.push(pf.clone());
                }
            }
        }
    }
    fields.extend(own_fields);

    TypeDef::Struct {
        name: decl.id.name.to_string(),
        fields,
        exported,
    }
}

fn heritage_expr_name(expr: &oxc_ast::ast::Expression<'_>) -> Option<String> {
    match expr {
        oxc_ast::ast::Expression::Identifier(id) => Some(id.name.to_string()),
        oxc_ast::ast::Expression::StaticMemberExpression(m) => {
            let base = heritage_expr_name(&m.object)?;
            Some(format!("{base}.{}", m.property.name))
        }
        _ => None,
    }
}

/// Lower a TypeScript `enum` declaration into a `TypeDef::Enum`.
pub fn lower_enum(decl: &TSEnumDeclaration<'_>, exported: bool) -> TypeDef {
    let variants = decl
        .members
        .iter()
        .map(|member| match &member.id {
            oxc_ast::ast::TSEnumMemberName::Identifier(id) => id.name.to_string(),
            oxc_ast::ast::TSEnumMemberName::String(s) => s.value.to_string(),
        })
        .collect();
    TypeDef::Enum {
        name: decl.id.name.to_string(),
        variants,
        exported,
    }
}

/// Lower a TypeScript `type` alias declaration into `Struct`, `Enum`, or `Alias`.
pub fn lower_type_alias(decl: &TSTypeAliasDeclaration<'_>, exported: bool) -> TypeDef {
    let name = decl.id.name.to_string();
    let tp = collect_ts_type_params(decl.type_parameters.as_deref());

    match &decl.type_annotation {
        TSType::TSTypeLiteral(lit) => TypeDef::Struct {
            name,
            fields: lower_signatures(&lit.members)
                .into_iter()
                .map(|mut f| {
                    f.ty = erase_type_params(f.ty, &tp);
                    f
                })
                .collect(),
            exported,
        },
        TSType::TSUnionType(union) => {
            if let Some(string_literals) = extract_string_literals(&union.types) {
                if !string_literals.is_empty()
                    && string_literals.iter().all(|v| is_pascal_case_ident(v))
                {
                    TypeDef::Enum {
                        name,
                        variants: string_literals,
                        exported,
                    }
                } else {
                    TypeDef::Alias {
                        name,
                        target: TypeIR::String,
                        exported,
                    }
                }
            } else {
                TypeDef::Alias {
                    name,
                    target: erase_type_params(lower_ts_type(&decl.type_annotation), &tp),
                    exported,
                }
            }
        }
        other => TypeDef::Alias {
            name,
            target: erase_type_params(lower_ts_type(other), &tp),
            exported,
        },
    }
}

/// Lower an inline list of TypeScript property/method signatures into struct fields.
pub fn lower_signatures(signatures: &[TSSignature<'_>]) -> Vec<FieldDef> {
    let mut fields = Vec::new();
    for sig in signatures {
        match sig {
            TSSignature::TSPropertySignature(prop) => {
                let Some(name) = property_key_name(&prop.key) else {
                    continue;
                };
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));
                let ty = prop
                    .type_annotation
                    .as_ref()
                    .map(|ann| lower_ts_type(&ann.type_annotation))
                    .unwrap_or(TypeIR::Any);
                fields.push(FieldDef {
                    name,
                    rust_name,
                    ty,
                    optional: prop.optional,
                });
            }
            TSSignature::TSMethodSignature(method) => {
                let Some(name) = property_key_name(&method.key) else {
                    continue;
                };
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));
                let mut params: Vec<TypeIR> = method
                    .params
                    .items
                    .iter()
                    .map(|param| {
                        let base = param
                            .pattern
                            .type_annotation
                            .as_ref()
                            .map(|ann| lower_ts_type(&ann.type_annotation))
                            .unwrap_or(TypeIR::Any);
                        if param.pattern.optional && !matches!(base, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(base))
                        } else {
                            base
                        }
                    })
                    .collect();
                if let Some(rest) = &method.params.rest {
                    params.push(rest_param_type(&rest.argument));
                }
                let ret = method
                    .return_type
                    .as_ref()
                    .map(|ann| lower_ts_type(&ann.type_annotation))
                    .unwrap_or(TypeIR::Void);
                fields.push(FieldDef {
                    name,
                    rust_name,
                    ty: TypeIR::Callback {
                        params,
                        ret: Box::new(ret),
                    },
                    optional: method.optional,
                });
            }
            _ => {}
        }
    }
    fields
}

/// Lower a TypeScript `TSType` node into `TypeIR`.
pub fn lower_ts_type(ty: &TSType<'_>) -> TypeIR {
    match ty {
        TSType::TSStringKeyword(_) => TypeIR::String,
        TSType::TSNumberKeyword(_) | TSType::TSBigIntKeyword(_) => TypeIR::Number,
        TSType::TSBooleanKeyword(_) => TypeIR::Bool,
        TSType::TSVoidKeyword(_) => TypeIR::Void,
        TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) => TypeIR::Null,
        TSType::TSAnyKeyword(_) | TSType::TSUnknownKeyword(_) | TSType::TSNeverKeyword(_) => {
            TypeIR::Any
        }
        TSType::TSObjectKeyword(_) => TypeIR::JsonValue,
        TSType::TSParenthesizedType(inner) => lower_ts_type(&inner.type_annotation),
        TSType::TSArrayType(arr) => TypeIR::Array(Box::new(lower_ts_type(&arr.element_type))),
        TSType::TSTupleType(tuple) => {
            let elem_types: Vec<TypeIR> = tuple
                .element_types
                .iter()
                .map(|el| match el {
                    oxc_ast::ast::TSTupleElement::TSOptionalType(opt) => {
                        TypeIR::Option(Box::new(lower_ts_type(&opt.type_annotation)))
                    }
                    oxc_ast::ast::TSTupleElement::TSRestType(rest) => {
                        lower_ts_type(&rest.type_annotation)
                    }
                    oxc_ast::ast::TSTupleElement::TSNamedTupleMember(named) => {
                        match &named.element_type {
                            oxc_ast::ast::TSTupleElement::TSOptionalType(opt) => {
                                TypeIR::Option(Box::new(lower_ts_type(&opt.type_annotation)))
                            }
                            other => other.as_ts_type().map(lower_ts_type).unwrap_or(TypeIR::Any),
                        }
                    }
                    other => other.as_ts_type().map(lower_ts_type).unwrap_or(TypeIR::Any),
                })
                .collect();
            if !elem_types.is_empty() && elem_types.iter().all(|t| t == &elem_types[0]) {
                TypeIR::Array(Box::new(elem_types[0].clone()))
            } else if !elem_types.is_empty() {
                TypeIR::Tuple(elem_types)
            } else {
                TypeIR::Array(Box::new(TypeIR::Any))
            }
        }
        TSType::TSTypeLiteral(lit) => TypeIR::InlineStruct(lower_signatures(&lit.members)),
        TSType::TSTypePredicate(_) => TypeIR::Bool,
        TSType::TSTypeReference(type_ref) => {
            let name = ts_type_name(&type_ref.type_name);
            let args: Vec<&TSType<'_>> = type_ref
                .type_parameters
                .as_ref()
                .map(|p| p.params.iter().collect())
                .unwrap_or_default();

            match (name.as_str(), args.as_slice()) {
                (
                    "Array" | "ReadonlyArray" | "Set" | "ReadonlySet" | "Iterable"
                    | "IterableIterator",
                    [elem],
                ) => TypeIR::Array(Box::new(lower_ts_type(elem))),
                ("Record" | "Map" | "ReadonlyMap" | "WeakMap", [key, val]) => {
                    TypeIR::Map(Box::new(lower_ts_type(key)), Box::new(lower_ts_type(val)))
                }
                (
                    "Partial" | "Required" | "Readonly" | "NonNullable" | "Promise" | "Awaited",
                    [inner],
                ) => lower_ts_type(inner),
                ("Pick" | "Omit" | "Exclude" | "Extract", [inner, ..]) => lower_ts_type(inner),
                (
                    "z.infer"
                    | "z.input"
                    | "z.output"
                    | "zod.infer"
                    | "zod.input"
                    | "zod.output"
                    | "ReturnType"
                    | "Parameters"
                    | "ConstructorParameters"
                    | "InstanceType",
                    _,
                ) => TypeIR::JsonValue,
                (
                    "z.ZodType"
                    | "z.ZodTypeAny"
                    | "z.ZodSchema"
                    | "z.ZodObject"
                    | "z.ZodString"
                    | "z.ZodNumber"
                    | "z.ZodBoolean"
                    | "z.ZodArray"
                    | "z.ZodEnum"
                    | "z.ZodEffects"
                    | "z.ZodOptional"
                    | "z.ZodNullable"
                    | "z.ZodUnion"
                    | "z.ZodDiscriminatedUnion"
                    | "z.ZodRecord"
                    | "z.ZodTuple"
                    | "z.ZodLiteral"
                    | "z.ZodDefault"
                    | "z.ZodCatch"
                    | "ZodType"
                    | "ZodTypeAny"
                    | "ZodSchema"
                    | "ZodObject"
                    | "ZodString"
                    | "ZodNumber"
                    | "ZodBoolean"
                    | "ZodArray"
                    | "ZodEnum"
                    | "ZodEffects"
                    | "ZodOptional"
                    | "ZodNullable"
                    | "ZodUnion"
                    | "ZodDiscriminatedUnion"
                    | "ZodRecord"
                    | "ZodTuple"
                    | "ZodLiteral"
                    | "ZodDefault"
                    | "ZodCatch",
                    _,
                ) => TypeIR::Named("ZodSchema".to_string()),
                ("z.ZodRawShape" | "ZodRawShape", _) => TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::Named("ZodSchema".to_string())),
                ),
                ("z.ZodError" | "ZodError", _) => TypeIR::Named("ZodError".to_string()),
                ("z.ZodIssue" | "ZodIssue", _) => TypeIR::Named("ZodIssue".to_string()),
                (
                    "ReactNode" | "React.ReactNode" | "JSX.Element" | "ReactElement"
                    | "React.ReactElement",
                    [],
                ) => TypeIR::Named("ReactNode".to_string()),
                ("const", []) => TypeIR::Any,
                _ => TypeIR::Named(name),
            }
        }
        TSType::TSUnionType(union) => lower_union_type(&union.types),
        TSType::TSFunctionType(func) => {
            let mut params: Vec<TypeIR> = func
                .params
                .items
                .iter()
                .map(|p| {
                    let base = p
                        .pattern
                        .type_annotation
                        .as_ref()
                        .map(|ann| lower_ts_type(&ann.type_annotation))
                        .unwrap_or(TypeIR::Any);
                    if p.pattern.optional && !matches!(base, TypeIR::Option(_)) {
                        TypeIR::Option(Box::new(base))
                    } else {
                        base
                    }
                })
                .collect();
            if let Some(rest) = &func.params.rest {
                params.push(rest_param_type(&rest.argument));
            }
            let ret = lower_ts_type(&func.return_type.type_annotation);
            TypeIR::Callback {
                params,
                ret: Box::new(ret),
            }
        }
        TSType::TSLiteralType(lit) => match &lit.literal {
            TSLiteral::StringLiteral(_) | TSLiteral::TemplateLiteral(_) => TypeIR::String,
            TSLiteral::NumericLiteral(_) | TSLiteral::BigIntLiteral(_) => TypeIR::Number,
            TSLiteral::BooleanLiteral(_) => TypeIR::Bool,
            TSLiteral::UnaryExpression(_) => TypeIR::Number,
        },
        TSType::TSTypeOperatorType(op) => lower_ts_type(&op.type_annotation),
        _ => TypeIR::Any,
    }
}

fn lower_union_type(members: &[TSType<'_>]) -> TypeIR {
    let mut has_nullish = false;
    let mut non_nullish = Vec::new();

    for member in members {
        match member {
            TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) => {
                has_nullish = true;
            }
            _ => non_nullish.push(member),
        }
    }

    if non_nullish.is_empty() {
        return TypeIR::Null;
    }

    if non_nullish.len() == 1 {
        let inner = lower_ts_type(non_nullish[0]);
        return if has_nullish {
            TypeIR::Option(Box::new(inner))
        } else {
            inner
        };
    }

    if extract_string_literals(non_nullish.iter().copied()).is_some() {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::String))
        } else {
            TypeIR::String
        };
    }

    let lowered: Vec<TypeIR> = non_nullish.iter().map(|m| lower_ts_type(m)).collect();
    if lowered.iter().all(|t| *t == TypeIR::Number) {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::Number))
        } else {
            TypeIR::Number
        };
    }
    if lowered.iter().all(|t| *t == TypeIR::Bool) {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::Bool))
        } else {
            TypeIR::Bool
        };
    }

    TypeIR::Any
}

fn extract_string_literals<'t, 'a, I>(types: I) -> Option<Vec<String>>
where
    I: IntoIterator<Item = &'t TSType<'a>>,
    'a: 't,
{
    let mut out = Vec::new();
    for ty in types {
        match ty {
            TSType::TSLiteralType(lit) => match &lit.literal {
                TSLiteral::StringLiteral(s) => out.push(s.value.to_string()),
                _ => return None,
            },
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

fn is_pascal_case_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Convert a `TSTypeName` (including qualified names like `React.FormEvent`) to a string.
pub fn ts_type_name(name: &TSTypeName<'_>) -> String {
    match name {
        TSTypeName::IdentifierReference(id) => id.name.to_string(),
        TSTypeName::QualifiedName(q) => format!("{}.{}", ts_type_name(&q.left), q.right.name),
    }
}

/// Extract a static property key name from an object/interface property key.
pub fn property_key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::StringLiteral(s) => Some(s.value.to_string()),
        PropertyKey::NumericLiteral(n) => Some(n.value.to_string()),
        _ => None,
    }
}

/// Infer a `TypeIR` from a binding pattern's optional type annotation.
pub fn binding_pattern_type(pattern: &oxc_ast::ast::BindingPattern<'_>) -> Option<TypeIR> {
    pattern
        .type_annotation
        .as_ref()
        .map(|ann| lower_ts_type(&ann.type_annotation))
}

/// Resolve the `TypeIR` for an uninitialized binding (`let x;` / `let x: T;`) so `NullLit` matches.
pub fn wrap_uninitialized_type(explicit_ty: Option<TypeIR>) -> TypeIR {
    match explicit_ty {
        Some(
            t @ (TypeIR::Option(_) | TypeIR::Any | TypeIR::JsonValue | TypeIR::Null | TypeIR::Void),
        ) => t,
        Some(t) => TypeIR::Option(Box::new(t)),
        None => TypeIR::Any,
    }
}

/// Resolve the `TypeIR` for a rest parameter (`...args`), ensuring it is wrapped in `TypeIR::Array`.
pub fn rest_param_type(pattern: &oxc_ast::ast::BindingPattern<'_>) -> TypeIR {
    match binding_pattern_type(pattern) {
        Some(ty @ TypeIR::Array(_)) => ty,
        Some(ty) => TypeIR::Array(Box::new(ty)),
        None => TypeIR::Array(Box::new(TypeIR::Any)),
    }
}

/// Extract the simple identifier name if `pattern` is a `BindingIdentifier`.
pub fn binding_ident_name(pattern: &oxc_ast::ast::BindingPattern<'_>) -> Option<String> {
    match &pattern.kind {
        BindingPatternKind::BindingIdentifier(id) => Some(id.name.to_string()),
        BindingPatternKind::AssignmentPattern(assign) => binding_ident_name(&assign.left),
        _ => None,
    }
}

/// Best-effort type inference from a lowered initializer expression and known bindings.
pub fn infer_type_from_expr(expr: &ExprIR, type_env: &HashMap<String, TypeIR>) -> TypeIR {
    match expr {
        ExprIR::StringLit(_) | ExprIR::Template(_) => TypeIR::String,
        ExprIR::NumberLit(_) => TypeIR::Number,
        ExprIR::BoolLit(_) => TypeIR::Bool,
        ExprIR::NullLit => TypeIR::Null,
        ExprIR::Ident(name) => type_env.get(name).cloned().unwrap_or_else(|| {
            if name == "z" {
                TypeIR::Named("Zod".to_string())
            } else {
                TypeIR::Any
            }
        }),
        ExprIR::ArrayLit(items) => {
            if let Some(first) = items.first() {
                let elem_ty = match first {
                    rusty_ir::SpreadItem::Item(e) => infer_type_from_expr(e, type_env),
                    rusty_ir::SpreadItem::Spread(e) => match infer_type_from_expr(e, type_env) {
                        TypeIR::Array(inner) => *inner,
                        other => other,
                    },
                };
                TypeIR::Array(Box::new(elem_ty))
            } else {
                TypeIR::Array(Box::new(TypeIR::Any))
            }
        }
        ExprIR::ObjectLit {
            type_hint: Some(name),
            ..
        } => TypeIR::Named(name.clone()),
        ExprIR::Member { object, property } => {
            if property == "length" {
                return TypeIR::Number;
            }
            if property == "current" {
                return infer_type_from_expr(object, type_env);
            }
            if property == "coerce"
                && infer_type_from_expr(object, type_env) == TypeIR::Named("Zod".to_string())
            {
                return TypeIR::Named("ZodCoerce".to_string());
            }
            TypeIR::Any
        }
        ExprIR::MethodCall {
            receiver, method, ..
        } => {
            let recv_ty = infer_type_from_expr(receiver, type_env);
            if matches!(
                &recv_ty,
                TypeIR::Named(n) if n == "Zod" || n == "ZodCoerce"
            ) {
                return TypeIR::Named("ZodSchema".to_string());
            }
            if matches!(&recv_ty, TypeIR::Named(n) if n == "ZodSchema") {
                return match method.as_str() {
                    "safeParse" | "safeParseAsync" => {
                        TypeIR::Named("ZodSafeParseResult".to_string())
                    }
                    "parse" | "parseAsync" => TypeIR::JsonValue,
                    _ => TypeIR::Named("ZodSchema".to_string()),
                };
            }
            match method.as_str() {
                "filter" | "slice" => recv_ty,
                "find" => match recv_ty {
                    TypeIR::Array(inner) => TypeIR::Option(inner),
                    _ => TypeIR::Any,
                },
                "trim" | "toUpperCase" | "toLowerCase" | "join" | "toISOString" => TypeIR::String,
                "includes" | "some" | "every" | "has" => TypeIR::Bool,
                _ => TypeIR::Any,
            }
        }
        ExprIR::Index { object, .. } => match infer_type_from_expr(object, type_env) {
            TypeIR::Array(inner) => *inner,
            TypeIR::Map(_, val) => *val,
            _ => TypeIR::Any,
        },
        ExprIR::New { callee, .. } => match callee.as_ref() {
            ExprIR::Ident(name) => match name.as_str() {
                "Float32Array" => TypeIR::Named("Float32Array".to_string()),
                "Uint8Array" => TypeIR::Named("Uint8Array".to_string()),
                "ArrayBuffer" => TypeIR::Named("ArrayBuffer".to_string()),
                "DataView" => TypeIR::Named("DataView".to_string()),
                "Blob" => TypeIR::Named("Blob".to_string()),
                "File" => TypeIR::Named("File".to_string()),
                "Date" => TypeIR::Named("JsDate".to_string()),
                "Set" => TypeIR::Named("JsSet<String>".to_string()),
                "Array" => TypeIR::Array(Box::new(TypeIR::Number)),
                other => TypeIR::Named(other.to_string()),
            },
            _ => TypeIR::Any,
        },
        ExprIR::Binary { op, left, right } => match op {
            rusty_ir::BinaryOp::Eq
            | rusty_ir::BinaryOp::Ne
            | rusty_ir::BinaryOp::Lt
            | rusty_ir::BinaryOp::Le
            | rusty_ir::BinaryOp::Gt
            | rusty_ir::BinaryOp::Ge => TypeIR::Bool,
            rusty_ir::BinaryOp::Sub
            | rusty_ir::BinaryOp::Mul
            | rusty_ir::BinaryOp::Div
            | rusty_ir::BinaryOp::Mod
            | rusty_ir::BinaryOp::Pow
            | rusty_ir::BinaryOp::BitAnd
            | rusty_ir::BinaryOp::BitOr
            | rusty_ir::BinaryOp::BitXor
            | rusty_ir::BinaryOp::Shl
            | rusty_ir::BinaryOp::Shr
            | rusty_ir::BinaryOp::UShr => TypeIR::Number,
            rusty_ir::BinaryOp::Add => infer_type_from_expr(left, type_env),
            rusty_ir::BinaryOp::NullishCoalesce => {
                let r = infer_type_from_expr(right, type_env);
                if r != TypeIR::Any {
                    r
                } else {
                    match infer_type_from_expr(left, type_env) {
                        TypeIR::Option(inner) => *inner,
                        other => other,
                    }
                }
            }
            _ => TypeIR::Any,
        },
        ExprIR::Unary { op, .. } => match op {
            rusty_ir::UnaryOp::Not => TypeIR::Bool,
            rusty_ir::UnaryOp::Neg | rusty_ir::UnaryOp::Plus | rusty_ir::UnaryOp::BitNot => {
                TypeIR::Number
            }
            rusty_ir::UnaryOp::TypeOf => TypeIR::String,
        },
        ExprIR::EventTargetValue | ExprIR::EventKey => TypeIR::String,
        ExprIR::EventTargetChecked => TypeIR::Bool,
        ExprIR::Conditional { consequent, .. } => infer_type_from_expr(consequent, type_env),
        _ => TypeIR::Any,
    }
}

/// Infer a function's return type by recursively collecting `StmtIR::Return(Some(expr))`
/// statements without descending into nested `ArrowFn` definitions.
pub fn infer_stmts_return_type(
    stmts: &[StmtIR],
    type_env: &HashMap<String, TypeIR>,
) -> Option<TypeIR> {
    let mut return_types = Vec::new();
    collect_return_types(stmts, type_env, &mut return_types);
    if return_types.is_empty() {
        return None;
    }

    let has_null = return_types.iter().any(|t| matches!(t, TypeIR::Null));
    let mut concrete: Option<&TypeIR> = None;
    for ty in &return_types {
        match ty {
            TypeIR::Null => continue,
            TypeIR::Any => return Some(TypeIR::Any),
            other => match concrete {
                None => concrete = Some(other),
                Some(prev) if prev == other => {}
                Some(_) => return Some(TypeIR::Any),
            },
        }
    }

    match concrete {
        None => Some(TypeIR::Any),
        Some(ty) if has_null => {
            if matches!(ty, TypeIR::Option(_)) {
                Some(ty.clone())
            } else {
                Some(TypeIR::Option(Box::new(ty.clone())))
            }
        }
        Some(ty) => Some(ty.clone()),
    }
}

fn collect_return_types(
    stmts: &[StmtIR],
    type_env: &HashMap<String, TypeIR>,
    out: &mut Vec<TypeIR>,
) {
    let mut env = type_env.clone();
    for stmt in stmts {
        match stmt {
            StmtIR::Let { name, ty, init, .. } => {
                let local_ty = ty
                    .clone()
                    .unwrap_or_else(|| infer_type_from_expr(init, &env));
                env.insert(name.clone(), local_ty);
            }
            StmtIR::Return(Some(expr)) => {
                out.push(infer_type_from_expr(expr, &env));
            }
            StmtIR::If {
                consequent,
                alternate,
                ..
            } => {
                collect_return_types(consequent, &env, out);
                if let Some(alt) = alternate {
                    collect_return_types(alt, &env, out);
                }
            }
            StmtIR::While { body, .. } => {
                collect_return_types(body, &env, out);
            }
            StmtIR::For { init, body, .. } => {
                let mut loop_env = env.clone();
                if let Some(StmtIR::Let {
                    name,
                    ty,
                    init: init_expr,
                    ..
                }) = init.as_deref()
                {
                    let local_ty = ty
                        .clone()
                        .unwrap_or_else(|| infer_type_from_expr(init_expr, &loop_env));
                    loop_env.insert(name.clone(), local_ty);
                }
                collect_return_types(body, &loop_env, out);
            }
            StmtIR::ForOf {
                binding,
                iterable,
                body,
            } => {
                let mut loop_env = env.clone();
                if let TypeIR::Array(inner) = infer_type_from_expr(iterable, &env) {
                    loop_env.insert(binding.clone(), *inner);
                }
                collect_return_types(body, &loop_env, out);
            }
            StmtIR::Switch { cases, .. } => {
                for case in cases {
                    collect_return_types(&case.body, &env, out);
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                collect_return_types(try_body, &env, out);
                collect_return_types(catch_body, &env, out);
                collect_return_types(finally_body, &env, out);
            }
            StmtIR::Assign { .. }
            | StmtIR::Expr(_)
            | StmtIR::Return(None)
            | StmtIR::Throw(_)
            | StmtIR::Break
            | StmtIR::Continue
            | StmtIR::PreventDefault
            | StmtIR::NativeRust(_) => {}
        }
    }
}
