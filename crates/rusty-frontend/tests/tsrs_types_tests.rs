//! Phase-1 tsrs type-declaration resolution tests for `rusty_frontend::tsrs_types`.
//!
//! Reuses the self-contained `rusty-tsrs` zod fixture (its tsconfig `paths` stub `zod`, so no
//! `node_modules` is needed) plus small generated temp projects for enums, optionals, unions and
//! runtime-shim overrides. Everything runs in the default dev profile against tiny fixtures.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use rusty_frontend::tsrs_types::TsrsTypeIndex;
use rusty_ir::{TypeDef, TypeIR};
use rusty_tsrs::TsrsProject;

const DEFAULT_TSCONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "lib": ["ES2022", "DOM"],
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "strict": true,
    "noEmit": true
  },
  "include": ["src", "frontend/src"]
}"#;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rusty-tsrs/tests/fixtures/zod-project")
}

fn shared_fixture_project() -> Arc<TsrsProject> {
    static PROJECT: OnceLock<Arc<TsrsProject>> = OnceLock::new();
    PROJECT.get_or_init(|| {
        Arc::new(
            TsrsProject::open_tsconfig(fixture_dir().join("tsconfig.json"))
                .expect("fixture tsconfig opens in tsrs"),
        )
    }).clone()
}

fn fixture_index() -> TsrsTypeIndex {
    TsrsTypeIndex::from_shared(shared_fixture_project())
}

fn find_span(text: &str, needle: &str) -> (u32, u32) {
    let idx = text
        .find(needle)
        .unwrap_or_else(|| panic!("fixture must contain {needle:?}"));
    let start = idx as u32;
    (start, start + needle.len() as u32)
}

/// Create a throwaway project under the system temp dir (cleaned up by each test).
fn temp_project(name: &str, tsconfig_rel: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rusty-frontend-tsrs-types-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let entries = std::iter::once((tsconfig_rel, DEFAULT_TSCONFIG)).chain(files.iter().copied());
    for (rel, text) in entries {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn z_infer_aliases_and_interfaces_become_real_typedefs() {
    let mut idx = fixture_index();
    let types_abs = fixture_dir().join("src/lib/types.ts");
    let barrel_abs = fixture_dir().join("src/lib/barrel.ts");
    let emitted = idx.collect_type_defs(&[types_abs.clone(), barrel_abs]);
    assert!(emitted > 0, "fixture declarations should resolve via tsrs");

    // `type Point = z.infer<typeof pointSchema>` -> real struct with numeric fields, NOT JsonValue.
    match idx.get("Point").expect("Point TypeDef collected") {
        TypeDef::Struct {
            name,
            fields,
            exported,
        } => {
            assert_eq!(name, "Point");
            assert!(exported);
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].name, "x");
            assert_eq!(fields[0].rust_name, "x");
            assert_eq!(fields[0].ty, TypeIR::Number);
            assert!(!fields[0].optional);
            assert_eq!(fields[1].name, "y");
            assert_eq!(fields[1].ty, TypeIR::Number);
            assert!(!fields[1].optional);
        }
        other => panic!("expected Struct for Point, got {other:?}"),
    }

    // `Camera`: nested schema shape + optional label. `center` must reference the canonical
    // `Point` named type (or, structurally equivalently, carry exactly its x/y fields).
    match idx.get("Camera").expect("Camera TypeDef collected") {
        TypeDef::Struct { fields, .. } => {
            let center = fields.iter().find(|f| f.name == "center").expect("center field");
            assert_eq!(
                center.ty,
                TypeIR::Named("Point".to_string()),
                "nested Camera.center must canonicalize to the registered Point struct"
            );
            let scale = fields.iter().find(|f| f.name == "scale").expect("scale field");
            assert_eq!(scale.ty, TypeIR::Number);
            assert!(!scale.optional);
            let label = fields.iter().find(|f| f.name == "label").expect("label field");
            // tsrs optional props carry `T | undefined` -> `Option(T)` plus `optional: true`
            // (model.rs convention; codegen's `field_type_to_rust_opt` normalizes both forms).
            assert_eq!(label.ty, TypeIR::Option(Box::new(TypeIR::String)));
            assert!(label.optional, "z.string().optional() label must be optional");
        }
        other => panic!("expected Struct for Camera, got {other:?}"),
    }

    // Lowercase string-literal union -> Alias(String); PascalCase union -> Enum (same rules as
    // `lower_type_alias`).
    match idx.get("LabelSize").expect("LabelSize TypeDef") {
        TypeDef::Alias { target, .. } => assert_eq!(*target, TypeIR::String),
        other => panic!("expected Alias for LabelSize, got {other:?}"),
    }
    match idx.get("Status").expect("Status TypeDef") {
        TypeDef::Enum { name, variants, .. } => {
            assert_eq!(name, "Status");
            let mut sorted = variants.clone();
            sorted.sort();
            assert_eq!(sorted, vec!["Busted", "Close", "Verified"]);
        }
        other => panic!("expected Enum for Status, got {other:?}"),
    }

    // `Partial<Point>` keeps optional flags and Option-wrapped field types.
    match idx.get("PartialPoint").expect("PartialPoint TypeDef") {
        TypeDef::Struct { fields, .. } => {
            for fname in ["x", "y"] {
                let f = fields.iter().find(|f| f.name == fname).expect("{fname} field");
                assert!(f.optional, "Partial<Point>.{fname} must be optional");
                assert_eq!(f.ty, TypeIR::Option(Box::new(TypeIR::Number)));
            }
        }
        other => panic!("expected Struct for PartialPoint, got {other:?}"),
    }

    // `Record<string, Point>` -> Map alias whose value names the canonical Point type.
    match idx.get("PointMap").expect("PointMap TypeDef") {
        TypeDef::Alias { target, .. } => match target {
            TypeIR::Map(k, v) => {
                assert_eq!(**k, TypeIR::String);
                assert!(matches!(**v, TypeIR::Named(ref n) if n == "Point"));
            }
            other => panic!("expected Map target for PointMap, got {other:?}"),
        },
        other => panic!("expected Alias for PointMap, got {other:?}"),
    }

    // Recursive interface terminates via the cycle guard and references itself by name.
    match idx.get("TreeNode").expect("TreeNode TypeDef") {
        TypeDef::Struct { fields, .. } => {
            let value = fields.iter().find(|f| f.name == "value").expect("value");
            assert_eq!(value.ty, TypeIR::Number);
            let children = fields
                .iter()
                .find(|f| f.name == "children")
                .expect("children");
            assert_eq!(
                children.ty,
                TypeIR::Array(Box::new(TypeIR::Named("TreeNode".to_string())))
            );
        }
        other => panic!("expected Struct for TreeNode, got {other:?}"),
    }

    // Callback props keep parameter structure.
    match idx.get("BoxProps").expect("BoxProps TypeDef") {
        TypeDef::Struct { fields, .. } => {
            let origin = fields.iter().find(|f| f.name == "origin").expect("origin");
            assert!(matches!(&origin.ty, TypeIR::Named(n) if n == "Point"));
            let title = fields.iter().find(|f| f.name == "title").expect("title");
            assert!(title.optional);
            assert_eq!(title.ty, TypeIR::Option(Box::new(TypeIR::String)));
            let on_select = fields
                .iter()
                .find(|f| f.name == "onSelect")
                .expect("onSelect");
            match &on_select.ty {
                TypeIR::Callback { params, ret } => {
                    assert_eq!(params.len(), 2);
                    assert!(matches!(params[0], TypeIR::Named(ref n) if n == "Point"));
                    assert_eq!(**ret, TypeIR::Bool);
                }
                other => panic!("expected Callback for onSelect, got {other:?}"),
            }
        }
        other => panic!("expected Struct for BoxProps, got {other:?}"),
    }

    // Dedup: `Point` referenced through the barrel re-export emits ONE canonical TypeDef.
    let point_count = idx.defs().iter().filter(|(n, _)| n == "Point").count();
    assert_eq!(point_count, 1);
    assert!(idx.struct_field_map().contains_key("Point"));
}

#[test]
fn enums_optionals_unions_and_runtime_shims_resolve() {
    const SRC: &str = r#"export enum Color {
  Red = "Red",
  Green = "Green",
}
export type Mode = "On" | "Off";
export type Label = "on" | "off";
export type MaybeNum = number | null;
export interface Shape {
  kind?: string;
  size: number;
  tags?: string[];
}
export interface Extras {
  born: Date;
  pattern: RegExp;
  kids: Set<number>;
  lookup: Map<string, number>;
  future: Promise<string>;
}
"#;
    let dir = temp_project("shims", "tsconfig.json", &[("src/types.ts", SRC)]);
    let mut idx = TsrsTypeIndex::try_open(&dir).expect("temp tsconfig opens");
    let emitted = idx.collect_type_defs(&[dir.join("src/types.ts")]);
    assert_eq!(emitted, 6, "all six declarations should resolve");

    // Real enum: syntactic passthrough keeps source order and member values.
    match idx.get("Color").expect("Color TypeDef") {
        TypeDef::Enum { variants, .. } => {
            assert_eq!(variants, &vec!["Red".to_string(), "Green".to_string()]);
        }
        other => panic!("expected Enum for Color, got {other:?}"),
    }

    // PascalCase string union -> Enum; lowercase union -> Alias(String).
    match idx.get("Mode").expect("Mode TypeDef") {
        TypeDef::Enum { variants, .. } => {
            let mut sorted = variants.clone();
            sorted.sort();
            assert_eq!(sorted, vec!["Off".to_string(), "On".to_string()]);
        }
        other => panic!("expected Enum for Mode, got {other:?}"),
    }
    match idx.get("Label").expect("Label TypeDef") {
        TypeDef::Alias { target, .. } => assert_eq!(*target, TypeIR::String),
        other => panic!("expected Alias for Label, got {other:?}"),
    }

    // `number | null` -> Option(Number), matching legacy `lower_union_type`.
    match idx.get("MaybeNum").expect("MaybeNum TypeDef") {
        TypeDef::Alias { target, .. } => {
            assert_eq!(*target, TypeIR::Option(Box::new(TypeIR::Number)));
        }
        other => panic!("expected Alias for MaybeNum, got {other:?}"),
    }

    // Optional interface fields keep their flags (tsrs convention: `Option(T)` + `optional`).
    match idx.get("Shape").expect("Shape TypeDef") {
        TypeDef::Struct { fields, .. } => {
            let kind = fields.iter().find(|f| f.name == "kind").expect("kind");
            assert!(kind.optional);
            assert_eq!(kind.ty, TypeIR::Option(Box::new(TypeIR::String)));
            let size = fields.iter().find(|f| f.name == "size").expect("size");
            assert!(!size.optional);
            assert_eq!(size.ty, TypeIR::Number);
            let tags = fields.iter().find(|f| f.name == "tags").expect("tags");
            assert!(tags.optional);
            assert_eq!(
                tags.ty,
                TypeIR::Option(Box::new(TypeIR::Array(Box::new(TypeIR::String))))
            );
        }
        other => panic!("expected Struct for Shape, got {other:?}"),
    }

    // Runtime shims: external builtin types map onto names `type_ir_to_rust_impl` knows.
    match idx.get("Extras").expect("Extras TypeDef") {
        TypeDef::Struct { fields, .. } => {
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|f| f.name == name)
                    .unwrap_or_else(|| panic!("{name} field"))
                    .ty
                    .clone()
            };
            assert_eq!(field("born"), TypeIR::Named("JsDate".to_string()));
            assert_eq!(field("pattern"), TypeIR::Named("JsRegExp".to_string()));
            // Generic class refs (`Set<T>`, `Map<K,V>`, `Promise<T>`) currently arrive WITHOUT
            // type arguments (`rusty-tsrs` does not expose `getTypeArguments` for arbitrary
            // references yet), so the shims degrade to the same conservative mappings legacy uses
            // for *bare* generics instead of exploding into method `InlineStruct`s. When a future
            // `rusty-tsrs` exposes generic args, tighten these to `Array(Number)` /
            // `Map(String, Number)` / erased `T` respectively.
            assert_eq!(field("kids"), TypeIR::Array(Box::new(TypeIR::Any)));
            assert_eq!(
                field("lookup"),
                TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::Any))
            );
            assert_eq!(field("future"), TypeIR::Any);
        }
        other => panic!("expected Struct for Extras, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_or_broken_tsconfig_falls_back_gracefully() {
    // No tsconfig at all -> None (whole-project legacy fallback).
    let dir = std::env::temp_dir().join(format!(
        "rusty-frontend-tsrs-types-missing-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/a.ts"), "export type A = number;\n").unwrap();
    assert!(TsrsTypeIndex::try_open(&dir).is_none());
    let _ = fs::remove_dir_all(&dir);

    // Broken tsconfig JSON: tsrs may refuse (-> None) or recover with defaults; either way the
    // pipeline must not panic and per-declaration fallback keeps collection safe.
    let broken = temp_project("broken", "tsconfig.json", &[("src/a.ts", "export type A = number;\n")]);
    fs::write(broken.join("tsconfig.json"), "{not json").unwrap();
    if let Some(mut idx) = TsrsTypeIndex::try_open(&broken) {
        let _ = idx.collect_type_defs(&[broken.join("src/a.ts")]);
    }
    let _ = fs::remove_dir_all(&broken);

    // Studio monorepo layout: `<root>/frontend/tsconfig.json` is discovered from the root dir.
    let mono = temp_project(
        "mono",
        "frontend/tsconfig.json",
        &[(
            "frontend/src/types.ts",
            "export interface Point {\n  x: number;\n  y: number;\n}\n",
        )],
    );
    let mut idx = TsrsTypeIndex::try_open(&mono).expect("discovers frontend/tsconfig.json");
    let emitted = idx.collect_type_defs(&[mono.join("frontend/src/types.ts")]);
    assert_eq!(emitted, 1);
    match idx.get("Point").expect("Point TypeDef") {
        TypeDef::Struct { fields, .. } => {
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].ty, TypeIR::Number);
        }
        other => panic!("expected Struct for Point, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&mono);

    // Files outside the program contribute nothing and never panic.
    let mut idx = fixture_index();
    let emitted = idx.collect_type_defs(&[PathBuf::from("/definitely/not/in/any/project.ts")]);
    assert_eq!(emitted, 0);
    assert!(idx.is_empty());
}

#[test]
fn node_span_helper_resolves_type_nodes_and_rejects_any() {
    let mut idx = fixture_index();
    idx.collect_type_defs(&[fixture_dir().join("src/lib/types.ts")]);

    let types_src = fs::read_to_string(fixture_dir().join("src/lib/types.ts")).unwrap();
    let (s, e) = find_span(&types_src, "z.infer<typeof pointSchema>");
    let ir = idx.tsrs_type_for_node_span(&fixture_dir().join("src/lib/types.ts"), s, e);
    assert_eq!(
        ir,
        Some(TypeIR::Named("Point".to_string())),
        "z.infer type node must canonicalize to the registered Point name"
    );

    let dir = temp_project(
        "anynode",
        "tsconfig.json",
        &[("src/a.ts", "export type A = any;\nexport type B = string;\n")],
    );
    let a_path = dir.join("src/a.ts");
    let idx2 = TsrsTypeIndex::try_open(&dir).expect("temp tsconfig opens");
    let src2 = fs::read_to_string(&a_path).unwrap();

    // `any` annotation (also the missing-node_modules signal for `z.infer`) -> None fallback.
    let (a_s, a_e) = find_span(&src2, "any");
    assert_eq!(idx2.tsrs_type_for_node_span(&a_path, a_s, a_e), None);

    // Concrete primitive annotation resolves.
    let string_pos = src2.rfind("string").unwrap() as u32;
    assert_eq!(
        idx2.tsrs_type_for_node_span(&a_path, string_pos, string_pos + "string".len() as u32),
        Some(TypeIR::String)
    );

    // Files outside the project -> None without touching disk state.
    assert_eq!(
        idx.tsrs_type_for_node_span(Path::new("/definitely/not/in/project.ts"), 0, 4),
        None
    );

    let _ = fs::remove_dir_all(&dir);
}

