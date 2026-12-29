use std::collections::{HashMap, HashSet};
use std::path::Path;

use oxc_ast::ast::{
    ArrayPattern, BindingPattern, BindingPatternKind, Declaration, ExportDefaultDeclarationKind,
    Expression, FormalParameter, Function, ImportDeclarationSpecifier, Program, Statement, TSType,
    VariableDeclarator,
};
use oxc_span::Span;
use rusty_ir::{
    ArrowBody, ComponentIR, Diagnostic, ExprIR, FieldDef, HandlerIR, HookIR, LocalBindingIR,
    PropDef, RouteIR, SourceSpan, TypeDef, TypeIR, ViewNodeIR, sanitize_rust_ident, to_snake_case,
};
use rusty_style::CssStylesheet;

use crate::lower_expr::{ExprLowerer, lower_formal_params, stmts_contain_async, unwrap_expr};
use crate::lower_jsx::{JsxLowerer, expr_contains_jsx, find_rendered_root_component};
use crate::lower_types::{
    binding_ident_name, binding_pattern_type, infer_type_from_expr, lower_interface,
    lower_signatures, lower_ts_type, lower_type_alias, property_key_name,
};
use crate::parser::SourceFile;

/// Parsed result for a single TypeScript/JavaScript source module.
#[derive(Debug, Clone)]
pub struct ParsedModule {
    pub path: String,
    pub types: Vec<TypeDef>,
    pub constants: Vec<LocalBindingIR>,
    pub components: Vec<ComponentIR>,
    pub routes: Vec<RouteIR>,
    pub rendered_root: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lower a parsed Oxc `Program` into types, constants, components, routes, and diagnostics.
pub fn lower_program<'a>(
    program: &Program<'a>,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    known_types: &HashMap<String, Vec<FieldDef>>,
) -> ParsedModule {
    let empty_shaders = HashMap::new();
    lower_program_with_shaders(
        program,
        source_file,
        stylesheet,
        known_types,
        &empty_shaders,
    )
}

/// Lower a parsed Oxc `Program` with project-level WGSL shader path-to-constant mappings.
pub fn lower_program_with_shaders<'a>(
    program: &Program<'a>,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    known_types: &HashMap<String, Vec<FieldDef>>,
    known_shaders: &HashMap<String, String>,
) -> ParsedModule {
    let mut types = Vec::new();
    let mut local_structs = known_types.clone();
    let mut shader_imports: HashMap<String, String> = HashMap::new();
    let mut constants = Vec::new();
    let mut const_types: HashMap<String, TypeIR> = HashMap::new();
    let mut components = Vec::new();
    let mut routes = Vec::new();
    let mut diagnostics = Vec::new();
    let mut rendered_root = None;

    // Pass 1: collect type definitions and WGSL shader imports so props and shader refs resolve cleanly.
    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(import_decl) => {
                collect_shader_import(
                    import_decl,
                    source_file.path,
                    known_shaders,
                    &mut shader_imports,
                );
            }
            Statement::TSInterfaceDeclaration(decl) => {
                let td = lower_interface(decl, false);
                record_struct_fields(&td, &mut local_structs);
                types.push(td);
            }
            Statement::TSTypeAliasDeclaration(decl) => {
                let td = lower_type_alias(decl, false);
                record_struct_fields(&td, &mut local_structs);
                types.push(td);
            }
            Statement::ExportNamedDeclaration(exp) => {
                if let Some(decl) = &exp.declaration {
                    match decl {
                        Declaration::TSInterfaceDeclaration(iface) => {
                            let td = lower_interface(iface, true);
                            record_struct_fields(&td, &mut local_structs);
                            types.push(td);
                        }
                        Declaration::TSTypeAliasDeclaration(alias) => {
                            let td = lower_type_alias(alias, true);
                            record_struct_fields(&td, &mut local_structs);
                            types.push(td);
                        }
                        _ => {}
                    }
                }
            }
            Statement::ExpressionStatement(expr_stmt) if rendered_root.is_none() => {
                rendered_root = find_rendered_root_component(&expr_stmt.expression);
            }
            _ => {}
        }
    }

    // Track which native directives were claimed by a component.
    let mut claimed_directives: HashSet<usize> = HashSet::new();

    // Pass 2: collect module-level constants and React function components.
    for stmt in &program.body {
        match stmt {
            Statement::FunctionDeclaration(func) => {
                if let Some(comp) = try_lower_function_component(
                    func,
                    false,
                    false,
                    source_file,
                    stylesheet,
                    &local_structs,
                    &const_types,
                    &shader_imports,
                    &mut routes,
                    &mut diagnostics,
                    &mut claimed_directives,
                ) {
                    components.push(comp);
                }
            }
            Statement::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    handle_module_declarator(
                        declarator,
                        false,
                        source_file,
                        stylesheet,
                        &local_structs,
                        &mut const_types,
                        &shader_imports,
                        &mut constants,
                        &mut components,
                        &mut routes,
                        &mut diagnostics,
                        &mut claimed_directives,
                    );
                }
            }
            Statement::ExportNamedDeclaration(exp) => {
                if let Some(decl) = &exp.declaration {
                    match decl {
                        Declaration::FunctionDeclaration(func) => {
                            if let Some(comp) = try_lower_function_component(
                                func,
                                true,
                                false,
                                source_file,
                                stylesheet,
                                &local_structs,
                                &const_types,
                                &shader_imports,
                                &mut routes,
                                &mut diagnostics,
                                &mut claimed_directives,
                            ) {
                                components.push(comp);
                            }
                        }
                        Declaration::VariableDeclaration(var_decl) => {
                            for declarator in &var_decl.declarations {
                                handle_module_declarator(
                                    declarator,
                                    true,
                                    source_file,
                                    stylesheet,
                                    &local_structs,
                                    &mut const_types,
                                    &shader_imports,
                                    &mut constants,
                                    &mut components,
                                    &mut routes,
                                    &mut diagnostics,
                                    &mut claimed_directives,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            Statement::ExportDefaultDeclaration(exp) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(func) = &exp.declaration
                    && let Some(comp) = try_lower_function_component(
                        func,
                        true,
                        true,
                        source_file,
                        stylesheet,
                        &local_structs,
                        &const_types,
                        &shader_imports,
                        &mut routes,
                        &mut diagnostics,
                        &mut claimed_directives,
                    )
                {
                    components.push(comp);
                }
            }
            _ => {}
        }
    }

    // Emit diagnostics for any `@rusty-native` directives outside component bodies.
    for (idx, directive) in source_file.directives.iter().enumerate() {
        if !claimed_directives.contains(&idx) {
            diagnostics.push(
                Diagnostic::info("RUSTY_ESCAPE_HATCH", directive.text.clone())
                    .with_span(SourceSpan {
                        file: source_file.path.to_string(),
                        line: directive.line,
                        column: directive.column,
                        length: directive.snippet.len(),
                    })
                    .with_snippet(directive.snippet.clone()),
            );
        }
    }

    ParsedModule {
        path: source_file.path.to_string(),
        types,
        constants,
        components,
        routes,
        rendered_root,
        diagnostics,
    }
}

fn collect_shader_import(
    import_decl: &oxc_ast::ast::ImportDeclaration<'_>,
    source_file_path: &str,
    known_shaders: &HashMap<String, String>,
    shader_imports: &mut HashMap<String, String>,
) {
    let raw = import_decl.source.value.as_str();
    let clean = raw.split(['?', '#']).next().unwrap_or(raw);
    if !clean.to_ascii_lowercase().ends_with(".wgsl") {
        return;
    }
    let Some(specifiers) = &import_decl.specifiers else {
        return;
    };

    let const_name = resolve_shader_import(source_file_path, clean, known_shaders);
    for spec in specifiers {
        match spec {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default_spec) => {
                shader_imports.insert(default_spec.local.name.to_string(), const_name.clone());
            }
            ImportDeclarationSpecifier::ImportSpecifier(named)
                if named.imported.name() == "default" =>
            {
                shader_imports.insert(named.local.name.to_string(), const_name.clone());
            }
            _ => {}
        }
    }
}

fn resolve_shader_import(
    source_file_path: &str,
    clean_specifier: &str,
    known_shaders: &HashMap<String, String>,
) -> String {
    if let Some(rest) = clean_specifier
        .strip_prefix("@/")
        .or_else(|| clean_specifier.strip_prefix("~/"))
    {
        let candidate = normalize_posix_path(&format!("src/{rest}"));
        if let Some(const_name) = known_shaders.get(&candidate) {
            return const_name.clone();
        }
        let stripped = normalize_posix_path(rest);
        if let Some(const_name) = known_shaders.get(&stripped) {
            return const_name.clone();
        }
    } else if clean_specifier.starts_with('/') {
        let stripped = normalize_posix_path(clean_specifier.trim_start_matches('/'));
        if let Some(const_name) = known_shaders.get(&stripped) {
            return const_name.clone();
        }
        let in_src = normalize_posix_path(&format!("src/{stripped}"));
        if let Some(const_name) = known_shaders.get(&in_src) {
            return const_name.clone();
        }
    } else {
        let base_dir = Path::new(source_file_path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("");
        let joined = if base_dir.is_empty() {
            clean_specifier.to_string()
        } else {
            format!("{base_dir}/{clean_specifier}")
        };
        let normalized = normalize_posix_path(&joined);
        if let Some(const_name) = known_shaders.get(&normalized) {
            return const_name.clone();
        }
    }

    let stem = Path::new(clean_specifier)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("shader");
    crate::shader_const_name(stem)
}

fn normalize_posix_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn record_struct_fields(td: &TypeDef, structs: &mut HashMap<String, Vec<FieldDef>>) {
    if let TypeDef::Struct { name, fields, .. } = td {
        structs.insert(name.clone(), fields.clone());
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_module_declarator<'a>(
    declarator: &VariableDeclarator<'a>,
    exported: bool,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    const_types: &mut HashMap<String, TypeIR>,
    shader_imports: &HashMap<String, String>,
    constants: &mut Vec<LocalBindingIR>,
    components: &mut Vec<ComponentIR>,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
    claimed_directives: &mut HashSet<usize>,
) {
    let Some(name) = binding_ident_name(&declarator.id) else {
        return;
    };
    let Some(init_expr) = &declarator.init else {
        return;
    };

    if is_pascal_case_name(&name) {
        let unwrapped = unwrap_expr(init_expr);
        match unwrapped {
            Expression::ArrowFunctionExpression(arrow) => {
                if block_returns_jsx(&arrow.body.statements, arrow.expression) {
                    let (fc_props_ty, fc_inline_fields) = extract_react_fc_props(&declarator.id);
                    let comp = lower_component_parts(
                        name,
                        declarator.span,
                        exported,
                        false,
                        &arrow.params.items,
                        fc_props_ty,
                        fc_inline_fields,
                        &arrow.body.statements,
                        arrow.expression,
                        source_file,
                        stylesheet,
                        struct_types,
                        const_types,
                        shader_imports,
                        routes,
                        diagnostics,
                        claimed_directives,
                    );
                    components.push(comp);
                    return;
                }
            }
            Expression::FunctionExpression(func) => {
                if let Some(body) = &func.body
                    && block_returns_jsx(&body.statements, false)
                {
                    let (fc_props_ty, fc_inline_fields) = extract_react_fc_props(&declarator.id);
                    let comp = lower_component_parts(
                        name,
                        declarator.span,
                        exported,
                        false,
                        &func.params.items,
                        fc_props_ty,
                        fc_inline_fields,
                        &body.statements,
                        false,
                        source_file,
                        stylesheet,
                        struct_types,
                        const_types,
                        shader_imports,
                        routes,
                        diagnostics,
                        claimed_directives,
                    );
                    components.push(comp);
                    return;
                }
            }
            _ => {}
        }
    }

    // Otherwise lower as a module-level constant if it's a non-function value.
    if !matches!(
        unwrap_expr(init_expr),
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    ) {
        let ty = binding_pattern_type(&declarator.id);
        let hint = ty.as_ref().and_then(named_element_hint);
        let mut expr_lowerer =
            ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
        let init = expr_lowerer.lower_expr_with_hint(init_expr, hint.as_deref());
        let resolved_ty = ty
            .clone()
            .unwrap_or_else(|| infer_type_from_expr(&init, const_types));
        const_types.insert(name.clone(), resolved_ty);
        constants.push(LocalBindingIR { name, ty, init });
    }
}

#[allow(clippy::too_many_arguments)]
fn try_lower_function_component<'a>(
    func: &Function<'a>,
    exported: bool,
    is_default_export: bool,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    const_types: &HashMap<String, TypeIR>,
    shader_imports: &HashMap<String, String>,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
    claimed_directives: &mut HashSet<usize>,
) -> Option<ComponentIR> {
    let name = func.id.as_ref()?.name.to_string();
    if !is_pascal_case_name(&name) {
        return None;
    }
    let body = func.body.as_ref()?;
    if !block_returns_jsx(&body.statements, false) {
        return None;
    }

    Some(lower_component_parts(
        name,
        func.span,
        exported,
        is_default_export,
        &func.params.items,
        None,
        None,
        &body.statements,
        false,
        source_file,
        stylesheet,
        struct_types,
        const_types,
        shader_imports,
        routes,
        diagnostics,
        claimed_directives,
    ))
}

#[allow(clippy::too_many_arguments)]
fn lower_component_parts<'a>(
    name: String,
    span: Span,
    exported: bool,
    is_default_export: bool,
    params: &[FormalParameter<'a>],
    fc_props_ty: Option<TypeIR>,
    fc_inline_fields: Option<Vec<FieldDef>>,
    stmts: &[Statement<'a>],
    is_expr_arrow: bool,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    const_types: &HashMap<String, TypeIR>,
    shader_imports: &HashMap<String, String>,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
    claimed_directives: &mut HashSet<usize>,
) -> ComponentIR {
    let props = extract_props(
        params,
        fc_props_ty.as_ref(),
        fc_inline_fields,
        struct_types,
        shader_imports,
        source_file,
        diagnostics,
    );

    let mut type_env = const_types.clone();
    for prop in &props {
        type_env.insert(prop.name.clone(), prop.ty.clone());
    }

    let mut hooks = Vec::new();
    let mut locals = Vec::new();
    let mut handlers = Vec::new();
    let mut body = ViewNodeIR::Empty;

    if is_expr_arrow && let Some(Statement::ExpressionStatement(expr_stmt)) = stmts.first() {
        let mut jsx_lowerer = JsxLowerer::new(source_file, stylesheet, diagnostics, routes)
            .with_shader_imports(shader_imports);
        body = jsx_lowerer.lower_view_expr(&expr_stmt.expression);
    } else {
        for stmt in stmts {
            match stmt {
                Statement::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        lower_component_var(
                            declarator,
                            source_file,
                            shader_imports,
                            &mut type_env,
                            &mut hooks,
                            &mut locals,
                            &mut handlers,
                            diagnostics,
                        );
                    }
                }
                Statement::ExpressionStatement(expr_stmt) => {
                    if let Some(hook) = try_lower_standalone_hook(
                        &expr_stmt.expression,
                        source_file,
                        shader_imports,
                        diagnostics,
                    ) {
                        hooks.push(hook);
                    }
                }
                Statement::FunctionDeclaration(func) => {
                    if let Some(id) = &func.id
                        && let Some(func_body) = &func.body
                    {
                        let params = lower_formal_params(&func.params.items);
                        let mut expr_lowerer = ExprLowerer::new(source_file, diagnostics)
                            .with_shader_imports(shader_imports);
                        let lowered_body = expr_lowerer.lower_stmts(&func_body.statements);
                        let is_async = func.r#async || stmts_contain_async(&lowered_body);
                        handlers.push(HandlerIR {
                            name: id.name.to_string(),
                            params,
                            body: lowered_body,
                            is_async,
                        });
                    }
                }
                Statement::ReturnStatement(ret) => {
                    if let Some(arg) = &ret.argument {
                        let mut jsx_lowerer =
                            JsxLowerer::new(source_file, stylesheet, diagnostics, routes)
                                .with_shader_imports(shader_imports);
                        body = jsx_lowerer.lower_view_expr(arg);
                    } else {
                        body = ViewNodeIR::Empty;
                    }
                }
                _ => {}
            }
        }
    }

    let (start_line, _) = source_file.offset_to_line_col(span.start);
    let (end_line, _) = source_file.offset_to_line_col(span.end);
    let mut native_directives = Vec::new();
    for (idx, directive) in source_file.directives.iter().enumerate() {
        if directive.line >= start_line.saturating_sub(1)
            && directive.line <= end_line
            && claimed_directives.insert(idx)
        {
            native_directives.push(directive.text.clone());
            diagnostics.push(
                Diagnostic::info("RUSTY_ESCAPE_HATCH", directive.text.clone())
                    .with_span(SourceSpan {
                        file: source_file.path.to_string(),
                        line: directive.line,
                        column: directive.column,
                        length: directive.snippet.len(),
                    })
                    .with_snippet(directive.snippet.clone()),
            );
        }
    }

    ComponentIR {
        name,
        source_file: source_file.path.to_string(),
        exported,
        is_default_export,
        props,
        hooks,
        locals,
        handlers,
        native_directives,
        body,
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_component_var<'a>(
    declarator: &VariableDeclarator<'a>,
    source_file: &'a SourceFile<'a>,
    shader_imports: &HashMap<String, String>,
    type_env: &mut HashMap<String, TypeIR>,
    hooks: &mut Vec<HookIR>,
    locals: &mut Vec<LocalBindingIR>,
    handlers: &mut Vec<HandlerIR>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(init_expr) = &declarator.init else {
        return;
    };
    let unwrapped = unwrap_expr(init_expr);

    // Check hook calls: useState, useMemo, useCallback, useRef, useNavigate, useParams, useLocation
    if let Expression::CallExpression(call) = unwrapped
        && let Some((hook_name, is_react_ns)) = extract_hook_name(&call.callee)
    {
        match hook_name {
            "useState" => {
                if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                    let (state_var, setter_var) = extract_state_pair(arr);
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer = ExprLowerer::new(source_file, diagnostics)
                        .with_shader_imports(shader_imports);
                    let initial = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| expr_lowerer.lower_expr(e))
                        .unwrap_or(ExprIR::NullLit);
                    let value_type =
                        explicit_ty.unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                    type_env.insert(state_var.clone(), value_type.clone());
                    hooks.push(HookIR::UseState {
                        state_var,
                        setter_var,
                        value_type,
                        initial,
                    });
                    return;
                }
            }
            "useRef" => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer = ExprLowerer::new(source_file, diagnostics)
                        .with_shader_imports(shader_imports);
                    let initial = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| expr_lowerer.lower_expr(e))
                        .unwrap_or(ExprIR::NullLit);
                    let value_type =
                        explicit_ty.unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                    type_env.insert(var_name.clone(), value_type.clone());
                    hooks.push(HookIR::UseRef {
                        var_name,
                        value_type,
                        initial,
                    });
                    return;
                }
            }
            "useMemo" => {
                if let Some(var_name) = binding_ident_name(&declarator.id)
                    && let Some(cb) = call.arguments.first().and_then(|a| a.as_expression())
                    && let Expression::ArrowFunctionExpression(arrow) = unwrap_expr(cb)
                {
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer = ExprLowerer::new(source_file, diagnostics)
                        .with_shader_imports(shader_imports);
                    let body = if arrow.expression
                        && let Some(Statement::ExpressionStatement(s)) =
                            arrow.body.statements.first()
                    {
                        ArrowBody::Expr(Box::new(expr_lowerer.lower_expr(&s.expression)))
                    } else {
                        ArrowBody::Block(expr_lowerer.lower_stmts(&arrow.body.statements))
                    };
                    let deps = lower_deps_arg(call.arguments.get(1), &mut expr_lowerer)
                        .unwrap_or_default();
                    let value_type =
                        explicit_ty.unwrap_or_else(|| infer_arrow_return_type(&body, type_env));
                    type_env.insert(var_name.clone(), value_type.clone());
                    hooks.push(HookIR::UseMemo {
                        var_name,
                        value_type,
                        body,
                        deps,
                    });
                    return;
                }
            }
            "useCallback" => {
                if let Some(var_name) = binding_ident_name(&declarator.id)
                    && let Some(cb) = call.arguments.first().and_then(|a| a.as_expression())
                    && let Expression::ArrowFunctionExpression(arrow) = unwrap_expr(cb)
                {
                    let params = lower_formal_params(&arrow.params.items);
                    let mut expr_lowerer = ExprLowerer::new(source_file, diagnostics)
                        .with_shader_imports(shader_imports);
                    let body = expr_lowerer.lower_stmts(&arrow.body.statements);
                    let deps = lower_deps_arg(call.arguments.get(1), &mut expr_lowerer)
                        .unwrap_or_default();
                    hooks.push(HookIR::UseCallback {
                        var_name,
                        params,
                        body,
                        deps,
                    });
                    return;
                }
            }
            "useNavigate" if !is_react_ns => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    hooks.push(HookIR::UseNavigate { var_name });
                    return;
                }
            }
            "useParams" if !is_react_ns => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    hooks.push(HookIR::UseParams { var_name });
                    return;
                }
            }
            "useLocation" if !is_react_ns => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    hooks.push(HookIR::UseLocation { var_name });
                    return;
                }
            }
            _ => {}
        }
    }

    let Some(name) = binding_ident_name(&declarator.id) else {
        return;
    };

    // Component-scoped handler arrow or function expression.
    match unwrapped {
        Expression::ArrowFunctionExpression(arrow) => {
            let params = lower_formal_params(&arrow.params.items);
            let mut expr_lowerer =
                ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
            let body = expr_lowerer.lower_stmts(&arrow.body.statements);
            let is_async = arrow.r#async || stmts_contain_async(&body);
            handlers.push(HandlerIR {
                name,
                params,
                body,
                is_async,
            });
            return;
        }
        Expression::FunctionExpression(func) => {
            let params = lower_formal_params(&func.params.items);
            let mut expr_lowerer =
                ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
            let body = func
                .body
                .as_ref()
                .map(|b| expr_lowerer.lower_stmts(&b.statements))
                .unwrap_or_default();
            let is_async = func.r#async || stmts_contain_async(&body);
            handlers.push(HandlerIR {
                name,
                params,
                body,
                is_async,
            });
            return;
        }
        _ => {}
    }

    // Derived local binding (`const titleClass = ...`).
    let ty = binding_pattern_type(&declarator.id);
    let hint = ty.as_ref().and_then(named_element_hint);
    let mut expr_lowerer =
        ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
    let init = expr_lowerer.lower_expr_with_hint(init_expr, hint.as_deref());
    let inferred = ty
        .clone()
        .unwrap_or_else(|| infer_type_from_expr(&init, type_env));
    type_env.insert(name.clone(), inferred);
    locals.push(LocalBindingIR { name, ty, init });
}

fn try_lower_standalone_hook<'a>(
    expr: &Expression<'a>,
    source_file: &'a SourceFile<'a>,
    shader_imports: &HashMap<String, String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<HookIR> {
    let Expression::CallExpression(call) = unwrap_expr(expr) else {
        return None;
    };
    let (hook_name, is_react_ns) = extract_hook_name(&call.callee)?;

    match hook_name {
        "useEffect" => {
            let cb = call.arguments.first()?.as_expression()?;
            let mut expr_lowerer =
                ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
            let (body, is_async) = match unwrap_expr(cb) {
                Expression::ArrowFunctionExpression(arrow) => {
                    let stmts = expr_lowerer.lower_stmts(&arrow.body.statements);
                    let is_async = arrow.r#async || stmts_contain_async(&stmts);
                    (stmts, is_async)
                }
                Expression::FunctionExpression(func) => {
                    let stmts = func
                        .body
                        .as_ref()
                        .map(|b| expr_lowerer.lower_stmts(&b.statements))
                        .unwrap_or_default();
                    let is_async = func.r#async || stmts_contain_async(&stmts);
                    (stmts, is_async)
                }
                _ => return None,
            };
            let deps = lower_deps_arg(call.arguments.get(1), &mut expr_lowerer);

            Some(HookIR::UseEffect {
                body,
                deps,
                is_async,
            })
        }
        "useFrame" if !is_react_ns => {
            let cb = call.arguments.first()?.as_expression()?;
            let mut expr_lowerer =
                ExprLowerer::new(source_file, diagnostics).with_shader_imports(shader_imports);
            let (params, body) = match unwrap_expr(cb) {
                Expression::ArrowFunctionExpression(arrow) => {
                    let stmts = expr_lowerer.lower_stmts(&arrow.body.statements);
                    (&arrow.params.items, stmts)
                }
                Expression::FunctionExpression(func) => {
                    let stmts = func
                        .body
                        .as_ref()
                        .map(|b| expr_lowerer.lower_stmts(&b.statements))
                        .unwrap_or_default();
                    (&func.params.items, stmts)
                }
                _ => return None,
            };
            let elapsed_var = params
                .first()
                .and_then(|p| binding_ident_name(&p.pattern))
                .filter(|name| !name.starts_with('_'));
            let delta_var = params
                .get(1)
                .and_then(|p| binding_ident_name(&p.pattern))
                .unwrap_or_else(|| "delta".to_string());

            Some(HookIR::UseFrame {
                delta_var,
                elapsed_var,
                body,
            })
        }
        _ => None,
    }
}

fn extract_hook_name<'e, 'a>(expr: &'e Expression<'a>) -> Option<(&'e str, bool)> {
    match unwrap_expr(expr) {
        Expression::Identifier(id) => Some((id.name.as_str(), false)),
        Expression::StaticMemberExpression(member) => {
            if let Expression::Identifier(obj) = unwrap_expr(&member.object)
                && obj.name == "React"
            {
                Some((member.property.name.as_str(), true))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn infer_hook_state_type(initial: &ExprIR, type_env: &HashMap<String, TypeIR>) -> TypeIR {
    let inferred = infer_type_from_expr(initial, type_env);
    if inferred == TypeIR::Null {
        TypeIR::Option(Box::new(TypeIR::JsonValue))
    } else {
        inferred
    }
}

fn lower_deps_arg<'a>(
    arg: Option<&oxc_ast::ast::Argument<'a>>,
    lowerer: &mut ExprLowerer<'a, '_>,
) -> Option<Vec<ExprIR>> {
    let expr = arg?.as_expression()?;
    let Expression::ArrayExpression(arr) = unwrap_expr(expr) else {
        return None;
    };
    let deps = arr
        .elements
        .iter()
        .filter_map(|elem| elem.as_expression().map(|e| lowerer.lower_expr(e)))
        .collect();
    Some(deps)
}

fn extract_state_pair(arr: &ArrayPattern<'_>) -> (String, String) {
    let state_var = arr
        .elements
        .first()
        .and_then(|el| el.as_ref())
        .and_then(binding_ident_name)
        .unwrap_or_else(|| "state".to_string());
    let setter_var = arr
        .elements
        .get(1)
        .and_then(|el| el.as_ref())
        .and_then(binding_ident_name)
        .unwrap_or_else(|| format!("set_{state_var}"));
    (state_var, setter_var)
}

fn extract_props<'a>(
    params: &[FormalParameter<'a>],
    fc_props_ty: Option<&TypeIR>,
    fc_inline_fields: Option<Vec<FieldDef>>,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    shader_imports: &HashMap<String, String>,
    source_file: &'a SourceFile<'a>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<PropDef> {
    let Some(first) = params.first() else {
        return Vec::new();
    };

    let inline_fields = first
        .pattern
        .type_annotation
        .as_ref()
        .and_then(|ann| match &ann.type_annotation {
            TSType::TSTypeLiteral(lit) => Some(lower_signatures(&lit.members)),
            _ => None,
        })
        .or(fc_inline_fields);

    let param_ty = binding_pattern_type(&first.pattern).or_else(|| fc_props_ty.cloned());
    let resolved_fields: HashMap<String, FieldDef> = inline_fields
        .or_else(|| match param_ty.as_ref() {
            Some(TypeIR::Named(name)) => struct_types.get(name).cloned(),
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .map(|f| (f.name.clone(), f))
        .collect();

    match &first.pattern.kind {
        BindingPatternKind::ObjectPattern(obj) => {
            let mut props = Vec::new();
            for prop in &obj.properties {
                let Some(name) = property_key_name(&prop.key) else {
                    continue;
                };
                let (default_value, has_default) = match &prop.value.kind {
                    BindingPatternKind::AssignmentPattern(assign) => {
                        let mut lowerer = ExprLowerer::new(source_file, diagnostics)
                            .with_shader_imports(shader_imports);
                        (Some(lowerer.lower_expr(&assign.right)), true)
                    }
                    _ => (None, false),
                };

                let field = resolved_fields.get(&name);
                let ty = field.map(|f| f.ty.clone()).unwrap_or(TypeIR::Any);
                let optional = field.is_some_and(|f| f.optional) || has_default;
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));

                props.push(PropDef {
                    name,
                    rust_name,
                    ty,
                    optional,
                    default_value,
                });
            }
            props
        }
        BindingPatternKind::BindingIdentifier(_) => resolved_fields
            .into_values()
            .map(|f| PropDef {
                name: f.name,
                rust_name: f.rust_name,
                ty: f.ty,
                optional: f.optional,
                default_value: None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_react_fc_props(pattern: &BindingPattern<'_>) -> (Option<TypeIR>, Option<Vec<FieldDef>>) {
    let Some(ann) = pattern.type_annotation.as_ref() else {
        return (None, None);
    };
    let TSType::TSTypeReference(type_ref) = &ann.type_annotation else {
        return (None, None);
    };
    let name = crate::lower_types::ts_type_name(&type_ref.type_name);
    if !matches!(
        name.as_str(),
        "React.FC" | "FC" | "React.FunctionComponent" | "FunctionComponent"
    ) {
        return (None, None);
    }
    let Some(first_arg) = type_ref
        .type_parameters
        .as_ref()
        .and_then(|tp| tp.params.first())
    else {
        return (None, None);
    };
    match first_arg {
        TSType::TSTypeLiteral(lit) => (None, Some(lower_signatures(&lit.members))),
        other => (Some(lower_ts_type(other)), None),
    }
}

fn infer_arrow_return_type(body: &ArrowBody, type_env: &HashMap<String, TypeIR>) -> TypeIR {
    match body {
        ArrowBody::Expr(expr) => infer_type_from_expr(expr, type_env),
        ArrowBody::Block(stmts) => {
            for stmt in stmts.iter().rev() {
                if let rusty_ir::StmtIR::Return(Some(expr)) = stmt {
                    let ty = infer_type_from_expr(expr, type_env);
                    if ty != TypeIR::Any {
                        return ty;
                    }
                }
            }
            TypeIR::Any
        }
    }
}

fn named_element_hint(ty: &TypeIR) -> Option<String> {
    match ty {
        TypeIR::Named(name) => Some(name.clone()),
        TypeIR::Array(inner) => named_element_hint(inner),
        TypeIR::Option(inner) => named_element_hint(inner),
        _ => None,
    }
}

fn block_returns_jsx(stmts: &[Statement<'_>], is_expr_arrow: bool) -> bool {
    if is_expr_arrow {
        return stmts.first().is_some_and(|s| match s {
            Statement::ExpressionStatement(e) => expr_contains_jsx(&e.expression),
            _ => false,
        });
    }
    stmts.iter().any(|s| match s {
        Statement::ReturnStatement(r) => r.argument.as_ref().is_some_and(expr_contains_jsx),
        Statement::IfStatement(i) => {
            stmt_returns_jsx(&i.consequent) || i.alternate.as_ref().is_some_and(stmt_returns_jsx)
        }
        Statement::BlockStatement(b) => block_returns_jsx(&b.body, false),
        _ => false,
    })
}

fn stmt_returns_jsx(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ReturnStatement(r) => r.argument.as_ref().is_some_and(expr_contains_jsx),
        Statement::BlockStatement(b) => block_returns_jsx(&b.body, false),
        Statement::IfStatement(i) => {
            stmt_returns_jsx(&i.consequent) || i.alternate.as_ref().is_some_and(stmt_returns_jsx)
        }
        _ => false,
    }
}

fn is_pascal_case_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}
