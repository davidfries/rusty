pub mod lower_component;
pub mod lower_expr;
pub mod lower_jsx;
pub mod lower_types;
pub mod parser;
pub mod scanner;
pub mod tsrs_expr;
pub mod tsrs_types;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use oxc_allocator::Allocator;
use rusty_ir::{
    AppIR, FieldDef, ModuleIR, ModuleImportIR, ModuleReExportIR, ShaderAssetIR, TypeDef,
    sanitize_rust_ident, to_snake_case,
};
use rusty_style::CssStylesheet;

pub use lower_component::ParsedModule;
use lower_component::{ModuleImportContext, lower_program_with_context, normalize_posix_path};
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

/// Resolve a TypeScript module import specifier relative to `from_file` against `known_files`.
pub fn resolve_ts_import(
    from_file: &str,
    specifier: &str,
    known_files: &HashSet<String>,
) -> Option<String> {
    let clean = specifier.split(['?', '#']).next().unwrap_or(specifier);
    if clean.is_empty() {
        return None;
    }

    let bases = if let Some(rest) = clean
        .strip_prefix("@/")
        .or_else(|| clean.strip_prefix("~/"))
    {
        if from_file.starts_with("frontend/src/") {
            vec![
                normalize_posix_path(&format!("frontend/src/{rest}")),
                normalize_posix_path(&format!("src/{rest}")),
                normalize_posix_path(rest),
            ]
        } else {
            vec![
                normalize_posix_path(&format!("src/{rest}")),
                normalize_posix_path(rest),
            ]
        }
    } else if let Some(rest) = clean.strip_prefix('/') {
        let mut cands = vec![normalize_posix_path(rest)];
        if from_file.starts_with("frontend/src/") {
            cands.push(normalize_posix_path(&format!("frontend/src/{rest}")));
        }
        cands.push(normalize_posix_path(&format!("src/{rest}")));
        cands
    } else if clean.starts_with("./") || clean.starts_with("../") {
        let parent = Path::new(from_file)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("");
        let joined = if parent.is_empty() {
            clean.to_string()
        } else {
            format!("{parent}/{clean}")
        };
        vec![normalize_posix_path(&joined)]
    } else {
        return None;
    };

    const TS_EXTS: &[&str] = &[".ts", ".tsx", ".js", ".jsx"];
    const STRIP_EXTS: &[&str] = &[".js", ".jsx", ".mjs", ".cjs"];

    for base in bases {
        if known_files.contains(&base) {
            return Some(base);
        }
        for strip_ext in STRIP_EXTS {
            if let Some(stem) = base.strip_suffix(strip_ext) {
                for ext in TS_EXTS {
                    let cand = format!("{stem}{ext}");
                    if known_files.contains(&cand) {
                        return Some(cand);
                    }
                }
                break;
            }
        }
        for ext in TS_EXTS {
            let cand = format!("{base}{ext}");
            if known_files.contains(&cand) {
                return Some(cand);
            }
        }
        for ext in TS_EXTS {
            let cand = format!("{base}/index{ext}");
            if known_files.contains(&cand) {
                return Some(cand);
            }
        }
    }

    None
}

/// Compute unique Rust module paths (`Vec<String>`) for every source file path.
pub fn compute_mod_paths(source_files: &[String]) -> HashMap<String, Vec<String>> {
    let mut result = HashMap::with_capacity(source_files.len());
    let mut used: HashSet<Vec<String>> = HashSet::new();

    for file in source_files {
        let stripped = file
            .strip_prefix("frontend/src/")
            .or_else(|| file.strip_prefix("src/"))
            .unwrap_or(file.as_str());
        let without_ext = match stripped.rfind('.') {
            Some(dot) => {
                let slash = stripped.rfind('/');
                if slash.is_none_or(|s| dot > s) {
                    &stripped[..dot]
                } else {
                    stripped
                }
            }
            None => stripped,
        };

        let mut segments: Vec<String> = without_ext
            .split('/')
            .filter(|seg| !seg.is_empty())
            .map(|seg| {
                let snake = to_snake_case(seg);
                if snake.is_empty() {
                    "mod_".to_string()
                } else {
                    sanitize_rust_ident(&snake)
                }
            })
            .collect();
        if segments.is_empty() {
            segments.push("mod_".to_string());
        }

        if !used.insert(segments.clone()) {
            let base_last = segments.pop().unwrap_or_else(|| "mod_".to_string());
            let mut idx = 2usize;
            loop {
                let mut candidate = segments.clone();
                candidate.push(sanitize_rust_ident(&format!("{base_last}_{idx}")));
                if used.insert(candidate.clone()) {
                    segments = candidate;
                    break;
                }
                idx += 1;
            }
        }

        result.insert(file.clone(), segments);
    }

    result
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

    // tsrs Phase 1: resolve type declarations (interfaces, aliases, z.infer shapes) through the
    // TypeScript checker once per project. Skipped entirely when RUSTY_TSRS=0 or no tsconfig found.
    let tsrs_enabled = std::env::var("RUSTY_TSRS").as_deref() != Ok("0");
    let tsrs_types_enabled = tsrs_enabled && std::env::var("RUSTY_TSRS_TYPES").as_deref() != Ok("0");
    let mut tsrs_index = if tsrs_types_enabled {
        tsrs_types::TsrsTypeIndex::try_open(project_dir)
    } else {
        None
    };
    if let Some(idx) = tsrs_index.as_mut() {
        let units: Vec<(&Path, &oxc_ast::ast::Program<'_>)> = scanned
            .source_files
            .iter()
            .map(|(_, abs)| abs.as_path())
            .zip(parsed.iter().map(|(_, program, _)| program))
            .collect();
        idx.collect_from_programs(&units);
        for (name, fields) in idx.struct_field_map() {
            global_structs.insert(name, fields);
        }
    }

    let mut types = Vec::new();
    let mut classes = Vec::new();
    let mut constants = Vec::new();
    let mut helpers: Vec<rusty_ir::HelperFnIR> = Vec::new();
    let mut seen_helper_names: HashMap<String, usize> = HashMap::new();
    let mut seen_type_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_class_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_const_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_context_names: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut seen_component_names: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut contexts = Vec::new();
    let mut components = Vec::new();
    let mut routes = Vec::new();
    let mut modules = Vec::with_capacity(parsed.len());
    let mut entry_rendered_root: Option<String> = None;
    let mut fallback_rendered_root: Option<String> = None;

    let source_file_list: Vec<String> = loaded.iter().map(|(rel, _)| rel.clone()).collect();
    let known_source_files: HashSet<String> = source_file_list.iter().cloned().collect();
    let mod_paths = compute_mod_paths(&source_file_list);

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
    import_ctx.tsrs_project = if let Some(idx) = tsrs_index.as_ref() {
        Some(idx.shared())
    } else if tsrs_enabled && std::env::var("RUSTY_TSRS_EXPR").as_deref() != Ok("0") {
        tsrs_expr::TsrsExprContext::for_project(project_dir)
    } else {
        None
    };
    let rel_to_abs: HashMap<&str, &Path> = scanned
        .source_files
        .iter()
        .map(|(rel, abs)| (rel.as_str(), abs.as_path()))
        .collect();

    for (source_file, program, parse_diags) in parsed {
        diagnostics.extend(parse_diags);

        import_ctx.tsrs_abs_file = rel_to_abs.get(source_file.path).map(|p| p.to_path_buf());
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

        let resolved_imports = module
            .imports
            .into_iter()
            .map(|imp| ModuleImportIR {
                resolved_module: resolve_ts_import(
                    source_file.path,
                    &imp.source,
                    &known_source_files,
                ),
                source: imp.source,
                specifiers: imp.specifiers,
            })
            .collect();
        let resolved_re_exports = module
            .re_exports
            .into_iter()
            .map(|re| ModuleReExportIR {
                resolved_module: resolve_ts_import(
                    source_file.path,
                    &re.source,
                    &known_source_files,
                ),
                source: re.source,
                specifiers: re.specifiers,
            })
            .collect();

        let resolve_tsrs_td = |td: &TypeDef| -> TypeDef {
            let name = match td {
                TypeDef::Struct { name, .. }
                | TypeDef::Enum { name, .. }
                | TypeDef::Alias { name, .. } => name.as_str(),
            };
            tsrs_index
                .as_ref()
                .and_then(|ix| ix.get(name))
                .cloned()
                .unwrap_or_else(|| td.clone())
        };
        let mut mod_seen_types = HashSet::new();
        let mut mod_types = Vec::new();
        for td in &module.types {
            let td_eff = resolve_tsrs_td(td);
            let tname = match &td_eff {
                TypeDef::Struct { name, .. }
                | TypeDef::Enum { name, .. }
                | TypeDef::Alias { name, .. } => name.clone(),
            };
            if mod_seen_types.insert(tname) {
                mod_types.push(td_eff);
            }
        }
        let mut mod_seen_classes = HashSet::new();
        let mut mod_classes = Vec::new();
        for cls in &module.classes {
            if mod_seen_classes.insert(cls.name.clone()) {
                mod_classes.push(cls.clone());
            }
        }
        let mut mod_seen_consts = HashSet::new();
        let mut mod_constants = Vec::new();
        for c in &module.constants {
            if mod_seen_consts.insert(to_snake_case(&c.name)) {
                mod_constants.push(c.clone());
            }
        }
        let mut mod_seen_helpers = HashSet::new();
        let mut mod_helpers = Vec::new();
        for h in &module.helpers {
            if mod_seen_helpers.insert(to_snake_case(&h.name)) {
                mod_helpers.push(h.clone());
            }
        }
        let mut mod_seen_contexts = HashSet::new();
        let mut mod_contexts = Vec::new();
        for ctx_def in &module.contexts {
            if mod_seen_contexts.insert(to_snake_case(&ctx_def.name)) {
                mod_contexts.push(ctx_def.clone());
            }
        }
        let mut mod_seen_components = HashSet::new();
        let mut mod_components = Vec::new();
        for comp in &module.components {
            if mod_seen_components.insert(to_snake_case(&comp.name)) {
                mod_components.push(comp.clone());
            }
        }

        modules.push(ModuleIR {
            source_path: source_file.path.to_string(),
            mod_path: mod_paths
                .get(source_file.path)
                .cloned()
                .unwrap_or_else(|| vec!["mod_".to_string()]),
            imports: resolved_imports,
            re_exports: resolved_re_exports,
            default_export: module.default_export,
            named_exports: module.named_exports,
            types: mod_types,
            classes: mod_classes,
            constants: mod_constants,
            helpers: mod_helpers,
            contexts: mod_contexts,
            components: mod_components,
        });

        for td in &module.types {
            let td_eff = resolve_tsrs_td(td);
            let tname = match &td_eff {
                TypeDef::Struct { name, .. }
                | TypeDef::Enum { name, .. }
                | TypeDef::Alias { name, .. } => name.clone(),
            };
            if seen_type_names.insert(tname) {
                types.push(td_eff);
            }
        }
        for cls in module.classes {
            if seen_type_names.insert(cls.name.clone()) && seen_class_names.insert(cls.name.clone())
            {
                classes.push(cls);
            }
        }
        for c in module.constants {
            let key = to_snake_case(&c.name);
            if seen_const_names.insert(key) {
                constants.push(c);
            }
        }
        for helper in module.helpers {
            let rust_name = to_snake_case(&helper.name);
            if let Some(&existing_idx) = seen_helper_names.get(&rust_name) {
                // Deduplicate identical helpers defined across multiple modules (e.g. `clamp`).
                if helpers[existing_idx].params == helper.params
                    && helpers[existing_idx].return_type == helper.return_type
                {
                    continue;
                }
                // Disambiguate colliding helpers with different signatures using the file stem.
                let stem = Path::new(&source_file.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("mod");
                let mut disambiguated = helper;
                let base_name = format!("{stem}_{}", disambiguated.name);
                let mut candidate = base_name.clone();
                let mut suffix = 2usize;
                while seen_helper_names.contains_key(&to_snake_case(&candidate)) {
                    candidate = format!("{base_name}_{suffix}");
                    suffix += 1;
                }
                disambiguated.name = candidate;
                let dis_key = to_snake_case(&disambiguated.name);
                seen_helper_names.insert(dis_key, helpers.len());
                helpers.push(disambiguated);
            } else {
                seen_helper_names.insert(rust_name, helpers.len());
                helpers.push(helper);
            }
        }
        for ctx_def in module.contexts {
            let key = to_snake_case(&ctx_def.name);
            if seen_context_names.insert(key) {
                contexts.push(ctx_def);
            }
        }
        for comp in module.components {
            let key = to_snake_case(&comp.name);
            if seen_component_names.insert(key) {
                components.push(comp);
            }
        }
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
        classes,
        constants,
        helpers,
        contexts,
        shaders,
        assets: import_ctx.assets,
        components,
        routes,
        modules,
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
