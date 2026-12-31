//! Bridge helpers connecting Rusty's oxc-parsed AST declarations to [`TsrsProject`] type queries.
//!
//! This module is the seam between the frontend (oxc parse of `.ts`/`.tsx`) and the tsrs-backed
//! type provider:
//!
//! - [`find_tsconfig`] locates the project's `tsconfig.json` for a directory (root first, then
//!   `frontend/tsconfig.json`, then a bounded walk of subdirectories), so callers do not have to
//!   hard-code repo layouts.
//! - [`collect_decl_type_spans`] extracts `(decl_name, is_exported, byte_start, byte_end)` spans
//!   for every top-level `type X = ...` alias and `interface X { ... }` declaration (including
//!   `export` forms) from an oxc `Program`, ready to be resolved through `TsrsProject`.
//! - [`named_decl_type`] resolves a named declaration (alias *or* interface) by module-export
//!   symbol lookup — the uniform path for interfaces, which have no resolvable type-node span.
//! - [`query_batch`] / [`FileTypeMap`] batch-resolve many expression byte spans in one file into
//!   compact `TypeIR` entries (chunked, filtered, memory-bounded).
//! - [`normalize_named_type_ir`] folds spelling variants of a declared type name to the canonical
//!   `TypeIR::Named(<name>)` used by [`TsrsProject::to_type_def`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use oxc_ast::ast::{Declaration, ExportDefaultDeclarationKind, Program, Statement};
use oxc_span::GetSpan;
use rusty_ir::{TypeIR, to_pascal_case, to_snake_case};

use crate::{TsrsProject, model::is_user_named_reference};

/// Maximum number of spans passed to one underlying `types_at_spans` call inside [`query_batch`].
pub const MAX_SPAN_QUERY_CHUNK: usize = 500;

/// Directory names never searched for tsconfigs or sources (plus any dot-directories).
const SKIP_DIR_NAMES: &[&str] = &["node_modules", "target", ".git"];

/// Maximum depth below the project root searched for nested `tsconfig.json` files.
const TSCONFIG_MAX_WALK_DEPTH: usize = 3;

/// Safety cap on source-file entries scanned while counting coverage per candidate tsconfig.
const MAX_COVERAGE_SCAN_ENTRIES: usize = 200_000;

// ---------------------------------------------------------------------------
// find_tsconfig
// ---------------------------------------------------------------------------

/// Locate the `tsconfig.json` governing `project_dir`.
///
/// Search order:
/// 1. `project_dir/tsconfig.json`
/// 2. `project_dir/frontend/tsconfig.json`
/// 3. A bounded recursive walk of `project_dir` (max depth [`TSCONFIG_MAX_WALK_DEPTH`], skipping
///    `node_modules`, `target`, `.git` and other dot-directories) collecting every other
///    `tsconfig.json`; among those whose configured program covers at least one `.ts`/`.tsx`
///    source under `project_dir`, the one covering the most sources wins (ties broken toward the
///    config closest to the project root).
///
/// The first two locations are returned as-is when present and parseable (they are the operator's
/// explicit choice). Parsing is JSONC-tolerant (comments stripped); `extends`/`exclude` are not
/// followed — coverage counts use each config's own `include`/`files` (defaulting to all sources
/// beneath the config directory, like TypeScript).
pub fn find_tsconfig(project_dir: &Path) -> Option<PathBuf> {
    if !project_dir.is_dir() {
        return None;
    }
    for direct in [
        project_dir.join("tsconfig.json"),
        project_dir.join("frontend").join("tsconfig.json"),
    ] {
        if direct.is_file() && load_tsconfig_patterns(&direct).is_some() {
            return Some(direct);
        }
    }

    // Collect every .ts/.tsx source once, then score each nested candidate against it.
    let sources = collect_source_files(project_dir, TSCONFIG_MAX_WALK_DEPTH.max(8), false);
    if sources.is_empty() {
        return None;
    }
    let mut candidates: Vec<(usize, usize, PathBuf)> = Vec::new();
    collect_tsconfig_candidates(project_dir, &mut candidates);
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    candidates
        .into_iter()
        .find(|(score, ..)| *score > 0)
        .map(|(_, _, path)| path)
}

fn is_skipped_dir(name: &str) -> bool {
    SKIP_DIR_NAMES.contains(&name) || name.starts_with('.')
}

/// Recursively collect `.ts`/`.tsx` file paths under `root` up to `max_depth` levels of nesting.
fn collect_source_files(root: &Path, max_depth: usize, include_d_ts: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= MAX_COVERAGE_SCAN_ENTRIES {
                return out;
            }
            let path = entry.path();
            let is_dir = path.is_dir();
            let is_file = !is_dir && path.is_file();
            if is_dir && depth < max_depth {
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && !is_skipped_dir(name)
                {
                    stack.push((path, depth + 1));
                }
            } else if is_file
                && let Some(ext) = path.extension().and_then(|e| e.to_str())
            {
                let is_ts = ext == "ts" || ext == "tsx";
                let is_dts = is_ts && path_ends_with_d_ts(&path);
                if is_ts && (include_d_ts || !is_dts) {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out
}

fn path_ends_with_d_ts(path: &Path) -> bool {
    path.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| stem.ends_with(".d"))
}

/// Walk `project_dir` up to [`TSCONFIG_MAX_WALK_DEPTH`] levels deep, pushing
/// `(covered_source_count, depth_from_root, tsconfig_path)` for every nested `tsconfig.json`.
fn collect_tsconfig_candidates(project_dir: &Path, out: &mut Vec<(usize, usize, PathBuf)>) {
    fn walk(dir: &Path, depth: usize, project_dir: &Path, out: &mut Vec<(usize, usize, PathBuf)>) {
        if depth > TSCONFIG_MAX_WALK_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.file_name().is_some_and(|n| n == "tsconfig.json") {
                // Depth below project root = number of path components between them.
                let rel_depth = path
                    .parent()
                    .map(|p| p.strip_prefix(project_dir).map(|r| r.components().count()).unwrap_or(0))
                    .unwrap_or(0);
                let covered = count_covered_sources(project_dir, &path);
                out.push((covered, rel_depth, path));
            } else if path.is_dir()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && !is_skipped_dir(name)
            {
                walk(&path, depth + 1, project_dir, out);
            }
        }
    }
    walk(project_dir, 0, project_dir, out);
}

/// Number of `.ts`/`.tsx` sources under `project_dir` that `tsconfig_path`'s program would cover.
fn count_covered_sources(project_dir: &Path, tsconfig: &Path) -> usize {
    let Some(config_dir) = tsconfig.parent() else {
        return 0;
    };
    let Some((files_set, include_patterns)) = load_tsconfig_patterns(tsconfig) else {
        return 0;
    };
    let sources = collect_source_files(config_dir, 16, false);
    let config_dir_str = config_dir.to_string_lossy().replace('\\', "/");
    let project_prefix = project_dir.to_string_lossy().replace('\\', "/");
    let mut count = 0usize;
    'sources: for src in &sources {
        let src_str = src.to_string_lossy().replace('\\', "/");
        if !src_str.starts_with(&project_prefix) {
            continue;
        }
        let rel = src_str
            .strip_prefix(&config_dir_str)
            .unwrap_or("")
            .trim_start_matches('/')
            .to_string();
        if rel.is_empty() {
            continue;
        }
        let segs: Vec<&str> = rel.split('/').collect();
        if let Some(ref set) = files_set {
            let exact_ok = set.iter().any(|f| f == &src_str);
            let pattern_ok = set.iter().any(|f| glob_matches_segments(f, &segs));
            if !exact_ok && !pattern_ok {
                continue 'sources;
            }
            count += 1;
            continue;
        }
        if include_patterns.is_none() {
            count += 1;
            continue;
        }
        let matched = include_patterns
            .as_ref()
            .into_iter()
            .flatten()
            .any(|pat| pattern_covers(pat, &segs));
        if matched {
            count += 1;
        }
    }
    count
}

/// Parsed `files` (explicit list) or `include` (glob patterns) of a tsconfig, comments stripped.
/// `None` means the config could not be read/parsed at all; `Some((None, None))` means "no
/// `files`/`include` keys" (covers everything beneath the config directory).
type TsconfigPatternSets = (Option<Vec<String>>, Option<Vec<String>>);

fn load_tsconfig_patterns(tsconfig: &Path) -> Option<TsconfigPatternSets> {
    let text = std::fs::read_to_string(tsconfig).ok()?;
    let value: serde_json::Value =
        serde_json::from_str(&text).or_else(|_| serde_json::from_str(&strip_json_comments(&text)))
            .ok()?;
    let obj = value.as_object()?;
    let strings = |key: &str| -> Option<Vec<String>> {
        obj.get(key).and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .map(|s| s.replace('\\', "/"))
                .collect()
        })
    };
    Some((strings("files"), strings("include")))
}

/// Strip `//` line and `/* */` block comments (JSONC tolerance for tsconfig files).
fn strip_json_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out.push(b as char);
            if b == b'\\' && i + 1 < bytes.len() {
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'/' => {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                b'*' => {
                    i += 2;
                    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                _ => {}
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

/// Does an `include`/`files` pattern cover a relative path split into segments?
///
/// Patterns without glob magic also match as directory prefixes (TypeScript includes whole
/// directories listed in `include`). `**` matches zero or more path segments.
fn pattern_covers(pattern: &str, segs: &[&str]) -> bool {
    let pat = pattern.trim_start_matches("./");
    if pat.is_empty() || pat == "." {
        // Current-directory patterns cover everything beneath the config directory.
        return !segs.is_empty();
    }
    if !pat.contains(['*', '?', '[']) {
        // Literal: exact file match OR directory-prefix match.
        let pat_segs: Vec<&str> = pat.split('/').collect();
        if segs.len() == pat_segs.len() {
            return segs.iter().zip(pat_segs.iter()).all(|(a, b)| a == b);
        }
        return segs.len() > pat_segs.len()
            && segs
                .iter()
                .zip(pat_segs.iter())
                .all(|(a, b)| a == b);
    }
    let pat_segs: Vec<&str> = pat.split('/').collect();
    glob_matches_segments(&pat_segs.join("/"), segs)
}

/// Recursive segment-aware glob matcher supporting `*`, `?`, character classes `[...]` and
/// `**` (zero or more whole segments).
fn glob_matches_segments(pattern: &str, segs: &[&str]) -> bool {
    fn rec(pat: &[&str], segs: &[&str]) -> bool {
        match (pat.is_empty(), segs.is_empty()) {
            (true, true) => true,
            (true, false) => false,
            (false, true) => pat.iter().all(|p| *p == "**"),
            (false, false) => {
                let (p, rest_pat) = (pat[0], &pat[1..]);
                let (head, rest_segs) = (segs[0], &segs[1..]);
                if p == "**" {
                    (0..=rest_segs.len())
                        .any(|skip| rec(rest_pat, if skip == 0 { segs } else { rest_skip(segs, skip) }))
                } else if wildcard_match(p.as_bytes(), head.as_bytes()) {
                    rec(rest_pat, rest_segs)
                } else {
                    false
                }
            }
        }
    }
    let pat_segs: Vec<&str> = pattern.split('/').collect();
    rec(&pat_segs, segs)
}

fn rest_skip<'a>(segs: &'a [&'a str], n: usize) -> &'a [&'a str] {
    &segs[n.min(segs.len())..]
}

/// Classic iterative wildcard match over a single path segment (`*`, `?`, `[abc]`, `[a-z]`).
fn wildcard_match(pat: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while t < text.len() {
        if p < pat.len() && pat[p] == b'?' {
            p += 1;
            t += 1;
            continue;
        }
        if p < pat.len() && pat[p] == b'[' {
            // Character class: find closing ']'.
            let mut matched = false;
            let mut q = p + 1;
            let negate = q < pat.len() && (pat[q] == b'!' || pat[q] == b'^');
            if negate {
                q += 1;
            }
            while q < pat.len() && pat[q] != b']' {
                if q + 2 < pat.len() && pat[q + 1] == b'-' {
                    let lo = pat[q];
                    let hi = pat[q + 2];
                    if text[t] >= lo && text[t] <= hi {
                        matched = true;
                    }
                    q += 3;
                    continue;
                }
                if pat[q] == text[t] {
                    matched = true;
                }
                q += 1;
            }
            if q >= pat.len() {
                return false; // unterminated class: treat as no match
            }
            if matched == negate {
                return false;
            }
            p = q + 1;
            t += 1;
            continue;
        }
        if p < pat.len() && pat[p] == b'*' {
            star = Some(p);
            mark = t;
            p += 1;
            continue;
        }
        if p < pat.len() && pat[p] == text[t] {
            p += 1;
            t += 1;
            continue;
        }
        if let Some(s) = star {
            p = s + 1;
            mark += 1;
            t = mark;
            continue;
        }
        return false;
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

// ---------------------------------------------------------------------------
// Declaration span extraction from oxc AST
// ---------------------------------------------------------------------------

/// Extract `(decl_name, is_exported, type_span_start, type_span_end)` (UTF-8 byte offsets) for
/// every top-level type alias and interface declaration in `program`.
///
/// Behavior per declaration kind (both spans are verified to resolve through
/// [`TsrsProject::type_from_type_node_at_span`] on the offline fixture, tsrs 7.1.1):
/// - **`type X = ...` aliases** (and `export type X = ...`): the span is the right-hand-side
///   *type annotation* node (`X = ⟨this⟩`), i.e. exactly what `getTypeFromTypeNode` expects
///   (`z.infer<typeof schema>`, object literals, unions, `Record<string, Point>` …). Non-exported
///   aliases get `false`.
/// - **`interface X { ... }` declarations** (and `export interface X` / `export default interface
///   X`): the span is the declaration identifier (`interface ⟨X⟩`). Interfaces have no
///   type-annotation node, but tsrs resolves the identifier node in declaration position to the
///   interface's declared object type through the same `getTypeFromTypeNode` path (verified:
///   `TreeNode` resolves to its `{ value; children }` shape with `exactSpanMatch: true`).
///   For maximum robustness callers may additionally fall back to [`named_decl_type`]
///   (module-export symbol lookup by name), which produces identical canonical `TypeIR`/`TypeDef`
///   values once `index_named_types_in_files` has registered the declaring modules.
pub fn collect_decl_type_spans(program: &Program<'_>) -> Vec<(String, bool, u32, u32)> {
    let mut out = Vec::new();
    for stmt in &program.body {
        match stmt {
            Statement::TSTypeAliasDeclaration(d) => out.push(alias_entry(d, false)),
            Statement::TSInterfaceDeclaration(d) => out.push(interface_entry(d, false)),
            Statement::ExportNamedDeclaration(exp) => {
                if let Some(decl) = exp.declaration.as_ref() {
                    match decl {
                        Declaration::TSTypeAliasDeclaration(d) => out.push(alias_entry(d, true)),
                        Declaration::TSInterfaceDeclaration(d) => {
                            out.push(interface_entry(d, true))
                        }
                        _ => {}
                    }
                }
            }
            Statement::ExportDefaultDeclaration(exp) => {
                if let ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) = &exp.declaration {
                    out.push(interface_entry(i, true));
                }
            }
            _ => {}
        }
    }
    out
}

fn alias_entry(
    d: &oxc_ast::ast::TSTypeAliasDeclaration<'_>,
    exported: bool,
) -> (String, bool, u32, u32) {
    let span = d.type_annotation.span();
    (d.id.name.to_string(), exported, span.start, span.end)
}

fn interface_entry(
    d: &oxc_ast::ast::TSInterfaceDeclaration<'_>,
    exported: bool,
) -> (String, bool, u32, u32) {
    let span = d.id.span();
    (d.id.name.to_string(), exported, span.start, span.end)
}

/// Parse TS/TSX source text with oxc and collect its top-level type-declaration spans.
///
/// Convenience wrapper around [`collect_decl_type_spans`] for callers holding only source text
/// (CLI tools, probes). Uses TypeScript+module source type; parse errors are ignored here (the
/// caller can re-parse with diagnostics if needed) because declaration spans are still collected
/// from whatever recovered successfully.
pub fn collect_decls_from_source(source: &str) -> Vec<(String, bool, u32, u32)> {
    let allocator = oxc_allocator::Allocator::default();
    let source_type = oxc_span::SourceType::default()
        .with_typescript(true)
        .with_module(true);
    let parsed = oxc_parser::Parser::new(&allocator, source, source_type).parse();
    collect_decl_type_spans(&parsed.program)
}

/// Resolve a named type declaration (type alias *or* interface) exported (or declared) in `file`
/// to its canonical [`TypeIR`] and [`rusty_ir::TypeDef`].
///
/// This is the robust fallback resolution path for **interfaces** (and any declaration whose span
/// fails to resolve): look the name up through the module-export symbol table
/// (`getSymbolOfSourceFile` + `getExportsOfModule`, following import aliases) and convert the
/// symbol's declared type with [`TsrsProject::to_type_ir`] / `to_type_def` — the same named-type
/// registry (`index_named_types_in_files`) the span pipeline uses, so `Point` references unify.
/// Identical results to resolving an interface identifier span from
/// [`collect_decl_type_spans`] via `type_from_type_node_at_span` once names are registered.
///
/// Returns `None` when the file has no such export or the export is not a type-like symbol
/// (variable/function/etc.).
pub fn named_decl_type(
    project: &TsrsProject,
    file: &Path,
    name: &str,
    exported: bool,
) -> Result<Option<(TypeIR, rusty_ir::TypeDef)>> {
    let Some(info) = project.module_export(file, name)? else {
        return Ok(None);
    };
    if !matches!(
        info.kind,
        crate::model::SymbolKind::TypeAlias
            | crate::model::SymbolKind::Interface
            | crate::model::SymbolKind::Class
            | crate::model::SymbolKind::Enum
    ) {
        return Ok(None);
    }
    let ty = match info.declared_type.or(info.value_type) {
        Some(ty) => ty,
        None => return Ok(None),
    };
    let type_ir = project.to_type_ir(&ty);
    let def = project.to_type_def(name, &ty, exported);
    Ok(Some((type_ir, def)))
}

// ---------------------------------------------------------------------------
// Batched span type queries
// ---------------------------------------------------------------------------

/// Per-file map of resolved expression types keyed by exact `(byte_start, byte_end)` spans.
///
/// Only confidently resolved entries are stored (see [`query_batch`]), so a missing key means
/// "fall back to your own inference", never "trust this guess". Memory is bounded to `TypeIR`s
/// (no `ResolvedType` structural trees, no display strings).
#[derive(Debug, Clone)]
pub struct FileTypeMap {
    file: PathBuf,
    entries: BTreeMap<(u32, u32), TypeIR>,
}

impl FileTypeMap {
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Look up the resolved type for an exact span.
    pub fn get(&self, start: u32, end: u32) -> Option<&TypeIR> {
        self.entries.get(&(start, end))
    }

    pub fn contains(&self, start: u32, end: u32) -> bool {
        self.entries.contains_key(&(start, end))
    }

    pub fn iter(&self) -> impl Iterator<Item = ((u32, u32), &TypeIR)> {
        self.entries.iter().map(|(k, v)| (*k, v))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Batch-resolve many expression byte spans in `file` into a [`FileTypeMap`].
///
/// Spans are de-duplicated, queried via [`TsrsProject::types_at_spans`] in chunks of
/// [`MAX_SPAN_QUERY_CHUNK`], converted with [`TsrsProject::to_type_ir`], and filtered:
/// entries are dropped when the query fell back from an exact AST node match
/// (`exactSpanMatch == false`) or lowered to `TypeIR::Any` / `TypeIR::JsonValue` (unresolved),
/// so callers can cleanly fall back. Before querying, the file's own named exports are registered
/// ([`TsrsProject::index_named_types_in_files`]) so structural objects matching an exported type
/// canonicalize to `TypeIR::Named(<Type>)`. Callers resolving references to types declared in
/// *other* modules should register those modules too.
pub fn query_batch(
    project: &TsrsProject,
    file: &Path,
    spans: &[(u32, u32)],
) -> Result<FileTypeMap> {
    let mut seen = HashSet::with_capacity(spans.len());
    let mut unique: Vec<(u32, u32)> = Vec::with_capacity(spans.len());
    for &(s, e) in spans {
        if seen.insert((s, e)) {
            unique.push((s, e));
        }
    }

    project.index_named_types_in_files(std::iter::once(file))?;

    let mut entries = BTreeMap::new();
    for chunk in unique.chunks(MAX_SPAN_QUERY_CHUNK) {
        let matches = project.types_at_spans(file, chunk)?;
        for (&(s, e), m) in chunk.iter().zip(matches.iter()) {
            if !m.exact_span_match {
                continue;
            }
            let ir = project.to_type_ir(&m.ty);
            if matches!(ir, TypeIR::Any | TypeIR::JsonValue) {
                continue;
            }
            entries.insert((s, e), ir);
        }
    }
    Ok(FileTypeMap {
        file: file.to_path_buf(),
        entries,
    })
}

// ---------------------------------------------------------------------------
// Named-type IR normalization
// ---------------------------------------------------------------------------

/// Normalize spelling variants of a declared type name inside `ty` to canonical
/// `TypeIR::Named(<PascalCase(name)>)`.
///
/// [`TsrsProject::to_type_def`] emits `TypeDef` declarations under the TypeScript declaration
/// name (PascalCase). Intermediate lowering passes can emit references spelled differently (for
/// example `box_props` snake-cased by a Rust naming helper, or a cycle-cut back-reference that
/// lost its alias). This walk rewrites every `TypeIR::Named(s)` whose snake-case form equals the
/// declaration's canonical snake-case form to the canonical `Named` spelling, recursing through
/// arrays, tuples, options, maps, inline structs and callbacks. All other `Named` references (to
/// different declarations) and genuine self-recursion (e.g. `TreeNode.children: TreeNode[]`) are
/// preserved untouched.
pub fn normalize_named_type_ir(name: &str, ty: &TypeIR) -> TypeIR {
    let canonical = to_pascal_case(name);
    let target_snake = to_snake_case(&canonical);
    if !is_user_named_reference(&canonical) {
        return ty.clone();
    }
    normalize_refs(&canonical, &target_snake, ty)
}

fn normalize_refs(canonical: &str, target_snake: &str, ty: &TypeIR) -> TypeIR {
    match ty {
        TypeIR::Named(s) => {
            if to_snake_case(s) == *target_snake {
                TypeIR::Named(canonical.to_string())
            } else {
                ty.clone()
            }
        }
        TypeIR::Array(inner) => {
            let n = normalize_refs(canonical, target_snake, inner);
            if has_changed(ty, &n) {
                TypeIR::Array(Box::new(n))
            } else {
                ty.clone()
            }
        }
        TypeIR::Tuple(items) => {
            let normed: Vec<TypeIR> = items
                .iter()
                .map(|t| normalize_refs(canonical, target_snake, t))
                .collect();
            if normed.iter().enumerate().any(|(i, t)| has_changed(&items[i], t)) {
                TypeIR::Tuple(normed)
            } else {
                ty.clone()
            }
        }
        TypeIR::Option(inner) => {
            let n = normalize_refs(canonical, target_snake, inner);
            if has_changed(ty, &n) {
                TypeIR::Option(Box::new(n))
            } else {
                ty.clone()
            }
        }
        TypeIR::Map(k, v) => {
            let nk = normalize_refs(canonical, target_snake, k);
            let nv = normalize_refs(canonical, target_snake, v);
            if has_changed(k, &nk) || has_changed(v, &nv) {
                TypeIR::Map(Box::new(nk), Box::new(nv))
            } else {
                ty.clone()
            }
        }
        TypeIR::InlineStruct(fields) => {
            let mut changed = false;
            let normed: Vec<rusty_ir::FieldDef> = fields
                .iter()
                .map(|f| {
                    let nt = normalize_refs(canonical, target_snake, &f.ty);
                    if has_changed(&f.ty, &nt) {
                        changed = true;
                        rusty_ir::FieldDef {
                            name: f.name.clone(),
                            rust_name: f.rust_name.clone(),
                            ty: nt,
                            optional: f.optional,
                        }
                    } else {
                        f.clone()
                    }
                })
                .collect();
            if changed {
                TypeIR::InlineStruct(normed)
            } else {
                ty.clone()
            }
        }
        TypeIR::Callback { params, ret } => {
            let np: Vec<TypeIR> = params
                .iter()
                .map(|p| normalize_refs(canonical, target_snake, p))
                .collect();
            let nr = normalize_refs(canonical, target_snake, ret);
            let p_changed = np.iter().enumerate().any(|(i, t)| has_changed(&params[i], t));
            if p_changed || has_changed(ret, &nr) {
                TypeIR::Callback {
                    params: np,
                    ret: Box::new(nr),
                }
            } else {
                ty.clone()
            }
        }
        _ => ty.clone(),
    }
}

fn has_changed(original: &TypeIR, normalized: &TypeIR) -> bool {
    original != normalized
}

// ---------------------------------------------------------------------------
// Tests (pure logic; heavy tsrs fixtures live in tests/bridge_tests.rs)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static DIR_SEQ: AtomicUsize = AtomicUsize::new(0);

    /// Unique temp project directory, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "rusty_tsrs_bridge_{}_{tag}_{}_{}",
                std::process::id(),
                DIR_SEQ.fetch_add(1, Ordering::Relaxed),
                tag
            ));
            std::fs::create_dir_all(&base).expect("create temp dir");
            Self(base)
        }
        fn path(&self) -> &Path {
            &self.0
        }
        fn write(&self, rel: &str, contents: &str) {
            let p = self.0.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("create parent dirs");
            }
            std::fs::write(p, contents).expect("write temp file");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_root_tsconfig_directly() {
        let dir = TempDir::new("root");
        dir.write("tsconfig.json", "{ \"compilerOptions\": {} }");
        dir.write("src/a.ts", "export type A = number;");
        assert_eq!(find_tsconfig(dir.path()), Some(dir.path().join("tsconfig.json")));
    }

    #[test]
    fn falls_back_to_frontend_tsconfig() {
        let dir = TempDir::new("frontend");
        dir.write("frontend/tsconfig.json", "{ \"include\": [\"src\"] }");
        dir.write("frontend/src/app.tsx", "export const App = () => null;");
        assert_eq!(
            find_tsconfig(dir.path()),
            Some(dir.path().join("frontend/tsconfig.json"))
        );
    }

    #[test]
    fn picks_nested_config_covering_most_sources_ties_go_shallowest() {
        let dir = TempDir::new("nested");
        // shallow config covering 1 source
        dir.write("a/tsconfig.json", "{ \"include\": [\"src\"] }");
        dir.write("a/src/one.ts", "export const one = 1;");
        // deeper config covering 3 sources -> wins on count
        dir.write("b/mid/deep/tsconfig.json", "{ \"include\": [\"src/**/*\"] }");
        dir.write("b/mid/deep/src/x.ts", "export const x = 1;");
        dir.write("b/mid/deep/src/y.tsx", "export const y = () => null;");
        dir.write("b/mid/deep/src/z.test.ts", "export const z = 2;");
        assert_eq!(
            find_tsconfig(dir.path()),
            Some(dir.path().join("b/mid/deep/tsconfig.json"))
        );

        // Tie on count (each now covers exactly 1 source): shallower config wins.
        std::fs::remove_file(dir.path().join("b/mid/deep/src/y.tsx")).unwrap();
        std::fs::remove_file(dir.path().join("b/mid/deep/src/z.test.ts")).unwrap();
        assert_eq!(
            find_tsconfig(dir.path()),
            Some(dir.path().join("a/tsconfig.json"))
        );
    }

    #[test]
    fn skips_node_modules_target_git_and_deep_dirs() {
        let dir = TempDir::new("skips");
        dir.write("node_modules/pkg/tsconfig.json", "{}");
        dir.write("target/debug/tsconfig.json", "{}");
        dir.write(".git/tsconfig.json", "{}");
        dir.write("deep/a/b/c/d/tsconfig.json", "{}"); // depth 4 > 3
        dir.write("src/hidden.ts", "export const h = 1;");
        assert_eq!(find_tsconfig(dir.path()), None);
    }

    #[test]
    fn no_tsconfig_anywhere_returns_none() {
        let dir = TempDir::new("none");
        dir.write("src/a.ts", "export type A = number;");
        assert_eq!(find_tsconfig(dir.path()), None);
    }

    #[test]
    fn jsonc_comments_are_stripped_when_parsing_tsconfig() {
        let stripped = strip_json_comments(
            "{\n  // line comment\n  \"include\": [\"src\" /* block */],\n  \"url\": \"http://x//y\"\n}",
        );
        let v: serde_json::Value = serde_json::from_str(&stripped).unwrap();
        assert_eq!(v["include"][0], "src");
        assert_eq!(v["url"], "http://x//y");
    }

    #[test]
    fn glob_helpers_match_directory_prefixes_and_starstar() {
        assert!(pattern_covers("src", &["src", "a.ts"]));
        assert!(pattern_covers("src/**/*", &["src", "lib", "b.tsx"]));
        assert!(!pattern_covers("src", &["srclib", "a.ts"]));
        assert!(wildcard_match(b"*.ts", b"app.ts"));
        assert!(!wildcard_match(b"*.ts", b"app.tsx"));
        assert!(wildcard_match(b"a*c", b"abc"));
        assert!(!wildcard_match(b"a?c", b"abbc"));
        assert!(wildcard_match(b"[a-c]x", b"bx"));
    }

    #[test]
    fn normalize_folds_spelling_variants_but_keeps_other_names() {
        use rusty_ir::FieldDef;
        let ty = TypeIR::InlineStruct(vec![
            FieldDef {
                name: "origin".into(),
                rust_name: "origin".into(),
                ty: TypeIR::Named("box_props".into()),
                optional: false,
            },
            FieldDef {
                name: "other".into(),
                rust_name: "other".into(),
                ty: TypeIR::Named("Camera".into()),
                optional: false,
            },
            FieldDef {
                // Unrelated name + nesting must pass through untouched.
                name: "kids".into(),
                rust_name: "kids".into(),
                ty: TypeIR::Array(Box::new(TypeIR::Named("tree_node".into()))),
                optional: true,
            },
        ]);
        let out = normalize_named_type_ir("BoxProps", &ty);
        match &out {
            TypeIR::InlineStruct(fields) => {
                assert_eq!(fields[0].ty, TypeIR::Named("BoxProps".into()));
                assert_eq!(fields[1].ty, TypeIR::Named("Camera".into()));
                assert_eq!(
                    fields[2].ty,
                    TypeIR::Array(Box::new(TypeIR::Named("tree_node".into())))
                );
            }
            other => panic!("expected InlineStruct, got {other:?}"),
        }
        // A snake-cased nested variant DOES fold:
        let folded = normalize_refs(
            "BoxProps",
            &to_snake_case("BoxProps"),
            &TypeIR::Array(Box::new(TypeIR::Named("box_props".into()))),
        );
        assert_eq!(folded, TypeIR::Array(Box::new(TypeIR::Named("BoxProps".into()))));
        // Idempotent + passthrough for non-matching names.
        let again = normalize_named_type_ir("BoxProps", &out);
        assert_eq!(again, out);
        assert_eq!(
            normalize_named_type_ir("Nothing", &TypeIR::Named("Whatever".into())),
            TypeIR::Named("Whatever".into())
        );
    }

    #[test]
    fn collect_decl_type_spans_handles_alias_interface_and_exports() {
        let source = "\
import { z } from \"zod\";
type Local = number;
export type Point = { x: number; y: number };
export interface BoxProps { title?: string }
interface Plain { v: number }
";
        let allocator = oxc_allocator::Allocator::default();
        let st = oxc_span::SourceType::default()
            .with_typescript(true)
            .with_module(true);
        let parsed = oxc_parser::Parser::new(&allocator, source, st).parse();
        let decls = collect_decl_type_spans(&parsed.program);
        let names: Vec<(&str, bool)> = decls.iter().map(|(n, e, ..)| (n.as_str(), *e)).collect();
        // Source order: Local, Point (exported), BoxProps (export interface), Plain.
        assert_eq!(
            names,
            vec![
                ("Local", false),
                ("Point", true),
                ("BoxProps", true),
                ("Plain", false)
            ]
        );
        // Alias spans point at the type annotation; interface spans cover the identifier token.
        let point = decls.iter().find(|(n, ..)| n == "Point").unwrap();
        assert!(source[point.2 as usize..point.3 as usize].starts_with("{ x: number"));
        let local = decls.iter().find(|(n, ..)| n == "Local").unwrap();
        assert_eq!(&source[local.2 as usize..local.3 as usize], "number");
        for iface_name in ["BoxProps", "Plain"] {
            let d = decls.iter().find(|(n, ..)| n == iface_name).unwrap();
            assert_eq!(&source[d.2 as usize..d.3 as usize], iface_name);
        }
    }

    #[test]
    fn collect_decls_from_source_matches_program_walk() {
        let source = "export type A = string;\nexport interface B { a: A }\n";
        let via_text = collect_decls_from_source(source);
        let allocator = oxc_allocator::Allocator::default();
        let st = oxc_span::SourceType::default()
            .with_typescript(true)
            .with_module(true);
        let parsed = oxc_parser::Parser::new(&allocator, source, st).parse();
        assert_eq!(via_text, collect_decl_type_spans(&parsed.program));
    }
}
