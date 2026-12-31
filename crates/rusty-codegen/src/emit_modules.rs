use std::collections::{BTreeMap, HashMap, HashSet};

use rusty_ir::{
    AppIR, ClassDefIR, ComponentIR, ContextDefIR, FieldDef, HelperFnIR, LocalBindingIR, ModuleIR,
    TypeDef, TypeIR, sanitize_rust_ident,
};

use crate::GeneratedFile;
use crate::emit_component::{emit_component_fn, emit_context_def, emit_helper_fn};
use crate::emit_expr::{
    CodegenCtx, ComponentSig, HelperSig, PropInfo, StructFieldInfo, register_builtin_struct_fields,
};
use crate::emit_types::{
    collect_inline_structs, collect_inline_structs_from_module, collect_inline_structs_from_type,
    collect_mutated_consts, compute_boxed_recursive_fields, emit_class_def, emit_const_fn,
    emit_inline_struct_def, emit_inline_structs_only, emit_props_struct, emit_type_def,
    is_portable_inline_type, type_contains_callback,
};
use crate::util::{
    component_fn_name, const_fn_name, default_props_struct_name, type_ident, var_ident,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SymbolKind {
    Type,
    Class,
    Const,
    Helper,
    Context,
    Component,
}

impl SymbolKind {
    fn is_value_ns(self) -> bool {
        matches!(
            self,
            SymbolKind::Const | SymbolKind::Helper | SymbolKind::Context | SymbolKind::Component
        )
    }
}

#[derive(Debug, Clone)]
struct ResolvedSymbol<'a> {
    module: &'a ModuleIR,
    mod_path_str: String,
    js_name: String,
    rust_name: String,
    kind: SymbolKind,
    /// For `Component` symbols, the defining props struct Rust name in `module` (if any).
    props_struct: Option<String>,
}

struct ModuleIndex<'a> {
    by_source: HashMap<&'a str, &'a ModuleIR>,
    /// Exported symbols that appear in exactly one module across the whole app.
    /// Used as priority-1 fallback when a symbol is referenced without an explicit import.
    unambiguous_types: HashMap<String, ResolvedSymbol<'a>>,
    unambiguous_values: HashMap<String, ResolvedSymbol<'a>>,
    /// Type/class names exported by more than one module. Contextual type
    /// annotations (e.g. inferred callback parameter types) can still name
    /// these; a directory-proximity heuristic picks the defining module so
    /// references resolve to a qualified path instead of failing with E0425.
    ambiguous_types: HashMap<String, Vec<ResolvedSymbol<'a>>>,
    all_callback_types: HashSet<String>,
    /// Precomputed resolved `TypeIR` for each type alias visible in a module, grouped by
    /// `module.source_path` then `local_alias_name`. Enables O(1) alias resolution in type metadata.
    resolved_type_aliases: HashMap<&'a str, HashMap<String, TypeIR>>,
}

impl<'a> ModuleIndex<'a> {
    fn build(app: &'a AppIR) -> Self {
        let mut by_source = HashMap::with_capacity(app.modules.len());
        for m in &app.modules {
            by_source.insert(m.source_path.as_str(), m);
        }

        let mut type_candidates: HashMap<String, Vec<ResolvedSymbol<'a>>> = HashMap::new();
        let mut value_candidates: HashMap<String, Vec<ResolvedSymbol<'a>>> = HashMap::new();

        let mut index = Self {
            by_source,
            unambiguous_types: HashMap::new(),
            unambiguous_values: HashMap::new(),
            ambiguous_types: HashMap::new(),
            all_callback_types: collect_module_callback_types(app.modules.iter()),
            resolved_type_aliases: HashMap::new(),
        };

        for m in &app.modules {
            let exported_set: HashSet<&str> = m.named_exports.iter().map(String::as_str).collect();
            for sym in local_symbols_of(m) {
                let is_exported = is_symbol_exported(m, &exported_set, &sym);
                if !is_exported {
                    continue;
                }
                if sym.kind.is_value_ns() {
                    value_candidates
                        .entry(sym.js_name.clone())
                        .or_default()
                        .push(sym);
                } else {
                    type_candidates
                        .entry(sym.js_name.clone())
                        .or_default()
                        .push(sym);
                }
            }
        }

        for (name, mut syms) in type_candidates {
            if syms.len() == 1 {
                index.unambiguous_types.insert(name, syms.remove(0));
            } else if syms.len() > 1 {
                syms.sort_by(|a, b| {
                    (&a.mod_path_str, &a.js_name).cmp(&(&b.mod_path_str, &b.js_name))
                });
                index.ambiguous_types.insert(name, syms);
            }
        }
        for (name, mut syms) in value_candidates {
            if syms.len() == 1 {
                index.unambiguous_values.insert(name, syms.remove(0));
            }
        }

        index.precompute_type_aliases(app);
        index
    }

    fn precompute_type_aliases(&mut self, app: &'a AppIR) {
        // source_path -> (local_name -> (alias target, module where target is written))
        let mut raw: HashMap<&'a str, HashMap<String, (TypeIR, &'a ModuleIR)>> = HashMap::new();
        for m in &app.modules {
            let entry = raw.entry(m.source_path.as_str()).or_default();
            for td in &m.types {
                if let TypeDef::Alias { name, target, .. } = td {
                    entry
                        .entry(name.clone())
                        .or_insert_with(|| (target.clone(), m));
                    entry
                        .entry(type_ident(name))
                        .or_insert_with(|| (target.clone(), m));
                }
            }
        }
        for m in &app.modules {
            let sp = m.source_path.as_str();
            for imp in &m.imports {
                let Some(src) = imp.resolved_module.as_deref() else {
                    continue;
                };
                for spec in &imp.specifiers {
                    if spec.imported == "*" {
                        continue;
                    }
                    if raw.get(sp).is_some_and(|m| m.contains_key(&spec.local)) {
                        continue;
                    }
                    let mut target_entry: Option<(TypeIR, &'a ModuleIR)> = None;
                    for sym in self.resolve_exports(src, &spec.imported) {
                        if sym.kind != SymbolKind::Type {
                            continue;
                        }
                        for td in &sym.module.types {
                            if let TypeDef::Alias {
                                name: an, target, ..
                            } = td
                                && (an == &sym.js_name || type_ident(an) == sym.js_name)
                            {
                                target_entry = Some((target.clone(), sym.module));
                                break;
                            }
                        }
                        if target_entry.is_some() {
                            break;
                        }
                    }
                    if let Some((target, target_mod)) = target_entry {
                        raw.entry(sp)
                            .or_default()
                            .entry(spec.local.clone())
                            .or_insert((target, target_mod));
                    }
                }
            }
        }

        for (src, aliases) in &raw {
            let out = self.resolved_type_aliases.entry(*src).or_default();
            for (name, (target, target_mod)) in aliases {
                let flattened =
                    flatten_resolved_type(target, target_mod.source_path.as_str(), &raw, 0);
                out.insert(name.clone(), flattened);
            }
        }
    }

    /// Resolve `exported_name` from `source_path`, following barrel `re_exports` transitively
    /// with a cycle guard. May return both a type-namespace and a value-namespace symbol if a
    /// TypeScript module declares both (e.g. `export interface Foo` + `export const Foo`).
    fn resolve_exports(&self, source_path: &str, exported_name: &str) -> Vec<ResolvedSymbol<'a>> {
        let mut visited = HashSet::new();
        let mut out = Vec::new();
        self.resolve_exports_inner(source_path, exported_name, &mut visited, &mut out);
        out
    }

    fn resolve_exports_inner(
        &self,
        source_path: &str,
        exported_name: &str,
        visited: &mut HashSet<(String, String)>,
        out: &mut Vec<ResolvedSymbol<'a>>,
    ) {
        if !visited.insert((source_path.to_string(), exported_name.to_string())) {
            return;
        }
        let Some(module) = self.by_source.get(source_path).copied() else {
            return;
        };

        if exported_name == "default" {
            let def_name = module.default_export.as_deref().or_else(|| {
                module
                    .components
                    .iter()
                    .find(|c| c.is_default_export)
                    .map(|c| c.name.as_str())
            });
            if let Some(name) = def_name {
                let mut local = matching_local_symbols(module, name);
                if !local.is_empty() {
                    out.append(&mut local);
                    return;
                }
            }
            for re in &module.re_exports {
                let Some(target) = re.resolved_module.as_deref() else {
                    continue;
                };
                for (local, exported) in &re.specifiers {
                    if exported == "default" {
                        self.resolve_exports_inner(target, local, visited, out);
                    }
                }
            }
            return;
        }

        let mut local = matching_local_symbols(module, exported_name);
        if !local.is_empty() {
            out.append(&mut local);
            return;
        }

        for re in &module.re_exports {
            let Some(target) = re.resolved_module.as_deref() else {
                continue;
            };
            if re.specifiers.is_empty() {
                self.resolve_exports_inner(target, exported_name, visited, out);
            } else {
                for (local_name, exported) in &re.specifiers {
                    if exported == exported_name {
                        self.resolve_exports_inner(target, local_name, visited, out);
                    }
                }
            }
        }
    }

    /// Collect all named exports of `source_path`, following `export *` and named `re_exports`
    /// transitively with a cycle guard. Default exports are excluded per JS `export *` semantics.
    fn all_exports_of(&self, source_path: &str) -> Vec<(String, ResolvedSymbol<'a>)> {
        let mut visited = HashSet::new();
        let mut out = Vec::new();
        self.all_exports_inner(source_path, &mut visited, &mut out);
        out
    }

    fn all_exports_inner(
        &self,
        source_path: &str,
        visited: &mut HashSet<String>,
        out: &mut Vec<(String, ResolvedSymbol<'a>)>,
    ) {
        if !visited.insert(source_path.to_string()) {
            return;
        }
        let Some(module) = self.by_source.get(source_path).copied() else {
            return;
        };

        let exported_set: HashSet<&str> = module.named_exports.iter().map(String::as_str).collect();
        for sym in local_symbols_of(module) {
            if is_symbol_exported(module, &exported_set, &sym) {
                out.push((sym.js_name.clone(), sym));
            }
        }

        for re in &module.re_exports {
            let Some(target) = re.resolved_module.as_deref() else {
                continue;
            };
            if re.specifiers.is_empty() {
                self.all_exports_inner(target, visited, out);
            } else {
                for (local_name, exported) in &re.specifiers {
                    if local_name == "*" || exported == "default" {
                        continue;
                    }
                    for sym in self.resolve_exports(target, local_name) {
                        out.push((exported.clone(), sym));
                    }
                }
            }
        }
    }
}

fn mod_path_str(mod_path: &[String]) -> String {
    format!("crate::modules::{}", mod_path.join("::"))
}

fn is_symbol_exported(
    module: &ModuleIR,
    named_exports: &HashSet<&str>,
    sym: &ResolvedSymbol<'_>,
) -> bool {
    if named_exports.contains(sym.js_name.as_str()) {
        return true;
    }
    if module.default_export.as_deref() == Some(sym.js_name.as_str()) {
        return true;
    }
    match sym.kind {
        SymbolKind::Type => module.types.iter().any(|td| match td {
            TypeDef::Struct { name, exported, .. }
            | TypeDef::Enum { name, exported, .. }
            | TypeDef::Alias { name, exported, .. } => name == &sym.js_name && *exported,
        }),
        SymbolKind::Class => module
            .classes
            .iter()
            .any(|c| c.name == sym.js_name && c.exported),
        SymbolKind::Component => module
            .components
            .iter()
            .any(|c| c.name == sym.js_name && (c.exported || c.is_default_export)),
        SymbolKind::Const | SymbolKind::Helper | SymbolKind::Context => false,
    }
}

fn module_props_struct_info(
    module: &ModuleIR,
    comp: &ComponentIR,
) -> Option<(String, Option<String>)> {
    if comp.props.is_empty() && !comp.has_children {
        return None;
    }
    let candidate_a = format!("{}Props", comp.name);
    let candidate_b = default_props_struct_name(&comp.name);
    let existing = module.types.iter().find_map(|td| {
        if let TypeDef::Struct { name, .. } = td
            && (*name == candidate_a || *name == candidate_b)
        {
            return Some(name.clone());
        }
        None
    });
    let rust_name = existing
        .as_deref()
        .map(type_ident)
        .unwrap_or_else(|| default_props_struct_name(&comp.name));
    Some((rust_name, existing))
}

fn local_symbols_of(module: &ModuleIR) -> Vec<ResolvedSymbol<'_>> {
    let mp = mod_path_str(&module.mod_path);
    let mut out = Vec::new();
    for td in &module.types {
        let name = match td {
            TypeDef::Struct { name, .. }
            | TypeDef::Enum { name, .. }
            | TypeDef::Alias { name, .. } => name,
        };
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: name.clone(),
            rust_name: type_ident(name),
            kind: SymbolKind::Type,
            props_struct: None,
        });
    }
    for cls in &module.classes {
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: cls.name.clone(),
            rust_name: type_ident(&cls.name),
            kind: SymbolKind::Class,
            props_struct: None,
        });
    }
    for c in &module.constants {
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: c.name.clone(),
            rust_name: const_fn_name(&c.name),
            kind: SymbolKind::Const,
            props_struct: None,
        });
    }
    for ctx_def in &module.contexts {
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: ctx_def.name.clone(),
            rust_name: format!("default_{}", var_ident(&ctx_def.name)),
            kind: SymbolKind::Context,
            props_struct: None,
        });
    }
    for h in &module.helpers {
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: h.name.clone(),
            rust_name: var_ident(&h.name),
            kind: SymbolKind::Helper,
            props_struct: None,
        });
    }
    for comp in &module.components {
        let props_struct = module_props_struct_info(module, comp).map(|(rn, _)| rn);
        out.push(ResolvedSymbol {
            module,
            mod_path_str: mp.clone(),
            js_name: comp.name.clone(),
            rust_name: component_fn_name(&comp.name),
            kind: SymbolKind::Component,
            props_struct,
        });
    }
    out
}

fn matching_local_symbols<'a>(module: &'a ModuleIR, name: &str) -> Vec<ResolvedSymbol<'a>> {
    local_symbols_of(module)
        .into_iter()
        .filter(|sym| sym.js_name == name)
        .collect()
}

fn collect_module_callback_types<'a>(
    modules: impl Iterator<Item = &'a ModuleIR>,
) -> HashSet<String> {
    let mut all_types = Vec::new();
    for m in modules {
        all_types.extend(m.types.iter().cloned());
    }
    crate::emit_types::collect_callback_types_from_defs(&all_types)
}

fn alias_rust_name(kind: SymbolKind, local_js: &str) -> String {
    match kind {
        SymbolKind::Type | SymbolKind::Class => type_ident(local_js),
        SymbolKind::Const => const_fn_name(local_js),
        SymbolKind::Context => format!("default_{}", var_ident(local_js)),
        SymbolKind::Helper => var_ident(local_js),
        SymbolKind::Component => component_fn_name(local_js),
    }
}

fn alias_props_rust_name(local_js: &str) -> String {
    default_props_struct_name(local_js)
}

#[derive(Default)]
struct ModTreeNode<'a> {
    module: Option<&'a ModuleIR>,
    children: BTreeMap<String, ModTreeNode<'a>>,
}

/// Generate `src/types.rs`, `src/modules/**`, and the `root_view` call expression for module mode.
pub(crate) fn generate_module_files(app: &AppIR, files: &mut Vec<GeneratedFile>) -> String {
    let index = ModuleIndex::build(app);

    let all_inlines = collect_inline_structs(app);
    let shared_inlines: BTreeMap<String, Vec<FieldDef>> = all_inlines
        .into_iter()
        .filter(|(_, fields)| fields.iter().all(|f| is_portable_inline_type(&f.ty)))
        .collect();
    let shared_boxed = compute_boxed_recursive_fields(&[], &shared_inlines);
    files.push(GeneratedFile {
        relative_path: "src/types.rs".to_string(),
        content: emit_inline_structs_only(
            &shared_inlines,
            &index.all_callback_types,
            &shared_boxed,
        ),
    });

    let mut root = ModTreeNode::default();
    for module in &app.modules {
        let mut cursor = &mut root;
        for seg in &module.mod_path {
            cursor = cursor.children.entry(seg.clone()).or_default();
        }
        cursor.module = Some(module);
    }

    emit_mod_tree(
        &root,
        PathBufParts::new(),
        app,
        &index,
        &shared_inlines,
        files,
    );

    emit_root_call(app, &index)
}

#[derive(Clone, Default)]
struct PathBufParts {
    segs: Vec<String>,
}

impl PathBufParts {
    fn new() -> Self {
        Self { segs: Vec::new() }
    }

    fn push(&self, seg: &str) -> Self {
        let mut next = self.segs.clone();
        next.push(seg.to_string());
        Self { segs: next }
    }

    fn file_path(&self, is_mod_rs: bool) -> String {
        if self.segs.is_empty() {
            return "src/modules/mod.rs".to_string();
        }
        if is_mod_rs {
            format!("src/modules/{}/mod.rs", self.segs.join("/"))
        } else {
            format!("src/modules/{}.rs", self.segs.join("/"))
        }
    }
}

fn emit_mod_tree(
    node: &ModTreeNode<'_>,
    parts: PathBufParts,
    app: &AppIR,
    index: &ModuleIndex<'_>,
    shared_inlines: &BTreeMap<String, Vec<FieldDef>>,
    files: &mut Vec<GeneratedFile>,
) {
    let mut mod_decls = Vec::new();
    let mut child_mod_names = HashSet::new();
    for child_name in node.children.keys() {
        mod_decls.push(format!("pub mod {child_name};"));
        child_mod_names.insert(child_name.clone());
    }

    let is_root = parts.segs.is_empty();
    let is_dir = is_root || !node.children.is_empty();

    if let Some(module) = node.module {
        let body = emit_single_module(app, module, index, shared_inlines, &child_mod_names);
        let content = if mod_decls.is_empty() {
            body
        } else {
            format!("{}\n\n{body}", mod_decls.join("\n"))
        };
        files.push(GeneratedFile {
            relative_path: parts.file_path(is_dir),
            content,
        });
    } else {
        let content = if mod_decls.is_empty() {
            "// No modules generated.\n".to_string()
        } else {
            format!("{}\n", mod_decls.join("\n"))
        };
        files.push(GeneratedFile {
            relative_path: parts.file_path(true),
            content,
        });
    }

    for (child_name, child_node) in &node.children {
        emit_mod_tree(
            child_node,
            parts.push(child_name),
            app,
            index,
            shared_inlines,
            files,
        );
    }
}

fn emit_root_call(app: &AppIR, index: &ModuleIndex<'_>) -> String {
    let candidate = app
        .modules
        .iter()
        .find(|m| {
            m.source_path == app.entry_file
                && m.components.iter().any(|c| c.name == app.root_component)
        })
        .or_else(|| {
            app.modules.iter().find(|m| {
                m.components
                    .iter()
                    .any(|c| c.name == app.root_component && c.is_default_export)
            })
        })
        .or_else(|| {
            app.modules.iter().find(|m| {
                m.components
                    .iter()
                    .any(|c| c.name == app.root_component && c.exported)
            })
        })
        .or_else(|| {
            app.modules
                .iter()
                .find(|m| m.components.iter().any(|c| c.name == app.root_component))
        });

    let Some(module) = candidate else {
        return "empty()".to_string();
    };
    let Some(comp) = module
        .components
        .iter()
        .find(|c| c.name == app.root_component)
    else {
        return "empty()".to_string();
    };

    let mp = mod_path_str(&module.mod_path);
    let fn_path = format!("{mp}::{}", component_fn_name(&comp.name));
    match module_props_struct_info(module, comp) {
        None => format!("{fn_path}(cx)"),
        Some((props_rust, _)) => {
            let mut local_cb_types =
                crate::emit_types::collect_callback_types_from_defs(&module.types);
            local_cb_types.extend(index.all_callback_types.iter().cloned());
            let has_cb = local_cb_types.contains(&props_rust)
                || comp
                    .props
                    .iter()
                    .any(|p| type_contains_callback(&p.ty, &local_cb_types));
            if has_cb {
                "escape_hatch(\"RootComponent\", \"Root component requires callback props\")"
                    .to_string()
            } else {
                format!("{fn_path}(cx, {mp}::{props_rust}::default())")
            }
        }
    }
}

struct UseEntry {
    is_pub: bool,
    target: String,
    alias: Option<String>,
}

fn record_use(
    entries: &mut BTreeMap<(bool, String), UseEntry>,
    local_blocked: &HashSet<String>,
    is_value_ns: bool,
    local_rust: String,
    target: String,
    alias: Option<String>,
    is_pub: bool,
) -> bool {
    if local_blocked.contains(&local_rust) {
        return false;
    }
    let key = (is_value_ns, local_rust);
    if let Some(existing) = entries.get_mut(&key) {
        if existing.target == target && existing.alias == alias {
            existing.is_pub |= is_pub;
            return true;
        }
        return false;
    }
    entries.insert(
        key,
        UseEntry {
            is_pub,
            target,
            alias,
        },
    );
    true
}

fn build_component_sig(
    comp: &ComponentIR,
    module: &ModuleIR,
    props_struct_name: Option<String>,
) -> ComponentSig {
    let fn_name = component_fn_name(&comp.name);
    let existing_fields = props_struct_name.as_deref().and_then(|pn| {
        module.types.iter().find_map(|td| {
            if let TypeDef::Struct { name, fields, .. } = td
                && (name == pn || type_ident(name) == pn)
            {
                return Some(fields);
            }
            None
        })
    });
    let props = comp
        .props
        .iter()
        .map(|p| {
            let matched_rust_name = existing_fields
                .and_then(|fs| fs.iter().find(|f| f.name == p.name))
                .map(|f| {
                    if f.rust_name.is_empty() {
                        var_ident(&f.name)
                    } else {
                        sanitize_rust_ident(&f.rust_name)
                    }
                });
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
    ComponentSig {
        fn_name,
        props_struct_name,
        props,
        has_children: comp.has_children,
        has_props_alias: crate::emit_expr::component_has_props_alias(comp),
    }
}

fn flatten_resolved_type(
    ty: &TypeIR,
    cur_source: &str,
    raw: &HashMap<&str, HashMap<String, (TypeIR, &ModuleIR)>>,
    depth: usize,
) -> TypeIR {
    if depth > 12 {
        return ty.clone();
    }
    match ty {
        TypeIR::Named(name) => {
            if let Some((target, target_mod)) =
                raw.get(cur_source).and_then(|m| m.get(name.as_str()))
            {
                return flatten_resolved_type(
                    target,
                    target_mod.source_path.as_str(),
                    raw,
                    depth + 1,
                );
            }
            ty.clone()
        }
        TypeIR::Array(inner) => TypeIR::Array(Box::new(flatten_resolved_type(
            inner,
            cur_source,
            raw,
            depth + 1,
        ))),
        TypeIR::Option(inner) => TypeIR::Option(Box::new(flatten_resolved_type(
            inner,
            cur_source,
            raw,
            depth + 1,
        ))),
        TypeIR::Map(k, v) => TypeIR::Map(
            Box::new(flatten_resolved_type(k, cur_source, raw, depth + 1)),
            Box::new(flatten_resolved_type(v, cur_source, raw, depth + 1)),
        ),
        TypeIR::Tuple(items) => TypeIR::Tuple(
            items
                .iter()
                .map(|t| flatten_resolved_type(t, cur_source, raw, depth + 1))
                .collect(),
        ),
        TypeIR::Callback { params, ret } => TypeIR::Callback {
            params: params
                .iter()
                .map(|t| flatten_resolved_type(t, cur_source, raw, depth + 1))
                .collect(),
            ret: Box::new(flatten_resolved_type(ret, cur_source, raw, depth + 1)),
        },
        other => other.clone(),
    }
}

fn resolve_alias_in_def_module(
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
    ty: &TypeIR,
    depth: usize,
) -> TypeIR {
    if depth > 12 {
        return ty.clone();
    }
    match ty {
        TypeIR::Named(name) => index
            .resolved_type_aliases
            .get(def_module.source_path.as_str())
            .and_then(|m| m.get(name.as_str()))
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        TypeIR::Array(inner) => TypeIR::Array(Box::new(resolve_alias_in_def_module(
            index,
            def_module,
            inner,
            depth + 1,
        ))),
        TypeIR::Option(inner) => TypeIR::Option(Box::new(resolve_alias_in_def_module(
            index,
            def_module,
            inner,
            depth + 1,
        ))),
        TypeIR::Map(k, v) => TypeIR::Map(
            Box::new(resolve_alias_in_def_module(index, def_module, k, depth + 1)),
            Box::new(resolve_alias_in_def_module(index, def_module, v, depth + 1)),
        ),
        TypeIR::Tuple(items) => TypeIR::Tuple(
            items
                .iter()
                .map(|t| resolve_alias_in_def_module(index, def_module, t, depth + 1))
                .collect(),
        ),
        TypeIR::Callback { params, ret } => TypeIR::Callback {
            params: params
                .iter()
                .map(|t| resolve_alias_in_def_module(index, def_module, t, depth + 1))
                .collect(),
            ret: Box::new(resolve_alias_in_def_module(
                index,
                def_module,
                ret,
                depth + 1,
            )),
        },
        other => other.clone(),
    }
}

fn resolve_params_in_def_module(
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
    params: &[rusty_ir::ParamIR],
) -> Vec<rusty_ir::ParamIR> {
    params
        .iter()
        .map(|p| rusty_ir::ParamIR {
            ty: p
                .ty
                .as_ref()
                .map(|t| resolve_alias_in_def_module(index, def_module, t, 0)),
            ..p.clone()
        })
        .collect()
}

fn register_type_def_in_ctx(
    ctx: &mut CodegenCtx,
    alias: &str,
    td: &TypeDef,
    path: String,
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
) {
    match td {
        TypeDef::Struct { fields, .. } => {
            let tid = type_ident(alias);
            ctx.type_aliases.remove(alias);
            ctx.type_aliases.remove(&tid);
            let infos: Vec<StructFieldInfo> = fields
                .iter()
                .map(|f| StructFieldInfo {
                    js_name: f.name.clone(),
                    rust_name: if f.rust_name.is_empty() {
                        var_ident(&f.name)
                    } else {
                        sanitize_rust_ident(&f.rust_name)
                    },
                    ty: resolve_alias_in_def_module(index, def_module, &f.ty, 0),
                    optional: f.optional,
                })
                .collect();
            ctx.struct_fields.insert(alias.to_string(), infos.clone());
            ctx.struct_fields.insert(tid.clone(), infos);
            ctx.type_paths.insert(alias.to_string(), path.clone());
            ctx.type_paths.insert(tid, path);
        }
        TypeDef::Enum { .. } => {
            let tid = type_ident(alias);
            ctx.type_aliases.remove(alias);
            ctx.type_aliases.remove(&tid);
            ctx.enum_names.insert(alias.to_string());
            ctx.enum_names.insert(tid.clone());
            ctx.type_paths.insert(alias.to_string(), path.clone());
            ctx.type_paths.insert(tid, path);
        }
        TypeDef::Alias { target, .. } => {
            let tid = type_ident(alias);
            ctx.struct_fields.remove(alias);
            ctx.struct_fields.remove(&tid);
            ctx.enum_names.remove(alias);
            ctx.enum_names.remove(&tid);
            ctx.class_names.remove(alias);
            ctx.class_names.remove(&tid);
            let resolved = resolve_alias_in_def_module(index, def_module, target, 0);
            ctx.type_aliases.insert(alias.to_string(), resolved.clone());
            ctx.type_aliases.insert(tid.clone(), resolved);
            ctx.type_paths.insert(alias.to_string(), path.clone());
            ctx.type_paths.insert(tid, path);
        }
    }
}

fn register_class_in_ctx(
    ctx: &mut CodegenCtx,
    alias: &str,
    cls: &ClassDefIR,
    path: String,
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
) {
    let tid = type_ident(alias);
    ctx.type_aliases.remove(alias);
    ctx.type_aliases.remove(&tid);
    ctx.class_names.insert(alias.to_string());
    ctx.class_names.insert(tid.clone());
    if let Some(sup) = &cls.super_class {
        ctx.class_super.insert(alias.to_string(), sup.clone());
        ctx.class_super.insert(tid.clone(), sup.clone());
    }
    ctx.class_defs.insert(alias.to_string(), cls.clone());
    ctx.class_defs.insert(tid.clone(), cls.clone());
    let mut infos: Vec<StructFieldInfo> = cls
        .fields
        .iter()
        .map(|f| StructFieldInfo {
            js_name: f.name.clone(),
            rust_name: if f.rust_name.is_empty() {
                var_ident(&f.name)
            } else {
                sanitize_rust_ident(&f.rust_name)
            },
            ty: resolve_alias_in_def_module(index, def_module, &f.ty, 0),
            optional: matches!(f.ty, TypeIR::Option(_)),
        })
        .collect();
    if cls
        .super_class
        .as_deref()
        .is_some_and(crate::emit_types::is_react_component_super)
        && !cls.fields.iter().any(|f| f.name == "props")
    {
        infos.push(StructFieldInfo {
            js_name: "props".to_string(),
            rust_name: "props".to_string(),
            ty: TypeIR::JsonValue,
            optional: false,
        });
    }
    ctx.struct_fields.insert(alias.to_string(), infos.clone());
    ctx.struct_fields.insert(tid.clone(), infos);
    let ctor_params = resolve_params_in_def_module(index, def_module, &cls.constructor_params);
    ctx.class_ctor_params
        .insert(alias.to_string(), ctor_params.clone());
    ctx.class_ctor_params.insert(tid.clone(), ctor_params);
    for m in &cls.methods {
        let sig = HelperSig {
            params: resolve_params_in_def_module(index, def_module, &m.params),
            return_type: m
                .return_type
                .as_ref()
                .map(|t| resolve_alias_in_def_module(index, def_module, t, 0)),
        };
        ctx.class_method_sigs
            .insert((alias.to_string(), m.name.clone()), sig.clone());
        ctx.class_method_sigs
            .insert((alias.to_string(), var_ident(&m.name)), sig.clone());
        ctx.class_method_sigs
            .insert((tid.clone(), m.name.clone()), sig.clone());
        ctx.class_method_sigs
            .insert((tid.clone(), var_ident(&m.name)), sig);
    }
    ctx.type_paths.insert(alias.to_string(), path.clone());
    ctx.type_paths.insert(tid, path);
}

fn register_const_in_ctx(
    ctx: &mut CodegenCtx,
    alias: &str,
    c: &LocalBindingIR,
    path: String,
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
) {
    let snake = var_ident(alias);
    let explicit_ty =
        c.ty.as_ref()
            .map(|t| resolve_alias_in_def_module(index, def_module, t, 0));
    let inferred_ty = explicit_ty
        .or_else(|| crate::emit_types::infer_const_type(&c.init, ctx))
        .or_else(|| {
            crate::emit_expr::infer_expr_type(&c.init, ctx, &crate::emit_expr::Scope::new())
        })
        .map(|t| resolve_alias_in_def_module(index, def_module, &t, 0))
        .or(Some(TypeIR::JsonValue));
    ctx.constants
        .insert(alias.to_string(), (path.clone(), inferred_ty.clone()));
    ctx.constants
        .insert(snake.clone(), (path.clone(), inferred_ty));
    ctx.const_paths.insert(alias.to_string(), path.clone());
    ctx.const_paths.insert(snake, path);
}

fn register_helper_in_ctx(
    ctx: &mut CodegenCtx,
    alias: &str,
    h: &HelperFnIR,
    path: String,
    index: &ModuleIndex<'_>,
    def_module: &ModuleIR,
) {
    let snake = var_ident(alias);
    ctx.helpers.insert(alias.to_string(), snake.clone());
    ctx.helpers.insert(snake.clone(), snake.clone());
    if h.is_async {
        ctx.async_helpers.insert(path.clone());
    }
    ctx.helper_paths.insert(alias.to_string(), path.clone());
    ctx.helper_paths.insert(snake.clone(), path);
    let sig = HelperSig {
        params: resolve_params_in_def_module(index, def_module, &h.params),
        return_type: h
            .return_type
            .as_ref()
            .map(|t| resolve_alias_in_def_module(index, def_module, t, 0)),
    };
    ctx.helper_sigs.insert(alias.to_string(), sig.clone());
    ctx.helper_sigs.insert(snake.clone(), sig);
    if h.takes_cx {
        ctx.custom_hooks.insert(alias.to_string());
        ctx.custom_hooks.insert(snake);
    }
}

fn register_context_in_ctx(ctx: &mut CodegenCtx, alias: &str, c: &ContextDefIR, path: String) {
    ctx.contexts.insert(alias.to_string(), c.clone());
    ctx.context_paths.insert(alias.to_string(), path);
}

/// Collect every bare `Ident` referenced anywhere inside `expr`, bounded by `depth`.
/// Used to find symbols that parameter default values mention so those symbols can be
/// registered in importing modules (default expressions are inlined at call sites).
fn collect_expr_ident_refs(expr: &rusty_ir::ExprIR, out: &mut Vec<String>, depth: usize) {
    if depth > 8 {
        return;
    }
    use rusty_ir::ExprIR;
    match expr {
        ExprIR::Ident(name) => out.push(name.clone()),
        ExprIR::Member { object, .. } | ExprIR::Spread(object) => {
            collect_expr_ident_refs(object, out, depth + 1)
        }
        ExprIR::Index { object, index } => {
            collect_expr_ident_refs(object, out, depth + 1);
            collect_expr_ident_refs(index, out, depth + 1);
        }
        ExprIR::Binary { left, right, .. } => {
            collect_expr_ident_refs(left, out, depth + 1);
            collect_expr_ident_refs(right, out, depth + 1);
        }
        ExprIR::Unary { operand, .. } => collect_expr_ident_refs(operand, out, depth + 1),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
            ..
        } => {
            collect_expr_ident_refs(test, out, depth + 1);
            collect_expr_ident_refs(consequent, out, depth + 1);
            collect_expr_ident_refs(alternate, out, depth + 1);
        }
        ExprIR::Template(parts) => {
            for part in parts {
                if let rusty_ir::TemplatePart::Expr(e) = part {
                    collect_expr_ident_refs(e, out, depth + 1);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                let e = match item {
                    rusty_ir::SpreadItem::Item(e) | rusty_ir::SpreadItem::Spread(e) => e,
                };
                collect_expr_ident_refs(e, out, depth + 1);
            }
        }
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            if let Some(s) = spread {
                collect_expr_ident_refs(s, out, depth + 1);
            }
            for s in extra_spreads {
                collect_expr_ident_refs(s, out, depth + 1);
            }
            for f in fields {
                collect_expr_ident_refs(&f.value, out, depth + 1);
            }
            for (k, v) in computed_fields {
                collect_expr_ident_refs(k, out, depth + 1);
                collect_expr_ident_refs(v, out, depth + 1);
            }
        }
        ExprIR::Call { callee, args, .. } | ExprIR::New { callee, args, .. } => {
            collect_expr_ident_refs(callee, out, depth + 1);
            for a in args {
                collect_expr_ident_refs(a, out, depth + 1);
            }
        }
        ExprIR::InstanceOf { expr, .. } => collect_expr_ident_refs(expr, out, depth + 1),
        ExprIR::MethodCall { receiver, args, .. } => {
            collect_expr_ident_refs(receiver, out, depth + 1);
            for a in args {
                collect_expr_ident_refs(a, out, depth + 1);
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            for p in params {
                if let Some(def) = &p.default_value {
                    collect_expr_ident_refs(def, out, depth + 1);
                }
            }
            match body {
                rusty_ir::ArrowBody::Expr(e) => collect_expr_ident_refs(e, out, depth + 1),
                rusty_ir::ArrowBody::Block(stmts) => collect_stmt_ident_refs(stmts, out, depth + 1),
            }
        }
        ExprIR::Await(inner) => collect_expr_ident_refs(inner, out, depth + 1),
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            collect_expr_ident_refs(url, out, depth + 1);
            if let Some(h) = headers {
                collect_expr_ident_refs(h, out, depth + 1);
            }
            if let Some(b) = body {
                collect_expr_ident_refs(b, out, depth + 1);
            }
        }
        ExprIR::OptionalChain { object, op, .. } => {
            collect_expr_ident_refs(object, out, depth + 1);
            match op {
                rusty_ir::OptionalChainOp::Index(e) => collect_expr_ident_refs(e, out, depth + 1),
                rusty_ir::OptionalChainOp::Call(args)
                | rusty_ir::OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        collect_expr_ident_refs(a, out, depth + 1);
                    }
                }
                rusty_ir::OptionalChainOp::Member(_) => {}
            }
        }
        ExprIR::Update { target, .. } => collect_expr_ident_refs(target, out, depth + 1),
        ExprIR::Delete(inner) => collect_expr_ident_refs(inner, out, depth + 1),
        ExprIR::Assign { target, value, .. } => {
            collect_expr_ident_refs(target, out, depth + 1);
            collect_expr_ident_refs(value, out, depth + 1);
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                collect_expr_ident_refs(a, out, depth + 1);
            }
        }
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::Jsx(_)
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => {}
    }
}

fn collect_stmt_ident_refs(stmts: &[rusty_ir::StmtIR], out: &mut Vec<String>, depth: usize) {
    if depth > 8 {
        return;
    }
    for stmt in stmts {
        match stmt {
            rusty_ir::StmtIR::Let { init, .. } => collect_expr_ident_refs(init, out, depth + 1),
            rusty_ir::StmtIR::Assign { target, value, .. } => {
                collect_expr_ident_refs(target, out, depth + 1);
                collect_expr_ident_refs(value, out, depth + 1);
            }
            rusty_ir::StmtIR::Expr(e) => collect_expr_ident_refs(e, out, depth + 1),
            rusty_ir::StmtIR::Return(Some(e)) | rusty_ir::StmtIR::Throw(e) => {
                collect_expr_ident_refs(e, out, depth + 1)
            }
            rusty_ir::StmtIR::Return(None) => {}
            rusty_ir::StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                collect_expr_ident_refs(test, out, depth + 1);
                collect_stmt_ident_refs(consequent, out, depth + 1);
                if let Some(alt) = alternate {
                    collect_stmt_ident_refs(alt, out, depth + 1);
                }
            }
            rusty_ir::StmtIR::While { test, body } => {
                collect_expr_ident_refs(test, out, depth + 1);
                collect_stmt_ident_refs(body, out, depth + 1);
            }
            rusty_ir::StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                if let Some(i) = init {
                    collect_stmt_ident_refs(std::slice::from_ref(i), out, depth + 1);
                }
                if let Some(t) = test {
                    collect_expr_ident_refs(t, out, depth + 1);
                }
                if let Some(u) = update {
                    collect_stmt_ident_refs(std::slice::from_ref(u), out, depth + 1);
                }
                collect_stmt_ident_refs(body, out, depth + 1);
            }
            rusty_ir::StmtIR::ForOf { iterable, body, .. } => {
                collect_expr_ident_refs(iterable, out, depth + 1);
                collect_stmt_ident_refs(body, out, depth + 1);
            }
            rusty_ir::StmtIR::Switch {
                discriminant,
                cases,
                ..
            } => {
                collect_expr_ident_refs(discriminant, out, depth + 1);
                for case in cases {
                    if let Some(t) = &case.test {
                        collect_expr_ident_refs(t, out, depth + 1);
                    }
                    collect_stmt_ident_refs(&case.body, out, depth + 1);
                }
            }
            rusty_ir::StmtIR::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                collect_stmt_ident_refs(try_body, out, depth + 1);
                collect_stmt_ident_refs(catch_body, out, depth + 1);
                collect_stmt_ident_refs(finally_body, out, depth + 1);
            }
            rusty_ir::StmtIR::Break
            | rusty_ir::StmtIR::Continue
            | rusty_ir::StmtIR::PreventDefault
            | rusty_ir::StmtIR::NativeRust(_) => {}
        }
    }
}

/// Register every symbol referenced by a helper's parameter default values into `ctx`,
/// resolved from the helper's defining module. Without this, defaults such as
/// `(v: ViewState = viewState())` are inlined verbatim at foreign call sites and the
/// referenced module-local symbol fails with E0425 ("cannot find function/value").
fn register_helper_default_refs(
    ctx: &mut CodegenCtx,
    h: &HelperFnIR,
    def_module: &ModuleIR,
    index: &ModuleIndex<'_>,
    visited: &mut HashSet<(String, String)>,
) {
    let param_names: HashSet<&str> = h.params.iter().map(|p| p.name.as_str()).collect();
    let mut idents = Vec::new();
    for p in &h.params {
        if let Some(def) = &p.default_value {
            collect_expr_ident_refs(def, &mut idents, 0);
        }
    }
    let mut seen = HashSet::new();
    for ident in idents {
        if !seen.insert(ident.clone()) || param_names.contains(ident.as_str()) {
            continue;
        }
        register_default_arg_ref(ctx, def_module.source_path.as_str(), &ident, index, visited);
    }
}

fn register_default_arg_ref(
    ctx: &mut CodegenCtx,
    def_source: &str,
    name: &str,
    index: &ModuleIndex<'_>,
    visited: &mut HashSet<(String, String)>,
) {
    if name.is_empty() || !visited.insert((def_source.to_string(), name.to_string())) {
        return;
    }
    for sym in index.resolve_exports(def_source, name) {
        let path = format!("{}::{}", sym.mod_path_str, sym.rust_name);
        match sym.kind {
            SymbolKind::Helper => {
                if let Some(h) = sym.module.helpers.iter().find(|x| x.name == sym.js_name) {
                    register_helper_in_ctx(ctx, name, h, path, index, sym.module);
                    register_helper_default_refs(ctx, h, sym.module, index, visited);
                }
            }
            SymbolKind::Const => {
                if let Some(c) = sym.module.constants.iter().find(|x| x.name == sym.js_name) {
                    register_const_in_ctx(ctx, name, c, path, index, sym.module);
                }
            }
            SymbolKind::Context => {
                if let Some(c) = sym.module.contexts.iter().find(|x| x.name == sym.js_name) {
                    let default_path =
                        format!("{}::default_{}", sym.mod_path_str, var_ident(&sym.js_name));
                    register_context_in_ctx(ctx, name, c, default_path);
                }
            }
            SymbolKind::Type | SymbolKind::Class | SymbolKind::Component => {
                register_symbol_in_ctx(ctx, name, &sym, path, None, index, visited);
            }
        }
    }
}

fn register_symbol_in_ctx(
    ctx: &mut CodegenCtx,
    local_alias: &str,
    sym: &ResolvedSymbol<'_>,
    rust_path: String,
    props_path: Option<String>,
    index: &ModuleIndex<'_>,
    default_refs_visited: &mut HashSet<(String, String)>,
) {
    match sym.kind {
        SymbolKind::Type => {
            if let Some(td) = sym.module.types.iter().find(|td| match td {
                TypeDef::Struct { name, .. }
                | TypeDef::Enum { name, .. }
                | TypeDef::Alias { name, .. } => name == &sym.js_name,
            }) {
                register_type_def_in_ctx(ctx, local_alias, td, rust_path, index, sym.module);
            }
        }
        SymbolKind::Class => {
            if let Some(cls) = sym.module.classes.iter().find(|c| c.name == sym.js_name) {
                register_class_in_ctx(ctx, local_alias, cls, rust_path, index, sym.module);
            }
        }
        SymbolKind::Const => {
            if let Some(c) = sym.module.constants.iter().find(|c| c.name == sym.js_name) {
                register_const_in_ctx(ctx, local_alias, c, rust_path, index, sym.module);
            }
        }
        SymbolKind::Helper => {
            if let Some(h) = sym.module.helpers.iter().find(|h| h.name == sym.js_name) {
                register_helper_in_ctx(ctx, local_alias, h, rust_path, index, sym.module);
                // Parameter defaults are inlined verbatim at call sites in other
                // modules; register the symbols they mention so those references
                // resolve to qualified paths instead of bare E0425 names.
                register_helper_default_refs(ctx, h, sym.module, index, default_refs_visited);
            }
        }
        SymbolKind::Context => {
            if let Some(c) = sym.module.contexts.iter().find(|c| c.name == sym.js_name) {
                register_context_in_ctx(ctx, local_alias, c, rust_path);
            }
        }
        SymbolKind::Component => {
            if let Some(comp) = sym.module.components.iter().find(|c| c.name == sym.js_name) {
                let sig = build_component_sig(comp, sym.module, sym.props_struct.clone());
                ctx.component_sigs.insert(local_alias.to_string(), sig);
                ctx.component_paths
                    .insert(local_alias.to_string(), (rust_path, props_path.clone()));
                if let (Some(def_props), Some(pp)) = (&sym.props_struct, props_path)
                    && let Some(td) = sym.module.types.iter().find(|td| {
                        matches!(td, TypeDef::Struct { name, .. } if name == def_props || type_ident(name) == *def_props)
                    })
                {
                    let props_alias = alias_props_rust_name(local_alias);
                    register_type_def_in_ctx(ctx, &props_alias, td, pp, index, sym.module);
                }
            }
        }
    }
}

fn collect_symbol_inline_structs(
    sym: &ResolvedSymbol<'_>,
    out: &mut BTreeMap<String, Vec<FieldDef>>,
) {
    match sym.kind {
        SymbolKind::Type => {
            if let Some(td) = sym.module.types.iter().find(|td| match td {
                TypeDef::Struct { name, .. }
                | TypeDef::Enum { name, .. }
                | TypeDef::Alias { name, .. } => name == &sym.js_name,
            }) {
                match td {
                    TypeDef::Struct { fields, .. } => {
                        for f in fields {
                            collect_inline_structs_from_type(&f.ty, out);
                        }
                    }
                    TypeDef::Alias { target, .. } => {
                        collect_inline_structs_from_type(target, out);
                    }
                    TypeDef::Enum { .. } => {}
                }
            }
        }
        SymbolKind::Class => {
            if let Some(cls) = sym.module.classes.iter().find(|c| c.name == sym.js_name) {
                for f in &cls.fields {
                    collect_inline_structs_from_type(&f.ty, out);
                }
                for p in &cls.constructor_params {
                    if let Some(t) = &p.ty {
                        collect_inline_structs_from_type(t, out);
                    }
                }
                for m in &cls.methods {
                    for p in &m.params {
                        if let Some(t) = &p.ty {
                            collect_inline_structs_from_type(t, out);
                        }
                    }
                    if let Some(rt) = &m.return_type {
                        collect_inline_structs_from_type(rt, out);
                    }
                }
            }
        }
        SymbolKind::Helper => {
            if let Some(h) = sym.module.helpers.iter().find(|h| h.name == sym.js_name) {
                for p in &h.params {
                    if let Some(t) = &p.ty {
                        collect_inline_structs_from_type(t, out);
                    }
                }
                if let Some(rt) = &h.return_type {
                    collect_inline_structs_from_type(rt, out);
                }
            }
        }
        SymbolKind::Const => {
            if let Some(c) = sym.module.constants.iter().find(|c| c.name == sym.js_name)
                && let Some(t) = &c.ty
            {
                collect_inline_structs_from_type(t, out);
            }
        }
        SymbolKind::Component => {
            if let Some(comp) = sym.module.components.iter().find(|c| c.name == sym.js_name) {
                for p in &comp.props {
                    collect_inline_structs_from_type(&p.ty, out);
                }
            }
        }
        SymbolKind::Context => {
            if let Some(c) = sym.module.contexts.iter().find(|c| c.name == sym.js_name) {
                collect_inline_structs_from_type(&c.value_type, out);
            }
        }
    }
}

/// Choose the defining module for an ambiguously-named type by directory proximity:
/// the candidate whose `mod_path` shares the longest leading segment run with the
/// referencing module wins, but only when that winner is unique and shares at least
/// one segment (otherwise the reference is left unresolved, as before).
fn pick_proximate_candidate<'a>(
    module_path: &[String],
    cands: &'a [ResolvedSymbol<'a>],
) -> Option<&'a ResolvedSymbol<'a>> {
    let mut best: Option<(usize, &ResolvedSymbol<'a>)> = None;
    let mut tied = false;
    for cand in cands {
        let score = module_path
            .iter()
            .zip(cand.module.mod_path.iter())
            .take_while(|(a, b)| a == b)
            .count();
        match best {
            None => best = Some((score, cand)),
            Some((best_score, best_cand)) => match score.cmp(&best_score) {
                std::cmp::Ordering::Greater => {
                    best = Some((score, cand));
                    tied = false;
                }
                std::cmp::Ordering::Equal => {
                    if best_cand.mod_path_str != cand.mod_path_str {
                        tied = true;
                    }
                }
                std::cmp::Ordering::Less => {}
            },
        }
    }
    let (score, winner) = best?;
    if score >= 1 && !tied {
        Some(winner)
    } else {
        None
    }
}

/// Record `use` imports (and field metadata) for inline structs reachable from a
/// cross-module symbol's signature. Inline structs are emitted privately in their
/// defining module, so referencing modules must import them by qualified path;
/// without this the references fail with E0425 ("cannot find type InlineX").
fn record_symbol_inline_imports(
    ctx: &mut CodegenCtx,
    use_entries: &mut BTreeMap<(bool, String), UseEntry>,
    local_type_names: &HashSet<String>,
    sym: &ResolvedSymbol<'_>,
    shared_inlines: &BTreeMap<String, Vec<FieldDef>>,
    private_inlines: &BTreeMap<String, Vec<FieldDef>>,
) {
    let mut sym_inlines = BTreeMap::new();
    collect_symbol_inline_structs(sym, &mut sym_inlines);
    for (inline_name, fields) in &sym_inlines {
        if !shared_inlines.contains_key(inline_name) && !private_inlines.contains_key(inline_name) {
            let target_inline = format!("{}::{inline_name}", sym.mod_path_str);
            record_use(
                use_entries,
                local_type_names,
                false,
                inline_name.clone(),
                target_inline,
                None,
                false,
            );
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
            ctx.struct_fields
                .entry(inline_name.clone())
                .or_insert(infos);
        }
    }
    if sym.kind == SymbolKind::Type {
        let sym_boxed = compute_boxed_recursive_fields(&sym.module.types, &sym_inlines);
        ctx.boxed_fields.extend(sym_boxed);
    }
}

fn emit_single_module(
    app: &AppIR,
    module: &ModuleIR,
    index: &ModuleIndex<'_>,
    shared_inlines: &BTreeMap<String, Vec<FieldDef>>,
    child_mod_names: &HashSet<String>,
) -> String {
    let mut struct_fields = HashMap::new();
    register_builtin_struct_fields(&mut struct_fields);
    for (name, fields) in shared_inlines {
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

    let mut mod_inlines = BTreeMap::new();
    collect_inline_structs_from_module(module, &mut mod_inlines);
    let private_inlines: BTreeMap<String, Vec<FieldDef>> = mod_inlines
        .into_iter()
        .filter(|(name, _)| !shared_inlines.contains_key(name))
        .collect();
    for (name, fields) in &private_inlines {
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

    let mut shaders = HashMap::new();
    for shader in &app.shaders {
        let rust_const = type_ident(&shader.const_name);
        shaders.insert(shader.const_name.clone(), rust_const.clone());
        shaders.insert(rust_const.clone(), rust_const);
    }

    let mut callback_types = index.all_callback_types.clone();
    callback_types.extend(crate::emit_types::collect_callback_types_from_defs(
        &module.types,
    ));

    let mut all_mod_inlines = shared_inlines.clone();
    for (name, fields) in &private_inlines {
        all_mod_inlines
            .entry(name.clone())
            .or_insert_with(|| fields.clone());
    }
    let boxed_fields = compute_boxed_recursive_fields(&module.types, &all_mod_inlines);

    let mut ctx = CodegenCtx {
        struct_fields,
        enum_names: HashSet::new(),
        class_names: HashSet::new(),
        class_super: HashMap::new(),
        class_defs: HashMap::new(),
        type_aliases: HashMap::new(),
        callback_types,
        boxed_fields,
        external_icon_imports: HashMap::new(),
        constants: HashMap::new(),
        mutable_consts: HashMap::new(),
        helpers: HashMap::new(),
        helper_sigs: HashMap::new(),
        class_ctor_params: HashMap::new(),
        class_method_sigs: HashMap::new(),
        custom_hooks: HashSet::new(),
        contexts: HashMap::new(),
        shaders,
        has_css_rules: !app.stylesheet.rules.is_empty(),
        component_sigs: HashMap::new(),
        module_mode: true,
        const_paths: HashMap::new(),
        helper_paths: HashMap::new(),
        context_paths: HashMap::new(),
        component_paths: HashMap::new(),
        type_paths: HashMap::new(),
        async_helpers: HashSet::new(),
    };

    // Seed unambiguous cross-module type aliases so `resolve_alias` can resolve
    // parameter/field alias targets without letting ambiguous or conflicting names
    // poison real structs, enums, or classes.
    let local_non_alias_types: HashSet<String> = module
        .types
        .iter()
        .filter_map(|td| match td {
            TypeDef::Struct { name, .. } | TypeDef::Enum { name, .. } => Some(name),
            TypeDef::Alias { .. } => None,
        })
        .chain(module.classes.iter().map(|c| &c.name))
        .flat_map(|name| [name.clone(), type_ident(name)])
        .collect();
    let mut seed_sources: Vec<(&&str, &&ModuleIR)> = index.by_source.iter().collect();
    seed_sources.sort_by_key(|(k, _)| **k);
    for (_, m) in seed_sources {
        for td in &m.types {
            if let TypeDef::Alias { name, target, .. } = td
                && !local_non_alias_types.contains(name)
                && !local_non_alias_types.contains(&type_ident(name))
                && index.unambiguous_types.get(name).is_some_and(|sym| {
                    sym.kind == SymbolKind::Type && sym.module.source_path == m.source_path
                })
            {
                let resolved = resolve_alias_in_def_module(index, m, target, 0);
                ctx.type_aliases
                    .entry(name.clone())
                    .or_insert_with(|| resolved.clone());
                ctx.type_aliases
                    .entry(type_ident(name))
                    .or_insert(resolved);
            }
        }
    }

    // Tracks (defining source, symbol name) pairs already pulled in through parameter
    // default values so chained defaults terminate.
    let mut default_refs_visited: HashSet<(String, String)> = HashSet::new();

    // Priority 1: unambiguous globally exported symbols from other modules (qualified paths).
    // Iteration is sorted so registration order (and any conflict resolution) is deterministic.
    let mut p1_types: Vec<(&String, &ResolvedSymbol<'_>)> =
        index.unambiguous_types.iter().collect();
    p1_types.sort_by(|a, b| a.0.cmp(b.0));
    let mut p1_values: Vec<(&String, &ResolvedSymbol<'_>)> =
        index.unambiguous_values.iter().collect();
    p1_values.sort_by(|a, b| a.0.cmp(b.0));
    let mut deferred_p1_inlines: Vec<&ResolvedSymbol<'_>> = Vec::new();
    for (name, sym) in p1_types {
        if sym.module.source_path == module.source_path {
            continue;
        }
        let path = format!("{}::{}", sym.mod_path_str, sym.rust_name);
        register_symbol_in_ctx(
            &mut ctx,
            name,
            sym,
            path,
            None,
            index,
            &mut default_refs_visited,
        );
        deferred_p1_inlines.push(sym);
    }
    for (name, sym) in p1_values {
        if sym.module.source_path == module.source_path {
            continue;
        }
        let path = format!("{}::{}", sym.mod_path_str, sym.rust_name);
        let props_path = sym
            .props_struct
            .as_ref()
            .map(|p| format!("{}::{p}", sym.mod_path_str));
        register_symbol_in_ctx(
            &mut ctx,
            name,
            sym,
            path,
            props_path,
            index,
            &mut default_refs_visited,
        );
        deferred_p1_inlines.push(sym);
    }

    // Priority 1.5: type/class names defined by several modules cannot use the
    // unambiguous fallback, but contextual annotations still name them (e.g. an
    // inferred callback parameter typed `Tile`). When exactly one candidate lives
    // in a directory subtree shared with this module, qualify to it instead of
    // leaving the reference unresolved (E0425). Ties are left alone on purpose.
    let mut amb_names: Vec<(&String, &Vec<ResolvedSymbol<'_>>)> =
        index.ambiguous_types.iter().collect();
    amb_names.sort_by_key(|(name, _)| (*name).clone());
    for (name, cands) in amb_names {
        if cands
            .iter()
            .any(|c| c.module.source_path == module.source_path)
        {
            continue;
        }
        let Some(best) = pick_proximate_candidate(&module.mod_path, cands) else {
            continue;
        };
        let path = format!("{}::{}", best.mod_path_str, best.rust_name);
        register_symbol_in_ctx(
            &mut ctx,
            name,
            best,
            path,
            None,
            index,
            &mut default_refs_visited,
        );
        deferred_p1_inlines.push(best);
    }

    // Collect local Rust names so imports/re-exports never collide with local items or child mods.
    let mut local_type_names: HashSet<String> = child_mod_names.clone();
    let mut local_value_names: HashSet<String> = HashSet::new();
    for td in &module.types {
        let name = match td {
            TypeDef::Struct { name, .. }
            | TypeDef::Enum { name, .. }
            | TypeDef::Alias { name, .. } => name,
        };
        local_type_names.insert(type_ident(name));
    }
    for name in private_inlines.keys() {
        local_type_names.insert(name.clone());
    }
    for cls in &module.classes {
        local_type_names.insert(type_ident(&cls.name));
    }
    for comp in &module.components {
        local_value_names.insert(component_fn_name(&comp.name));
        if let Some((props_rust, _)) = module_props_struct_info(module, comp) {
            local_type_names.insert(props_rust);
        }
    }
    for c in &module.constants {
        local_value_names.insert(const_fn_name(&c.name));
    }
    for ctx_def in &module.contexts {
        local_value_names.insert(format!("default_{}", var_ident(&ctx_def.name)));
    }
    for h in &module.helpers {
        local_value_names.insert(var_ident(&h.name));
    }

    // Priority 2: explicit imports (following transitive barrel re-exports).
    let mut use_entries: BTreeMap<(bool, String), UseEntry> = BTreeMap::new();
    for imp in &module.imports {
        let Some(target_source) = imp.resolved_module.as_deref() else {
            if imp.source == "lucide-react" || imp.source.starts_with("lucide-react/") {
                for spec in &imp.specifiers {
                    if !spec.is_type && spec.imported != "*" {
                        ctx.external_icon_imports
                            .insert(spec.local.clone(), spec.imported.clone());
                    }
                }
            } else if imp.source == "idb-keyval" {
                for spec in &imp.specifiers {
                    if !spec.is_type && spec.imported != "*" {
                        let target_path = match spec.imported.as_str() {
                            "get" => "rusty_runtime::storage::idb_get",
                            "set" => "rusty_runtime::storage::idb_set",
                            "del" => "rusty_runtime::storage::idb_del",
                            "keys" => "rusty_runtime::storage::idb_keys",
                            "clear" => "rusty_runtime::storage::idb_clear",
                            _ => continue,
                        };
                        let local_snake = var_ident(&spec.local);
                        if local_value_names.contains(&local_snake) {
                            continue;
                        }
                        ctx.helpers.insert(spec.local.clone(), local_snake.clone());
                        ctx.helpers.insert(local_snake.clone(), local_snake.clone());
                        ctx.helper_paths
                            .insert(spec.local.clone(), target_path.to_string());
                        ctx.helper_paths
                            .insert(local_snake, target_path.to_string());
                        ctx.async_helpers.insert(target_path.to_string());
                    }
                }
            }
            continue;
        };
        let Some(target_mod) = index.by_source.get(target_source).copied() else {
            continue;
        };
        let target_mp = mod_path_str(&target_mod.mod_path);

        for spec in &imp.specifiers {
            if spec.imported == "*" {
                let ns_alias = var_ident(&spec.local);
                record_use(
                    &mut use_entries,
                    &local_type_names,
                    false,
                    ns_alias.clone(),
                    target_mp.clone(),
                    Some(ns_alias),
                    false,
                );
                continue;
            }

            let resolved = index.resolve_exports(target_source, &spec.imported);
            for sym in resolved {
                if sym.module.source_path == module.source_path {
                    continue;
                }
                let local_rust = alias_rust_name(sym.kind, &spec.local);
                let is_value = sym.kind.is_value_ns();
                let target_item = format!("{}::{}", sym.mod_path_str, sym.rust_name);
                let alias = if local_rust != sym.rust_name {
                    Some(local_rust.clone())
                } else {
                    None
                };
                let blocked = if is_value {
                    &local_value_names
                } else {
                    &local_type_names
                };
                let imported_ok = record_use(
                    &mut use_entries,
                    blocked,
                    is_value,
                    local_rust.clone(),
                    target_item.clone(),
                    alias,
                    false,
                );
                let call_path = if imported_ok {
                    local_rust
                } else if blocked.contains(&alias_rust_name(sym.kind, &spec.local)) {
                    // Local item with same Rust name wins; do not overwrite in ctx.
                    continue;
                } else {
                    target_item
                };

                let props_path = sym.props_struct.as_ref().map(|def_props| {
                    let local_props = if spec.imported == "default" || spec.local != spec.imported {
                        alias_props_rust_name(&spec.local)
                    } else {
                        def_props.clone()
                    };
                    let props_target = format!("{}::{def_props}", sym.mod_path_str);
                    let props_alias = if local_props != *def_props {
                        Some(local_props.clone())
                    } else {
                        None
                    };
                    let ok = record_use(
                        &mut use_entries,
                        &local_type_names,
                        false,
                        local_props.clone(),
                        props_target.clone(),
                        props_alias,
                        false,
                    );
                    if ok { local_props } else { props_target }
                });

                register_symbol_in_ctx(
                    &mut ctx,
                    &spec.local,
                    &sym,
                    call_path,
                    props_path,
                    index,
                    &mut default_refs_visited,
                );
                record_symbol_inline_imports(
                    &mut ctx,
                    &mut use_entries,
                    &local_type_names,
                    &sym,
                    shared_inlines,
                    &private_inlines,
                );
            }
        }
    }

    // Re-exports (`export { A as B } from "./..."` and `export * from "./..."`).
    for re in &module.re_exports {
        let Some(target_source) = re.resolved_module.as_deref() else {
            continue;
        };
        let Some(target_mod) = index.by_source.get(target_source).copied() else {
            continue;
        };
        let target_mp = mod_path_str(&target_mod.mod_path);

        if re.specifiers.is_empty() {
            for (exported_name, sym) in index.all_exports_of(target_source) {
                if sym.module.source_path == module.source_path {
                    continue;
                }
                emit_re_export_entry(
                    &mut use_entries,
                    &local_type_names,
                    &local_value_names,
                    &exported_name,
                    &sym,
                );
                record_symbol_inline_imports(
                    &mut ctx,
                    &mut use_entries,
                    &local_type_names,
                    &sym,
                    shared_inlines,
                    &private_inlines,
                );
            }
        } else {
            for (local_name, exported_name) in &re.specifiers {
                if local_name == "*" {
                    let ns_alias = var_ident(exported_name);
                    record_use(
                        &mut use_entries,
                        &local_type_names,
                        false,
                        ns_alias.clone(),
                        target_mp.clone(),
                        Some(ns_alias),
                        true,
                    );
                    continue;
                }
                for sym in index.resolve_exports(target_source, local_name) {
                    if sym.module.source_path == module.source_path {
                        continue;
                    }
                    let effective_exported = if exported_name == "default" {
                        &sym.js_name
                    } else {
                        exported_name
                    };
                    emit_re_export_entry(
                        &mut use_entries,
                        &local_type_names,
                        &local_value_names,
                        effective_exported,
                        &sym,
                    );
                    record_symbol_inline_imports(
                        &mut ctx,
                        &mut use_entries,
                        &local_type_names,
                        &sym,
                        shared_inlines,
                        &private_inlines,
                    );
                }
            }
        }
    }

    // Record inline-struct imports for the priority-1/1.5 symbols collected above.
    // Deferred until now so explicit imports and re-exports (which ran first) keep
    // precedence when the same inline name resolves from more than one module.
    for sym in deferred_p1_inlines {
        record_symbol_inline_imports(
            &mut ctx,
            &mut use_entries,
            &local_type_names,
            sym,
            shared_inlines,
            &private_inlines,
        );
    }

    // Priority 3: module's OWN local definitions — highest priority, unqualified Rust names!
    for td in &module.types {
        let name = match td {
            TypeDef::Struct { name, .. }
            | TypeDef::Enum { name, .. }
            | TypeDef::Alias { name, .. } => name,
        };
        register_type_def_in_ctx(&mut ctx, name, td, type_ident(name), index, module);
    }
    for cls in &module.classes {
        register_class_in_ctx(
            &mut ctx,
            &cls.name,
            cls,
            type_ident(&cls.name),
            index,
            module,
        );
    }
    for c in &module.constants {
        register_const_in_ctx(&mut ctx, &c.name, c, const_fn_name(&c.name), index, module);
    }
    for ctx_def in &module.contexts {
        register_context_in_ctx(
            &mut ctx,
            &ctx_def.name,
            ctx_def,
            format!("default_{}", var_ident(&ctx_def.name)),
        );
    }
    for h in &module.helpers {
        register_helper_in_ctx(&mut ctx, &h.name, h, var_ident(&h.name), index, module);
    }
    for comp in &module.components {
        let props_rust = module_props_struct_info(module, comp).map(|(rn, _)| rn);
        let sig = build_component_sig(comp, module, props_rust.clone());
        let fn_name = sig.fn_name.clone();
        if let Some(ref pr) = props_rust {
            ctx.type_paths.insert(pr.clone(), pr.clone());
        }
        ctx.component_sigs.insert(comp.name.clone(), sig);
        ctx.component_paths
            .insert(comp.name.clone(), (fn_name, props_rust));
    }
    ctx.mutable_consts = collect_mutated_consts(
        &module.constants,
        &module.helpers,
        &module.components,
        &module.classes,
    );

    // Emit header + imports + re-exports + module items.
    let mut sections = Vec::new();
    let mut header = vec![
        "use rusty_runtime::prelude::*;".to_string(),
        "#[allow(unused_imports)]\nuse crate::types::*;".to_string(),
    ];
    header.push("#[allow(unused_imports)]\nuse serde::{Deserialize, Serialize};".to_string());
    if !app.shaders.is_empty() {
        header.push("#[allow(unused_imports)]\nuse crate::shaders::*;".to_string());
    }
    sections.push(header.join("\n"));

    if !use_entries.is_empty() {
        let lines: Vec<String> = use_entries
            .values()
            .map(|entry| {
                let vis = if entry.is_pub { "pub use" } else { "use" };
                match &entry.alias {
                    Some(alias) => format!(
                        "#[allow(unused_imports)]\n{vis} {} as {alias};",
                        entry.target
                    ),
                    None => format!("#[allow(unused_imports)]\n{vis} {};", entry.target),
                }
            })
            .collect();
        sections.push(lines.join("\n"));
    }

    let props_with_children: HashSet<String> = module
        .components
        .iter()
        .filter(|c| c.has_children)
        .filter_map(|c| ctx.component_sigs.get(&c.name)?.props_struct_name.clone())
        .collect();

    let mut emitted_types: HashSet<String> = child_mod_names.clone();
    let mut emitted_values: HashSet<String> = HashSet::new();

    for td in &module.types {
        let (name, code) = emit_type_def(td, &ctx, &props_with_children);
        if emitted_types.insert(name) {
            sections.push(code);
        }
    }
    for (name, fields) in &private_inlines {
        if emitted_types.insert(name.clone()) {
            sections.push(emit_inline_struct_def(
                name,
                fields,
                &ctx.callback_types,
                &ctx.boxed_fields,
                &ctx,
            ));
        }
    }
    for comp in &module.components {
        let Some(sig) = ctx.component_sigs.get(&comp.name) else {
            continue;
        };
        let Some(props_name) = &sig.props_struct_name else {
            continue;
        };
        if emitted_types.contains(props_name) {
            continue;
        }
        if let Some((name, code)) = emit_props_struct(comp, sig, &ctx)
            && emitted_types.insert(name)
        {
            sections.push(code);
        }
    }
    for cls in &module.classes {
        let name = type_ident(&cls.name);
        if emitted_types.insert(name) {
            sections.push(emit_class_def(cls, &ctx));
        }
    }
    for c in &module.constants {
        let fn_name = const_fn_name(&c.name);
        if emitted_values.insert(fn_name) {
            sections.push(emit_const_fn(c, &ctx));
        }
    }
    for ctx_def in &module.contexts {
        let fn_name = format!("default_{}", var_ident(&ctx_def.name));
        if emitted_values.insert(fn_name) {
            sections.push(emit_context_def(ctx_def, &ctx));
        }
    }
    for h in &module.helpers {
        let fn_name = var_ident(&h.name);
        if emitted_values.insert(fn_name) {
            sections.push(emit_helper_fn(h, &ctx));
        }
    }
    for comp in &module.components {
        let fn_name = component_fn_name(&comp.name);
        if emitted_values.insert(fn_name) {
            sections.push(emit_component_fn(comp, &ctx));
        }
    }

    format!("{}\n", sections.join("\n\n"))
}

fn emit_re_export_entry(
    use_entries: &mut BTreeMap<(bool, String), UseEntry>,
    local_type_names: &HashSet<String>,
    local_value_names: &HashSet<String>,
    exported_name: &str,
    sym: &ResolvedSymbol<'_>,
) {
    let exported_rust = alias_rust_name(sym.kind, exported_name);
    let is_value = sym.kind.is_value_ns();
    let target_item = format!("{}::{}", sym.mod_path_str, sym.rust_name);
    let alias = if exported_rust != sym.rust_name {
        Some(exported_rust.clone())
    } else {
        None
    };
    let blocked = if is_value {
        local_value_names
    } else {
        local_type_names
    };
    record_use(
        use_entries,
        blocked,
        is_value,
        exported_rust,
        target_item,
        alias,
        true,
    );

    if let Some(def_props) = &sym.props_struct {
        let exported_props = if exported_name != sym.js_name {
            alias_props_rust_name(exported_name)
        } else {
            def_props.clone()
        };
        let props_target = format!("{}::{def_props}", sym.mod_path_str);
        let props_alias = if exported_props != *def_props {
            Some(exported_props.clone())
        } else {
            None
        };
        record_use(
            use_entries,
            local_type_names,
            false,
            exported_props,
            props_target,
            props_alias,
            true,
        );
    }
}
