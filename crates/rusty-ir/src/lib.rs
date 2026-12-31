pub mod component;
pub mod diagnostics;
pub mod expr;
pub mod gpu;
pub mod types_ir;

pub use component::*;
pub use diagnostics::*;
pub use expr::*;
pub use gpu::*;
pub use types_ir::*;

use rusty_style::CssStylesheet;
use serde::{Deserialize, Serialize};

/// Static asset imported from source (images, fonts, etc.) to be copied into the output project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetIR {
    pub import_path: String,
    pub relative_dest: String,
    pub source_path: String,
}

/// Single specifier inside a [`ModuleImportIR`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSpecIR {
    pub imported: String,
    pub local: String,
    #[serde(default)]
    pub is_type: bool,
}

/// Import declaration recorded in a [`ModuleIR`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleImportIR {
    pub source: String,
    pub resolved_module: Option<String>,
    pub specifiers: Vec<ImportSpecIR>,
}

/// Re-export declaration recorded in a [`ModuleIR`].
/// An empty `specifiers` list represents `export * from "..."`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleReExportIR {
    pub source: String,
    pub resolved_module: Option<String>,
    pub specifiers: Vec<(String, String)>,
}

/// Per-file module graph IR preserving module-private declarations without cross-file collisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleIR {
    pub source_path: String,
    pub mod_path: Vec<String>,
    #[serde(default)]
    pub imports: Vec<ModuleImportIR>,
    #[serde(default)]
    pub re_exports: Vec<ModuleReExportIR>,
    #[serde(default)]
    pub default_export: Option<String>,
    #[serde(default)]
    pub named_exports: Vec<String>,
    #[serde(default)]
    pub types: Vec<TypeDef>,
    #[serde(default)]
    pub classes: Vec<ClassDefIR>,
    #[serde(default)]
    pub constants: Vec<LocalBindingIR>,
    #[serde(default)]
    pub helpers: Vec<HelperFnIR>,
    #[serde(default)]
    pub contexts: Vec<ContextDefIR>,
    #[serde(default)]
    pub components: Vec<ComponentIR>,
}

/// Complete typed IR for a React/TypeScript application ready for Rust codegen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppIR {
    pub name: String,
    pub title: String,
    pub entry_file: String,
    pub root_component: String,
    pub source_files: Vec<String>,
    pub types: Vec<TypeDef>,
    #[serde(default)]
    pub classes: Vec<ClassDefIR>,
    pub constants: Vec<LocalBindingIR>,
    #[serde(default)]
    pub helpers: Vec<HelperFnIR>,
    #[serde(default)]
    pub contexts: Vec<ContextDefIR>,
    #[serde(default)]
    pub shaders: Vec<ShaderAssetIR>,
    #[serde(default)]
    pub assets: Vec<AssetIR>,
    pub components: Vec<ComponentIR>,
    pub routes: Vec<RouteIR>,
    #[serde(default)]
    pub modules: Vec<ModuleIR>,
    pub stylesheet: CssStylesheet,
    pub diagnostics: Vec<Diagnostic>,
}

impl AppIR {
    /// Total number of hook invocations across all components.
    pub fn count_hooks(&self) -> usize {
        self.components.iter().map(|c| c.hooks.len()).sum()
    }

    /// Total number of escape hatches (`ViewNodeIR::EscapeHatch` + `@rusty-native` directives).
    pub fn count_escape_hatches(&self) -> usize {
        self.components
            .iter()
            .map(|c| c.body.count_escape_hatches() + c.native_directives.len())
            .sum()
    }

    /// Return `true` if any diagnostic has [`Severity::Error`].
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    /// Build a [`PortabilityReport`] summarizing this application.
    pub fn portability_report(&self) -> PortabilityReport {
        PortabilityReport::from_app(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_style::{Color, Display as StyleDisplay, NativeStyle};

    fn sample_app() -> AppIR {
        let mut stylesheet = CssStylesheet::default();
        stylesheet.classes.insert(
            "btn".to_string(),
            NativeStyle {
                display: Some(StyleDisplay::Flex),
                background_color: Some(Color::rgb(37, 99, 235)),
                ..NativeStyle::default()
            },
        );

        let todo_type = TypeDef::Struct {
            name: "Todo".to_string(),
            exported: true,
            fields: vec![
                FieldDef {
                    name: "id".to_string(),
                    rust_name: "id".to_string(),
                    ty: TypeIR::Number,
                    optional: false,
                },
                FieldDef {
                    name: "type".to_string(),
                    rust_name: sanitize_rust_ident("type"),
                    ty: TypeIR::String,
                    optional: false,
                },
                FieldDef {
                    name: "done".to_string(),
                    rust_name: "done".to_string(),
                    ty: TypeIR::Bool,
                    optional: true,
                },
            ],
        };

        let status_enum = TypeDef::Enum {
            name: "Status".to_string(),
            variants: vec!["Idle".to_string(), "Loading".to_string()],
            exported: true,
        };

        let alias = TypeDef::Alias {
            name: "TodoMap".to_string(),
            target: TypeIR::Map(
                Box::new(TypeIR::String),
                Box::new(TypeIR::Option(Box::new(TypeIR::Named("Todo".to_string())))),
            ),
            exported: false,
        };

        let app_component = ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![PropDef {
                name: "initialTitle".to_string(),
                rust_name: to_snake_case("initialTitle"),
                ty: TypeIR::String,
                optional: true,
                default_value: Some(ExprIR::StringLit("Tasks".to_string())),
            }],
            has_children: false,
            hooks: vec![
                HookIR::UseState {
                    state_var: "items".to_string(),
                    setter_var: "set_items".to_string(),
                    value_type: TypeIR::Array(Box::new(TypeIR::Named("Todo".to_string()))),
                    initial: ExprIR::ArrayLit(vec![]),
                },
                HookIR::UseEffect {
                    body: vec![
                        StmtIR::Let {
                            name: "res".to_string(),
                            ty: Some(TypeIR::JsonValue),
                            init: ExprIR::Await(Box::new(ExprIR::Fetch {
                                url: Box::new(ExprIR::Template(vec![
                                    TemplatePart::Literal("/api/todos?q=".to_string()),
                                    TemplatePart::Expr(ExprIR::Ident("query".to_string())),
                                ])),
                                method: Some("GET".to_string()),
                                headers: None,
                                body: None,
                            })),
                            mutable: false,
                        },
                        StmtIR::TryCatch {
                            try_body: vec![StmtIR::Expr(ExprIR::MethodCall {
                                receiver: Box::new(ExprIR::Ident("set_items".to_string())),
                                method: "call".to_string(),
                                args: vec![ExprIR::Ident("res".to_string())],
                            })],
                            catch_param: Some("err".to_string()),
                            catch_body: vec![StmtIR::NativeRust(
                                "tracing::error!(\"failed\");".to_string(),
                            )],
                            finally_body: vec![],
                        },
                    ],
                    deps: Some(vec![]),
                    is_async: true,
                },
            ],
            locals: vec![LocalBindingIR {
                name: "count".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("items".to_string())),
                    property: "length".to_string(),
                },
            }],
            handlers: vec![HandlerIR {
                name: "on_submit".to_string(),
                params: vec![ParamIR {
                    name: "e".to_string(),
                    ty: Some(TypeIR::Any),
                    default_value: None,
                }],
                return_type: None,
                body: vec![
                    StmtIR::PreventDefault,
                    StmtIR::If {
                        test: ExprIR::Binary {
                            op: BinaryOp::Gt,
                            left: Box::new(ExprIR::Ident("count".to_string())),
                            right: Box::new(ExprIR::NumberLit(0.0)),
                        },
                        consequent: vec![StmtIR::Assign {
                            target: ExprIR::Ident("count".to_string()),
                            op: AssignOp::AddAssign,
                            value: ExprIR::NumberLit(1.0),
                        }],
                        alternate: Some(vec![StmtIR::Return(None)]),
                    },
                ],
                is_async: false,
            }],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Router {
                children: vec![
                    ViewNodeIR::Link {
                        to: ExprIR::StringLit("/home".to_string()),
                        style: NativeStyle::default(),
                        dynamic_class: None,
                        dynamic_style: vec![],
                        children: vec![ViewNodeIR::Text("Home".to_string())],
                    },
                    ViewNodeIR::Routes {
                        routes: vec![RouteNode {
                            path: "/".to_string(),
                            element: Box::new(ViewNodeIR::Element(ElementNode {
                                tag: "form".to_string(),
                                style: NativeStyle::default(),
                                static_class: None,
                                dynamic_class: Some(ExprIR::Conditional {
                                    test: Box::new(ExprIR::Ident("active".to_string())),
                                    consequent: Box::new(ExprIR::StringLit("on".to_string())),
                                    alternate: Box::new(ExprIR::StringLit("off".to_string())),
                                }),
                                dynamic_style: vec![(
                                    "opacity".to_string(),
                                    ExprIR::NumberLit(1.0),
                                )],
                                id_attr: Some("main".to_string()),
                                key: Some(ExprIR::StringLit("root".to_string())),
                                attrs: vec![
                                    ("id".to_string(), AttrValue::Static("main".to_string())),
                                    ("disabled".to_string(), AttrValue::Bool(false)),
                                    (
                                        "title".to_string(),
                                        AttrValue::Dynamic(ExprIR::Ident("title".to_string())),
                                    ),
                                ],
                                events: vec![
                                    EventBinding {
                                        event: EventKind::Submit,
                                        handler: ExprIR::Ident("on_submit".to_string()),
                                    },
                                    EventBinding {
                                        event: EventKind::Change,
                                        handler: ExprIR::ArrowFn {
                                            params: vec![ParamIR {
                                                name: "e".to_string(),
                                                ty: None,
                                                default_value: None,
                                            }],
                                            body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                                callee: Box::new(ExprIR::Ident(
                                                    "set_text".to_string(),
                                                )),
                                                args: vec![ExprIR::EventTargetValue],
                                            })),
                                            is_async: false,
                                        },
                                    },
                                ],
                                children: vec![
                                    ViewNodeIR::List {
                                        iterable: ExprIR::Ident("items".to_string()),
                                        item_var: "item".to_string(),
                                        index_var: Some("idx".to_string()),
                                        key_expr: Some(ExprIR::Member {
                                            object: Box::new(ExprIR::Ident("item".to_string())),
                                            property: "id".to_string(),
                                        }),
                                        item_stmts: vec![],
                                        item_view: Box::new(ViewNodeIR::ComponentCall {
                                            name: "TodoRow".to_string(),
                                            props: vec![(
                                                "todo".to_string(),
                                                ExprIR::ObjectLit {
                                                    type_hint: Some("Todo".to_string()),
                                                    spread: Some(Box::new(ExprIR::Ident(
                                                        "item".to_string(),
                                                    ))),
                                                    extra_spreads: vec![],
                                                    fields: vec![ObjectFieldIR {
                                                        key: "done".to_string(),
                                                        value: ExprIR::Unary {
                                                            op: UnaryOp::Not,
                                                            operand: Box::new(ExprIR::BoolLit(
                                                                false,
                                                            )),
                                                        },
                                                    }],
                                                    computed_fields: vec![],
                                                },
                                            )],
                                            children: vec![ViewNodeIR::ExprText(ExprIR::Ident(
                                                "idx".to_string(),
                                            ))],
                                            key: None,
                                        }),
                                    },
                                    ViewNodeIR::Conditional {
                                        test: ExprIR::Ident("show_chart".to_string()),
                                        consequent: Box::new(ViewNodeIR::EscapeHatch {
                                            label: "Chart".to_string(),
                                            rust_code: None,
                                            fallback_note: "Unsupported canvas library".to_string(),
                                        }),
                                        alternate: Some(Box::new(ViewNodeIR::Empty)),
                                    },
                                    ViewNodeIR::Fragment(vec![ViewNodeIR::EscapeHatch {
                                        label: "Map".to_string(),
                                        rust_code: Some("render_map()".to_string()),
                                        fallback_note: "Native map widget".to_string(),
                                    }]),
                                ],
                            })),
                            children: vec![],
                            index: false,
                        }],
                    },
                ],
            },
        };

        let header_component = ComponentIR {
            name: "Header".to_string(),
            source_file: "src/Header.tsx".to_string(),
            exported: true,
            is_default_export: false,
            props: vec![],
            has_children: false,
            hooks: vec![HookIR::UseNavigate {
                var_name: "navigate".to_string(),
            }],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::EscapeHatch {
                label: "HeaderWidget".to_string(),
                rust_code: None,
                fallback_note: "Manual override".to_string(),
            },
        };

        AppIR {
            name: "todo-app".to_string(),
            title: "Todo App".to_string(),
            entry_file: "src/main.tsx".to_string(),
            root_component: "App".to_string(),
            source_files: vec![
                "src/main.tsx".to_string(),
                "src/App.tsx".to_string(),
                "src/Header.tsx".to_string(),
            ],
            types: vec![todo_type, status_enum, alias],
            classes: vec![],
            constants: vec![],
            helpers: vec![],
            contexts: vec![],
            shaders: vec![],
            assets: vec![],
            components: vec![app_component, header_component],
            routes: vec![RouteIR {
                path: "/".to_string(),
                component: "App".to_string(),
            }],
            modules: vec![],
            stylesheet,
            diagnostics: vec![
                Diagnostic::warning("W001", "Dynamic style fallback")
                    .with_span(SourceSpan {
                        file: "src/App.tsx".to_string(),
                        line: 42,
                        column: 9,
                        length: 14,
                    })
                    .with_snippet("style={{ opacity: value }}")
                    .with_suggestion("Use a CSS class instead"),
                Diagnostic::info("I001", "Inferred root route"),
            ],
        }
    }

    #[test]
    fn app_ir_serde_roundtrip() {
        let app = sample_app();
        let json = serde_json::to_string_pretty(&app).expect("serialize AppIR");
        let decoded: AppIR = serde_json::from_str(&json).expect("deserialize AppIR");
        assert_eq!(app, decoded);
    }

    #[test]
    fn wave2_ir_variants_serde_roundtrip() {
        let mut app = sample_app();
        app.helpers.push(HelperFnIR {
            name: "formatPrice".to_string(),
            params: vec![ParamIR {
                name: "n".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            }],
            return_type: Some(TypeIR::String),
            body: vec![
                StmtIR::While {
                    test: ExprIR::BoolLit(false),
                    body: vec![StmtIR::Break, StmtIR::Continue],
                },
                StmtIR::For {
                    init: Some(Box::new(StmtIR::Let {
                        name: "i".to_string(),
                        ty: Some(TypeIR::Number),
                        init: ExprIR::NumberLit(0.0),
                        mutable: true,
                    })),
                    test: Some(ExprIR::Binary {
                        op: BinaryOp::Lt,
                        left: Box::new(ExprIR::Ident("i".to_string())),
                        right: Box::new(ExprIR::NumberLit(3.0)),
                    }),
                    update: Some(Box::new(StmtIR::Assign {
                        target: ExprIR::Ident("i".to_string()),
                        op: AssignOp::NullishAssign,
                        value: ExprIR::NumberLit(1.0),
                    })),
                    body: vec![StmtIR::ForOf {
                        binding: "x".to_string(),
                        iterable: ExprIR::ArrayLit(vec![]),
                        body: vec![StmtIR::Switch {
                            discriminant: ExprIR::Ident("x".to_string()),
                            cases: vec![SwitchCaseIR {
                                test: Some(ExprIR::NumberLit(1.0)),
                                body: vec![StmtIR::Expr(ExprIR::Binary {
                                    op: BinaryOp::Pow,
                                    left: Box::new(ExprIR::Ident("i".to_string())),
                                    right: Box::new(ExprIR::NumberLit(2.0)),
                                })],
                            }],
                        }],
                    }],
                },
                StmtIR::Return(Some(ExprIR::Unary {
                    op: UnaryOp::BitNot,
                    operand: Box::new(ExprIR::EventKey),
                })),
            ],
            is_async: false,
            takes_cx: false,
        });
        app.contexts.push(ContextDefIR {
            name: "ThemeContext".to_string(),
            value_type: TypeIR::String,
            default_value: ExprIR::StringLit("dark".to_string()),
        });
        app.components[0].has_children = true;
        app.components[0].hooks.extend([
            HookIR::UseReducer {
                state_var: "state".to_string(),
                dispatch_var: "dispatch".to_string(),
                reducer: ExprIR::Ident("reducer".to_string()),
                initial: ExprIR::NumberLit(0.0),
                state_type: TypeIR::Number,
                action_type: TypeIR::String,
            },
            HookIR::UseContext {
                var_name: "theme".to_string(),
                context_name: "ThemeContext".to_string(),
                value_type: TypeIR::String,
            },
            HookIR::UseLayoutEffect {
                body: vec![StmtIR::Expr(ExprIR::StopPropagation)],
                deps: Some(vec![]),
                is_async: false,
            },
            HookIR::UseId {
                var_name: "id".to_string(),
            },
            HookIR::UseSearchParams {
                params_var: "searchParams".to_string(),
                setter_var: Some("setSearchParams".to_string()),
            },
        ]);
        app.components[0].body = ViewNodeIR::ContextProvider {
            context_name: "ThemeContext".to_string(),
            value: ExprIR::StringLit("light".to_string()),
            children: vec![
                ViewNodeIR::Outlet,
                ViewNodeIR::Navigate {
                    to: ExprIR::StringLit("/login".to_string()),
                    replace: true,
                },
                ViewNodeIR::NavLink {
                    to: ExprIR::StringLit("/home".to_string()),
                    style: NativeStyle::default(),
                    active_style: None,
                    dynamic_class: None,
                    dynamic_style: vec![("opacity".to_string(), ExprIR::NumberLit(1.0))],
                    children: vec![ViewNodeIR::EscapeHatch {
                        label: "Inner".to_string(),
                        rust_code: None,
                        fallback_note: "nested".to_string(),
                    }],
                },
                ViewNodeIR::Routes {
                    routes: vec![RouteNode {
                        path: "/".to_string(),
                        element: Box::new(ViewNodeIR::Outlet),
                        children: vec![RouteNode {
                            path: "sub".to_string(),
                            element: Box::new(ViewNodeIR::EscapeHatch {
                                label: "Nested".to_string(),
                                rust_code: None,
                                fallback_note: "nested route".to_string(),
                            }),
                            children: vec![],
                            index: true,
                        }],
                        index: false,
                    }],
                },
            ],
        };
        assert_eq!(app.components[0].body.count_escape_hatches(), 2);

        let json = serde_json::to_string_pretty(&app).expect("serialize wave2 AppIR");
        let decoded: AppIR = serde_json::from_str(&json).expect("deserialize wave2 AppIR");
        assert_eq!(app, decoded);
    }

    #[test]
    fn test_to_snake_case() {
        assert_eq!(to_snake_case("helloWorld"), "hello_world");
        assert_eq!(to_snake_case("HelloWorld"), "hello_world");
        assert_eq!(to_snake_case("HTTPServer"), "http_server");
        assert_eq!(to_snake_case("userID"), "user_id");
        assert_eq!(
            to_snake_case("getHTTPResponseCode"),
            "get_http_response_code"
        );
        assert_eq!(to_snake_case("foo-bar"), "foo_bar");
        assert_eq!(to_snake_case("foo  __  bar"), "foo_bar");
        assert_eq!(to_snake_case("already_snake"), "already_snake");
        assert_eq!(to_snake_case("item2Count"), "item2_count");
        assert_eq!(to_snake_case("_leading_trailing_"), "leading_trailing");
        assert_eq!(to_snake_case("A"), "a");
        assert_eq!(to_snake_case(""), "");
        assert_eq!(to_snake_case("---"), "");
    }

    #[test]
    fn test_to_pascal_case() {
        assert_eq!(to_pascal_case("hello_world"), "HelloWorld");
        assert_eq!(to_pascal_case("hello-world"), "HelloWorld");
        assert_eq!(to_pascal_case("helloWorld"), "HelloWorld");
        assert_eq!(to_pascal_case("hello world"), "HelloWorld");
        assert_eq!(to_pascal_case("HTTPServer"), "HttpServer");
        assert_eq!(to_pascal_case("TodoList"), "TodoList");
        assert_eq!(to_pascal_case("a"), "A");
        assert_eq!(to_pascal_case(""), "");
    }

    #[test]
    fn test_sanitize_rust_ident() {
        let keywords = [
            "type", "match", "in", "ref", "mod", "fn", "let", "loop", "move", "self", "Self",
            "super", "crate", "async", "await", "where", "impl", "trait", "struct", "enum", "use",
            "pub", "mut", "const", "static", "return", "if", "else", "for", "while", "break",
            "continue", "as", "dyn", "true", "false", "gen", "try",
        ];
        for kw in keywords {
            assert_eq!(sanitize_rust_ident(kw), format!("{kw}_"));
        }
        assert_eq!(sanitize_rust_ident("user_name"), "user_name");
        assert_eq!(sanitize_rust_ident("myVar"), "myVar");
        assert_eq!(sanitize_rust_ident("0item"), "_0item");
        assert_eq!(sanitize_rust_ident("foo-bar"), "foo_bar");
        assert_eq!(sanitize_rust_ident(""), "_");
    }

    #[test]
    fn portability_report_counts_and_score() {
        let app = sample_app();
        assert_eq!(app.count_hooks(), 3);
        assert_eq!(app.count_escape_hatches(), 3);
        assert!(!app.has_errors());

        let report = app.portability_report();
        assert_eq!(report.app_name, "todo-app");
        assert_eq!(report.total_files, 3);
        assert_eq!(report.total_components, 2);
        assert_eq!(report.total_routes, 1);
        assert_eq!(report.total_hooks, 3);
        assert_eq!(report.escape_hatches, 3);
        assert_eq!(report.error_count, 0);
        assert_eq!(report.warning_count, 1);
        assert_eq!(report.info_count, 1);
        assert_eq!(report.portability_score, 98.0);
    }

    #[test]
    fn portability_report_clamps_and_detects_errors() {
        let mut app = sample_app();
        app.diagnostics = vec![];
        assert_eq!(app.portability_report().portability_score, 100.0);

        app.diagnostics = (0..15)
            .map(|i| Diagnostic::error(format!("E{i:03}"), "Unsupported syntax"))
            .collect();
        assert!(app.has_errors());
        let report = app.portability_report();
        assert_eq!(report.error_count, 15);
        assert_eq!(report.portability_score, 0.0);
    }

    #[test]
    fn diagnostic_and_report_display_formatting() {
        let diag = Diagnostic::error("E042", "Cannot lower class component")
            .with_span(SourceSpan {
                file: "src/Legacy.tsx".to_string(),
                line: 10,
                column: 1,
                length: 25,
            })
            .with_snippet("class Legacy extends React.Component {}")
            .with_suggestion("Convert to a function component");

        let rendered = diag.to_string();
        assert!(rendered.contains("error[E042]: Cannot lower class component"));
        assert!(rendered.contains("--> src/Legacy.tsx:10:1"));
        assert!(rendered.contains("| class Legacy extends React.Component {}"));
        assert!(rendered.contains("= help: Convert to a function component"));

        let report_rendered = sample_app().portability_report().to_string();
        assert!(report_rendered.contains("Portability Report: todo-app (98.0%)"));
        assert!(
            report_rendered
                .contains("Files: 3 | Components: 2 | Routes: 1 | Hooks: 3 | Escape hatches: 3")
        );
        assert!(report_rendered.contains("Diagnostics: 0 error(s), 1 warning(s), 1 info"));
        assert!(report_rendered.contains("warning[W001]: Dynamic style fallback"));
        assert!(report_rendered.contains("info[I001]: Inferred root route"));
    }

    #[test]
    fn wave_b_ir_variants_serde_roundtrip() {
        let mut app = sample_app();
        app.assets.push(AssetIR {
            import_path: "./assets/logo.png".to_string(),
            relative_dest: "assets/logo.png".to_string(),
            source_path: "/tmp/project/src/assets/logo.png".to_string(),
        });
        app.helpers.push(HelperFnIR {
            name: "useCounter".to_string(),
            params: vec![ParamIR {
                name: "initial".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            }],
            return_type: Some(TypeIR::Number),
            body: vec![StmtIR::Return(Some(ExprIR::Ident("initial".to_string())))],
            is_async: false,
            takes_cx: true,
        });
        app.components[0].hooks.extend([
            HookIR::UseTransition {
                is_pending_var: "isPending".to_string(),
                start_var: "startTransition".to_string(),
            },
            HookIR::UseDeferredValue {
                var_name: "deferred".to_string(),
                value: ExprIR::Ident("query".to_string()),
                value_type: TypeIR::String,
            },
        ]);
        app.components[0].body = ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle::default(),
            static_class: Some("button_module__card".to_string()),
            dynamic_class: None,
            dynamic_style: vec![],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: vec![
                EventBinding {
                    event: EventKind::DoubleClick,
                    handler: ExprIR::Ident("onDbl".to_string()),
                },
                EventBinding {
                    event: EventKind::MouseDown,
                    handler: ExprIR::Ident("onDown".to_string()),
                },
                EventBinding {
                    event: EventKind::MouseUp,
                    handler: ExprIR::Ident("onUp".to_string()),
                },
            ],
            children: vec![ViewNodeIR::ComponentCall {
                name: "Modal".to_string(),
                props: vec![
                    (
                        "header".to_string(),
                        ExprIR::Jsx(Box::new(ViewNodeIR::Text("Title".to_string()))),
                    ),
                    (
                        "meta".to_string(),
                        ExprIR::ObjectLit {
                            type_hint: None,
                            spread: Some(Box::new(ExprIR::Ident("a".to_string()))),
                            extra_spreads: vec![ExprIR::Ident("b".to_string())],
                            fields: vec![],
                            computed_fields: vec![(
                                ExprIR::Ident("k".to_string()),
                                ExprIR::StringLit("v".to_string()),
                            )],
                        },
                    ),
                ],
                children: vec![],
                key: None,
            }],
        });

        let json = serde_json::to_string_pretty(&app).expect("serialize wave_b AppIR");
        let decoded: AppIR = serde_json::from_str(&json).expect("deserialize wave_b AppIR");
        assert_eq!(app, decoded);
    }

    #[test]
    fn wave2_module_graph_and_new_expr_event_variants_serde_roundtrip() {
        let mut app = sample_app();
        app.classes.push(ClassDefIR {
            name: "Derived".to_string(),
            exported: true,
            super_class: Some("Base".to_string()),
            fields: vec![],
            constructor_params: vec![],
            constructor_body: vec![StmtIR::Expr(ExprIR::SuperCall(vec![ExprIR::NumberLit(
                1.0,
            )]))],
            methods: vec![ClassMethodIR {
                name: "read".to_string(),
                params: vec![],
                return_type: None,
                body: vec![StmtIR::Return(Some(ExprIR::SuperMember(
                    "value".to_string(),
                )))],
                is_async: false,
            }],
        });
        app.modules.push(ModuleIR {
            source_path: "src/utils/math.ts".to_string(),
            mod_path: vec!["utils".to_string(), "math".to_string()],
            imports: vec![ModuleImportIR {
                source: "./base".to_string(),
                resolved_module: Some("src/utils/base.ts".to_string()),
                specifiers: vec![
                    ImportSpecIR {
                        imported: "Base".to_string(),
                        local: "Base".to_string(),
                        is_type: false,
                    },
                    ImportSpecIR {
                        imported: "Cfg".to_string(),
                        local: "Cfg".to_string(),
                        is_type: true,
                    },
                ],
            }],
            re_exports: vec![ModuleReExportIR {
                source: "./extra".to_string(),
                resolved_module: Some("src/utils/extra.ts".to_string()),
                specifiers: vec![],
            }],
            default_export: Some("Derived".to_string()),
            named_exports: vec!["Derived".to_string()],
            types: vec![],
            classes: app.classes.clone(),
            constants: vec![
                LocalBindingIR {
                    name: "re".to_string(),
                    ty: None,
                    init: ExprIR::RegExpLit {
                        pattern: r"^\d+$".to_string(),
                        flags: "gi".to_string(),
                    },
                },
                LocalBindingIR {
                    name: "meta".to_string(),
                    ty: None,
                    init: ExprIR::ImportMeta,
                },
                LocalBindingIR {
                    name: "upd".to_string(),
                    ty: None,
                    init: ExprIR::Update {
                        target: Box::new(ExprIR::Ident("i".to_string())),
                        op: UpdateOp::Inc,
                        prefix: false,
                    },
                },
                LocalBindingIR {
                    name: "del".to_string(),
                    ty: None,
                    init: ExprIR::Delete(Box::new(ExprIR::Index {
                        object: Box::new(ExprIR::Ident("obj".to_string())),
                        index: Box::new(ExprIR::StringLit("k".to_string())),
                    })),
                },
                LocalBindingIR {
                    name: "asg".to_string(),
                    ty: None,
                    init: ExprIR::Assign {
                        target: Box::new(ExprIR::Ident("m".to_string())),
                        op: AssignOp::Assign,
                        value: Box::new(ExprIR::NullLit),
                    },
                },
            ],
            helpers: vec![],
            contexts: vec![],
            components: vec![],
        });
        let all_new_events = [
            EventKind::PointerDown,
            EventKind::PointerUp,
            EventKind::PointerMove,
            EventKind::PointerCancel,
            EventKind::MouseMove,
            EventKind::Wheel,
            EventKind::ContextMenu,
            EventKind::DragStart,
            EventKind::DragOver,
            EventKind::Drop,
            EventKind::TouchStart,
            EventKind::TouchMove,
            EventKind::TouchEnd,
            EventKind::KeyPress,
        ];
        app.components[0].body = ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle::default(),
            static_class: None,
            dynamic_class: None,
            dynamic_style: vec![],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: all_new_events
                .into_iter()
                .map(|event| EventBinding {
                    event,
                    handler: ExprIR::Ident("h".to_string()),
                })
                .collect(),
            children: vec![],
        });

        let json = serde_json::to_string_pretty(&app).expect("serialize wave2 module graph AppIR");
        let decoded: AppIR =
            serde_json::from_str(&json).expect("deserialize wave2 module graph AppIR");
        assert_eq!(app, decoded);
    }
}
