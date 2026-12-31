use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use oxc_ast::ast::{
    ArrayPattern, BindingPattern, BindingPatternKind, Declaration, ExportDefaultDeclarationKind,
    Expression, FormalParameter, Function, ImportDeclarationSpecifier, ImportOrExportKind,
    ObjectPropertyKind, Program, Statement, TSType, TSTypeParameterDeclaration,
    VariableDeclarationKind, VariableDeclarator,
};
use oxc_span::Span;
use rusty_ir::{
    ArrowBody, AssetIR, BinaryOp, ClassDefIR, ClassFieldIR, ClassMethodIR, ComponentBodyItem,
    ComponentIR, ContextDefIR, Diagnostic, ExprIR, FieldDef, HandlerIR, HelperFnIR, HookIR,
    ImportSpecIR, LocalBindingIR, ModuleImportIR, ModuleReExportIR, ObjectFieldIR, PropDef,
    RouteIR, SourceSpan, SpreadItem, TypeDef, TypeIR, ViewNodeIR, sanitize_rust_ident,
    to_pascal_case, to_snake_case,
};
use rusty_style::CssStylesheet;

use crate::lower_expr::{ExprLowerer, stmts_contain_async, unwrap_expr};
use crate::lower_jsx::{JsxLowerer, expr_contains_jsx, find_rendered_root_component};
use crate::lower_types::{
    binding_ident_name, binding_pattern_type, collect_ts_type_params, erase_type_params,
    erase_type_params_in_expr, erase_type_params_in_hook, erase_type_params_in_param,
    erase_type_params_in_stmts, erase_type_params_in_view, infer_stmts_return_type,
    infer_type_from_expr, lower_enum, lower_interface_with_extends, lower_signatures,
    lower_ts_type, lower_type_alias, property_key_name, wrap_uninitialized_type,
};
use crate::parser::SourceFile;

const ASSET_EXTS: &[&str] = &[
    "png", "svg", "jpg", "jpeg", "webp", "gif", "ttf", "otf", "woff2",
];

/// Project-wide context passed across modules for shaders, CSS Modules, JSON, and asset imports.
pub struct ModuleImportContext<'a> {
    pub known_shaders: &'a HashMap<String, String>,
    pub known_css_modules: &'a HashMap<String, HashMap<String, String>>,
    pub project_dir: Option<&'a Path>,
    /// Shared tsrs project for checker-resolved types (None = legacy inference only).
    pub tsrs_project: Option<std::sync::Arc<rusty_tsrs::TsrsProject>>,
    /// Absolute source path of the file currently being lowered (for per-file tsrs context).
    pub tsrs_abs_file: Option<PathBuf>,
    pub assets: Vec<AssetIR>,
    seen_assets: HashMap<String, String>,
    used_asset_dests: HashSet<String>,
}

impl<'a> ModuleImportContext<'a> {
    pub fn new(
        known_shaders: &'a HashMap<String, String>,
        known_css_modules: &'a HashMap<String, HashMap<String, String>>,
        project_dir: Option<&'a Path>,
    ) -> Self {
        Self {
            known_shaders,
            known_css_modules,
            project_dir,
            tsrs_project: None,
            tsrs_abs_file: None,
            assets: Vec::new(),
            seen_assets: HashMap::new(),
            used_asset_dests: HashSet::new(),
        }
    }
}

#[derive(Default)]
struct FileImports {
    tsrs_expr: Option<crate::tsrs_expr::TsrsExprContext>,
    shader_imports: HashMap<String, String>,
    css_modules: HashMap<String, HashMap<String, String>>,
    asset_imports: HashMap<String, String>,
}

impl FileImports {
    fn apply_expr<'a, 'b>(&'b self, lowerer: ExprLowerer<'a, 'b>) -> ExprLowerer<'a, 'b> {
        lowerer
            .with_tsrs_expr(self.tsrs_expr.as_ref())
            .with_shader_imports(&self.shader_imports)
            .with_css_modules(&self.css_modules)
            .with_asset_imports(&self.asset_imports)
    }

    fn apply_jsx<'a, 'b>(&'b self, lowerer: JsxLowerer<'a, 'b>) -> JsxLowerer<'a, 'b> {
        lowerer
            .with_shader_imports(&self.shader_imports)
            .with_css_modules(&self.css_modules)
            .with_asset_imports(&self.asset_imports)
    }
}

/// Parsed result for a single TypeScript/JavaScript source module.
#[derive(Debug, Clone)]
pub struct ParsedModule {
    pub path: String,
    pub imports: Vec<ModuleImportIR>,
    pub re_exports: Vec<ModuleReExportIR>,
    pub default_export: Option<String>,
    pub named_exports: Vec<String>,
    pub types: Vec<TypeDef>,
    pub classes: Vec<ClassDefIR>,
    pub constants: Vec<LocalBindingIR>,
    pub helpers: Vec<HelperFnIR>,
    pub contexts: Vec<ContextDefIR>,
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
    let empty_css = HashMap::new();
    let mut import_ctx = ModuleImportContext::new(known_shaders, &empty_css, None);
    lower_program_with_context(
        program,
        source_file,
        stylesheet,
        known_types,
        &mut import_ctx,
    )
}

/// Lower a parsed Oxc `Program` with full project context (shaders, CSS Modules, JSON, assets).
pub fn lower_program_with_context<'a>(
    program: &Program<'a>,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    known_types: &HashMap<String, Vec<FieldDef>>,
    import_ctx: &mut ModuleImportContext<'_>,
) -> ParsedModule {
    let mut imports = Vec::new();
    let mut re_exports = Vec::new();
    let mut types = Vec::new();
    let mut classes = Vec::new();
    let mut local_structs = known_types.clone();
    let tsrs_expr = match (&import_ctx.tsrs_project, &import_ctx.tsrs_abs_file) {
        (Some(proj), Some(abs))
            if proj.is_file_in_project(abs)
                && std::env::var("RUSTY_TSRS").as_deref() == Ok("1") =>
        {
            let ctx = crate::tsrs_expr::TsrsExprContext::new(proj.clone(), abs.clone());
            ctx.collect_from_program(program);
            ctx.flush_pending();
            Some(ctx)
        }
        _ => None,
    };
    let mut file_imports = FileImports {
        tsrs_expr,
        ..FileImports::default()
    };
    let mut constants = Vec::new();
    let mut const_types: HashMap<String, TypeIR> = HashMap::new();
    let mut seen_json_constants: HashMap<String, String> = HashMap::new();
    let mut helpers = Vec::new();
    let mut contexts = Vec::new();
    let mut components = Vec::new();
    let mut routes = Vec::new();
    let mut diagnostics = Vec::new();
    let mut rendered_root = None;
    let mut default_export_name: Option<String> = None;
    let mut named_export_locals: HashSet<String> = HashSet::new();
    let mut named_exports: Vec<String> = Vec::new();
    let mut seen_named_exports: HashSet<String> = HashSet::new();

    let mut push_named_export = |name: String| {
        if seen_named_exports.insert(name.clone()) {
            named_exports.push(name);
        }
    };

    // Pass 1: collect type definitions and module imports (WGSL, CSS Modules, JSON, assets).
    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(import_decl) => {
                let decl_is_type = import_decl.import_kind == ImportOrExportKind::Type;
                let specifiers = import_decl
                    .specifiers
                    .as_ref()
                    .map(|specs| {
                        specs
                            .iter()
                            .map(|spec| match spec {
                                ImportDeclarationSpecifier::ImportSpecifier(s) => ImportSpecIR {
                                    imported: s.imported.name().to_string(),
                                    local: s.local.name.to_string(),
                                    is_type: decl_is_type
                                        || s.import_kind == ImportOrExportKind::Type,
                                },
                                ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                                    ImportSpecIR {
                                        imported: "default".to_string(),
                                        local: d.local.name.to_string(),
                                        is_type: decl_is_type,
                                    }
                                }
                                ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                                    ImportSpecIR {
                                        imported: "*".to_string(),
                                        local: ns.local.name.to_string(),
                                        is_type: decl_is_type,
                                    }
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                imports.push(ModuleImportIR {
                    source: import_decl.source.value.to_string(),
                    resolved_module: None,
                    specifiers,
                });
                collect_shader_import(
                    import_decl,
                    source_file.path,
                    import_ctx.known_shaders,
                    &mut file_imports.shader_imports,
                );
                collect_css_module_import(
                    import_decl,
                    source_file.path,
                    import_ctx.known_css_modules,
                    &mut file_imports.css_modules,
                );
                collect_json_import(
                    import_decl,
                    source_file,
                    import_ctx,
                    &mut seen_json_constants,
                    &mut constants,
                    &mut const_types,
                    &mut diagnostics,
                );
                collect_asset_import(
                    import_decl,
                    source_file.path,
                    import_ctx,
                    &mut file_imports.asset_imports,
                );
            }
            Statement::TSInterfaceDeclaration(decl) => {
                let td = lower_interface_with_extends(decl, false, &local_structs);
                record_struct_fields(&td, &mut local_structs);
                types.push(td);
            }
            Statement::TSTypeAliasDeclaration(decl) => {
                let td = lower_type_alias(decl, false);
                record_struct_fields(&td, &mut local_structs);
                types.push(td);
            }
            Statement::TSEnumDeclaration(decl) => {
                types.push(lower_enum(decl, false));
            }
            Statement::ExportNamedDeclaration(exp) => {
                if let Some(decl) = &exp.declaration {
                    match decl {
                        Declaration::TSInterfaceDeclaration(iface) => {
                            push_named_export(iface.id.name.to_string());
                            let td = lower_interface_with_extends(iface, true, &local_structs);
                            record_struct_fields(&td, &mut local_structs);
                            types.push(td);
                        }
                        Declaration::TSTypeAliasDeclaration(alias) => {
                            push_named_export(alias.id.name.to_string());
                            let td = lower_type_alias(alias, true);
                            record_struct_fields(&td, &mut local_structs);
                            types.push(td);
                        }
                        Declaration::TSEnumDeclaration(enum_decl) => {
                            push_named_export(enum_decl.id.name.to_string());
                            types.push(lower_enum(enum_decl, true));
                        }
                        Declaration::ClassDeclaration(cls) => {
                            if let Some(id) = &cls.id {
                                push_named_export(id.name.to_string());
                            }
                        }
                        Declaration::FunctionDeclaration(func) => {
                            if let Some(id) = &func.id {
                                push_named_export(id.name.to_string());
                            }
                        }
                        Declaration::VariableDeclaration(var_decl) => {
                            for declarator in &var_decl.declarations {
                                if let Some(name) = binding_ident_name(&declarator.id) {
                                    push_named_export(name);
                                }
                            }
                        }
                        _ => {}
                    }
                } else if let Some(source) = &exp.source {
                    re_exports.push(ModuleReExportIR {
                        source: source.value.to_string(),
                        resolved_module: None,
                        specifiers: exp
                            .specifiers
                            .iter()
                            .map(|spec| {
                                (
                                    spec.local.name().to_string(),
                                    spec.exported.name().to_string(),
                                )
                            })
                            .collect(),
                    });
                } else {
                    for spec in &exp.specifiers {
                        named_export_locals.insert(spec.local.name().to_string());
                        push_named_export(spec.exported.name().to_string());
                    }
                }
            }
            Statement::ExportAllDeclaration(exp_all) => {
                let specifiers = match &exp_all.exported {
                    Some(ns) => vec![("*".to_string(), ns.name().to_string())],
                    None => Vec::new(),
                };
                re_exports.push(ModuleReExportIR {
                    source: exp_all.source.value.to_string(),
                    resolved_module: None,
                    specifiers,
                });
            }
            Statement::ExpressionStatement(expr_stmt) if rendered_root.is_none() => {
                rendered_root = find_rendered_root_component(&expr_stmt.expression);
            }
            _ => {}
        }
    }

    // Track which native directives were claimed by a component.
    let mut claimed_directives: HashSet<usize> = HashSet::new();

    // Pass 2: collect module-level constants, contexts, helpers, custom hooks, and components.
    for stmt in &program.body {
        match stmt {
            Statement::ClassDeclaration(cls) => {
                if let Some(class_ir) = lower_class_decl(
                    cls,
                    false,
                    source_file,
                    &const_types,
                    &file_imports,
                    &mut diagnostics,
                ) {
                    classes.push(class_ir);
                }
            }
            Statement::FunctionDeclaration(func) => {
                if let Some(comp) = try_lower_function_component(
                    func,
                    false,
                    false,
                    source_file,
                    stylesheet,
                    &local_structs,
                    &const_types,
                    &file_imports,
                    &mut routes,
                    &mut diagnostics,
                    &mut claimed_directives,
                ) {
                    components.push(comp);
                } else if let Some(helper) = try_lower_helper_fn(
                    func,
                    source_file,
                    &const_types,
                    &file_imports,
                    &mut diagnostics,
                ) {
                    helpers.push(helper);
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
                        &file_imports,
                        &mut constants,
                        &mut helpers,
                        &mut contexts,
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
                        Declaration::ClassDeclaration(cls) => {
                            if let Some(class_ir) = lower_class_decl(
                                cls,
                                true,
                                source_file,
                                &const_types,
                                &file_imports,
                                &mut diagnostics,
                            ) {
                                classes.push(class_ir);
                            }
                        }
                        Declaration::FunctionDeclaration(func) => {
                            if let Some(comp) = try_lower_function_component(
                                func,
                                true,
                                false,
                                source_file,
                                stylesheet,
                                &local_structs,
                                &const_types,
                                &file_imports,
                                &mut routes,
                                &mut diagnostics,
                                &mut claimed_directives,
                            ) {
                                components.push(comp);
                            } else if let Some(helper) = try_lower_helper_fn(
                                func,
                                source_file,
                                &const_types,
                                &file_imports,
                                &mut diagnostics,
                            ) {
                                helpers.push(helper);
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
                                    &file_imports,
                                    &mut constants,
                                    &mut helpers,
                                    &mut contexts,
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
            Statement::ExportAllDeclaration(_) => {}
            Statement::ExportDefaultDeclaration(exp) => match &exp.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(cls) => {
                    if let Some(id) = &cls.id {
                        default_export_name = Some(id.name.to_string());
                    }
                    if let Some(class_ir) = lower_class_decl(
                        cls,
                        true,
                        source_file,
                        &const_types,
                        &file_imports,
                        &mut diagnostics,
                    ) {
                        classes.push(class_ir);
                    }
                }
                ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                    let fallback_name = default_component_name(source_file.path);
                    let comp_name = func
                        .id
                        .as_ref()
                        .map(|id| id.name.to_string())
                        .unwrap_or(fallback_name);
                    if let Some(body) = &func.body
                        && block_returns_jsx(&body.statements, false)
                    {
                        default_export_name = Some(comp_name.clone());
                        components.push(lower_component_parts(
                            comp_name,
                            func.span,
                            true,
                            true,
                            &func.params.items,
                            func.type_parameters.as_deref(),
                            None,
                            None,
                            &body.statements,
                            false,
                            source_file,
                            stylesheet,
                            &local_structs,
                            &const_types,
                            &file_imports,
                            &mut routes,
                            &mut diagnostics,
                            &mut claimed_directives,
                        ));
                    } else if let Some(helper) = try_lower_helper_fn(
                        func,
                        source_file,
                        &const_types,
                        &file_imports,
                        &mut diagnostics,
                    ) {
                        default_export_name = Some(helper.name.clone());
                        helpers.push(helper);
                    }
                }
                ExportDefaultDeclarationKind::TSInterfaceDeclaration(iface) => {
                    default_export_name = Some(iface.id.name.to_string());
                }
                other => {
                    if let Some(expr) = other.as_expression() {
                        let inner = unwrap_hoc_expr(expr);
                        match inner {
                            Expression::Identifier(id) => {
                                default_export_name = Some(id.name.to_string());
                            }
                            Expression::ArrowFunctionExpression(arrow)
                                if block_returns_jsx(&arrow.body.statements, arrow.expression) =>
                            {
                                let name = default_component_name(source_file.path);
                                default_export_name = Some(name.clone());
                                components.push(lower_component_parts(
                                    name,
                                    arrow.span,
                                    true,
                                    true,
                                    &arrow.params.items,
                                    arrow.type_parameters.as_deref(),
                                    None,
                                    None,
                                    &arrow.body.statements,
                                    arrow.expression,
                                    source_file,
                                    stylesheet,
                                    &local_structs,
                                    &const_types,
                                    &file_imports,
                                    &mut routes,
                                    &mut diagnostics,
                                    &mut claimed_directives,
                                ));
                            }
                            Expression::FunctionExpression(func) => {
                                if let Some(body) = &func.body
                                    && block_returns_jsx(&body.statements, false)
                                {
                                    let name = func
                                        .id
                                        .as_ref()
                                        .map(|id| id.name.to_string())
                                        .unwrap_or_else(|| {
                                            default_component_name(source_file.path)
                                        });
                                    default_export_name = Some(name.clone());
                                    components.push(lower_component_parts(
                                        name,
                                        func.span,
                                        true,
                                        true,
                                        &func.params.items,
                                        func.type_parameters.as_deref(),
                                        None,
                                        None,
                                        &body.statements,
                                        false,
                                        source_file,
                                        stylesheet,
                                        &local_structs,
                                        &const_types,
                                        &file_imports,
                                        &mut routes,
                                        &mut diagnostics,
                                        &mut claimed_directives,
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            },
            _ => {}
        }
    }

    for comp in &mut components {
        if default_export_name.as_deref() == Some(comp.name.as_str()) {
            comp.exported = true;
            comp.is_default_export = true;
        }
        if named_export_locals.contains(&comp.name) {
            comp.exported = true;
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
        imports,
        re_exports,
        default_export: default_export_name,
        named_exports,
        types,
        classes,
        constants,
        helpers,
        contexts,
        components,
        routes,
        rendered_root,
        diagnostics,
    }
}

fn lower_class_decl<'a>(
    cls: &oxc_ast::ast::Class<'a>,
    exported: bool,
    source_file: &'a SourceFile<'a>,
    const_types: &HashMap<String, TypeIR>,
    file_imports: &FileImports,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ClassDefIR> {
    let name = cls.id.as_ref()?.name.to_string();
    let cls_tp = collect_ts_type_params(cls.type_parameters.as_deref());
    let mut fields = Vec::new();
    let mut constructor_params = Vec::new();
    let mut constructor_body = Vec::new();
    let mut methods = Vec::new();

    let super_class = match cls.super_class.as_ref().map(unwrap_expr) {
        Some(Expression::Identifier(id)) => Some(id.name.to_string()),
        Some(Expression::StaticMemberExpression(m)) => Some(m.property.name.to_string()),
        Some(_) => {
            diagnostics.push(
                Diagnostic::warning(
                    "RUSTY_CLASS_EXTENDS",
                    format!(
                        "Class `{name}` uses a dynamic `extends` expression; superclass members are not lowered"
                    ),
                )
                .with_span(source_file.source_span(cls.span))
                .with_snippet(source_file.line_snippet(cls.span)),
            );
            None
        }
        None => None,
    };

    for elem in &cls.body.body {
        match elem {
            oxc_ast::ast::ClassElement::PropertyDefinition(prop) => {
                let Some(prop_name) = property_key_name(&prop.key) else {
                    continue;
                };
                // Arrow-function class field (`private pump = (): void => { ... }`) lowers as a method.
                if let Some(val) = &prop.value
                    && let Expression::ArrowFunctionExpression(arrow) = unwrap_expr(val)
                {
                    let mut tp = cls_tp.clone();
                    tp.extend(collect_ts_type_params(arrow.type_parameters.as_deref()));
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let (mut params, mut body) =
                        expr_lowerer.lower_formal_params_desugared(&arrow.params);
                    if !tp.is_empty() {
                        for p in &mut params {
                            p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                        }
                    }
                    let explicit_return_type = arrow
                        .return_type
                        .as_ref()
                        .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &tp));
                    if arrow.expression
                        && let Some(Statement::ExpressionStatement(s)) =
                            arrow.body.statements.first()
                    {
                        body.push(rusty_ir::StmtIR::Return(Some(
                            expr_lowerer.lower_expr(&s.expression),
                        )));
                    } else {
                        body.extend(expr_lowerer.lower_stmts(&arrow.body.statements));
                    }
                    if !tp.is_empty() {
                        for p in &mut params {
                            if let Some(default_val) = &mut p.default_value {
                                erase_type_params_in_expr(default_val, &tp);
                            }
                        }
                        erase_type_params_in_stmts(&mut body, &tp);
                    }
                    let return_type = explicit_return_type.or_else(|| {
                        let fn_env = build_fn_type_env(const_types, &params);
                        infer_stmts_return_type(&body, &fn_env)
                    });
                    let is_async = arrow.r#async || stmts_contain_async(&body);
                    methods.push(ClassMethodIR {
                        name: prop_name,
                        params,
                        return_type,
                        body,
                        is_async,
                    });
                    continue;
                }
                let mut expr_lowerer =
                    file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                let mut initial = prop.value.as_ref().map(|v| expr_lowerer.lower_expr(v));
                if !cls_tp.is_empty()
                    && let Some(init_expr) = &mut initial
                {
                    erase_type_params_in_expr(init_expr, &cls_tp);
                }
                let ty = prop
                    .type_annotation
                    .as_ref()
                    .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &cls_tp))
                    .or_else(|| {
                        initial
                            .as_ref()
                            .map(|e| infer_type_from_expr(e, &HashMap::new()))
                            .filter(|t| *t != TypeIR::Any)
                    })
                    .unwrap_or(TypeIR::Any);
                fields.push(ClassFieldIR {
                    rust_name: sanitize_rust_ident(&to_snake_case(&prop_name)),
                    name: prop_name,
                    ty,
                    initial,
                });
            }
            oxc_ast::ast::ClassElement::MethodDefinition(method) => {
                let Some(method_name) = property_key_name(&method.key) else {
                    continue;
                };
                let func = &method.value;
                let mut tp = cls_tp.clone();
                tp.extend(collect_ts_type_params(func.type_parameters.as_deref()));
                let mut expr_lowerer =
                    file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                let (mut params, mut body) =
                    expr_lowerer.lower_formal_params_desugared(&func.params);
                if !tp.is_empty() {
                    for p in &mut params {
                        p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                    }
                }
                if let Some(func_body) = &func.body {
                    body.extend(expr_lowerer.lower_stmts(&func_body.statements));
                }
                if !tp.is_empty() {
                    for p in &mut params {
                        if let Some(default_val) = &mut p.default_value {
                            erase_type_params_in_expr(default_val, &tp);
                        }
                    }
                    erase_type_params_in_stmts(&mut body, &tp);
                }
                if method.kind == oxc_ast::ast::MethodDefinitionKind::Constructor {
                    constructor_params = params;
                    constructor_body = body;
                } else {
                    let return_type = func
                        .return_type
                        .as_ref()
                        .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &tp))
                        .or_else(|| {
                            let fn_env = build_fn_type_env(const_types, &params);
                            infer_stmts_return_type(&body, &fn_env)
                        });
                    let is_async = func.r#async || stmts_contain_async(&body);
                    methods.push(ClassMethodIR {
                        name: method_name,
                        params,
                        return_type,
                        body,
                        is_async,
                    });
                }
            }
            _ => {}
        }
    }

    Some(ClassDefIR {
        name,
        exported,
        super_class,
        fields,
        constructor_params,
        constructor_body,
        methods,
    })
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

fn collect_css_module_import(
    import_decl: &oxc_ast::ast::ImportDeclaration<'_>,
    source_file_path: &str,
    known_css_modules: &HashMap<String, HashMap<String, String>>,
    css_modules: &mut HashMap<String, HashMap<String, String>>,
) {
    let raw = import_decl.source.value.as_str();
    let clean = raw.split(['?', '#']).next().unwrap_or(raw);
    if !clean.to_ascii_lowercase().ends_with(".module.css") {
        return;
    }
    let Some(specifiers) = &import_decl.specifiers else {
        return;
    };
    let Some(class_map) = resolve_known_import(source_file_path, clean, known_css_modules) else {
        return;
    };
    for spec in specifiers {
        match spec {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default_spec) => {
                css_modules.insert(default_spec.local.name.to_string(), class_map.clone());
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                css_modules.insert(ns.local.name.to_string(), class_map.clone());
            }
            ImportDeclarationSpecifier::ImportSpecifier(named)
                if named.imported.name() == "default" =>
            {
                css_modules.insert(named.local.name.to_string(), class_map.clone());
            }
            _ => {}
        }
    }
}

fn collect_json_import(
    import_decl: &oxc_ast::ast::ImportDeclaration<'_>,
    source_file: &SourceFile<'_>,
    import_ctx: &ModuleImportContext<'_>,
    seen_json_constants: &mut HashMap<String, String>,
    constants: &mut Vec<LocalBindingIR>,
    const_types: &mut HashMap<String, TypeIR>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let raw = import_decl.source.value.as_str();
    let clean = raw.split(['?', '#']).next().unwrap_or(raw);
    if !clean.to_ascii_lowercase().ends_with(".json") {
        return;
    }
    let Some(specifiers) = &import_decl.specifiers else {
        return;
    };
    let Some(project_dir) = import_ctx.project_dir else {
        return;
    };
    let Some(resolved) = resolve_project_file(project_dir, source_file.path, clean) else {
        diagnostics.push(
            Diagnostic::warning(
                "RUSTY_JSON_IMPORT",
                format!("Could not locate imported JSON file `{clean}`"),
            )
            .with_span(source_file.source_span(import_decl.span)),
        );
        return;
    };
    let text = match fs::read_to_string(&resolved) {
        Ok(t) => t,
        Err(err) => {
            diagnostics.push(
                Diagnostic::warning(
                    "RUSTY_JSON_IMPORT",
                    format!("Failed to read JSON file `{clean}`: {err}"),
                )
                .with_span(source_file.source_span(import_decl.span)),
            );
            return;
        }
    };
    let json_val: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(err) => {
            diagnostics.push(
                Diagnostic::warning(
                    "RUSTY_JSON_IMPORT",
                    format!("Failed to parse JSON file `{clean}`: {err}"),
                )
                .with_span(source_file.source_span(import_decl.span)),
            );
            return;
        }
    };
    let init = json_value_to_expr(&json_val);
    let resolved_str = resolved.to_string_lossy().to_string();
    for spec in specifiers {
        let local_name = match spec {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default_spec) => {
                Some(default_spec.local.name.to_string())
            }
            ImportDeclarationSpecifier::ImportSpecifier(named)
                if named.imported.name() == "default" =>
            {
                Some(named.local.name.to_string())
            }
            _ => None,
        };
        let Some(name) = local_name else {
            continue;
        };
        const_types.insert(name.clone(), TypeIR::JsonValue);
        if seen_json_constants.get(&name) == Some(&resolved_str) {
            continue;
        }
        seen_json_constants.insert(name.clone(), resolved_str.clone());
        constants.push(LocalBindingIR {
            name,
            ty: Some(TypeIR::JsonValue),
            init: init.clone(),
        });
    }
}

fn json_value_to_expr(val: &serde_json::Value) -> ExprIR {
    match val {
        serde_json::Value::Null => ExprIR::NullLit,
        serde_json::Value::Bool(b) => ExprIR::BoolLit(*b),
        serde_json::Value::Number(n) => ExprIR::NumberLit(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => ExprIR::StringLit(s.clone()),
        serde_json::Value::Array(items) => ExprIR::ArrayLit(
            items
                .iter()
                .map(|v| SpreadItem::Item(json_value_to_expr(v)))
                .collect(),
        ),
        serde_json::Value::Object(map) => ExprIR::ObjectLit {
            type_hint: None,
            spread: None,
            extra_spreads: vec![],
            fields: map
                .iter()
                .map(|(k, v)| ObjectFieldIR {
                    key: k.clone(),
                    value: json_value_to_expr(v),
                })
                .collect(),
            computed_fields: vec![],
        },
    }
}

fn collect_asset_import(
    import_decl: &oxc_ast::ast::ImportDeclaration<'_>,
    source_file_path: &str,
    import_ctx: &mut ModuleImportContext<'_>,
    asset_imports: &mut HashMap<String, String>,
) {
    let raw = import_decl.source.value.as_str();
    let clean = raw.split(['?', '#']).next().unwrap_or(raw);
    let Some(ext) = Path::new(clean)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
    else {
        return;
    };
    if !ASSET_EXTS.contains(&ext.as_str()) {
        return;
    }
    let Some(specifiers) = &import_decl.specifiers else {
        return;
    };
    let Some(project_dir) = import_ctx.project_dir else {
        return;
    };
    let Some(resolved) = resolve_project_file(project_dir, source_file_path, clean) else {
        return;
    };
    let source_path = resolved.to_string_lossy().to_string();
    let relative_dest = if let Some(existing) = import_ctx.seen_assets.get(&source_path) {
        existing.clone()
    } else {
        let filename = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset");
        let base_dest = format!("assets/{filename}");
        let dest = if import_ctx.used_asset_dests.insert(base_dest.clone()) {
            base_dest
        } else {
            let stem = Path::new(filename)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("asset");
            let mut idx = 2usize;
            loop {
                let candidate = format!("assets/{stem}_{idx}.{ext}");
                if import_ctx.used_asset_dests.insert(candidate.clone()) {
                    break candidate;
                }
                idx += 1;
            }
        };
        import_ctx
            .seen_assets
            .insert(source_path.clone(), dest.clone());
        import_ctx.assets.push(AssetIR {
            import_path: raw.to_string(),
            relative_dest: dest.clone(),
            source_path,
        });
        dest
    };

    for spec in specifiers {
        match spec {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(default_spec) => {
                asset_imports.insert(default_spec.local.name.to_string(), relative_dest.clone());
            }
            ImportDeclarationSpecifier::ImportSpecifier(named)
                if named.imported.name() == "default" =>
            {
                asset_imports.insert(named.local.name.to_string(), relative_dest.clone());
            }
            _ => {}
        }
    }
}

fn resolve_known_import<'m, V>(
    source_file_path: &str,
    clean_specifier: &str,
    known: &'m HashMap<String, V>,
) -> Option<&'m V> {
    if let Some(rest) = clean_specifier
        .strip_prefix("@/")
        .or_else(|| clean_specifier.strip_prefix("~/"))
    {
        let candidate = normalize_posix_path(&format!("src/{rest}"));
        if let Some(val) = known.get(&candidate) {
            return Some(val);
        }
        let stripped = normalize_posix_path(rest);
        known.get(&stripped)
    } else if clean_specifier.starts_with('/') {
        let stripped = normalize_posix_path(clean_specifier.trim_start_matches('/'));
        if let Some(val) = known.get(&stripped) {
            return Some(val);
        }
        let in_src = normalize_posix_path(&format!("src/{stripped}"));
        known.get(&in_src)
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
        known.get(&normalized)
    }
}

fn resolve_project_file(
    project_dir: &Path,
    source_file_path: &str,
    clean_specifier: &str,
) -> Option<PathBuf> {
    let candidates = if let Some(rest) = clean_specifier
        .strip_prefix("@/")
        .or_else(|| clean_specifier.strip_prefix("~/"))
    {
        vec![
            project_dir.join(normalize_posix_path(&format!("src/{rest}"))),
            project_dir.join(normalize_posix_path(rest)),
            project_dir.join(normalize_posix_path(&format!("frontend/src/{rest}"))),
            project_dir.join(normalize_posix_path(&format!("frontend/{rest}"))),
        ]
    } else if clean_specifier.starts_with('/') {
        let stripped = normalize_posix_path(clean_specifier.trim_start_matches('/'));
        vec![
            project_dir.join(&stripped),
            project_dir.join(normalize_posix_path(&format!("src/{stripped}"))),
            project_dir.join(normalize_posix_path(&format!("frontend/src/{stripped}"))),
            project_dir.join(normalize_posix_path(&format!("frontend/{stripped}"))),
        ]
    } else {
        let base_dir = project_dir
            .join(source_file_path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| project_dir.to_path_buf());
        vec![base_dir.join(clean_specifier)]
    };

    for cand in candidates {
        if cand.is_file() {
            return Some(fs::canonicalize(&cand).unwrap_or(cand));
        }
    }
    None
}

fn resolve_shader_import(
    source_file_path: &str,
    clean_specifier: &str,
    known_shaders: &HashMap<String, String>,
) -> String {
    if let Some(const_name) = resolve_known_import(source_file_path, clean_specifier, known_shaders)
    {
        return const_name.clone();
    }

    let stem = Path::new(clean_specifier)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("shader");
    crate::shader_const_name(stem)
}

pub(crate) fn normalize_posix_path(path: &str) -> String {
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
    file_imports: &FileImports,
    constants: &mut Vec<LocalBindingIR>,
    helpers: &mut Vec<HelperFnIR>,
    contexts: &mut Vec<ContextDefIR>,
    components: &mut Vec<ComponentIR>,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
    claimed_directives: &mut HashSet<usize>,
) {
    let Some(name) = binding_ident_name(&declarator.id) else {
        return;
    };
    let Some(init_expr) = &declarator.init else {
        let explicit_ty = binding_pattern_type(&declarator.id);
        let ty = wrap_uninitialized_type(explicit_ty);
        const_types.insert(name.clone(), ty.clone());
        constants.push(LocalBindingIR {
            name,
            ty: Some(ty),
            init: ExprIR::NullLit,
        });
        return;
    };

    let unwrapped = unwrap_expr(init_expr);

    // Module-level createContext / React.createContext.
    if let Expression::CallExpression(call) = unwrapped
        && let Some((callee_name, _)) = extract_hook_name(&call.callee)
        && callee_name == "createContext"
    {
        let explicit_ty = call
            .type_parameters
            .as_ref()
            .and_then(|tp| tp.params.first())
            .map(lower_ts_type);
        let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
        let default_value = call
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .map(|e| expr_lowerer.lower_expr(e))
            .unwrap_or(ExprIR::NullLit);
        let value_type =
            explicit_ty.unwrap_or_else(|| infer_hook_state_type(&default_value, const_types));
        contexts.push(ContextDefIR {
            name,
            value_type,
            default_value,
        });
        return;
    }

    let hoc_unwrapped = unwrap_hoc_expr(init_expr);
    let was_hoc = !std::ptr::eq(hoc_unwrapped, unwrapped);

    if is_pascal_case_name(&name) {
        match hoc_unwrapped {
            Expression::ArrowFunctionExpression(arrow) => {
                if block_returns_jsx(&arrow.body.statements, arrow.expression) {
                    let (fc_props_ty, fc_inline_fields) = extract_react_fc_props(&declarator.id);
                    let comp = lower_component_parts(
                        name,
                        declarator.span,
                        exported,
                        false,
                        &arrow.params.items,
                        arrow.type_parameters.as_deref(),
                        fc_props_ty,
                        fc_inline_fields,
                        &arrow.body.statements,
                        arrow.expression,
                        source_file,
                        stylesheet,
                        struct_types,
                        const_types,
                        file_imports,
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
                        func.type_parameters.as_deref(),
                        fc_props_ty,
                        fc_inline_fields,
                        &body.statements,
                        false,
                        source_file,
                        stylesheet,
                        struct_types,
                        const_types,
                        file_imports,
                        routes,
                        diagnostics,
                        claimed_directives,
                    );
                    components.push(comp);
                    return;
                }
            }
            Expression::Identifier(_) if was_hoc => {
                // Wrapper like `const MemoCard = React.memo(Card);` — keep underlying Card.
                return;
            }
            _ => {}
        }
    }

    // Lower non-component arrow/function expressions as module-level helpers or custom hooks.
    match unwrapped {
        Expression::ArrowFunctionExpression(arrow) => {
            let tp = collect_ts_type_params(arrow.type_parameters.as_deref());
            let explicit_return_type = arrow
                .return_type
                .as_ref()
                .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &tp));
            let takes_cx = is_custom_hook_name(&name);
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
            let (mut params, param_desugars) =
                expr_lowerer.lower_formal_params_desugared(&arrow.params);
            if !tp.is_empty() {
                for p in &mut params {
                    p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                }
            }
            let mut body = if takes_cx {
                lower_custom_hook_stmts(
                    &arrow.body.statements,
                    arrow.expression,
                    &params,
                    param_desugars,
                    source_file,
                    file_imports,
                    diagnostics,
                )
            } else if arrow.expression
                && let Some(Statement::ExpressionStatement(s)) = arrow.body.statements.first()
            {
                let mut stmts = param_desugars;
                stmts.push(rusty_ir::StmtIR::Return(Some(
                    expr_lowerer.lower_expr(&s.expression),
                )));
                stmts
            } else {
                let mut stmts = param_desugars;
                stmts.extend(expr_lowerer.lower_stmts(&arrow.body.statements));
                stmts
            };
            if !tp.is_empty() {
                for p in &mut params {
                    if let Some(default_val) = &mut p.default_value {
                        erase_type_params_in_expr(default_val, &tp);
                    }
                }
                erase_type_params_in_stmts(&mut body, &tp);
            }
            let return_type = explicit_return_type.or_else(|| {
                let fn_env = build_fn_type_env(const_types, &params);
                infer_stmts_return_type(&body, &fn_env)
            });
            let is_async = arrow.r#async || stmts_contain_async(&body);
            helpers.push(HelperFnIR {
                name,
                params,
                return_type,
                body,
                is_async,
                takes_cx,
            });
            return;
        }
        Expression::FunctionExpression(func) => {
            if let Some(func_body) = &func.body {
                let tp = collect_ts_type_params(func.type_parameters.as_deref());
                let explicit_return_type = func
                    .return_type
                    .as_ref()
                    .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &tp));
                let takes_cx = is_custom_hook_name(&name);
                let mut expr_lowerer =
                    file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                let (mut params, param_desugars) =
                    expr_lowerer.lower_formal_params_desugared(&func.params);
                if !tp.is_empty() {
                    for p in &mut params {
                        p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                    }
                }
                let mut body = if takes_cx {
                    lower_custom_hook_stmts(
                        &func_body.statements,
                        false,
                        &params,
                        param_desugars,
                        source_file,
                        file_imports,
                        diagnostics,
                    )
                } else {
                    let mut stmts = param_desugars;
                    stmts.extend(expr_lowerer.lower_stmts(&func_body.statements));
                    stmts
                };
                if !tp.is_empty() {
                    for p in &mut params {
                        if let Some(default_val) = &mut p.default_value {
                            erase_type_params_in_expr(default_val, &tp);
                        }
                    }
                    erase_type_params_in_stmts(&mut body, &tp);
                }
                let return_type = explicit_return_type.or_else(|| {
                    let fn_env = build_fn_type_env(const_types, &params);
                    infer_stmts_return_type(&body, &fn_env)
                });
                let is_async = func.r#async || stmts_contain_async(&body);
                helpers.push(HelperFnIR {
                    name,
                    params,
                    return_type,
                    body,
                    is_async,
                    takes_cx,
                });
                return;
            }
        }
        _ => {}
    }

    // Otherwise lower as a module-level constant.
    let ty = binding_pattern_type(&declarator.id);
    let hint = ty.as_ref().and_then(named_element_hint);
    let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
    let init = expr_lowerer.lower_expr_with_hint(init_expr, hint.as_deref());
    let resolved_ty = ty
        .clone()
        .unwrap_or_else(|| infer_type_from_expr(&init, const_types));
    const_types.insert(name.clone(), resolved_ty);
    constants.push(LocalBindingIR { name, ty, init });
}

fn try_lower_helper_fn<'a>(
    func: &Function<'a>,
    source_file: &'a SourceFile<'a>,
    const_types: &HashMap<String, TypeIR>,
    file_imports: &FileImports,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<HelperFnIR> {
    let name = func.id.as_ref()?.name.to_string();
    let func_body = func.body.as_ref()?;
    let tp = collect_ts_type_params(func.type_parameters.as_deref());
    let explicit_return_type = func
        .return_type
        .as_ref()
        .map(|ann| erase_type_params(lower_ts_type(&ann.type_annotation), &tp));
    let takes_cx = is_custom_hook_name(&name);
    let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
    let (mut params, param_desugars) = expr_lowerer.lower_formal_params_desugared(&func.params);
    if !tp.is_empty() {
        for p in &mut params {
            p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
        }
    }
    let mut body = if takes_cx {
        lower_custom_hook_stmts(
            &func_body.statements,
            false,
            &params,
            param_desugars,
            source_file,
            file_imports,
            diagnostics,
        )
    } else {
        let mut stmts = param_desugars;
        stmts.extend(expr_lowerer.lower_stmts(&func_body.statements));
        stmts
    };
    if !tp.is_empty() {
        for p in &mut params {
            if let Some(default_val) = &mut p.default_value {
                erase_type_params_in_expr(default_val, &tp);
            }
        }
        erase_type_params_in_stmts(&mut body, &tp);
    }
    let return_type = explicit_return_type.or_else(|| {
        let fn_env = build_fn_type_env(const_types, &params);
        infer_stmts_return_type(&body, &fn_env)
    });
    let is_async = func.r#async || stmts_contain_async(&body);
    Some(HelperFnIR {
        name,
        params,
        return_type,
        body,
        is_async,
        takes_cx,
    })
}

fn is_custom_hook_name(name: &str) -> bool {
    name.strip_prefix("use")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_ascii_uppercase())
}

fn lower_custom_hook_stmts<'a>(
    stmts: &[Statement<'a>],
    is_expr_arrow: bool,
    params: &[rusty_ir::ParamIR],
    param_desugars: Vec<rusty_ir::StmtIR>,
    source_file: &'a SourceFile<'a>,
    file_imports: &FileImports,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<rusty_ir::StmtIR> {
    let mut type_env = HashMap::new();
    for p in params {
        if let Some(ty) = &p.ty {
            type_env.insert(p.name.clone(), ty.clone());
        }
    }
    for stmt in &param_desugars {
        if let rusty_ir::StmtIR::Let { name, ty, init, .. } = stmt {
            let inferred = ty
                .clone()
                .unwrap_or_else(|| infer_type_from_expr(init, &type_env));
            type_env.insert(name.clone(), inferred);
        }
    }

    if is_expr_arrow && let Some(Statement::ExpressionStatement(s)) = stmts.first() {
        let mut hook_counter = 0usize;
        let mut out = param_desugars;
        if try_lower_custom_hook_return(
            &s.expression,
            source_file,
            file_imports,
            &mut type_env,
            &mut hook_counter,
            &mut out,
            diagnostics,
        ) {
            return out;
        }
        let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
        out.push(rusty_ir::StmtIR::Return(Some(
            expr_lowerer.lower_expr(&s.expression),
        )));
        return out;
    }

    let mut out = param_desugars;
    let mut hook_counter = 0usize;
    for stmt in stmts {
        match stmt {
            Statement::VariableDeclaration(decl) => {
                let mutable = matches!(
                    decl.kind,
                    VariableDeclarationKind::Let | VariableDeclarationKind::Var
                );
                for declarator in &decl.declarations {
                    if !try_lower_custom_hook_var(
                        declarator,
                        source_file,
                        file_imports,
                        &mut type_env,
                        &mut hook_counter,
                        &mut out,
                        diagnostics,
                    ) {
                        let prev_len = out.len();
                        let mut expr_lowerer =
                            file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                        expr_lowerer.lower_var_declarator(
                            &declarator.id,
                            declarator.init.as_ref(),
                            mutable,
                            &mut out,
                        );
                        for emitted in &out[prev_len..] {
                            if let rusty_ir::StmtIR::Let { name, ty, init, .. } = emitted {
                                let inferred = ty
                                    .clone()
                                    .unwrap_or_else(|| infer_type_from_expr(init, &type_env));
                                type_env.insert(name.clone(), inferred);
                            }
                        }
                    }
                }
            }
            Statement::ExpressionStatement(expr_stmt) => {
                if let Some(
                    HookIR::UseEffect {
                        body,
                        deps,
                        is_async,
                    }
                    | HookIR::UseLayoutEffect {
                        body,
                        deps,
                        is_async,
                    },
                ) = try_lower_standalone_hook(
                    &expr_stmt.expression,
                    source_file,
                    file_imports,
                    diagnostics,
                ) {
                    let is_layout = matches!(
                        unwrap_expr(&expr_stmt.expression),
                        Expression::CallExpression(c)
                            if matches!(extract_hook_name(&c.callee), Some(("useLayoutEffect", _)))
                    );
                    let callee_name = if is_layout {
                        "__rusty_hook_use_layout_effect"
                    } else {
                        "__rusty_hook_use_effect"
                    };
                    let mut args = vec![ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Block(body),
                        is_async,
                    }];
                    if let Some(d) = deps {
                        args.push(ExprIR::ArrayLit(
                            d.into_iter().map(SpreadItem::Item).collect(),
                        ));
                    }
                    out.push(rusty_ir::StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident(callee_name.to_string())),
                        args,
                    }));
                } else {
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    out.extend(expr_lowerer.lower_stmts(std::slice::from_ref(stmt)));
                }
            }
            Statement::ReturnStatement(ret) => {
                if let Some(arg) = &ret.argument
                    && try_lower_custom_hook_return(
                        arg,
                        source_file,
                        file_imports,
                        &mut type_env,
                        &mut hook_counter,
                        &mut out,
                        diagnostics,
                    )
                {
                    continue;
                }
                let mut expr_lowerer =
                    file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                out.extend(expr_lowerer.lower_stmts(std::slice::from_ref(stmt)));
            }
            _ => {
                let mut expr_lowerer =
                    file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                out.extend(expr_lowerer.lower_stmts(std::slice::from_ref(stmt)));
            }
        }
    }
    out
}

fn try_lower_custom_hook_return<'a>(
    expr: &Expression<'a>,
    source_file: &'a SourceFile<'a>,
    file_imports: &FileImports,
    type_env: &mut HashMap<String, TypeIR>,
    hook_counter: &mut usize,
    out: &mut Vec<rusty_ir::StmtIR>,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    let Expression::CallExpression(call) = unwrap_expr(expr) else {
        return false;
    };
    let Some((hook_name, _)) = extract_hook_name(&call.callee) else {
        return false;
    };
    let Some(cb) = call.arguments.first().and_then(|a| a.as_expression()) else {
        return false;
    };
    let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
    match hook_name {
        "useMemo" => {
            let explicit_ty = call
                .type_parameters
                .as_ref()
                .and_then(|tp| tp.params.first())
                .map(lower_ts_type);
            let arrow_ir = expr_lowerer.lower_expr(cb);
            let deps = lower_deps_arg(call.arguments.get(1), &mut expr_lowerer).unwrap_or_default();
            let value_type = explicit_ty.unwrap_or_else(|| match &arrow_ir {
                ExprIR::ArrowFn { body, .. } => infer_arrow_return_type(body, type_env),
                _ => TypeIR::Any,
            });
            let tmp = format!("__rusty_hook_{}", *hook_counter);
            *hook_counter += 1;
            type_env.insert(tmp.clone(), value_type.clone());
            out.push(rusty_ir::StmtIR::Let {
                name: tmp.clone(),
                ty: Some(value_type),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("__rusty_hook_use_memo".to_string())),
                    args: vec![
                        arrow_ir,
                        ExprIR::ArrayLit(deps.into_iter().map(SpreadItem::Item).collect()),
                    ],
                },
                mutable: false,
            });
            out.push(rusty_ir::StmtIR::Return(Some(ExprIR::Ident(tmp))));
            true
        }
        "useCallback" => {
            let arrow_ir = expr_lowerer.lower_expr(cb);
            let deps = lower_deps_arg(call.arguments.get(1), &mut expr_lowerer).unwrap_or_default();
            let tmp = format!("__rusty_hook_{}", *hook_counter);
            *hook_counter += 1;
            out.push(rusty_ir::StmtIR::Let {
                name: tmp.clone(),
                ty: None,
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("__rusty_hook_use_callback".to_string())),
                    args: vec![
                        arrow_ir,
                        ExprIR::ArrayLit(deps.into_iter().map(SpreadItem::Item).collect()),
                    ],
                },
                mutable: false,
            });
            out.push(rusty_ir::StmtIR::Return(Some(ExprIR::Ident(tmp))));
            true
        }
        _ => false,
    }
}

fn try_lower_custom_hook_var<'a>(
    declarator: &VariableDeclarator<'a>,
    source_file: &'a SourceFile<'a>,
    file_imports: &FileImports,
    type_env: &mut HashMap<String, TypeIR>,
    hook_counter: &mut usize,
    out: &mut Vec<rusty_ir::StmtIR>,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    let Some(init_expr) = &declarator.init else {
        return false;
    };
    let Expression::CallExpression(call) = unwrap_expr(init_expr) else {
        return false;
    };
    let Some((hook_name, is_react_ns)) = extract_hook_name(&call.callee) else {
        return false;
    };
    let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
    let next_tmp = |counter: &mut usize| {
        let name = format!("__rusty_hook_{}", *counter);
        *counter += 1;
        name
    };

    match hook_name {
        "useState" => {
            if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                let (state_var, setter_var) = extract_state_pair(arr);
                let explicit_ty = call
                    .type_parameters
                    .as_ref()
                    .and_then(|tp| tp.params.first())
                    .map(lower_ts_type);
                let initial = call
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .map(|e| unwrap_lazy_initializer(e, &mut expr_lowerer))
                    .unwrap_or(ExprIR::NullLit);
                let value_type =
                    explicit_ty.unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                type_env.insert(state_var.clone(), value_type.clone());
                let tmp = next_tmp(hook_counter);
                out.push(rusty_ir::StmtIR::Let {
                    name: tmp.clone(),
                    ty: Some(value_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_state".to_string())),
                        args: vec![initial],
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: state_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp.clone())),
                        property: "0".to_string(),
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: setter_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp)),
                        property: "1".to_string(),
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useTransition" => {
            if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                let is_pending_var = arr
                    .elements
                    .first()
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name)
                    .unwrap_or_else(|| "isPending".to_string());
                let start_var = arr
                    .elements
                    .get(1)
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name)
                    .unwrap_or_else(|| "startTransition".to_string());
                type_env.insert(is_pending_var.clone(), TypeIR::Bool);
                let tmp = next_tmp(hook_counter);
                out.push(rusty_ir::StmtIR::Let {
                    name: tmp.clone(),
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_transition".to_string())),
                        args: vec![],
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: is_pending_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp.clone())),
                        property: "0".to_string(),
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: start_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp)),
                        property: "1".to_string(),
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useReducer" => {
            if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                let state_var = arr
                    .elements
                    .first()
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name)
                    .unwrap_or_else(|| "state".to_string());
                let dispatch_var = arr
                    .elements
                    .get(1)
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name)
                    .unwrap_or_else(|| "dispatch".to_string());
                let reducer = call
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .map(|e| expr_lowerer.lower_expr(e))
                    .unwrap_or(ExprIR::NullLit);
                let init_arg = call
                    .arguments
                    .get(1)
                    .and_then(|a| a.as_expression())
                    .map(|e| expr_lowerer.lower_expr(e))
                    .unwrap_or(ExprIR::NullLit);
                let initial =
                    if let Some(init_fn) = call.arguments.get(2).and_then(|a| a.as_expression()) {
                        ExprIR::Call {
                            callee: Box::new(expr_lowerer.lower_expr(init_fn)),
                            args: vec![init_arg],
                        }
                    } else {
                        init_arg
                    };
                let state_type = call
                    .type_parameters
                    .as_ref()
                    .and_then(|tp| tp.params.first())
                    .map(lower_ts_type)
                    .unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                type_env.insert(state_var.clone(), state_type.clone());
                let tmp = next_tmp(hook_counter);
                out.push(rusty_ir::StmtIR::Let {
                    name: tmp.clone(),
                    ty: Some(state_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_reducer".to_string())),
                        args: vec![reducer, initial],
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: state_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp.clone())),
                        property: "0".to_string(),
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: dispatch_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp)),
                        property: "1".to_string(),
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useDeferredValue" => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                let explicit_ty = call
                    .type_parameters
                    .as_ref()
                    .and_then(|tp| tp.params.first())
                    .map(lower_ts_type);
                let value = call
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .map(|e| expr_lowerer.lower_expr(e))
                    .unwrap_or(ExprIR::NullLit);
                let value_type =
                    explicit_ty.unwrap_or_else(|| infer_hook_state_type(&value, type_env));
                type_env.insert(var_name.clone(), value_type.clone());
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: Some(value_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident(
                            "__rusty_hook_use_deferred_value".to_string(),
                        )),
                        args: vec![value],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useRef" => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                let explicit_ty = call
                    .type_parameters
                    .as_ref()
                    .and_then(|tp| tp.params.first())
                    .map(lower_ts_type);
                let initial = call
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .map(|e| expr_lowerer.lower_expr(e))
                    .unwrap_or(ExprIR::NullLit);
                let value_type =
                    explicit_ty.unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                type_env.insert(var_name.clone(), value_type.clone());
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: Some(value_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_ref".to_string())),
                        args: vec![initial],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useMemo" => {
            if let Some(var_name) = binding_ident_name(&declarator.id)
                && let Some(cb) = call.arguments.first().and_then(|a| a.as_expression())
            {
                let explicit_ty = call
                    .type_parameters
                    .as_ref()
                    .and_then(|tp| tp.params.first())
                    .map(lower_ts_type);
                let arrow_ir = expr_lowerer.lower_expr(cb);
                let deps =
                    lower_deps_arg(call.arguments.get(1), &mut expr_lowerer).unwrap_or_default();
                let value_type = explicit_ty.unwrap_or_else(|| match &arrow_ir {
                    ExprIR::ArrowFn { body, .. } => infer_arrow_return_type(body, type_env),
                    _ => TypeIR::Any,
                });
                type_env.insert(var_name.clone(), value_type.clone());
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: Some(value_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_memo".to_string())),
                        args: vec![
                            arrow_ir,
                            ExprIR::ArrayLit(deps.into_iter().map(SpreadItem::Item).collect()),
                        ],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useCallback" => {
            if let Some(var_name) = binding_ident_name(&declarator.id)
                && let Some(cb) = call.arguments.first().and_then(|a| a.as_expression())
            {
                let arrow_ir = expr_lowerer.lower_expr(cb);
                let deps =
                    lower_deps_arg(call.arguments.get(1), &mut expr_lowerer).unwrap_or_default();
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_callback".to_string())),
                        args: vec![
                            arrow_ir,
                            ExprIR::ArrayLit(deps.into_iter().map(SpreadItem::Item).collect()),
                        ],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useContext" => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                let context_name = call
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .and_then(|e| match unwrap_expr(e) {
                        Expression::Identifier(id) => Some(id.name.to_string()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "Context".to_string());
                let value_type = binding_pattern_type(&declarator.id)
                    .or_else(|| {
                        call.type_parameters
                            .as_ref()
                            .and_then(|tp| tp.params.first())
                            .map(lower_ts_type)
                    })
                    .unwrap_or(TypeIR::Any);
                type_env.insert(var_name.clone(), value_type.clone());
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: Some(value_type),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_context".to_string())),
                        args: vec![ExprIR::StringLit(context_name)],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useId" => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                type_env.insert(var_name.clone(), TypeIR::String);
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: Some(TypeIR::String),
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_id".to_string())),
                        args: vec![],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useNavigate" if !is_react_ns => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_navigate".to_string())),
                        args: vec![],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useParams" if !is_react_ns => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_params".to_string())),
                        args: vec![],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useLocation" if !is_react_ns => {
            if let Some(var_name) = binding_ident_name(&declarator.id) {
                out.push(rusty_ir::StmtIR::Let {
                    name: var_name,
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_hook_use_location".to_string())),
                        args: vec![],
                    },
                    mutable: false,
                });
                return true;
            }
        }
        "useSearchParams" if !is_react_ns => {
            if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                let params_var = arr
                    .elements
                    .first()
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name)
                    .unwrap_or_else(|| "searchParams".to_string());
                let setter_var = arr
                    .elements
                    .get(1)
                    .and_then(|el| el.as_ref())
                    .and_then(binding_ident_name);
                let tmp = next_tmp(hook_counter);
                out.push(rusty_ir::StmtIR::Let {
                    name: tmp.clone(),
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident(
                            "__rusty_hook_use_search_params".to_string(),
                        )),
                        args: vec![],
                    },
                    mutable: false,
                });
                out.push(rusty_ir::StmtIR::Let {
                    name: params_var,
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident(tmp.clone())),
                        property: "0".to_string(),
                    },
                    mutable: false,
                });
                if let Some(sv) = setter_var {
                    out.push(rusty_ir::StmtIR::Let {
                        name: sv,
                        ty: None,
                        init: ExprIR::Member {
                            object: Box::new(ExprIR::Ident(tmp)),
                            property: "1".to_string(),
                        },
                        mutable: false,
                    });
                }
                return true;
            }
        }
        _ => {}
    }

    false
}

fn unwrap_hoc_expr<'e, 'a>(mut expr: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        let cur = unwrap_expr(expr);
        if let Expression::CallExpression(call) = cur
            && let Some((callee_name, _)) = extract_hook_name(&call.callee)
            && matches!(callee_name, "memo" | "forwardRef")
            && let Some(first) = call.arguments.first().and_then(|a| a.as_expression())
        {
            expr = first;
            continue;
        }
        return cur;
    }
}

fn default_component_name(path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("DefaultComponent");
    let pascal = to_pascal_case(stem);
    if pascal.is_empty() {
        "DefaultComponent".to_string()
    } else {
        pascal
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
    file_imports: &FileImports,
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
        func.type_parameters.as_deref(),
        None,
        None,
        &body.statements,
        false,
        source_file,
        stylesheet,
        struct_types,
        const_types,
        file_imports,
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
    type_params: Option<&TSTypeParameterDeclaration<'a>>,
    fc_props_ty: Option<TypeIR>,
    fc_inline_fields: Option<Vec<FieldDef>>,
    stmts: &[Statement<'a>],
    is_expr_arrow: bool,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    const_types: &HashMap<String, TypeIR>,
    file_imports: &FileImports,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
    claimed_directives: &mut HashSet<usize>,
) -> ComponentIR {
    let tp = collect_ts_type_params(type_params);
    let fc_props_ty = fc_props_ty.map(|ty| erase_type_params(ty, &tp));
    let fc_inline_fields = fc_inline_fields.map(|fields| {
        fields
            .into_iter()
            .map(|mut f| {
                f.ty = erase_type_params(f.ty, &tp);
                f
            })
            .collect()
    });
    let ExtractedProps {
        mut props,
        has_children,
        props_alias,
        mut renamed_props,
        rest_prop,
    } = extract_props(
        params,
        fc_props_ty.as_ref(),
        fc_inline_fields,
        struct_types,
        file_imports,
        source_file,
        diagnostics,
    );
    if !tp.is_empty() {
        for prop in &mut props {
            let ty = std::mem::replace(&mut prop.ty, TypeIR::Any);
            prop.ty = erase_type_params(ty, &tp);
            if let Some(default_val) = &mut prop.default_value {
                erase_type_params_in_expr(default_val, &tp);
            }
        }
        for (_, _, ty) in &mut renamed_props {
            let existing = std::mem::replace(ty, TypeIR::Any);
            *ty = erase_type_params(existing, &tp);
        }
    }

    let mut type_env = const_types.clone();
    for prop in &props {
        type_env.insert(prop.name.clone(), prop.ty.clone());
    }

    let mut hooks = Vec::new();
    let mut locals = Vec::new();
    let mut local_objects: HashMap<String, Vec<(String, ExprIR)>> = HashMap::new();
    let mut handlers = Vec::new();
    let mut body_order = Vec::new();
    if let Some(alias) = props_alias {
        body_order.push(ComponentBodyItem::Local(locals.len()));
        locals.push(LocalBindingIR {
            name: alias,
            ty: None,
            init: ExprIR::Ident("props".to_string()),
        });
    }
    for (alias, prop_name, ty) in renamed_props {
        type_env.insert(alias.clone(), ty.clone());
        body_order.push(ComponentBodyItem::Local(locals.len()));
        locals.push(LocalBindingIR {
            name: alias,
            ty: Some(ty),
            init: ExprIR::Ident(prop_name),
        });
    }
    if let Some((rest_name, excluded_keys)) = rest_prop {
        type_env.insert(rest_name.clone(), TypeIR::JsonValue);
        body_order.push(ComponentBodyItem::Local(locals.len()));
        locals.push(LocalBindingIR {
            name: rest_name,
            ty: Some(TypeIR::JsonValue),
            init: ExprIR::Call {
                callee: Box::new(ExprIR::Ident("__rusty_object_omit".to_string())),
                args: vec![
                    ExprIR::Ident("__rusty_props_rest".to_string()),
                    ExprIR::ArrayLit(
                        excluded_keys
                            .into_iter()
                            .map(|k| SpreadItem::Item(ExprIR::StringLit(k)))
                            .collect(),
                    ),
                ],
            },
        });
    }
    let mut body = ViewNodeIR::Empty;
    let mut early_returns: Vec<(ExprIR, ViewNodeIR)> = Vec::new();
    let mut destruct_counter = 0usize;

    if is_expr_arrow && let Some(Statement::ExpressionStatement(expr_stmt)) = stmts.first() {
        let mut jsx_lowerer = file_imports
            .apply_jsx(JsxLowerer::new(
                source_file,
                stylesheet,
                diagnostics,
                routes,
            ))
            .with_local_objects(&local_objects);
        body = jsx_lowerer.lower_view_expr(&expr_stmt.expression);
    } else {
        for stmt in stmts {
            match stmt {
                Statement::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        let prev_h = hooks.len();
                        let prev_l = locals.len();
                        let prev_fn = handlers.len();
                        lower_component_var(
                            declarator,
                            source_file,
                            file_imports,
                            &mut type_env,
                            &mut hooks,
                            &mut locals,
                            &mut local_objects,
                            &mut handlers,
                            &mut destruct_counter,
                            diagnostics,
                        );
                        for idx in prev_h..hooks.len() {
                            body_order.push(ComponentBodyItem::Hook(idx));
                        }
                        for idx in prev_l..locals.len() {
                            body_order.push(ComponentBodyItem::Local(idx));
                        }
                        for idx in prev_fn..handlers.len() {
                            body_order.push(ComponentBodyItem::Handler(idx));
                        }
                    }
                }
                Statement::ExpressionStatement(expr_stmt) => {
                    if let Some(hook) = try_lower_standalone_hook(
                        &expr_stmt.expression,
                        source_file,
                        file_imports,
                        diagnostics,
                    ) {
                        body_order.push(ComponentBodyItem::Hook(hooks.len()));
                        hooks.push(hook);
                    }
                }
                Statement::FunctionDeclaration(func) => {
                    if let Some(id) = &func.id
                        && let Some(func_body) = &func.body
                    {
                        let mut expr_lowerer =
                            file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                        let (params, mut lowered_body) =
                            expr_lowerer.lower_formal_params_desugared(&func.params);
                        let keydown_param = detect_handler_event_param(&params);
                        let mut expr_lowerer = expr_lowerer.with_keydown_param(keydown_param);
                        lowered_body.extend(expr_lowerer.lower_stmts(&func_body.statements));
                        let is_async = func.r#async || stmts_contain_async(&lowered_body);
                        let return_type = func
                            .return_type
                            .as_ref()
                            .map(|ann| lower_ts_type(&ann.type_annotation))
                            .or_else(|| {
                                let fn_env = build_fn_type_env(&type_env, &params);
                                infer_stmts_return_type(&lowered_body, &fn_env)
                            });
                        body_order.push(ComponentBodyItem::Handler(handlers.len()));
                        handlers.push(HandlerIR {
                            name: id.name.to_string(),
                            params,
                            return_type,
                            body: lowered_body,
                            is_async,
                        });
                    }
                }
                Statement::IfStatement(if_stmt) => {
                    if let Some(early_view) = extract_early_return_view(
                        &if_stmt.consequent,
                        source_file,
                        stylesheet,
                        file_imports,
                        &local_objects,
                        routes,
                        diagnostics,
                    ) {
                        let mut expr_lowerer =
                            file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                        let test = expr_lowerer.lower_expr(&if_stmt.test);
                        early_returns.push((test, early_view));
                        if let Some(alt) = &if_stmt.alternate
                            && let Some(alt_view) = extract_early_return_view(
                                alt,
                                source_file,
                                stylesheet,
                                file_imports,
                                &local_objects,
                                routes,
                                diagnostics,
                            )
                        {
                            body = alt_view;
                        }
                    }
                }
                Statement::ReturnStatement(ret) => {
                    if let Some(arg) = &ret.argument {
                        let mut jsx_lowerer = file_imports
                            .apply_jsx(JsxLowerer::new(
                                source_file,
                                stylesheet,
                                diagnostics,
                                routes,
                            ))
                            .with_local_objects(&local_objects);
                        body = jsx_lowerer.lower_view_expr(arg);
                    } else {
                        body = ViewNodeIR::Empty;
                    }
                }
                _ => {}
            }
        }
    }

    for (test, consequent) in early_returns.into_iter().rev() {
        body = ViewNodeIR::Conditional {
            test,
            consequent: Box::new(consequent),
            alternate: Some(Box::new(body)),
        };
    }

    if !tp.is_empty() {
        for hook in &mut hooks {
            erase_type_params_in_hook(hook, &tp);
        }
        for local in &mut locals {
            if let Some(existing) = local.ty.take() {
                local.ty = Some(erase_type_params(existing, &tp));
            }
            erase_type_params_in_expr(&mut local.init, &tp);
        }
        for handler in &mut handlers {
            for p in &mut handler.params {
                erase_type_params_in_param(p, &tp);
            }
            if let Some(existing) = handler.return_type.take() {
                handler.return_type = Some(erase_type_params(existing, &tp));
            }
            erase_type_params_in_stmts(&mut handler.body, &tp);
        }
        erase_type_params_in_view(&mut body, &tp);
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
        has_children,
        hooks,
        locals,
        handlers,
        body_order,
        native_directives,
        body,
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_component_var<'a>(
    declarator: &VariableDeclarator<'a>,
    source_file: &'a SourceFile<'a>,
    file_imports: &FileImports,
    type_env: &mut HashMap<String, TypeIR>,
    hooks: &mut Vec<HookIR>,
    locals: &mut Vec<LocalBindingIR>,
    local_objects: &mut HashMap<String, Vec<(String, ExprIR)>>,
    handlers: &mut Vec<HandlerIR>,
    destruct_counter: &mut usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(init_expr) = &declarator.init else {
        if let Some(name) = binding_ident_name(&declarator.id) {
            let explicit_ty = binding_pattern_type(&declarator.id);
            let ty = wrap_uninitialized_type(explicit_ty);
            type_env.insert(name.clone(), ty.clone());
            locals.push(LocalBindingIR {
                name,
                ty: Some(ty),
                init: ExprIR::NullLit,
            });
        }
        return;
    };
    let unwrapped = unwrap_expr(init_expr);

    // Check hook calls: useState, useReducer, useContext, useId, useMemo, useCallback, useRef,
    // useTransition, useDeferredValue, useNavigate, useParams, useLocation, useSearchParams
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
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let initial = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| unwrap_lazy_initializer(e, &mut expr_lowerer))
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
            "useTransition" => {
                if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                    let is_pending_var = arr
                        .elements
                        .first()
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name)
                        .unwrap_or_else(|| "isPending".to_string());
                    let start_var = arr
                        .elements
                        .get(1)
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name)
                        .unwrap_or_else(|| "startTransition".to_string());
                    type_env.insert(is_pending_var.clone(), TypeIR::Bool);
                    hooks.push(HookIR::UseTransition {
                        is_pending_var,
                        start_var,
                    });
                    return;
                }
            }
            "useDeferredValue" => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let value = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| expr_lowerer.lower_expr(e))
                        .unwrap_or(ExprIR::NullLit);
                    let value_type =
                        explicit_ty.unwrap_or_else(|| infer_hook_state_type(&value, type_env));
                    type_env.insert(var_name.clone(), value_type.clone());
                    hooks.push(HookIR::UseDeferredValue {
                        var_name,
                        value,
                        value_type,
                    });
                    return;
                }
            }
            "useReducer" => {
                if let BindingPatternKind::ArrayPattern(arr) = &declarator.id.kind {
                    let state_var = arr
                        .elements
                        .first()
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name)
                        .unwrap_or_else(|| "state".to_string());
                    let dispatch_var = arr
                        .elements
                        .get(1)
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name)
                        .unwrap_or_else(|| "dispatch".to_string());
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let reducer = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| expr_lowerer.lower_expr(e))
                        .unwrap_or(ExprIR::NullLit);
                    let init_arg = call
                        .arguments
                        .get(1)
                        .and_then(|a| a.as_expression())
                        .map(|e| expr_lowerer.lower_expr(e))
                        .unwrap_or(ExprIR::NullLit);
                    let initial = if let Some(init_fn) =
                        call.arguments.get(2).and_then(|a| a.as_expression())
                    {
                        ExprIR::Call {
                            callee: Box::new(expr_lowerer.lower_expr(init_fn)),
                            args: vec![init_arg],
                        }
                    } else {
                        init_arg
                    };
                    let state_type = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type)
                        .unwrap_or_else(|| infer_hook_state_type(&initial, type_env));
                    let action_type = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.get(1))
                        .map(lower_ts_type)
                        .unwrap_or(TypeIR::Any);
                    type_env.insert(state_var.clone(), state_type.clone());
                    hooks.push(HookIR::UseReducer {
                        state_var,
                        dispatch_var,
                        reducer,
                        initial,
                        state_type,
                        action_type,
                    });
                    return;
                }
            }
            "useContext" => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    let context_name = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .and_then(|e| match unwrap_expr(e) {
                            Expression::Identifier(id) => Some(id.name.to_string()),
                            _ => None,
                        })
                        .unwrap_or_else(|| "Context".to_string());
                    let value_type = binding_pattern_type(&declarator.id)
                        .or_else(|| {
                            call.type_parameters
                                .as_ref()
                                .and_then(|tp| tp.params.first())
                                .map(lower_ts_type)
                        })
                        .unwrap_or(TypeIR::Any);
                    type_env.insert(var_name.clone(), value_type.clone());
                    hooks.push(HookIR::UseContext {
                        var_name,
                        context_name,
                        value_type,
                    });
                    return;
                }
            }
            "useId" => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    type_env.insert(var_name.clone(), TypeIR::String);
                    hooks.push(HookIR::UseId { var_name });
                    return;
                }
            }
            "useSearchParams" if !is_react_ns => match &declarator.id.kind {
                BindingPatternKind::ArrayPattern(arr) => {
                    let params_var = arr
                        .elements
                        .first()
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name)
                        .unwrap_or_else(|| "searchParams".to_string());
                    let setter_var = arr
                        .elements
                        .get(1)
                        .and_then(|el| el.as_ref())
                        .and_then(binding_ident_name);
                    hooks.push(HookIR::UseSearchParams {
                        params_var,
                        setter_var,
                    });
                    return;
                }
                _ => {
                    if let Some(params_var) = binding_ident_name(&declarator.id) {
                        hooks.push(HookIR::UseSearchParams {
                            params_var,
                            setter_var: None,
                        });
                        return;
                    }
                }
            },
            "useRef" => {
                if let Some(var_name) = binding_ident_name(&declarator.id) {
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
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
                {
                    let explicit_ty = call
                        .type_parameters
                        .as_ref()
                        .and_then(|tp| tp.params.first())
                        .map(lower_ts_type);
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let body = match unwrap_expr(cb) {
                        Expression::ArrowFunctionExpression(arrow) => {
                            if arrow.expression
                                && let Some(Statement::ExpressionStatement(s)) =
                                    arrow.body.statements.first()
                            {
                                ArrowBody::Expr(Box::new(expr_lowerer.lower_expr(&s.expression)))
                            } else {
                                ArrowBody::Block(expr_lowerer.lower_stmts(&arrow.body.statements))
                            }
                        }
                        Expression::FunctionExpression(func) => {
                            let stmts = func
                                .body
                                .as_ref()
                                .map(|b| expr_lowerer.lower_stmts(&b.statements))
                                .unwrap_or_default();
                            ArrowBody::Block(stmts)
                        }
                        _ => return,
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
                {
                    let mut expr_lowerer =
                        file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                    let (params, body) = match unwrap_expr(cb) {
                        Expression::ArrowFunctionExpression(arrow) => {
                            let (params, mut body) =
                                expr_lowerer.lower_formal_params_desugared(&arrow.params);
                            body.extend(expr_lowerer.lower_stmts(&arrow.body.statements));
                            (params, body)
                        }
                        Expression::FunctionExpression(func) => {
                            let (params, mut body) =
                                expr_lowerer.lower_formal_params_desugared(&func.params);
                            if let Some(b) = &func.body {
                                body.extend(expr_lowerer.lower_stmts(&b.statements));
                            }
                            (params, body)
                        }
                        _ => return,
                    };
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
        // Desugar destructuring declarations (`const { a, b = 1 } = obj;` or `const [x, y] = arr;`).
        let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
        let lowered_init = expr_lowerer.lower_expr(init_expr);
        let source_expr = if matches!(lowered_init, ExprIR::Ident(_)) {
            lowered_init
        } else {
            let temp = format!("__destruct_{}", *destruct_counter);
            *destruct_counter += 1;
            let inferred = infer_type_from_expr(&lowered_init, type_env);
            type_env.insert(temp.clone(), inferred);
            locals.push(LocalBindingIR {
                name: temp.clone(),
                ty: binding_pattern_type(&declarator.id),
                init: lowered_init,
            });
            ExprIR::Ident(temp)
        };
        desugar_component_locals(
            &declarator.id,
            &source_expr,
            &mut expr_lowerer,
            type_env,
            locals,
        );
        return;
    };

    // Component-scoped handler arrow or function expression.
    match unwrapped {
        Expression::ArrowFunctionExpression(arrow) => {
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
            let (params, param_desugars) =
                expr_lowerer.lower_formal_params_desugared(&arrow.params);
            let keydown_param = detect_handler_event_param(&params);
            let mut expr_lowerer = expr_lowerer.with_keydown_param(keydown_param);
            let body = if arrow.expression
                && let Some(Statement::ExpressionStatement(s)) = arrow.body.statements.first()
            {
                let mut stmts = param_desugars;
                stmts.push(rusty_ir::StmtIR::Return(Some(
                    expr_lowerer.lower_expr(&s.expression),
                )));
                stmts
            } else {
                let mut stmts = param_desugars;
                stmts.extend(expr_lowerer.lower_stmts(&arrow.body.statements));
                stmts
            };
            let is_async = arrow.r#async || stmts_contain_async(&body);
            let return_type = arrow
                .return_type
                .as_ref()
                .map(|ann| lower_ts_type(&ann.type_annotation))
                .or_else(|| {
                    let fn_env = build_fn_type_env(type_env, &params);
                    infer_stmts_return_type(&body, &fn_env)
                });
            handlers.push(HandlerIR {
                name,
                params,
                return_type,
                body,
                is_async,
            });
            return;
        }
        Expression::FunctionExpression(func) => {
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
            let (params, mut body) = expr_lowerer.lower_formal_params_desugared(&func.params);
            let keydown_param = detect_handler_event_param(&params);
            let mut expr_lowerer = expr_lowerer.with_keydown_param(keydown_param);
            if let Some(b) = &func.body {
                body.extend(expr_lowerer.lower_stmts(&b.statements));
            }
            let is_async = func.r#async || stmts_contain_async(&body);
            let return_type = func
                .return_type
                .as_ref()
                .map(|ann| lower_ts_type(&ann.type_annotation))
                .or_else(|| {
                    let fn_env = build_fn_type_env(type_env, &params);
                    infer_stmts_return_type(&body, &fn_env)
                });
            handlers.push(HandlerIR {
                name,
                params,
                return_type,
                body,
                is_async,
            });
            return;
        }
        Expression::ObjectExpression(obj) => {
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
            let mut fields = Vec::new();
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        if let Some(key) = property_key_name(&p.key) {
                            fields.push((key, expr_lowerer.lower_expr(&p.value)));
                        }
                    }
                    ObjectPropertyKind::SpreadProperty(s) => {
                        if let Expression::Identifier(id) = unwrap_expr(&s.argument)
                            && let Some(spread_fields) = local_objects.get(id.name.as_str())
                        {
                            fields.extend(spread_fields.clone());
                        }
                    }
                }
            }
            let has_non_json = fields
                .iter()
                .any(|(_, v)| matches!(v, ExprIR::ArrowFn { .. } | ExprIR::Jsx(_)));
            local_objects.insert(name.clone(), fields);
            if has_non_json {
                return;
            }
        }
        _ => {}
    }

    // Derived local binding (`const titleClass = ...`).
    let ty = binding_pattern_type(&declarator.id);
    let hint = ty.as_ref().and_then(named_element_hint);
    let mut expr_lowerer = file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
    let init = expr_lowerer.lower_expr_with_hint(init_expr, hint.as_deref());
    let inferred = ty
        .clone()
        .unwrap_or_else(|| infer_type_from_expr(&init, type_env));
    type_env.insert(name.clone(), inferred);
    locals.push(LocalBindingIR { name, ty, init });
}

fn unwrap_lazy_initializer<'a>(expr: &Expression<'a>, lowerer: &mut ExprLowerer<'a, '_>) -> ExprIR {
    match unwrap_expr(expr) {
        Expression::ArrowFunctionExpression(arrow) if arrow.params.items.is_empty() => {
            if arrow.expression
                && let Some(Statement::ExpressionStatement(s)) = arrow.body.statements.first()
            {
                return lowerer.lower_expr(&s.expression);
            }
            if arrow.body.statements.len() == 1
                && let Some(Statement::ReturnStatement(r)) = arrow.body.statements.first()
                && let Some(arg) = &r.argument
            {
                return lowerer.lower_expr(arg);
            }
            lowerer.lower_expr(expr)
        }
        Expression::FunctionExpression(func) if func.params.items.is_empty() => {
            if let Some(body) = &func.body
                && body.statements.len() == 1
                && let Some(Statement::ReturnStatement(r)) = body.statements.first()
                && let Some(arg) = &r.argument
            {
                return lowerer.lower_expr(arg);
            }
            lowerer.lower_expr(expr)
        }
        _ => lowerer.lower_expr(expr),
    }
}

fn desugar_component_locals<'a>(
    pattern: &BindingPattern<'a>,
    source: &ExprIR,
    expr_lowerer: &mut ExprLowerer<'a, '_>,
    type_env: &mut HashMap<String, TypeIR>,
    locals: &mut Vec<LocalBindingIR>,
) {
    match &pattern.kind {
        BindingPatternKind::ObjectPattern(obj) => {
            let mut excluded_keys = Vec::new();
            for prop in &obj.properties {
                let Some(key) = property_key_name(&prop.key) else {
                    continue;
                };
                excluded_keys.push(SpreadItem::Item(ExprIR::StringLit(key.clone())));
                let member_expr = ExprIR::Member {
                    object: Box::new(source.clone()),
                    property: key,
                };
                match &prop.value.kind {
                    BindingPatternKind::BindingIdentifier(id) => {
                        let ty = binding_pattern_type(&prop.value);
                        let inferred = ty
                            .clone()
                            .unwrap_or_else(|| infer_type_from_expr(&member_expr, type_env));
                        let name = id.name.to_string();
                        type_env.insert(name.clone(), inferred);
                        locals.push(LocalBindingIR {
                            name,
                            ty,
                            init: member_expr,
                        });
                    }
                    BindingPatternKind::AssignmentPattern(assign) => {
                        if let Some(name) = binding_ident_name(&assign.left) {
                            let ty = binding_pattern_type(&assign.left);
                            let default_val = expr_lowerer.lower_expr(&assign.right);
                            let init = ExprIR::Binary {
                                op: BinaryOp::NullishCoalesce,
                                left: Box::new(member_expr),
                                right: Box::new(default_val),
                            };
                            let inferred = ty
                                .clone()
                                .unwrap_or_else(|| infer_type_from_expr(&init, type_env));
                            type_env.insert(name.clone(), inferred);
                            locals.push(LocalBindingIR { name, ty, init });
                        }
                    }
                    _ => {
                        desugar_component_locals(
                            &prop.value,
                            &member_expr,
                            expr_lowerer,
                            type_env,
                            locals,
                        );
                    }
                }
            }
            if let Some(rest) = &obj.rest
                && let Some(name) = binding_ident_name(&rest.argument)
            {
                let omit_expr = ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("__rusty_object_omit".to_string())),
                    args: vec![source.clone(), ExprIR::ArrayLit(excluded_keys)],
                };
                type_env.insert(name.clone(), TypeIR::JsonValue);
                locals.push(LocalBindingIR {
                    name,
                    ty: Some(TypeIR::JsonValue),
                    init: omit_expr,
                });
            }
        }
        BindingPatternKind::ArrayPattern(arr) => {
            for (idx, elem) in arr.elements.iter().enumerate() {
                let Some(elem_pat) = elem else {
                    continue;
                };
                let index_expr = ExprIR::Index {
                    object: Box::new(source.clone()),
                    index: Box::new(ExprIR::NumberLit(idx as f64)),
                };
                match &elem_pat.kind {
                    BindingPatternKind::BindingIdentifier(id) => {
                        let ty = binding_pattern_type(elem_pat);
                        let inferred = ty
                            .clone()
                            .unwrap_or_else(|| infer_type_from_expr(&index_expr, type_env));
                        let name = id.name.to_string();
                        type_env.insert(name.clone(), inferred);
                        locals.push(LocalBindingIR {
                            name,
                            ty,
                            init: index_expr,
                        });
                    }
                    BindingPatternKind::AssignmentPattern(assign) => {
                        if let Some(name) = binding_ident_name(&assign.left) {
                            let ty = binding_pattern_type(&assign.left);
                            let default_val = expr_lowerer.lower_expr(&assign.right);
                            let init = ExprIR::Binary {
                                op: BinaryOp::NullishCoalesce,
                                left: Box::new(index_expr),
                                right: Box::new(default_val),
                            };
                            let inferred = ty
                                .clone()
                                .unwrap_or_else(|| infer_type_from_expr(&init, type_env));
                            type_env.insert(name.clone(), inferred);
                            locals.push(LocalBindingIR { name, ty, init });
                        }
                    }
                    _ => {
                        desugar_component_locals(
                            elem_pat,
                            &index_expr,
                            expr_lowerer,
                            type_env,
                            locals,
                        );
                    }
                }
            }
            if let Some(rest) = &arr.rest
                && let Some(name) = binding_ident_name(&rest.argument)
            {
                let slice_expr = ExprIR::MethodCall {
                    receiver: Box::new(source.clone()),
                    method: "slice".to_string(),
                    args: vec![ExprIR::NumberLit(arr.elements.len() as f64)],
                };
                let inferred = infer_type_from_expr(&slice_expr, type_env);
                type_env.insert(name.clone(), inferred);
                locals.push(LocalBindingIR {
                    name,
                    ty: None,
                    init: slice_expr,
                });
            }
        }
        _ => {}
    }
}

fn detect_handler_event_param(params: &[rusty_ir::ParamIR]) -> Option<String> {
    let first = params.first()?;
    let is_event_name = matches!(first.name.as_str(), "e" | "ev" | "event" | "evt");
    let is_event_ty = matches!(
        &first.ty,
        Some(TypeIR::Named(n)) if n.contains("KeyboardEvent") || n.contains("Event")
    );
    let is_untyped_or_any = matches!(first.ty, None | Some(TypeIR::Any));
    if is_event_ty || (is_event_name && is_untyped_or_any) {
        Some(first.name.clone())
    } else {
        None
    }
}

fn extract_early_return_view<'a>(
    stmt: &Statement<'a>,
    source_file: &'a SourceFile<'a>,
    stylesheet: &'a CssStylesheet,
    file_imports: &FileImports,
    local_objects: &HashMap<String, Vec<(String, ExprIR)>>,
    routes: &mut Vec<RouteIR>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ViewNodeIR> {
    let ret_expr = match stmt {
        Statement::ReturnStatement(ret) => ret.argument.as_ref(),
        Statement::BlockStatement(block) if block.body.len() == 1 => {
            if let Some(Statement::ReturnStatement(ret)) = block.body.first() {
                ret.argument.as_ref()
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let Some(arg) = ret_expr else {
        return Some(ViewNodeIR::Empty);
    };
    let mut jsx_lowerer = file_imports
        .apply_jsx(JsxLowerer::new(
            source_file,
            stylesheet,
            diagnostics,
            routes,
        ))
        .with_local_objects(local_objects);
    Some(jsx_lowerer.lower_view_expr(arg))
}

fn try_lower_standalone_hook<'a>(
    expr: &Expression<'a>,
    source_file: &'a SourceFile<'a>,
    file_imports: &FileImports,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<HookIR> {
    let Expression::CallExpression(call) = unwrap_expr(expr) else {
        return None;
    };
    let (hook_name, is_react_ns) = extract_hook_name(&call.callee)?;

    match hook_name {
        "useEffect" | "useLayoutEffect" => {
            let cb = call.arguments.first()?.as_expression()?;
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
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

            if hook_name == "useLayoutEffect" {
                Some(HookIR::UseLayoutEffect {
                    body,
                    deps,
                    is_async,
                })
            } else {
                Some(HookIR::UseEffect {
                    body,
                    deps,
                    is_async,
                })
            }
        }
        "useFrame" if !is_react_ns => {
            let cb = call.arguments.first()?.as_expression()?;
            let mut expr_lowerer =
                file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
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

struct ExtractedProps {
    props: Vec<PropDef>,
    has_children: bool,
    props_alias: Option<String>,
    renamed_props: Vec<(String, String, TypeIR)>,
    rest_prop: Option<(String, Vec<String>)>,
}

fn extract_props<'a>(
    params: &[FormalParameter<'a>],
    fc_props_ty: Option<&TypeIR>,
    fc_inline_fields: Option<Vec<FieldDef>>,
    struct_types: &HashMap<String, Vec<FieldDef>>,
    file_imports: &FileImports,
    source_file: &'a SourceFile<'a>,
    diagnostics: &mut Vec<Diagnostic>,
) -> ExtractedProps {
    let Some(first) = params.first() else {
        return ExtractedProps {
            props: Vec::new(),
            has_children: false,
            props_alias: None,
            renamed_props: Vec::new(),
            rest_prop: None,
        };
    };

    let mut inner_pattern = &first.pattern;
    while let BindingPatternKind::AssignmentPattern(assign) = &inner_pattern.kind {
        inner_pattern = &assign.left;
    }

    let inline_fields = first
        .pattern
        .type_annotation
        .as_ref()
        .or(inner_pattern.type_annotation.as_ref())
        .and_then(|ann| match &ann.type_annotation {
            TSType::TSTypeLiteral(lit) => Some(lower_signatures(&lit.members)),
            _ => None,
        })
        .or(fc_inline_fields);

    let param_ty = binding_pattern_type(&first.pattern)
        .or_else(|| binding_pattern_type(inner_pattern))
        .or_else(|| fc_props_ty.cloned());
    let resolved_fields: HashMap<String, FieldDef> = inline_fields
        .or_else(|| match param_ty.as_ref() {
            Some(TypeIR::Named(name)) => struct_types.get(name).cloned(),
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .map(|f| (f.name.clone(), f))
        .collect();

    let mut has_children = resolved_fields.contains_key("children");

    match &inner_pattern.kind {
        BindingPatternKind::ObjectPattern(obj) => {
            let mut props = Vec::new();
            let mut renamed_props = Vec::new();
            let mut excluded_keys = Vec::new();
            for prop in &obj.properties {
                let Some(name) = property_key_name(&prop.key) else {
                    continue;
                };
                excluded_keys.push(name.clone());
                if name == "children" {
                    has_children = true;
                    continue;
                }
                let (local_alias, default_value, has_default) = match &prop.value.kind {
                    BindingPatternKind::BindingIdentifier(id) => {
                        (Some(id.name.to_string()), None, false)
                    }
                    BindingPatternKind::AssignmentPattern(assign) => {
                        let alias = match &assign.left.kind {
                            BindingPatternKind::BindingIdentifier(id) => Some(id.name.to_string()),
                            _ => None,
                        };
                        let mut lowerer =
                            file_imports.apply_expr(ExprLowerer::new(source_file, diagnostics));
                        (alias, Some(lowerer.lower_expr(&assign.right)), true)
                    }
                    _ => (None, None, false),
                };

                let field = resolved_fields.get(&name);
                let ty = field.map(|f| f.ty.clone()).unwrap_or(TypeIR::Any);
                let optional = field.is_some_and(|f| f.optional) || has_default;
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));

                if let Some(alias) = local_alias
                    && alias != name
                {
                    let bound_ty = if optional && !has_default {
                        match &ty {
                            TypeIR::Option(_) => ty.clone(),
                            other => TypeIR::Option(Box::new(other.clone())),
                        }
                    } else {
                        ty.clone()
                    };
                    renamed_props.push((alias, name.clone(), bound_ty));
                }

                props.push(PropDef {
                    name,
                    rust_name,
                    ty,
                    optional,
                    default_value,
                });
            }
            let (props_alias, rest_prop) = if let Some(rest) = &obj.rest
                && let Some(rest_name) = binding_ident_name(&rest.argument)
            {
                if excluded_keys.is_empty() {
                    (Some(rest_name), None)
                } else {
                    (
                        Some("__rusty_props_rest".to_string()),
                        Some((rest_name, excluded_keys)),
                    )
                }
            } else {
                (None, None)
            };
            ExtractedProps {
                props,
                has_children,
                props_alias,
                renamed_props,
                rest_prop,
            }
        }
        BindingPatternKind::BindingIdentifier(id) => {
            let props = resolved_fields
                .into_values()
                .filter(|f| f.name != "children")
                .map(|f| PropDef {
                    name: f.name,
                    rust_name: f.rust_name,
                    ty: f.ty,
                    optional: f.optional,
                    default_value: None,
                })
                .collect();
            let props_alias = if id.name.as_str() != "props" {
                Some(id.name.to_string())
            } else {
                None
            };
            ExtractedProps {
                props,
                has_children,
                props_alias,
                renamed_props: Vec::new(),
                rest_prop: None,
            }
        }
        _ => ExtractedProps {
            props: Vec::new(),
            has_children,
            props_alias: None,
            renamed_props: Vec::new(),
            rest_prop: None,
        },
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

fn build_fn_type_env(
    base_env: &HashMap<String, TypeIR>,
    params: &[rusty_ir::ParamIR],
) -> HashMap<String, TypeIR> {
    let mut env = base_env.clone();
    for p in params {
        if let Some(ty) = &p.ty {
            env.insert(p.name.clone(), ty.clone());
        }
    }
    env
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
