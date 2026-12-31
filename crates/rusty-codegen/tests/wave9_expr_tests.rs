//! Wave-9 slice-4 regression tests for `crates/rusty-codegen/src/emit_expr.rs`.

use rusty_codegen::{CodegenOptions, generate_project};
use rusty_ir::*;
use rusty_style::CssStylesheet;

fn id(name: &str) -> ExprIR {
    ExprIR::Ident(name.to_string())
}

fn s(val: &str) -> ExprIR {
    ExprIR::StringLit(val.to_string())
}

fn num(val: f64) -> ExprIR {
    ExprIR::NumberLit(val)
}

fn mc(receiver: ExprIR, method: &str, args: Vec<ExprIR>) -> ExprIR {
    ExprIR::MethodCall {
        receiver: Box::new(receiver),
        method: method.to_string(),
        args,
    }
}

fn mem(object: ExprIR, property: &str) -> ExprIR {
    ExprIR::Member {
        object: Box::new(object),
        property: property.to_string(),
    }
}

fn call(callee: ExprIR, args: Vec<ExprIR>) -> ExprIR {
    ExprIR::Call {
        callee: Box::new(callee),
        args,
    }
}

fn let_stmt(name: &str, ty: Option<TypeIR>, init: ExprIR) -> StmtIR {
    StmtIR::Let {
        name: name.to_string(),
        ty,
        init,
        mutable: false,
    }
}

fn generate_modules(modules: Vec<ModuleIR>, target_substr: &str) -> String {
    let app = AppIR {
        name: "w9-t".to_string(),
        title: "W9T".to_string(),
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
        modules,
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };
    let project = generate_project(&app, &CodegenOptions::default())
        .expect("generate_project should succeed for wave9 test app");
    project
        .files
        .iter()
        .filter(|f| f.relative_path.contains(target_substr))
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn single_module(
    helpers: Vec<HelperFnIR>,
    types: Vec<TypeDef>,
    classes: Vec<ClassDefIR>,
) -> String {
    let module = ModuleIR {
        source_path: "src/features/w9_t.ts".to_string(),
        mod_path: vec!["features".to_string(), "w9_t".to_string()],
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
    generate_modules(vec![module], "w9_t")
}

// ---------------------------------------------------------------------------
// 1. Local scope shadowing in emit_call & should_emit_await
// ---------------------------------------------------------------------------

#[test]
fn wave9_local_shadowing_beats_cross_module_helpers() {
    let other_mod = ModuleIR {
        source_path: "src/lib/net.ts".to_string(),
        mod_path: vec!["lib".to_string(), "net".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["download".to_string(), "field".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "download".to_string(),
                params: vec![],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(s("remote")))],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "field".to_string(),
                params: vec![ParamIR {
                    name: "args".to_string(),
                    ty: Some(TypeIR::Array(Box::new(TypeIR::String))),
                    default_value: None,
                }],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(s("helper_field")))],
                takes_cx: false,
                is_async: false,
            },
        ],
        contexts: vec![],
        components: vec![],
    };
    let caller_mod = ModuleIR {
        source_path: "src/features/w9_t.ts".to_string(),
        mod_path: vec!["features".to_string(), "w9_t".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "run".to_string(),
            params: vec![
                ParamIR {
                    name: "items".to_string(),
                    ty: Some(TypeIR::Array(Box::new(TypeIR::String))),
                    default_value: None,
                },
                ParamIR {
                    name: "download".to_string(),
                    ty: Some(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::String),
                    }),
                    default_value: None,
                },
                ParamIR {
                    name: "field".to_string(),
                    ty: Some(TypeIR::Callback {
                        params: vec![TypeIR::String],
                        ret: Box::new(TypeIR::String),
                    }),
                    default_value: None,
                },
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt("a", None, ExprIR::Await(Box::new(call(id("download"), vec![])))),
                let_stmt(
                    "b",
                    None,
                    call(id("field"), vec![ExprIR::Spread(Box::new(id("items")))]),
                ),
            ],
            takes_cx: false,
            is_async: true,
        }],
        contexts: vec![],
        components: vec![],
    };

    let out = generate_modules(vec![other_mod, caller_mod], "w9_t");
    assert!(
        !out.contains("lib::net::download") && !out.contains("download().await"),
        "local `download` should not route to cross-module async helper:\n{out}"
    );
    assert!(
        out.contains("download.call(())"),
        "local callback `download` should invoke `.call(())`:\n{out}"
    );
    assert!(
        !out.contains("lib::net::field") && !out.contains("crate::modules::lib::net::field"),
        "spread call to local `field` should not route to cross-module helper:\n{out}"
    );
    assert!(
        out.contains("field("),
        "spread call to local `field` should invoke local binding:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 2. .reduce() index parameter
// ---------------------------------------------------------------------------

#[test]
fn wave9_reduce_supports_index_param_and_preserves_two_param_form() {
    let out = single_module(
        vec![HelperFnIR {
            name: "sum".to_string(),
            params: vec![ParamIR {
                name: "nums".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                default_value: None,
            }],
            return_type: Some(TypeIR::Number),
            body: vec![
                let_stmt(
                    "withIdx",
                    None,
                    mc(
                        id("nums"),
                        "reduce",
                        vec![
                            ExprIR::ArrowFn {
                                params: vec![
                                    ParamIR {
                                        name: "acc".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                    ParamIR {
                                        name: "item".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                    ParamIR {
                                        name: "i".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                ],
                                body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                                    op: BinaryOp::Add,
                                    left: Box::new(ExprIR::Binary {
                                        op: BinaryOp::Add,
                                        left: Box::new(id("acc")),
                                        right: Box::new(id("item")),
                                    }),
                                    right: Box::new(id("i")),
                                })),
                                is_async: false,
                            },
                            num(0.0),
                        ],
                    ),
                ),
                let_stmt(
                    "twoParam",
                    None,
                    mc(
                        id("nums"),
                        "reduce",
                        vec![
                            ExprIR::ArrowFn {
                                params: vec![
                                    ParamIR {
                                        name: "acc".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                    ParamIR {
                                        name: "x".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                ],
                                body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                                    op: BinaryOp::Add,
                                    left: Box::new(id("acc")),
                                    right: Box::new(id("x")),
                                })),
                                is_async: false,
                            },
                            num(0.0),
                        ],
                    ),
                ),
                StmtIR::Return(Some(ExprIR::Binary {
                    op: BinaryOp::Add,
                    left: Box::new(id("withIdx")),
                    right: Box::new(id("twoParam")),
                })),
            ],
            takes_cx: false,
            is_async: false,
        }],
        vec![],
        vec![],
    );

    assert!(
        out.contains(".enumerate().fold(0.0_f64, |acc, (__rusty_idx, __rusty_item)| { let item = __rusty_item.clone(); let i = __rusty_idx as f64;"),
        "expected 3-param reduce to enumerate and bind index as f64:\n{out}"
    );
    assert!(
        out.contains(".fold(0.0_f64, |acc, __rusty_item| { let x = __rusty_item.clone();"),
        "expected 2-param reduce to stay non-enumerated:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 3. Builtin globals, static methods, typeof, Math.*, createImageBitmap, console
// ---------------------------------------------------------------------------

#[test]
fn wave9_builtins_typeof_math_values_console_and_bitmap() {
    let out = single_module(
        vec![HelperFnIR {
            name: "builtins".to_string(),
            params: vec![
                ParamIR {
                    name: "s1".to_string(),
                    ty: Some(TypeIR::Named("AbortSignal".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "nums".to_string(),
                    ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                    default_value: None,
                },
                ParamIR {
                    name: "text".to_string(),
                    ty: Some(TypeIR::String),
                    default_value: None,
                },
                ParamIR {
                    name: "canvas".to_string(),
                    ty: Some(TypeIR::Named("HTMLCanvasElement".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "abortSignal".to_string(),
                    ty: Some(TypeIR::Number),
                    default_value: None,
                },
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt("dpr", None, id("devicePixelRatio")),
                let_stmt(
                    "anySig",
                    None,
                    mc(id("AbortSignal"), "any", vec![ExprIR::ArrayLit(vec![SpreadItem::Item(id("s1"))])]),
                ),
                let_stmt("emptySig", None, mc(id("AbortSignal"), "any", vec![])),
                let_stmt("f32", None, mc(id("Float32Array"), "from", vec![id("nums")])),
                let_stmt(
                    "u8",
                    None,
                    mc(
                        id("Uint8Array"),
                        "from",
                        vec![
                            id("text"),
                            ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "c".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(mc(id("c"), "charCodeAt", vec![num(0.0)]))),
                                is_async: false,
                            },
                        ],
                    ),
                ),
                let_stmt(
                    "f32Mapped",
                    None,
                    mc(
                        id("Float32Array"),
                        "from",
                        vec![
                            id("nums"),
                            ExprIR::ArrowFn {
                                params: vec![
                                    ParamIR {
                                        name: "v".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                    ParamIR {
                                        name: "idx".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                ],
                                body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                                    op: BinaryOp::Add,
                                    left: Box::new(id("v")),
                                    right: Box::new(id("idx")),
                                })),
                                is_async: false,
                            },
                        ],
                    ),
                ),
                let_stmt(
                    "bmp",
                    None,
                    ExprIR::Await(Box::new(call(id("createImageBitmap"), vec![id("canvas")]))),
                ),
                let_stmt(
                    "tPath2D",
                    None,
                    ExprIR::Unary {
                        op: UnaryOp::TypeOf,
                        operand: Box::new(id("Path2D")),
                    },
                ),
                let_stmt(
                    "tUrl",
                    None,
                    ExprIR::Unary {
                        op: UnaryOp::TypeOf,
                        operand: Box::new(id("URL")),
                    },
                ),
                let_stmt(
                    "tMath",
                    None,
                    ExprIR::Unary {
                        op: UnaryOp::TypeOf,
                        operand: Box::new(id("Math")),
                    },
                ),
                let_stmt(
                    "tConsole",
                    None,
                    ExprIR::Unary {
                        op: UnaryOp::TypeOf,
                        operand: Box::new(id("console")),
                    },
                ),
                let_stmt("ceilFn", None, mem(id("Math"), "ceil")),
                let_stmt("froundFn", None, mem(id("Math"), "fround")),
                let_stmt("signFn", None, mem(id("Math"), "sign")),
                let_stmt("logFn", None, mem(id("Math"), "log")),
                let_stmt("cVal", None, id("console")),
                let_stmt(
                    "boundLog",
                    None,
                    mc(mem(id("console"), "log"), "bind", vec![id("console")]),
                ),
                let_stmt(
                    "boundErr",
                    None,
                    mc(mem(id("console"), "error"), "bind", vec![id("console")]),
                ),
                StmtIR::Expr(call(id("ceilFn"), vec![num(1.2)])),
                StmtIR::Expr(call(id("boundLog"), vec![s("hi")])),
                let_stmt("keepLocal", None, id("abortSignal")),
            ],
            takes_cx: false,
            is_async: true,
        }],
        vec![],
        vec![],
    );

    assert!(out.contains("js_window().device_pixel_ratio"), "missing devicePixelRatio:\n{out}");
    assert!(out.contains("AbortSignal::any(vec![s1.clone()])"), "missing AbortSignal::any:\n{out}");
    assert!(
        out.contains("AbortSignal::any(Vec::<AbortSignal>::new())"),
        "missing 0-arg AbortSignal::any:\n{out}"
    );
    assert!(out.contains("Float32Array::from_vec("), "missing Float32Array::from_vec:\n{out}");
    assert!(
        out.contains("Uint8Array((text.clone()).chars().map(")
            && out.contains("js_char_code_at(&c, 0.0_f64)"),
        "missing Uint8Array.from string mapper:\n{out}"
    );
    assert!(
        out.contains(".enumerate().map(|(__rusty_idx, __rusty_item)|"),
        "missing 2-param Float32Array.from mapper:\n{out}"
    );
    assert!(
        out.contains("create_image_bitmap(canvas.clone()).await"),
        "missing awaited create_image_bitmap:\n{out}"
    );
    assert!(
        out.contains("let t_path2_d = \"function\".to_string();")
            || out.contains("let t_path2d = \"function\".to_string();"),
        "missing typeof Path2D == function:\n{out}"
    );
    assert!(
        out.contains("let t_url = \"function\".to_string();"),
        "missing typeof URL == function:\n{out}"
    );
    assert!(
        out.contains("let t_math = \"object\".to_string();"),
        "missing typeof Math == object:\n{out}"
    );
    assert!(
        out.contains("let t_console = \"object\".to_string();"),
        "missing typeof console == object:\n{out}"
    );
    assert!(
        out.contains("Callback::new(move |x: f64| x.ceil())"),
        "missing Math.ceil callback:\n{out}"
    );
    assert!(
        out.contains("Callback::new(move |x: f64| (x as f32) as f64)"),
        "missing Math.fround callback:\n{out}"
    );
    assert!(
        out.contains("if x == 0.0 || x.is_nan() { x } else { x.signum() }"),
        "missing Math.sign callback:\n{out}"
    );
    assert!(
        out.contains("Callback::new(move |x: f64| x.ln())"),
        "missing Math.log callback:\n{out}"
    );
    assert!(out.contains("ceil_fn.call("), "Math.ceil value should infer Callback:\n{out}");
    assert!(out.contains("let c_val = serde_json::Value::Null;"), "missing console value:\n{out}");
    assert!(
        out.contains("Callback::new(move |__msg: serde_json::Value| { println!(\"{__msg}\"); })"),
        "missing console.log.bind:\n{out}"
    );
    assert!(
        out.contains("Callback::new(move |__msg: serde_json::Value| { eprintln!(\"{__msg}\"); })"),
        "missing console.error.bind:\n{out}"
    );
    assert!(
        out.contains("bound_log.call("),
        "console.log.bind should infer Callback:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 4. Never-type constructor fallback & WebGPURenderer
// ---------------------------------------------------------------------------

#[test]
fn wave9_emit_new_webgpu_renderer_and_non_poisoning_fallback() {
    let out = single_module(
        vec![HelperFnIR {
            name: "ctors".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt(
                    "r1",
                    None,
                    ExprIR::New {
                        callee: Box::new(id("WebGPURenderer")),
                        args: vec![],
                    },
                ),
                let_stmt(
                    "r2",
                    None,
                    ExprIR::New {
                        callee: Box::new(mem(id("THREE"), "WebGPURenderer")),
                        args: vec![],
                    },
                ),
                let_stmt(
                    "be",
                    None,
                    mem(id("r1"), "backend"),
                ),
                let_stmt(
                    "unknown",
                    None,
                    ExprIR::New {
                        callee: Box::new(id("UnknownWidget")),
                        args: vec![],
                    },
                ),
            ],
            takes_cx: false,
            is_async: false,
        }],
        vec![],
        vec![],
    );

    assert!(out.contains("WebGPURenderer::new("), "missing WebGPURenderer::new:\n{out}");
    assert!(out.contains("r1.backend.clone()"), "missing WebGPURenderer.backend field:\n{out}");
    assert!(
        !out.contains("unimplemented!(\"unsupported constructor"),
        "unknown constructors must not emit unimplemented!:\n{out}"
    );
    assert!(
        out.contains("let unknown = serde_json::Value::Null;"),
        "unknown constructors should emit serde_json::Value::Null:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 5. __rusty_object_omit
// ---------------------------------------------------------------------------

#[test]
fn wave9_object_omit_json_and_typed_sources() {
    let out = single_module(
        vec![HelperFnIR {
            name: "omit".to_string(),
            params: vec![
                ParamIR {
                    name: "raw".to_string(),
                    ty: Some(TypeIR::JsonValue),
                    default_value: None,
                },
                ParamIR {
                    name: "cfg".to_string(),
                    ty: Some(TypeIR::Named("Cfg".to_string())),
                    default_value: None,
                },
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt(
                    "a",
                    None,
                    call(
                        id("__rusty_object_omit"),
                        vec![
                            id("raw"),
                            ExprIR::ArrayLit(vec![SpreadItem::Item(s("k1")), SpreadItem::Item(s("k2"))]),
                        ],
                    ),
                ),
                let_stmt(
                    "b",
                    None,
                    call(
                        id("__rusty_object_omit"),
                        vec![id("cfg"), ExprIR::ArrayLit(vec![SpreadItem::Item(s("secret"))])],
                    ),
                ),
            ],
            takes_cx: false,
            is_async: false,
        }],
        vec![TypeDef::Struct {
            name: "Cfg".to_string(),
            fields: vec![FieldDef {
                name: "secret".to_string(),
                rust_name: "secret".to_string(),
                ty: TypeIR::String,
                optional: false,
            }],
            exported: false,
        }],
        vec![],
    );

    assert!(
        out.contains("js_object_omit(&raw, &[\"k1\", \"k2\"])"),
        "expected direct js_object_omit for JsonValue:\n{out}"
    );
    assert!(
        out.contains("js_object_omit(&serde_json::to_value(&cfg).unwrap_or(serde_json::Value::Null), &[\"secret\"])"),
        "expected to_value conversion for typed struct:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 6. ExprIR::Assign type inference
// ---------------------------------------------------------------------------

#[test]
fn wave9_assign_infers_concrete_target_type() {
    let out = single_module(
        vec![HelperFnIR {
            name: "assignTest".to_string(),
            params: vec![ParamIR {
                name: "next".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            }],
            return_type: Some(TypeIR::String),
            body: vec![
                StmtIR::Let {
                    name: "job".to_string(),
                    ty: Some(TypeIR::Option(Box::new(TypeIR::Named("Job".to_string())))),
                    init: ExprIR::NullLit,
                    mutable: true,
                },
                StmtIR::Return(Some(mem(
                    ExprIR::Assign {
                        target: Box::new(id("job")),
                        op: AssignOp::Assign,
                        value: Box::new(id("next")),
                    },
                    "label",
                ))),
            ],
            takes_cx: false,
            is_async: false,
        }],
        vec![TypeDef::Struct {
            name: "Job".to_string(),
            fields: vec![FieldDef {
                name: "label".to_string(),
                rust_name: "label".to_string(),
                ty: TypeIR::String,
                optional: false,
            }],
            exported: false,
        }],
        vec![],
    );

    assert!(
        out.contains(".as_ref().unwrap().label"),
        "assign expression should infer Option<Job> from target so .label unwraps:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 7. New runtime struct fields & JsError.{status, detail}
// ---------------------------------------------------------------------------

#[test]
fn wave9_runtime_struct_fields_and_js_error_methods() {
    let out = single_module(
        vec![HelperFnIR {
            name: "fields".to_string(),
            params: vec![
                ParamIR {
                    name: "el".to_string(),
                    ty: Some(TypeIR::Named("HTMLElement".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "mat".to_string(),
                    ty: Some(TypeIR::Named("Material".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "err".to_string(),
                    ty: Some(TypeIR::Named("JsError".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "renderer".to_string(),
                    ty: Some(TypeIR::Named("WebGLRenderer".to_string())),
                    default_value: None,
                },
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt("css", None, mem(mem(id("el"), "style"), "cssText")),
                let_stmt("cls", None, mem(id("el"), "classList")),
                let_stmt("cn", None, mem(id("mat"), "colorNode")),
                let_stmt("wf", None, mem(id("window"), "fetch")),
                let_stmt("rb", None, mem(id("renderer"), "backend")),
                let_stmt("st", None, mem(id("err"), "status")),
                let_stmt("dt", None, mem(id("err"), "detail")),
            ],
            takes_cx: false,
            is_async: false,
        }],
        vec![],
        vec![],
    );

    assert!(out.contains("el.style.css_text"), "missing css_text:\n{out}");
    assert!(out.contains("el.class_list"), "missing class_list:\n{out}");
    assert!(out.contains("mat.color_node"), "missing color_node:\n{out}");
    assert!(out.contains("js_window().fetch"), "missing window.fetch:\n{out}");
    assert!(out.contains("renderer.backend"), "missing renderer.backend:\n{out}");
    assert!(out.contains("err.status()"), "missing err.status():\n{out}");
    assert!(out.contains("err.detail()"), "missing err.detail():\n{out}");
}

// ---------------------------------------------------------------------------
// 8. Non-future .await suppression
// ---------------------------------------------------------------------------

#[test]
fn wave9_suppresses_await_on_callbacks_and_keeps_async_methods() {
    let helper_mod = ModuleIR {
        source_path: "src/lib/sink.ts".to_string(),
        mod_path: vec!["lib".to_string(), "sink".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["finish".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "finish".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Void),
            body: vec![],
            takes_cx: false,
            is_async: true,
        }],
        contexts: vec![],
        components: vec![],
    };
    let main_mod = ModuleIR {
        source_path: "src/features/w9_t.ts".to_string(),
        mod_path: vec!["features".to_string(), "w9_t".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![
            TypeDef::Alias {
                name: "FinishFn".to_string(),
                target: TypeIR::Callback {
                    params: vec![],
                    ret: Box::new(TypeIR::String),
                },
                exported: false,
            },
            TypeDef::Struct {
                name: "Sink".to_string(),
                fields: vec![FieldDef {
                    name: "finish".to_string(),
                    rust_name: "finish".to_string(),
                    ty: TypeIR::Named("FinishFn".to_string()),
                    optional: false,
                }],
                exported: false,
            },
        ],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "realAsync".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(num(1.0)))],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "run".to_string(),
                params: vec![
                    ParamIR {
                        name: "sink".to_string(),
                        ty: Some(TypeIR::Named("Sink".to_string())),
                        default_value: None,
                    },
                    ParamIR {
                        name: "renderer".to_string(),
                        ty: Some(TypeIR::Named("WebGPURenderer".to_string())),
                        default_value: None,
                    },
                    ParamIR {
                        name: "resp".to_string(),
                        ty: Some(TypeIR::Named("Response".to_string())),
                        default_value: None,
                    },
                ],
                return_type: Some(TypeIR::Void),
                body: vec![
                    let_stmt("a", None, ExprIR::Await(Box::new(mc(id("sink"), "finish", vec![])))),
                    let_stmt("b", None, ExprIR::Await(Box::new(call(mem(id("sink"), "finish"), vec![])))),
                    let_stmt("c", None, ExprIR::Await(Box::new(call(id("realAsync"), vec![])))),
                    let_stmt("d", None, ExprIR::Await(Box::new(mc(id("renderer"), "init", vec![])))),
                    let_stmt(
                        "e",
                        None,
                        ExprIR::Await(Box::new(mc(
                            id("renderer"),
                            "readRenderTargetPixelsAsync",
                            vec![id("t"), num(0.0), num(0.0), num(1.0), num(1.0)],
                        ))),
                    ),
                    let_stmt("f", None, ExprIR::Await(Box::new(mc(id("resp"), "json", vec![])))),
                ],
                takes_cx: false,
                is_async: true,
            },
        ],
        contexts: vec![],
        components: vec![],
    };

    let out = generate_modules(vec![helper_mod, main_mod], "w9_t");
    assert!(
        !out.contains("sink.finish.call(()).await"),
        "Callback struct field method call must not emit .await:\n{out}"
    );
    assert!(
        out.contains("let a = sink.finish.call(());"),
        "expected sync Callback call for `a`:\n{out}"
    );
    assert!(
        out.contains("let b = sink.finish.call(());"),
        "expected sync Callback call for `b`:\n{out}"
    );
    assert!(
        out.contains("real_async().await"),
        "async helper call must still emit .await:\n{out}"
    );
    assert!(
        out.contains("renderer.init().await"),
        "WebGPURenderer::init must emit .await:\n{out}"
    );
    assert!(
        out.contains("renderer.read_render_target_pixels_async(")
            && out.contains(").await;"),
        "readRenderTargetPixelsAsync must emit .await:\n{out}"
    );
    assert!(
        !out.contains("resp.json::<serde_json::Value>().unwrap_or_default().await"),
        "response.json() must not emit .await:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 9. DOM variadic append, 0-arg replaceChildren, 3-arg addEventListener, then/catch/finally
// ---------------------------------------------------------------------------

#[test]
fn wave9_dom_methods_and_non_promise_then_catch_finally() {
    let out = single_module(
        vec![
            HelperFnIR {
                name: "doWork".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(num(42.0)))],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "domAndPromises".to_string(),
                params: vec![
                    ParamIR {
                        name: "optEl".to_string(),
                        ty: Some(TypeIR::Option(Box::new(TypeIR::Named("HTMLElement".to_string())))),
                        default_value: None,
                    },
                    ParamIR {
                        name: "form".to_string(),
                        ty: Some(TypeIR::Named("FormData".to_string())),
                        default_value: None,
                    },
                    ParamIR {
                        name: "cb".to_string(),
                        ty: Some(TypeIR::Callback {
                            params: vec![],
                            ret: Box::new(TypeIR::Void),
                        }),
                        default_value: None,
                    },
                    ParamIR {
                        name: "items".to_string(),
                        ty: Some(TypeIR::Array(Box::new(TypeIR::String))),
                        default_value: None,
                    },
                    ParamIR {
                        name: "stub".to_string(),
                        ty: Some(TypeIR::Named("JsPromiseStub".to_string())),
                        default_value: None,
                    },
                ],
                return_type: Some(TypeIR::Void),
                body: vec![
                    let_stmt(
                        "el",
                        Some(TypeIR::Named("HTMLElement".to_string())),
                        mc(id("document"), "createElement", vec![s("div")]),
                    ),
                    StmtIR::Expr(mc(id("el"), "replaceChildren", vec![])),
                    StmtIR::Expr(mc(id("el"), "append", vec![s("a"), s("b")])),
                    StmtIR::Expr(mc(id("optEl"), "replaceChildren", vec![])),
                    StmtIR::Expr(mc(id("optEl"), "append", vec![s("x"), s("y")])),
                    StmtIR::Expr(mc(id("form"), "append", vec![s("k"), s("v")])),
                    StmtIR::Expr(mc(
                        id("el"),
                        "addEventListener",
                        vec![
                            s("scroll"),
                            id("cb"),
                            ExprIR::ObjectLit {
                                type_hint: None,
                                spread: None,
                                extra_spreads: vec![],
                                fields: vec![ObjectFieldIR {
                                    key: "passive".to_string(),
                                    value: ExprIR::BoolLit(true),
                                }],
                                computed_fields: vec![],
                            },
                        ],
                    )),
                    StmtIR::Expr(mc(
                        call(id("doWork"), vec![]),
                        "finally",
                        vec![id("cb")],
                    )),
                    let_stmt(
                        "caught",
                        None,
                        mc(
                            id("items"),
                            "catch",
                            vec![ExprIR::ArrowFn {
                                params: vec![],
                                body: ArrowBody::Expr(Box::new(ExprIR::ArrayLit(vec![]))),
                                is_async: false,
                            }],
                        ),
                    ),
                    let_stmt(
                        "mapped",
                        None,
                        mc(
                            call(id("doWork"), vec![]),
                            "then",
                            vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "v".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                                    op: BinaryOp::Add,
                                    left: Box::new(id("v")),
                                    right: Box::new(num(1.0)),
                                })),
                                is_async: false,
                            }],
                        ),
                    ),
                    StmtIR::Expr(mc(id("stub"), "finally", vec![id("cb")])),
                ],
                takes_cx: false,
                is_async: true,
            },
        ],
        vec![],
        vec![],
    );

    assert!(out.contains("let mut el: HTMLElement ="), "el should be marked mut:\n{out}");
    assert!(out.contains("el.replace_children(());"), "missing 0-arg replace_children:\n{out}");
    assert!(
        out.contains("{ let __el = &mut el; __el.append(\"a\".to_string()); __el.append(\"b\".to_string()); }"),
        "missing variadic append:\n{out}"
    );
    assert!(
        out.contains("opt_el.as_mut().unwrap().replace_children(());"),
        "Option replaceChildren should use as_mut():\n{out}"
    );
    assert!(
        out.contains("if let Some(__el) = (opt_el).as_mut() { __el.append(\"x\".to_string()); __el.append(\"y\".to_string()); }"),
        "Option variadic append should use if let Some(__el) = ...as_mut():\n{out}"
    );
    assert!(
        out.contains("form.append(\"k\".to_string(), \"v\".to_string());"),
        "FormData.append(k, v) must stay 2-arg:\n{out}"
    );
    assert!(
        out.contains("el.add_event_listener(\"scroll\".to_string(), cb.clone());"),
        "3-arg addEventListener should drop options:\n{out}"
    );
    assert!(
        out.contains("{ let __res = do_work().await; cb.call(()); __res }"),
        "finally on async fn should await and invoke callback:\n{out}"
    );
    assert!(
        out.contains("let caught = items;"),
        "catch on Vec<String> should return receiver:\n{out}"
    );
    assert!(
        out.contains("{ let __v = do_work().await; let v = __v; (v + 1.0_f64) }"),
        "then on async fn should await and bind param:\n{out}"
    );
    assert!(
        out.contains("stub.finally(cb.clone());"),
        "JsPromiseStub.finally must stay intact:\n{out}"
    );
}

// ---------------------------------------------------------------------------
// 10. Wave 9b: local shadowing in infer_expr_type, double await, unknown new,
//     js_object_entries, .catch JsonValue preservation, async/Callback JSON coercion
// ---------------------------------------------------------------------------

#[test]
fn wave9b_local_bool_closure_shadows_cross_module_option_helper() {
    let other_mod = ModuleIR {
        source_path: "src/lib/opt.ts".to_string(),
        mod_path: vec!["lib".to_string(), "opt".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["wanted".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "wanted".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Option(Box::new(TypeIR::String))),
            body: vec![StmtIR::Return(Some(ExprIR::NullLit))],
            takes_cx: false,
            is_async: false,
        }],
        contexts: vec![],
        components: vec![],
    };
    let caller_mod = ModuleIR {
        source_path: "src/features/w9_t.ts".to_string(),
        mod_path: vec!["features".to_string(), "w9_t".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "checkShadow".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Bool),
            body: vec![
                let_stmt(
                    "wanted",
                    None,
                    ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Expr(Box::new(ExprIR::BoolLit(true))),
                        is_async: false,
                    },
                ),
                let_stmt(
                    "isNull",
                    None,
                    ExprIR::Binary {
                        op: BinaryOp::Eq,
                        left: Box::new(call(id("wanted"), vec![])),
                        right: Box::new(ExprIR::NullLit),
                    },
                ),
                let_stmt(
                    "notNull",
                    None,
                    ExprIR::Binary {
                        op: BinaryOp::Ne,
                        left: Box::new(call(id("wanted"), vec![])),
                        right: Box::new(ExprIR::NullLit),
                    },
                ),
                StmtIR::Return(Some(ExprIR::Binary {
                    op: BinaryOp::Or,
                    left: Box::new(id("isNull")),
                    right: Box::new(id("notNull")),
                })),
            ],
            takes_cx: false,
            is_async: false,
        }],
        contexts: vec![],
        components: vec![],
    };

    let out = generate_modules(vec![other_mod, caller_mod], "w9_t");
    assert!(
        !out.contains(".is_none()") && !out.contains(".is_some()"),
        "local bool closure `wanted` must not inherit cross-module Option return type:\n{out}"
    );
}

#[test]
fn wave9b_async_iife_and_lowered_promise_methods_avoid_double_and_sync_await() {
    let out = single_module(
        vec![
            HelperFnIR {
                name: "doWork".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(num(7.0)))],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "chains".to_string(),
                params: vec![ParamIR {
                    name: "watch".to_string(),
                    ty: Some(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::Void),
                    }),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Void),
                body: vec![
                    StmtIR::Expr(ExprIR::Await(Box::new(mc(
                        call(
                            ExprIR::ArrowFn {
                                params: vec![],
                                body: ArrowBody::Block(vec![StmtIR::Return(Some(call(
                                    id("doWork"),
                                    vec![],
                                )))]),
                                is_async: true,
                            },
                            vec![],
                        ),
                        "finally",
                        vec![id("watch")],
                    )))),
                    StmtIR::Expr(ExprIR::Await(Box::new(mc(
                        call(id("doWork"), vec![]),
                        "catch",
                        vec![id("watch")],
                    )))),
                    StmtIR::Expr(ExprIR::Await(Box::new(mc(
                        call(id("doWork"), vec![]),
                        "then",
                        vec![ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "v".to_string(),
                                ty: None,
                                default_value: None,
                            }],
                            body: ArrowBody::Expr(Box::new(id("v"))),
                            is_async: false,
                        }],
                    )))),
                ],
                takes_cx: false,
                is_async: true,
            },
        ],
        vec![],
        vec![],
    );

    assert!(
        !out.contains(".await.await"),
        "async IIFE chained with .finally must not emit .await.await:\n{out}"
    );
    assert!(
        !out.contains("}.await"),
        "synchronous lowered .finally/.catch/.then block must not be awaited:\n{out}"
    );
    assert!(
        out.contains("watch.call(()); __res }"),
        "expected lowered finally block:\n{out}"
    );
}

#[test]
fn wave9b_unknown_new_catch_json_and_js_object_entries_inference() {
    let out = single_module(
        vec![HelperFnIR {
            name: "inferences".to_string(),
            params: vec![
                ParamIR {
                    name: "resp".to_string(),
                    ty: Some(TypeIR::Named("FetchResponse".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "obj".to_string(),
                    ty: Some(TypeIR::JsonValue),
                    default_value: None,
                },
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                let_stmt(
                    "ch",
                    None,
                    ExprIR::New {
                        callee: Box::new(id("BroadcastChannel")),
                        args: vec![s("sync")],
                    },
                ),
                StmtIR::Expr(mem(id("ch"), "onmessage")),
                let_stmt(
                    "body",
                    None,
                    mc(
                        mc(id("resp"), "json", vec![]),
                        "catch",
                        vec![ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Expr(Box::new(ExprIR::NullLit)),
                            is_async: false,
                        }],
                    ),
                ),
                StmtIR::Expr(mem(id("body"), "detail")),
                StmtIR::ForOf {
                    binding: "entry".to_string(),
                    iterable: call(id("js_object_entries"), vec![id("obj")]),
                    body: vec![StmtIR::Expr(ExprIR::Index {
                        object: Box::new(id("entry")),
                        index: Box::new(num(0.0)),
                    })],
                },
            ],
            takes_cx: false,
            is_async: true,
        }],
        vec![],
        vec![],
    );

    assert!(
        out.contains("ch[\"onmessage\"]"),
        "unknown constructor BroadcastChannel should infer JsonValue:\n{out}"
    );
    assert!(
        out.contains("body[\"detail\"]"),
        "response.json().catch(...) should preserve JsonValue:\n{out}"
    );
    assert!(
        !out.contains("entry.0"),
        "js_object_entries should infer Array(JsonValue), not tuple:\n{out}"
    );
    assert!(
        out.contains("js_index_value(&entry, &0.0_f64)"),
        "indexing js_object_entries element should use JSON index:\n{out}"
    );
}

#[test]
fn wave9b_json_coercion_and_promise_all_settled_handle_futures_and_callbacks() {
    let out = single_module(
        vec![
            HelperFnIR {
                name: "fetchForecast".to_string(),
                params: vec![],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(s("sunny")))],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "asyncPack".to_string(),
                params: vec![ParamIR {
                    name: "cb".to_string(),
                    ty: Some(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::Void),
                    }),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Void),
                body: vec![
                    let_stmt(
                        "payload",
                        Some(TypeIR::JsonValue),
                        ExprIR::ObjectLit {
                            type_hint: None,
                            spread: None,
                            extra_spreads: vec![],
                            fields: vec![
                                ObjectFieldIR {
                                    key: "forecast".to_string(),
                                    value: call(id("fetchForecast"), vec![]),
                                },
                                ObjectFieldIR {
                                    key: "handler".to_string(),
                                    value: id("cb"),
                                },
                            ],
                            computed_fields: vec![],
                        },
                    ),
                    let_stmt(
                        "settled",
                        None,
                        ExprIR::Await(Box::new(mc(
                            id("Promise"),
                            "allSettled",
                            vec![ExprIR::ArrayLit(vec![
                                SpreadItem::Item(call(id("fetchForecast"), vec![])),
                                SpreadItem::Item(id("cb")),
                            ])],
                        ))),
                    ),
                    let_stmt(
                        "allRes",
                        None,
                        ExprIR::Await(Box::new(mc(
                            id("Promise"),
                            "all",
                            vec![ExprIR::ArrayLit(vec![
                                SpreadItem::Item(call(id("fetchForecast"), vec![])),
                                SpreadItem::Item(call(id("fetchForecast"), vec![])),
                            ])],
                        ))),
                    ),
                    let_stmt(
                        "raceRes",
                        None,
                        ExprIR::Await(Box::new(mc(
                            id("Promise"),
                            "race",
                            vec![ExprIR::ArrayLit(vec![
                                SpreadItem::Item(call(id("fetchForecast"), vec![])),
                                SpreadItem::Item(call(id("fetchForecast"), vec![])),
                            ])],
                        ))),
                    ),
                    StmtIR::Expr(id("payload")),
                    StmtIR::Expr(id("settled")),
                    StmtIR::Expr(id("allRes")),
                    StmtIR::Expr(id("raceRes")),
                ],
                takes_cx: false,
                is_async: true,
            },
            HelperFnIR {
                name: "syncPack".to_string(),
                params: vec![ParamIR {
                    name: "cb".to_string(),
                    ty: Some(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::Void),
                    }),
                    default_value: None,
                }],
                return_type: Some(TypeIR::JsonValue),
                body: vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                    type_hint: None,
                    spread: None,
                    extra_spreads: vec![],
                    fields: vec![
                        ObjectFieldIR {
                            key: "forecast".to_string(),
                            value: call(id("fetchForecast"), vec![]),
                        },
                        ObjectFieldIR {
                            key: "handler".to_string(),
                            value: id("cb"),
                        },
                    ],
                    computed_fields: vec![],
                }))],
                takes_cx: false,
                is_async: false,
            },
        ],
        vec![],
        vec![],
    );

    assert!(
        !out.contains("serde_json::to_value(fetch_forecast())")
            && !out.contains("serde_json::to_value(cb"),
        "must never pass un-awaited future or Callback to serde_json::to_value:\n{out}"
    );
    assert!(
        out.contains(
            "__map.insert(\"forecast\".to_string(), serde_json::to_value(fetch_forecast().await).unwrap_or(serde_json::Value::Null));"
        ),
        "async object field should await future before serde_json::to_value:\n{out}"
    );
    assert!(
        out.contains("__map.insert(\"handler\".to_string(), serde_json::Value::Null);"),
        "Callback object field should coerce to Value::Null:\n{out}"
    );
    assert!(
        out.contains(
            "js_promise_all_settled(vec![serde_json::to_value(fetch_forecast().await).unwrap_or(serde_json::Value::Null), serde_json::Value::Null]).await"
        ),
        "Promise.allSettled should await async item and coerce Callback to Null:\n{out}"
    );
    assert!(
        out.contains("js_promise_all(vec![fetch_forecast().await, fetch_forecast().await]).await"),
        "Promise.all should await homogeneous async items:\n{out}"
    );
    assert!(
        out.contains("js_promise_race(vec![fetch_forecast().await, fetch_forecast().await]).await"),
        "Promise.race should await homogeneous async items:\n{out}"
    );
    let sync_section = out
        .split("fn sync_pack")
        .nth(1)
        .expect("sync_pack should be emitted");
    assert!(
        sync_section.contains("__map.insert(\"forecast\".to_string(), serde_json::Value::Null);")
            && sync_section
                .contains("__map.insert(\"handler\".to_string(), serde_json::Value::Null);"),
        "sync context must coerce un-awaited future and Callback to Value::Null:\n{sync_section}"
    );
}
