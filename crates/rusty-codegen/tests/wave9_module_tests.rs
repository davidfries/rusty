//! Wave 9 slice 3 regression tests:
//! 1. Cross-module `type_aliases` must not poison real structs, enums, or classes
//!    (fixes E0608 like `current["cancelled"]` on `pub struct Job`).
//! 2. `idb-keyval` external imports (`get`, `set`, `del`, `keys`, `clear`) map to
//!    `rusty_runtime::storage::idb_*` as async helpers with no double prefix.
//! 3. Zero-arg event handlers that still reference their event parameter bind
//!    `let e = DomEvent::default();` inside `move |_: ()|`, while handlers whose
//!    event param is unused after lowering (e.g. `e.preventDefault()`) do not.

use rusty_codegen::{CodegenOptions, GeneratedProject, generate_project};
use rusty_ir::*;
use rusty_style::{CssStylesheet, NativeStyle};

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
        name: "wave9-test".to_string(),
        title: "Wave 9".to_string(),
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

fn helper(name: &str, params: Vec<ParamIR>, body: Vec<StmtIR>, is_async: bool) -> HelperFnIR {
    HelperFnIR {
        name: name.to_string(),
        params,
        return_type: Some(TypeIR::JsonValue),
        body,
        takes_cx: false,
        is_async,
    }
}

fn div_with_event(event: EventKind, handler_name: &str) -> ViewNodeIR {
    ViewNodeIR::Element(ElementNode {
        tag: "div".to_string(),
        style: NativeStyle::default(),
        static_class: None,
        dynamic_class: None,
        dynamic_style: vec![],
        id_attr: None,
        key: None,
        attrs: vec![],
        events: vec![EventBinding {
            event,
            handler: ExprIR::Ident(handler_name.to_string()),
        }],
        children: vec![],
    })
}

fn empty_component(name: &str, handlers: Vec<HandlerIR>, body: ViewNodeIR) -> ComponentIR {
    ComponentIR {
        name: name.to_string(),
        source_file: "src/components/panel.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        handlers,
        body_order: vec![],
        native_directives: vec![],
        body,
    }
}

#[test]
fn ambiguous_type_alias_does_not_poison_real_struct() {
    let mod_a = ModuleIR {
        source_path: "src/a.ts".to_string(),
        mod_path: vec!["a".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Job".to_string()],
        types: vec![TypeDef::Alias {
            name: "Job".to_string(),
            target: TypeIR::Any,
            exported: true,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let mod_b = ModuleIR {
        source_path: "src/b.ts".to_string(),
        mod_path: vec!["b".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Job".to_string(), "check".to_string()],
        types: vec![TypeDef::Struct {
            name: "Job".to_string(),
            fields: vec![FieldDef {
                name: "cancelled".to_string(),
                rust_name: "cancelled".to_string(),
                ty: TypeIR::Bool,
                optional: false,
            }],
            exported: true,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "check",
            vec![ParamIR {
                name: "current".to_string(),
                ty: Some(TypeIR::Named("Job".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::Member {
                object: Box::new(ExprIR::Ident("current".to_string())),
                property: "cancelled".to_string(),
            }))],
            false,
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![mod_a, mod_b]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let b_rs = find_file(&proj, "src/modules/b.rs");

    assert!(
        b_rs.contains("current.cancelled"),
        "expected field access `current.cancelled` on struct Job:\n{b_rs}"
    );
    assert!(
        !b_rs.contains("current[\"cancelled\"]"),
        "struct Job must not be poisoned into JsonValue indexing:\n{b_rs}"
    );
}

#[test]
fn local_unexported_struct_and_explicit_import_override_alias() {
    // Module A exports `type Job = any` (unambiguous across the app).
    let mod_a = ModuleIR {
        source_path: "src/features/a.ts".to_string(),
        mod_path: vec!["features".to_string(), "a".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Job".to_string()],
        types: vec![TypeDef::Alias {
            name: "Job".to_string(),
            target: TypeIR::Any,
            exported: true,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    // Module B defines an unexported `interface Job { cancelled: boolean }`.
    let mod_b = ModuleIR {
        source_path: "src/other/b.ts".to_string(),
        mod_path: vec!["other".to_string(), "b".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["checkLocal".to_string()],
        types: vec![TypeDef::Struct {
            name: "Job".to_string(),
            fields: vec![FieldDef {
                name: "cancelled".to_string(),
                rust_name: "cancelled".to_string(),
                ty: TypeIR::Bool,
                optional: false,
            }],
            exported: false,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "checkLocal",
            vec![ParamIR {
                name: "current".to_string(),
                ty: Some(TypeIR::Named("Job".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::Member {
                object: Box::new(ExprIR::Ident("current".to_string())),
                property: "cancelled".to_string(),
            }))],
            false,
        )],
        contexts: vec![],
        components: vec![],
    };

    // Module C defines exported `interface Frame { width: number }` while A's sibling D
    // defines exported `type Frame = any`. Module E sits next to D (so P1.5 picks D!)
    // yet explicitly imports `Frame` from C — P2 must clear D's alias.
    let mod_d = ModuleIR {
        source_path: "src/features/d.ts".to_string(),
        mod_path: vec!["features".to_string(), "d".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Frame".to_string()],
        types: vec![TypeDef::Alias {
            name: "Frame".to_string(),
            target: TypeIR::Any,
            exported: true,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let mod_c = ModuleIR {
        source_path: "src/core/c.ts".to_string(),
        mod_path: vec!["core".to_string(), "c".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Frame".to_string()],
        types: vec![TypeDef::Struct {
            name: "Frame".to_string(),
            fields: vec![FieldDef {
                name: "width".to_string(),
                rust_name: "width".to_string(),
                ty: TypeIR::Number,
                optional: false,
            }],
            exported: true,
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let mod_e = ModuleIR {
        source_path: "src/features/e.ts".to_string(),
        mod_path: vec!["features".to_string(), "e".to_string()],
        imports: vec![ModuleImportIR {
            source: "../core/c".to_string(),
            resolved_module: Some("src/core/c.ts".to_string()),
            specifiers: vec![ImportSpecIR {
                imported: "Frame".to_string(),
                local: "Frame".to_string(),
                is_type: true,
            }],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["frameWidth".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "frameWidth",
            vec![ParamIR {
                name: "frame".to_string(),
                ty: Some(TypeIR::Named("Frame".to_string())),
                default_value: None,
            }],
            vec![StmtIR::Return(Some(ExprIR::Member {
                object: Box::new(ExprIR::Ident("frame".to_string())),
                property: "width".to_string(),
            }))],
            false,
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![mod_a, mod_b, mod_c, mod_d, mod_e]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");

    let b_rs = find_file(&proj, "src/modules/other/b.rs");
    assert!(
        b_rs.contains("current.cancelled") && !b_rs.contains("current[\"cancelled\"]"),
        "local unexported struct Job must clear P1 alias:\n{b_rs}"
    );

    let e_rs = find_file(&proj, "src/modules/features/e.rs");
    assert!(
        e_rs.contains("frame.width") && !e_rs.contains("frame[\"width\"]"),
        "explicit import of struct Frame must clear proximate P1.5 alias:\n{e_rs}"
    );
}

#[test]
fn idb_keyval_imports_map_to_runtime_storage_async_helpers() {
    let store_mod = ModuleIR {
        source_path: "src/cache.ts".to_string(),
        mod_path: vec!["cache".to_string()],
        imports: vec![ModuleImportIR {
            source: "idb-keyval".to_string(),
            resolved_module: None,
            specifiers: vec![
                ImportSpecIR {
                    imported: "get".to_string(),
                    local: "get".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "set".to_string(),
                    local: "set".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "del".to_string(),
                    local: "del".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "keys".to_string(),
                    local: "idbKeys".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "clear".to_string(),
                    local: "clear".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "UseStore".to_string(),
                    local: "UseStore".to_string(),
                    is_type: true,
                },
            ],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["roundtrip".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper(
            "roundtrip",
            vec![ParamIR {
                name: "k".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            }],
            vec![
                StmtIR::Expr(ExprIR::Await(Box::new(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("set".to_string())),
                    args: vec![
                        ExprIR::Ident("k".to_string()),
                        ExprIR::StringLit("v".to_string()),
                    ],
                }))),
                StmtIR::Let {
                    name: "val".to_string(),
                    ty: None,
                    init: ExprIR::Await(Box::new(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("get".to_string())),
                        args: vec![ExprIR::Ident("k".to_string())],
                    })),
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::Await(Box::new(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("del".to_string())),
                    args: vec![ExprIR::Ident("k".to_string())],
                }))),
                StmtIR::Expr(ExprIR::Await(Box::new(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("idbKeys".to_string())),
                    args: vec![],
                }))),
                StmtIR::Expr(ExprIR::Await(Box::new(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("clear".to_string())),
                    args: vec![],
                }))),
                StmtIR::Return(Some(ExprIR::Ident("val".to_string()))),
            ],
            true,
        )],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![store_mod]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let cache_rs = find_file(&proj, "src/modules/cache.rs");

    for expected in [
        "rusty_runtime::storage::idb_set(",
        "rusty_runtime::storage::idb_get(",
        "rusty_runtime::storage::idb_del(",
        "rusty_runtime::storage::idb_keys()",
        "rusty_runtime::storage::idb_clear()",
        ".await",
    ] {
        assert!(
            cache_rs.contains(expected),
            "expected `{expected}` in generated cache.rs:\n{cache_rs}"
        );
    }
    assert!(
        !cache_rs.contains("crate::helpers::rusty_runtime"),
        "must not double-prefix idb-keyval paths:\n{cache_rs}"
    );
}

#[test]
fn idb_keyval_does_not_override_local_value_name() {
    let store_mod = ModuleIR {
        source_path: "src/local_get.ts".to_string(),
        mod_path: vec!["local_get".to_string()],
        imports: vec![ModuleImportIR {
            source: "idb-keyval".to_string(),
            resolved_module: None,
            specifiers: vec![ImportSpecIR {
                imported: "get".to_string(),
                local: "get".to_string(),
                is_type: false,
            }],
        }],
        re_exports: vec![],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            helper(
                "get",
                vec![],
                vec![StmtIR::Return(Some(ExprIR::NullLit))],
                false,
            ),
            helper(
                "useLocal",
                vec![],
                vec![StmtIR::Return(Some(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("get".to_string())),
                    args: vec![],
                }))],
                false,
            ),
        ],
        contexts: vec![],
        components: vec![],
    };

    let app = base_app(vec![store_mod]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let rs = find_file(&proj, "src/modules/local_get.rs");

    assert!(
        !rs.contains("rusty_runtime::storage::idb_get"),
        "local helper named `get` must not be overridden by idb-keyval:\n{rs}"
    );
}

#[test]
fn zero_arg_event_handler_binds_used_event_param_only() {
    let read_handler = HandlerIR {
        name: "read".to_string(),
        params: vec![ParamIR {
            name: "e".to_string(),
            ty: Some(TypeIR::Named("PointerEvent".to_string())),
            default_value: None,
        }],
        return_type: Some(TypeIR::Void),
        body: vec![
            StmtIR::Let {
                name: "r".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("e".to_string())),
                        property: "currentTarget".to_string(),
                    }),
                    method: "getBoundingClientRect".to_string(),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "x".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("e".to_string())),
                    property: "clientX".to_string(),
                },
                mutable: false,
            },
        ],
        is_async: false,
    };

    let submit_handler = HandlerIR {
        name: "handleSubmit".to_string(),
        params: vec![ParamIR {
            name: "e".to_string(),
            ty: Some(TypeIR::Named("FormEvent".to_string())),
            default_value: None,
        }],
        return_type: Some(TypeIR::Void),
        body: vec![StmtIR::PreventDefault],
        is_async: false,
    };

    let async_handler = HandlerIR {
        name: "asyncRead".to_string(),
        params: vec![ParamIR {
            name: "ev".to_string(),
            ty: Some(TypeIR::Named("MouseEvent".to_string())),
            default_value: None,
        }],
        return_type: Some(TypeIR::Void),
        body: vec![StmtIR::Let {
            name: "y".to_string(),
            ty: None,
            init: ExprIR::Member {
                object: Box::new(ExprIR::Ident("ev".to_string())),
                property: "clientY".to_string(),
            },
            mutable: false,
        }],
        is_async: true,
    };

    let shadowed_handler = HandlerIR {
        name: "shadowed".to_string(),
        params: vec![ParamIR {
            name: "e".to_string(),
            ty: Some(TypeIR::Named("PointerEvent".to_string())),
            default_value: None,
        }],
        return_type: Some(TypeIR::Void),
        body: vec![
            StmtIR::Let {
                name: "e".to_string(),
                ty: None,
                init: ExprIR::NumberLit(1.0),
                mutable: false,
            },
            StmtIR::Let {
                name: "z".to_string(),
                ty: None,
                init: ExprIR::Ident("e".to_string()),
                mutable: false,
            },
        ],
        is_async: false,
    };

    let comp = empty_component(
        "Panel",
        vec![read_handler, submit_handler, async_handler, shadowed_handler],
        ViewNodeIR::Fragment(vec![
            div_with_event(EventKind::PointerDown, "read"),
            div_with_event(EventKind::Submit, "handleSubmit"),
            div_with_event(EventKind::Click, "asyncRead"),
            div_with_event(EventKind::PointerUp, "shadowed"),
        ]),
    );

    let panel_mod = ModuleIR {
        source_path: "src/components/panel.tsx".to_string(),
        mod_path: vec!["components".to_string(), "panel".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["Panel".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![comp],
    };

    let app = base_app(vec![panel_mod]);
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let rs = find_file(&proj, "src/modules/components/panel.rs");

    // `read` uses `e` -> keeps Callback<()> signature, binds DomEvent, accesses fields directly.
    assert!(
        rs.contains("let read: Callback<()> = Callback::new({"),
        "read should stay Callback<()>\n{rs}"
    );
    assert!(
        rs.contains("let e = DomEvent::default();\n                let r = e.current_target.get_bounding_client_rect();"),
        "read should bind `let e = DomEvent::default();` before using `e.current_target`:\n{rs}"
    );
    assert!(
        rs.contains("let x = e.client_x;"),
        "read should resolve `e.clientX` to `e.client_x` via DomEvent typing:\n{rs}"
    );

    // `handleSubmit` only has `StmtIR::PreventDefault` -> must NOT bind unused `let e`.
    let submit_start = rs.find("let handle_submit:").expect("handle_submit");
    let submit_end = rs.find("let async_read:").expect("async_read");
    let submit_slice = &rs[submit_start..submit_end];
    assert!(
        !submit_slice.contains("DomEvent::default()"),
        "handle_submit must not bind unused event param:\n{submit_slice}"
    );

    // `asyncRead` uses `ev` -> binds inside `spawn_async(async move { ... })`.
    let async_start = submit_end;
    let async_end = rs.find("let shadowed:").expect("shadowed");
    let async_slice = &rs[async_start..async_end];
    assert!(
        async_slice.contains("spawn_async(async move {\n                    let ev = DomEvent::default();\n                    let y = ev.client_y;"),
        "async_read should bind `ev` inside spawn_async:\n{async_slice}"
    );

    // `shadowed` shadows `e` before reading it -> must NOT bind unused `DomEvent::default()`.
    let shadowed_slice = &rs[async_end..];
    assert!(
        !shadowed_slice.contains("DomEvent::default()"),
        "shadowed handler must not emit unused DomEvent binding:\n{shadowed_slice}"
    );
}
