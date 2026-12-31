use std::collections::HashSet;

use rusty_ir::{
    AppIR, ArrowBody, ComponentBodyItem, ComponentIR, ContextDefIR, ExprIR, HelperFnIR, HookIR,
    LocalBindingIR, StmtIR, TypeIR,
};

use crate::emit_expr::{
    BindingInfo, CodegenCtx, Scope, VarKind, clone_preamble, collect_expr_mutations,
    collect_free_vars_expr, collect_free_vars_stmts, collect_zero_arg_event_handlers,
    emit_arrow_block, emit_expr_owned, emit_stmts, find_reassigned_locals,
    handler_is_zero_arg_event, infer_expr_type,
};
use crate::emit_types::type_ir_to_rust_in_ctx;
use crate::emit_view::emit_view;
use crate::util::{component_fn_name, escape_rust_string, indent, var_ident};

/// Emit a single helper function or custom hook lowered from JS/TS.
pub(crate) fn emit_helper_fn(helper: &HelperFnIR, ctx: &CodegenCtx) -> String {
    let fn_name = var_ident(&helper.name);
    let mut scope = Scope::new();
    scope.in_async = helper.is_async;
    scope.return_type = helper.return_type.clone();
    let mutables = find_reassigned_locals(&helper.body);
    let params_str = helper
        .params
        .iter()
        .map(|p| {
            let rp = var_ident(&p.name);
            let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
            let rust_ty = type_ir_to_rust_in_ctx(ty, ctx);
            scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rp.clone(),
                    kind: VarKind::Local,
                    ty: Some(ty.clone()),
                    is_fetch_response: false,
                },
            );
            let mut_kw = if mutables.contains(&p.name) || mutables.contains(&rp) {
                "mut "
            } else {
                ""
            };
            format!("{mut_kw}{rp}: {rust_ty}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let params = if helper.takes_cx {
        if params_str.is_empty() {
            "cx: &mut Cx".to_string()
        } else {
            format!("cx: &mut Cx, {params_str}")
        }
    } else {
        params_str
    };
    let ret_ty = helper
        .return_type
        .as_ref()
        .filter(|t| !matches!(t, TypeIR::Void))
        .map(|t| format!(" -> {}", type_ir_to_rust_in_ctx(t, ctx)))
        .unwrap_or_default();
    let async_kw = if helper.is_async { "async " } else { "" };
    let body = if helper.takes_cx {
        emit_custom_hook_body(&helper.body, ctx, &mut scope, &mutables, 1)
    } else {
        emit_stmts(&helper.body, ctx, &mut scope, &mutables, 1)
    };
    format!("pub {async_kw}fn {fn_name}({params}){ret_ty} {{\n{body}\n}}")
}

/// Emit `src/helpers.rs` containing module-level helper functions lowered from JS/TS.
pub fn emit_helpers_rs(app: &AppIR, ctx: &CodegenCtx) -> String {
    let mut sections = vec![
        "use rusty_runtime::prelude::*;".to_string(),
        "#[allow(unused_imports)]\nuse crate::types::*;".to_string(),
    ];
    for helper in &app.helpers {
        sections.push(emit_helper_fn(helper, ctx));
    }
    format!("{}\n", sections.join("\n\n"))
}

fn emit_custom_hook_body(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    depth: usize,
) -> String {
    let mut lines = Vec::new();
    let mut i = 0;
    while i < stmts.len() {
        if let StmtIR::Let {
            name: tmp_name,
            ty,
            init: ExprIR::Call { callee, args },
            ..
        } = &stmts[i]
            && let ExprIR::Ident(callee_name) = callee.as_ref()
        {
            match callee_name.as_str() {
                "__rusty_hook_use_state" => {
                    let (state_var, setter_var, consumed) =
                        consume_tuple_pair(stmts, i, tmp_name, "state", "set_state");
                    let hook = HookIR::UseState {
                        state_var,
                        setter_var,
                        value_type: ty.clone().unwrap_or(TypeIR::Any),
                        initial: args.first().cloned().unwrap_or(ExprIR::NullLit),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += consumed;
                    continue;
                }
                "__rusty_hook_use_transition" => {
                    let (is_pending_var, start_var, consumed) =
                        consume_tuple_pair(stmts, i, tmp_name, "isPending", "startTransition");
                    let hook = HookIR::UseTransition {
                        is_pending_var,
                        start_var,
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += consumed;
                    continue;
                }
                "__rusty_hook_use_reducer" => {
                    let (state_var, dispatch_var, consumed) =
                        consume_tuple_pair(stmts, i, tmp_name, "state", "dispatch");
                    let hook = HookIR::UseReducer {
                        state_var,
                        dispatch_var,
                        reducer: args.first().cloned().unwrap_or(ExprIR::NullLit),
                        initial: args.get(1).cloned().unwrap_or(ExprIR::NullLit),
                        state_type: ty.clone().unwrap_or(TypeIR::Any),
                        action_type: TypeIR::Any,
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += consumed;
                    continue;
                }
                "__rusty_hook_use_search_params" => {
                    let params_var = match_tuple_proj(stmts.get(i + 1), tmp_name, "0")
                        .unwrap_or_else(|| "searchParams".to_string());
                    let mut consumed = 1;
                    if match_tuple_proj(stmts.get(i + 1), tmp_name, "0").is_some() {
                        consumed += 1;
                    }
                    let setter_var = match_tuple_proj(stmts.get(i + consumed), tmp_name, "1");
                    if setter_var.is_some() {
                        consumed += 1;
                    }
                    let hook = HookIR::UseSearchParams {
                        params_var,
                        setter_var,
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += consumed;
                    continue;
                }
                "__rusty_hook_use_deferred_value" => {
                    let hook = HookIR::UseDeferredValue {
                        var_name: tmp_name.clone(),
                        value: args.first().cloned().unwrap_or(ExprIR::NullLit),
                        value_type: ty.clone().unwrap_or(TypeIR::Any),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_ref" => {
                    let hook = HookIR::UseRef {
                        var_name: tmp_name.clone(),
                        value_type: ty.clone().unwrap_or(TypeIR::Any),
                        initial: args.first().cloned().unwrap_or(ExprIR::NullLit),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_memo" => {
                    let body = match args.first() {
                        Some(ExprIR::ArrowFn { body, .. }) => body.clone(),
                        _ => ArrowBody::Expr(Box::new(ExprIR::NullLit)),
                    };
                    let deps = match args.get(1) {
                        Some(ExprIR::ArrayLit(items)) => items
                            .iter()
                            .filter_map(|item| match item {
                                rusty_ir::SpreadItem::Item(e) => Some(e.clone()),
                                rusty_ir::SpreadItem::Spread(_) => None,
                            })
                            .collect(),
                        _ => vec![],
                    };
                    let hook = HookIR::UseMemo {
                        var_name: tmp_name.clone(),
                        value_type: ty.clone().unwrap_or(TypeIR::Any),
                        body,
                        deps,
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_callback" => {
                    let (params, body) = match args.first() {
                        Some(ExprIR::ArrowFn { params, body, .. }) => {
                            let stmts = match body {
                                ArrowBody::Expr(e) => {
                                    vec![StmtIR::Expr(e.as_ref().clone())]
                                }
                                ArrowBody::Block(b) => b.clone(),
                            };
                            (params.clone(), stmts)
                        }
                        _ => (vec![], vec![]),
                    };
                    let deps = match args.get(1) {
                        Some(ExprIR::ArrayLit(items)) => items
                            .iter()
                            .filter_map(|item| match item {
                                rusty_ir::SpreadItem::Item(e) => Some(e.clone()),
                                rusty_ir::SpreadItem::Spread(_) => None,
                            })
                            .collect(),
                        _ => vec![],
                    };
                    let hook = HookIR::UseCallback {
                        var_name: tmp_name.clone(),
                        params,
                        body,
                        deps,
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_context" => {
                    let context_name = match args.first() {
                        Some(ExprIR::StringLit(s)) => s.clone(),
                        _ => "Context".to_string(),
                    };
                    let hook = HookIR::UseContext {
                        var_name: tmp_name.clone(),
                        context_name,
                        value_type: ty.clone().unwrap_or(TypeIR::Any),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_id" => {
                    let hook = HookIR::UseId {
                        var_name: tmp_name.clone(),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_navigate" => {
                    let hook = HookIR::UseNavigate {
                        var_name: tmp_name.clone(),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_params" => {
                    let hook = HookIR::UseParams {
                        var_name: tmp_name.clone(),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                "__rusty_hook_use_location" => {
                    let hook = HookIR::UseLocation {
                        var_name: tmp_name.clone(),
                    };
                    lines.push(emit_hook(&hook, ctx, scope, depth));
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }

        if let StmtIR::Expr(ExprIR::Call { callee, args }) = &stmts[i]
            && let ExprIR::Ident(callee_name) = callee.as_ref()
            && matches!(
                callee_name.as_str(),
                "__rusty_hook_use_effect" | "__rusty_hook_use_layout_effect"
            )
        {
            let (body, is_async) = match args.first() {
                Some(ExprIR::ArrowFn {
                    body: ArrowBody::Block(b),
                    is_async,
                    ..
                }) => (b.clone(), *is_async),
                _ => (vec![], false),
            };
            let deps = args.get(1).and_then(|d| match d {
                ExprIR::ArrayLit(items) => Some(
                    items
                        .iter()
                        .filter_map(|item| match item {
                            rusty_ir::SpreadItem::Item(e) => Some(e.clone()),
                            rusty_ir::SpreadItem::Spread(_) => None,
                        })
                        .collect(),
                ),
                _ => None,
            });
            let hook = if callee_name == "__rusty_hook_use_layout_effect" {
                HookIR::UseLayoutEffect {
                    body,
                    deps,
                    is_async,
                }
            } else {
                HookIR::UseEffect {
                    body,
                    deps,
                    is_async,
                }
            };
            lines.push(emit_hook(&hook, ctx, scope, depth));
            i += 1;
            continue;
        }

        lines.push(crate::emit_expr::emit_stmt(
            &stmts[i], ctx, scope, mutables, depth,
        ));
        i += 1;
    }
    lines.join("\n")
}

fn match_tuple_proj(stmt: Option<&StmtIR>, tmp_name: &str, field: &str) -> Option<String> {
    if let Some(StmtIR::Let {
        name,
        init: ExprIR::Member { object, property },
        ..
    }) = stmt
        && property == field
        && matches!(object.as_ref(), ExprIR::Ident(id) if id == tmp_name)
    {
        Some(name.clone())
    } else {
        None
    }
}

fn consume_tuple_pair(
    stmts: &[StmtIR],
    idx: usize,
    tmp_name: &str,
    default_first: &str,
    default_second: &str,
) -> (String, String, usize) {
    let mut consumed = 1;
    let first = if let Some(name) = match_tuple_proj(stmts.get(idx + consumed), tmp_name, "0") {
        consumed += 1;
        name
    } else {
        default_first.to_string()
    };
    let second = if let Some(name) = match_tuple_proj(stmts.get(idx + consumed), tmp_name, "1") {
        consumed += 1;
        name
    } else {
        default_second.to_string()
    };
    (first, second, consumed)
}

/// Emit a default value constructor for a single `createContext` definition.
pub(crate) fn emit_context_def(c: &ContextDefIR, ctx: &CodegenCtx) -> String {
    let fn_name = format!("default_{}", var_ident(&c.name));
    let ty = type_ir_to_rust_in_ctx(&c.value_type, ctx);
    let mut scope = Scope::new();
    scope.expected_type = Some(c.value_type.clone());
    let val = emit_expr_owned(&c.default_value, ctx, &scope);
    format!("pub fn {fn_name}() -> {ty} {{\n    {val}\n}}")
}

/// Emit `src/contexts.rs` providing default value constructors for `createContext` definitions.
pub fn emit_contexts_rs(app: &AppIR, ctx: &CodegenCtx) -> String {
    let mut sections = vec![
        "use rusty_runtime::prelude::*;".to_string(),
        "#[allow(unused_imports)]\nuse crate::types::*;".to_string(),
    ];
    for c in &app.contexts {
        sections.push(emit_context_def(c, ctx));
    }
    format!("{}\n", sections.join("\n\n"))
}

/// Emit `src/components/mod.rs` re-exporting all generated component functions.
pub fn emit_components_mod(app: &AppIR) -> String {
    let mut lines = Vec::new();
    for comp in &app.components {
        let fn_name = component_fn_name(&comp.name);
        lines.push(format!("pub mod {fn_name};"));
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    for comp in &app.components {
        let fn_name = component_fn_name(&comp.name);
        lines.push(format!("pub use {fn_name}::{fn_name};"));
    }
    format!("{}\n", lines.join("\n"))
}

/// Emit the `pub fn <name>(...) -> VNode` definition for a single component without file headers.
pub(crate) fn emit_component_fn(comp: &ComponentIR, ctx: &CodegenCtx) -> String {
    let fn_name = component_fn_name(&comp.name);
    let sig = ctx.component_sigs.get(&comp.name);
    let mut scope = Scope::new();

    let props_struct_name = sig.and_then(|s| s.props_struct_name.as_deref());
    let has_props_alias = crate::emit_expr::component_has_props_alias(comp);
    let signature = if let Some(props_name) = props_struct_name {
        format!("pub fn {fn_name}(cx: &mut Cx, props: {props_name}) -> VNode")
    } else if has_props_alias {
        format!("pub fn {fn_name}(cx: &mut Cx, props: serde_json::Value) -> VNode")
    } else {
        format!("pub fn {fn_name}(cx: &mut Cx) -> VNode")
    };

    let mut body_lines: Vec<String> = Vec::new();

    // Surface @rusty-native directives as inline comments.
    for directive in &comp.native_directives {
        let trimmed = directive.trim();
        if trimmed.starts_with("//") {
            body_lines.push(format!("{}{trimmed}", indent(2)));
        } else {
            body_lines.push(format!("{}// {trimmed}", indent(2)));
        }
    }

    // If the component took a non-destructured props identifier (e.g. `function Foo(p: Props)`),
    // clone `props` into `p` before individual prop fields move out of `props`.
    let mut pre_emitted_locals = HashSet::new();
    for (idx, local) in comp.locals.iter().enumerate() {
        if matches!(&local.init, ExprIR::Ident(id) if id == "props") && local.ty.is_none() {
            let rust_name = var_ident(&local.name);
            let props_struct_name = sig.and_then(|s| s.props_struct_name.clone());
            if let Some(pn) = props_struct_name {
                body_lines.push(format!("{}let {rust_name} = props.clone();", indent(2)));
                scope.insert(
                    local.name.clone(),
                    BindingInfo {
                        rust_name,
                        kind: VarKind::Prop,
                        ty: Some(TypeIR::Named(pn)),
                        is_fetch_response: false,
                    },
                );
            } else {
                scope.insert(
                    "props".to_string(),
                    BindingInfo {
                        rust_name: "props".to_string(),
                        kind: VarKind::Prop,
                        ty: Some(TypeIR::JsonValue),
                        is_fetch_response: false,
                    },
                );
                if rust_name != "props" {
                    body_lines.push(format!("{}let {rust_name} = props.clone();", indent(2)));
                }
                scope.insert(
                    local.name.clone(),
                    BindingInfo {
                        rust_name,
                        kind: VarKind::Prop,
                        ty: Some(TypeIR::JsonValue),
                        is_fetch_response: false,
                    },
                );
            }
            pre_emitted_locals.insert(idx);
        }
    }

    // Bind component props into local variables (unwrapping optional defaults).
    if let Some(sig) = sig {
        for prop in &sig.props {
            let local_name = prop.rust_name.clone();
            if prop.optional {
                if let Some(default_expr) = &prop.default_value {
                    let default_code = emit_expr_owned(default_expr, ctx, &scope);
                    body_lines.push(format!(
                        "{}let {local_name} = props.{local_name}.unwrap_or_else(|| {default_code});",
                        indent(2)
                    ));
                    scope.insert(
                        prop.js_name.clone(),
                        BindingInfo {
                            rust_name: local_name.clone(),
                            kind: VarKind::Prop,
                            ty: Some(prop.ty.clone()),
                            is_fetch_response: false,
                        },
                    );
                } else {
                    let prop_ty = match &prop.ty {
                        TypeIR::Option(_) => prop.ty.clone(),
                        other => TypeIR::Option(Box::new(other.clone())),
                    };
                    body_lines.push(format!(
                        "{}let {local_name} = props.{local_name};",
                        indent(2)
                    ));
                    scope.insert(
                        prop.js_name.clone(),
                        BindingInfo {
                            rust_name: local_name.clone(),
                            kind: VarKind::Prop,
                            ty: Some(prop_ty),
                            is_fetch_response: false,
                        },
                    );
                }
            } else {
                let kind = match &prop.ty {
                    TypeIR::Callback { params, .. } => VarKind::CallbackVar {
                        param_count: params.len(),
                    },
                    _ => VarKind::Prop,
                };
                body_lines.push(format!(
                    "{}let {local_name} = props.{local_name};",
                    indent(2)
                ));
                scope.insert(
                    prop.js_name.clone(),
                    BindingInfo {
                        rust_name: local_name.clone(),
                        kind,
                        ty: Some(prop.ty.clone()),
                        is_fetch_response: false,
                    },
                );
            }
        }
        if sig.has_children {
            body_lines.push(format!("{}let children = props.children;", indent(2)));
            scope.insert(
                "children".to_string(),
                BindingInfo {
                    rust_name: "children".to_string(),
                    kind: VarKind::Children,
                    ty: Some(TypeIR::Named("ReactNode".to_string())),
                    is_fetch_response: false,
                },
            );
        }
    }

    // Detect locals mutated by synchronous initializers/deps before emitting bindings.
    let mut mutated_locals = HashSet::new();
    for local in &comp.locals {
        collect_expr_mutations(&local.init, &mut mutated_locals);
    }
    for hook in &comp.hooks {
        collect_hook_mutations(hook, &mut mutated_locals);
    }

    // Identify handlers bound to zero-arg DOM events (Submit/Click) so event params lower cleanly.
    let mut zero_arg_handlers = HashSet::new();
    collect_zero_arg_event_handlers(&comp.body, &mut zero_arg_handlers);

    // Pre-register handler names so handlers can reference each other if needed.
    for handler in &comp.handlers {
        let is_event = handler_is_zero_arg_event(handler, &zero_arg_handlers);
        let returns_value = !is_event
            && !handler.is_async
            && handler
                .return_type
                .as_ref()
                .is_some_and(|t| !matches!(t, TypeIR::Void | TypeIR::Null));
        let param_count = if is_event { 0 } else { handler.params.len() };
        scope.insert(
            handler.name.clone(),
            BindingInfo {
                rust_name: var_ident(&handler.name),
                kind: if returns_value {
                    VarKind::Local
                } else {
                    VarKind::Handler {
                        param_count,
                        is_event_handler: is_event,
                    }
                },
                ty: if returns_value {
                    handler.return_type.clone()
                } else {
                    None
                },
                is_fetch_response: false,
            },
        );
    }

    if !comp.body_order.is_empty() {
        let mut emitted_hooks = HashSet::new();
        let mut emitted_locals = pre_emitted_locals.clone();
        let mut emitted_handlers = HashSet::new();

        for item in &comp.body_order {
            match *item {
                ComponentBodyItem::Hook(idx) => {
                    if let Some(hook) = comp.hooks.get(idx)
                        && emitted_hooks.insert(idx)
                    {
                        body_lines.push(emit_hook(hook, ctx, &mut scope, 2));
                    }
                }
                ComponentBodyItem::Local(idx) => {
                    if let Some(local) = comp.locals.get(idx)
                        && emitted_locals.insert(idx)
                    {
                        body_lines.push(emit_local_binding(
                            local,
                            ctx,
                            &mut scope,
                            &mutated_locals,
                            2,
                        ));
                    }
                }
                ComponentBodyItem::Handler(idx) => {
                    if let Some(handler) = comp.handlers.get(idx)
                        && emitted_handlers.insert(idx)
                    {
                        let is_event = handler_is_zero_arg_event(handler, &zero_arg_handlers);
                        body_lines.push(emit_handler(handler, is_event, ctx, &scope, 2));
                    }
                }
            }
        }

        for (idx, hook) in comp.hooks.iter().enumerate() {
            if emitted_hooks.insert(idx) {
                body_lines.push(emit_hook(hook, ctx, &mut scope, 2));
            }
        }
        for (idx, local) in comp.locals.iter().enumerate() {
            if emitted_locals.insert(idx) {
                body_lines.push(emit_local_binding(
                    local,
                    ctx,
                    &mut scope,
                    &mutated_locals,
                    2,
                ));
            }
        }
        for (idx, handler) in comp.handlers.iter().enumerate() {
            if emitted_handlers.insert(idx) {
                let is_event = handler_is_zero_arg_event(handler, &zero_arg_handlers);
                body_lines.push(emit_handler(handler, is_event, ctx, &scope, 2));
            }
        }
    } else {
        for hook in &comp.hooks {
            body_lines.push(emit_hook(hook, ctx, &mut scope, 2));
        }
        for (idx, local) in comp.locals.iter().enumerate() {
            if !pre_emitted_locals.contains(&idx) {
                body_lines.push(emit_local_binding(
                    local,
                    ctx,
                    &mut scope,
                    &mutated_locals,
                    2,
                ));
            }
        }
        for handler in &comp.handlers {
            let is_event = handler_is_zero_arg_event(handler, &zero_arg_handlers);
            body_lines.push(emit_handler(handler, is_event, ctx, &scope, 2));
        }
    }

    let view_code = emit_view(&comp.body, ctx, &scope, 2);
    body_lines.push(view_code);

    let body = body_lines.join("\n");
    let comp_name = escape_rust_string(&comp.name);
    format!("{signature} {{\n    cx.component(\"{comp_name}\", |cx| {{\n{body}\n    }})\n}}")
}

/// Emit `src/components/<snake_name>.rs` for a single component.
pub fn emit_component_file(comp: &ComponentIR, ctx: &CodegenCtx) -> String {
    let shaders_import = if ctx.shaders.is_empty() {
        ""
    } else {
        "#[allow(unused_imports)]\nuse crate::shaders::*;\n"
    };
    let helpers_import = if ctx.helpers.is_empty() {
        ""
    } else {
        "#[allow(unused_imports)]\nuse crate::helpers::*;\n"
    };
    let contexts_import = if ctx.contexts.is_empty() {
        ""
    } else {
        "#[allow(unused_imports)]\nuse crate::contexts::*;\n"
    };
    let func = emit_component_fn(comp, ctx);

    format!(
        "use rusty_runtime::prelude::*;\n#[allow(unused_imports)]\nuse crate::types::*;\n{contexts_import}{helpers_import}{shaders_import}\n{func}\n"
    )
}

fn collect_hook_mutations(hook: &HookIR, out: &mut HashSet<String>) {
    match hook {
        HookIR::UseState { initial, .. } | HookIR::UseRef { initial, .. } => {
            collect_expr_mutations(initial, out);
        }
        HookIR::UseReducer {
            reducer, initial, ..
        } => {
            collect_expr_mutations(reducer, out);
            collect_expr_mutations(initial, out);
        }
        HookIR::UseDeferredValue { value, .. } => {
            collect_expr_mutations(value, out);
        }
        HookIR::UseMemo { deps, .. } | HookIR::UseCallback { deps, .. } => {
            for dep in deps {
                collect_expr_mutations(dep, out);
            }
        }
        HookIR::UseEffect {
            deps: Some(deps), ..
        }
        | HookIR::UseLayoutEffect {
            deps: Some(deps), ..
        } => {
            for dep in deps {
                collect_expr_mutations(dep, out);
            }
        }
        HookIR::UseEffect { deps: None, .. }
        | HookIR::UseLayoutEffect { deps: None, .. }
        | HookIR::UseNavigate { .. }
        | HookIR::UseParams { .. }
        | HookIR::UseLocation { .. }
        | HookIR::UseFrame { .. }
        | HookIR::UseContext { .. }
        | HookIR::UseId { .. }
        | HookIR::UseSearchParams { .. }
        | HookIR::UseTransition { .. } => {}
    }
}

fn emit_local_binding(
    local: &LocalBindingIR,
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutated_locals: &HashSet<String>,
    depth: usize,
) -> String {
    let rust_name = var_ident(&local.name);
    let init_scope = scope.with_expected_type(local.ty.clone());
    let init_code = emit_expr_owned(&local.init, ctx, &init_scope);
    let ty = local
        .ty
        .clone()
        .filter(|t| !matches!(t, TypeIR::Any))
        .or_else(|| infer_expr_type(&local.init, ctx, scope));
    let ty_ann = local
        .ty
        .as_ref()
        .filter(|t| !matches!(t, TypeIR::Any))
        .map(|t| format!(": {}", type_ir_to_rust_in_ctx(t, ctx)))
        .unwrap_or_default();
    let mut_kw = if mutated_locals.contains(&local.name) || mutated_locals.contains(&rust_name) {
        "mut "
    } else {
        ""
    };
    scope.insert(
        local.name.clone(),
        BindingInfo {
            rust_name: rust_name.clone(),
            kind: VarKind::Local,
            ty,
            is_fetch_response: false,
        },
    );
    format!(
        "{}let {mut_kw}{rust_name}{ty_ann} = {init_code};",
        indent(depth)
    )
}

fn emit_hook(hook: &HookIR, ctx: &CodegenCtx, scope: &mut Scope, depth: usize) -> String {
    let pad = indent(depth);
    match hook {
        HookIR::UseState {
            state_var,
            setter_var,
            value_type,
            initial,
        } => {
            let s_rust = var_ident(state_var);
            let set_rust = var_ident(setter_var);
            let effective_ty = if *value_type == TypeIR::Null {
                TypeIR::Option(Box::new(TypeIR::JsonValue))
            } else {
                value_type.clone()
            };
            let init_scope = scope.with_expected_type(Some(effective_ty.clone()));
            let init_code = emit_expr_owned(initial, ctx, &init_scope);
            let ty_ann = if matches!(effective_ty, TypeIR::Any | TypeIR::Void) {
                String::new()
            } else {
                let rust_ty = type_ir_to_rust_in_ctx(&effective_ty, ctx);
                format!(": ({rust_ty}, StateSetter<{rust_ty}>)")
            };
            let line =
                format!("{pad}let ({s_rust}, {set_rust}){ty_ann} = cx.use_state(|| {init_code});");

            scope.insert(
                state_var.clone(),
                BindingInfo {
                    rust_name: s_rust,
                    kind: VarKind::State,
                    ty: Some(effective_ty.clone()),
                    is_fetch_response: false,
                },
            );
            scope.insert(
                setter_var.clone(),
                BindingInfo {
                    rust_name: set_rust,
                    kind: VarKind::Setter,
                    ty: Some(effective_ty),
                    is_fetch_response: false,
                },
            );
            line
        }
        HookIR::UseRef {
            var_name,
            value_type,
            initial,
        } => {
            let rust_name = var_ident(var_name);
            let base_ty = if *value_type == TypeIR::Null {
                TypeIR::JsonValue
            } else {
                value_type.clone()
            };
            let effective_ty = if matches!(ctx.resolve_alias(&base_ty), TypeIR::Option(_) | TypeIR::Any) {
                base_ty
            } else if matches!(initial, ExprIR::NullLit)
                || crate::emit_expr::is_option_expr(initial, ctx, scope)
            {
                TypeIR::Option(Box::new(base_ty))
            } else {
                base_ty
            };
            let init_scope = scope.with_expected_type(Some(effective_ty.clone()));
            let init_code = emit_expr_owned(initial, ctx, &init_scope);
            let ty_ann = if matches!(effective_ty, TypeIR::Any | TypeIR::Void) {
                String::new()
            } else {
                format!(": RefHandle<{}>", type_ir_to_rust_in_ctx(&effective_ty, ctx))
            };
            let inferred_ty = if matches!(effective_ty, TypeIR::Any | TypeIR::Void) {
                infer_expr_type(initial, ctx, scope).unwrap_or_else(|| effective_ty.clone())
            } else {
                effective_ty.clone()
            };
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Ref,
                    ty: Some(inferred_ty),
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name}{ty_ann} = cx.use_ref(|| {init_code});")
        }
        HookIR::UseMemo {
            var_name,
            value_type,
            body,
            deps,
        } => {
            let rust_name = var_ident(var_name);
            let deps_code = emit_deps(deps, ctx, scope);
            let free = match body {
                ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &HashSet::new()),
                ArrowBody::Block(stmts) => {
                    collect_free_vars_stmts(stmts, ctx, scope, &HashSet::new())
                }
            };
            let clones = clone_preamble(&free, scope);
            let inferred_ty = if matches!(value_type, TypeIR::Any | TypeIR::Void) {
                match body {
                    ArrowBody::Expr(e) => {
                        infer_expr_type(e, ctx, scope).unwrap_or_else(|| value_type.clone())
                    }
                    ArrowBody::Block(_) => value_type.clone(),
                }
            } else {
                value_type.clone()
            };
            let body_code = match body {
                ArrowBody::Expr(e) => emit_expr_owned(e, ctx, scope),
                ArrowBody::Block(stmts) => {
                    let mut inner_scope = scope.child();
                    emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                }
            };
            let closure = if clones.is_empty() {
                format!("move || {body_code}")
            } else {
                format!("{{ {} move || {body_code} }}", clones.join(" "))
            };
            let ty_ann = if matches!(inferred_ty, TypeIR::Any | TypeIR::Void) {
                String::new()
            } else {
                format!(": {}", type_ir_to_rust_in_ctx(&inferred_ty, ctx))
            };
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Memo,
                    ty: Some(inferred_ty),
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name}{ty_ann} = cx.use_memo({deps_code}, {closure});")
        }
        HookIR::UseCallback {
            var_name,
            params,
            body,
            deps,
        } => {
            let rust_name = var_ident(var_name);
            let mut bound = HashSet::new();
            let mut inner_scope = scope.child();
            let param_pat = emit_callback_params(params, &mut bound, &mut inner_scope, ctx);
            let free = collect_free_vars_stmts(body, ctx, scope, &bound);
            let clones = clone_preamble(&free, scope);
            let mutables = find_reassigned_locals(body);
            let body_code = emit_stmts(body, ctx, &mut inner_scope, &mutables, depth + 2);
            let closure = if clones.is_empty() {
                format!(
                    "move |{param_pat}| {{\n{body_code}\n{}}}",
                    indent(depth + 1)
                )
            } else {
                format!(
                    "{{\n{}\n{}move |{param_pat}| {{\n{body_code}\n{}}}\n{pad}}}",
                    clones
                        .iter()
                        .map(|c| format!("{}{c}", indent(depth + 1)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    indent(depth + 1),
                    indent(depth + 1)
                )
            };
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::CallbackVar {
                        param_count: params.len(),
                    },
                    ty: Some(TypeIR::Callback {
                        params: params
                            .iter()
                            .map(|p| p.ty.clone().unwrap_or(TypeIR::Any))
                            .collect(),
                        ret: Box::new(TypeIR::Void),
                    }),
                    is_fetch_response: false,
                },
            );
            if deps.is_empty() {
                format!("{pad}let {rust_name} = cx.use_callback({closure});")
            } else {
                let deps_code = emit_deps(deps, ctx, scope);
                format!("{pad}let {rust_name} = cx.use_callback_deps({deps_code}, {closure});")
            }
        }
        HookIR::UseEffect {
            body,
            deps,
            is_async,
        } => emit_effect_hook(
            "use_effect",
            body,
            deps.as_deref(),
            *is_async,
            ctx,
            scope,
            depth,
        ),
        HookIR::UseLayoutEffect {
            body,
            deps,
            is_async,
        } => emit_effect_hook(
            "use_layout_effect",
            body,
            deps.as_deref(),
            *is_async,
            ctx,
            scope,
            depth,
        ),
        HookIR::UseReducer {
            state_var,
            dispatch_var,
            reducer,
            initial,
            state_type,
            action_type,
        } => {
            let s_rust = var_ident(state_var);
            let d_rust = var_ident(dispatch_var);
            let reducer_code = emit_expr_owned(reducer, ctx, scope);
            let init_scope = scope.with_expected_type(Some(state_type.clone()));
            let init_code = emit_expr_owned(initial, ctx, &init_scope);
            let ty_ann = if matches!(state_type, TypeIR::Any | TypeIR::Void)
                || matches!(action_type, TypeIR::Any | TypeIR::Void)
            {
                String::new()
            } else {
                format!(
                    ": ({}, Callback<{}>)",
                    type_ir_to_rust_in_ctx(state_type, ctx),
                    type_ir_to_rust_in_ctx(action_type, ctx)
                )
            };
            scope.insert(
                state_var.clone(),
                BindingInfo {
                    rust_name: s_rust.clone(),
                    kind: VarKind::State,
                    ty: Some(state_type.clone()),
                    is_fetch_response: false,
                },
            );
            scope.insert(
                dispatch_var.clone(),
                BindingInfo {
                    rust_name: d_rust.clone(),
                    kind: VarKind::Dispatch,
                    ty: Some(action_type.clone()),
                    is_fetch_response: false,
                },
            );
            format!(
                "{pad}let ({s_rust}, {d_rust}){ty_ann} = cx.use_reducer(move |__state, __action| ({reducer_code})(__state.clone(), __action), {init_code});"
            )
        }
        HookIR::UseContext {
            var_name,
            context_name,
            value_type,
        } => {
            let rust_name = var_ident(var_name);
            let ctx_lit = escape_rust_string(context_name);
            let resolved_ty = if matches!(value_type, TypeIR::Any | TypeIR::Void) {
                ctx.contexts
                    .get(context_name)
                    .map(|c| c.value_type.clone())
                    .unwrap_or_else(|| value_type.clone())
            } else {
                value_type.clone()
            };
            let rust_ty = type_ir_to_rust_in_ctx(&resolved_ty, ctx);
            let default_expr = if let Some(default_path) = ctx.context_default_path(context_name) {
                format!("{default_path}()")
            } else {
                "Default::default()".to_string()
            };
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Context,
                    ty: Some(resolved_ty),
                    is_fetch_response: false,
                },
            );
            format!(
                "{pad}let {rust_name}: {rust_ty} = cx.use_context::<{rust_ty}>(\"{ctx_lit}\", {default_expr});"
            )
        }
        HookIR::UseTransition {
            is_pending_var,
            start_var,
        } => {
            let p_rust = var_ident(is_pending_var);
            let s_rust = var_ident(start_var);
            scope.insert(
                is_pending_var.clone(),
                BindingInfo {
                    rust_name: p_rust.clone(),
                    kind: VarKind::State,
                    ty: Some(TypeIR::Bool),
                    is_fetch_response: false,
                },
            );
            scope.insert(
                start_var.clone(),
                BindingInfo {
                    rust_name: s_rust.clone(),
                    kind: VarKind::Transition,
                    ty: None,
                    is_fetch_response: false,
                },
            );
            format!("{pad}let ({p_rust}, {s_rust}) = cx.use_transition();")
        }
        HookIR::UseDeferredValue {
            var_name,
            value,
            value_type,
        } => {
            let rust_name = var_ident(var_name);
            let init_scope = scope.with_expected_type(Some(value_type.clone()));
            let val_code = emit_expr_owned(value, ctx, &init_scope);
            let ty_ann = if matches!(value_type, TypeIR::Any | TypeIR::Void) {
                String::new()
            } else {
                format!(": {}", type_ir_to_rust_in_ctx(value_type, ctx))
            };
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Local,
                    ty: Some(value_type.clone()),
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name}{ty_ann} = cx.use_deferred_value({val_code});")
        }
        HookIR::UseId { var_name } => {
            let rust_name = var_ident(var_name);
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Local,
                    ty: Some(TypeIR::String),
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name}: String = cx.use_id();")
        }
        HookIR::UseSearchParams {
            params_var,
            setter_var,
        } => {
            let p_rust = var_ident(params_var);
            scope.insert(
                params_var.clone(),
                BindingInfo {
                    rust_name: p_rust.clone(),
                    kind: VarKind::SearchParams,
                    ty: Some(TypeIR::Map(
                        Box::new(TypeIR::String),
                        Box::new(TypeIR::String),
                    )),
                    is_fetch_response: false,
                },
            );
            if let Some(setter) = setter_var {
                let s_rust = var_ident(setter);
                scope.insert(
                    setter.clone(),
                    BindingInfo {
                        rust_name: s_rust.clone(),
                        kind: VarKind::CallbackVar { param_count: 1 },
                        ty: Some(TypeIR::Map(
                            Box::new(TypeIR::String),
                            Box::new(TypeIR::String),
                        )),
                        is_fetch_response: false,
                    },
                );
                format!("{pad}let ({p_rust}, {s_rust}) = cx.use_search_params();")
            } else {
                format!("{pad}let ({p_rust}, _) = cx.use_search_params();")
            }
        }
        HookIR::UseNavigate { var_name } => {
            let rust_name = var_ident(var_name);
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Navigate,
                    ty: None,
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name} = cx.use_navigate();")
        }
        HookIR::UseParams { var_name } => {
            let rust_name = var_ident(var_name);
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Params,
                    ty: Some(TypeIR::Map(
                        Box::new(TypeIR::String),
                        Box::new(TypeIR::String),
                    )),
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name} = cx.use_params();")
        }
        HookIR::UseLocation { var_name } => {
            let rust_name = var_ident(var_name);
            scope.insert(
                var_name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Location,
                    ty: None,
                    is_fetch_response: false,
                },
            );
            format!("{pad}let {rust_name} = cx.use_location();")
        }
        HookIR::UseFrame {
            delta_var,
            elapsed_var,
            body,
        } => {
            let delta_rust = var_ident(delta_var);
            let mut bound = HashSet::new();
            bound.insert(delta_var.clone());
            bound.insert(delta_rust.clone());

            let mut inner_scope = scope.child();
            inner_scope.in_async = false;
            inner_scope.insert(
                delta_var.clone(),
                BindingInfo {
                    rust_name: delta_rust.clone(),
                    kind: VarKind::LambdaParam,
                    ty: Some(TypeIR::Number),
                    is_fetch_response: false,
                },
            );

            let mutables = find_reassigned_locals(body);
            let delta_mut = if mutables.contains(delta_var) || mutables.contains(&delta_rust) {
                "mut "
            } else {
                ""
            };
            let body_pad = indent(depth + 2);
            let mut prelude = vec![format!(
                "{body_pad}let {delta_mut}{delta_rust} = __delta as f64;"
            )];

            let elapsed_param = if let Some(elapsed_name) = elapsed_var {
                let elapsed_rust = var_ident(elapsed_name);
                bound.insert(elapsed_name.clone());
                bound.insert(elapsed_rust.clone());
                inner_scope.insert(
                    elapsed_name.clone(),
                    BindingInfo {
                        rust_name: elapsed_rust.clone(),
                        kind: VarKind::LambdaParam,
                        ty: Some(TypeIR::Number),
                        is_fetch_response: false,
                    },
                );
                let elapsed_mut =
                    if mutables.contains(elapsed_name) || mutables.contains(&elapsed_rust) {
                        "mut "
                    } else {
                        ""
                    };
                prelude.push(format!(
                    "{body_pad}let {elapsed_mut}{elapsed_rust} = __elapsed as f64;"
                ));
                "__elapsed: f32"
            } else {
                "_: f32"
            };

            let free = collect_free_vars_stmts(body, ctx, scope, &bound);
            let clones = clone_preamble(&free, scope);
            let body_code = emit_stmts(body, ctx, &mut inner_scope, &mutables, depth + 2);
            let inner_pad = indent(depth + 1);

            let mut lines = Vec::new();
            if clones.is_empty() {
                lines.push(format!(
                    "{pad}cx.use_frame(move |__delta: f32, {elapsed_param}| {{"
                ));
                lines.extend(prelude);
                if !body_code.is_empty() {
                    lines.push(body_code);
                }
                lines.push(format!("{pad}}});"));
            } else {
                lines.push(format!("{pad}cx.use_frame({{"));
                for c in &clones {
                    lines.push(format!("{inner_pad}{c}"));
                }
                lines.push(format!(
                    "{inner_pad}move |__delta: f32, {elapsed_param}| {{"
                ));
                lines.extend(prelude);
                if !body_code.is_empty() {
                    lines.push(body_code);
                }
                lines.push(format!("{inner_pad}}}"));
                lines.push(format!("{pad}}});"));
            }
            lines.join("\n")
        }
    }
}

fn emit_effect_hook(
    method: &str,
    body: &[StmtIR],
    deps: Option<&[ExprIR]>,
    is_async: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let deps_code = deps
        .map(|d| emit_deps(d, ctx, scope))
        .unwrap_or_else(|| "()".to_string());
    let (exec_body, cleanup_fn) = match body.split_last() {
        Some((StmtIR::Return(Some(ExprIR::ArrowFn { body: cb_body, .. })), rest)) => {
            (rest, Some(cb_body))
        }
        _ => (body, None),
    };
    let free = collect_free_vars_stmts(body, ctx, scope, &HashSet::new());
    let outer_clones = clone_preamble(&free, scope);
    let mut inner_scope = scope.child();
    inner_scope.in_async = is_async;
    inner_scope.in_effect = !is_async;
    let mutables = find_reassigned_locals(exec_body);

    let inner_pad = indent(depth + 1);
    let mut lines = Vec::new();
    lines.push(format!("{pad}cx.{method}({deps_code}, {{"));
    for c in &outer_clones {
        lines.push(format!("{inner_pad}{c}"));
    }
    lines.push(format!("{inner_pad}move || {{"));

    if is_async {
        let async_pad = indent(depth + 2);
        // Re-clone inside `move ||` so the effect closure stays `Fn`, not `FnOnce`.
        for c in &outer_clones {
            lines.push(format!("{async_pad}{c}"));
        }
        lines.push(format!("{async_pad}spawn_async(async move {{"));
        let body_code = emit_stmts(exec_body, ctx, &mut inner_scope, &mutables, depth + 3);
        if !body_code.is_empty() {
            lines.push(body_code);
        }
        lines.push(format!("{async_pad}}});"));
        if cleanup_fn.is_some() {
            lines.push(format!(
                "{async_pad}// effect cleanup callback omitted for async effect"
            ));
        }
        lines.push(format!("{}None", indent(depth + 2)));
    } else {
        let body_code = emit_stmts(exec_body, ctx, &mut inner_scope, &mutables, depth + 2);
        if !body_code.is_empty() {
            lines.push(body_code);
        }
        if let Some(cleanup_body) = cleanup_fn {
            let cleanup_free = match cleanup_body {
                ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, &inner_scope, &HashSet::new()),
                ArrowBody::Block(stmts) => {
                    collect_free_vars_stmts(stmts, ctx, &inner_scope, &HashSet::new())
                }
            };
            let cleanup_clones = clone_preamble(&cleanup_free, &inner_scope);
            let mut cleanup_scope = inner_scope.child();
            let cleanup_code = match cleanup_body {
                ArrowBody::Expr(e) => {
                    format!("{};", emit_expr_owned(e, ctx, &cleanup_scope))
                }
                ArrowBody::Block(stmts) => {
                    let c_muts = find_reassigned_locals(stmts);
                    emit_stmts(stmts, ctx, &mut cleanup_scope, &c_muts, 0)
                }
            };
            if cleanup_clones.is_empty() {
                lines.push(format!(
                    "{}Some(Box::new(move || {{ {cleanup_code} }}))",
                    indent(depth + 2)
                ));
            } else {
                lines.push(format!(
                    "{}Some(Box::new({{ {} move || {{ {cleanup_code} }} }}))",
                    indent(depth + 2),
                    cleanup_clones.join(" ")
                ));
            }
        } else {
            lines.push(format!("{}None", indent(depth + 2)));
        }
    }

    lines.push(format!("{inner_pad}}}"));
    lines.push(format!("{pad}}});"));
    lines.join("\n")
}

fn emit_handler(
    handler: &rusty_ir::HandlerIR,
    is_event_handler: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let inner_pad = indent(depth + 1);
    let rust_name = var_ident(&handler.name);
    let mut bound = HashSet::new();
    let mut inner_scope = scope.child();
    inner_scope.in_async = handler.is_async;
    inner_scope.return_type = handler.return_type.clone();

    // Non-void local helper functions inside a component (`const formatTimer = (sec: number) => ...`)
    // cannot be wrapped in `Callback<T>` (which returns `()`). Emit a plain Rust closure instead.
    let returns_value = !is_event_handler
        && !handler.is_async
        && handler
            .return_type
            .as_ref()
            .is_some_and(|t| !matches!(t, TypeIR::Void | TypeIR::Null));
    if returns_value {
        let param_list = handler
            .params
            .iter()
            .map(|p| {
                let rp = var_ident(&p.name);
                let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
                let rust_ty = type_ir_to_rust_in_ctx(ty, ctx);
                bound.insert(p.name.clone());
                bound.insert(rp.clone());
                inner_scope.insert(
                    p.name.clone(),
                    BindingInfo {
                        rust_name: rp.clone(),
                        kind: VarKind::LambdaParam,
                        ty: p.ty.clone(),
                        is_fetch_response: false,
                    },
                );
                format!("{rp}: {rust_ty}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let free = collect_free_vars_stmts(&handler.body, ctx, scope, &bound);
        let clones = clone_preamble(&free, scope);
        let mutables = find_reassigned_locals(&handler.body);
        let body_code = emit_stmts(&handler.body, ctx, &mut inner_scope, &mutables, depth + 2);
        let ret_ann = handler
            .return_type
            .as_ref()
            .filter(|t| !matches!(t, TypeIR::Any))
            .map(|t| format!(" -> {}", type_ir_to_rust_in_ctx(t, ctx)))
            .unwrap_or_default();
        let mut lines = Vec::new();
        if clones.is_empty() {
            lines.push(format!(
                "{pad}let {rust_name} = move |{param_list}|{ret_ann} {{"
            ));
            if !body_code.is_empty() {
                lines.push(body_code);
            }
            lines.push(format!("{pad}}};"));
        } else {
            lines.push(format!("{pad}let {rust_name} = {{"));
            for c in &clones {
                lines.push(format!("{inner_pad}{c}"));
            }
            lines.push(format!("{inner_pad}move |{param_list}|{ret_ann} {{"));
            if !body_code.is_empty() {
                lines.push(body_code);
            }
            lines.push(format!("{inner_pad}}}"));
            lines.push(format!("{pad}}};"));
        }
        return lines.join("\n");
    }

    let mut event_param_binding: Option<(String, String)> = None;
    let (cb_arg_ty, param_pat) = if is_event_handler || handler.params.is_empty() {
        if is_event_handler && handler.params.len() == 1 {
            let p = &handler.params[0];
            let rp = var_ident(&p.name);
            let mut probe_scope = Scope::new();
            probe_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rp.clone(),
                    kind: VarKind::LambdaParam,
                    ty: Some(TypeIR::Named("DomEvent".to_string())),
                    is_fetch_response: false,
                },
            );
            if !collect_free_vars_stmts(&handler.body, ctx, &probe_scope, &HashSet::new()).is_empty()
            {
                bound.insert(p.name.clone());
                bound.insert(rp.clone());
                inner_scope.insert(
                    p.name.clone(),
                    BindingInfo {
                        rust_name: rp.clone(),
                        kind: VarKind::LambdaParam,
                        ty: Some(TypeIR::Named("DomEvent".to_string())),
                        is_fetch_response: false,
                    },
                );
                event_param_binding = Some((p.name.clone(), rp));
            }
        }
        ("()".to_string(), "_: ()".to_string())
    } else if handler.params.len() == 1 {
        let p = &handler.params[0];
        let rp = var_ident(&p.name);
        let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
        let rust_ty = type_ir_to_rust_in_ctx(ty, ctx);
        bound.insert(p.name.clone());
        bound.insert(rp.clone());
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rp.clone(),
                kind: VarKind::LambdaParam,
                ty: p.ty.clone(),
                is_fetch_response: false,
            },
        );
        (rust_ty.clone(), format!("{rp}: {rust_ty}"))
    } else {
        let mut names = Vec::new();
        let mut tys = Vec::new();
        for p in &handler.params {
            let rp = var_ident(&p.name);
            let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
            let rust_ty = type_ir_to_rust_in_ctx(ty, ctx);
            bound.insert(p.name.clone());
            bound.insert(rp.clone());
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rp.clone(),
                    kind: VarKind::LambdaParam,
                    ty: p.ty.clone(),
                    is_fetch_response: false,
                },
            );
            names.push(rp);
            tys.push(rust_ty);
        }
        let tuple_ty = format!("({})", tys.join(", "));
        (
            tuple_ty.clone(),
            format!("({}): {tuple_ty}", names.join(", ")),
        )
    };

    let free = collect_free_vars_stmts(&handler.body, ctx, scope, &bound);
    let clones = clone_preamble(&free, scope);
    let mutables = find_reassigned_locals(&handler.body);

    let mut lines = Vec::new();
    lines.push(format!(
        "{pad}let {rust_name}: Callback<{cb_arg_ty}> = Callback::new({{"
    ));
    for c in &clones {
        lines.push(format!("{inner_pad}{c}"));
    }
    lines.push(format!("{inner_pad}move |{param_pat}| {{"));
    if handler.is_async {
        let async_pad = indent(depth + 2);
        let body_pad = indent(depth + 3);
        for c in &clones {
            lines.push(format!("{async_pad}{c}"));
        }
        lines.push(format!("{async_pad}spawn_async(async move {{"));
        if let Some((raw_name, rp)) = &event_param_binding {
            let mut_kw = if mutables.contains(raw_name) || mutables.contains(rp) {
                "mut "
            } else {
                ""
            };
            lines.push(format!("{body_pad}let {mut_kw}{rp} = DomEvent::default();"));
        }
        let body_code = emit_stmts(&handler.body, ctx, &mut inner_scope, &mutables, depth + 3);
        if !body_code.is_empty() {
            lines.push(body_code);
        }
        lines.push(format!("{async_pad}}});"));
    } else {
        let body_pad = indent(depth + 2);
        if let Some((raw_name, rp)) = &event_param_binding {
            let mut_kw = if mutables.contains(raw_name) || mutables.contains(rp) {
                "mut "
            } else {
                ""
            };
            lines.push(format!("{body_pad}let {mut_kw}{rp} = DomEvent::default();"));
        }
        let body_code = emit_stmts(&handler.body, ctx, &mut inner_scope, &mutables, depth + 2);
        if !body_code.is_empty() {
            lines.push(body_code);
        }
    }
    lines.push(format!("{inner_pad}}}"));
    lines.push(format!("{pad}}});"));
    lines.join("\n")
}

fn emit_callback_params(
    params: &[rusty_ir::ParamIR],
    bound: &mut HashSet<String>,
    scope: &mut Scope,
    ctx: &CodegenCtx,
) -> String {
    if params.is_empty() {
        return "_: ()".to_string();
    }
    if params.len() == 1 {
        let p = &params[0];
        let rp = var_ident(&p.name);
        bound.insert(p.name.clone());
        bound.insert(rp.clone());
        scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rp.clone(),
                kind: VarKind::LambdaParam,
                ty: p.ty.clone(),
                is_fetch_response: false,
            },
        );
        return if let Some(ty) = &p.ty {
            format!("{rp}: {}", type_ir_to_rust_in_ctx(ty, ctx))
        } else {
            rp
        };
    }

    let mut names = Vec::new();
    let mut tys = Vec::new();
    let mut all_typed = true;
    for p in params {
        let rp = var_ident(&p.name);
        bound.insert(p.name.clone());
        bound.insert(rp.clone());
        scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rp.clone(),
                kind: VarKind::LambdaParam,
                ty: p.ty.clone(),
                is_fetch_response: false,
            },
        );
        names.push(rp);
        if let Some(ty) = &p.ty {
            tys.push(type_ir_to_rust_in_ctx(ty, ctx));
        } else {
            all_typed = false;
        }
    }
    if all_typed {
        format!("({}): ({})", names.join(", "), tys.join(", "))
    } else {
        format!("({})", names.join(", "))
    }
}

fn emit_deps(deps: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    if deps.is_empty() {
        return "()".to_string();
    }
    if deps.len() == 1 {
        return emit_expr_owned(&deps[0], ctx, scope);
    }
    let items = deps
        .iter()
        .map(|d| emit_expr_owned(d, ctx, scope))
        .collect::<Vec<_>>()
        .join(", ");
    format!("({items})")
}
