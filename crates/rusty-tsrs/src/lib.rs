//! `rusty-tsrs` — in-process TypeScript type provider for Rusty, backed by `tsrs` 7.1 (the Rust port of
//! the TypeScript 7 type checker).
//!
//! This crate loads a project's `tsconfig.json` into a `tsrs_api::Session` (bundled TypeScript standard
//! libraries over the OS filesystem, no Node process or network needed) and exposes three families of
//! queries over one shared checker session and snapshot:
//!
//! 1. **Expression & span types**: [`TsrsProject::type_at_byte_offset`],
//!    [`TsrsProject::type_at_span`], and batched variants. Exact spans are matched against tsrs's own
//!    AST nodes (UTF-8 byte offsets, trivia-trimmed) and resolved with `getTypeAtLocation`, with
//!    `getTypeAtPosition` (UTF-16 converted) as fallback.
//! 2. **Type nodes (`z.infer<...>` and TS annotations)**: [`TsrsProject::type_from_type_node_at_span`]
//!    uses `getTypeFromTypeNode` on the exact `TypeReference` / type node span.
//! 3. **Symbols, aliases & module exports**: [`TsrsProject::symbol_at_byte_offset`] follows import
//!    aliases (`getAliasedSymbol`) across files and resolves declared/value types;
//!    [`TsrsProject::module_exports`] lists resolved exports of a source file.

pub mod bridge;
mod describe;
pub mod model;
mod spans;
mod wire;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tsrs_api::{Session, SessionOptions};
use tsrs_ast::SourceFile;
use tsrs_core::P;
use tsrs_project::Handle as ProjectHandle;
use tsrs_vfs::{FS, bundled, osvfs};

use spans::FileSpanIndex;

pub use model::{
    NodeTypeMatch, ResolvedParameter, ResolvedProperty, ResolvedSignature, ResolvedType,
    SymbolInfo, SymbolKind, TypeKind, TypeSummary, is_user_named_reference,
};
pub use spans::{byte_to_line_col, byte_to_utf16_in_text, line_col_to_byte};

pub use bridge::{
    collect_decl_type_spans, find_tsconfig, named_decl_type, normalize_named_type_ir,
    query_batch, FileTypeMap, MAX_SPAN_QUERY_CHUNK,
};

/// Batch size for position/location list endpoints (`getTypesAtPositions`, `getTypeAtLocations`).
const POSITION_BATCH_CHUNK: usize = 2048;

/// Configuration for opening a [`TsrsProject`].
#[derive(Debug, Clone)]
pub struct ProjectOptions {
    /// Working directory for module resolution (typically the directory containing `tsconfig.json`).
    /// Relative paths inside `tsconfig` and `file` arguments resolve against this directory.
    pub cwd: PathBuf,
    /// Path to `tsconfig.json` (absolute, or relative to `cwd`).
    pub tsconfig: PathBuf,
    /// Maximum depth of recursive structural type expansion (cycle back-edges are always cut).
    pub max_depth: usize,
    /// Maximum number of AST type nodes expanded in one `ResolvedType` tree (hard size bound).
    pub max_nodes_per_type: usize,
    /// Maximum number of properties expanded per object type.
    pub max_properties: usize,
    /// Maximum number of call signatures expanded per callable type.
    pub max_signatures: usize,
}

impl Default for ProjectOptions {
    fn default() -> Self {
        Self {
            cwd: PathBuf::from("."),
            tsconfig: PathBuf::from("tsconfig.json"),
            max_depth: 6,
            max_nodes_per_type: 1_500,
            max_properties: 64,
            max_signatures: 4,
        }
    }
}

impl ProjectOptions {
    /// Convenience constructor deriving `cwd` from `tsconfig`'s parent directory.
    pub fn for_tsconfig(tsconfig: impl Into<PathBuf>) -> Self {
        let tsconfig = tsconfig.into();
        let cwd = tsconfig
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        Self {
            cwd,
            tsconfig,
            ..Self::default()
        }
    }
}

pub(crate) struct FileCacheEntry {
    pub(crate) source_file: OnceLock<Option<P<SourceFile>>>,
    pub(crate) span_index: OnceLock<Option<Arc<FileSpanIndex>>>,
}

impl FileCacheEntry {
    fn new() -> Self {
        Self {
            source_file: OnceLock::new(),
            span_index: OnceLock::new(),
        }
    }
}

#[derive(Default)]
pub(crate) struct ProviderCaches {
    pub(crate) file_entries: HashMap<String, Arc<FileCacheEntry>>,
    pub(crate) type_text_memo: HashMap<u32, String>,
    pub(crate) summary_memo: HashMap<u32, TypeSummary>,
    pub(crate) symbol_memo: HashMap<String, Option<SymbolInfo>>,
    pub(crate) module_exports_memo: HashMap<String, Arc<Vec<SymbolInfo>>>,
    pub(crate) module_exports_raw: HashMap<String, Arc<Vec<Value>>>,
    pub(crate) named_type_ids: HashMap<u32, String>,
}

/// An open tsrs project session: one `Session`, one `Snapshot`, one configured project handle.
///
/// Type and symbol handles minted by tsrs are scoped to this snapshot and remain valid for the
/// lifetime of `TsrsProject`. Queries take `&self` and serialize checker access internally so callers
/// can share a provider across modules without managing per-expression sessions or processes.
pub struct TsrsProject {
    session: Arc<Session>,
    request_lock: Mutex<()>,
    cwd: String,
    tsconfig_path: PathBuf,
    snapshot_id: u64,
    project_handle: u64,
    project_id: String,
    source_files: Vec<String>,
    source_files_lower: HashSet<String>,
    max_depth: usize,
    max_nodes_per_type: usize,
    max_properties: usize,
    max_signatures: usize,
    pub(crate) caches: Mutex<ProviderCaches>,
}

impl TsrsProject {
    /// Open `tsconfig.json` and build an initial tsrs snapshot/program.
    ///
    /// Fails early (so callers can fall back to hand-rolled inference) when `tsconfig` does not exist,
    /// cannot be parsed by tsrs, or no matching configured project is loaded.
    pub fn open(options: ProjectOptions) -> Result<Self> {
        let cwd_path = make_absolute(&options.cwd, &std::env::current_dir()?);
        let tsconfig_abs = if options.tsconfig.is_absolute() {
            normalize_lexical(&options.tsconfig)
        } else {
            normalize_lexical(&cwd_path.join(&options.tsconfig))
        };
        if !tsconfig_abs.is_file() {
            bail!(
                "tsconfig.json not found at {}; tsrs type provider unavailable",
                tsconfig_abs.display()
            );
        }
        let cwd = path_to_slashes(&cwd_path);
        let tsconfig_str = path_to_slashes(&tsconfig_abs);

        // Bundled lib.*.d.ts virtual filesystem layered over the OS filesystem (same as `tsrs --api`).
        let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(osvfs::fs()));
        let session_options =
            SessionOptions::new(cwd.clone(), bundled::default_lib_path(), fs, false);
        let session = Session::new(session_options);

        let snapshot_resp = match wire::call_json(
            &session,
            "createSnapshot",
            &json!({ "openProjects": [tsconfig_str.clone()] }),
        ) {
            Ok(v) => v,
            Err(e) => {
                session.close();
                return Err(e).with_context(|| {
                    format!(
                        "creating tsrs snapshot for tsconfig {}",
                        tsconfig_abs.display()
                    )
                });
            }
        };

        let snapshot_id = snapshot_resp
            .get("snapshot")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                anyhow!("createSnapshot response missing snapshot id: {snapshot_resp}")
            })?;
        let projects = snapshot_resp
            .get("projects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let target_norm = tsconfig_str.to_ascii_lowercase();
        let chosen = projects
            .iter()
            .find(|p| {
                p.get("configFileName")
                    .and_then(Value::as_str)
                    .is_some_and(|c| normalize_slashes_str(c).to_ascii_lowercase() == target_norm)
            })
            .or_else(|| projects.first())
            .cloned();
        let Some(chosen) = chosen else {
            session.close();
            bail!(
                "tsrs created snapshot {snapshot_id} with no configured project for {}",
                tsconfig_abs.display()
            );
        };
        let project_handle = chosen
            .get("handle")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow!("project response missing numeric `handle`: {chosen}"))?;
        let project_id = match chosen.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        };

        let source_names_val = wire::call_json(
            &session,
            "getSourceFileNames",
            &json!({ "snapshot": snapshot_id, "project": project_handle }),
        );
        let source_names_val = match source_names_val {
            Ok(v) => v,
            Err(e) => {
                session.close();
                return Err(e).context("querying source file names from tsrs snapshot");
            }
        };
        let source_files: Vec<String> = source_names_val
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let source_files_lower = source_files
            .iter()
            .map(|s| normalize_slashes_str(s).to_ascii_lowercase())
            .collect();

        Ok(Self {
            session,
            request_lock: Mutex::new(()),
            cwd,
            tsconfig_path: tsconfig_abs,
            snapshot_id,
            project_handle,
            project_id,
            source_files,
            source_files_lower,
            max_depth: options.max_depth,
            max_nodes_per_type: options.max_nodes_per_type,
            max_properties: options.max_properties,
            max_signatures: options.max_signatures,
            caches: Mutex::new(ProviderCaches::default()),
        })
    }

    /// Open using `ProjectOptions::for_tsconfig`.
    pub fn open_tsconfig(tsconfig: impl AsRef<Path>) -> Result<Self> {
        Self::open(ProjectOptions::for_tsconfig(
            tsconfig.as_ref().to_path_buf(),
        ))
    }

    pub fn tsconfig_path(&self) -> &Path {
        &self.tsconfig_path
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn snapshot_id(&self) -> u64 {
        self.snapshot_id
    }

    pub fn project_handle(&self) -> u64 {
        self.project_handle
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    /// All source file names loaded into this tsrs `Program` (including bundled libs and `node_modules` `.d.ts`).
    pub fn source_files(&self) -> &[String] {
        &self.source_files
    }

    /// Whether `file` is part of the loaded tsrs `Program` (used by fallback logic when files are excluded).
    pub fn is_file_in_project(&self, file: &Path) -> bool {
        let key = self.normalize_file_key(file);
        self.source_files_lower.contains(&key.to_ascii_lowercase())
    }

    pub(crate) fn lock_request(&self) -> MutexGuard<'_, ()> {
        self.request_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn lock_caches(&self) -> MutexGuard<'_, ProviderCaches> {
        self.caches.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn base_params(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert("snapshot".to_string(), json!(self.snapshot_id));
        m.insert("project".to_string(), json!(self.project_handle));
        m
    }

    pub(crate) fn req_json(&self, method: &str, params: &Value) -> Result<Value> {
        let _guard = self.lock_request();
        wire::call_json(&self.session, method, params)
    }

    pub(crate) fn batch_requests(&self, requests: &[Value]) -> Result<Vec<wire::BatchItemResult>> {
        let _guard = self.lock_request();
        wire::batch_json(&self.session, requests)
    }

    pub(crate) fn make_params(&self, extra: &[(&str, Value)]) -> Value {
        let mut m = self.base_params();
        for (k, v) in extra {
            m.insert((*k).to_string(), v.clone());
        }
        Value::Object(m)
    }

    /// Normalize `file` (absolute, or relative to `cwd`) to an absolute forward-slash path string.
    pub(crate) fn normalize_file_key(&self, file: &Path) -> String {
        if let Some(s) = file.to_str() {
            // Handle bundled paths verbatim (e.g. bundled:///libs/lib.es5.d.ts).
            if s.starts_with("bundled:") || s.starts_with("file:") {
                return normalize_slashes_str(s);
            }
        }
        let p = if file.is_absolute() {
            normalize_lexical(file)
        } else {
            normalize_lexical(&Path::new(&self.cwd).join(file))
        };
        path_to_slashes(&p)
    }

    fn file_entry(&self, file_key: &str) -> Arc<FileCacheEntry> {
        {
            let caches = self.lock_caches();
            if let Some(entry) = caches.file_entries.get(file_key) {
                return Arc::clone(entry);
            }
        }
        let mut caches = self.lock_caches();
        Arc::clone(
            caches
                .file_entries
                .entry(file_key.to_string())
                .or_insert_with(|| Arc::new(FileCacheEntry::new())),
        )
    }

    pub(crate) fn source_file_ptr(&self, file_key: &str) -> Result<Option<P<SourceFile>>> {
        let entry = self.file_entry(file_key);
        if let Some(cached) = entry.source_file.get() {
            return Ok(*cached);
        }
        let computed: Option<P<SourceFile>> = {
            let _guard = self.lock_request();
            let sd = self.session.snapshot_data(self.snapshot_id)?;
            let program = sd.get_program(ProjectHandle(self.project_handle))?;
            program.get_source_file(file_key)
        };
        let _ = entry.source_file.set(computed);
        Ok(computed)
    }

    pub(crate) fn span_index(&self, file_key: &str) -> Result<Option<Arc<FileSpanIndex>>> {
        let entry = self.file_entry(file_key);
        if let Some(cached) = entry.span_index.get() {
            return Ok(cached.clone());
        }
        let computed = match self.source_file_ptr(file_key)? {
            Some(sf) => {
                let _guard = self.lock_request();
                Some(Arc::new(FileSpanIndex::build(sf)))
            }
            None => None,
        };
        let _ = entry.span_index.set(computed.clone());
        Ok(computed)
    }

    /// Convert a UTF-8 byte offset in `file` to the UTF-16 position tsrs position methods expect.
    pub fn utf16_position(&self, file: &Path, byte_offset: u32) -> Result<u32> {
        let file_key = self.normalize_file_key(file);
        if let Some(sf) = self.source_file_ptr(&file_key)? {
            return Ok(spans::byte_to_utf16(sf, byte_offset));
        }
        let text = fs::read_to_string(&file_key)
            .with_context(|| format!("reading source file {file_key} for UTF-16 conversion"))?;
        Ok(spans::byte_to_utf16_in_text(&text, byte_offset))
    }

    fn type_response_at_utf16(&self, file_key: &str, utf16_pos: u32) -> Result<Value> {
        self.req_json(
            "getTypeAtPosition",
            &self.make_params(&[("file", json!(file_key)), ("position", json!(utf16_pos))]),
        )
    }

    fn describe_single_response(&self, ty_resp: &Value) -> Result<ResolvedType> {
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let ty = self.describe_type(&mut ctx, ty_resp, 0)?;
        Ok(ty)
    }

    /// Resolved type at a UTF-8 byte offset (`getTypeAtPosition` + structural expansion).
    pub fn type_at_byte_offset(&self, file: &Path, byte_offset: u32) -> Result<ResolvedType> {
        let utf16 = self.utf16_position(file, byte_offset)?;
        self.type_at_utf16_position(file, utf16)
    }

    /// Resolved type at a UTF-16 code-unit position (`getTypeAtPosition` + structural expansion).
    pub fn type_at_utf16_position(&self, file: &Path, position: u32) -> Result<ResolvedType> {
        let file_key = self.normalize_file_key(file);
        let ty_resp = self.type_response_at_utf16(&file_key, position)?;
        self.describe_single_response(&ty_resp)
    }

    /// Batch resolved types at multiple UTF-8 byte offsets in one file (one `getTypesAtPositions`
    /// call per chunk, shared memoization across all returned types).
    pub fn types_at_byte_offsets(
        &self,
        file: &Path,
        byte_offsets: &[u32],
    ) -> Result<Vec<ResolvedType>> {
        let file_key = self.normalize_file_key(file);
        let mut utf16_positions = Vec::with_capacity(byte_offsets.len());
        for &b in byte_offsets {
            utf16_positions.push(self.utf16_position(file, b)?);
        }
        self.types_at_utf16_positions_inner(&file_key, &utf16_positions)
    }

    pub(crate) fn types_at_utf16_positions_inner(
        &self,
        file_key: &str,
        utf16_positions: &[u32],
    ) -> Result<Vec<ResolvedType>> {
        let type_resps = self.collect_type_resps_at_utf16(file_key, utf16_positions)?;
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let mut out = Vec::with_capacity(type_resps.len());
        for tr in &type_resps {
            out.push(self.describe_type(&mut ctx, tr, 0)?);
        }
        Ok(out)
    }

    /// Resolved type at an exact source byte span (`start_byte..end_byte`).
    ///
    /// Looks up the tsrs AST node with the same span (trimming leading trivia) and calls
    /// `getTypeAtLocation` on it — so `p.x` (`PropertyAccessExpression`) yields the member's type,
    /// and a `CallExpression` yields the call's return type. Falls back to `getTypeAtPosition` at
    /// `start_byte` when no exact node span matches (`exact_span_match == false`).
    pub fn type_at_span(
        &self,
        file: &Path,
        start_byte: u32,
        end_byte: u32,
    ) -> Result<NodeTypeMatch> {
        self.type_at_span_inner(file, start_byte, end_byte, false, None)
    }

    /// Like [`Self::type_at_span`], but with an explicit per-lookup expansion budget
    /// (`max_nodes`, `max_depth`) so high-volume callers cannot trigger deep expansion of
    /// complex generic types (e.g. Zod method chains) on a single span.
    pub fn type_at_span_with_budget(
        &self,
        file: &Path,
        start_byte: u32,
        end_byte: u32,
        max_nodes: usize,
        max_depth: usize,
    ) -> Result<NodeTypeMatch> {
        self.type_at_span_inner(
            file,
            start_byte,
            end_byte,
            false,
            Some((max_nodes, max_depth)),
        )
    }

    /// Resolved type of a TypeScript *type node* span (e.g. `TSTypeReference` `Point`,
    /// `z.infer<typeof pointSchema>`, `Partial<T>`, `T[]`) via `getTypeFromTypeNode`.
    pub fn type_from_type_node_at_span(
        &self,
        file: &Path,
        start_byte: u32,
        end_byte: u32,
    ) -> Result<NodeTypeMatch> {
        self.type_at_span_inner(file, start_byte, end_byte, true, None)
    }

    /// Batch resolved types for many `(start_byte, end_byte)` spans in one file.
    ///
    /// Resolves exact AST node handles in one pass, queries them via batched `getTypeAtLocations`
    /// (and `getTypesAtPositions` for non-exact spans), and expands each result with its own bounded
    /// per-type node budget. Preferred over calling `type_at_span` in a loop.
    pub fn types_at_spans(&self, file: &Path, spans: &[(u32, u32)]) -> Result<Vec<NodeTypeMatch>> {
        self.types_at_spans_mode(file, spans, false)
    }

    /// Batch `type_from_type_node_at_span` over many type-node spans in one file.
    pub fn type_node_types_at_spans(
        &self,
        file: &Path,
        spans: &[(u32, u32)],
    ) -> Result<Vec<NodeTypeMatch>> {
        self.types_at_spans_mode(file, spans, true)
    }

    fn types_at_spans_mode(
        &self,
        file: &Path,
        spans: &[(u32, u32)],
        prefer_type_node: bool,
    ) -> Result<Vec<NodeTypeMatch>> {
        let file_key = self.normalize_file_key(file);
        let span_index = self.span_index(&file_key)?;
        let mut out: Vec<Option<NodeTypeMatch>> = vec![None; spans.len()];
        let mut handle_spans: Vec<(usize, String, u32, String)> = Vec::new();
        let mut fallback: Vec<(usize, u32)> = Vec::new();

        for (i, &(s, e)) in spans.iter().enumerate() {
            let mut matched = None;
            if let Some(index) = &span_index
                && let Some(node) = spans::node_for_span(index, s, e, prefer_type_node) {
                    let handle_resp = {
                        let _guard = self.lock_request();
                        self.session
                            .node_handle_from(node)
                            .map_err(anyhow::Error::new)?
                    };
                    if let Some(rh) = wire::to_request_node_handle(&handle_resp) {
                        matched = Some((rh, format!("{:?}", node.kind())));
                    }
                }
            match matched {
                Some((rh, kind_name)) => {
                    handle_spans.push((i, rh, s, kind_name));
                }
                None => fallback.push((i, self.utf16_position(file, s)?)),
            }
        }

        let mut handle_resps: Vec<Option<Value>> = vec![None; handle_spans.len()];
        for (ci, chunk) in handle_spans.chunks(POSITION_BATCH_CHUNK).enumerate() {
            if prefer_type_node {
                // `getTypeFromTypeNode` takes a single location; batch individual calls via batchRequests.
                let reqs: Vec<Value> = chunk
                    .iter()
                    .map(|(_, h, _, _)| {
                        json!({
                            "method": "getTypeFromTypeNode",
                            "params": self.make_params(&[("location", json!(h))]),
                        })
                    })
                    .collect();
                let results = self.batch_requests(&reqs)?;
                for (off, item) in results.into_iter().enumerate() {
                    if let Ok(v) = item.result {
                        handle_resps[ci * POSITION_BATCH_CHUNK + off] = Some(v);
                    }
                }
            } else {
                let locations: Vec<&str> = chunk.iter().map(|(_, h, _, _)| h.as_str()).collect();
                let resp = self.req_json(
                    "getTypeAtLocations",
                    &self.make_params(&[("locations", json!(locations))]),
                )?;
                for (off, val) in resp.as_array().into_iter().flatten().enumerate() {
                    handle_resps[ci * POSITION_BATCH_CHUNK + off] = Some(val.clone());
                }
            }
        }
        for (k, (idx, _, start_byte, kind_name)) in handle_spans.into_iter().enumerate() {
            if let Some(tr) = &handle_resps[k] {
                let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
                let ty = self.describe_type(&mut ctx, tr, 0)?;
                out[idx] = Some(NodeTypeMatch {
                    ty,
                    exact_span_match: true,
                    tsrs_node_kind: Some(kind_name),
                    utf16_position: self.utf16_position(file, start_byte)?,
                });
            }
        }

        let fb_positions: Vec<u32> = fallback.iter().map(|(_, p)| *p).collect();
        let fb_resps = self.collect_type_resps_at_utf16(&file_key, &fb_positions)?;
        for ((idx, utf16_pos), tr) in fallback.into_iter().zip(fb_resps) {
            let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
            let ty = self.describe_type(&mut ctx, &tr, 0)?;
            out[idx] = Some(NodeTypeMatch {
                ty,
                exact_span_match: false,
                tsrs_node_kind: None,
                utf16_position: utf16_pos,
            });
        }

        Ok(out.into_iter().flatten().collect())
    }

    fn type_at_span_inner(
        &self,
        file: &Path,
        start_byte: u32,
        end_byte: u32,
        prefer_type_node: bool,
        budget: Option<(usize, usize)>,
    ) -> Result<NodeTypeMatch> {
        let describe_one = |resp: &Value| -> Result<ResolvedType> {
            let mut ctx = match budget {
                Some((n, d)) => describe::DescribeContext::with_budget_and_depth(n, d),
                None => describe::DescribeContext::with_budget(self.max_nodes_per_type),
            };
            self.describe_type(&mut ctx, resp, 0)
        };
        let file_key = self.normalize_file_key(file);
        let utf16_pos = self.utf16_position(file, start_byte)?;
        if let Some(index) = self.span_index(&file_key)?
            && let Some(node) = spans::node_for_span(&index, start_byte, end_byte, prefer_type_node)
        {
            let handle_resp = {
                let _guard = self.lock_request();
                self.session
                    .node_handle_from(node)
                    .map_err(anyhow::Error::new)?
            };
            if let Some(req_handle) = wire::to_request_node_handle(&handle_resp) {
                let method = if prefer_type_node {
                    "getTypeFromTypeNode"
                } else {
                    "getTypeAtLocation"
                };
                let ty_resp = self.req_json(
                    method,
                    &self.make_params(&[("location", json!(req_handle))]),
                )?;
                let ty = describe_one(&ty_resp)?;
                return Ok(NodeTypeMatch {
                    ty,
                    exact_span_match: true,
                    tsrs_node_kind: Some(format!("{:?}", node.kind())),
                    utf16_position: utf16_pos,
                });
            }
        }
        let ty_resp = self.type_response_at_utf16(&file_key, utf16_pos)?;
        let ty = describe_one(&ty_resp)?;
        Ok(NodeTypeMatch {
            ty,
            exact_span_match: false,
            tsrs_node_kind: None,
            utf16_position: utf16_pos,
        })
    }

    /// Cheap (non-structural) type summaries for a batch of UTF-8 byte offsets in one file.
    /// Ideal for high-volume expression typing where callers only need `typeToString` + kind/flags
    /// and will lazily expand properties only where needed.
    pub fn type_summaries_at_byte_offsets(
        &self,
        file: &Path,
        byte_offsets: &[u32],
    ) -> Result<Vec<TypeSummary>> {
        let file_key = self.normalize_file_key(file);
        let mut utf16_positions = Vec::with_capacity(byte_offsets.len());
        for &b in byte_offsets {
            utf16_positions.push(self.utf16_position(file, b)?);
        }
        self.type_summaries_at_utf16_inner(&file_key, &utf16_positions)
    }

    fn type_summaries_at_utf16_inner(
        &self,
        file_key: &str,
        utf16_positions: &[u32],
    ) -> Result<Vec<TypeSummary>> {
        let type_resps = self.collect_type_resps_at_utf16(file_key, utf16_positions)?;
        self.summarize_type_responses(&type_resps)
    }

    /// Cheap type summaries for a batch of `(start_byte, end_byte)` spans in one file using exact
    /// AST node handles (`getTypeAtLocations`) with position fallback.
    pub fn type_summaries_at_spans(
        &self,
        file: &Path,
        spans: &[(u32, u32)],
    ) -> Result<Vec<TypeSummary>> {
        let file_key = self.normalize_file_key(file);
        let span_index = self.span_index(&file_key)?;

        let mut type_resps: Vec<Option<Value>> = vec![None; spans.len()];
        let mut handle_spans: Vec<(usize, String)> = Vec::new();
        let mut fallback_spans: Vec<(usize, u32)> = Vec::new();

        for (i, &(s, e)) in spans.iter().enumerate() {
            let mut matched_handle = None;
            if let Some(index) = &span_index
                && let Some(node) = spans::node_for_span(index, s, e, false)
            {
                let handle_resp = {
                    let _guard = self.lock_request();
                    self.session
                        .node_handle_from(node)
                        .map_err(anyhow::Error::new)?
                };
                matched_handle = wire::to_request_node_handle(&handle_resp);
            }
            match matched_handle {
                Some(h) => handle_spans.push((i, h)),
                None => fallback_spans.push((i, self.utf16_position(file, s)?)),
            }
        }

        for chunk in handle_spans.chunks(POSITION_BATCH_CHUNK) {
            let locations: Vec<&str> = chunk.iter().map(|(_, h)| h.as_str()).collect();
            let resp = self.req_json(
                "getTypeAtLocations",
                &self.make_params(&[("locations", json!(locations))]),
            )?;
            for ((idx, _), val) in chunk.iter().zip(resp.as_array().into_iter().flatten()) {
                type_resps[*idx] = Some(val.clone());
            }
        }
        let pos_refs: Vec<u32> = fallback_spans.iter().map(|(_, p)| *p).collect();
        let fallback_resps = self.collect_type_resps_at_utf16(&file_key, &pos_refs)?;
        for ((idx, _), val) in fallback_spans.iter().zip(fallback_resps) {
            type_resps[*idx] = Some(val);
        }

        let merged: Vec<Value> = type_resps.into_iter().flatten().collect();
        self.summarize_type_responses(&merged)
    }

    fn collect_type_resps_at_utf16(
        &self,
        file_key: &str,
        utf16_positions: &[u32],
    ) -> Result<Vec<Value>> {
        let mut out = Vec::with_capacity(utf16_positions.len());
        for chunk in utf16_positions.chunks(POSITION_BATCH_CHUNK) {
            let resp = self.req_json(
                "getTypesAtPositions",
                &self.make_params(&[("file", json!(file_key)), ("positions", json!(chunk))]),
            )?;
            out.extend(resp.as_array().cloned().unwrap_or_default());
        }
        Ok(out)
    }

    fn summarize_type_responses(&self, resps: &[Value]) -> Result<Vec<TypeSummary>> {
        describe::summarize_types(self, resps)
    }

    /// Symbol at a UTF-8 byte offset (`getSymbolAtPosition`), following import aliases via
    /// `getAliasedSymbol` and resolving the target's declared/value type.
    pub fn symbol_at_byte_offset(
        &self,
        file: &Path,
        byte_offset: u32,
    ) -> Result<Option<SymbolInfo>> {
        let utf16 = self.utf16_position(file, byte_offset)?;
        let file_key = self.normalize_file_key(file);
        let sym_resp = self.req_json(
            "getSymbolAtPosition",
            &self.make_params(&[("file", json!(file_key)), ("position", json!(utf16))]),
        )?;
        if sym_resp.is_null() {
            return Ok(None);
        }
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let info = self.describe_symbol_info(&mut ctx, &sym_resp)?;
        Ok(info)
    }

    /// Batch symbol lookup for multiple UTF-8 byte offsets in one file (`getSymbolsAtPositions`).
    pub fn symbols_at_byte_offsets(
        &self,
        file: &Path,
        byte_offsets: &[u32],
    ) -> Result<Vec<Option<SymbolInfo>>> {
        let file_key = self.normalize_file_key(file);
        let mut positions = Vec::with_capacity(byte_offsets.len());
        for &b in byte_offsets {
            positions.push(self.utf16_position(file, b)?);
        }
        let mut raw_symbols = Vec::with_capacity(positions.len());
        for chunk in positions.chunks(POSITION_BATCH_CHUNK) {
            let resp = self.req_json(
                "getSymbolsAtPositions",
                &self.make_params(&[("file", json!(file_key)), ("positions", json!(chunk))]),
            )?;
            raw_symbols.extend(resp.as_array().cloned().unwrap_or_default());
        }
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let mut out = Vec::with_capacity(raw_symbols.len());
        for s in &raw_symbols {
            if s.is_null() {
                out.push(None);
            } else {
                out.push(self.describe_symbol_info(&mut ctx, s)?);
            }
        }
        Ok(out)
    }

    /// List resolved exports of a source file (`getSymbolOfSourceFile` + `getExportsOfModule`).
    ///
    /// Each `SymbolInfo`'s `declared_type` / `value_type` is populated as a **shallow root**
    /// (`text`, `kind`, `flags`, alias/symbol names, and `tsrs_type_id`, with `expanded: false` and no
    /// recursive member expansion). This makes listing all exports of a large schema module fast
    /// (zod schema value types have dozens of overloaded generic methods). Use [`Self::module_export`]
    /// for a fully expanded single export, or [`Self::module_exports_expanded`] to expand every export.
    /// Results are cached for the lifetime of this snapshot.
    pub fn module_exports(&self, file: &Path) -> Result<Vec<SymbolInfo>> {
        let file_key = self.normalize_file_key(file);
        if let Some(cached) = self.lock_caches().module_exports_memo.get(&file_key) {
            return Ok((**cached).clone());
        }
        let raw = self.module_exports_raw(&file_key)?;
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let mut exports = Vec::with_capacity(raw.len());
        for s in raw.iter() {
            if let Some(info) = self.describe_symbol_info_mode(&mut ctx, s, false)? {
                exports.push(info);
            }
        }
        let arc = Arc::new(exports);
        self.lock_caches()
            .module_exports_memo
            .insert(file_key, Arc::clone(&arc));
        Ok((*arc).clone())
    }

    /// Like [`Self::module_exports`], but fully expands declared/value types for every export.
    /// Prefer [`Self::module_export`] when only a few named types are needed.
    pub fn module_exports_expanded(&self, file: &Path) -> Result<Vec<SymbolInfo>> {
        let file_key = self.normalize_file_key(file);
        let raw = self.module_exports_raw(&file_key)?;
        let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
        let mut exports = Vec::with_capacity(raw.len());
        for s in raw.iter() {
            if let Some(info) = self.describe_symbol_info_mode(&mut ctx, s, true)? {
                exports.push(info);
            }
        }
        Ok(exports)
    }

    fn module_exports_raw(&self, file_key: &str) -> Result<Arc<Vec<Value>>> {
        if let Some(cached) = self.lock_caches().module_exports_raw.get(file_key) {
            return Ok(Arc::clone(cached));
        }
        let file_sym = self.req_json(
            "getSymbolOfSourceFile",
            &self.make_params(&[("file", json!(file_key))]),
        )?;
        let raw = if file_sym.is_null() {
            Vec::new()
        } else {
            let exports_val = self.req_json(
                "getExportsOfModule",
                &self.make_params(&[("symbol", file_sym["reference"].clone())]),
            )?;
            exports_val.as_array().cloned().unwrap_or_default()
        };
        let arc = Arc::new(raw);
        self.lock_caches()
            .module_exports_raw
            .insert(file_key.to_string(), Arc::clone(&arc));
        Ok(arc)
    }

    /// Look up a single export by name and fully expand its declared/value types structurally.
    pub fn module_export(&self, file: &Path, name: &str) -> Result<Option<SymbolInfo>> {
        let file_key = self.normalize_file_key(file);
        let raw = self.module_exports_raw(&file_key)?;
        let direct = raw
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(name));
        let chosen = match direct {
            Some(s) => Some(s.clone()),
            None => {
                // Fallback: match target symbol name through alias re-exports (e.g. `Point` in barrel).
                let shallow = self.module_exports(file)?;
                shallow
                    .iter()
                    .position(|e| e.aliased_name.as_deref() == Some(name))
                    .and_then(|idx| raw.get(idx).cloned())
            }
        };
        match chosen {
            Some(sym) => {
                let mut ctx = describe::DescribeContext::with_budget(self.max_nodes_per_type);
                let info = self.describe_symbol_info_mode(&mut ctx, &sym, true)?;
                Ok(info)
            }
            None => Ok(None),
        }
    }

    /// Pre-register named exported types (type aliases, interfaces, classes, enums) from `files` into
    /// the canonical-name table used by [`TsrsProject::to_type_ir`].
    ///
    /// When a structural object type's `type_id` matches a named type declaration (for example `Point`
    /// defined as `z.infer<typeof pointSchema>`), `to_type_ir` emits `TypeIR::Named("Point")` instead of
    /// duplicating an `InlineStruct` — keeping every reference to `Point` on the same Rust struct type.
    pub fn index_named_types_in_files<'a, I>(&self, files: I) -> Result<usize>
    where
        I: IntoIterator<Item = &'a Path>,
    {
        let mut registered = 0usize;
        for file in files {
            for export in self.module_exports(file)? {
                if !matches!(
                    export.kind,
                    SymbolKind::TypeAlias
                        | SymbolKind::Interface
                        | SymbolKind::Class
                        | SymbolKind::Enum
                ) {
                    continue;
                }
                let type_name = export.aliased_name.as_deref().unwrap_or(&export.name);
                if !is_user_named_reference(type_name) {
                    continue;
                }
                if let Some(dt) = &export.declared_type
                    && let Some(type_id) = dt.tsrs_type_id
                {
                    let mut caches = self.lock_caches();
                    caches
                        .named_type_ids
                        .entry(type_id)
                        .or_insert_with(|| type_name.to_string());
                    registered += 1;
                }
            }
        }
        Ok(registered)
    }

    pub(crate) fn register_alias_declared_type(
        &self,
        symbol_name: &str,
        type_id: u32,
        kind: SymbolKind,
    ) {
        if matches!(
            kind,
            SymbolKind::TypeAlias | SymbolKind::Interface | SymbolKind::Class | SymbolKind::Enum
        ) && is_user_named_reference(symbol_name)
        {
            self.lock_caches()
                .named_type_ids
                .entry(type_id)
                .or_insert_with(|| symbol_name.to_string());
        }
    }

    pub(crate) fn lookup_named_type(&self, type_id: u32) -> Option<String> {
        self.lock_caches().named_type_ids.get(&type_id).cloned()
    }

    /// Convert a `ResolvedType` into `rusty_ir::TypeIR` using this project's canonical named types.
    pub fn to_type_ir(&self, ty: &ResolvedType) -> rusty_ir::TypeIR {
        ty.to_type_ir_resolving(&|id| self.lookup_named_type(id), &mut HashSet::new())
    }

    /// Convert a `ResolvedType` into a named `rusty_ir::TypeDef` declaration.
    pub fn to_type_def(&self, name: &str, ty: &ResolvedType, exported: bool) -> rusty_ir::TypeDef {
        ty.to_type_def_resolving(
            name,
            exported,
            &|id| self.lookup_named_type(id),
            &mut HashSet::new(),
        )
    }

    /// Semantic diagnostics from tsrs for `files` (or for the whole project when `None`).
    pub fn semantic_diagnostics(&self, files: Option<&[PathBuf]>) -> Result<Value> {
        let mut params = self.base_params();
        if let Some(paths) = files {
            let docs: Vec<String> = paths.iter().map(|p| self.normalize_file_key(p)).collect();
            params.insert("files".to_string(), json!(docs));
        }
        self.req_json("getSemanticDiagnostics", &Value::Object(params))
    }
}

impl std::fmt::Debug for TsrsProject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TsrsProject")
            .field("tsconfig_path", &self.tsconfig_path)
            .field("cwd", &self.cwd)
            .field("snapshot_id", &self.snapshot_id)
            .field("project_handle", &self.project_handle)
            .field("project_id", &self.project_id)
            .finish_non_exhaustive()
    }
}

impl Drop for TsrsProject {
    fn drop(&mut self) {
        let _ = wire::call_json(
            &self.session,
            "release",
            &json!({ "snapshot": self.snapshot_id }),
        );
        self.session.close();
    }
}

pub(crate) fn symbol_ref_cache_key(reference: &Value) -> String {
    let kind = reference.get("kind").and_then(Value::as_u64).unwrap_or(0);
    let id = reference.get("id").and_then(Value::as_u64).unwrap_or(0);
    if kind == 0 {
        let file = reference
            .get("file")
            .and_then(|f| f.get("fileName").or_else(|| f.get("path")))
            .and_then(Value::as_str)
            .unwrap_or("");
        format!("f:{file}:{id}")
    } else {
        let snap = reference
            .get("snapshot")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        format!("s:{snap}:{id}")
    }
}

pub(crate) fn json_u32(v: Option<&Value>) -> u32 {
    v.and_then(Value::as_u64).unwrap_or(0) as u32
}

fn normalize_slashes_str(s: &str) -> String {
    s.replace('\\', "/")
}

pub(crate) fn path_to_slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Lexical normalization of an absolute path (resolves `.` and `..` without following symlinks so
/// caller-provided path spellings such as `/var/...` on macOS stay consistent between tsconfig and files).
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn make_absolute(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_lexical(path)
    } else {
        normalize_lexical(&base.join(path))
    }
}
