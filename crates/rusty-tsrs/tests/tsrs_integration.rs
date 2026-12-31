use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rusty_ir::{TypeDef, TypeIR};
use rusty_tsrs::{SymbolKind, TsrsProject, TypeKind, byte_to_utf16_in_text};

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

fn find_once(text: &str, needle: &str) -> u32 {
    let matches: Vec<usize> = text.match_indices(needle).map(|(i, _)| i).collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one occurrence of {needle:?}, found {} at {matches:?}",
        matches.len()
    );
    matches[0] as u32
}

fn find_span(text: &str, needle: &str) -> (u32, u32) {
    let s = find_once(text, needle);
    (s, s + needle.len() as u32)
}

#[test]
fn point_and_camera_z_infer_exports_resolve_structurally() {
    let project = project();
    let types_path = types_file();

    let point = project
        .module_export(&types_path, "Point")
        .unwrap()
        .expect("Point is exported from types.ts");
    assert_eq!(point.kind, SymbolKind::TypeAlias);
    let point_ty = point.declared_type.expect("Point declared type");
    assert_eq!(
        point_ty.kind,
        TypeKind::Object,
        "Point text: {}",
        point_ty.text
    );
    let x = point_ty.property("x").expect("Point.x field");
    let y = point_ty.property("y").expect("Point.y field");
    assert_eq!(x.ty.kind, TypeKind::Number);
    assert!(!x.optional);
    assert_eq!(y.ty.kind, TypeKind::Number);
    assert!(!y.optional);

    // Must become a real struct with x: f64, y: f64 — NOT TypeIR::JsonValue.
    let td = project.to_type_def("Point", &point_ty, true);
    match td {
        TypeDef::Struct {
            name,
            ref fields,
            exported,
        } => {
            assert_eq!(name, "Point");
            assert!(exported);
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].name, "x");
            assert_eq!(fields[0].ty, TypeIR::Number);
            assert_eq!(fields[1].name, "y");
            assert_eq!(fields[1].ty, TypeIR::Number);
        }
        other => panic!("expected TypeDef::Struct for Point, got {other:?}"),
    }

    // JSON serialization round trip (what a wire payload between tsrs and frontend looks like).
    let encoded = serde_json::to_string(&point_ty).unwrap();
    assert!(encoded.contains("\"properties\""));
    let decoded: rusty_tsrs::ResolvedType = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.property("x").unwrap().ty.kind, TypeKind::Number);

    let camera = project
        .module_export(&types_path, "Camera")
        .unwrap()
        .expect("Camera is exported");
    let cam_ty = camera.declared_type.expect("Camera declared type");
    let center = cam_ty.property("center").expect("Camera.center");
    assert_eq!(
        center.ty.property("x").map(|p| p.ty.kind),
        Some(TypeKind::Number)
    );
    assert_eq!(cam_ty.property("scale").unwrap().ty.kind, TypeKind::Number);
    let label = cam_ty.property("label").expect("Camera.label");
    assert!(label.optional, "Camera.label should be optional");

    // Nested structural field type -> TypeIR::Number for center.x via property traversal.
    assert_eq!(
        center.ty.property("x").unwrap().ty.to_type_ir(),
        TypeIR::Number
    );
}

#[test]
fn exact_span_member_expressions_and_type_nodes_resolve_on_studio_like_code() {
    let project = project();
    let paint = paint_file();
    let src = read(&paint);

    let (px_s, _px_e) = find_span(&src, "p.x * factor");
    let m = project.type_at_span(&paint, px_s, px_s + 3).unwrap();
    assert!(m.exact_span_match, "p.x span should match exact tsrs node");
    assert_eq!(
        m.tsrs_node_kind.as_deref(),
        Some("PropertyAccessExpression")
    );
    assert_eq!(m.ty.kind, TypeKind::Number);
    assert_eq!(m.ty.text, "number");
    assert_eq!(project.to_type_ir(&m.ty), TypeIR::Number);
    assert_eq!(m.ty.to_type_ir(), TypeIR::Number);

    // `p` alone has object shape { x: number, y: number }.
    let p_only = project.type_at_byte_offset(&paint, px_s).unwrap();
    assert_eq!(p_only.kind, TypeKind::Object);
    assert_eq!(p_only.property("y").unwrap().ty.kind, TypeKind::Number);

    // Nested member chain `c.center.x` -> number via exact span.
    let (ccx_s, ccx_e) = find_span(&src, "c.center.x");
    let ccx = project.type_at_span(&paint, ccx_s, ccx_e).unwrap();
    assert_eq!(
        ccx.ty.kind,
        TypeKind::Number,
        "c.center.x text {}",
        ccx.ty.text
    );

    // Type node `z.infer<typeof pointSchema>` in types.ts via getTypeFromTypeNode.
    let types_src = read(&types_file());
    let (iz_s, iz_e) = find_span(&types_src, "z.infer<typeof pointSchema>");
    let iz = project
        .type_from_type_node_at_span(&types_file(), iz_s, iz_e)
        .unwrap();
    assert!(iz.exact_span_match);
    assert_eq!(iz.ty.kind, TypeKind::Object, "z.infer text {}", iz.ty.text);
    assert_eq!(iz.ty.property("x").unwrap().ty.kind, TypeKind::Number);
    assert_eq!(iz.ty.property("y").unwrap().ty.kind, TypeKind::Number);
}

#[test]
fn cross_module_alias_resolution_through_tsconfig_paths_and_barrel_exports() {
    let project = project();
    let paint = paint_file();
    let src = read(&paint);

    // `Point` imported via `@/lib/types` path alias in tsconfig.
    let pt_import = find_once(&src, "Point, PointMap");
    let sym = project
        .symbol_at_byte_offset(&paint, pt_import)
        .unwrap()
        .expect("Point symbol at import");
    assert_eq!(sym.name, "Point");
    assert!(sym.is_import_alias, "import symbol has Alias flag");
    assert_eq!(sym.kind, SymbolKind::TypeAlias);
    assert_eq!(sym.aliased_name.as_deref(), Some("Point"));
    assert!(
        sym.declaration_files
            .iter()
            .any(|f| f.ends_with("src/lib/types.ts")),
        "declaration files should point to types.ts, got {:?}",
        sym.declaration_files
    );
    let dt = sym
        .declared_type
        .expect("resolved declared type of imported Point");
    assert_eq!(dt.property("x").unwrap().ty.kind, TypeKind::Number);
    assert_eq!(dt.property("y").unwrap().ty.kind, TypeKind::Number);

    // `AliasedPoint` re-exported through barrel.ts and imported with `import type`.
    let aliased_pos = find_once(&src, "AliasedPoint }");
    let alias_sym = project
        .symbol_at_byte_offset(&paint, aliased_pos)
        .unwrap()
        .expect("AliasedPoint symbol");
    assert_eq!(alias_sym.name, "AliasedPoint");
    assert_eq!(alias_sym.kind, SymbolKind::TypeAlias);
    let adt = alias_sym
        .declared_type
        .expect("AliasedPoint resolves to Point shape");
    assert_eq!(adt.property("x").unwrap().ty.kind, TypeKind::Number);
    assert!(
        adt.declaration_file
            .as_deref()
            .is_none_or(|f| f.ends_with("types.ts") || f.contains("types")),
        "unexpected declaration file: {:?}",
        adt.declaration_file
    );

    // Batched exact-span type queries agree with single-span queries.
    let px_positions: Vec<(u32, u32)> = src
        .match_indices("p.x")
        .map(|(i, m)| (i as u32, (i + m.len()) as u32))
        .collect();
    let px_batch = project.types_at_spans(&paint, &px_positions).unwrap();
    assert_eq!(px_batch.len(), px_positions.len());
    assert!(px_batch.iter().all(|m| m.exact_span_match && m.ty.kind == TypeKind::Number));

    // Batch symbol lookups agree with single lookups.
    let batch = project
        .symbols_at_byte_offsets(&paint, &[pt_import, aliased_pos])
        .unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(
        batch[0].as_ref().map(|s| s.kind),
        Some(SymbolKind::TypeAlias)
    );
    assert_eq!(
        batch[1].as_ref().map(|s| s.kind),
        Some(SymbolKind::TypeAlias)
    );
}

#[test]
fn arrays_tuples_string_unions_partials_and_records_map_to_type_ir() {
    let project = project();
    let paint = paint_file();
    let types = types_file();
    let psrc = read(&paint);

    // `points` array of Point
    let (pts_s, pts_e) = find_span(&psrc, "points: Point[]");
    let pts = project.type_at_span(&paint, pts_s, pts_s + 6).unwrap();
    assert_eq!(pts.ty.kind, TypeKind::Array, "points type {}", pts.ty.text);
    let elem = pts.ty.element.as_ref().expect("array element type");
    assert_eq!(
        elem.property("x").map(|p| p.ty.kind),
        Some(TypeKind::Number)
    );
    assert!(matches!(pts.ty.to_type_ir(), TypeIR::Array(_)));
    let _ = pts_e;

    // Tuple `[Point, number]` on `pointTuple`
    let tuple_pos = find_once(&psrc, "pointTuple");
    let tuple_ty = project.type_at_byte_offset(&paint, tuple_pos).unwrap();
    assert_eq!(
        tuple_ty.kind,
        TypeKind::Tuple,
        "tuple text {}",
        tuple_ty.text
    );
    assert_eq!(tuple_ty.elements.len(), 2);
    assert_eq!(tuple_ty.elements[1].kind, TypeKind::Number);

    // `LabelSize` string-literal union
    let label_size = project
        .module_export(&types, "LabelSize")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    assert_eq!(label_size.kind, TypeKind::Union);
    let mut lits = label_size.string_literal_values().unwrap();
    lits.sort();
    assert_eq!(lits, vec!["large", "normal", "small"]);
    assert_eq!(label_size.to_type_ir(), TypeIR::String);

    // `Status` PascalCase string-literal union -> Enum TypeDef
    let status = project
        .module_export(&types, "Status")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    match project.to_type_def("Status", &status, true) {
        TypeDef::Enum {
            name, mut variants, ..
        } => {
            assert_eq!(name, "Status");
            // TS orders union constituents internally (alphabetically here), not source order.
            variants.sort();
            assert_eq!(variants, vec!["Busted", "Close", "Verified"]);
        }
        other => panic!("expected Enum TypeDef for Status, got {other:?}"),
    }

    // `PartialPoint` = `Partial<Point>` -> optional x and y
    let partial = project
        .module_export(&types, "PartialPoint")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    let px = partial.property("x").expect("PartialPoint.x");
    assert!(px.optional, "Partial<Point>.x must be optional");
    assert_eq!(px.ty.to_type_ir(), TypeIR::Option(Box::new(TypeIR::Number)));

    // `PointMap` = `Record<string, Point>` -> Map TypeDef alias (and never self-referential Named("PointMap")).
    let pmap = project
        .module_export(&types, "PointMap")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    match project.to_type_def("PointMap", &pmap, true) {
        TypeDef::Alias { name, target, .. } => {
            assert_eq!(name, "PointMap");
            assert!(
                matches!(target, TypeIR::Map(_, _)),
                "PointMap alias target should be Map, got {target:?}"
            );
        }
        other => panic!("expected TypeDef::Alias for PointMap, got {other:?}"),
    }
}

#[test]
fn callbacks_and_optional_parameters_are_structured() {
    let project = project();
    let types = types_file();
    let box_props = project
        .module_export(&types, "BoxProps")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    assert_eq!(box_props.kind, TypeKind::Object);

    let title = box_props.property("title").unwrap();
    assert!(title.optional);

    let on_select = box_props.property("onSelect").expect("onSelect field");
    assert_eq!(
        on_select.ty.kind,
        TypeKind::Function,
        "onSelect: {}",
        on_select.ty.text
    );
    let sig = &on_select.ty.signatures[0];
    assert_eq!(sig.parameters.len(), 2);
    assert!(sig.parameters[0].ty.property("x").is_some());
    assert!(sig.parameters[1].optional, "button? parameter optional");
    assert_eq!(sig.return_type.kind, TypeKind::Boolean);

    match on_select.ty.to_type_ir() {
        TypeIR::Callback { params, ret } => {
            assert_eq!(params.len(), 2);
            assert_eq!(*ret, TypeIR::Bool);
        }
        other => panic!("expected Callback TypeIR, got {other:?}"),
    }
}

#[test]
fn recursive_interfaces_terminate_via_cycle_guard() {
    let project = project();
    let tree = project
        .module_export(&types_file(), "TreeNode")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    assert_eq!(tree.kind, TypeKind::Object);
    assert_eq!(tree.property("value").unwrap().ty.kind, TypeKind::Number);
    let children = tree.property("children").unwrap();
    assert_eq!(children.ty.kind, TypeKind::Array);

    let ir = tree.to_type_ir();
    let json = serde_json::to_string(&ir).unwrap();
    assert!(
        json.len() < 10_000,
        "recursive type IR should be cut off to a small finite representation, got {} bytes",
        json.len()
    );
}

#[test]
fn utf8_byte_offsets_and_utf16_positions_agree_after_non_bmp_characters() {
    let project = project();
    let paint = paint_file();
    let src = read(&paint);

    let p_px = src.find("p.x * factor").unwrap() as u32;
    let x_byte = p_px + 2;
    let emoji_bytes_before = src.find("🌦️").is_some_and(|i| i < x_byte as usize);
    assert!(emoji_bytes_before, "fixture has non-BMP emoji before p.x");

    let utf16_via_tsrs = project.utf16_position(&paint, x_byte).unwrap();
    let utf16_via_helper = byte_to_utf16_in_text(&src, x_byte);
    assert_eq!(utf16_via_tsrs, utf16_via_helper);
    assert!(
        utf16_via_tsrs < x_byte,
        "emoji makes UTF-16 offset smaller than byte offset"
    );

    assert_eq!(
        project.type_at_byte_offset(&paint, x_byte).unwrap().kind,
        TypeKind::Number
    );
    assert_eq!(
        project
            .type_at_utf16_position(&paint, utf16_via_tsrs)
            .unwrap()
            .kind,
        TypeKind::Number
    );
}

#[test]
fn batch_summaries_and_named_type_deduplication_work() {
    let project = project();
    let paint = paint_file();
    let src = read(&paint);

    let p_x: Vec<(u32, u32)> = src
        .match_indices("p.x")
        .map(|(i, m)| (i as u32, (i + m.len()) as u32))
        .collect();
    assert!(p_x.len() >= 2);

    let span_summaries = project.type_summaries_at_spans(&paint, &p_x).unwrap();
    assert_eq!(span_summaries.len(), p_x.len());
    for s in &span_summaries {
        assert_eq!(s.kind, TypeKind::Number, "p.x summary text {}", s.text);
        assert_eq!(s.text, "number");
    }

    let byte_offsets: Vec<u32> = (0..512u32).map(|i| p_x[0].0 + (i % 3)).collect();
    let byte_summaries = project
        .type_summaries_at_byte_offsets(&paint, &byte_offsets)
        .unwrap();
    assert_eq!(byte_summaries.len(), byte_offsets.len());

    // Register named exported types so structural `Point` objects canonicalize to Named("Point").
    let types = types_file();
    let registered = project
        .index_named_types_in_files([types.as_path()])
        .unwrap();
    assert!(registered > 0);

    let point_dt = project
        .module_export(&types, "Point")
        .unwrap()
        .unwrap()
        .declared_type
        .unwrap();
    assert_eq!(
        project.to_type_ir(&point_dt),
        TypeIR::Named("Point".to_string())
    );

    // `p` inside `p.x` is also typed as that same Point type in tsrs -> unifies to Named("Point").
    let p_type = project.type_at_byte_offset(&paint, p_x[0].0).unwrap();
    assert_eq!(
        project.to_type_ir(&p_type),
        TypeIR::Named("Point".to_string()),
        "p should canonicalize to the registered named Point type"
    );
}

#[test]
fn missing_tsconfig_errors_cleanly_for_fallback() {
    let missing = fixture_dir().join("does-not-exist.json");
    let err = TsrsProject::open_tsconfig(&missing).unwrap_err();
    assert!(
        err.to_string().contains("tsconfig.json not found"),
        "error: {err:#}"
    );

    let project = project();
    assert!(project.is_file_in_project(&types_file()));
    assert!(!project.is_file_in_project(&fixture_dir().join("src/lib/not_a_real_file.ts")));
}
