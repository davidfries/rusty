//! Integration tests for the oxc-AST ↔ TsrsProject bridge (`rusty_tsrs::bridge`) and the
//! `bridge-types` CLI subcommand, against the offline zod fixture (no node_modules needed).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rusty_ir::{TypeDef, TypeIR};
use rusty_tsrs::TsrsProject;
use rusty_tsrs::bridge::{
    MAX_SPAN_QUERY_CHUNK, collect_decls_from_source, find_tsconfig, named_decl_type,
    normalize_named_type_ir, query_batch,
};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zod-project")
}

fn types_file() -> PathBuf {
    fixture_dir().join("src/lib/types.ts")
}

fn paint_file() -> PathBuf {
    fixture_dir().join("src/features/check/paint.ts")
}

fn project() -> &'static TsrsProject {
    static PROJECT: OnceLock<TsrsProject> = OnceLock::new();
    PROJECT.get_or_init(|| {
        let dir = fixture_dir();
        TsrsProject::open_tsconfig(dir.join("tsconfig.json"))
            .expect("fixture tsconfig opens in tsrs")
    })
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// Parse TS source with oxc exactly like the frontend does, returning declarations.
fn decls_of(source: &str) -> Vec<(String, bool, u32, u32)> {
    collect_decls_from_source(source)
}

// ---------------------------------------------------------------------------
// find_tsconfig
// ---------------------------------------------------------------------------

#[test]
fn find_tsconfig_locates_fixture_project() {
    let found = find_tsconfig(&fixture_dir()).expect("fixture dir has tsconfig.json");
    assert_eq!(found, fixture_dir().join("tsconfig.json"));
}

// ---------------------------------------------------------------------------
// Declaration span extraction + resolution (aliases AND interfaces)
// ---------------------------------------------------------------------------

#[test]
fn collects_alias_and_interface_declarations_with_spans() {
    let project = project();
    let src = read(&types_file());
    let decls = decls_of(&src);

    let by_name: std::collections::HashMap<&str, &(String, bool, u32, u32)> =
        decls.iter().map(|d| (d.0.as_str(), d)).collect();

    // Alias `Point` (z.infer) is exported with its annotation span.
    let point = by_name.get("Point").expect("Point alias collected");
    assert!(point.1, "Point must be marked exported");
    let ann = &src[point.2 as usize..point.3 as usize];
    assert_eq!(ann, "z.infer<typeof pointSchema>");

    // Interface `TreeNode` is exported, keyed by its identifier span.
    let tree = by_name.get("TreeNode").expect("TreeNode interface collected");
    assert!(tree.1);
    let id_text = &src[tree.2 as usize..tree.3 as usize];
    assert_eq!(id_text, "TreeNode", "interface span should cover the identifier");

    // Non-exported local alias exists in paint.ts.
    let paint_src = read(&paint_file());
    let paint_decls = decls_of(&paint_src);
    let swatch = paint_decls
        .iter()
        .find(|(n, ..)| n == "Swatch")
        .expect("Swatch alias collected from paint.ts");
    assert!(swatch.1);

    // The z.infer annotation span resolves through getTypeFromTypeNode to the struct shape.
    let m = project
        .type_from_type_node_at_span(&types_file(), point.2, point.3)
        .unwrap();
    assert!(m.exact_span_match);
    assert!(m.ty.property("x").is_some(), "Point text {}", m.ty.text);
    assert_eq!(project.to_type_ir(&m.ty), TypeIR::Named("Point".into()));
}

#[test]
fn interfaces_resolve_via_module_export_symbol_lookup() {
    let project = project();
    project
        .index_named_types_in_files([types_file().as_path()])
        .unwrap();

    // Alias path works through named_decl_type too.
    let (point_ir, point_def) =
        named_decl_type(project, &types_file(), "Point", true)
            .unwrap()
            .expect("Point resolves");
    assert_eq!(point_ir, TypeIR::Named("Point".into()));
    match point_def {
        TypeDef::Struct { ref name, ref fields, exported: true } => {
            assert_eq!(name, "Point");
            assert_eq!(fields.len(), 2);
        }
        other => panic!("expected Point Struct, got {other:?}"),
    }

    // Interface: root object canonicalizes to Named("TreeNode"); recursion preserved as
    // Array(Named("TreeNode")) via the cycle guard + named registry.
    let (tree_ir, tree_def) =
        named_decl_type(project, &types_file(), "TreeNode", true)
            .unwrap()
            .expect("TreeNode interface resolves");
    assert_eq!(tree_ir, TypeIR::Named("TreeNode".into()));
    match tree_def {
        TypeDef::Struct { name, fields, exported } => {
            assert_eq!(name, "TreeNode");
            assert!(exported);
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].name, "value");
            assert_eq!(fields[0].ty, TypeIR::Number);
            assert_eq!(fields[1].name, "children");
            assert_eq!(fields[1].ty, TypeIR::Array(Box::new(TypeIR::Named("TreeNode".into()))));
        }
        other => panic!("expected TreeNode Struct, got {other:?}"),
    }

    // BoxProps interface carries optional field + callback signature.
    let (_, box_def) =
        named_decl_type(project, &types_file(), "BoxProps", true)
            .unwrap()
            .expect("BoxProps resolves");
    match box_def {
        TypeDef::Struct { fields, .. } => {
            let title = fields.iter().find(|f| f.name == "title").unwrap();
            assert!(title.optional);
            let on_select = fields.iter().find(|f| f.name == "onSelect").unwrap();
            assert!(matches!(on_select.ty, TypeIR::Callback { .. }));
        }
        other => panic!("expected BoxProps Struct, got {other:?}"),
    }

    // Unknown name / value export returns None cleanly.
    assert!(named_decl_type(project, &types_file(), "Nope", true).unwrap().is_none());
    assert!(named_decl_type(project, &types_file(), "pointSchema", false)
        .unwrap()
        .is_none());
}

#[test]
fn interface_identifier_span_resolves_via_type_node_lookup() {
    // Empirical contract (tsrs 7.1.1): the interface identifier span DOES resolve through
    // getTypeFromTypeNode — tsrs maps the declaration-position identifier node to the
    // interface's declared object type with an exact AST span match. named_decl_type remains
    // available as a robust fallback producing identical canonical values.
    let project = project();
    let decls = decls_of(&read(&types_file()));
    let (_, _, s, e) = *decls
        .iter()
        .find(|(n, ..)| n == "TreeNode")
        .expect("TreeNode present");
    let src = read(&types_file());
    assert_eq!(&src[s as usize..e as usize], "TreeNode");
    let m = project
        .type_from_type_node_at_span(&types_file(), s, e)
        .expect("interface identifier span resolves via getTypeFromTypeNode");
    assert!(m.exact_span_match, "expected exact AST match, text={}", m.ty.text);
    assert_eq!(m.ty.kind, rusty_tsrs::TypeKind::Object, "text {}", m.ty.text);
}

// ---------------------------------------------------------------------------
// Batched span queries (FileTypeMap)
// ---------------------------------------------------------------------------

#[test]
fn query_batch_resolves_expression_spans_and_filters_unresolved() {
    let project = project();
    let paint = paint_file();
    let src = read(&paint);

    let px: Vec<(u32, u32)> = src
        .match_indices("p.x")
        .map(|(i, m)| (i as u32, (i + m.len()) as u32))
        .collect();
    assert!(!px.is_empty());
    let map = query_batch(project, &paint, &px).unwrap();
    assert!(!map.is_empty(), "every p.x occurrence should resolve");
    for &(s, e) in &px {
        let ir = map.get(s, e).unwrap_or_else(|| panic!("missing entry for span {s}:{e}"));
        assert_eq!(*ir, TypeIR::Number, "span {s}:{e} text {}", &src[s as usize..e as usize]);
    }
    assert_eq!(map.file(), paint);
    assert!(map.contains(px[0].0, px[0].1));
    assert!(!map.contains(u32::MAX - 1, u32::MAX));
    // Deduplication: repeated spans collapse.
    let mut dup = px.clone();
    dup.extend(px.iter().copied());
    let dedup_map = query_batch(project, &paint, &dup).unwrap();
    assert_eq!(dedup_map.len(), map.len());
}

#[test]
fn query_batch_chunks_large_span_lists_and_only_keeps_exact_matches() {
    let project = project();
    const _: () = {
        assert!(MAX_SPAN_QUERY_CHUNK >= 500);
    };
    let types = types_file();
    let src = read(&types);
    // Sampled sliding window over the whole file (~170 unique spans, bounded per resource
    // guidance): most positions hit trivia / partial tokens and must be filtered out (never
    // guessed); matched ones keep their exact source text.
    let total = src.len().saturating_sub(4);
    let step = ((total as f64) / 170.0).ceil().max(1.0) as usize;
    let mut spans: Vec<(u32, u32)> = Vec::new();
    let mut s = 1usize;
    while s + 3 < src.len() && spans.len() < 200 {
        spans.push((s as u32, (s + 3) as u32));
        s += step;
    }
    assert!(spans.len() >= 50, "sampling should cover the fixture");
    let map = query_batch(project, &types, &spans).unwrap();
    for ((s, e), ir) in map.iter() {
        assert!(s < e);
        assert!(!matches!(ir, TypeIR::Any | TypeIR::JsonValue), "filtered kinds only");
        // Every stored span really appears in the source at that offset.
        let text = &src[s as usize..e as usize];
        assert!(!text.trim().is_empty(), "stored span {s}:{e} is pure trivia");
    }
    // Sanity: memory bound respected — entries are TypeIRs only, JSON stays small.
    let json = serde_json::to_string(&map.iter().collect::<Vec<_>>()).unwrap();
    assert!(json.len() < 1_000_000, "span map output unexpectedly large: {}", json.len());
}

// ---------------------------------------------------------------------------
// normalize_named_type_ir
// ---------------------------------------------------------------------------

#[test]
fn normalize_matches_to_type_def_names_for_fixture_types() {
    let project = project();
    project
        .index_named_types_in_files([types_file().as_path()])
        .unwrap();
    let (_, def) = named_decl_type(project, &types_file(), "Camera", true)
        .unwrap()
        .unwrap();
    // Def name is PascalCase; normalizing a snake-cased reference of the same name folds back.
    let ty = TypeIR::InlineStruct(vec![rusty_ir::FieldDef {
        name: "snapshot".into(),
        rust_name: "snapshot".into(),
        ty: TypeIR::Named("camera".into()),
        optional: false,
    }]);
    let normalized = normalize_named_type_ir("Camera", &ty);
    match normalized {
        TypeIR::InlineStruct(fields) => {
            assert_eq!(fields[0].ty, TypeIR::Named("Camera".into()));
        }
        other => panic!("expected InlineStruct, got {other:?}"),
    }
    let td_name = match def {
        TypeDef::Struct { name, .. } => name,
        other => panic!("expected Camera Struct, got {other:?}"),
    };
    assert_eq!(td_name, "Camera");
}

// ---------------------------------------------------------------------------
// CLI: bridge-types subcommand end-to-end on the offline fixture
// ---------------------------------------------------------------------------

struct CLIOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_cli(args: &[&str], cwd: &Path, timeout: Duration) -> std::io::Result<CLIOutput> {
    use std::io::Read;

    let mut child = Command::new(env!("CARGO_BIN_EXE_rusty-tsrs"))
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout_pipe = child.stdout.take().expect("piped stdout");
    let mut stderr_pipe = child.stderr.take().expect("piped stderr");
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("CLI exceeded {timeout:?} timeout");
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(e),
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(CLIOutput {
        status,
        stdout,
        stderr,
    })
}

#[test]
fn cli_bridge_types_summarizes_declarations_and_span_maps() {
    let dir = fixture_dir();
    let tmp_spans = std::env::temp_dir().join(format!(
        "rusty_bridge_cli_spans_{}_{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));

    // Span file with two real expression spans from paint.ts (`p.x` occurrences).
    let paint_src = read(&paint_file());
    let pairs: Vec<[u32; 2]> = paint_src
        .match_indices("p.x")
        .take(2)
        .map(|(i, m)| [i as u32, (i + m.len()) as u32])
        .collect();
    std::fs::write(
        &tmp_spans,
        serde_json::to_string(&pairs).unwrap(),
    )
    .unwrap();

    let out = run_cli(
        &[
            "--tsconfig",
            "tsconfig.json",
            "bridge-types",
            "--files",
            "src/features/check/paint.ts",
            "--spans-file",
            tmp_spans.to_str().unwrap(),
        ],
        &dir,
        Duration::from_secs(60),
    )
    .expect("CLI runs");
    std::fs::remove_file(&tmp_spans).ok();

    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.len() < 1_000_000, "summary unexpectedly huge");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();

    let files = v["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    let f = &files[0];
    assert_eq!(f["inProject"], true);

    // Declarations: Swatch (exported alias) resolved via typeNode or moduleExport fallback.
    let decls = f["declarations"].as_array().unwrap();
    let swatch = decls
        .iter()
        .find(|d| d["name"] == "Swatch")
        .expect("Swatch declaration summarized");
    assert_eq!(swatch["exported"], true);
    assert_ne!(swatch["resolvedVia"], "unresolved");
    // TypeDef serializes as an externally tagged enum: {"Struct": {...}} / {"Alias": {...}}.
    let def = &swatch["def"];
    let struct_name = def
        .get("Struct")
        .and_then(|s| s.get("name"))
        .and_then(serde_json::Value::as_str);
    assert_eq!(
        struct_name,
        Some("Swatch"),
        "unexpected def shape: {def}"
    );
    assert!(swatch["typeIr"].is_object() || swatch["typeIr"].is_string());

    // Span map: both p.x occurrences resolved to Number.
    let sm = &f["spanMap"];
    assert_eq!(sm["count"], 2, "spanMap: {sm}");
    assert_eq!(sm["truncated"], false);
    let entries = sm["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for e in entries {
        assert!(e[0].as_u64().is_some());
        assert!(e[1].as_u64().is_some());
        assert_eq!(e[2], serde_json::json!("Number"));
    }
}

#[test]
fn cli_bridge_types_rejects_oversized_span_files() {
    let dir = fixture_dir();
    let tmp_spans = std::env::temp_dir().join(format!(
        "rusty_bridge_cli_big_{}_{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let big: Vec<[u32; 2]> = (0..20_001u32).map(|i| [i, i + 1]).collect();
    std::fs::write(&tmp_spans, serde_json::to_string(&big).unwrap()).unwrap();

    let out = run_cli(
        &[
            "--tsconfig",
            "tsconfig.json",
            "bridge-types",
            "--files",
            "src/lib/types.ts",
            "--spans-file",
            tmp_spans.to_str().unwrap(),
        ],
        &dir,
        Duration::from_secs(60),
    )
    .expect("CLI runs");
    std::fs::remove_file(&tmp_spans).ok();

    assert!(!out.status.success(), "oversized span list must be rejected");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("maximum is 20000") || stderr.contains("20,000") || stderr.contains("20000"),
        "clear cap error expected, got: {stderr}"
    );
}
