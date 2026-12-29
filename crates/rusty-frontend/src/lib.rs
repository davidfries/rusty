pub mod lower_component;
pub mod lower_expr;
pub mod lower_jsx;
pub mod lower_types;
pub mod parser;
pub mod scanner;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use oxc_allocator::Allocator;
use rusty_ir::{AppIR, FieldDef, ShaderAssetIR, TypeDef, to_snake_case};
use rusty_style::CssStylesheet;

pub use lower_component::ParsedModule;
use lower_component::{ModuleImportContext, lower_program_with_context};
use lower_types::{lower_interface_with_extends, lower_type_alias};
use parser::{SourceFile, parse_ast};
use scanner::scan_project;

/// Parse a single React/TypeScript source file into a [`ParsedModule`].
pub fn parse_source_file(
    path: &str,
    source: &str,
    stylesheet: &CssStylesheet,
) -> Result<ParsedModule> {
    let allocator = Allocator::default();
    let source_file = SourceFile::new(path, source);
    let (program, mut parse_diags) = parse_ast(&allocator, &source_file);
    let empty_types = HashMap::new();
    let empty_shaders = HashMap::new();
    let empty_css_modules = HashMap::new();
    let mut import_ctx = ModuleImportContext::new(&empty_shaders, &empty_css_modules, None);
    let mut module = lower_program_with_context(
        &program,
        &source_file,
        stylesheet,
        &empty_types,
        &mut import_ctx,
    );
    parse_diags.append(&mut module.diagnostics);
    module.diagnostics = parse_diags;
    Ok(module)
}

/// Convert a `.wgsl` file stem into its generated Rust constant name (e.g. `SHADER_AURORA`).
pub(crate) fn shader_const_name(stem: &str) -> String {
    let snake = to_snake_case(stem).to_uppercase();
    if snake.is_empty() {
        "SHADER".to_string()
    } else {
        format!("SHADER_{snake}")
    }
}

/// Parse an entire React/TypeScript project directory into a typed [`AppIR`].
pub fn parse_project(project_dir: &Path) -> Result<AppIR> {
    let scanned = scan_project(project_dir)?;
    let mut diagnostics = scanned.diagnostics;

    let mut shaders: Vec<ShaderAssetIR> = Vec::with_capacity(scanned.wgsl_files.len());
    let mut shader_const_names: HashMap<String, String> = HashMap::new();
    for (rel_path, wgsl) in scanned.wgsl_files {
        let name = Path::new(&rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("shader")
            .to_string();
        let const_name = shader_const_name(&name);
        shader_const_names.insert(rel_path.clone(), const_name.clone());
        shaders.push(ShaderAssetIR {
            name,
            const_name,
            source_file: rel_path,
            wgsl,
        });
    }

    // Read all source files once so cross-file struct definitions (like props interfaces)
    // can be indexed before lowering components.
    let mut loaded: Vec<(String, String)> = Vec::with_capacity(scanned.source_files.len());
    for (rel_path, abs_path) in &scanned.source_files {
        let text = fs::read_to_string(abs_path)
            .with_context(|| format!("reading source file {}", abs_path.display()))?;
        loaded.push((rel_path.clone(), text));
    }

    let allocator = Allocator::default();
    let source_file_wrappers: Vec<SourceFile<'_>> = loaded
        .iter()
        .map(|(rel_path, text)| SourceFile::new(rel_path.as_str(), text.as_str()))
        .collect();

    let mut global_structs: HashMap<String, Vec<FieldDef>> = HashMap::new();
    let mut parsed = Vec::with_capacity(source_file_wrappers.len());
    for source_file in &source_file_wrappers {
        let (program, parse_diags) = parse_ast(&allocator, source_file);
        collect_struct_defs(&program, &mut global_structs);
        parsed.push((source_file, program, parse_diags));
    }
    // Second pass so `interface Child extends Parent` resolves across files regardless of order.
    for (_, program, _) in &parsed {
        collect_struct_defs(program, &mut global_structs);
    }

    let mut types = Vec::new();
    let mut constants = Vec::new();
    let mut helpers = Vec::new();
    let mut contexts = Vec::new();
    let mut components = Vec::new();
    let mut routes = Vec::new();
    let mut entry_rendered_root: Option<String> = None;
    let mut fallback_rendered_root: Option<String> = None;

    let mut known_css_modules: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (abs_path, class_map) in scanned.module_css {
        let rel = abs_path
            .strip_prefix(project_dir)
            .unwrap_or(&abs_path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        known_css_modules.insert(rel, class_map);
    }

    let mut import_ctx =
        ModuleImportContext::new(&shader_const_names, &known_css_modules, Some(project_dir));

    for (source_file, program, parse_diags) in parsed {
        diagnostics.extend(parse_diags);

        let module = lower_program_with_context(
            &program,
            source_file,
            &scanned.stylesheet,
            &global_structs,
            &mut import_ctx,
        );
        if source_file.path == scanned.entry_file {
            entry_rendered_root = module.rendered_root.or(entry_rendered_root);
        } else if fallback_rendered_root.is_none() {
            fallback_rendered_root = module.rendered_root;
        }
        types.extend(module.types);
        constants.extend(module.constants);
        helpers.extend(module.helpers);
        contexts.extend(module.contexts);
        components.extend(module.components);
        routes.extend(module.routes);
        diagnostics.extend(module.diagnostics);
    }

    let root_component = entry_rendered_root
        .or(fallback_rendered_root)
        .or_else(|| {
            components
                .iter()
                .find(|c| c.is_default_export && c.source_file.ends_with("App.tsx"))
                .map(|c| c.name.clone())
        })
        .or_else(|| {
            components
                .iter()
                .find(|c| c.name == "App")
                .map(|c| c.name.clone())
        })
        .or_else(|| components.first().map(|c| c.name.clone()))
        .unwrap_or_else(|| "App".to_string());

    let source_files = loaded.into_iter().map(|(rel, _)| rel).collect();

    Ok(AppIR {
        name: scanned.name,
        title: scanned.title,
        entry_file: scanned.entry_file,
        root_component,
        source_files,
        types,
        constants,
        helpers,
        contexts,
        shaders,
        assets: import_ctx.assets,
        components,
        routes,
        stylesheet: scanned.stylesheet,
        diagnostics,
    })
}

fn collect_struct_defs(
    program: &oxc_ast::ast::Program<'_>,
    structs: &mut HashMap<String, Vec<FieldDef>>,
) {
    use oxc_ast::ast::{Declaration, Statement};
    for stmt in &program.body {
        let td = match stmt {
            Statement::TSInterfaceDeclaration(d) => {
                Some(lower_interface_with_extends(d, false, structs))
            }
            Statement::TSTypeAliasDeclaration(d) => Some(lower_type_alias(d, false)),
            Statement::ExportNamedDeclaration(exp) => match exp.declaration.as_ref() {
                Some(Declaration::TSInterfaceDeclaration(d)) => {
                    Some(lower_interface_with_extends(d, true, structs))
                }
                Some(Declaration::TSTypeAliasDeclaration(d)) => Some(lower_type_alias(d, true)),
                _ => None,
            },
            _ => None,
        };
        if let Some(TypeDef::Struct { name, fields, .. }) = td {
            structs.insert(name, fields);
        }
    }
}
