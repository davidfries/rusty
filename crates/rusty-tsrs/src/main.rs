//! `rusty-tsrs` CLI: inspect resolved TypeScript types and symbols from a project's `tsconfig.json`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use rusty_tsrs::{ProjectOptions, TsrsProject, byte_to_line_col, line_col_to_byte};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Parser, Debug)]
#[command(
    name = "rusty-tsrs",
    version,
    about = "Query tsrs-resolved TypeScript types, symbols and module exports for a tsconfig project"
)]
struct Cli {
    /// Path to tsconfig.json (pass before the subcommand)
    #[arg(long)]
    tsconfig: PathBuf,

    /// Working directory for the tsrs session (defaults to tsconfig's parent directory)
    #[arg(long)]
    cwd: Option<PathBuf>,

    /// Maximum recursive type expansion depth
    #[arg(long)]
    max_depth: Option<usize>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Query the resolved type at positions or spans in a source file
    Type(TypeArgs),
    /// Query symbol / import-alias resolution at positions in a source file
    Symbol(PositionSelector),
    /// List resolved exports of a module file (e.g. types.ts exporting `Point`, `Camera`)
    Exports {
        /// Module source file path (absolute or relative to cwd)
        #[arg(long)]
        file: PathBuf,
        /// Filter to specific export names (repeatable; each is fully expanded). Default: all exports (shallow).
        #[arg(long)]
        name: Vec<String>,
        /// When listing all exports without --name, also expand full types for every export (can be slow on zod schemas).
        #[arg(long)]
        expand_all: bool,
    },
    /// Batch span queries from JSON on stdin (or --input file).
    /// Input: {"queries":[{"file":"...","spans":[[start,end],...],"summary":false}]} or a single object.
    Batch {
        /// Optional JSON input file path (default: read stdin)
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Compact bridge summary: resolved type declarations per file plus batched span types.
    /// Spans file (optional): JSON array of [start, end] UTF-8 byte pairs (max 20,000 total).
    BridgeTypes {
        /// Comma-separated source files (absolute, or relative to cwd)
        #[arg(long, value_delimiter = ',')]
        files: Vec<PathBuf>,
        /// JSON file containing [[start,end], ...] byte spans to resolve for every file
        #[arg(long)]
        spans_file: Option<PathBuf>,
    },
}

#[derive(Args, Debug)]
struct PositionSelector {
    /// Source file path (absolute, or relative to cwd)
    #[arg(long)]
    file: PathBuf,

    /// 0-based UTF-8 byte offset in the file
    #[arg(long, group = "loc")]
    byte: Option<u32>,

    /// 1-based line number (requires --col)
    #[arg(long, group = "loc")]
    line: Option<u32>,

    /// 1-based character column on --line
    #[arg(long, requires = "line")]
    col: Option<u32>,

    /// Find occurrences of this literal text in the file
    #[arg(long, group = "loc")]
    find: Option<String>,

    /// With --find: skip the first N occurrences (default 0)
    #[arg(long, default_value_t = 0)]
    skip: usize,

    /// With --find: maximum number of occurrences to return (default 16)
    #[arg(long, default_value_t = 16)]
    limit: usize,

    /// With --find: byte offset within the matched text to query (default 0).
    /// Alternatively pass --sub to focus on a sub-token inside the match.
    #[arg(long, default_value_t = 0)]
    rel_byte: u32,

    /// With --find: query at this sub-token inside each match (e.g. --find "paint.panel.fill" --sub fill)
    #[arg(long)]
    sub: Option<String>,
}

#[derive(Args, Debug)]
struct TypeArgs {
    #[command(flatten)]
    pos: PositionSelector,

    /// Query an exact byte span (start:end, 0-based UTF-8 byte offsets)
    #[arg(long, value_parser = parse_span_arg)]
    span: Option<(u32, u32)>,

    /// Query over the matched span of --find/--sub (or byte) via tsrs AST node matching
    #[arg(long)]
    exact_span: bool,

    /// When querying a span, treat it as a TypeScript type node (`getTypeFromTypeNode`, e.g. `z.infer<...>`)
    #[arg(long)]
    type_node: bool,
}

fn parse_span_arg(s: &str) -> Result<(u32, u32), String> {
    let (a, b) = s
        .split_once(':')
        .ok_or_else(|| "expected start:end byte offsets".to_string())?;
    let start = a
        .parse::<u32>()
        .map_err(|e| format!("invalid span start: {e}"))?;
    let end = b
        .parse::<u32>()
        .map_err(|e| format!("invalid span end: {e}"))?;
    Ok((start, end))
}

fn read_source(file_key: &str, cwd: &str) -> Result<String> {
    let p = Path::new(file_key);
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else {
        Path::new(cwd).join(p)
    };
    fs::read_to_string(&full).with_context(|| format!("reading {}", full.display()))
}

type ResolvedLocations = (String, Vec<(u32, Option<u32>)>);

/// Resolve all query locations `(byte_offset, optional_span_end)` from CLI position flags.
fn resolve_locations(
    sel: &PositionSelector,
    cwd: &str,
    explicit_span: Option<(u32, u32)>,
) -> Result<ResolvedLocations> {
    let file_abs = if sel.file.is_absolute() {
        sel.file.clone()
    } else {
        Path::new(cwd).join(&sel.file)
    };
    let file_str = file_abs.to_string_lossy().to_string();
    let text = read_source(&file_str, cwd)?;

    let mut out = Vec::new();
    if let Some((s, e)) = explicit_span {
        out.push((s, Some(e)));
        return Ok((file_str, out));
    }
    if let Some(b) = sel.byte {
        let span_end = sel.sub.as_deref().map(|sub| b + sub.len() as u32);
        out.push((b, span_end));
        return Ok((file_str, out));
    }
    if let Some(line) = sel.line {
        let col = sel.col.unwrap_or(1);
        let b = line_col_to_byte(&text, line, col)
            .ok_or_else(|| anyhow::anyhow!("line {line} col {col} out of range in {file_str}"))?;
        let span_end = sel.sub.as_deref().map(|sub| b + sub.len() as u32);
        out.push((b, span_end));
        return Ok((file_str, out));
    }
    if let Some(needle) = &sel.find {
        let mut search_from = 0usize;
        let mut seen = 0usize;
        while let Some(rel) = text[search_from..].find(needle.as_str()) {
            let match_start = search_from + rel;
            if seen >= sel.skip {
                let (off_in_match, span_len) = if let Some(sub) = &sel.sub {
                    let sub_rel = text[match_start..match_start + needle.len()]
                        .find(sub.as_str())
                        .ok_or_else(|| anyhow::anyhow!(
                            "--sub {sub:?} not found inside match {needle:?} at byte {match_start}"
                        ))?;
                    (sub_rel, sub.len())
                } else {
                    (sel.rel_byte as usize, needle.len())
                };
                let byte = (match_start + off_in_match) as u32;
                let end = byte + span_len as u32;
                out.push((byte, Some(end)));
                if out.len() >= sel.limit {
                    break;
                }
            }
            seen += 1;
            search_from = match_start + needle.len().max(1);
        }
        if out.is_empty() {
            bail!(
                "no occurrences of {needle:?} (after skip {}) found in {file_str}",
                sel.skip
            );
        }
        return Ok((file_str, out));
    }

    bail!("provide --byte, --line/--col, --find, or --span")
}

fn snippet_at(text: &str, byte: u32) -> String {
    let start = (byte.saturating_sub(24)) as usize;
    let end = ((byte + 48) as usize).min(text.len());
    let mut s = start.min(text.len());
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    let mut e = end;
    while e < text.len() && !text.is_char_boundary(e) {
        e += 1;
    }
    text[s..e].replace('\n', "\\n")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchFileQuery {
    file: PathBuf,
    #[serde(default)]
    spans: Vec<(u32, u32)>,
    #[serde(default)]
    positions: Vec<u32>,
    #[serde(default)]
    summary: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchInput {
    queries: Vec<BatchFileQuery>,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("rusty-tsrs: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let mut opts = ProjectOptions::for_tsconfig(cli.tsconfig.clone());
    if let Some(cwd) = &cli.cwd {
        opts.cwd = cwd.clone();
    }
    if let Some(depth) = cli.max_depth {
        opts.max_depth = depth;
    }

    let t_open = Instant::now();
    let project = TsrsProject::open(opts)?;
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;

    match &cli.command {
        Command::Type(args) => {
            let (file_str, locations) = resolve_locations(&args.pos, project.cwd(), args.span)?;
            let text = read_source(&file_str, project.cwd())?;
            let t_q = Instant::now();
            let mut results = Vec::with_capacity(locations.len());
            for &(byte, span_end) in &locations {
                let (line, col) = byte_to_line_col(&text, byte);
                let payload = if let Some(end) =
                    span_end.filter(|_| args.exact_span || args.span.is_some())
                {
                    let m = if args.type_node {
                        project.type_from_type_node_at_span(Path::new(&file_str), byte, end)?
                    } else {
                        project.type_at_span(Path::new(&file_str), byte, end)?
                    };
                    serde_json::to_value(&m)?
                } else {
                    let ty = project.type_at_byte_offset(Path::new(&file_str), byte)?;
                    json!({
                        "text": ty.text,
                        "kind": ty.kind,
                        "flags": ty.flags,
                        "aliasName": ty.alias_name,
                        "symbolName": ty.symbol_name,
                        "properties": ty.properties,
                        "element": ty.element,
                        "elements": ty.elements,
                        "constituents": ty.constituents,
                        "signatures": ty.signatures,
                        "expanded": ty.expanded,
                    })
                };
                results.push(json!({
                    "byteOffset": byte,
                    "line": line,
                    "column": col,
                    "snippet": snippet_at(&text, byte),
                    "result": payload,
                }));
            }
            let elapsed_ms = t_q.elapsed().as_secs_f64() * 1000.0;
            let out = json!({
                "tsconfig": project.tsconfig_path(),
                "file": file_str,
                "openMs": open_ms,
                "queryMs": elapsed_ms,
                "count": results.len(),
                "results": results,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Command::Symbol(sel) => {
            let (file_str, locations) = resolve_locations(sel, project.cwd(), None)?;
            let text = read_source(&file_str, project.cwd())?;
            let mut results = Vec::with_capacity(locations.len());
            for &(byte, _) in &locations {
                let (line, col) = byte_to_line_col(&text, byte);
                let info = project.symbol_at_byte_offset(Path::new(&file_str), byte)?;
                results.push(json!({
                    "byteOffset": byte,
                    "line": line,
                    "column": col,
                    "snippet": snippet_at(&text, byte),
                    "symbol": info,
                }));
            }
            let out = json!({
                "tsconfig": project.tsconfig_path(),
                "file": file_str,
                "openMs": open_ms,
                "results": results,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Command::Exports {
            file,
            name,
            expand_all,
        } => {
            let exports = if name.is_empty() {
                if *expand_all {
                    project.module_exports_expanded(file)?
                } else {
                    project.module_exports(file)?
                }
            } else {
                let mut out = Vec::new();
                let mut seen = Vec::new();
                for n in name {
                    if seen.iter().any(|s: &String| s == n) {
                        continue;
                    }
                    seen.push(n.clone());
                    if let Some(info) = project.module_export(file, n)? {
                        out.push(info);
                    }
                }
                out
            };
            let out = json!({
                "tsconfig": project.tsconfig_path(),
                "file": file,
                "openMs": open_ms,
                "count": exports.len(),
                "exports": exports,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Command::Batch { input } => {
            let mut raw = String::new();
            match input {
                Some(path) => raw = fs::read_to_string(path)?,
                None => {
                    std::io::stdin().read_to_string(&mut raw)?;
                }
            }
            let parsed: Vec<BatchFileQuery> =
                if let Ok(wrapped) = serde_json::from_str::<BatchInput>(&raw) {
                    wrapped.queries
                } else if let Ok(many) = serde_json::from_str::<Vec<BatchFileQuery>>(&raw) {
                    many
                } else {
                    vec![serde_json::from_str::<BatchFileQuery>(&raw)?]
                };

            let mut out_groups = Vec::with_capacity(parsed.len());
            for q in parsed {
                let file_key = if q.file.is_absolute() {
                    q.file.clone()
                } else {
                    Path::new(project.cwd()).join(&q.file)
                };
                let t_b = Instant::now();
                if q.summary {
                    let results = if !q.spans.is_empty() {
                        project.type_summaries_at_spans(&file_key, &q.spans)?
                    } else {
                        project.type_summaries_at_byte_offsets(&file_key, &q.positions)?
                    };
                    out_groups.push(json!({
                        "file": q.file,
                        "mode": "summary",
                        "queryMs": t_b.elapsed().as_secs_f64() * 1000.0,
                        "results": results,
                    }));
                } else if !q.spans.is_empty() {
                    let results = project.types_at_spans(&file_key, &q.spans)?;
                    out_groups.push(json!({
                        "file": q.file,
                        "mode": "full",
                        "queryMs": t_b.elapsed().as_secs_f64() * 1000.0,
                        "results": results,
                    }));
                } else {
                    let results = project.types_at_byte_offsets(&file_key, &q.positions)?;
                    out_groups.push(json!({
                        "file": q.file,
                        "mode": "full",
                        "queryMs": t_b.elapsed().as_secs_f64() * 1000.0,
                        "results": results,
                    }));
                }
            }
            println!("{}", serde_json::to_string_pretty(&out_groups)?);
        }
        Command::BridgeTypes {
            files,
            spans_file,
        } => {
            let span_pairs = load_bridge_spans(spans_file.as_deref())?;
            if let Some(ref pairs) = span_pairs
                && pairs.len() > BRIDGE_MAX_SPANS
            {
                bail!(
                    "--spans-file has {} spans; the maximum is {BRIDGE_MAX_SPANS} (memory/output bound)",
                    pairs.len()
                );
            }
            let t_b = Instant::now();
            let mut file_summaries = Vec::with_capacity(files.len());
            for f in files {
                file_summaries.push(bridge_file_summary(&project, f, span_pairs.as_deref())?);
            }
            let out = json!({
                "tsconfig": project.tsconfig_path(),
                "openMs": open_ms,
                "bridgeMs": t_b.elapsed().as_secs_f64() * 1000.0,
                "files": file_summaries,
            });
            // Compact single-line JSON: bounded output for piping into frontend tooling.
            println!("{}", serde_json::to_string(&out)?);
        }
    }
    Ok(())
}

/// Hard caps for the `bridge-types` summary (all outputs stay far below any sane pipe limit).
const BRIDGE_MAX_SPANS: usize = 20_000;
/// Max declaration rows reported per file before truncation.
const BRIDGE_MAX_DECL_ROWS_PER_FILE: usize = 1024;
/// Max span-map entries printed per file before truncation.
const BRIDGE_MAX_SPAN_ENTRIES_PER_FILE: usize = 2000;
/// Refuse to read absurdly large spans files (> 16 MB).
const BRIDGE_MAX_SPANS_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn load_bridge_spans(path: Option<&Path>) -> Result<Option<Vec<(u32, u32)>>> {
    let Some(path) = path else { return Ok(None) };
    let meta = fs::metadata(path)
        .with_context(|| format!("reading spans file {}", path.display()))?;
    if meta.len() > BRIDGE_MAX_SPANS_FILE_BYTES {
        bail!(
            "spans file {} is {} bytes; max is {BRIDGE_MAX_SPANS_FILE_BYTES}",
            path.display(),
            meta.len()
        );
    }
    let raw = fs::read_to_string(path)
        .with_context(|| format!("reading spans file {}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("parsing spans file {} as JSON", path.display()))?;
    let arr = value.as_array().ok_or_else(|| {
        anyhow::anyhow!(
            "spans file {} must contain a JSON array of [start,end] byte pairs",
            path.display()
        )
    })?;
    let mut pairs = Vec::with_capacity(arr.len());
    for item in arr {
        let pair: (u32, u32) = serde_json::from_value(item.clone())
            .with_context(|| format!("invalid span entry {item} in {}", path.display()))?;
        pairs.push(pair);
    }
    Ok(Some(pairs))
}

/// Resolve one file's declarations + optional span map into a compact JSON summary object.
fn bridge_file_summary(
    project: &rusty_tsrs::TsrsProject,
    file: &Path,
    span_pairs: Option<&[(u32, u32)]>,
) -> Result<serde_json::Value> {
    let abs = if file.is_absolute() {
        file.to_path_buf()
    } else {
        Path::new(project.cwd()).join(file)
    };
    let text = read_source(
        &abs.to_string_lossy(),
        project.cwd(),
    )?;
    let decl_spans = rusty_tsrs::bridge::collect_decls_from_source(&text);
    let declaration_truncated = decl_spans.len() > BRIDGE_MAX_DECL_ROWS_PER_FILE;

    let mut declarations = Vec::new();
    for (name, exported, s, e) in decl_spans.into_iter().take(BRIDGE_MAX_DECL_ROWS_PER_FILE) {
        // Alias annotation spans and interface identifier spans both resolve via
        // getTypeFromTypeNode; named_decl_type (module-export lookup) is the robust fallback.
        let mut resolved_via = "unresolved";
        let mut type_ir = None;
        let mut def = None;
        if let Ok(m) = project.type_from_type_node_at_span(&abs, s, e)
            && m.exact_span_match
        {
            let ir = project.to_type_ir(&m.ty);
            if !matches!(ir, rusty_ir::TypeIR::Any | rusty_ir::TypeIR::JsonValue) {
                resolved_via = "typeNode";
                type_ir = Some(ir);
                def = Some(project.to_type_def(&name, &m.ty, exported));
            }
        }
        if type_ir.is_none()
            && let Ok(Some((ir, d))) =
                rusty_tsrs::bridge::named_decl_type(project, &abs, &name, exported)
        {
            resolved_via = "moduleExport";
            type_ir = Some(ir);
            def = Some(d);
        }
        declarations.push(json!({
            "name": name,
            "exported": exported,
            "span": [s, e],
            "resolvedVia": resolved_via,
            "typeIr": type_ir,
            "def": def,
        }));
    }

    let mut span_map_out = Value::Null;
    if let Some(pairs) = span_pairs {
        let t_q = Instant::now();
        let map = rusty_tsrs::bridge::query_batch(project, &abs, pairs)?;
        let truncated = map.len() > BRIDGE_MAX_SPAN_ENTRIES_PER_FILE;
        let entries: Vec<serde_json::Value> = map
            .iter()
            .take(BRIDGE_MAX_SPAN_ENTRIES_PER_FILE)
            .map(|((s, e), ir)| json!([s, e, ir]))
            .collect();
        span_map_out = json!({
            "file": abs,
            "queryMs": t_q.elapsed().as_secs_f64() * 1000.0,
            "count": map.len(),
            "truncated": truncated,
            "entries": entries,
        });
    }

    Ok(json!({
        "file": abs,
        "inProject": project.is_file_in_project(&abs),
        "declarationCount": declarations.len(),
        "declarationRowsTruncated": declaration_truncated,
        "declarations": declarations,
        "spanMap": span_map_out,
    }))
}
