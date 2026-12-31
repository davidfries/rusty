//! tsrs Phase 1: resolve TypeScript **type declarations** (type aliases, interfaces, string-literal
//! unions / enums, `z.infer<...>` shapes) into [`rusty_ir`] `TypeDef`s using a live tsrs program,
//! replacing the syntactic-only `lower_type_alias` / `lower_interface_with_extends` output wherever
//! the real TypeScript checker can resolve a declaration better.
//!
//! Fallback contract (enabling tsrs must never make output worse than the legacy pipeline):
//!
//! - [`TsrsTypeIndex::try_open`] returns `None` when no usable `tsconfig.json` is found or tsrs
//!   cannot open it — callers keep running the legacy lowering unchanged.
//! - Files outside the tsrs program, declarations tsrs resolves to `any`/`unknown` (typically a
//!   missing `node_modules` making `z.infer` collapse to `any`), or degenerate results (`Any`
//!   targets, empty structs) are **skipped**: no `TypeDef` is emitted for that name, so the caller
//!   falls back to `lower_type_alias` / `lower_interface_with_extends` for it.
//! - Named cross-references are canonicalized through `index_named_types_in_files` so every use of
//!   an exported type emits `TypeIR::Named("Point")` (one Rust struct) instead of duplicated
//!   `InlineStruct`s; cycles are cut by the underlying `rusty-tsrs` budget guards.
//! - Well-known external types that Rusty represents with runtime shims (`Date` -> `JsDate`,
//!   `Set<T>` -> `Array(T)`, `Promise<T>` -> `T`, Zod schema classes -> `ZodSchema`, ...) are
//!   rewritten onto the same `Named` vocabulary `lower_types.rs` and `rusty-codegen`
//!   (`type_ir_to_rust_impl`) already understand, so no emitted `TypeIR::Named` references a Rust
//!   type that does not exist. Known limitation: generic *class* references (`Set<T>`, `Map<K,V>`,
//!   `Promise<T>`) currently reach us without their type arguments (`rusty-tsrs` does not expose
//!   `getTypeArguments` for arbitrary references), so they degrade to the conservative bare-generic
//!   mappings (`Array(Any)`, `Map(String, Any)`, `Any`) rather than risking method-struct explosion.
//!
//! This module is intentionally self-contained: wiring it into `parse_project` (merging collected
//! `TypeDef`s into `ModuleIR.types` / `global_structs`, with per-name legacy fallback) is the
//! integrator's job — see `docs/TSRS_INTEGRATION.md` §5.4/§6 for the recommended placement.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, Program, Statement, TSInterfaceDeclaration, TSTypeAliasDeclaration};
use oxc_span::GetSpan;
use rusty_ir::{FieldDef, TypeDef, TypeIR};
use rusty_tsrs::{ProjectOptions, ResolvedType, TsrsProject, TypeKind};

use crate::lower_types::lower_enum;
use crate::parser::{SourceFile, parse_ast};

/// An opened tsrs project plus the canonical `TypeDef`s collected from its source declarations.
///
/// Collection is incremental and deduplicated by declaration name (first definition wins), so
/// calling [`TsrsTypeIndex::collect_type_defs`] / [`TsrsTypeIndex::collect_from_programs`] several
/// times over overlapping file sets is safe.
#[derive(Debug)]
pub struct TsrsTypeIndex {
    project: Arc<TsrsProject>,
    /// Collected `TypeDef`s in first-emission order (deterministic output for callers).
    entries: Vec<(String, TypeDef)>,
    /// Declaration name -> index into `entries`.
    positions: HashMap<String, usize>,
}

impl TsrsTypeIndex {
    /// Discover and open the tsrs project for `project_dir`.
    ///
    /// Checks `<project_dir>/tsconfig.json` first, then `<project_dir>/frontend/tsconfig.json`
    /// (the Studio monorepo-root layout). Returns `None` — silent whole-project legacy fallback —
    /// when neither exists, cannot be parsed, or tsrs refuses to open it.
    pub fn try_open(project_dir: &Path) -> Option<Self> {
        for candidate in [
            project_dir.join("tsconfig.json"),
            project_dir.join("frontend/tsconfig.json"),
        ] {
            if candidate.is_file()
                && let Ok(project) = TsrsProject::open(ProjectOptions {
                    max_depth: 4,
                    max_nodes_per_type: 800,
                    max_properties: 64,
                    max_signatures: 4,
                    ..ProjectOptions::for_tsconfig(&candidate)
                })
            {
                return Some(Self::from_project(project));
            }
        }
        None
    }

    /// Wrap an already-open [`TsrsProject`].
    pub fn from_project(project: TsrsProject) -> Self {
        Self {
            project: Arc::new(project),
            entries: Vec::new(),
            positions: HashMap::new(),
        }
    }

    /// Wrap a shared [`TsrsProject`] handle (tests and long-lived integrations share one snapshot).
    pub fn from_shared(project: Arc<TsrsProject>) -> Self {
        Self {
            project,
            entries: Vec::new(),
            positions: HashMap::new(),
        }
    }

    pub fn project(&self) -> &TsrsProject {
        &self.project
    }

    /// Cloneable handle to the underlying shared tsrs session.
    pub fn shared(&self) -> Arc<TsrsProject> {
        Arc::clone(&self.project)
    }

    /// Read, parse and collect declarations from `abs_files` (absolute `.ts`/`.tsx` paths).
    ///
    /// Convenience entry point for callers that do not already hold parsed oxc programs; prefer
    /// [`Self::collect_from_programs`] inside `parse_project` to reuse existing ASTs. Files that
    /// cannot be read, are outside the tsrs program, or fail to parse are skipped silently (the
    /// caller's legacy lowering still covers them). Returns the number of newly emitted `TypeDef`s.
    pub fn collect_type_defs(&mut self, abs_files: &[PathBuf]) -> usize {
        // Index all files up-front so cross-file references canonicalize even when this file is
        // processed before the file declaring the referenced type.
        self.index_named_types(abs_files.iter().map(|p| p.as_path()));
        let allocator = Allocator::default();
        let mut emitted = 0usize;
        for abs in abs_files {
            let Ok(text) = std::fs::read_to_string(abs) else {
                continue;
            };
            let path_str = abs.to_string_lossy();
            let source_file = SourceFile::new(path_str.as_ref(), text.as_str());
            let (program, _) = parse_ast(&allocator, &source_file);
            emitted += self.collect_from_programs(&[(abs.as_path(), &program)]);
        }
        emitted
    }

    /// Collect resolved `TypeDef`s for every top-level type alias / interface / enum declaration
    /// found in the already-parsed programs. `units` pairs each program with the **absolute**
    /// source file path it was parsed from (as loaded by the scanner); files outside the tsrs
    /// program are skipped. Real `enum` declarations are lowered syntactically (exact and cheap);
    /// aliases/interfaces go through tsrs with per-declaration legacy fallback.
    pub fn collect_from_programs(&mut self, units: &[(&Path, &Program<'_>)]) -> usize {
        self.index_named_types(units.iter().map(|(p, _)| *p));
        let mut emitted = 0usize;
        for &(abs, program) in units {
            if !self.project.is_file_in_project(abs) {
                continue;
            }
            for stmt in &program.body {
                match stmt {
                    Statement::TSTypeAliasDeclaration(d) => {
                        emitted += usize::from(self.emit_type_alias(abs, d, false));
                    }
                    Statement::TSInterfaceDeclaration(d) => {
                        emitted += usize::from(self.emit_interface(abs, d, false));
                    }
                    Statement::TSEnumDeclaration(d) => {
                        emitted += usize::from(self.insert(d.id.name.to_string(), lower_enum(d, false)));
                    }
                    Statement::ExportNamedDeclaration(exp) => {
                        if let Some(decl) = exp.declaration.as_ref()
                            && self.handle_exported_decl(abs, decl)
                        {
                            emitted += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        emitted
    }

    /// Lower a single TypeScript **type node** span (e.g. `z.infer<...>`, `Partial<T>`, `Point`)
    /// to [`TypeIR`] via `getTypeFromTypeNode`.
    ///
    /// Returns `None` when the file is outside the project, the span does not match an exact tsrs
    /// AST node, or the resolution is `any`/`unknown`/erases to `Any` — callers must then use
    /// their legacy `lower_ts_type` result. Intended for `lower_ts_type` / `lower_component`
    /// integration (wired by the caller, not here).
    pub fn tsrs_type_for_node_span(&self, file: &Path, start: u32, end: u32) -> Option<TypeIR> {
        if !self.project.is_file_in_project(file) {
            return None;
        }
        let m = self.project
            .type_from_type_node_at_span(file, start, end)
            .ok()?;
        if !m.exact_span_match {
            return None;
        }
        if matches!(m.ty.kind, TypeKind::Any | TypeKind::Unknown) {
            return None;
        }
        let mut ty = m.ty.clone();
        apply_runtime_shims(&mut ty);
        let ir = self.project.to_type_ir(&ty);
        if matches!(ir, TypeIR::Any | TypeIR::JsonValue) {
            return None;
        }
        Some(ir)
    }

    /// Look up a collected `TypeDef` by its original TypeScript declaration name.
    pub fn get(&self, name: &str) -> Option<&TypeDef> {
        self.positions
            .get(name)
            .map(|&i| &self.entries[i].1)
    }

    /// Whether a `TypeDef` with this declaration name has been collected.
    pub fn contains(&self, name: &str) -> bool {
        self.positions.contains_key(name)
    }

    /// All collected `TypeDef`s in first-emission order.
    pub fn defs(&self) -> &[(String, TypeDef)] {
        &self.entries
    }

    /// `TypeDef::Struct` entries as the `global_structs` map consumed by
    /// `lower_interface_with_extends` / `known_structs` consumers in `parse_project`.
    pub fn struct_field_map(&self) -> HashMap<String, Vec<FieldDef>> {
        let mut out = HashMap::new();
        for (_, td) in &self.entries {
            if let TypeDef::Struct { name, fields, .. } = td {
                out.insert(name.clone(), fields.clone());
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    // -- internals ----------------------------------------------------------

    fn index_named_types<'a>(&self, files: impl IntoIterator<Item = &'a Path>) {
        let in_project: Vec<&Path> = files
            .into_iter()
            .filter(|p| self.project.is_file_in_project(p))
            .collect();
        if in_project.is_empty() {
            return;
        }
        // Best-effort: registration failures (weird module graphs) only mean fewer canonical
        // `Named` references, never wrong ones.
        let _ = self.project.index_named_types_in_files(in_project);
    }

    fn handle_exported_decl(&mut self, abs: &Path, decl: &Declaration<'_>) -> bool {
        match decl {
            Declaration::TSTypeAliasDeclaration(d) => self.emit_type_alias(abs, d, true),
            Declaration::TSInterfaceDeclaration(d) => self.emit_interface(abs, d, true),
            Declaration::TSEnumDeclaration(d) => {
                self.insert(d.id.name.to_string(), lower_enum(d, true))
            }
            _ => false,
        }
    }

    fn emit_type_alias(
        &mut self,
        abs: &Path,
        decl: &TSTypeAliasDeclaration<'_>,
        exported: bool,
    ) -> bool {
        let name = decl.id.name.to_string();
        if self.positions.contains_key(&name) {
            return false;
        }
        let Some(mut ty) = self.resolve_type_alias(abs, decl) else {
            return false;
        };
        if !acceptable_resolution(&ty) {
            return false;
        }
        apply_runtime_shims(&mut ty);
        let td = self.project.to_type_def(&name, &ty, exported);
        if !acceptable_typedef(&td) {
            return false;
        }
        self.insert(name, td)
    }

    fn emit_interface(
        &mut self,
        abs: &Path,
        decl: &TSInterfaceDeclaration<'_>,
        exported: bool,
    ) -> bool {
        let name = decl.id.name.to_string();
        if self.positions.contains_key(&name) {
            return false;
        }
        let Some(mut ty) = self.resolve_interface(abs, decl) else {
            return false;
        };
        if !acceptable_resolution(&ty) {
            return false;
        }
        apply_runtime_shims(&mut ty);
        let td = self.project.to_type_def(&name, &ty, exported);
        if !acceptable_typedef(&td) {
            return false;
        }
        self.insert(name, td)
    }

    /// Resolve a type alias body: exact `getTypeFromTypeNode` on the annotation span first, then
    /// the fully-expanded module export, then the symbol at the identifier position (covers
    /// non-exported local aliases and follows import aliases).
    fn resolve_type_alias(
        &self,
        abs: &Path,
        decl: &TSTypeAliasDeclaration<'_>,
    ) -> Option<ResolvedType> {
        let span = decl.type_annotation.span();
        if let Ok(m) = self
            .project
            .type_from_type_node_at_span(abs, span.start, span.end)
            && m.exact_span_match
        {
            return Some(m.ty);
        }
        if let Ok(Some(info)) = self.project.module_export(abs, &decl.id.name)
            && let Some(dt) = info.declared_type
        {
            return Some(dt);
        }
        if let Ok(Some(info)) = self.project.symbol_at_byte_offset(abs, decl.id.span().start)
            && let Some(dt) = info.declared_type
        {
            return Some(dt);
        }
        None
    }

    /// Resolve an interface's declared type (which includes inherited `extends` members, unlike
    /// the syntactic single-level merge in `lower_interface_with_extends`).
    fn resolve_interface(&self, abs: &Path, decl: &TSInterfaceDeclaration<'_>) -> Option<ResolvedType> {
        if let Ok(Some(info)) = self.project.symbol_at_byte_offset(abs, decl.id.span().start)
            && let Some(dt) = info.declared_type
        {
            return Some(dt);
        }
        if let Ok(Some(info)) = self.project.module_export(abs, &decl.id.name)
            && let Some(dt) = info.declared_type
        {
            return Some(dt);
        }
        None
    }

    fn insert(&mut self, name: String, td: TypeDef) -> bool {
        if self.positions.contains_key(&name) {
            return false;
        }
        self.positions.insert(name.clone(), self.entries.len());
        self.entries.push((name, td));
        true
    }
}

/// Reject resolutions that would be no better than (or worse than) the legacy fallback: `any` /
/// `unknown` from tsrs means unresolved dependencies (e.g. missing `node_modules` collapsing
/// `z.infer`), which must fall back rather than emit degenerate types.
fn acceptable_resolution(ty: &ResolvedType) -> bool {
    !matches!(ty.kind, TypeKind::Any | TypeKind::Unknown)
}

/// Reject degenerate conversions (`Any` alias targets, empty structs) so the caller keeps its
/// legacy lowering for the declaration.
fn acceptable_typedef(td: &TypeDef) -> bool {
    match td {
        TypeDef::Struct { fields, .. } => !fields.is_empty(),
        TypeDef::Alias { target, .. } => !matches!(target, TypeIR::Any | TypeIR::JsonValue),
        TypeDef::Enum { variants, .. } => !variants.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// Runtime-shim overrides
// ---------------------------------------------------------------------------

/// How to rewrite a resolved subtree whose symbol/alias names a well-known external type onto
/// Rusty's existing runtime-shim vocabulary (mirrors `lower_types.rs` conventions and the
/// `Named` cases `rusty-codegen`'s `type_ir_to_rust_impl` already maps to real Rust types).
enum ShimAction {
    /// Replace the subtree with `Named(<rusty shim name>)`.
    Named(&'static str),
    /// `Promise<T>` -> `T` (legacy erases promise wrappers; keeps await lowering unchanged).
    UnwrapFirstArg,
    /// `Set<T>` -> `Array(T)`; bare `Set` -> `Array(Any)` (legacy maps bare `Set` to a value vec).
    SetToArray,
    /// `Map<K, V>` -> `Map(String, V)`; bare `Map` -> `Map(String, Any)`.
    MapToRecord,
}

fn shim_action(ty: &ResolvedType) -> Option<ShimAction> {
    if matches!(ty.kind, TypeKind::Any | TypeKind::Unknown | TypeKind::Never) {
        return None;
    }
    let name = ty.symbol_name.as_deref().or(ty.alias_name.as_deref())?;
    Some(match name {
        "Date" => ShimAction::Named("JsDate"),
        "RegExp" => ShimAction::Named("JsRegExp"),
        "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError" | "URIError"
        | "EvalError" | "DOMException" => ShimAction::Named("JsError"),
        "ReactNode" | "JSX.Element" | "ReactElement" => ShimAction::Named("ReactNode"),
        "KeyboardEvent" => ShimAction::Named("KeyboardEvent"),
        "PointerEvent" | "MouseEvent" | "TouchEvent" | "WheelEvent" | "FocusEvent"
        | "SyntheticEvent" | "UIEvent" | "Event" => ShimAction::Named("DomEvent"),
        "Float32Array" | "Float64Array" => ShimAction::Named("Float32Array"),
        "Int8Array" | "Uint8Array" | "Uint8ClampedArray" | "Uint16Array" | "Int16Array"
        | "Uint32Array" | "Int32Array" => ShimAction::Named("Uint8Array"),
        "ArrayBuffer" => ShimAction::Named("ArrayBuffer"),
        "DataView" => ShimAction::Named("DataView"),
        "Promise" | "PromiseLike" => ShimAction::UnwrapFirstArg,
        "Set" | "ReadonlySet" | "WeakSet" | "Iterable" | "IterableIterator" => {
            ShimAction::SetToArray
        }
        "Map" | "ReadonlyMap" | "WeakMap" => ShimAction::MapToRecord,
        // Zod schema/value classes: keep the name so `type_ir_to_rust_impl` resolves it to the
        // runtime shim (`ZodSchema`, `ZodError`, ...) exactly like legacy `lower_ts_type`.
        _ if is_zod_runtime_name(name) => ShimAction::Named(zod_shim_name(name)),
        _ => return None,
    })
}

/// Zod runtime class names blocked from structural expansion by `rusty_tsrs`'s named-reference
/// filter; kept here so they map onto codegen's existing `Named` shims instead of exploding into
/// giant method `InlineStruct`s.
const ZOD_RUNTIME_NAMES: &[&str] = &[
    "ZodType",
    "ZodTypeAny",
    "ZodSchema",
    "ZodObject",
    "ZodString",
    "ZodNumber",
    "ZodBoolean",
    "ZodArray",
    "ZodEnum",
    "ZodNativeEnum",
    "ZodLiteral",
    "ZodUnion",
    "ZodDiscriminatedUnion",
    "ZodIntersection",
    "ZodTuple",
    "ZodRecord",
    "ZodMap",
    "ZodSet",
    "ZodOptional",
    "ZodNullable",
    "ZodDefault",
    "ZodCatch",
    "ZodEffects",
    "ZodPipeline",
    "ZodBranded",
    "ZodLazy",
    "ZodPromise",
    "ZodFunction",
    "ZodRawShape",
    "ZodError",
    "ZodIssue",
    "ZodIssueCode",
];

fn is_zod_runtime_name(name: &str) -> bool {
    ZOD_RUNTIME_NAMES.contains(&name)
}

fn zod_shim_name(name: &str) -> &'static str {
    // `name` is always a member of `ZOD_RUNTIME_NAMES` here. Codegen maps these few to dedicated
    // runtime types; every other Zod class collapses onto the generic `ZodSchema` shim.
    match name {
        "ZodRawShape" => "ZodRawShape",
        "ZodError" => "ZodError",
        "ZodIssue" => "ZodIssue",
        "ZodIssueCode" => "ZodIssueCode",
        _ => "ZodSchema",
    }
}

/// Rewrite `ty` in place, replacing subtrees that name runtime-shimmed external types, then
/// recurse into whatever children remain (including freshly-unwrapped ones).
fn apply_runtime_shims(ty: &mut ResolvedType) {
    if let Some(action) = shim_action(ty) {
        rewrite_for_shim(ty, action);
    }
    for prop in &mut ty.properties {
        apply_runtime_shims(&mut prop.ty);
    }
    if let Some(elem) = &mut ty.element {
        apply_runtime_shims(elem);
    }
    for el in &mut ty.elements {
        apply_runtime_shims(el);
    }
    for c in &mut ty.constituents {
        apply_runtime_shims(c);
    }
    if let Some(iv) = &mut ty.index_value_type {
        apply_runtime_shims(iv);
    }
    for ta in &mut ty.type_arguments {
        apply_runtime_shims(ta);
    }
    for sig in &mut ty.signatures {
        for p in &mut sig.parameters {
            apply_runtime_shims(&mut p.ty);
        }
        apply_runtime_shims(&mut sig.return_type);
    }
}

fn rewrite_for_shim(ty: &mut ResolvedType, action: ShimAction) {
    match action {
        ShimAction::Named(name) => {
            // Minimal named node: `to_type_ir` turns an unexpanded, nameless-property object with
            // an alias name into `TypeIR::Named(alias)`. Clear BEFORE setting names.
            clear_structural_payload(ty);
            ty.kind = TypeKind::Object;
            ty.text = (*name).to_string();
            ty.alias_name = Some((*name).to_string());
            ty.expanded = false;
        }
        ShimAction::UnwrapFirstArg => {
            if let Some(arg) = ty.type_arguments.first() {
                let taken = arg.clone();
                *ty = taken;
            } else {
                ty.kind = TypeKind::Any;
                clear_structural_payload(ty);
                ty.expanded = false;
            }
        }
        ShimAction::SetToArray => {
            let elem = ty
                .type_arguments
                .first()
                .cloned()
                .unwrap_or_else(|| any_node(ty));
            clear_structural_payload(ty);
            ty.kind = TypeKind::Array;
            ty.element = Some(Box::new(elem));
            ty.expanded = true;
        }
        ShimAction::MapToRecord => {
            let val = ty
                .type_arguments
                .get(1)
                .cloned()
                .unwrap_or_else(|| any_node(ty));
            clear_structural_payload(ty);
            ty.kind = TypeKind::Object;
            ty.index_value_type = Some(Box::new(val));
            ty.expanded = true;
        }
    }
}

/// Empty every structural payload slot and forget any reported names (keeps `tsrs_type_id`, which
/// only feeds the cycle guard / canonical-name registry — builtin types are never registered
/// there, so lookups safely fall through to the alias name set by the shim rewrite).
fn clear_structural_payload(ty: &mut ResolvedType) {
    ty.symbol_name = None;
    ty.alias_name = None;
    ty.literal = None;
    ty.properties.clear();
    ty.element = None;
    ty.elements.clear();
    ty.constituents.clear();
    ty.signatures.clear();
    ty.type_arguments.clear();
    ty.index_value_type = None;
}

fn any_node(_base: &ResolvedType) -> ResolvedType {
    let mut node = ResolvedType::shallow("any".to_string(), TypeKind::Any, 1, 0);
    node.alias_name = None;
    node.expanded = false;
    node
}
