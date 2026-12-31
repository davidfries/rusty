//! Wave 8 slice 3 regression tests: module/type/binding emission fixes for the
//! E0425/E0422 clusters found on the Studio port.
//!
//! Covers `emit_modules.rs` changes:
//! 1. Inline structs reachable from priority-1 (unambiguous fallback) and re-exported
//!    symbols get `use` imports recorded in referencing modules (previously only
//!    explicit TS imports collected them, leaving `InlineXxxHxxxx` unresolved).
//! 2. Symbols referenced by helper parameter default values are registered in
//!    importing modules so defaults inlined at foreign call sites resolve to
//!    qualified paths instead of bare E0425 names (`view_state`, `rounding`, ...).
//! 3. Ambiguously-named types pick a directory-proximate defining module so contextual
//!    annotations (e.g. inferred callback parameter type `Tile`) qualify instead of
//!    failing with E0425; ties and distant candidates are left unresolved.

use rusty_codegen::{CodegenOptions, GeneratedProject, generate_project};
use rusty_ir::*;
use rusty_style::CssStylesheet;

fn find_file<'a>(proj: &'a GeneratedProject, path: &str) -> &'a str {
    proj.files
        .iter()
        .find(|f| f.relative_path == path)
        .unwrap_or_else(|| panic!("missing generated file {path}"))
        .content
        .as_str()
}

fn base_app(modules: Vec<ModuleIR>) -> AppIR {
    AppIR {
        name: "wave8-test".to_string(),
        title: "Wave 8".to_string(),
        entry_file: String::new(),
        root_component: String::new(),
        source_files: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules,
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    }
}

fn helper(name: &str, params: Vec<ParamIR>, body: Vec<StmtIR>) -> HelperFnIR {
    HelperFnIR {
        name: name.to_string(),
        params,
        return_type: Some(TypeIR::JsonValue),
        body,
        takes_cx: false,
        is_async: false,
    }
}

/// A helper whose inline-typed parameter must stay module-private (its field
/// references a non-portable named app type), mirroring Studio's
/// `InlineActiveLookH7333` / `show_look` situation.
#[test]
fn inline_structs_from_unambiguous_fallback_symbols_get_imported() {
    let opaque_field = FieldDef {
        name: "look".to_string(),
        rust_name: "look".to_string(),
        ty: TypeIR::Named("Workspace".to_string()),
        optional: true,
    };
    let inline_param = TypeIR::InlineStruct(vec![opaque_field]);

    let alpha = ModuleIR {
        source_path: "src/features/alpha.ts".to_string(),
        mod_path: vec!["features".to_string(), "alpha".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["showLook".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "showLook",
            vec![ParamIR {
                name: "active".to_string(),
                ty: Some(inline_param),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::NullLit))],
        )],
        contexts: vec![],
        components: vec![],
    };

    // Beta references `showLook` with NO import statement: it resolves through the
    // unambiguous global fallback, which previously skipped inline-struct collection.
    let beta = ModuleIR {
        source_path: "src/features/beta.ts".to_string(),
        mod_path: vec!["features".to_string(), "beta".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "callShow",
            vec![],
            vec![StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("showLook".to_string())),
                args: vec![ExprIR::NullLit],
            })],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![alpha, beta]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let beta_rs = find_file(&proj, "src/modules/features/beta.rs");
    // The call itself still qualifies through the unambiguous fallback...
    assert!(
        beta_rs.contains("crate::modules::features::alpha::show_look("),
        "beta should call show_look via qualified path:\n{beta_rs}"
    );
    // ...and the inline struct from its signature is now imported into beta.
    assert!(
        beta_rs.contains("use crate::modules::features::alpha::Inline"),
        "beta must import the inline struct reachable from show_look:\n{beta_rs}"
    );
    // The defining module still emits it privately.
    let alpha_rs = find_file(&proj, "src/modules/features/alpha.rs");
    assert!(alpha_rs.contains("pub struct Inline"));
}

/// Re-exported symbols must collect their inline structs too.
#[test]
fn inline_structs_from_reexported_symbols_get_imported() {
    let inline_param = TypeIR::InlineStruct(vec![FieldDef {
        name: "badge".to_string(),
        rust_name: "badge".to_string(),
        ty: TypeIR::Named("BadgeStyle".to_string()),
        optional: false,
    }]);

    let origin = ModuleIR {
        source_path: "src/features/origin.ts".to_string(),
        mod_path: vec!["features".to_string(), "origin".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["paintBadge".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "paintBadge",
            vec![ParamIR {
                name: "spec".to_string(),
                ty: Some(inline_param),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::NullLit))],
        )],
        contexts: vec![],
        components: vec![],
    };

    let barrel = ModuleIR {
        source_path: "src/features/index.ts".to_string(),
        mod_path: vec!["features".to_string(), "index".to_string()],
        imports: vec![],
        re_exports: vec![ModuleReExportIR {
            source: "./origin".to_string(),
            resolved_module: Some("src/features/origin.ts".to_string()),
            specifiers: vec![("paintBadge".to_string(), "paintBadge".to_string())],
        }],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let consumer = ModuleIR {
        source_path: "src/features/consumer.ts".to_string(),
        mod_path: vec!["features".to_string(), "consumer".to_string()],
        imports: vec![ModuleImportIR {
            source: "./index".to_string(),
            resolved_module: Some("src/features/index.ts".to_string()),
            specifiers: vec![ImportSpecIR {
                imported: "paintBadge".to_string(),
                local: "paintBadge".to_string(),
                is_type: false,
            }],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "runPaint",
            vec![],
            vec![StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("paintBadge".to_string())),
                args: vec![ExprIR::NullLit],
            })],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![origin, barrel, consumer]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let consumer_rs = find_file(&proj, "src/modules/features/consumer.rs");
    assert!(
        consumer_rs.contains("use crate::modules::features::origin::Inline"),
        "consumer must import the inline struct reachable through the barrel re-export:\n{consumer_rs}"
    );
}

/// Parameter defaults such as `(v: ViewState = viewState())` are inlined verbatim at
/// call sites in other modules; the referenced module-local symbol must be registered
/// so the injected expression resolves to a qualified path.
#[test]
fn default_arg_idents_resolve_to_qualified_paths_in_importing_modules() {
    // alpha exports `isHidden(v = viewState())` and `rounded(x, passes = ROUNDING)`;
    // both defaults mention module-local symbols that are NOT exported.
    let alpha = ModuleIR {
        source_path: "src/lib/view.ts".to_string(),
        mod_path: vec!["lib".to_string(), "view".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["isHidden".to_string(), "rounded".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![LocalBindingIR {
            name: "ROUNDING".to_string(),
            ty: Some(TypeIR::Number),
            init: ExprIR::NumberLit(2.0),
        }],
        helpers: vec![
            HelperFnIR {
                name: "viewState".to_string(),
                params: vec![],
                return_type: Some(TypeIR::JsonValue),
                body: vec![StmtIR::Return(Some(ExprIR::NumberLit(1.0)))],
                takes_cx: false,
                is_async: false,
            },
            helper(
                "isHidden",
                vec![ParamIR {
                    name: "v".to_string(),
                    ty: Some(TypeIR::JsonValue),
                    default_value: Some(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("viewState".to_string())),
                        args: vec![],
                    }),
                }],
                vec![StmtIR::Return(Some(ExprIR::BoolLit(true)))],
            ),
            helper(
                "rounded",
                vec![
                    ParamIR {
                        name: "x".to_string(),
                        ty: Some(TypeIR::Number),
                        default_value: None,
                    },
                    ParamIR {
                        name: "passes".to_string(),
                        ty: Some(TypeIR::Number),
                        default_value: Some(ExprIR::Ident("ROUNDING".to_string())),
                    },
                ],
                vec![StmtIR::Return(Some(ExprIR::Ident("x".to_string())))],
            ),
        ],
        contexts: vec![],
        components: vec![],
    };

    // beta calls both helpers with the defaulted arguments omitted.
    let beta = ModuleIR {
        source_path: "src/features/beta.ts".to_string(),
        mod_path: vec!["features".to_string(), "beta".to_string()],
        imports: vec![ModuleImportIR {
            source: "../lib/view".to_string(),
            resolved_module: Some("src/lib/view.ts".to_string()),
            specifiers: vec![
                ImportSpecIR {
                    imported: "isHidden".to_string(),
                    local: "isHidden".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "rounded".to_string(),
                    local: "rounded".to_string(),
                    is_type: false,
                },
            ],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "probe",
            vec![],
            vec![
                StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("isHidden".to_string())),
                    args: vec![],
                }),
                StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("rounded".to_string())),
                    args: vec![ExprIR::NumberLit(3.0)],
                }),
            ],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![alpha, beta]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let beta_rs = find_file(&proj, "src/modules/features/beta.rs");
    assert!(
        beta_rs.contains("crate::modules::lib::view::view_state()"),
        "default `viewState()` must be injected as a qualified call:\n{beta_rs}"
    );
    assert!(
        beta_rs.contains("crate::modules::lib::view::const_rounding()"),
        "default `ROUNDING` must be injected as a qualified const fn call:\n{beta_rs}"
    );
    // The defining module keeps its own bare definitions working.
    let alpha_rs = find_file(&proj, "src/modules/lib/view.rs");
    assert!(alpha_rs.contains("pub fn view_state()"));
    assert!(alpha_rs.contains("pub fn const_rounding()"));
}

/// Chained defaults: `outer(v = middle())` where `middle(w = inner())` mentions
/// another module-local helper. Registration must follow the chain.
#[test]
fn chained_default_args_are_registered_transitively() {
    let alpha = ModuleIR {
        source_path: "src/lib/chain.ts".to_string(),
        mod_path: vec!["lib".to_string(), "chain".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["outer".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            helper(
                "innerBase",
                vec![],
                vec![StmtIR::Return(Some(ExprIR::NumberLit(7.0)))],
            ),
            helper(
                "middle",
                vec![ParamIR {
                    name: "w".to_string(),
                    ty: Some(TypeIR::Number),
                    default_value: Some(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("innerBase".to_string())),
                        args: vec![],
                    }),
                }],
                vec![StmtIR::Return(Some(ExprIR::Ident("w".to_string())))],
            ),
            helper(
                "outer",
                vec![ParamIR {
                    name: "v".to_string(),
                    ty: Some(TypeIR::Number),
                    default_value: Some(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("middle".to_string())),
                        args: vec![],
                    }),
                }],
                vec![StmtIR::Return(Some(ExprIR::Ident("v".to_string())))],
            ),
        ],
        contexts: vec![],
        components: vec![],
    };

    let beta = ModuleIR {
        source_path: "src/features/use_chain.ts".to_string(),
        mod_path: vec!["features".to_string(), "use_chain".to_string()],
        imports: vec![ModuleImportIR {
            source: "../lib/chain".to_string(),
            resolved_module: Some("src/lib/chain.ts".to_string()),
            specifiers: vec![ImportSpecIR {
                imported: "outer".to_string(),
                local: "outer".to_string(),
                is_type: false,
            }],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "runOuter",
            vec![],
            vec![StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("outer".to_string())),
                args: vec![],
            })],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![alpha, beta]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let beta_rs = find_file(&proj, "src/modules/features/use_chain.rs");
    assert!(
        beta_rs.contains("crate::modules::lib::chain::middle("),
        "first-level default must qualify:\n{beta_rs}"
    );
    assert!(
        beta_rs.contains("crate::modules::lib::chain::inner_base()"),
        "chained default must qualify transitively:\n{beta_rs}"
    );
}

/// Two modules export a type with the same name (`Tile`). A third module in the
/// gallery subtree that never imports it still needs the name for contextual
/// annotations; it must resolve to the directory-proximate definition.
#[test]
fn ambiguous_types_resolve_to_proximate_module() {
    let tile_def = || TypeDef::Alias {
        name: "Tile".to_string(),
        target: TypeIR::String,
        exported: true,
    };

    let gallery_common = ModuleIR {
        source_path: "src/rendering/gallery/common.ts".to_string(),
        mod_path: vec![
            "rendering".to_string(),
            "gallery".to_string(),
            "common".to_string(),
        ],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Tile".to_string()],
        types: vec![tile_def()],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let other_tile = ModuleIR {
        source_path: "src/nowview/warnings.ts".to_string(),
        mod_path: vec!["nowview".to_string(), "warnings".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Tile".to_string()],
        types: vec![tile_def()],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    // isobar shares rendering/gallery with common.ts but not with nowview.
    let isobar = ModuleIR {
        source_path: "src/rendering/gallery/isobar.ts".to_string(),
        mod_path: vec![
            "rendering".to_string(),
            "gallery".to_string(),
            "isobar".to_string(),
        ],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "sheetScene",
            vec![ParamIR {
                name: "tile".to_string(),
                ty: Some(TypeIR::Named("Tile".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::NullLit))],
        )],
        contexts: vec![],
        components: vec![],
    };

    // remote shares no directory with either candidate; stays unresolved.
    let remote = ModuleIR {
        source_path: "src/zephyr/remote.ts".to_string(),
        mod_path: vec!["zephyr".to_string(), "remote".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "farScene",
            vec![ParamIR {
                name: "tile".to_string(),
                ty: Some(TypeIR::Named("Tile".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::NullLit))],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![gallery_common, other_tile, isobar, remote]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let isobar_rs = find_file(&proj, "src/modules/rendering/gallery/isobar.rs");
    assert!(
        isobar_rs.contains("crate::modules::rendering::gallery::common::Tile"),
        "isobar must qualify Tile to the proximate gallery common module:\n{isobar_rs}"
    );

    let remote_rs = find_file(&proj, "src/modules/zephyr/remote.rs");
    assert!(
        !remote_rs.contains("crate::modules::rendering::gallery::common::Tile")
            && !remote_rs.contains("crate::modules::nowview::warnings::Tile"),
        "distant modules must not guess a wrong Tile definition:\n{remote_rs}"
    );

    // Each defining module keeps its own local Tile.
    let common_rs = find_file(&proj, "src/modules/rendering/gallery/common.rs");
    assert!(common_rs.contains("pub type Tile"));
}

/// Ties between equally-proximate candidates are intentionally left unresolved
/// rather than guessed.
#[test]
fn ambiguous_type_ties_stay_unresolved() {
    let tile_def = || TypeDef::Alias {
        name: "Tile".to_string(),
        target: TypeIR::String,
        exported: true,
    };

    let mk = |source: &str, segs: Vec<String>| ModuleIR {
        source_path: source.to_string(),
        mod_path: segs,
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Tile".to_string()],
        types: vec![tile_def()],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let left = mk(
        "src/a/left.ts",
        vec!["shared".to_string(), "left".to_string()],
    );
    let right = mk(
        "src/a/right.ts",
        vec!["shared".to_string(), "right".to_string()],
    );
    let user = ModuleIR {
        source_path: "src/shared/user.ts".to_string(),
        mod_path: vec!["shared".to_string(), "user".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "tieScene",
            vec![ParamIR {
                name: "tile".to_string(),
                ty: Some(TypeIR::Named("Tile".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::NullLit))],
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![left, right, user]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let user_rs = find_file(&proj, "src/modules/shared/user.rs");
    assert!(
        !user_rs.contains("crate::modules::shared::left::Tile")
            && !user_rs.contains("crate::modules::shared::right::Tile"),
        "tied candidates must not be guessed:\n{user_rs}"
    );
}
