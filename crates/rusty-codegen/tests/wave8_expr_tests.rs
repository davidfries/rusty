//! Wave-8 slice-4 regression tests for mechanical expression-codegen fixes in
//! `emit_expr.rs`: E0608 (indexing structs), E0618/E0615 (calling values / taking
//! method values), E0069 (bare `return;` in value-returning functions), E0728
//! (`await` outside async context), and E0057/E0061 (call arity mismatches).

use rusty_codegen::{CodegenOptions, generate_project};
use rusty_ir::*;
use rusty_style::CssStylesheet;

/// Build a single-module [`AppIR`] and return the concatenated generated sources of
/// that module (plus its barrel/mod files).
fn generate_module_sources(
    helpers: Vec<HelperFnIR>,
    types: Vec<TypeDef>,
    classes: Vec<ClassDefIR>,
) -> String {
    let module = ModuleIR {
        source_path: "src/features/w8_t.ts".to_string(),
        mod_path: vec!["features".to_string(), "w8_t".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types,
        classes,
        constants: vec![],
        helpers,
        contexts: vec![],
        components: vec![],
    };
    let app = AppIR {
        name: "w8-t".to_string(),
        title: "W8T".to_string(),
        entry_file: "src/main.ts".to_string(),
        root_component: "Root".to_string(),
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
        modules: vec![module],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };
    let project = generate_project(&app, &CodegenOptions::default())
        .expect("generate_project should succeed for the wave8 test app");
    project
        .files
        .iter()
        .filter(|f| {
            f.relative_path.starts_with("src/modules/") || f.relative_path.contains("w8_t")
        })
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn fetch_await() -> ExprIR {
    ExprIR::Await(Box::new(ExprIR::Fetch {
        url: Box::new(ExprIR::StringLit("/api/x".to_string())),
        method: None,
        headers: None,
        body: None,
    }))
}

// ---------------------------------------------------------------------------
// E0069: `let Ok(..) = fetch(..).await else { return; };` must respect the
// enclosing function's return type.
// ---------------------------------------------------------------------------

#[test]
fn wave8_e0069_let_else_fetch_matches_enclosing_return_type() {
    let value_helper = HelperFnIR {
        name: "get_value".to_string(),
        params: vec![],
        return_type: Some(TypeIR::JsonValue),
        body: vec![
            StmtIR::Let {
                name: "response".to_string(),
                ty: None,
                init: fetch_await(),
                mutable: false,
            },
            StmtIR::Return(Some(ExprIR::NumberLit(1.0))),
        ],
        takes_cx: false,
        is_async: true,
    };
    let option_helper = HelperFnIR {
        name: "get_option".to_string(),
        params: vec![],
        return_type: Some(TypeIR::Option(Box::new(TypeIR::String))),
        body: vec![
            StmtIR::Let {
                name: "response".to_string(),
                ty: None,
                init: fetch_await(),
                mutable: false,
            },
            StmtIR::Return(None),
        ],
        takes_cx: false,
        is_async: true,
    };
    let void_helper = HelperFnIR {
        name: "ping_void".to_string(),
        params: vec![],
        return_type: None,
        body: vec![
            StmtIR::Let {
                name: "response".to_string(),
                ty: None,
                init: fetch_await(),
                mutable: false,
            },
            StmtIR::Return(None),
        ],
        takes_cx: false,
        is_async: true,
    };
    let src = generate_module_sources(
        vec![value_helper, option_helper, void_helper],
        vec![],
        vec![],
    );
    assert!(
        src.contains("else { return serde_json::Value::Null; }"),
        "value-returning fn must return Null from the fetch let-else, got:\n{src}"
    );
    assert!(
        src.contains("else { return None; }"),
        "Option-returning fn must return None from the fetch let-else, got:\n{src}"
    );
    assert!(
        src.contains("else { return; }"),
        "void fn keeps the bare return, got:\n{src}"
    );
}

#[test]
fn wave8_e0069_bare_return_in_value_fn_uses_default() {
    // `return;` statements (not just let-else) already lowered through
    // `bare_return_stmt`; guard the behavior end-to-end here too.
    let helper = HelperFnIR {
        name: "early_out".to_string(),
        params: vec![],
        return_type: Some(TypeIR::JsonValue),
        body: vec![
            StmtIR::If {
                test: ExprIR::BoolLit(false),
                consequent: vec![StmtIR::Return(None)],
                alternate: None,
            },
            StmtIR::Return(Some(ExprIR::NumberLit(1.0))),
        ],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![], vec![]);
    assert!(
        src.contains("return serde_json::Value::Null;"),
        "bare return inside a Value fn must yield Null, got:\n{src}"
    );
    assert!(
        !src.contains("{ return; }"),
        "no bare `return;` should survive in a Value fn, got:\n{src}"
    );
}

// ---------------------------------------------------------------------------
// E0728: try/catch containing awaits inside a synchronous context must spawn
// instead of emitting `async { .. }.await` outside an async block.
// ---------------------------------------------------------------------------

#[test]
fn wave8_e0728_try_catch_with_awaits_in_sync_fn_spawns_task() {
    let sync_helper = HelperFnIR {
        name: "handle_sync".to_string(),
        params: vec![],
        return_type: None,
        body: vec![StmtIR::TryCatch {
            try_body: vec![StmtIR::Expr(fetch_await())],
            catch_param: Some("e".to_string()),
            catch_body: vec![StmtIR::NativeRust("let _wave8_caught = 1;".to_string())],
            finally_body: vec![],
        }],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![sync_helper], vec![], vec![]);
    assert!(
        src.contains("spawn_async(async move {"),
        "sync try/catch with awaits must spawn a task, got:\n{src}"
    );
    assert_eq!(
        src.matches("}.await;").count(),
        1,
        "exactly one inner `.await` (inside the spawned async block), got:\n{src}"
    );
}

#[test]
fn wave8_e0728_try_catch_in_async_fn_stays_inline() {
    let async_helper = HelperFnIR {
        name: "handle_async".to_string(),
        params: vec![],
        return_type: None,
        body: vec![StmtIR::TryCatch {
            try_body: vec![StmtIR::Expr(fetch_await())],
            catch_param: Some("e".to_string()),
            catch_body: vec![StmtIR::NativeRust("let _wave8_caught = 1;".to_string())],
            finally_body: vec![],
        }],
        takes_cx: false,
        is_async: true,
    };
    let src = generate_module_sources(vec![async_helper], vec![], vec![]);
    assert!(
        !src.contains("spawn_async"),
        "async fn try/catch must not spawn, got:\n{src}"
    );
    assert!(
        src.contains("= async {"),
        "async fn try/catch keeps the inline async block, got:\n{src}"
    );
}

// ---------------------------------------------------------------------------
// E0618: immediately-invoked async arrows must be parenthesized (and run);
// JSON values / strings are not callable.
// ---------------------------------------------------------------------------

#[test]
fn wave8_e0618_async_arrow_iife_is_parenthesized_and_spawned() {
    let iife = ExprIR::Call {
        callee: Box::new(ExprIR::ArrowFn {
            params: vec![],
            body: ArrowBody::Block(vec![StmtIR::Return(None)]),
            is_async: true,
        }),
        args: vec![],
    };
    let sync_helper = HelperFnIR {
        name: "run_iife_sync".to_string(),
        params: vec![],
        return_type: None,
        body: vec![StmtIR::Expr(iife_clone_async())],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![sync_helper], vec![], vec![]);
    assert!(
        src.contains("(move || async move"),
        "IIFE closure must be wrapped in parentheses, got:\n{src}"
    );
    assert!(
        src.contains("spawn_async(("),
        "sync-context IIFE must be spawned so the future runs, got:\n{src}"
    );
    let _ = iife;

    let async_helper = HelperFnIR {
        name: "run_iife_async".to_string(),
        params: vec![],
        return_type: None,
        body: vec![StmtIR::Expr(ExprIR::Call {
            callee: Box::new(ExprIR::ArrowFn {
                params: vec![],
                body: ArrowBody::Block(vec![StmtIR::Return(None)]),
                is_async: true,
            }),
            args: vec![],
        })],
        takes_cx: false,
        is_async: true,
    };
    let src = generate_module_sources(vec![async_helper], vec![], vec![]);
    assert!(
        src.contains(")().await"),
        "async-context IIFE must await the produced future, got:\n{src}"
    );
}

fn iife_clone_async() -> ExprIR {
    ExprIR::Call {
        callee: Box::new(ExprIR::ArrowFn {
            params: vec![],
            body: ArrowBody::Block(vec![StmtIR::Return(None)]),
            is_async: true,
        }),
        args: vec![],
    }
}

#[test]
fn wave8_e0618_value_callee_evaluates_args_and_yields_default() {
    let helper = HelperFnIR {
        name: "call_value".to_string(),
        params: vec![],
        return_type: None,
        body: vec![
            StmtIR::Let {
                name: "v".to_string(),
                ty: Some(TypeIR::JsonValue),
                init: ExprIR::NumberLit(1.0),
                mutable: false,
            },
            StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("v".to_string())),
                args: vec![ExprIR::NumberLit(2.0)],
            }),
        ],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![], vec![]);
    assert!(
        src.contains("let _ = 2.0_f64;"),
        "arguments of an uncallable Value must still be evaluated, got:\n{src}"
    );
    assert!(
        !src.contains("v(2.0_f64)"),
        "must not emit a direct call on a Value, got:\n{src}"
    );
}

#[test]
fn wave8_e0618_optional_callback_call_is_guarded() {
    // Calling an `Option<Callback>` binding must not emit a direct `cb(args)` (E0618);
    // the call goes through a None-safe match.
    let helper = HelperFnIR {
        name: "fire_optional".to_string(),
        params: vec![ParamIR {
            name: "cb".to_string(),
            ty: Some(TypeIR::Option(Box::new(TypeIR::Callback {
                params: vec![TypeIR::String],
                ret: Box::new(TypeIR::Void),
            }))),
            default_value: None,
        }],
        return_type: None,
        body: vec![StmtIR::Expr(ExprIR::Call {
            callee: Box::new(ExprIR::Ident("cb".to_string())),
            args: vec![ExprIR::StringLit("x".to_string())],
        })],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![], vec![]);
    assert!(
        !src.contains("cb(\"x\")") && !src.contains("cb (\"x\")"),
        "must not emit a raw call on an Option<Callback>, got:\n{src}"
    );
    assert!(
        src.contains(".call("),
        "optional callback call must route through .call(..), got:\n{src}"
    );
}

#[test]
fn wave8_e0608_inline_struct_index_uses_field_or_serde_bridge() {
    // Alias types lower to `InlineStruct` receivers; indexing them must not fall through
    // to the numeric `[.. as usize]` path (which produced parse::<f64>() garbage).
    let job_alias = TypeDef::Alias {
        name: "Wave8IJob".to_string(),
        target: TypeIR::InlineStruct(vec![FieldDef {
            name: "cancelled".to_string(),
            rust_name: "cancelled".to_string(),
            ty: TypeIR::Bool,
            optional: false,
        }]),
        exported: false,
    };
    let helper = HelperFnIR {
        name: "read_inline_job".to_string(),
        params: vec![ParamIR {
            name: "job".to_string(),
            ty: Some(TypeIR::Named("Wave8IJob".to_string())),
            default_value: None,
        }],
        return_type: None,
        body: vec![
            StmtIR::Expr(ExprIR::Index {
                object: Box::new(ExprIR::Ident("job".to_string())),
                index: Box::new(ExprIR::StringLit("cancelled".to_string())),
            }),
            StmtIR::Expr(ExprIR::Index {
                object: Box::new(ExprIR::Ident("job".to_string())),
                index: Box::new(ExprIR::StringLit("nope".to_string())),
            }),
        ],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![job_alias], vec![]);
    assert!(
        src.contains("job.cancelled"),
        "inline-struct index must lower to field access, got:\n{src}"
    );
    assert!(
        !src.contains("as usize].clone()"),
        "must not fall through to numeric bracket indexing, got:\n{src}"
    );
    assert!(
        src.contains("serde_json::to_value(&job)"),
        "unknown inline-struct keys use the serde bridge, got:\n{src}"
    );
}

// ---------------------------------------------------------------------------
// E0615: methods referenced as values are wrapped in callable Callbacks.
// ---------------------------------------------------------------------------

#[test]
fn wave8_e0615_method_reference_wrapped_as_callback() {
    let cache = ClassDefIR {
        name: "Wave8Cache".to_string(),
        exported: false,
        super_class: None,
        fields: vec![],
        constructor_params: vec![],
        constructor_body: vec![],
        methods: vec![
            ClassMethodIR {
                name: "budget".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(ExprIR::NumberLit(1.0)))],
                is_async: false,
            },
            ClassMethodIR {
                name: "size".to_string(),
                params: vec![ParamIR {
                    name: "key".to_string(),
                    ty: Some(TypeIR::String),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(ExprIR::NumberLit(2.0)))],
                is_async: false,
            },
        ],
    };
    let helper = HelperFnIR {
        name: "peek_cache".to_string(),
        params: vec![ParamIR {
            name: "cache".to_string(),
            ty: Some(TypeIR::Named("Wave8Cache".to_string())),
            default_value: None,
        }],
        return_type: None,
        body: vec![
            StmtIR::Expr(ExprIR::Member {
                object: Box::new(ExprIR::Ident("cache".to_string())),
                property: "budget".to_string(),
            }),
            StmtIR::Expr(ExprIR::Member {
                object: Box::new(ExprIR::Ident("cache".to_string())),
                property: "size".to_string(),
            }),
        ],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![], vec![cache]);
    assert!(
        src.contains("Callback::new(move |_: ()|") && src.contains(".budget()"),
        "zero-param method reference must become a Callback closure, got:\n{src}"
    );
    assert!(
        src.contains("move |__p0: String|") && src.contains(".size(__p0)"),
        "typed-param method reference must bind typed closure params, got:\n{src}"
    );
    assert!(
        !src.contains("cache.budget;"),
        "raw method-value access must be gone, got:\n{src}"
    );
}

// ---------------------------------------------------------------------------
// E0608: indexing a struct-typed value maps string keys onto fields (or a
// serde bridge), never `struct["key"]`.
// ---------------------------------------------------------------------------

#[test]
fn wave8_e0608_struct_index_uses_field_or_serde_bridge() {
    let job = TypeDef::Struct {
        name: "Wave8Job".to_string(),
        exported: false,
        fields: vec![FieldDef {
            name: "cancelled".to_string(),
            rust_name: "cancelled".to_string(),
            ty: TypeIR::Bool,
            optional: false,
        }],
    };
    let helper = HelperFnIR {
        name: "read_job".to_string(),
        params: vec![ParamIR {
            name: "job".to_string(),
            ty: Some(TypeIR::Named("Wave8Job".to_string())),
            default_value: None,
        }],
        return_type: None,
        body: vec![
            StmtIR::Expr(ExprIR::Index {
                object: Box::new(ExprIR::Ident("job".to_string())),
                index: Box::new(ExprIR::StringLit("cancelled".to_string())),
            }),
            StmtIR::Expr(ExprIR::Index {
                object: Box::new(ExprIR::Ident("job".to_string())),
                index: Box::new(ExprIR::StringLit("mystery".to_string())),
            }),
        ],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![job], vec![]);
    assert!(
        src.contains("job.cancelled"),
        "string-literal index matching a field must lower to field access, got:\n{src}"
    );
    assert!(
        !src.contains("job[\"cancelled\"]"),
        "must not bracket-index a struct, got:\n{src}"
    );
    assert!(
        src.contains("serde_json::to_value(&job)"),
        "unknown keys must fall back to the serde bridge, got:\n{src}"
    );
}

#[test]
fn wave8_e0608_option_struct_index_unwraps_then_maps_field() {
    // `Option<Struct>` indexed directly must unwrap before field access rather than
    // emitting `opt["key"]` (E0608 on the Option type).
    let job = TypeDef::Struct {
        name: "Wave8OptJob".to_string(),
        exported: false,
        fields: vec![FieldDef {
            name: "done".to_string(),
            rust_name: "done".to_string(),
            ty: TypeIR::Bool,
            optional: false,
        }],
    };
    let helper = HelperFnIR {
        name: "read_opt_job".to_string(),
        params: vec![ParamIR {
            name: "job".to_string(),
            ty: Some(TypeIR::Option(Box::new(TypeIR::Named(
                "Wave8OptJob".to_string(),
            )))),
            default_value: None,
        }],
        return_type: None,
        body: vec![StmtIR::Expr(ExprIR::Index {
            object: Box::new(ExprIR::Ident("job".to_string())),
            index: Box::new(ExprIR::StringLit("done".to_string())),
        })],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![helper], vec![job], vec![]);
    assert!(
        src.contains(".as_ref().unwrap().done"),
        "Option<struct> index must unwrap then take the field, got:\n{src}"
    );
    assert!(
        !src.contains("job[\"done\"]"),
        "must not bracket-index through the Option, got:\n{src}"
    );
}

// ---------------------------------------------------------------------------
// E0057/E0061: calls padded/truncated to the known signature arity.
// ---------------------------------------------------------------------------

#[test]
fn wave8_arity_extra_args_truncated_missing_args_padded() {
    let add2 = HelperFnIR {
        name: "wave8_add2".to_string(),
        params: vec![
            ParamIR {
                name: "a".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            },
            ParamIR {
                name: "b".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            },
        ],
        return_type: Some(TypeIR::Number),
        body: vec![StmtIR::Return(Some(ExprIR::Binary {
            op: BinaryOp::Add,
            left: Box::new(ExprIR::Ident("a".to_string())),
            right: Box::new(ExprIR::Ident("b".to_string())),
        }))],
        takes_cx: false,
        is_async: false,
    };
    let over = HelperFnIR {
        name: "wave8_over".to_string(),
        params: vec![],
        return_type: Some(TypeIR::Number),
        body: vec![StmtIR::Return(Some(ExprIR::Call {
            callee: Box::new(ExprIR::Ident("wave8_add2".to_string())),
            args: vec![
                ExprIR::NumberLit(11.0),
                ExprIR::NumberLit(22.0),
                ExprIR::NumberLit(33.0),
            ],
        }))],
        takes_cx: false,
        is_async: false,
    };
    let under = HelperFnIR {
        name: "wave8_under".to_string(),
        params: vec![],
        return_type: Some(TypeIR::Number),
        body: vec![StmtIR::Return(Some(ExprIR::Call {
            callee: Box::new(ExprIR::Ident("wave8_add2".to_string())),
            args: vec![ExprIR::NumberLit(11.0)],
        }))],
        takes_cx: false,
        is_async: false,
    };
    let src = generate_module_sources(vec![add2, over, under], vec![], vec![]);
    assert!(
        !src.contains("33.0_f64"),
        "extra args past a non-rest signature must be dropped, got:\n{src}"
    );
    assert!(
        src.contains("11.0_f64, 22.0_f64)"),
        "two-arg call kept intact, got:\n{src}"
    );
    assert!(
        src.contains("11.0_f64, Default::default())"),
        "missing trailing args padded with defaults, got:\n{src}"
    );
}
// scratch: appended temporarily
