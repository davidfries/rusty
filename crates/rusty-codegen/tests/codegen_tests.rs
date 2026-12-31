use std::fs;
use std::path::PathBuf;

use rusty_codegen::{
    CodegenOptions, GeneratedFile, GeneratedProject, emit_style_expr, generate_project,
};
use rusty_ir::*;
use rusty_style::{
    AlignItems, BoxShadow, Color, CssStylesheet, Cursor, Dimension, Display, Edges, FlexDirection,
    FontWeight, JustifyContent, NativeStyle, Overflow, Position, TextAlign,
};

fn build_todo_dashboard_ir() -> AppIR {
    let mut stylesheet = CssStylesheet::default();
    stylesheet.classes.insert(
        "btn-primary".to_string(),
        NativeStyle {
            display: Some(Display::Flex),
            background_color: Some(Color::rgb(37, 99, 235)),
            border_radius: Some(8.0),
            padding: Edges::xy(Dimension::Px(16.0), Dimension::Px(8.0)),
            hover: Some(Box::new(NativeStyle {
                background_color: Some(Color::rgb(29, 78, 216)),
                ..NativeStyle::default()
            })),
            ..NativeStyle::default()
        },
    );
    stylesheet.tags.insert(
        "body".to_string(),
        NativeStyle {
            background_color: Some(Color::rgb(15, 23, 42)),
            color: Some(Color::rgb(248, 250, 252)),
            ..NativeStyle::default()
        },
    );
    stylesheet
        .warnings
        .push("Unsupported rule \"#raw\" ignored".to_string());

    let todo_struct = TypeDef::Struct {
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
                name: "title".to_string(),
                rust_name: "title".to_string(),
                ty: TypeIR::String,
                optional: false,
            },
            FieldDef {
                name: "completed".to_string(),
                rust_name: "completed".to_string(),
                ty: TypeIR::Bool,
                optional: false,
            },
            FieldDef {
                name: "type".to_string(),
                rust_name: "type_".to_string(),
                ty: TypeIR::String,
                optional: true,
            },
        ],
    };

    let remote_todo_struct = TypeDef::Struct {
        name: "RemoteTodo".to_string(),
        exported: false,
        fields: vec![
            FieldDef {
                name: "id".to_string(),
                rust_name: "id".to_string(),
                ty: TypeIR::Number,
                optional: false,
            },
            FieldDef {
                name: "title".to_string(),
                rust_name: "title".to_string(),
                ty: TypeIR::String,
                optional: false,
            },
        ],
    };

    let todo_item_props = TypeDef::Struct {
        name: "TodoItemProps".to_string(),
        exported: true,
        fields: vec![
            FieldDef {
                name: "todo".to_string(),
                rust_name: "todo".to_string(),
                ty: TypeIR::Named("Todo".to_string()),
                optional: false,
            },
            FieldDef {
                name: "onToggle".to_string(),
                rust_name: "on_toggle".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Number],
                    ret: Box::new(TypeIR::Void),
                },
                optional: false,
            },
            FieldDef {
                name: "onDelete".to_string(),
                rust_name: "on_delete".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Number],
                    ret: Box::new(TypeIR::Void),
                },
                optional: false,
            },
        ],
    };

    let filter_enum = TypeDef::Enum {
        name: "FilterKind".to_string(),
        variants: vec!["all".to_string(), "active".to_string(), "type".to_string()],
        exported: true,
    };

    let map_alias = TypeDef::Alias {
        name: "TodoLookup".to_string(),
        target: TypeIR::Map(
            Box::new(TypeIR::String),
            Box::new(TypeIR::Named("Todo".to_string())),
        ),
        exported: true,
    };

    let initial_todos = LocalBindingIR {
        name: "INITIAL_TODOS".to_string(),
        ty: Some(TypeIR::Array(Box::new(TypeIR::Named("Todo".to_string())))),
        init: ExprIR::ArrayLit(vec![SpreadItem::Item(ExprIR::ObjectLit {
            type_hint: Some("Todo".to_string()),
            spread: None,
            extra_spreads: vec![],
            computed_fields: vec![],
            fields: vec![
                ObjectFieldIR {
                    key: "id".to_string(),
                    value: ExprIR::NumberLit(1.0),
                },
                ObjectFieldIR {
                    key: "title".to_string(),
                    value: ExprIR::StringLit("Ship codegen".to_string()),
                },
                ObjectFieldIR {
                    key: "completed".to_string(),
                    value: ExprIR::BoolLit(false),
                },
            ],
        })]),
    };

    let todo_item = ComponentIR {
        name: "TodoItem".to_string(),
        source_file: "src/components/TodoItem.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![
            PropDef {
                name: "todo".to_string(),
                rust_name: "todo".to_string(),
                ty: TypeIR::Named("Todo".to_string()),
                optional: false,
                default_value: None,
            },
            PropDef {
                name: "onToggle".to_string(),
                rust_name: "on_toggle".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Number],
                    ret: Box::new(TypeIR::Void),
                },
                optional: false,
                default_value: None,
            },
            PropDef {
                name: "onDelete".to_string(),
                rust_name: "on_delete".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Number],
                    ret: Box::new(TypeIR::Void),
                },
                optional: false,
                default_value: None,
            },
        ],
        has_children: false,
        hooks: vec![],
        locals: vec![LocalBindingIR {
            name: "titleClass".to_string(),
            ty: Some(TypeIR::String),
            init: ExprIR::Conditional {
                test: Box::new(ExprIR::Member {
                    object: Box::new(ExprIR::Ident("todo".to_string())),
                    property: "completed".to_string(),
                }),
                consequent: Box::new(ExprIR::StringLit("line-through".to_string())),
                alternate: Box::new(ExprIR::StringLit("text-white".to_string())),
            },
        }],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle {
                display: Some(Display::Flex),
                align_items: Some(AlignItems::Center),
                ..NativeStyle::default()
            },
            static_class: None,
            dynamic_class: None,
            dynamic_style: vec![("opacity".to_string(), ExprIR::NumberLit(0.95))],
            id_attr: None,
            key: None,
            attrs: vec![(
                "data-kind".to_string(),
                AttrValue::Static("row".to_string()),
            )],
            events: vec![],
            children: vec![
                ViewNodeIR::Element(ElementNode {
                    tag: "button".to_string(),
                    style: NativeStyle::default(),
                    static_class: None,
                    dynamic_class: None,
                    dynamic_style: vec![],
                    id_attr: None,
                    key: None,
                    attrs: vec![("type".to_string(), AttrValue::Static("button".to_string()))],
                    events: vec![EventBinding {
                        event: EventKind::Click,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("onToggle".to_string())),
                                args: vec![ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("todo".to_string())),
                                    property: "id".to_string(),
                                }],
                            })),
                            is_async: false,
                        },
                    }],
                    children: vec![ViewNodeIR::Text("Toggle".to_string())],
                }),
                ViewNodeIR::Link {
                    to: ExprIR::Template(vec![
                        TemplatePart::Literal("/todo/".to_string()),
                        TemplatePart::Expr(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("todo".to_string())),
                            property: "id".to_string(),
                        }),
                    ]),
                    style: NativeStyle::default(),
                    dynamic_class: Some(ExprIR::Ident("titleClass".to_string())),
                    dynamic_style: vec![],
                    children: vec![ViewNodeIR::ExprText(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("todo".to_string())),
                        property: "title".to_string(),
                    })],
                },
                ViewNodeIR::Element(ElementNode {
                    tag: "button".to_string(),
                    style: NativeStyle::default(),
                    static_class: None,
                    dynamic_class: None,
                    dynamic_style: vec![],
                    id_attr: None,
                    key: None,
                    attrs: vec![],
                    events: vec![EventBinding {
                        event: EventKind::Click,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("onDelete".to_string())),
                                args: vec![ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("todo".to_string())),
                                    property: "id".to_string(),
                                }],
                            })),
                            is_async: false,
                        },
                    }],
                    children: vec![ViewNodeIR::Text("Delete".to_string())],
                }),
            ],
        }),
    };

    let home_page = ComponentIR {
        name: "HomePage".to_string(),
        source_file: "src/pages/HomePage.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseState {
                state_var: "todos".to_string(),
                setter_var: "setTodos".to_string(),
                value_type: TypeIR::Array(Box::new(TypeIR::Named("Todo".to_string()))),
                initial: ExprIR::Ident("INITIAL_TODOS".to_string()),
            },
            HookIR::UseState {
                state_var: "newTitle".to_string(),
                setter_var: "setNewTitle".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit(String::new()),
            },
            HookIR::UseState {
                state_var: "filter".to_string(),
                setter_var: "setFilter".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit("all".to_string()),
            },
            HookIR::UseRef {
                var_name: "nextId".to_string(),
                value_type: TypeIR::Number,
                initial: ExprIR::NumberLit(4.0),
            },
            HookIR::UseEffect {
                deps: Some(vec![]),
                is_async: true,
                body: vec![
                    StmtIR::TryCatch {
                        try_body: vec![
                            StmtIR::Let {
                                name: "response".to_string(),
                                ty: Some(TypeIR::JsonValue),
                                init: ExprIR::Await(Box::new(ExprIR::Fetch {
                                    url: Box::new(ExprIR::StringLit(
                                        "https://example.com/todos".to_string(),
                                    )),
                                    method: Some("GET".to_string()),
                                    headers: None,
                                    body: None,
                                })),
                                mutable: false,
                            },
                            StmtIR::If {
                                test: ExprIR::Unary {
                                    op: UnaryOp::Not,
                                    operand: Box::new(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("response".to_string())),
                                        property: "ok".to_string(),
                                    }),
                                },
                                consequent: vec![StmtIR::NativeRust(
                                    "return Err(anyhow::anyhow!(\"bad status {}\", response.status));"
                                        .to_string(),
                                )],
                                alternate: None,
                            },
                            StmtIR::Let {
                                name: "remote".to_string(),
                                ty: Some(TypeIR::Array(Box::new(TypeIR::Named(
                                    "RemoteTodo".to_string(),
                                )))),
                                init: ExprIR::Await(Box::new(ExprIR::MethodCall {
                                    receiver: Box::new(ExprIR::Ident("response".to_string())),
                                    method: "json".to_string(),
                                    args: vec![],
                                })),
                                mutable: false,
                            },
                            StmtIR::Expr(ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("setFilter".to_string())),
                                args: vec![ExprIR::Template(vec![
                                    TemplatePart::Literal("synced-".to_string()),
                                    TemplatePart::Expr(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("remote".to_string())),
                                        property: "length".to_string(),
                                    }),
                                ])],
                            }),
                        ],
                        catch_param: Some("err".to_string()),
                        catch_body: vec![StmtIR::Expr(ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("setFilter".to_string())),
                            args: vec![ExprIR::Ident("err".to_string())],
                        })],
                        finally_body: vec![],
                    },
                    StmtIR::Return(Some(ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Block(vec![]),
                        is_async: false,
                    })),
                ],
            },
            HookIR::UseMemo {
                var_name: "filteredTodos".to_string(),
                value_type: TypeIR::Array(Box::new(TypeIR::Named("Todo".to_string()))),
                deps: vec![
                    ExprIR::Ident("todos".to_string()),
                    ExprIR::Ident("filter".to_string()),
                ],
                body: ArrowBody::Block(vec![
                    StmtIR::If {
                        test: ExprIR::Binary {
                            op: BinaryOp::Eq,
                            left: Box::new(ExprIR::Ident("filter".to_string())),
                            right: Box::new(ExprIR::StringLit("active".to_string())),
                        },
                        consequent: vec![StmtIR::Return(Some(ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("todos".to_string())),
                            method: "filter".to_string(),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "todo".to_string(),
                                    ty: None, default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::Unary {
                                    op: UnaryOp::Not,
                                    operand: Box::new(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("todo".to_string())),
                                        property: "completed".to_string(),
                                    }),
                                })),
                                is_async: false,
                            }],
                        }))],
                        alternate: None,
                    },
                    StmtIR::Return(Some(ExprIR::Ident("todos".to_string()))),
                ]),
            },
            HookIR::UseCallback {
                var_name: "notify".to_string(),
                params: vec![ParamIR {
                    name: "msg".to_string(),
                    ty: Some(TypeIR::String), default_value: None,
                }],
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setFilter".to_string())),
                    args: vec![ExprIR::Ident("msg".to_string())],
                })],
                deps: vec![],
            },
        ],
        locals: vec![],
        handlers: vec![
            HandlerIR {
                name: "handleAdd".to_string(),
                params: vec![ParamIR {
                    name: "event".to_string(),
                    ty: Some(TypeIR::Any), default_value: None,
                }],
                return_type: None,
                is_async: false,
                body: vec![
                    StmtIR::PreventDefault,
                    StmtIR::Let {
                        name: "trimmed".to_string(),
                        ty: None,
                        init: ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("newTitle".to_string())),
                            method: "trim".to_string(),
                            args: vec![],
                        },
                        mutable: false,
                    },
                    StmtIR::If {
                        test: ExprIR::Unary {
                            op: UnaryOp::Not,
                            operand: Box::new(ExprIR::Ident("trimmed".to_string())),
                        },
                        consequent: vec![StmtIR::Return(None)],
                        alternate: None,
                    },
                    StmtIR::Let {
                        name: "created".to_string(),
                        ty: Some(TypeIR::Named("Todo".to_string())),
                        init: ExprIR::ObjectLit {
                            type_hint: Some("Todo".to_string()),
                            spread: None,
                            extra_spreads: vec![],
                            computed_fields: vec![],
                            fields: vec![
                                ObjectFieldIR {
                                    key: "id".to_string(),
                                    value: ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("nextId".to_string())),
                                        property: "current".to_string(),
                                    },
                                },
                                ObjectFieldIR {
                                    key: "title".to_string(),
                                    value: ExprIR::Ident("trimmed".to_string()),
                                },
                                ObjectFieldIR {
                                    key: "completed".to_string(),
                                    value: ExprIR::BoolLit(false),
                                },
                            ],
                        },
                        mutable: false,
                    },
                    StmtIR::Assign {
                        target: ExprIR::Member {
                            object: Box::new(ExprIR::Ident("nextId".to_string())),
                            property: "current".to_string(),
                        },
                        op: AssignOp::AddAssign,
                        value: ExprIR::NumberLit(1.0),
                    },
                    StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("setTodos".to_string())),
                        args: vec![ExprIR::ArrayLit(vec![
                            SpreadItem::Spread(ExprIR::Ident("todos".to_string())),
                            SpreadItem::Item(ExprIR::Ident("created".to_string())),
                        ])],
                    }),
                    StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("setNewTitle".to_string())),
                        args: vec![ExprIR::StringLit(String::new())],
                    }),
                ],
            },
            HandlerIR {
                name: "handleToggle".to_string(),
                params: vec![ParamIR {
                    name: "id".to_string(),
                    ty: Some(TypeIR::Number), default_value: None,
                }],
                return_type: None,
                is_async: false,
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setTodos".to_string())),
                    args: vec![ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("todos".to_string())),
                        method: "map".to_string(),
                        args: vec![ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "todo".to_string(),
                                ty: None, default_value: None,
                            }],
                            body: ArrowBody::Expr(Box::new(ExprIR::Conditional {
                                test: Box::new(ExprIR::Binary {
                                    op: BinaryOp::Eq,
                                    left: Box::new(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("todo".to_string())),
                                        property: "id".to_string(),
                                    }),
                                    right: Box::new(ExprIR::Ident("id".to_string())),
                                }),
                                consequent: Box::new(ExprIR::ObjectLit {
                                    type_hint: None,
                                    spread: Some(Box::new(ExprIR::Ident("todo".to_string()))),
                                    extra_spreads: vec![],
                                    computed_fields: vec![],
                                    fields: vec![ObjectFieldIR {
                                        key: "completed".to_string(),
                                        value: ExprIR::Unary {
                                            op: UnaryOp::Not,
                                            operand: Box::new(ExprIR::Member {
                                                object: Box::new(ExprIR::Ident("todo".to_string())),
                                                property: "completed".to_string(),
                                            }),
                                        },
                                    }],
                                }),
                                alternate: Box::new(ExprIR::Ident("todo".to_string())),
                            })),
                            is_async: false,
                        }],
                    }],
                })],
            },
            HandlerIR {
                name: "handleDelete".to_string(),
                params: vec![ParamIR {
                    name: "id".to_string(),
                    ty: Some(TypeIR::Number), default_value: None,
                }],
                return_type: None,
                is_async: false,
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setTodos".to_string())),
                    args: vec![ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("todos".to_string())),
                        method: "filter".to_string(),
                        args: vec![ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "todo".to_string(),
                                ty: None, default_value: None,
                            }],
                            body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                                op: BinaryOp::Ne,
                                left: Box::new(ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("todo".to_string())),
                                    property: "id".to_string(),
                                }),
                                right: Box::new(ExprIR::Ident("id".to_string())),
                            })),
                            is_async: false,
                        }],
                    }],
                })],
            },
        ],
        body_order: vec![],
        native_directives: vec![
            "// @rusty-native: replace with platform preferences store".to_string(),
        ],
        body: ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle::default(),
            static_class: None,
            dynamic_class: None,
            dynamic_style: vec![],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: vec![],
            children: vec![
                ViewNodeIR::Element(ElementNode {
                    tag: "form".to_string(),
                    style: NativeStyle::default(),
                    static_class: None,
                    dynamic_class: None,
                    dynamic_style: vec![],
                    id_attr: None,
                    key: None,
                    attrs: vec![],
                    events: vec![EventBinding {
                        event: EventKind::Submit,
                        handler: ExprIR::Ident("handleAdd".to_string()),
                    }],
                    children: vec![
                        ViewNodeIR::Element(ElementNode {
                            tag: "input".to_string(),
                            style: NativeStyle::default(),
                            static_class: None,
                            dynamic_class: Some(ExprIR::StringLit("input".to_string())),
                            dynamic_style: vec![],
                            id_attr: None,
                            key: None,
                            attrs: vec![
                                ("type".to_string(), AttrValue::Static("text".to_string())),
                                (
                                    "placeholder".to_string(),
                                    AttrValue::Static("Add task...".to_string()),
                                ),
                                (
                                    "value".to_string(),
                                    AttrValue::Dynamic(ExprIR::Ident("newTitle".to_string())),
                                ),
                                ("disabled".to_string(), AttrValue::Bool(false)),
                            ],
                            events: vec![EventBinding {
                                event: EventKind::Change,
                                handler: ExprIR::ArrowFn {
                                    params: vec![ParamIR {
                                        name: "e".to_string(),
                                        ty: None, default_value: None,
                                    }],
                                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident("setNewTitle".to_string())),
                                        args: vec![ExprIR::EventTargetValue],
                                    })),
                                    is_async: false,
                                },
                            }],
                            children: vec![],
                        }),
                        ViewNodeIR::Element(ElementNode {
                            tag: "button".to_string(),
                            style: NativeStyle::default(),
                            static_class: None,
                            dynamic_class: None,
                            dynamic_style: vec![],
                            id_attr: None,
                            key: None,
                            attrs: vec![],
                            events: vec![EventBinding {
                                event: EventKind::Click,
                                handler: ExprIR::ArrowFn {
                                    params: vec![],
                                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident("setFilter".to_string())),
                                        args: vec![ExprIR::StringLit("all".to_string())],
                                    })),
                                    is_async: false,
                                },
                            }],
                            children: vec![ViewNodeIR::Text("All".to_string())],
                        }),
                        ViewNodeIR::Element(ElementNode {
                            tag: "button".to_string(),
                            style: NativeStyle::default(),
                            static_class: None,
                            dynamic_class: None,
                            dynamic_style: vec![],
                            id_attr: None,
                            key: None,
                            attrs: vec![],
                            events: vec![EventBinding {
                                event: EventKind::Click,
                                handler: ExprIR::ArrowFn {
                                    params: vec![],
                                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident("setFilter".to_string())),
                                        args: vec![ExprIR::StringLit("active".to_string())],
                                    })),
                                    is_async: false,
                                },
                            }],
                            children: vec![ViewNodeIR::Text("Active".to_string())],
                        }),
                    ],
                }),
                ViewNodeIR::Conditional {
                    test: ExprIR::Binary {
                        op: BinaryOp::Eq,
                        left: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("filteredTodos".to_string())),
                            property: "length".to_string(),
                        }),
                        right: Box::new(ExprIR::NumberLit(0.0)),
                    },
                    consequent: Box::new(ViewNodeIR::Text("No tasks".to_string())),
                    alternate: Some(Box::new(ViewNodeIR::List {
                        iterable: ExprIR::Ident("filteredTodos".to_string()),
                        item_var: "todo".to_string(),
                        index_var: Some("idx".to_string()),
                        key_expr: Some(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("todo".to_string())),
                            property: "id".to_string(),
                        }),
                        item_stmts: vec![],
                        item_view: Box::new(ViewNodeIR::ComponentCall {
                            name: "TodoItem".to_string(),
                            props: vec![
                                ("todo".to_string(), ExprIR::Ident("todo".to_string())),
                                (
                                    "onToggle".to_string(),
                                    ExprIR::Ident("handleToggle".to_string()),
                                ),
                                (
                                    "onDelete".to_string(),
                                    ExprIR::Ident("handleDelete".to_string()),
                                ),
                            ],
                            children: vec![],
                            key: None,
                        }),
                    })),
                },
                ViewNodeIR::EscapeHatch {
                    label: "Chart".to_string(),
                    rust_code: None,
                    fallback_note: "Canvas library not supported".to_string(),
                },
                ViewNodeIR::Fragment(vec![ViewNodeIR::EscapeHatch {
                    label: "NativeWidget".to_string(),
                    rust_code: Some("text(\"native\")".to_string()),
                    fallback_note: "Custom widget".to_string(),
                }]),
            ],
        }),
    };

    let detail_page = ComponentIR {
        name: "DetailPage".to_string(),
        source_file: "src/pages/DetailPage.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseParams {
                var_name: "params".to_string(),
            },
            HookIR::UseNavigate {
                var_name: "navigate".to_string(),
            },
            HookIR::UseLocation {
                var_name: "location".to_string(),
            },
        ],
        locals: vec![LocalBindingIR {
            name: "savedTheme".to_string(),
            ty: Some(TypeIR::String),
            init: ExprIR::Binary {
                op: BinaryOp::NullishCoalesce,
                left: Box::new(ExprIR::Unsupported {
                    source: "window.localStorage.getItem(\"rusty_theme\")".to_string(),
                    reason: "Browser API unavailable".to_string(),
                }),
                right: Box::new(ExprIR::StringLit("slate".to_string())),
            },
        }],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle::default(),
            static_class: None,
            dynamic_class: None,
            dynamic_style: vec![],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: vec![],
            children: vec![
                ViewNodeIR::ExprText(ExprIR::Binary {
                    op: BinaryOp::NullishCoalesce,
                    left: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("params".to_string())),
                        property: "id".to_string(),
                    }),
                    right: Box::new(ExprIR::StringLit("unknown".to_string())),
                }),
                ViewNodeIR::ExprText(ExprIR::Member {
                    object: Box::new(ExprIR::Ident("location".to_string())),
                    property: "pathname".to_string(),
                }),
                ViewNodeIR::ExprText(ExprIR::Ident("savedTheme".to_string())),
                ViewNodeIR::Element(ElementNode {
                    tag: "button".to_string(),
                    style: NativeStyle::default(),
                    static_class: None,
                    dynamic_class: None,
                    dynamic_style: vec![],
                    id_attr: None,
                    key: None,
                    attrs: vec![],
                    events: vec![EventBinding {
                        event: EventKind::Click,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("navigate".to_string())),
                                args: vec![ExprIR::StringLit("/".to_string())],
                            })),
                            is_async: false,
                        },
                    }],
                    children: vec![ViewNodeIR::Text("Back".to_string())],
                }),
            ],
        }),
    };

    let banner = ComponentIR {
        name: "Banner".to_string(),
        source_file: "src/components/Banner.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![PropDef {
            name: "heading".to_string(),
            rust_name: "heading".to_string(),
            ty: TypeIR::String,
            optional: true,
            default_value: Some(ExprIR::StringLit("Hello".to_string())),
        }],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::ExprText(ExprIR::Ident("heading".to_string())),
    };

    let app_comp = ComponentIR {
        name: "App".to_string(),
        source_file: "src/App.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Router {
            children: vec![
                ViewNodeIR::ComponentCall {
                    name: "Banner".to_string(),
                    props: vec![],
                    children: vec![],
                    key: None,
                },
                ViewNodeIR::Routes {
                    routes: vec![
                        RouteNode {
                            path: "/".to_string(),
                            element: Box::new(ViewNodeIR::ComponentCall {
                                name: "HomePage".to_string(),
                                props: vec![],
                                children: vec![],
                                key: None,
                            }),
                            children: vec![],
                            index: false,
                        },
                        RouteNode {
                            path: "/todo/:id".to_string(),
                            element: Box::new(ViewNodeIR::ComponentCall {
                                name: "DetailPage".to_string(),
                                props: vec![],
                                children: vec![],
                                key: None,
                            }),
                            children: vec![],
                            index: false,
                        },
                    ],
                },
            ],
        },
    };

    AppIR {
        name: "123 Todo Dashboard!".to_string(),
        title: "Todo Dashboard".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec![
            "src/main.tsx".to_string(),
            "src/App.tsx".to_string(),
            "src/pages/HomePage.tsx".to_string(),
            "src/pages/DetailPage.tsx".to_string(),
            "src/components/TodoItem.tsx".to_string(),
        ],
        types: vec![
            todo_struct,
            remote_todo_struct,
            todo_item_props,
            filter_enum,
            map_alias,
        ],
        classes: vec![],
        constants: vec![initial_todos],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![app_comp, home_page, detail_page, todo_item, banner],
        routes: vec![
            RouteIR {
                path: "/".to_string(),
                component: "HomePage".to_string(),
            },
            RouteIR {
                path: "/todo/:id".to_string(),
                component: "DetailPage".to_string(),
            },
        ],
        modules: vec![],
        stylesheet,
        diagnostics: vec![
            Diagnostic::warning("W001", "localStorage fallback used")
                .with_span(SourceSpan {
                    file: "src/pages/DetailPage.tsx".to_string(),
                    line: 10,
                    column: 5,
                    length: 20,
                })
                .with_suggestion("Use platform preferences crate"),
            Diagnostic::info("I001", "Routes extracted"),
        ],
    }
}

fn find_file<'a>(proj: &'a GeneratedProject, path: &str) -> &'a str {
    proj.files
        .iter()
        .find(|f| f.relative_path == path)
        .map(|f| f.content.as_str())
        .unwrap_or_else(|| panic!("missing generated file: {path}"))
}

#[test]
fn generates_expected_project_layout_and_cargo_toml() {
    let app = build_todo_dashboard_ir();
    let opts = CodegenOptions {
        runtime_path: Some(PathBuf::from("/workspace/crates/rusty-runtime")),
        runtime_version: None,
        window_width: 1280,
        window_height: 800,
    };

    let proj = generate_project(&app, &opts).expect("generate project");
    let cargo = find_file(&proj, "Cargo.toml");
    assert!(cargo.contains("name = \"app-123-todo-dashboard\""));
    assert!(cargo.contains("edition = \"2024\""));
    assert!(cargo.contains("rusty-runtime = { path = \"/workspace/crates/rusty-runtime\" }"));
    assert!(cargo.contains("serde = { version = \"1\", features = [\"derive\"] }"));
    assert!(cargo.contains("serde_json = \"1\""));
    assert!(cargo.contains("anyhow = \"1\""));

    let lib = find_file(&proj, "src/lib.rs");
    assert!(lib.contains("width: 1280"));
    assert!(lib.contains("height: 800"));
    assert!(lib.contains("pub fn build_app_config() -> AppConfig"));
    assert!(lib.contains("pub fn root_view(cx: &mut Cx) -> VNode"));
    assert!(lib.contains("crate::components::app(cx)"));

    let main = find_file(&proj, "src/main.rs");
    assert!(main.contains(
        "rusty_runtime::launch_app(app_123_todo_dashboard::build_app_config(), app_123_todo_dashboard::root_view)"
    ));

    let comp_mod = find_file(&proj, "src/components/mod.rs");
    assert!(comp_mod.contains("pub mod home_page;"));
    assert!(comp_mod.contains("pub use home_page::home_page;"));
    assert!(comp_mod.contains("pub mod todo_item;"));
    assert!(comp_mod.contains("pub mod detail_page;"));
    assert!(comp_mod.contains("pub mod banner;"));
}

#[test]
fn cargo_toml_uses_version_when_runtime_path_absent() {
    let app = build_todo_dashboard_ir();
    let opts = CodegenOptions {
        runtime_version: Some("0.2.5".to_string()),
        ..CodegenOptions::default()
    };
    assert_eq!(opts.window_width, 1100);
    assert_eq!(opts.window_height, 760);

    let proj = generate_project(&app, &opts).expect("generate project");
    let cargo = find_file(&proj, "Cargo.toml");
    assert!(cargo.contains("rusty-runtime = \"0.2.5\""));
}

#[test]
fn emits_types_props_and_constants_accurately() {
    let app = build_todo_dashboard_ir();
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types = find_file(&proj, "src/types.rs");

    assert!(types.contains("#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]"));
    assert!(types.contains("pub struct Todo {"));
    assert!(types.contains("#[serde(rename = \"type\", default)]"));
    assert!(types.contains("pub type_: Option<String>,"));

    // Callback-typed fields do not block Clone/Default on structs; callback fields skip serde.
    let props_idx = types
        .find("pub struct TodoItemProps {")
        .expect("TodoItemProps present");
    let derive_line = types[..props_idx]
        .lines()
        .rev()
        .find(|l| l.starts_with("#[derive("))
        .expect("derive attribute above TodoItemProps");
    assert!(derive_line.contains("Clone"), "got {derive_line}");
    assert!(derive_line.contains("Default"), "got {derive_line}");
    assert!(types.contains("#[serde(skip)]\n    pub on_toggle: Callback<f64>,"));
    assert!(types.contains("pub on_toggle: Callback<f64>,"));
    // No duplicate emission of TodoItemProps.
    assert_eq!(types.matches("pub struct TodoItemProps").count(), 1);

    // Synthesized props struct for Banner (absent from app.types).
    assert!(types.contains("pub struct BannerProps {"));
    assert!(types.contains("pub heading: Option<String>,"));

    // Enum and alias.
    assert!(types.contains("pub enum FilterKind {"));
    assert!(types.contains("#[serde(rename = \"all\")]"));
    assert!(types.contains("pub type TodoLookup = HashMap<String, Todo>;"));

    // Module-level constant emitted as helper function.
    assert!(types.contains("pub fn const_initial_todos() -> Vec<Todo> {"));
    assert!(types.contains("Todo { id: 1.0_f64, title: \"Ship codegen\".to_string(), completed: false, ..Todo::default() }"));
}

#[test]
fn emits_styles_rs_and_style_expressions() {
    let app = build_todo_dashboard_ir();
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let styles = find_file(&proj, "src/styles.rs");
    let styles_json = find_file(&proj, "assets/stylesheet.json");
    assert!(styles.contains("pub fn app_stylesheet() -> CssStylesheet"));
    assert!(styles.contains("include_str!(\"../assets/stylesheet.json\")"));
    assert!(styles_json.contains("btn-primary"));
    assert!(
        !styles_json.contains(":null"),
        "expected no :null fields in stylesheet.json"
    );

    let mut empty_app = build_todo_dashboard_ir();
    empty_app.stylesheet = CssStylesheet::default();
    let empty_proj =
        generate_project(&empty_app, &CodegenOptions::default()).expect("generate project");
    assert!(find_file(&empty_proj, "src/styles.rs").contains("CssStylesheet::default()"));
    assert!(
        !empty_proj
            .files
            .iter()
            .any(|f| f.relative_path == "assets/stylesheet.json"),
        "empty stylesheet should not emit assets/stylesheet.json"
    );

    let style = NativeStyle {
        display: Some(Display::Flex),
        flex_direction: Some(FlexDirection::Column),
        justify_content: Some(JustifyContent::SpaceBetween),
        position: Some(Position::Relative),
        padding: Edges::all(Dimension::Px(12.0)),
        margin: Edges::xy(Dimension::Px(8.0), Dimension::Px(4.0)),
        background_color: Some(Color::rgba(10, 20, 30, 128)),
        overflow_y: Some(Overflow::Scroll),
        font_weight: Some(FontWeight::Custom(650)),
        text_align: Some(TextAlign::Center),
        cursor: Some(Cursor::Pointer),
        box_shadow: Some(BoxShadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 10.0,
            spread: 1.0,
            color: Color::rgb(0, 0, 0),
            inset: false,
        }),
        hover: Some(Box::new(NativeStyle {
            opacity: Some(0.8),
            ..NativeStyle::default()
        })),
        ..NativeStyle::default()
    };
    let emitted = emit_style_expr(&style);
    assert!(emitted.contains("display: Some(Display::Flex)"));
    assert!(emitted.contains("padding: Edges::all(Dimension::Px(12.0_f32))"));
    assert!(emitted.contains("margin: Edges::xy(Dimension::Px(8.0_f32), Dimension::Px(4.0_f32))"));
    assert!(emitted.contains("background_color: Some(Color::rgba(10, 20, 30, 128))"));
    assert!(emitted.contains("font_weight: Some(FontWeight::Custom(650_u16))"));
    assert!(emitted.contains(
        "hover: Some(Box::new(NativeStyle { opacity: Some(0.8_f32), ..NativeStyle::default() }))"
    ));
    assert_eq!(
        emit_style_expr(&NativeStyle::default()),
        "NativeStyle::default()"
    );
}

#[test]
fn emits_hooks_clones_async_effect_handlers_and_views() {
    let app = build_todo_dashboard_ir();
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");

    let home = find_file(&proj, "src/components/home_page.rs");
    assert!(home.contains("cx.component(\"HomePage\", |cx| {"));
    assert!(home.contains("// @rusty-native: replace with platform preferences store"));
    assert!(home.contains(
        "let (todos, set_todos): (Vec<Todo>, StateSetter<Vec<Todo>>) = cx.use_state(|| const_initial_todos());"
    ));
    assert!(home.contains("let next_id: RefHandle<f64> = cx.use_ref(|| 4.0_f64);"));
    // Async effect double-clones captured setters so outer closure stays Fn.
    assert!(home.contains("cx.use_effect((), {"));
    assert!(home.matches("let set_filter = set_filter.clone();").count() >= 3);
    assert!(home.contains("spawn_async(async move {"));
    assert!(home.contains("fetch(\"https://example.com/todos\").await?"));
    assert!(home.contains("let remote: Vec<RemoteTodo> = response.json::<Vec<RemoteTodo>>()?;"));
    assert!(!home.contains(".json::<Vec<RemoteTodo>>()?.await"));
    assert!(home.contains("if let Err(__err) = __try_res {"));
    assert!(home.contains("let err = JsError { message: __err.to_string() };"));
    assert!(home.contains("effect cleanup callback omitted for async effect"));
    // use_memo with tuple deps and String eq.
    assert!(home.contains("cx.use_memo((todos.clone(), filter.clone()),"));
    assert!(home.contains("(filter.as_str() == \"active\")"));
    // use_callback.
    assert!(home.contains("let notify = cx.use_callback("));
    // Handler lowering: preventDefault, String !trimmed -> is_empty(), ref update, array spread.
    assert!(home.contains("let handle_add: Callback<()> = Callback::new({"));
    assert!(home.contains("let trimmed = new_title.trim().to_string();"));
    assert!(home.contains("if trimmed.is_empty() {"));
    assert!(home.contains("next_id.update(|v| *v += 1.0_f64);"));
    assert!(home.contains("__v.extend(todos.clone()); __v.push(created.clone()); __v"));
    // Object spread infers Todo struct from spread source even without type_hint.
    assert!(home.contains("Todo { completed: !todo.completed, ..todo.clone() }"));
    // Events & attrs.
    assert!(home.contains(
        ".on_submit({ let handle_add = handle_add.clone(); move || { handle_add.call(()); } })"
    ));
    assert!(home.contains(".input_type(\"text\")"));
    assert!(home.contains(".placeholder(\"Add task...\")"));
    assert!(home.contains(".value(new_title.as_str())"));
    assert!(home.contains(".disabled(false)"));
    assert!(home.contains(".merge_style(cx.style_classes(\"input\", \"input\"))"));
    assert!(home.contains("set_new_title.set(__val.clone());"));
    // Keyed list forwards key to ComponentCall.
    assert!(home.contains("cx.component(&format!(\"TodoItem:{}\", todo.id), |cx| crate::components::todo_item(cx, TodoItemProps { todo: todo.clone(), on_toggle: handle_toggle.clone(), on_delete: handle_delete.clone() }))"));
    // Escape hatches.
    assert!(home.contains("escape_hatch(\"Chart\", \"Canvas library not supported\")"));
    assert!(home.contains("{ /* escape hatch: NativeWidget */ text(\"native\") }"));

    // DetailPage: params, navigate, location, unsupported browser API nullish coalesce.
    let detail = find_file(&proj, "src/components/detail_page.rs");
    assert!(detail.contains("let params = cx.use_params();"));
    assert!(detail.contains("let navigate = cx.use_navigate();"));
    assert!(detail.contains("let location = cx.use_location();"));
    assert!(detail.contains(
        "unsupported_browser_api(\"window.localStorage.getItem(\\\"rusty_theme\\\")\").unwrap_or_else(|| \"slate\".to_string())"
    ));
    assert!(
        detail.contains("params.get(\"id\").cloned().unwrap_or_else(|| \"unknown\".to_string())")
    );
    assert!(detail.contains("location.pathname.clone()"));
    assert!(detail.contains("navigate.push(\"/\");"));

    // TodoItem: callback prop calls, Link dynamic class merge, dynamic style.
    let item = find_file(&proj, "src/components/todo_item.rs");
    assert!(item.contains("on_toggle.call(todo.id)"));
    assert!(item.contains("on_delete.call(todo.id)"));
    assert!(item.contains("link(cx, format!(\"/todo/{}\", todo.id).as_str(), cx.style_classes(\"a\", title_class.as_str()), vec!["));
    assert!(item.contains(
        ".merge_style(NativeStyle { opacity: Some((0.95_f64) as f32), ..NativeStyle::default() })"
    ));

    // App: router, routes, route closures, default optional prop.
    let app_rs = find_file(&proj, "src/components/app.rs");
    assert!(app_rs.contains("router(vec!["));
    assert!(app_rs.contains("routes(cx, vec!["));
    assert!(app_rs.contains("route(\"/\", move |cx| {"));
    assert!(app_rs.contains("route(\"/todo/:id\", move |cx| {"));

    let banner = find_file(&proj, "src/components/banner.rs");
    assert!(
        banner.contains("let heading = props.heading.unwrap_or_else(|| \"Hello\".to_string());")
    );
}

#[test]
fn emits_fetch_with_for_post_and_setter_call_compat() {
    let mut app = build_todo_dashboard_ir();
    app.components.push(ComponentIR {
        name: "Poster".to_string(),
        source_file: "src/Poster.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseState {
                state_var: "status".to_string(),
                setter_var: "setStatus".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit(String::new()),
            },
            HookIR::UseEffect {
                deps: None,
                is_async: true,
                body: vec![
                    StmtIR::Let {
                        name: "res".to_string(),
                        ty: None,
                        init: ExprIR::Await(Box::new(ExprIR::Fetch {
                            url: Box::new(ExprIR::StringLit("/api/items".to_string())),
                            method: Some("POST".to_string()),
                            headers: None,
                            body: Some(Box::new(ExprIR::StringLit("{}".to_string()))),
                        })),
                        mutable: false,
                    },
                    StmtIR::Expr(ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("setStatus".to_string())),
                        method: "call".to_string(),
                        args: vec![ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("res".to_string())),
                            method: "text".to_string(),
                            args: vec![],
                        }],
                    }),
                ],
            },
        ],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Empty,
    });

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let poster = find_file(&proj, "src/components/poster.rs");
    assert!(poster.contains("fetch_with(\"/api/items\", FetchOptions { method: \"POST\".to_string(), headers: HashMap::new(), body: Some(\"{}\".to_string()) }).await"));
    assert!(poster.contains("let Ok(res) = fetch_with("));
    assert!(poster.contains("set_status.set(res.text().to_string());"));
}

#[test]
fn emits_porting_report_and_writes_project_to_dir() {
    let app = build_todo_dashboard_ir();
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let report = find_file(&proj, "PORTING_REPORT.md");
    assert!(report.contains("# Porting Report: Todo Dashboard"));
    assert!(report.contains("**Portability score**: **98.0%**"));
    assert!(report.contains("| `HomePage` | `src/pages/HomePage.tsx` |"));
    assert!(report.contains("| `/todo/:id` | `DetailPage` |"));
    assert!(report.contains("CSS class rules | 1 |"));
    assert!(report.contains("Canvas library not supported"));
    assert!(report.contains("replace with platform preferences store"));
    assert!(report.contains("warning[W001]: localStorage fallback used"));

    let tmp_dir = std::env::temp_dir().join(format!(
        "rusty_codegen_test_{}_{}",
        std::process::id(),
        app.components.len()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    proj.write_to_dir(&tmp_dir).expect("write project to dir");
    for file in &proj.files {
        let on_disk = std::fs::read_to_string(tmp_dir.join(&file.relative_path))
            .expect("read generated file");
        assert_eq!(on_disk, file.content);
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn write_to_dir_creates_nested_directories_for_empty_project() {
    let tmp_dir = std::env::temp_dir().join(format!("rusty_codegen_nested_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let proj = GeneratedProject {
        files: vec![rusty_codegen::GeneratedFile {
            relative_path: "a/b/c.rs".to_string(),
            content: "fn x() {}\n".to_string(),
        }],
        binary_files: vec![],
    };
    proj.write_to_dir(&tmp_dir).expect("write nested file");
    assert_eq!(
        std::fs::read_to_string(tmp_dir.join("a/b/c.rs")).expect("read nested file"),
        "fn x() {}\n"
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn emits_gpu_shaders_canvas_3d_wgsl_canvas_and_use_frame() {
    let mut app = build_todo_dashboard_ir();
    let plasma_wgsl = "// comment with \"# inside\n@fragment fn fs_main() -> @location(0) vec4<f32> {\n    return vec4<f32>(1.0, 0.2, 0.5, 1.0);\n}\n";
    let simple_wgsl =
        "@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }";
    app.shaders = vec![
        ShaderAssetIR {
            name: "plasma".to_string(),
            const_name: "PLASMA_SHADER".to_string(),
            source_file: "src/shaders/plasma.wgsl".to_string(),
            wgsl: plasma_wgsl.to_string(),
        },
        ShaderAssetIR {
            name: "simple".to_string(),
            const_name: "SIMPLE_SHADER".to_string(),
            source_file: "src/shaders/simple.wgsl".to_string(),
            wgsl: simple_wgsl.to_string(),
        },
    ];

    let canvas_style = NativeStyle {
        width: Some(Dimension::Percent(100.0)),
        height: Some(Dimension::Px(400.0)),
        ..NativeStyle::default()
    };

    app.components.push(ComponentIR {
        name: "ScenePage".to_string(),
        source_file: "src/pages/ScenePage.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseState {
                state_var: "angle".to_string(),
                setter_var: "setAngle".to_string(),
                value_type: TypeIR::Number,
                initial: ExprIR::NumberLit(0.0),
            },
            HookIR::UseState {
                state_var: "accent".to_string(),
                setter_var: "setAccent".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit("#38bdf8".to_string()),
            },
            HookIR::UseState {
                state_var: "viewportClass".to_string(),
                setter_var: "setViewportClass".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit("gpu-view".to_string()),
            },
            HookIR::UseFrame {
                delta_var: "delta".to_string(),
                elapsed_var: Some("elapsed".to_string()),
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setAngle".to_string())),
                    args: vec![ExprIR::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(ExprIR::Ident("elapsed".to_string())),
                        right: Box::new(ExprIR::Binary {
                            op: BinaryOp::Mul,
                            left: Box::new(ExprIR::Ident("delta".to_string())),
                            right: Box::new(ExprIR::NumberLit(0.5)),
                        }),
                    }],
                })],
            },
            HookIR::UseFrame {
                delta_var: "dt".to_string(),
                elapsed_var: None,
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setAngle".to_string())),
                    args: vec![ExprIR::Ident("dt".to_string())],
                })],
            },
        ],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Router {
            children: vec![ViewNodeIR::Routes {
                routes: vec![RouteNode {
                    path: "/scene".to_string(),
                    element: Box::new(ViewNodeIR::Fragment(vec![
                        ViewNodeIR::Canvas3D(Canvas3DNode {
                            style: canvas_style.clone(),
                            dynamic_class: Some(ExprIR::Ident("viewportClass".to_string())),
                            dynamic_style: vec![],
                            camera: CameraIR {
                                fov: Some(ExprIR::NumberLit(60.0)),
                                position: Some(Vec3IR {
                                    x: ExprIR::NumberLit(0.0),
                                    y: ExprIR::NumberLit(2.0),
                                    z: ExprIR::NumberLit(6.0),
                                }),
                                target: None,
                            },
                            background: Some(Color::rgb(10, 15, 30)),
                            orbit_controls: true,
                            children: vec![
                                SceneNodeIR::AmbientLight {
                                    color: Some(ExprIR::StringLit("#ffffff".to_string())),
                                    intensity: Some(ExprIR::NumberLit(0.4)),
                                },
                                SceneNodeIR::DirectionalLight {
                                    color: None,
                                    intensity: None,
                                    position: None,
                                },
                                SceneNodeIR::PointLight {
                                    color: Some(ExprIR::Ident("accent".to_string())),
                                    intensity: Some(ExprIR::NumberLit(2.5)),
                                    position: Some(Vec3IR {
                                        x: ExprIR::NumberLit(-2.0),
                                        y: ExprIR::NumberLit(3.0),
                                        z: ExprIR::NumberLit(4.0),
                                    }),
                                },
                                SceneNodeIR::Group {
                                    position: Some(Vec3IR {
                                        x: ExprIR::NumberLit(1.0),
                                        y: ExprIR::NumberLit(0.0),
                                        z: ExprIR::NumberLit(0.0),
                                    }),
                                    rotation: Some(Vec3IR {
                                        x: ExprIR::NumberLit(0.0),
                                        y: ExprIR::Ident("angle".to_string()),
                                        z: ExprIR::NumberLit(0.0),
                                    }),
                                    scale: None,
                                    children: vec![
                                        SceneNodeIR::Mesh {
                                            geometry: GeometryIR::Box { args: vec![] },
                                            material: MaterialIR::Standard {
                                                color: Some(ExprIR::Ident("accent".to_string())),
                                                roughness: None,
                                                metalness: None,
                                                wireframe: None,
                                            },
                                            position: None,
                                            rotation: None,
                                            scale: None,
                                            spin: Some(Vec3IR {
                                                x: ExprIR::NumberLit(0.0),
                                                y: ExprIR::NumberLit(1.0),
                                                z: ExprIR::NumberLit(0.25),
                                            }),
                                        },
                                        SceneNodeIR::Mesh {
                                            geometry: GeometryIR::Sphere {
                                                args: vec![ExprIR::NumberLit(1.5)],
                                            },
                                            material: MaterialIR::Basic {
                                                color: Some(ExprIR::StringLit(
                                                    "#ff00aa".to_string(),
                                                )),
                                                wireframe: Some(ExprIR::BoolLit(true)),
                                            },
                                            position: None,
                                            rotation: None,
                                            scale: None,
                                            spin: None,
                                        },
                                        SceneNodeIR::Mesh {
                                            geometry: GeometryIR::Plane { args: vec![] },
                                            material: MaterialIR::Shader {
                                                wgsl: ExprIR::Ident("PLASMA_SHADER".to_string()),
                                                uniforms: vec![(
                                                    "u_time".to_string(),
                                                    ExprIR::Ident("angle".to_string()),
                                                )],
                                            },
                                            position: None,
                                            rotation: None,
                                            scale: None,
                                            spin: None,
                                        },
                                        SceneNodeIR::Mesh {
                                            geometry: GeometryIR::Torus { args: vec![] },
                                            material: MaterialIR::Standard {
                                                color: None,
                                                roughness: Some(ExprIR::NumberLit(0.2)),
                                                metalness: Some(ExprIR::NumberLit(0.9)),
                                                wireframe: Some(ExprIR::BoolLit(false)),
                                            },
                                            position: None,
                                            rotation: None,
                                            scale: None,
                                            spin: None,
                                        },
                                        SceneNodeIR::Mesh {
                                            geometry: GeometryIR::Cylinder {
                                                args: vec![
                                                    ExprIR::NumberLit(0.3),
                                                    ExprIR::NumberLit(0.7),
                                                    ExprIR::NumberLit(2.0),
                                                    ExprIR::NumberLit(32.0),
                                                ],
                                            },
                                            material: MaterialIR::Basic {
                                                color: None,
                                                wireframe: None,
                                            },
                                            position: None,
                                            rotation: None,
                                            scale: None,
                                            spin: None,
                                        },
                                    ],
                                },
                            ],
                        }),
                        ViewNodeIR::WgslCanvas(WgslCanvasNode {
                            style: NativeStyle::default(),
                            dynamic_class: Some(ExprIR::StringLit("shader-box".to_string())),
                            dynamic_style: vec![],
                            wgsl: ExprIR::Ident("SIMPLE_SHADER".to_string()),
                            vertex_entry: "vs_main".to_string(),
                            fragment_entry: "fs_main".to_string(),
                            uniforms: vec![
                                ("u_time".to_string(), ExprIR::Ident("angle".to_string())),
                                ("u_gain".to_string(), ExprIR::NumberLit(1.25)),
                            ],
                        }),
                    ])),
                    children: vec![],
                    index: false,
                }],
            }],
        },
    });

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate gpu project");

    // 1. src/shaders.rs emitted with safe raw string delimiters.
    let shaders_rs = find_file(&proj, "src/shaders.rs");
    assert!(shaders_rs.contains("pub const PLASMA_SHADER: &str = r##\""));
    assert!(shaders_rs.contains(plasma_wgsl));
    assert!(shaders_rs.contains("pub const SIMPLE_SHADER: &str = r#\""));
    assert!(shaders_rs.contains(simple_wgsl));

    // 2. lib.rs exposes pub mod shaders; and components import crate::shaders::*.
    let lib_rs = find_file(&proj, "src/lib.rs");
    assert!(lib_rs.contains("pub mod shaders;"));
    let scene = find_file(&proj, "src/components/scene_page.rs");
    assert!(scene.contains("#[allow(unused_imports)]\nuse crate::shaders::*;"));

    // 3. use_frame emits cloned captures and f64 bindings for delta/elapsed.
    assert!(scene.contains("cx.use_frame({"));
    assert!(scene.contains("let set_angle = set_angle.clone();"));
    assert!(scene.contains("move |__delta: f32, __elapsed: f32| {"));
    assert!(scene.contains("let delta = __delta as f64;"));
    assert!(scene.contains("let elapsed = __elapsed as f64;"));
    assert!(scene.contains("set_angle.set((elapsed + (delta * 0.5_f64)));"));
    assert!(scene.contains("move |__delta: f32, _: f32| {"));
    assert!(scene.contains("let dt = __delta as f64;"));

    // 4. Route closure captures free vars from Canvas3D and WgslCanvas.
    assert!(scene.contains("let accent = accent.clone();"));
    assert!(scene.contains("let viewport_class = viewport_class.clone();"));

    // 5. canvas_3d style merge, camera, background, lights, group, geometries, materials.
    assert!(scene.contains("canvas_3d("));
    assert!(
        scene
            .contains("cx.style_classes(\"canvas\", viewport_class.as_str()).merge(&NativeStyle {")
    );
    assert!(scene.contains(
        "camera: Camera3D { fov_deg: ((60.0_f64) as f32), position: [((0.0_f64) as f32), ((2.0_f64) as f32), ((6.0_f64) as f32)], target: [0.0_f32, 0.0_f32, 0.0_f32] }"
    ));
    assert!(scene.contains("background: Color::rgb(10, 15, 30),"));
    assert!(scene.contains("orbit_controls: true,"));
    assert!(scene.contains(
        "SceneObject::AmbientLight { color: parse_color(\"#ffffff\").unwrap_or(Color::WHITE), intensity: ((0.4_f64) as f32) }"
    ));
    assert!(scene.contains(
        "SceneObject::DirectionalLight { color: Color::WHITE, intensity: 1.0_f32, position: [5.0_f32, 8.0_f32, 5.0_f32] }"
    ));
    assert!(scene.contains(
        "SceneObject::PointLight { color: parse_color(&format!(\"{}\", accent)).unwrap_or(Color::WHITE), intensity: ((2.5_f64) as f32), position: [((-2.0_f64) as f32), ((3.0_f64) as f32), ((4.0_f64) as f32)] }"
    ));
    assert!(
        scene.contains("rotation: [((0.0_f64) as f32), ((angle) as f32), ((0.0_f64) as f32)],")
    );
    assert!(scene.contains("Geometry3D::Box { width: 1.0_f32, height: 1.0_f32, depth: 1.0_f32 }"));
    assert!(scene.contains(
        "Material3D::Standard { color: parse_color(&format!(\"{}\", accent)).unwrap_or(Color::WHITE), roughness: 0.5_f32, metalness: 0.1_f32, wireframe: false }"
    ));
    assert!(scene.contains("spin: [((0.0_f64) as f32), ((1.0_f64) as f32), ((0.25_f64) as f32)]"));
    assert!(scene.contains(
        "Geometry3D::Sphere { radius: ((1.5_f64) as f32), width_segments: 24_u32, height_segments: 16_u32 }"
    ));
    assert!(scene.contains(
        "Material3D::Basic { color: parse_color(\"#ff00aa\").unwrap_or(Color::WHITE), wireframe: true }"
    ));
    assert!(scene.contains("Geometry3D::Plane { width: 10.0_f32, height: 10.0_f32 }"));
    assert!(scene.contains(
        "Material3D::Shader { wgsl: format!(\"{}\", PLASMA_SHADER.to_string()), uniforms: vec![(\"u_time\".to_string(), ((angle) as f32))] }"
    ));
    assert!(scene.contains(
        "Geometry3D::Torus { radius: 1.0_f32, tube: 0.35_f32, radial_segments: 16_u32, tubular_segments: 48_u32 }"
    ));
    assert!(scene.contains(
        "Geometry3D::Cylinder { radius_top: ((0.3_f64) as f32), radius_bottom: ((0.7_f64) as f32), height: ((2.0_f64) as f32), radial_segments: ((32.0_f64) as u32) }"
    ));

    // 6. wgsl_canvas style, shader constant, entries, uniforms.
    assert!(scene.contains("wgsl_canvas("));
    assert!(scene.contains("cx.style_classes(\"canvas\", \"shader-box\")"));
    assert!(scene.contains("wgsl: format!(\"{}\", SIMPLE_SHADER.to_string()),"));
    assert!(scene.contains("vertex_entry: \"vs_main\".to_string(),"));
    assert!(scene.contains("fragment_entry: \"fs_main\".to_string(),"));
    assert!(scene.contains(
        "uniforms: vec![(\"u_time\".to_string(), ((angle) as f32)), (\"u_gain\".to_string(), ((1.25_f64) as f32))],"
    ));

    // 7. Report includes GPU Shaders count and section.
    let report = find_file(&proj, "PORTING_REPORT.md");
    assert!(report.contains("| GPU Shaders | 2 |"));
    assert!(report.contains("## GPU Shaders"));
    assert!(report.contains("| `PLASMA_SHADER` | `plasma` | `src/shaders/plasma.wgsl` |"));

    // 8. Without shaders, src/shaders.rs and pub mod shaders are omitted.
    let plain = generate_project(&build_todo_dashboard_ir(), &CodegenOptions::default())
        .expect("generate plain project");
    assert!(
        !plain
            .files
            .iter()
            .any(|f| f.relative_path == "src/shaders.rs")
    );
    assert!(!find_file(&plain, "src/lib.rs").contains("pub mod shaders;"));
    assert!(!find_file(&plain, "PORTING_REPORT.md").contains("GPU Shaders"));
}

#[test]
fn emits_react_types_setters_assignments_throw_and_try_closures() {
    let user_struct = TypeDef::Struct {
        name: "User".to_string(),
        exported: true,
        fields: vec![
            FieldDef {
                name: "name".to_string(),
                rust_name: "name".to_string(),
                ty: TypeIR::String,
                optional: false,
            },
            FieldDef {
                name: "nickname".to_string(),
                rust_name: "nickname".to_string(),
                ty: TypeIR::String,
                optional: true,
            },
        ],
    };

    let form_props = TypeDef::Struct {
        name: "FormProps".to_string(),
        exported: true,
        fields: vec![
            FieldDef {
                name: "child".to_string(),
                rust_name: "child".to_string(),
                ty: TypeIR::Named("React.ReactNode".to_string()),
                optional: false,
            },
            FieldDef {
                name: "elem".to_string(),
                rust_name: "elem".to_string(),
                ty: TypeIR::Named("React.JSX.Element".to_string()),
                optional: false,
            },
            FieldDef {
                name: "styleObj".to_string(),
                rust_name: "style_obj".to_string(),
                ty: TypeIR::Named("React.CSSProperties".to_string()),
                optional: false,
            },
            FieldDef {
                name: "onEv".to_string(),
                rust_name: "on_ev".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Named("React.FormEvent".to_string())],
                    ret: Box::new(TypeIR::Void),
                },
                optional: false,
            },
        ],
    };

    let comp = ComponentIR {
        name: "EdgeCases".to_string(),
        source_file: "src/EdgeCases.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseState {
                state_var: "count".to_string(),
                setter_var: "setCount".to_string(),
                value_type: TypeIR::Number,
                initial: ExprIR::NumberLit(0.0),
            },
            HookIR::UseState {
                state_var: "name".to_string(),
                setter_var: "setName".to_string(),
                value_type: TypeIR::String,
                initial: ExprIR::StringLit(String::new()),
            },
            HookIR::UseState {
                state_var: "selected".to_string(),
                setter_var: "setSelected".to_string(),
                value_type: TypeIR::Null,
                initial: ExprIR::NullLit,
            },
            HookIR::UseRef {
                var_name: "nodeRef".to_string(),
                value_type: TypeIR::Null,
                initial: ExprIR::NullLit,
            },
            HookIR::UseRef {
                var_name: "factor".to_string(),
                value_type: TypeIR::Number,
                initial: ExprIR::NumberLit(2.0),
            },
            HookIR::UseState {
                state_var: "user".to_string(),
                setter_var: "setUser".to_string(),
                value_type: TypeIR::Named("User".to_string()),
                initial: ExprIR::ObjectLit {
                    type_hint: Some("User".to_string()),
                    spread: None,
                    extra_spreads: vec![],
                    computed_fields: vec![],
                    fields: vec![],
                },
            },
            HookIR::UseState {
                state_var: "maybeUser".to_string(),
                setter_var: "setMaybeUser".to_string(),
                value_type: TypeIR::Option(Box::new(TypeIR::Named("User".to_string()))),
                initial: ExprIR::NullLit,
            },
        ],
        locals: vec![
            LocalBindingIR {
                name: "dupA".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("user".to_string())),
                    property: "name".to_string(),
                },
            },
            LocalBindingIR {
                name: "optName".to_string(),
                ty: None,
                init: ExprIR::OptionalChain {
                    object: Box::new(ExprIR::Ident("maybeUser".to_string())),
                    op: OptionalChainOp::Member("name".to_string()),
                },
            },
            LocalBindingIR {
                name: "optNick".to_string(),
                ty: None,
                init: ExprIR::OptionalChain {
                    object: Box::new(ExprIR::Ident("maybeUser".to_string())),
                    op: OptionalChainOp::Member("nickname".to_string()),
                },
            },
            LocalBindingIR {
                name: "optFallback".to_string(),
                ty: None,
                init: ExprIR::Binary {
                    op: BinaryOp::NullishCoalesce,
                    left: Box::new(ExprIR::OptionalChain {
                        object: Box::new(ExprIR::Ident("maybeUser".to_string())),
                        op: OptionalChainOp::Member("name".to_string()),
                    }),
                    right: Box::new(ExprIR::StringLit("Anon".to_string())),
                },
            },
        ],
        handlers: vec![HandlerIR {
            name: "handleSubmit".to_string(),
            params: vec![ParamIR {
                name: "e".to_string(),
                ty: Some(TypeIR::Named("React.FormEvent".to_string())),
                default_value: None,
            }],
            return_type: None,
            body: vec![
                StmtIR::PreventDefault,
                StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setCount".to_string())),
                    args: vec![ExprIR::ArrowFn {
                        params: vec![ParamIR {
                            name: "prev".to_string(),
                            ty: None,
                            default_value: None,
                        }],
                        body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                            op: BinaryOp::Add,
                            left: Box::new(ExprIR::Ident("prev".to_string())),
                            right: Box::new(ExprIR::NumberLit(1.0)),
                        })),
                        is_async: false,
                    }],
                }),
                StmtIR::Let {
                    name: "arr".to_string(),
                    ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                    init: ExprIR::ArrayLit(vec![SpreadItem::Item(ExprIR::NumberLit(1.0))]),
                    mutable: false,
                },
                StmtIR::Assign {
                    target: ExprIR::Index {
                        object: Box::new(ExprIR::Ident("arr".to_string())),
                        index: Box::new(ExprIR::NumberLit(0.0)),
                    },
                    op: AssignOp::Assign,
                    value: ExprIR::NumberLit(9.0),
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("arr".to_string())),
                    method: "push".to_string(),
                    args: vec![ExprIR::NumberLit(2.0)],
                }),
                StmtIR::Let {
                    name: "obj".to_string(),
                    ty: Some(TypeIR::Named("User".to_string())),
                    init: ExprIR::ObjectLit {
                        type_hint: Some("User".to_string()),
                        spread: None,
                        extra_spreads: vec![],
                        computed_fields: vec![],
                        fields: vec![],
                    },
                    mutable: false,
                },
                StmtIR::Assign {
                    target: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("obj".to_string())),
                        property: "name".to_string(),
                    },
                    op: AssignOp::Assign,
                    value: ExprIR::StringLit("Ada".to_string()),
                },
                StmtIR::Assign {
                    target: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("factor".to_string())),
                        property: "current".to_string(),
                    },
                    op: AssignOp::MulAssign,
                    value: ExprIR::NumberLit(3.0),
                },
                StmtIR::Assign {
                    target: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("factor".to_string())),
                        property: "current".to_string(),
                    },
                    op: AssignOp::DivAssign,
                    value: ExprIR::NumberLit(2.0),
                },
                StmtIR::Assign {
                    target: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("factor".to_string())),
                        property: "current".to_string(),
                    },
                    op: AssignOp::ModAssign,
                    value: ExprIR::NumberLit(5.0),
                },
                StmtIR::Throw(ExprIR::StringLit("outside".to_string())),
                StmtIR::TryCatch {
                    try_body: vec![
                        StmtIR::Throw(ExprIR::StringLit("inside".to_string())),
                        StmtIR::Let {
                            name: "inner".to_string(),
                            ty: None,
                            init: ExprIR::ArrowFn {
                                params: vec![],
                                body: ArrowBody::Block(vec![
                                    StmtIR::Let {
                                        name: "data".to_string(),
                                        ty: None,
                                        init: ExprIR::MethodCall {
                                            receiver: Box::new(ExprIR::Ident("res".to_string())),
                                            method: "json".to_string(),
                                            args: vec![],
                                        },
                                        mutable: false,
                                    },
                                    StmtIR::Return(Some(ExprIR::Ident("data".to_string()))),
                                ]),
                                is_async: false,
                            },
                            mutable: false,
                        },
                    ],
                    catch_param: Some("err".to_string()),
                    catch_body: vec![],
                    finally_body: vec![],
                },
            ],
            is_async: false,
        }],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Element(ElementNode {
            tag: "form".to_string(),
            style: NativeStyle {
                color: Some(Color::rgb(56, 189, 248)),
                ..NativeStyle::default()
            },
            static_class: None,
            dynamic_class: Some(ExprIR::StringLit("cls".to_string())),
            dynamic_style: vec![
                ("color".to_string(), ExprIR::Ident("name".to_string())),
                (
                    "backgroundColor".to_string(),
                    ExprIR::StringLit("#000".to_string()),
                ),
                (
                    "borderColor".to_string(),
                    ExprIR::StringLit("#fff".to_string()),
                ),
                ("fontWeight".to_string(), ExprIR::NumberLit(700.0)),
                ("display".to_string(), ExprIR::StringLit("flex".to_string())),
                (
                    "cursor".to_string(),
                    ExprIR::StringLit("pointer".to_string()),
                ),
                (
                    "overflow".to_string(),
                    ExprIR::StringLit("hidden".to_string()),
                ),
                (
                    "textDecoration".to_string(),
                    ExprIR::StringLit("line-through".to_string()),
                ),
            ],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: vec![EventBinding {
                event: EventKind::Submit,
                handler: ExprIR::Ident("handleSubmit".to_string()),
            }],
            children: vec![ViewNodeIR::Element(ElementNode {
                tag: "input".to_string(),
                style: NativeStyle::default(),
                static_class: None,
                dynamic_class: None,
                dynamic_style: vec![],
                id_attr: None,
                key: None,
                attrs: vec![],
                events: vec![EventBinding {
                    event: EventKind::Change,
                    handler: ExprIR::Ident("setName".to_string()),
                }],
                children: vec![],
            })],
        }),
    };

    let app = AppIR {
        name: "edge-cases".to_string(),
        title: "Edge Cases".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "EdgeCases".to_string(),
        source_files: vec!["src/EdgeCases.tsx".to_string()],
        types: vec![user_struct, form_props],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![comp],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let types_rs = find_file(&proj, "src/types.rs");
    assert!(types_rs.contains("pub child: VNode,"));
    assert!(types_rs.contains("pub elem: VNode,"));
    assert!(types_rs.contains("pub style_obj: NativeStyle,"));
    assert!(types_rs.contains("pub on_ev: Callback<()>,"));

    let rs = find_file(&proj, "src/components/edge_cases.rs");
    assert!(rs.contains("Option<serde_json::Value>"));
    assert!(rs.contains("let dup_a: String = user.name.clone();"));
    assert!(rs.contains("let opt_name = maybe_user.as_ref().map(|__opt| __opt.name.clone());"));
    assert!(
        rs.contains("let opt_nick = maybe_user.as_ref().and_then(|__opt| __opt.nickname.clone());")
    );
    assert!(rs.contains(
        "maybe_user.as_ref().map(|__opt| __opt.name.clone()).unwrap_or_else(|| \"Anon\".to_string())"
    ));
    assert!(rs.contains("let handle_submit: Callback<()> = Callback::new({"));
    assert!(rs.contains(
        "set_count.update(move |__prev| { let prev = __prev.clone(); (prev + 1.0_f64) });"
    ));
    assert!(rs.contains("let mut arr: Vec<f64> = vec![1.0_f64];"));
    assert!(rs.contains("arr[0.0_f64 as usize] = 9.0_f64;"));
    assert!(rs.contains("let mut obj: User ="));
    assert!(rs.contains("obj.name = \"Ada\".to_string();"));
    assert!(rs.contains("factor.update(|v| *v *= 3.0_f64);"));
    assert!(rs.contains("factor.update(|v| *v /= 2.0_f64);"));
    assert!(rs.contains("factor.update(|v| *v %= 5.0_f64);"));
    assert!(rs.contains("/* uncaught throw: \"outside\".to_string() */"));
    assert!(rs.contains("return Err(anyhow::anyhow!(\"{}\", \"inside\".to_string()));"));
    assert!(rs.contains("res.json::<serde_json::Value>().unwrap_or_default()"));
    assert!(rs.contains("return data.clone();"));
    assert!(rs.contains("set_name.set(__val);"));

    // Dynamic class applied BEFORE static inline style and dynamic style.
    let style_pos = rs
        .find(".style(cx.style_classes(\"form\", \"cls\"))")
        .unwrap();
    let inline_pos = rs
        .find(".merge_style(NativeStyle { color: Some(Color::rgb(56, 189, 248))")
        .unwrap();
    let dyn_pos = rs
        .find("background_color: parse_color(&format!(\"{}\", \"#000\".to_string()))")
        .unwrap();
    assert!(style_pos < inline_pos && inline_pos < dyn_pos);
    assert!(rs.contains("border_color: parse_color(&format!(\"{}\", \"#fff\".to_string()))"));
    assert!(rs.contains("font_weight: match format!(\"{}\", 700.0_f64)"));
    assert!(rs.contains("display: match format!(\"{}\", \"flex\".to_string())"));
    assert!(rs.contains("cursor: match format!(\"{}\", \"pointer\".to_string())"));
    assert!(rs.contains("overflow_x: match format!(\"{}\", \"hidden\".to_string())"));
    assert!(rs.contains("overflow_y: match format!(\"{}\", \"hidden\".to_string())"));
    assert!(rs.contains("text_decoration_line_through: Some(format!(\"{}\", \"line-through\".to_string()).contains(\"line-through\"))"));
    assert!(rs.contains("text_decoration_underline: Some(format!(\"{}\", \"line-through\".to_string()).contains(\"underline\"))"));
}

#[test]
fn emits_js_builtins_and_string_array_methods() {
    let comp = ComponentIR {
        name: "Builtins".to_string(),
        source_file: "src/Builtins.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![],
        locals: vec![
            LocalBindingIR {
                name: "s".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::StringLit("hello world".to_string()),
            },
            LocalBindingIR {
                name: "arr".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::String))),
                init: ExprIR::ArrayLit(vec![SpreadItem::Item(ExprIR::StringLit("a".to_string()))]),
            },
            LocalBindingIR {
                name: "pi".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("Math".to_string())),
                    property: "PI".to_string(),
                },
            },
            LocalBindingIR {
                name: "m1".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("Math".to_string())),
                    method: "pow".to_string(),
                    args: vec![ExprIR::NumberLit(2.0), ExprIR::NumberLit(3.0)],
                },
            },
            LocalBindingIR {
                name: "m2".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("Math".to_string())),
                    method: "max".to_string(),
                    args: vec![
                        ExprIR::NumberLit(1.0),
                        ExprIR::NumberLit(5.0),
                        ExprIR::NumberLit(3.0),
                    ],
                },
            },
            LocalBindingIR {
                name: "j1".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("JSON".to_string())),
                    method: "stringify".to_string(),
                    args: vec![ExprIR::Ident("arr".to_string())],
                },
            },
            LocalBindingIR {
                name: "j2".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("JSON".to_string())),
                    method: "parse".to_string(),
                    args: vec![ExprIR::Ident("s".to_string())],
                },
            },
            LocalBindingIR {
                name: "r1".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "replace".to_string(),
                    args: vec![
                        ExprIR::StringLit("l".to_string()),
                        ExprIR::StringLit("L".to_string()),
                    ],
                },
            },
            LocalBindingIR {
                name: "r2".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "replaceAll".to_string(),
                    args: vec![
                        ExprIR::StringLit("l".to_string()),
                        ExprIR::StringLit("L".to_string()),
                    ],
                },
            },
            LocalBindingIR {
                name: "idxS".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "indexOf".to_string(),
                    args: vec![ExprIR::StringLit("w".to_string())],
                },
            },
            LocalBindingIR {
                name: "idxA".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("arr".to_string())),
                    method: "indexOf".to_string(),
                    args: vec![ExprIR::StringLit("a".to_string())],
                },
            },
            LocalBindingIR {
                name: "fi".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("arr".to_string())),
                    method: "findIndex".to_string(),
                    args: vec![ExprIR::ArrowFn {
                        params: vec![ParamIR {
                            name: "x".to_string(),
                            ty: None,
                            default_value: None,
                        }],
                        body: ArrowBody::Expr(Box::new(ExprIR::Binary {
                            op: BinaryOp::Eq,
                            left: Box::new(ExprIR::Ident("x".to_string())),
                            right: Box::new(ExprIR::StringLit("a".to_string())),
                        })),
                        is_async: false,
                    }],
                },
            },
            LocalBindingIR {
                name: "slS".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "slice".to_string(),
                    args: vec![ExprIR::NumberLit(0.0), ExprIR::NumberLit(5.0)],
                },
            },
            LocalBindingIR {
                name: "slA".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("arr".to_string())),
                    method: "slice".to_string(),
                    args: vec![ExprIR::NumberLit(1.0)],
                },
            },
        ],
        handlers: vec![HandlerIR {
            name: "logIt".to_string(),
            params: vec![],
            return_type: None,
            body: vec![
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("console".to_string())),
                    method: "log".to_string(),
                    args: vec![ExprIR::StringLit("hi".to_string()), ExprIR::NumberLit(1.0)],
                }),
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("console".to_string())),
                    method: "warn".to_string(),
                    args: vec![ExprIR::StringLit("w".to_string())],
                }),
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("console".to_string())),
                    method: "error".to_string(),
                    args: vec![ExprIR::StringLit("e".to_string())],
                }),
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("console".to_string())),
                    method: "log".to_string(),
                    args: vec![
                        ExprIR::StringLit("arr".to_string()),
                        ExprIR::Ident("arr".to_string()),
                    ],
                }),
            ],
            is_async: false,
        }],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Empty,
    };

    let app = AppIR {
        name: "builtins".to_string(),
        title: "Builtins".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "Builtins".to_string(),
        source_files: vec!["src/Builtins.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![comp],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate");
    let rs = find_file(&proj, "src/components/builtins.rs");
    assert!(rs.contains("std::f64::consts::PI"));
    assert!(rs.contains("(2.0_f64).powf(3.0_f64)"));
    assert!(rs.contains("(1.0_f64).max(5.0_f64).max(3.0_f64)"));
    assert!(rs.contains("serde_json::to_string(&arr).unwrap_or_default()"));
    assert!(rs.contains(
        "serde_json::from_str::<serde_json::Value>(s.as_str()).unwrap_or(serde_json::Value::Null)"
    ));
    assert!(rs.contains("s.replacen(\"l\", \"L\", 1)"));
    assert!(rs.contains("s.replace(\"l\", \"L\")"));
    assert!(rs.contains("s.find(\"w\").map(|i| i as f64).unwrap_or(-1.0_f64)"));
    assert!(rs.contains("arr.iter().position(|__item| __item.as_str() == \"a\")"));
    assert!(
        rs.contains("arr.iter().position(|__x| { let x = (*__x).clone(); (x.as_str() == \"a\") })")
    );
    assert!(rs.contains(
        "__s.chars().skip(__start).take(__end.saturating_sub(__start)).collect::<String>()"
    ));
    assert!(rs.contains("__slice_src[__start..].to_vec()"));
    assert!(rs.contains("println!(\"{} {}\", \"hi\".to_string(), 1.0_f64);"));
    assert!(rs.contains("eprintln!(\"{}\", \"w\".to_string());"));
    assert!(rs.contains("eprintln!(\"{}\", \"e\".to_string());"));
    assert!(rs.contains("println!(\"{} {:?}\", \"arr\".to_string(), arr);"));
}

#[test]
fn write_to_dir_skips_unchanged_files_and_prunes_stale_components() {
    let dir =
        std::env::temp_dir().join(format!("rusty_codegen_incremental_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let proj = GeneratedProject {
        files: vec![
            GeneratedFile {
                relative_path: "Cargo.toml".to_string(),
                content: "[package]\nname = \"demo\"\n".to_string(),
            },
            GeneratedFile {
                relative_path: "src/components/keep.rs".to_string(),
                content: "pub fn keep() {}\n".to_string(),
            },
        ],
        binary_files: vec![],
    };
    proj.write_to_dir(&dir).expect("initial write");

    let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let keep_path = dir.join("src/components/keep.rs");
    let cargo_path = dir.join("Cargo.toml");
    fs::File::options()
        .write(true)
        .open(&keep_path)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    fs::File::options()
        .write(true)
        .open(&cargo_path)
        .unwrap()
        .set_modified(old_time)
        .unwrap();

    let stale_rs = dir.join("src/components/stale.rs");
    let keep_txt = dir.join("src/components/notes.txt");
    fs::write(&stale_rs, "pub fn stale() {}\n").unwrap();
    fs::write(&keep_txt, "keep me").unwrap();

    // Re-writing unchanged content must preserve mtimes and prune only stale .rs files.
    proj.write_to_dir(&dir).expect("second write");
    assert_eq!(
        fs::metadata(&keep_path).unwrap().modified().unwrap(),
        old_time
    );
    assert_eq!(
        fs::metadata(&cargo_path).unwrap().modified().unwrap(),
        old_time
    );
    assert!(!stale_rs.exists(), "stale component .rs should be pruned");
    assert!(keep_txt.exists(), "non-.rs files should not be pruned");

    // Changing one file updates only that file.
    let updated = GeneratedProject {
        files: vec![
            GeneratedFile {
                relative_path: "Cargo.toml".to_string(),
                content: "[package]\nname = \"demo\"\nversion = \"0.2.0\"\n".to_string(),
            },
            GeneratedFile {
                relative_path: "src/components/keep.rs".to_string(),
                content: "pub fn keep() {}\n".to_string(),
            },
        ],
        binary_files: vec![],
    };
    updated.write_to_dir(&dir).expect("updated write");
    assert_eq!(
        fs::metadata(&keep_path).unwrap().modified().unwrap(),
        old_time
    );
    assert_ne!(
        fs::metadata(&cargo_path).unwrap().modified().unwrap(),
        old_time
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn emits_wave2_helpers_contexts_children_hooks_router_and_prunes_stale_files() {
    let dir = std::env::temp_dir().join(format!(
        "rusty_wave2_codegen_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);

    let card_comp = ComponentIR {
        name: "Card".to_string(),
        source_file: "src/Card.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![PropDef {
            name: "title".to_string(),
            rust_name: "title".to_string(),
            ty: TypeIR::String,
            optional: false,
            default_value: None,
        }],
        has_children: true,
        hooks: vec![],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            style: NativeStyle::default(),
            static_class: None,
            dynamic_class: None,
            dynamic_style: vec![],
            id_attr: None,
            key: None,
            attrs: vec![],
            events: vec![],
            children: vec![
                ViewNodeIR::ExprText(ExprIR::Ident("title".to_string())),
                ViewNodeIR::ExprText(ExprIR::Ident("children".to_string())),
            ],
        }),
    };

    let app_comp = ComponentIR {
        name: "App".to_string(),
        source_file: "src/App.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseReducer {
                state_var: "state".to_string(),
                dispatch_var: "dispatch".to_string(),
                reducer: ExprIR::Ident("myReducer".to_string()),
                initial: ExprIR::NumberLit(0.0),
                state_type: TypeIR::Number,
                action_type: TypeIR::Number,
            },
            HookIR::UseContext {
                var_name: "theme".to_string(),
                context_name: "ThemeContext".to_string(),
                value_type: TypeIR::String,
            },
            HookIR::UseId {
                var_name: "id".to_string(),
            },
            HookIR::UseSearchParams {
                params_var: "searchParams".to_string(),
                setter_var: Some("setSearchParams".to_string()),
            },
            HookIR::UseCallback {
                var_name: "cb".to_string(),
                params: vec![ParamIR {
                    name: "x".to_string(),
                    ty: Some(TypeIR::Number),
                    default_value: None,
                }],
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("dispatch".to_string())),
                    args: vec![ExprIR::Ident("x".to_string())],
                })],
                deps: vec![ExprIR::Ident("state".to_string())],
            },
            HookIR::UseLayoutEffect {
                body: vec![StmtIR::Let {
                    name: "_t".to_string(),
                    ty: None,
                    init: ExprIR::Ident("theme".to_string()),
                    mutable: false,
                }],
                deps: Some(vec![ExprIR::Ident("theme".to_string())]),
                is_async: false,
            },
            HookIR::UseEffect {
                body: vec![
                    StmtIR::Let {
                        name: "timer".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("setTimeout".to_string())),
                            args: vec![
                                ExprIR::ArrowFn {
                                    params: vec![],
                                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident("cb".to_string())),
                                        args: vec![ExprIR::NumberLit(1.0)],
                                    })),
                                    is_async: false,
                                },
                                ExprIR::NumberLit(50.0),
                            ],
                        },
                        mutable: false,
                    },
                    StmtIR::Return(Some(ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Block(vec![StmtIR::Expr(ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("clearTimeout".to_string())),
                            args: vec![ExprIR::Ident("timer".to_string())],
                        })]),
                        is_async: false,
                    })),
                ],
                deps: Some(vec![]),
                is_async: false,
            },
        ],
        locals: vec![
            LocalBindingIR {
                name: "cls".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("clsx".to_string())),
                    args: vec![
                        ExprIR::StringLit("flex".to_string()),
                        ExprIR::Binary {
                            op: BinaryOp::And,
                            left: Box::new(ExprIR::Binary {
                                op: BinaryOp::Gt,
                                left: Box::new(ExprIR::Ident("state".to_string())),
                                right: Box::new(ExprIR::NumberLit(0.0)),
                            }),
                            right: Box::new(ExprIR::StringLit("gap-2".to_string())),
                        },
                    ],
                },
            },
            LocalBindingIR {
                name: "w".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::StringLit("100%".to_string()),
            },
        ],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::ContextProvider {
            context_name: "ThemeContext".to_string(),
            value: ExprIR::StringLit("light".to_string()),
            children: vec![ViewNodeIR::Element(ElementNode {
                tag: "div".to_string(),
                style: NativeStyle::default(),
                static_class: None,
                dynamic_class: Some(ExprIR::Ident("cls".to_string())),
                dynamic_style: vec![
                    ("width".to_string(), ExprIR::Ident("w".to_string())),
                    ("marginTop".to_string(), ExprIR::NumberLit(12.0)),
                ],
                id_attr: Some("hero".to_string()),
                key: None,
                attrs: vec![(
                    "tabIndex".to_string(),
                    AttrValue::Dynamic(ExprIR::NumberLit(0.0)),
                )],
                events: vec![
                    EventBinding {
                        event: EventKind::KeyUp,
                        handler: ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "e".to_string(),
                                ty: None,
                                default_value: None,
                            }],
                            body: ArrowBody::Block(vec![StmtIR::If {
                                test: ExprIR::Binary {
                                    op: BinaryOp::Eq,
                                    left: Box::new(ExprIR::EventKey),
                                    right: Box::new(ExprIR::StringLit("Enter".to_string())),
                                },
                                consequent: vec![StmtIR::Expr(ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("cb".to_string())),
                                    args: vec![ExprIR::NumberLit(1.0)],
                                })],
                                alternate: None,
                            }]),
                            is_async: false,
                        },
                    },
                    EventBinding {
                        event: EventKind::Focus,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                    },
                    EventBinding {
                        event: EventKind::Blur,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                    },
                    EventBinding {
                        event: EventKind::MouseEnter,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                    },
                    EventBinding {
                        event: EventKind::MouseLeave,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                    },
                    EventBinding {
                        event: EventKind::Scroll,
                        handler: ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                    },
                ],
                children: vec![
                    ViewNodeIR::Element(ElementNode {
                        tag: "input".to_string(),
                        style: NativeStyle::default(),
                        static_class: None,
                        dynamic_class: None,
                        dynamic_style: vec![],
                        id_attr: None,
                        key: None,
                        attrs: vec![
                            (
                                "type".to_string(),
                                AttrValue::Static("checkbox".to_string()),
                            ),
                            ("checked".to_string(), AttrValue::Bool(true)),
                        ],
                        events: vec![EventBinding {
                            event: EventKind::Change,
                            handler: ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "e".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("cb".to_string())),
                                    args: vec![ExprIR::Conditional {
                                        test: Box::new(ExprIR::EventTargetChecked),
                                        consequent: Box::new(ExprIR::NumberLit(1.0)),
                                        alternate: Box::new(ExprIR::NumberLit(0.0)),
                                    }],
                                })),
                                is_async: false,
                            },
                        }],
                        children: vec![],
                    }),
                    ViewNodeIR::ComponentCall {
                        name: "Card".to_string(),
                        props: vec![(
                            "title".to_string(),
                            ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("formatPrice".to_string())),
                                args: vec![ExprIR::Ident("state".to_string())],
                            },
                        )],
                        children: vec![ViewNodeIR::Text("inner".to_string())],
                        key: None,
                    },
                    ViewNodeIR::NavLink {
                        to: ExprIR::StringLit("/about".to_string()),
                        style: NativeStyle::default(),
                        active_style: None,
                        dynamic_class: None,
                        dynamic_style: vec![],
                        children: vec![ViewNodeIR::Text("About".to_string())],
                    },
                    ViewNodeIR::Navigate {
                        to: ExprIR::StringLit("/home".to_string()),
                        replace: true,
                    },
                    ViewNodeIR::Routes {
                        routes: vec![RouteNode {
                            path: "/".to_string(),
                            element: Box::new(ViewNodeIR::Outlet),
                            children: vec![RouteNode {
                                path: String::new(),
                                element: Box::new(ViewNodeIR::Text("Home".to_string())),
                                children: vec![],
                                index: true,
                            }],
                            index: false,
                        }],
                    },
                ],
            })],
        },
    };

    let app = AppIR {
        name: "wave2-app".to_string(),
        title: "Wave 2 App".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "formatPrice".to_string(),
            params: vec![ParamIR {
                name: "n".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            }],
            return_type: Some(TypeIR::String),
            body: vec![StmtIR::Return(Some(ExprIR::Template(vec![
                TemplatePart::Literal("$".to_string()),
                TemplatePart::Expr(ExprIR::Ident("n".to_string())),
            ])))],
            is_async: false,
            takes_cx: false,
        }],
        contexts: vec![ContextDefIR {
            name: "ThemeContext".to_string(),
            value_type: TypeIR::String,
            default_value: ExprIR::StringLit("dark".to_string()),
        }],
        shaders: vec![],
        assets: vec![],
        components: vec![app_comp, card_comp],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate wave2 project");

    let helpers_rs = find_file(&proj, "src/helpers.rs");
    assert!(helpers_rs.contains("pub fn format_price(n: f64) -> String"));

    let contexts_rs = find_file(&proj, "src/contexts.rs");
    assert!(contexts_rs.contains("pub fn default_theme_context() -> String"));

    let lib_rs = find_file(&proj, "src/lib.rs");
    assert!(lib_rs.contains("pub mod helpers;"));
    assert!(lib_rs.contains("pub mod contexts;"));

    let types_rs = find_file(&proj, "src/types.rs");
    assert!(types_rs.contains("pub children: Vec<VNode>,"));

    let card_rs = find_file(&proj, "src/components/card.rs");
    assert!(card_rs.contains("let children = props.children;"));
    assert!(card_rs.contains("fragment(children.clone())"));

    let app_rs = find_file(&proj, "src/components/app.rs");
    assert!(app_rs.contains("use crate::helpers::*;"));
    assert!(app_rs.contains("use crate::contexts::*;"));
    assert!(app_rs.contains("cx.use_reducer("));
    assert!(app_rs.contains(
        "cx.use_context::<String>(\"ThemeContext\", crate::contexts::default_theme_context())"
    ));
    assert!(app_rs.contains("let id: String = cx.use_id();"));
    assert!(app_rs.contains("cx.use_search_params()"));
    assert!(app_rs.contains("cx.use_callback_deps("));
    assert!(app_rs.contains("cx.use_layout_effect("));
    assert!(app_rs.contains("Some(Box::new("));
    assert!(app_rs.contains("rusty_runtime::timers::set_timeout("));
    assert!(app_rs.contains("rusty_runtime::timers::clear_timer("));
    assert!(app_rs.contains("clsx(&["));
    assert!(app_rs.contains("cx.style_classes_with_id(\"div\", Some(\"hero\"),"));
    assert!(app_rs.contains("merge_dynamic_style(NativeStyle::default(), &[(\"width\", format!(\"{}\", w)), (\"marginTop\", format!(\"{}\", 12.0_f64))])"));
    assert!(app_rs.contains(".tab_index((0.0_f64) as i32)"));
    assert!(app_rs.contains(".checked(true)"));
    assert!(app_rs.contains(".on_change_checked("));
    assert!(app_rs.contains(".on_key_up("));
    assert!(app_rs.contains(".on_focus("));
    assert!(app_rs.contains(".on_blur("));
    assert!(app_rs.contains(".on_mouse_enter("));
    assert!(app_rs.contains(".on_mouse_leave("));
    assert!(app_rs.contains(".on_scroll(move |__sx: f32, __sy: f32| {"));
    assert!(app_rs.contains("crate::helpers::format_price(state)"));
    assert!(app_rs.contains("children: vec!["));
    assert!(app_rs.contains("cx.provide_context(\"ThemeContext\""));
    assert!(app_rs.contains("nav_link(cx, \"/about\""));
    assert!(app_rs.contains("navigate(cx, \"/home\", true)"));
    assert!(app_rs.contains("route_with_children(\"/\""));
    assert!(app_rs.contains("outlet(cx)"));

    // Prune stale optional top-level src/{shaders,helpers,contexts}.rs.
    let out_dir = dir.join("out");
    fs::create_dir_all(out_dir.join("src")).unwrap();
    fs::write(out_dir.join("src/shaders.rs"), "// stale\n").unwrap();
    fs::write(out_dir.join("src/helpers.rs"), "// stale\n").unwrap();
    fs::write(out_dir.join("src/contexts.rs"), "// stale\n").unwrap();
    let minimal = GeneratedProject {
        files: vec![GeneratedFile {
            relative_path: "Cargo.toml".to_string(),
            content: "[package]\nname = \"min\"\n".to_string(),
        }],
        binary_files: vec![],
    };
    minimal.write_to_dir(&out_dir).expect("write minimal");
    assert!(!out_dir.join("src/shaders.rs").exists());
    assert!(!out_dir.join("src/helpers.rs").exists());
    assert!(!out_dir.join("src/contexts.rs").exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn emits_wave2_control_flow_operators_builtins_storage_timers_and_fetch_headers() {
    let bin = |op, l, r| ExprIR::Binary {
        op,
        left: Box::new(l),
        right: Box::new(r),
    };
    let id = |s: &str| ExprIR::Ident(s.to_string());
    let num = ExprIR::NumberLit;
    let s = |v: &str| ExprIR::StringLit(v.to_string());
    let mc = |recv, method: &str, args| ExprIR::MethodCall {
        receiver: Box::new(recv),
        method: method.to_string(),
        args,
    };

    let helper = HelperFnIR {
        name: "compute".to_string(),
        params: vec![
            ParamIR {
                name: "items".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                default_value: None,
            },
            ParamIR {
                name: "s".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            },
            ParamIR {
                name: "raw".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            },
            ParamIR {
                name: "map".to_string(),
                ty: Some(TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::String),
                )),
                default_value: None,
            },
        ],
        return_type: Some(TypeIR::String),
        is_async: true,
        takes_cx: false,
        body: vec![
            StmtIR::Let {
                name: "n".to_string(),
                ty: Some(TypeIR::Number),
                init: bin(BinaryOp::Pow, num(2.0), num(3.0)),
                mutable: true,
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::Assign,
                value: bin(
                    BinaryOp::BitOr,
                    bin(BinaryOp::BitAnd, id("n"), num(7.0)),
                    bin(BinaryOp::BitXor, num(1.0), num(2.0)),
                ),
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::Assign,
                value: bin(
                    BinaryOp::Shr,
                    bin(BinaryOp::Shl, id("n"), num(1.0)),
                    num(1.0),
                ),
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::Assign,
                value: bin(BinaryOp::UShr, id("n"), num(1.0)),
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::Assign,
                value: ExprIR::Unary {
                    op: UnaryOp::BitNot,
                    operand: Box::new(id("n")),
                },
            },
            StmtIR::Let {
                name: "opt".to_string(),
                ty: Some(TypeIR::Option(Box::new(TypeIR::Number))),
                init: ExprIR::NullLit,
                mutable: true,
            },
            StmtIR::Assign {
                target: id("opt"),
                op: AssignOp::NullishAssign,
                value: num(5.0),
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::OrAssign,
                value: num(1.0),
            },
            StmtIR::Assign {
                target: id("n"),
                op: AssignOp::AndAssign,
                value: num(2.0),
            },
            StmtIR::Let {
                name: "fallback".to_string(),
                ty: None,
                init: bin(BinaryOp::Or, id("s"), s("Fallback")),
                mutable: false,
            },
            StmtIR::Let {
                name: "fromRaw".to_string(),
                ty: None,
                init: bin(BinaryOp::NullishCoalesce, id("raw"), s("Default")),
                mutable: false,
            },
            StmtIR::Let {
                name: "kind".to_string(),
                ty: None,
                init: ExprIR::Unary {
                    op: UnaryOp::TypeOf,
                    operand: Box::new(id("n")),
                },
                mutable: false,
            },
            StmtIR::Expr(mc(id("Date"), "now", vec![])),
            StmtIR::Expr(mc(id("Math"), "random", vec![])),
            StmtIR::Expr(mc(id("Number"), "isNaN", vec![id("n")])),
            StmtIR::Expr(mc(id("Number"), "isFinite", vec![id("n")])),
            StmtIR::Expr(ExprIR::Call {
                callee: Box::new(id("parseInt")),
                args: vec![s("ff"), num(16.0)],
            }),
            StmtIR::Expr(mc(id("Array"), "isArray", vec![id("raw")])),
            StmtIR::Expr(mc(id("Object"), "keys", vec![id("map")])),
            StmtIR::Expr(mc(id("Object"), "values", vec![id("map")])),
            StmtIR::Expr(mc(id("Object"), "entries", vec![id("map")])),
            StmtIR::Expr(mc(id("localStorage"), "getItem", vec![s("k")])),
            StmtIR::Expr(mc(id("localStorage"), "setItem", vec![s("k"), s("v")])),
            StmtIR::Expr(mc(id("localStorage"), "removeItem", vec![s("k")])),
            StmtIR::Expr(mc(id("localStorage"), "clear", vec![])),
            StmtIR::Let {
                name: "tid".to_string(),
                ty: None,
                init: ExprIR::Call {
                    callee: Box::new(id("setInterval")),
                    args: vec![
                        ExprIR::ArrowFn {
                            params: vec![],
                            body: ArrowBody::Block(vec![]),
                            is_async: false,
                        },
                        num(250.0),
                    ],
                },
                mutable: false,
            },
            StmtIR::Expr(ExprIR::Call {
                callee: Box::new(id("clearInterval")),
                args: vec![id("tid")],
            }),
            StmtIR::Expr(mc(
                id("items"),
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
                        body: ArrowBody::Expr(Box::new(bin(BinaryOp::Add, id("acc"), id("x")))),
                        is_async: false,
                    },
                    num(0.0),
                ],
            )),
            StmtIR::Expr(mc(
                id("items"),
                "map",
                vec![ExprIR::ArrowFn {
                    params: vec![
                        ParamIR {
                            name: "item".to_string(),
                            ty: None,
                            default_value: None,
                        },
                        ParamIR {
                            name: "idx".to_string(),
                            ty: None,
                            default_value: None,
                        },
                    ],
                    body: ArrowBody::Expr(Box::new(bin(BinaryOp::Add, id("item"), id("idx")))),
                    is_async: false,
                }],
            )),
            StmtIR::Expr(mc(
                id("items"),
                "forEach",
                vec![ExprIR::ArrowFn {
                    params: vec![
                        ParamIR {
                            name: "item".to_string(),
                            ty: None,
                            default_value: None,
                        },
                        ParamIR {
                            name: "idx".to_string(),
                            ty: None,
                            default_value: None,
                        },
                    ],
                    body: ArrowBody::Expr(Box::new(bin(BinaryOp::Add, id("item"), id("idx")))),
                    is_async: false,
                }],
            )),
            StmtIR::Expr(mc(id("items"), "flat", vec![])),
            StmtIR::Expr(mc(
                id("items"),
                "flatMap",
                vec![ExprIR::ArrowFn {
                    params: vec![ParamIR {
                        name: "x".to_string(),
                        ty: None,
                        default_value: None,
                    }],
                    body: ArrowBody::Expr(Box::new(ExprIR::ArrayLit(vec![SpreadItem::Item(id(
                        "x",
                    ))]))),
                    is_async: false,
                }],
            )),
            StmtIR::Expr(mc(
                id("items"),
                "sort",
                vec![ExprIR::ArrowFn {
                    params: vec![
                        ParamIR {
                            name: "a".to_string(),
                            ty: None,
                            default_value: None,
                        },
                        ParamIR {
                            name: "b".to_string(),
                            ty: None,
                            default_value: None,
                        },
                    ],
                    body: ArrowBody::Expr(Box::new(bin(BinaryOp::Sub, id("a"), id("b")))),
                    is_async: false,
                }],
            )),
            StmtIR::Expr(mc(id("items"), "reverse", vec![])),
            StmtIR::Expr(mc(
                id("items"),
                "concat",
                vec![ExprIR::ArrayLit(vec![SpreadItem::Item(num(1.0))])],
            )),
            StmtIR::Expr(mc(id("items"), "pop", vec![])),
            StmtIR::Expr(mc(id("items"), "shift", vec![])),
            StmtIR::Expr(mc(id("items"), "unshift", vec![num(1.0)])),
            StmtIR::Expr(mc(id("items"), "at", vec![num(-1.0)])),
            StmtIR::Expr(mc(id("s"), "lastIndexOf", vec![s("a")])),
            StmtIR::Expr(mc(id("s"), "substring", vec![num(0.0), num(2.0)])),
            StmtIR::Expr(mc(id("s"), "charAt", vec![num(0.0)])),
            StmtIR::Expr(mc(id("s"), "padStart", vec![num(4.0), s("0")])),
            StmtIR::Expr(mc(id("s"), "padEnd", vec![num(4.0), s("0")])),
            StmtIR::Expr(mc(id("s"), "repeat", vec![num(2.0)])),
            StmtIR::Expr(mc(id("s"), "localeCompare", vec![s("b")])),
            StmtIR::While {
                test: bin(BinaryOp::Gt, id("n"), num(10.0)),
                body: vec![
                    StmtIR::If {
                        test: bin(BinaryOp::Eq, id("n"), num(11.0)),
                        consequent: vec![StmtIR::Continue],
                        alternate: None,
                    },
                    StmtIR::Break,
                ],
            },
            StmtIR::For {
                init: Some(Box::new(StmtIR::Let {
                    name: "i".to_string(),
                    ty: Some(TypeIR::Number),
                    init: num(0.0),
                    mutable: true,
                })),
                test: Some(bin(BinaryOp::Lt, id("i"), num(2.0))),
                update: Some(Box::new(StmtIR::Assign {
                    target: id("i"),
                    op: AssignOp::AddAssign,
                    value: num(1.0),
                })),
                body: vec![StmtIR::Assign {
                    target: id("n"),
                    op: AssignOp::AddAssign,
                    value: id("i"),
                }],
            },
            StmtIR::ForOf {
                binding: "x".to_string(),
                iterable: id("items"),
                body: vec![StmtIR::Assign {
                    target: id("n"),
                    op: AssignOp::AddAssign,
                    value: id("x"),
                }],
            },
            StmtIR::Switch {
                discriminant: id("s"),
                cases: vec![
                    SwitchCaseIR {
                        test: Some(s("a")),
                        body: vec![
                            StmtIR::Assign {
                                target: id("n"),
                                op: AssignOp::Assign,
                                value: num(1.0),
                            },
                            StmtIR::Break,
                        ],
                    },
                    SwitchCaseIR {
                        test: None,
                        body: vec![StmtIR::Assign {
                            target: id("n"),
                            op: AssignOp::Assign,
                            value: num(0.0),
                        }],
                    },
                ],
            },
            StmtIR::TryCatch {
                try_body: vec![StmtIR::Expr(ExprIR::Await(Box::new(ExprIR::Fetch {
                    url: Box::new(s("/api")),
                    method: Some("POST".to_string()),
                    headers: Some(Box::new(ExprIR::ObjectLit {
                        type_hint: None,
                        spread: None,
                        extra_spreads: vec![],
                        computed_fields: vec![],
                        fields: vec![ObjectFieldIR {
                            key: "X-Key".to_string(),
                            value: s("secret"),
                        }],
                    })),
                    body: Some(Box::new(s("{}"))),
                })))],
                catch_param: Some("err".to_string()),
                catch_body: vec![StmtIR::Expr(mc(
                    id("console"),
                    "error",
                    vec![ExprIR::Member {
                        object: Box::new(id("err")),
                        property: "message".to_string(),
                    }],
                ))],
                finally_body: vec![],
            },
            StmtIR::Return(Some(id("fallback"))),
        ],
    };

    let app = AppIR {
        name: "wave2-ops".to_string(),
        title: "Wave 2 Ops".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Empty,
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate wave2 ops");
    let helpers = find_file(&proj, "src/helpers.rs");

    for expected in [
        ".powf(",
        "as i64 &",
        "as i64 |",
        "as i64 ^",
        "<<",
        ">>",
        "as u32",
        "!(",
        "if opt.is_none()",
        "let __lhs =",
        "__nv.is_null()",
        "js_typeof(&",
        "now_ms()",
        "math_random()",
        ".is_nan()",
        ".is_finite()",
        "i64::from_str_radix(",
        ".is_array()",
        ".keys().cloned().collect::<Vec<_>>()",
        ".values().cloned().collect::<Vec<_>>()",
        ".iter().map(|(__k, __v)|",
        "rusty_runtime::storage::get_item(\"k\")",
        "rusty_runtime::storage::set_item(\"k\"",
        "rusty_runtime::storage::remove_item(\"k\")",
        "rusty_runtime::storage::clear()",
        "rusty_runtime::timers::set_interval(",
        "rusty_runtime::timers::clear_timer(",
        ".fold(",
        ".enumerate()",
        ".flat_map(",
        ".sort_by(",
        ".reverse()",
        ".extend(",
        ".pop()",
        ".remove(0)",
        ".insert(0,",
        ".rfind(",
        ".chars().skip(",
        ".chars().nth(",
        ".repeat(",
        ".cmp(",
        "while ",
        "for __x in",
        "match s.as_str()",
        "continue;",
        "break;",
        "headers: HashMap::from([(\"X-Key\".to_string()",
        "let err = JsError { message: __err.to_string() };",
        "err.message.clone()",
    ] {
        assert!(
            helpers.contains(expected),
            "expected `{expected}` in generated helpers.rs:\n{helpers}"
        );
    }
}

#[test]
fn emits_wave_b_hooks_events_clsx_map_jsx_props_multi_spread_css_attr_and_binary_assets() {
    let dir = std::env::temp_dir().join(format!("rusty_codegen_wave_b_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let asset_src = dir.join("logo.png");
    let asset_bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    fs::write(&asset_src, &asset_bytes).unwrap();

    let mut stylesheet = CssStylesheet::default();
    stylesheet.rules.push(rusty_style::CssRule {
        segments: vec![(
            rusty_style::CssSelectorPart {
                tag: None,
                id: None,
                classes: vec!["button_module__card".to_string()],
                pseudo: None,
            },
            None,
        )],
        style: NativeStyle::default(),
        specificity: (0, 1, 0),
    });

    let use_counter = HelperFnIR {
        name: "useCounter".to_string(),
        params: vec![ParamIR {
            name: "initial".to_string(),
            ty: Some(TypeIR::Number),
            default_value: None,
        }],
        return_type: Some(TypeIR::Number),
        body: vec![
            StmtIR::Let {
                name: "__rusty_hook_0".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("__rusty_hook_use_state".to_string())),
                    args: vec![ExprIR::Ident("initial".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "count".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("__rusty_hook_0".to_string())),
                    property: "0".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "setCount".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("__rusty_hook_0".to_string())),
                    property: "1".to_string(),
                },
                mutable: false,
            },
            StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("setCount".to_string())),
                args: vec![ExprIR::ArrowFn {
                    params: vec![ParamIR {
                        name: "prev".to_string(),
                        ty: Some(TypeIR::Number),
                        default_value: None,
                    }],
                    body: ArrowBody::Block(vec![
                        StmtIR::Let {
                            name: "next".to_string(),
                            ty: Some(TypeIR::Number),
                            init: ExprIR::Binary {
                                op: BinaryOp::Add,
                                left: Box::new(ExprIR::Ident("prev".to_string())),
                                right: Box::new(ExprIR::NumberLit(1.0)),
                            },
                            mutable: false,
                        },
                        StmtIR::Return(Some(ExprIR::Ident("next".to_string()))),
                    ]),
                    is_async: false,
                }],
            }),
            StmtIR::Return(Some(ExprIR::Ident("count".to_string()))),
        ],
        is_async: false,
        takes_cx: true,
    };

    let card_comp = ComponentIR {
        name: "Card".to_string(),
        source_file: "src/Card.tsx".to_string(),
        exported: true,
        is_default_export: false,
        props: vec![PropDef {
            name: "header".to_string(),
            rust_name: "header".to_string(),
            ty: TypeIR::Named("ReactNode".to_string()),
            optional: true,
            default_value: None,
        }],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Empty,
    };

    let app_comp = ComponentIR {
        name: "App".to_string(),
        source_file: "src/App.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![
            HookIR::UseTransition {
                is_pending_var: "isPending".to_string(),
                start_var: "startTransition".to_string(),
            },
            HookIR::UseDeferredValue {
                var_name: "deferred".to_string(),
                value: ExprIR::StringLit("q".to_string()),
                value_type: TypeIR::String,
            },
        ],
        locals: vec![
            LocalBindingIR {
                name: "count".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("useCounter".to_string())),
                    args: vec![ExprIR::NumberLit(0.0)],
                },
            },
            LocalBindingIR {
                name: "mapCls".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("clsx".to_string())),
                    args: vec![ExprIR::ObjectLit {
                        type_hint: None,
                        spread: None,
                        extra_spreads: vec![],
                        fields: vec![
                            ObjectFieldIR {
                                key: "bg-blue-500".to_string(),
                                value: ExprIR::BoolLit(true),
                            },
                            ObjectFieldIR {
                                key: "opacity-50".to_string(),
                                value: ExprIR::Ident("isPending".to_string()),
                            },
                        ],
                        computed_fields: vec![],
                    }],
                },
            },
            LocalBindingIR {
                name: "mergedCls".to_string(),
                ty: Some(TypeIR::String),
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("twMerge".to_string())),
                    args: vec![
                        ExprIR::StringLit("base".to_string()),
                        ExprIR::ObjectLit {
                            type_hint: None,
                            spread: None,
                            extra_spreads: vec![],
                            fields: vec![ObjectFieldIR {
                                key: "p-4".to_string(),
                                value: ExprIR::BoolLit(true),
                            }],
                            computed_fields: vec![],
                        },
                    ],
                },
            },
            LocalBindingIR {
                name: "filtered".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::ArrayLit(vec![
                        SpreadItem::Item(ExprIR::StringLit("a".to_string())),
                        SpreadItem::Item(ExprIR::StringLit(String::new())),
                    ])),
                    method: "filter".to_string(),
                    args: vec![ExprIR::Ident("Boolean".to_string())],
                },
            },
            LocalBindingIR {
                name: "mergedObj".to_string(),
                ty: Some(TypeIR::JsonValue),
                init: ExprIR::ObjectLit {
                    type_hint: None,
                    spread: Some(Box::new(ExprIR::Ident("a".to_string()))),
                    extra_spreads: vec![ExprIR::Ident("b".to_string())],
                    fields: vec![ObjectFieldIR {
                        key: "c".to_string(),
                        value: ExprIR::NullLit,
                    }],
                    computed_fields: vec![(
                        ExprIR::StringLit("k".to_string()),
                        ExprIR::NumberLit(42.0),
                    )],
                },
            },
        ],
        handlers: vec![],
        body_order: vec![],
        native_directives: vec![],
        body: ViewNodeIR::Element(ElementNode {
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
                    handler: ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Expr(Box::new(ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("startTransition".to_string())),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![],
                                body: ArrowBody::Block(vec![]),
                                is_async: false,
                            }],
                        })),
                        is_async: false,
                    },
                },
                EventBinding {
                    event: EventKind::MouseDown,
                    handler: ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Block(vec![]),
                        is_async: false,
                    },
                },
                EventBinding {
                    event: EventKind::MouseUp,
                    handler: ExprIR::ArrowFn {
                        params: vec![],
                        body: ArrowBody::Block(vec![]),
                        is_async: false,
                    },
                },
                EventBinding {
                    event: EventKind::Scroll,
                    handler: ExprIR::ArrowFn {
                        params: vec![
                            ParamIR {
                                name: "sx".to_string(),
                                ty: None,
                                default_value: None,
                            },
                            ParamIR {
                                name: "sy".to_string(),
                                ty: None,
                                default_value: None,
                            },
                        ],
                        body: ArrowBody::Block(vec![]),
                        is_async: false,
                    },
                },
            ],
            children: vec![ViewNodeIR::ComponentCall {
                name: "Card".to_string(),
                props: vec![(
                    "header".to_string(),
                    ExprIR::Jsx(Box::new(ViewNodeIR::Text("Hello".to_string()))),
                )],
                children: vec![],
                key: None,
            }],
        }),
    };

    let app = AppIR {
        name: "wave-b-app".to_string(),
        title: "Wave B App".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![use_counter],
        contexts: vec![],
        shaders: vec![],
        assets: vec![rusty_ir::AssetIR {
            import_path: "./logo.png".to_string(),
            relative_dest: "assets/logo.png".to_string(),
            source_path: asset_src.to_string_lossy().to_string(),
        }],
        components: vec![app_comp, card_comp],
        routes: vec![],
        modules: vec![],
        stylesheet,
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate wave b");

    let helpers_rs = find_file(&proj, "src/helpers.rs");
    assert!(helpers_rs.contains("pub fn use_counter(cx: &mut Cx, initial: f64) -> f64"));
    assert!(
        helpers_rs.contains(
            "let (count, set_count): (f64, StateSetter<f64>) = cx.use_state(|| initial);"
        )
    );
    assert!(
        helpers_rs.contains(
            "set_count.update(move |__prev| { let prev = __prev.clone(); { let next: f64 = (prev + 1.0_f64); next } })"
        ),
        "unexpected helpers.rs:\n{helpers_rs}"
    );

    let app_rs = find_file(&proj, "src/components/app.rs");
    assert!(app_rs.contains("let (is_pending, start_transition) = cx.use_transition();"));
    assert!(app_rs.contains("let deferred: String = cx.use_deferred_value(\"q\".to_string());"));
    assert!(app_rs.contains("crate::helpers::use_counter(cx, 0.0_f64)"));
    assert!(app_rs.contains("clsx_map(&[(\"bg-blue-500\", true), (\"opacity-50\", is_pending)])"));
    assert!(app_rs.contains(
        "join_classes(&[format!(\"{}\", \"base\".to_string()), clsx_map(&[(\"p-4\", true)])])"
    ));
    assert!(app_rs.contains(".iter().filter(|__x| { let __s = format!(\"{}\", __x); !__s.is_empty() && __s != \"false\" && __s != \"0\" }).cloned().collect::<Vec<_>>()"));
    assert!(app_rs.contains("let mut __map = serde_json::Map::new();"));
    assert!(app_rs.contains("serde_json::Value::Null"));
    assert!(app_rs.contains(".attr(\"class\", \"button_module__card\")"));
    assert!(app_rs.contains("start_transition.call(Arc::new(move || {  }))"));
    assert!(app_rs.contains(".on_double_click("));
    assert!(app_rs.contains(".on_mouse_down("));
    assert!(app_rs.contains(".on_mouse_up("));
    assert!(app_rs.contains(
        ".on_scroll(move |__sx: f32, __sy: f32| { let sx = __sx as f64; let sy = __sy as f64; })"
    ));
    assert!(app_rs.contains("let __props = CardProps { header: Some("));

    // Verify binary asset writing (and incremental skipping).
    let out_dir = dir.join("out");
    proj.write_to_dir(&out_dir).expect("write wave b project");
    let copied = out_dir.join("assets/logo.png");
    assert_eq!(fs::read(&copied).unwrap(), asset_bytes);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn emits_wave3a_js_language_features_and_spread_without_unimplemented() {
    let helper = HelperFnIR {
        name: "combine".to_string(),
        is_async: false,
        takes_cx: false,
        params: vec![
            ParamIR {
                name: "a".to_string(),
                ty: Some(TypeIR::Number),
                default_value: None,
            },
            ParamIR {
                name: "b".to_string(),
                ty: Some(TypeIR::Number),
                default_value: Some(ExprIR::NumberLit(10.0)),
            },
        ],
        return_type: Some(TypeIR::Number),
        body: vec![StmtIR::Return(Some(ExprIR::Binary {
            op: BinaryOp::Add,
            left: Box::new(ExprIR::Ident("a".to_string())),
            right: Box::new(ExprIR::Ident("b".to_string())),
        }))],
    };

    let base_cls = ClassDefIR {
        name: "BaseNode".to_string(),
        exported: true,
        super_class: None,
        fields: vec![ClassFieldIR {
            name: "geometryId".to_string(),
            rust_name: "geometry_id".to_string(),
            ty: TypeIR::Number,
            initial: Some(ExprIR::NumberLit(0.0)),
        }],
        constructor_params: vec![ParamIR {
            name: "start".to_string(),
            ty: Some(TypeIR::Number),
            default_value: None,
        }],
        constructor_body: vec![StmtIR::Assign {
            target: ExprIR::Member {
                object: Box::new(ExprIR::Ident("this".to_string())),
                property: "geometryId".to_string(),
            },
            op: AssignOp::Assign,
            value: ExprIR::Ident("start".to_string()),
        }],
        methods: vec![
            ClassMethodIR {
                name: "label".to_string(),
                is_async: false,
                params: vec![],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(ExprIR::StringLit("base".to_string())))],
            },
            ClassMethodIR {
                name: "inheritedOnly".to_string(),
                is_async: false,
                params: vec![ParamIR {
                    name: "n".to_string(),
                    ty: Some(TypeIR::Number),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(ExprIR::Binary {
                    op: BinaryOp::Add,
                    left: Box::new(ExprIR::Ident("n".to_string())),
                    right: Box::new(ExprIR::NumberLit(1.0)),
                }))],
            },
        ],
    };

    let child_cls = ClassDefIR {
        name: "ChildNode".to_string(),
        exported: true,
        super_class: Some("BaseNode".to_string()),
        fields: vec![ClassFieldIR {
            name: "tag".to_string(),
            rust_name: "tag".to_string(),
            ty: TypeIR::String,
            initial: Some(ExprIR::StringLit("c".to_string())),
        }],
        constructor_params: vec![ParamIR {
            name: "start".to_string(),
            ty: Some(TypeIR::Number),
            default_value: None,
        }],
        constructor_body: vec![StmtIR::Expr(ExprIR::SuperCall(vec![ExprIR::Ident(
            "start".to_string(),
        )]))],
        methods: vec![
            ClassMethodIR {
                name: "nextId".to_string(),
                is_async: false,
                params: vec![],
                return_type: Some(TypeIR::Number),
                body: vec![StmtIR::Return(Some(ExprIR::Update {
                    target: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("this".to_string())),
                        property: "geometryId".to_string(),
                    }),
                    op: UpdateOp::Inc,
                    prefix: true,
                }))],
            },
            ClassMethodIR {
                name: "label".to_string(),
                is_async: false,
                params: vec![],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("super".to_string())),
                    method: "label".to_string(),
                    args: vec![],
                }))],
            },
        ],
    };

    let event_cls = ClassDefIR {
        name: "Bus".to_string(),
        exported: true,
        super_class: Some("EventTarget".to_string()),
        fields: vec![],
        constructor_params: vec![],
        constructor_body: vec![StmtIR::Expr(ExprIR::SuperCall(vec![]))],
        methods: vec![],
    };

    let test_fn = HelperFnIR {
        name: "exerciseJs".to_string(),
        is_async: false,
        takes_cx: false,
        params: vec![
            ParamIR {
                name: "s".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            },
            ParamIR {
                name: "xs".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                default_value: None,
            },
            ParamIR {
                name: "dict".to_string(),
                ty: Some(TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::Number),
                )),
                default_value: None,
            },
            ParamIR {
                name: "raw".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            },
        ],
        return_type: Some(TypeIR::Void),
        body: vec![
            // RegExp literal + methods
            StmtIR::Let {
                name: "re".to_string(),
                ty: None,
                init: ExprIR::RegExpLit {
                    pattern: "\\d+".to_string(),
                    flags: "gi".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "ok".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("re".to_string())),
                    method: "test".to_string(),
                    args: vec![ExprIR::Ident("s".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "ex".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("re".to_string())),
                    method: "exec".to_string(),
                    args: vec![ExprIR::Ident("s".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "m".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "match".to_string(),
                    args: vec![ExprIR::Ident("re".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "sr".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "search".to_string(),
                    args: vec![ExprIR::Ident("re".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "rep".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "replace".to_string(),
                    args: vec![
                        ExprIR::RegExpLit {
                            pattern: "a".to_string(),
                            flags: "g".to_string(),
                        },
                        ExprIR::StringLit("b".to_string()),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "repAll".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "replaceAll".to_string(),
                    args: vec![
                        ExprIR::Ident("re".to_string()),
                        ExprIR::StringLit("x".to_string()),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "parts".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("s".to_string())),
                    method: "split".to_string(),
                    args: vec![ExprIR::Ident("re".to_string())],
                },
                mutable: false,
            },
            // Expression-position postfix update & assignment
            StmtIR::Let {
                name: "i".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::NumberLit(0.0),
                mutable: false,
            },
            StmtIR::Let {
                name: "prev".to_string(),
                ty: None,
                init: ExprIR::Update {
                    target: Box::new(ExprIR::Ident("i".to_string())),
                    op: UpdateOp::Inc,
                    prefix: false,
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "assigned".to_string(),
                ty: None,
                init: ExprIR::Assign {
                    target: Box::new(ExprIR::Ident("i".to_string())),
                    op: AssignOp::AddAssign,
                    value: Box::new(ExprIR::NumberLit(5.0)),
                },
                mutable: false,
            },
            // Delete on HashMap & JsonValue
            StmtIR::Let {
                name: "delMap".to_string(),
                ty: None,
                init: ExprIR::Delete(Box::new(ExprIR::Index {
                    object: Box::new(ExprIR::Ident("dict".to_string())),
                    index: Box::new(ExprIR::StringLit("k".to_string())),
                })),
                mutable: false,
            },
            StmtIR::Let {
                name: "delJson".to_string(),
                ty: None,
                init: ExprIR::Delete(Box::new(ExprIR::Index {
                    object: Box::new(ExprIR::Ident("raw".to_string())),
                    index: Box::new(ExprIR::StringLit("old".to_string())),
                })),
                mutable: false,
            },
            // import.meta.env
            StmtIR::Let {
                name: "isDev".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::ImportMeta),
                        property: "env".to_string(),
                    }),
                    property: "DEV".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "apiUrl".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::ImportMeta),
                        property: "env".to_string(),
                    }),
                    property: "VITE_API".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "metaUrl".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::ImportMeta),
                    property: "url".to_string(),
                },
                mutable: false,
            },
            // Spread args in Math.max, arr.push, helper call, and constructor call
            StmtIR::Let {
                name: "mx".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("Math".to_string())),
                    method: "max".to_string(),
                    args: vec![
                        ExprIR::NumberLit(1.0),
                        ExprIR::Spread(Box::new(ExprIR::Ident("xs".to_string()))),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "buf".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                init: ExprIR::ArrayLit(vec![]),
                mutable: false,
            },
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: Box::new(ExprIR::Ident("buf".to_string())),
                method: "push".to_string(),
                args: vec![
                    ExprIR::NumberLit(9.0),
                    ExprIR::Spread(Box::new(ExprIR::Ident("xs".to_string()))),
                ],
            }),
            StmtIR::Let {
                name: "sum".to_string(),
                ty: None,
                init: ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("combine".to_string())),
                    args: vec![ExprIR::Spread(Box::new(ExprIR::Ident("xs".to_string())))],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "vSpread".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Vector3".to_string())),
                    args: vec![ExprIR::Spread(Box::new(ExprIR::Ident("xs".to_string())))],
                },
                mutable: false,
            },
            // Class inheritance + instanceof
            StmtIR::Let {
                name: "child".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("ChildNode".to_string())),
                    args: vec![ExprIR::NumberLit(4.0)],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "isBase".to_string(),
                ty: None,
                init: ExprIR::InstanceOf {
                    expr: Box::new(ExprIR::Ident("child".to_string())),
                    class_name: "BaseNode".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "fromParent".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("child".to_string())),
                    method: "inheritedOnly".to_string(),
                    args: vec![ExprIR::NumberLit(5.0)],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "bus".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Bus".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
        ],
    };

    let app = AppIR {
        name: "wave3a-js".to_string(),
        title: "Wave 3A JS".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![base_cls, child_cls, event_cls],
        constants: vec![],
        helpers: vec![helper, test_fn],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Empty,
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate wave3a js");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        !types_rs.contains("unimplemented!"),
        "types.rs:\n{types_rs}"
    );
    assert!(
        !helpers_rs.contains("unimplemented!"),
        "helpers.rs:\n{helpers_rs}"
    );

    // RegExp assertions
    assert!(helpers_rs.contains("JsRegExp::new(\"\\\\d+\", \"gi\")"));
    assert!(helpers_rs.contains("re.test(s.as_str())"));
    assert!(helpers_rs.contains("re.exec(s.as_str())"));
    assert!(helpers_rs.contains("(re).match_str(s.as_str())"));
    assert!(helpers_rs.contains("(re).search_str(s.as_str())"));
    assert!(helpers_rs.contains("(JsRegExp::new(\"a\", \"g\")).replace_str(s.as_str(), \"b\")"));
    assert!(helpers_rs.contains("(re).replace_all_str(s.as_str(), \"x\")"));
    assert!(helpers_rs.contains("(re).split_str(s.as_str())"));

    // Update, assign, delete, import.meta assertions
    assert!(
        helpers_rs.contains("let mut i: f64 = 0.0_f64;"),
        "helpers_rs:\n{helpers_rs}"
    );
    assert!(helpers_rs.contains("{ let __prev = i; i += 1.0_f64; __prev }"));
    assert!(helpers_rs.contains("{ i += 5.0_f64; i }"));
    assert!(helpers_rs.contains("dict.remove(&__k).is_some()"));
    assert!(
        helpers_rs.contains("js_delete_json_key(&mut raw, &format!(\"{}\", \"old\".to_string()))")
    );
    assert!(
        helpers_rs.contains("js_import_meta().env.get(\"DEV\").is_some_and(|v| v == \"true\")")
    );
    assert!(
        helpers_rs.contains("js_import_meta().env.get(\"VITE_API\").cloned().unwrap_or_default()")
    );
    assert!(helpers_rs.contains("js_import_meta().url"));

    // Spread assertions
    assert!(helpers_rs.contains("__vals.into_iter().fold(f64::NEG_INFINITY, f64::max)"));
    assert!(
        helpers_rs
            .contains("buf.push(9.0_f64); buf.extend((xs).iter().cloned()); (buf.len() as f64)")
    );
    assert!(helpers_rs.contains("crate::helpers::combine(__args.get(0)"));
    assert!(helpers_rs.contains("Vector3::new(__spread.get(0)"));

    // Class inheritance assertions
    assert!(types_rs.contains("pub(crate) base: BaseNode,"));
    assert!(types_rs.contains("base: BaseNode::new(start),"));
    assert!(types_rs.contains("pub fn inherited_only(&self, n: f64) -> f64"));
    assert!(types_rs.contains("let __b0 = self.inner.lock().unwrap().base.clone(); let mut __g = __b0.inner.lock().unwrap(); __g.geometry_id += 1.0_f64; __g.geometry_id"));
    assert!(types_rs.contains("__base.label()"));
    assert!(types_rs.contains("pub(crate) base: JsEventTarget,"));
    assert!(types_rs.contains("base: JsEventTarget::new(),"));
    assert!(helpers_rs.contains("let is_base = true;"));
}

#[test]
fn emits_wave3a_web_dom_webgl2_webgpu_three_and_events() {
    let web_fn = HelperFnIR {
        name: "exerciseApis".to_string(),
        is_async: true,
        takes_cx: false,
        params: vec![],
        return_type: Some(TypeIR::Void),
        body: vec![
            // Web/DOM APIs
            StmtIR::Let {
                name: "dec".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("TextDecoder".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "sp".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("URLSearchParams".to_string())),
                    args: vec![ExprIR::StringLit("a=1".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "p2d".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Path2D".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "ac".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("AbortController".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "isAborted".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("ac".to_string())),
                        property: "signal".to_string(),
                    }),
                    property: "aborted".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "df".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("Intl".to_string())),
                        property: "DateTimeFormat".to_string(),
                    }),
                    args: vec![ExprIR::StringLit("en-US".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "worker".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Worker".to_string())),
                    args: vec![ExprIR::StringLit("w.js".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "img".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Image".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "canvas".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("document".to_string())),
                    method: "createElement".to_string(),
                    args: vec![ExprIR::StringLit("canvas".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "body".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("document".to_string())),
                    property: "body".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "vis".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("document".to_string())),
                    property: "visibilityState".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "fsEl".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("document".to_string())),
                    property: "fullscreenElement".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "fonts".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("document".to_string())),
                    property: "fonts".to_string(),
                },
                mutable: false,
            },
            // WebGL2
            StmtIR::Let {
                name: "gl".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("canvas".to_string())),
                    method: "getContext".to_string(),
                    args: vec![ExprIR::StringLit("webgl2".to_string())],
                },
                mutable: false,
            },
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: Box::new(ExprIR::Ident("gl".to_string())),
                method: "activeTexture".to_string(),
                args: vec![ExprIR::Member {
                    object: Box::new(ExprIR::Ident("gl".to_string())),
                    property: "TEXTURE0".to_string(),
                }],
            }),
            StmtIR::Let {
                name: "tex".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("gl".to_string())),
                    method: "createTexture".to_string(),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: Box::new(ExprIR::Ident("gl".to_string())),
                method: "bindTexture".to_string(),
                args: vec![
                    ExprIR::Member {
                        object: Box::new(ExprIR::Ident("gl".to_string())),
                        property: "TEXTURE_2D".to_string(),
                    },
                    ExprIR::Ident("tex".to_string()),
                ],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: Box::new(ExprIR::Ident("gl".to_string())),
                method: "uniform1fv".to_string(),
                args: vec![
                    ExprIR::NullLit,
                    ExprIR::ArrayLit(vec![SpreadItem::Item(ExprIR::NumberLit(1.0))]),
                ],
            }),
            StmtIR::Let {
                name: "q".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("gl".to_string())),
                    method: "createQuery".to_string(),
                    args: vec![],
                },
                mutable: false,
            },
            // WebGPU
            StmtIR::Let {
                name: "gpuCtx".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("canvas".to_string())),
                    method: "getContext".to_string(),
                    args: vec![ExprIR::StringLit("webgpu".to_string())],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "adapter".to_string(),
                ty: None,
                init: ExprIR::Await(Box::new(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("navigator".to_string())),
                        property: "gpu".to_string(),
                    }),
                    method: "requestAdapter".to_string(),
                    args: vec![],
                })),
                mutable: false,
            },
            StmtIR::Let {
                name: "device".to_string(),
                ty: None,
                init: ExprIR::Await(Box::new(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("adapter".to_string())),
                    method: "requestDevice".to_string(),
                    args: vec![],
                })),
                mutable: false,
            },
            StmtIR::Let {
                name: "vbo".to_string(),
                ty: None,
                init: ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("device".to_string())),
                    method: "createBuffer".to_string(),
                    args: vec![ExprIR::ObjectLit {
                        type_hint: None,
                        spread: None,
                        extra_spreads: vec![],
                        fields: vec![
                            ObjectFieldIR {
                                key: "size".to_string(),
                                value: ExprIR::NumberLit(64.0),
                            },
                            ObjectFieldIR {
                                key: "usage".to_string(),
                                value: ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("GPUBufferUsage".to_string())),
                                    property: "VERTEX".to_string(),
                                },
                            },
                        ],
                        computed_fields: vec![],
                    }],
                },
                mutable: false,
            },
            // Imperative Three.js
            StmtIR::Let {
                name: "v".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Vector3".to_string())),
                    args: vec![
                        ExprIR::NumberLit(1.0),
                        ExprIR::NumberLit(2.0),
                        ExprIR::NumberLit(3.0),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "geo".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("BoxGeometry".to_string())),
                    args: vec![
                        ExprIR::NumberLit(1.0),
                        ExprIR::NumberLit(1.0),
                        ExprIR::NumberLit(1.0),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "mat".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("NodeMaterial".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "mesh".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Mesh".to_string())),
                    args: vec![
                        ExprIR::Ident("geo".to_string()),
                        ExprIR::Ident("mat".to_string()),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "grp".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Group".to_string())),
                    args: vec![],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "pixels".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Uint8Array".to_string())),
                    args: vec![ExprIR::NumberLit(16.0)],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "dtex".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("DataTexture".to_string())),
                    args: vec![
                        ExprIR::Ident("pixels".to_string()),
                        ExprIR::NumberLit(2.0),
                        ExprIR::NumberLit(2.0),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "attr".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(ExprIR::Ident("Float32BufferAttribute".to_string())),
                    args: vec![
                        ExprIR::ArrayLit(vec![
                            SpreadItem::Item(ExprIR::NumberLit(0.0)),
                            SpreadItem::Item(ExprIR::NumberLit(1.0)),
                            SpreadItem::Item(ExprIR::NumberLit(0.0)),
                        ]),
                        ExprIR::NumberLit(3.0),
                    ],
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "side".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(ExprIR::Ident("THREE".to_string())),
                    property: "DoubleSide".to_string(),
                },
                mutable: false,
            },
        ],
    };

    let comp = ComponentIR {
        name: "App".to_string(),
        source_file: "src/App.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        body_order: vec![],
        native_directives: vec![],
        handlers: vec![
            HandlerIR {
                name: "onPtr".to_string(),
                is_async: false,
                params: vec![ParamIR {
                    name: "e".to_string(),
                    ty: Some(TypeIR::Named("PointerEvent".to_string())),
                    default_value: None,
                }],
                return_type: None,
                body: vec![],
            },
            HandlerIR {
                name: "onWhl".to_string(),
                is_async: false,
                params: vec![ParamIR {
                    name: "e".to_string(),
                    ty: Some(TypeIR::Named("WheelEvent".to_string())),
                    default_value: None,
                }],
                return_type: None,
                body: vec![],
            },
            HandlerIR {
                name: "onCtx".to_string(),
                is_async: false,
                params: vec![],
                return_type: None,
                body: vec![],
            },
        ],
        body: ViewNodeIR::Element(ElementNode {
            tag: "div".to_string(),
            id_attr: None,
            static_class: None,
            style: NativeStyle::default(),
            dynamic_class: None,
            dynamic_style: vec![],
            attrs: vec![],
            key: None,
            events: vec![
                EventBinding {
                    event: EventKind::PointerDown,
                    handler: ExprIR::Ident("onPtr".to_string()),
                },
                EventBinding {
                    event: EventKind::Wheel,
                    handler: ExprIR::Ident("onWhl".to_string()),
                },
                EventBinding {
                    event: EventKind::ContextMenu,
                    handler: ExprIR::Ident("onCtx".to_string()),
                },
                EventBinding {
                    event: EventKind::KeyPress,
                    handler: ExprIR::ArrowFn {
                        params: vec![ParamIR {
                            name: "e".to_string(),
                            ty: None,
                            default_value: None,
                        }],
                        body: ArrowBody::Expr(Box::new(ExprIR::EventKey)),
                        is_async: false,
                    },
                },
            ],
            children: vec![],
        }),
    };

    let app = AppIR {
        name: "wave3a-apis".to_string(),
        title: "Wave 3A APIs".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![web_fn],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![comp],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate wave3a apis");
    let helpers_rs = find_file(&proj, "src/helpers.rs");
    let app_rs = find_file(&proj, "src/components/app.rs");

    assert!(
        !helpers_rs.contains("unimplemented!"),
        "helpers.rs:\n{helpers_rs}"
    );

    // Web/DOM assertions
    assert!(helpers_rs.contains("TextDecoder::default_utf8()"));
    assert!(helpers_rs.contains("URLSearchParams::new(\"a=1\")"));
    assert!(helpers_rs.contains("Path2D::new()"));
    assert!(helpers_rs.contains("AbortController::new()"));
    assert!(helpers_rs.contains("ac.signal.aborted()"));
    assert!(
        helpers_rs
            .contains("IntlDateTimeFormat::new(\"en-US\".to_string(), serde_json::json!({}))")
    );
    assert!(helpers_rs.contains("JsWorker::new(\"w.js\".to_string())"));
    assert!(helpers_rs.contains("HTMLImageElement::new()"));
    assert!(helpers_rs.contains("js_document().create_element_canvas()"));
    assert!(helpers_rs.contains("js_document().body"));
    assert!(helpers_rs.contains("js_document().visibility_state"));
    assert!(helpers_rs.contains("js_document().fullscreen_element"));
    assert!(helpers_rs.contains("js_document().fonts"));

    // WebGL2 assertions
    assert!(helpers_rs.contains("canvas.get_context_webgl2()"));
    assert!(
        helpers_rs
            .contains("gl.as_ref().unwrap().active_texture(WebGL2RenderingContext::TEXTURE0)")
    );
    assert!(
        helpers_rs.contains(
            "gl.as_ref().unwrap().bind_texture(WebGL2RenderingContext::TEXTURE_2D, tex.clone())"
        ),
        "helpers_rs:\n{helpers_rs}"
    );
    assert!(helpers_rs.contains("gl.as_ref().unwrap().uniform1fv(None, vec![1.0_f64])"));
    assert!(helpers_rs.contains("gl.as_ref().unwrap().create_query()"));

    // WebGPU assertions
    assert!(helpers_rs.contains("canvas.get_context_webgpu()"));
    assert!(helpers_rs.contains(
        "js_navigator().gpu.as_ref().unwrap().request_adapter(serde_json::json!({})).await"
    ));
    assert!(
        helpers_rs
            .contains("adapter.as_ref().unwrap().request_device(serde_json::json!({})).await")
    );
    assert!(helpers_rs.contains("GPUBufferUsage::VERTEX"));

    // Imperative Three.js assertions
    assert!(helpers_rs.contains("Vector3::new(1.0_f64, 2.0_f64, 3.0_f64)"));
    assert!(helpers_rs.contains("BoxGeometry::new(1.0_f64, 1.0_f64, 1.0_f64)"));
    assert!(helpers_rs.contains("NodeMaterial::new(serde_json::json!({}))"));
    assert!(helpers_rs.contains("Mesh::new(geo.clone(), mat.clone())"));
    assert!(helpers_rs.contains("Group::new()"));
    assert!(helpers_rs.contains("DataTexture::new(pixels.0.iter().map(|__v| *__v as u8).collect::<Vec<u8>>(), 2.0_f64, 2.0_f64, three_const::RGBA_FORMAT, three_const::UNSIGNED_BYTE_TYPE)"));
    assert!(
        helpers_rs
            .contains("Float32BufferAttribute::new(vec![0.0_f64, 1.0_f64, 0.0_f64], 3.0_f64)")
    );
    assert!(helpers_rs.contains("three_const::DOUBLE_SIDE"));

    // Expanded events assertions
    assert!(app_rs.contains(".on_pointer_down("));
    assert!(app_rs.contains(".on_wheel("));
    assert!(app_rs.contains(".on_context_menu("));
    assert!(app_rs.contains(".on_key_press(move |__key: String| { __key.clone(); })"));
}

#[test]
fn emits_per_module_tree_barrel_reexports_and_prunes_stale_modules() {
    use rusty_ir::{ImportSpecIR, ModuleIR, ModuleImportIR, ModuleReExportIR};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let inline_ty = TypeIR::InlineStruct(vec![FieldDef {
        name: "label".to_string(),
        rust_name: "label".to_string(),
        ty: TypeIR::String,
        optional: false,
    }]);

    let panel_a = ModuleIR {
        source_path: "src/features/panelA.tsx".to_string(),
        mod_path: vec!["features".to_string(), "panel_a".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["PanelA".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![LocalBindingIR {
            name: "RAD".to_string(),
            ty: Some(TypeIR::Number),
            init: ExprIR::NumberLit(1.0),
        }],
        helpers: vec![HelperFnIR {
            name: "row".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Number),
            body: vec![StmtIR::Return(Some(ExprIR::Ident("RAD".to_string())))],
            takes_cx: false,
            is_async: false,
        }],
        contexts: vec![],
        components: vec![ComponentIR {
            name: "PanelA".to_string(),
            source_file: "src/features/panelA.tsx".to_string(),
            exported: true,
            is_default_export: false,
            props: vec![PropDef {
                name: "meta".to_string(),
                rust_name: "meta".to_string(),
                ty: inline_ty.clone(),
                optional: false,
                default_value: None,
            }],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body: ViewNodeIR::ExprText(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("row".to_string())),
                args: vec![],
            }),
            body_order: vec![],
            native_directives: vec![],
        }],
    };

    let panel_b = ModuleIR {
        source_path: "src/features/panelB.tsx".to_string(),
        mod_path: vec!["features".to_string(), "panel_b".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["PanelB".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![LocalBindingIR {
            name: "RAD".to_string(),
            ty: Some(TypeIR::Number),
            init: ExprIR::NumberLit(2.0),
        }],
        helpers: vec![HelperFnIR {
            name: "row".to_string(),
            params: vec![],
            return_type: Some(TypeIR::Number),
            body: vec![StmtIR::Return(Some(ExprIR::Ident("RAD".to_string())))],
            takes_cx: false,
            is_async: false,
        }],
        contexts: vec![],
        components: vec![ComponentIR {
            name: "PanelB".to_string(),
            source_file: "src/features/panelB.tsx".to_string(),
            exported: true,
            is_default_export: false,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body: ViewNodeIR::ExprText(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("row".to_string())),
                args: vec![],
            }),
            body_order: vec![],
            native_directives: vec![],
        }],
    };

    // Parent module at both ["features"] and with children -> src/modules/features/mod.rs
    let features_root = ModuleIR {
        source_path: "src/features.ts".to_string(),
        mod_path: vec!["features".to_string()],
        imports: vec![],
        re_exports: vec![],
        default_export: None,
        named_exports: vec!["FEATURES_TAG".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![LocalBindingIR {
            name: "FEATURES_TAG".to_string(),
            ty: Some(TypeIR::String),
            init: ExprIR::StringLit("feat".to_string()),
        }],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    // Barrel with star re-export + deliberate cycle back to itself
    let barrel = ModuleIR {
        source_path: "src/features/index.ts".to_string(),
        mod_path: vec!["features".to_string(), "index".to_string()],
        imports: vec![],
        re_exports: vec![
            ModuleReExportIR {
                source: "./panelA".to_string(),
                resolved_module: Some("src/features/panelA.tsx".to_string()),
                specifiers: vec![],
            },
            ModuleReExportIR {
                source: "./panelB".to_string(),
                resolved_module: Some("src/features/panelB.tsx".to_string()),
                specifiers: vec![("PanelB".to_string(), "PanelB".to_string())],
            },
            ModuleReExportIR {
                source: "./index".to_string(),
                resolved_module: Some("src/features/index.ts".to_string()),
                specifiers: vec![],
            },
        ],
        default_export: None,
        named_exports: vec![],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![],
    };

    let app_mod = ModuleIR {
        source_path: "src/App.tsx".to_string(),
        mod_path: vec!["app".to_string()],
        imports: vec![ModuleImportIR {
            source: "./features".to_string(),
            resolved_module: Some("src/features/index.ts".to_string()),
            specifiers: vec![
                ImportSpecIR {
                    imported: "PanelA".to_string(),
                    local: "PanelA".to_string(),
                    is_type: false,
                },
                ImportSpecIR {
                    imported: "PanelB".to_string(),
                    local: "PanelB".to_string(),
                    is_type: false,
                },
            ],
        }],
        re_exports: vec![],
        default_export: Some("App".to_string()),
        named_exports: vec!["App".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body: ViewNodeIR::Fragment(vec![
                ViewNodeIR::ComponentCall {
                    name: "PanelA".to_string(),
                    props: vec![],
                    children: vec![],
                    key: None,
                },
                ViewNodeIR::ComponentCall {
                    name: "PanelB".to_string(),
                    props: vec![],
                    children: vec![],
                    key: None,
                },
            ]),
            body_order: vec![],
            native_directives: vec![],
        }],
    };

    let app = AppIR {
        name: "mod-tree-test".to_string(),
        title: "Mod Tree".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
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
        modules: vec![panel_a, panel_b, features_root, barrel, app_mod],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");

    let lib_rs = find_file(&proj, "src/lib.rs");
    assert!(lib_rs.contains("pub mod modules;"));
    assert!(!lib_rs.contains("pub mod components;"));
    assert!(!lib_rs.contains("pub mod helpers;"));
    assert!(!lib_rs.contains("pub mod contexts;"));
    assert!(lib_rs.contains("crate::modules::app::app(cx)"));

    let types_rs = find_file(&proj, "src/types.rs");
    assert!(types_rs.contains("pub struct InlineLabelH"));
    assert!(!types_rs.contains("pub struct PanelAProps"));

    let modules_mod = find_file(&proj, "src/modules/mod.rs");
    assert!(modules_mod.contains("pub mod app;"));
    assert!(modules_mod.contains("pub mod features;"));

    let features_mod = find_file(&proj, "src/modules/features/mod.rs");
    assert!(features_mod.contains("pub mod index;"));
    assert!(features_mod.contains("pub mod panel_a;"));
    assert!(features_mod.contains("pub mod panel_b;"));
    assert!(features_mod.contains("pub fn const_features_tag()"));

    let barrel_rs = find_file(&proj, "src/modules/features/index.rs");
    assert!(barrel_rs.contains("pub use crate::modules::features::panel_a::panel_a;"));
    assert!(barrel_rs.contains("pub use crate::modules::features::panel_a::PanelAProps;"));
    assert!(barrel_rs.contains("pub use crate::modules::features::panel_b::panel_b;"));

    let app_rs = find_file(&proj, "src/modules/app.rs");
    assert!(app_rs.contains("use crate::modules::features::panel_a::panel_a;"));
    assert!(app_rs.contains("use crate::modules::features::panel_a::PanelAProps;"));
    assert!(app_rs.contains("use crate::modules::features::panel_b::panel_b;"));
    assert!(app_rs.contains("panel_a(cx, PanelAProps {"));
    assert!(app_rs.contains("panel_b(cx)"));

    let pa_rs = find_file(&proj, "src/modules/features/panel_a.rs");
    let pb_rs = find_file(&proj, "src/modules/features/panel_b.rs");
    assert!(pa_rs.contains("pub fn const_rad() -> f64 {\n    1.0_f64\n}"));
    assert!(pb_rs.contains("pub fn const_rad() -> f64 {\n    2.0_f64\n}"));
    assert!(pa_rs.contains("row()"));
    assert!(pb_rs.contains("row()"));

    // Verify stale file and empty dir pruning under src/modules, src/components, src/, assets/
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rusty-codegen-prune-modules-{nanos}"));
    fs::create_dir_all(dir.join("src/modules/obsolete/nested")).unwrap();
    fs::write(
        dir.join("src/modules/obsolete/nested/old.rs"),
        "pub fn old() {}\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("src/components")).unwrap();
    fs::write(dir.join("src/components/old_comp.rs"), "pub fn old() {}\n").unwrap();
    fs::write(dir.join("src/helpers.rs"), "pub fn old() {}\n").unwrap();
    fs::write(dir.join("src/contexts.rs"), "pub fn old() {}\n").unwrap();
    fs::create_dir_all(dir.join("assets")).unwrap();
    fs::write(dir.join("assets/stylesheet.json"), "{}").unwrap();

    proj.write_to_dir(&dir).expect("write project");
    assert!(!dir.join("src/modules/obsolete").exists());
    assert!(!dir.join("src/components").exists());
    assert!(!dir.join("src/helpers.rs").exists());
    assert!(!dir.join("src/contexts.rs").exists());
    assert!(!dir.join("assets/stylesheet.json").exists());
    assert!(dir.join("src/modules/features/panel_a.rs").is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn indexed_iterators_and_list_avoid_duplicate_synthetic_bindings() {
    let make_cb = |p1: &str, p2: &str, body: ExprIR| ExprIR::ArrowFn {
        params: vec![
            ParamIR {
                name: p1.to_string(),
                ty: None,
                default_value: None,
            },
            ParamIR {
                name: p2.to_string(),
                ty: None,
                default_value: None,
            },
        ],
        body: ArrowBody::Expr(Box::new(body)),
        is_async: false,
    };

    let order = Box::new(ExprIR::Ident("order".to_string()));
    let gt_zero = ExprIR::Binary {
        op: BinaryOp::Gt,
        left: Box::new(ExprIR::Ident("k".to_string())),
        right: Box::new(ExprIR::NumberLit(0.0)),
    };
    let sum_ik = ExprIR::Binary {
        op: BinaryOp::Add,
        left: Box::new(ExprIR::Ident("i".to_string())),
        right: Box::new(ExprIR::Ident("k".to_string())),
    };

    let helper = HelperFnIR {
        name: "checkOrder".to_string(),
        params: vec![ParamIR {
            name: "order".to_string(),
            ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
            default_value: None,
        }],
        return_type: Some(TypeIR::Bool),
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "filter".to_string(),
                args: vec![make_cb("i", "k", gt_zero.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "map".to_string(),
                args: vec![make_cb("i", "k", sum_ik.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "find".to_string(),
                args: vec![make_cb("i", "k", gt_zero.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "every".to_string(),
                args: vec![make_cb("i", "k", gt_zero.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "forEach".to_string(),
                args: vec![make_cb("i", "k", sum_ik.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "findIndex".to_string(),
                args: vec![make_cb("i", "k", gt_zero.clone())],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "sort".to_string(),
                args: vec![make_cb("_", "_", ExprIR::NumberLit(0.0))],
            }),
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: order.clone(),
                method: "reduce".to_string(),
                args: vec![
                    make_cb("__item", "item", ExprIR::Ident("__item".to_string())),
                    ExprIR::NumberLit(0.0),
                ],
            }),
            StmtIR::Return(Some(ExprIR::MethodCall {
                receiver: order,
                method: "some".to_string(),
                args: vec![make_cb("i", "k", gt_zero)],
            })),
        ],
    };

    let app_comp = ComponentIR {
        name: "App".to_string(),
        source_file: "src/App.tsx".to_string(),
        exported: true,
        is_default_export: true,
        props: vec![],
        has_children: false,
        hooks: vec![],
        locals: vec![],
        handlers: vec![],
        body: ViewNodeIR::List {
            iterable: ExprIR::ArrayLit(vec![rusty_ir::SpreadItem::Item(ExprIR::NumberLit(1.0))]),
            item_var: "idx".to_string(),
            index_var: Some("k".to_string()),
            item_stmts: vec![],
            key_expr: None,
            item_view: Box::new(ViewNodeIR::ExprText(ExprIR::Ident("idx".to_string()))),
        },
        body_order: vec![],
        native_directives: vec![],
    };

    let app = AppIR {
        name: "dup-binding-test".to_string(),
        title: "Dup Binding".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string(), "src/store.ts".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![app_comp],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");
    let app_rs = find_file(&proj, "src/components/app.rs");

    assert!(
        !helpers_rs.contains("(__i, __i)"),
        "duplicate (__i, __i) binding in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        !helpers_rs.contains("|___, ___|"),
        "duplicate |___, ___| binding in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        !helpers_rs.contains("|__item, __item|"),
        "duplicate |__item, __item| binding in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("|(__rusty_idx, __rusty_item)|"),
        "expected non-colliding enumerate tuple binding in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("for (__rusty_idx, __rusty_item) in"),
        "expected non-colliding forEach enumerate binding in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        !app_rs.contains("(__idx, __idx)"),
        "duplicate (__idx, __idx) binding in app.rs:\n{app_rs}"
    );
    assert!(
        app_rs.contains("|(__rusty_idx, __rusty_item)|"),
        "expected non-colliding list enumerate binding in app.rs:\n{app_rs}"
    );
}

#[test]
fn object_and_json_array_literals_avoid_serde_json_macro_tt_munching() {
    use rusty_ir::ObjectFieldIR;

    let pure_obj = ExprIR::ObjectLit {
        type_hint: None,
        spread: None,
        extra_spreads: vec![],
        fields: vec![
            ObjectFieldIR {
                key: "min".to_string(),
                value: ExprIR::Unary {
                    op: UnaryOp::Neg,
                    operand: Box::new(ExprIR::NumberLit(30.0)),
                },
            },
            ObjectFieldIR {
                key: "models".to_string(),
                value: ExprIR::ArrayLit(vec![
                    rusty_ir::SpreadItem::Item(ExprIR::StringLit("HRRR".to_string())),
                    rusty_ir::SpreadItem::Item(ExprIR::NullLit),
                ]),
            },
            ObjectFieldIR {
                key: "empty".to_string(),
                value: ExprIR::ArrayLit(vec![]),
            },
        ],
        computed_fields: vec![],
    };

    let dynamic_obj = ExprIR::ObjectLit {
        type_hint: None,
        spread: None,
        extra_spreads: vec![],
        fields: vec![
            ObjectFieldIR {
                key: "label".to_string(),
                value: ExprIR::Ident("name".to_string()),
            },
            ObjectFieldIR {
                key: "emptyArr".to_string(),
                value: ExprIR::ArrayLit(vec![]),
            },
            ObjectFieldIR {
                key: "nested".to_string(),
                value: pure_obj.clone(),
            },
        ],
        computed_fields: vec![],
    };

    let empty_obj = ExprIR::ObjectLit {
        type_hint: None,
        spread: None,
        extra_spreads: vec![],
        fields: vec![],
        computed_fields: vec![],
    };

    let pure_json_arr = ExprIR::ArrayLit(vec![rusty_ir::SpreadItem::Item(pure_obj.clone())]);

    let helpers = vec![
        HelperFnIR {
            name: "pureObj".to_string(),
            params: vec![],
            return_type: Some(TypeIR::JsonValue),
            is_async: false,
            takes_cx: false,
            body: vec![StmtIR::Return(Some(pure_obj))],
        },
        HelperFnIR {
            name: "dynamicObj".to_string(),
            params: vec![ParamIR {
                name: "name".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            }],
            return_type: Some(TypeIR::JsonValue),
            is_async: false,
            takes_cx: false,
            body: vec![StmtIR::Return(Some(dynamic_obj))],
        },
        HelperFnIR {
            name: "emptyObj".to_string(),
            params: vec![],
            return_type: Some(TypeIR::JsonValue),
            is_async: false,
            takes_cx: false,
            body: vec![StmtIR::Return(Some(empty_obj))],
        },
        HelperFnIR {
            name: "pureArr".to_string(),
            params: vec![],
            return_type: Some(TypeIR::JsonValue),
            is_async: false,
            takes_cx: false,
            body: vec![StmtIR::Return(Some(pure_json_arr))],
        },
    ];

    let app = AppIR {
        name: "json-fastpath-test".to_string(),
        title: "Json Fastpath".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers,
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
            body_order: vec![],
            native_directives: vec![],
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        !helpers_rs.contains("serde_json::json!"),
        "expected zero serde_json::json! macro calls in helpers.rs:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("serde_json::from_str::<serde_json::Value>(r#\""),
        "expected pre-serialized serde_json::from_str for pure JSON literals:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("serde_json::Map::with_capacity(3)"),
        "expected direct Map construction for dynamic object:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("serde_json::Value::Array(Vec::new())"),
        "expected typed empty JSON array:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("serde_json::Value::Object(serde_json::Map::new())"),
        "expected direct empty JSON object:\n{helpers_rs}"
    );
}

#[test]
fn prelude_collision_escaping_preserves_box_dyn_fn_mut() {
    let app = AppIR {
        name: "prelude-test".to_string(),
        title: "Prelude Test".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![
            TypeDef::Struct {
                name: "Box".to_string(),
                exported: true,
                fields: vec![
                    FieldDef {
                        name: "cb".to_string(),
                        rust_name: "cb".to_string(),
                        ty: TypeIR::Callback {
                            params: vec![TypeIR::Number],
                            ret: Box::new(TypeIR::String),
                        },
                        optional: false,
                    },
                    FieldDef {
                        name: "next".to_string(),
                        rust_name: "next".to_string(),
                        ty: TypeIR::Named("Box".to_string()),
                        optional: true,
                    },
                ],
            },
            TypeDef::Struct {
                name: "Result".to_string(),
                exported: true,
                fields: vec![FieldDef {
                    name: "label".to_string(),
                    rust_name: "label".to_string(),
                    ty: TypeIR::Named("String".to_string()),
                    optional: false,
                }],
            },
        ],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "makeResult".to_string(),
            params: vec![ParamIR {
                name: "b".to_string(),
                ty: Some(TypeIR::Named("Box".to_string())),
                default_value: None,
            }],
            return_type: Some(TypeIR::Named("Result".to_string())),
            body: vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                type_hint: Some("Result".to_string()),
                spread: None,
                extra_spreads: vec![],
                computed_fields: vec![],
                fields: vec![ObjectFieldIR {
                    key: "label".to_string(),
                    value: ExprIR::StringLit("ok".to_string()),
                }],
            }))],
            is_async: false,
            takes_cx: false,
        }],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        types_rs.contains("pub struct Box_ {"),
        "expected Box renamed to Box_:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub cb: Callback<f64, String>,"),
        "expected Callback<f64, String> instead of Box<dyn FnMut(...)>:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub next: Option<Box<Box_>>,"),
        "expected recursive field to preserve std Box<Box_>:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub struct Result_ {"),
        "expected Result renamed to Result_:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub label: String,"),
        "expected TS String kept as String:\n{types_rs}"
    );
    assert!(
        helpers_rs.contains("pub fn make_result(b: Box_) -> Result_"),
        "expected helper signature to use escaped type names:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("Result_ { label: \"ok\".to_string() }"),
        "expected struct literal to use escaped type name:\n{helpers_rs}"
    );
}

#[test]
fn component_body_order_emits_local_before_hook() {
    let app = AppIR {
        name: "body-order-test".to_string(),
        title: "Body Order".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![HookIR::UseState {
                state_var: "val".to_string(),
                setter_var: "setVal".to_string(),
                value_type: TypeIR::Number,
                initial: ExprIR::Ident("seed".to_string()),
            }],
            locals: vec![LocalBindingIR {
                name: "seed".to_string(),
                ty: Some(TypeIR::Number),
                init: ExprIR::NumberLit(42.0),
            }],
            handlers: vec![HandlerIR {
                name: "reset".to_string(),
                params: vec![],
                return_type: None,
                is_async: false,
                body: vec![StmtIR::Expr(ExprIR::Call {
                    callee: Box::new(ExprIR::Ident("setVal".to_string())),
                    args: vec![ExprIR::Ident("seed".to_string())],
                })],
            }],
            body_order: vec![
                ComponentBodyItem::Local(0),
                ComponentBodyItem::Hook(0),
                ComponentBodyItem::Handler(0),
            ],
            native_directives: vec![],
            body: ViewNodeIR::ExprText(ExprIR::Ident("val".to_string())),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let app_rs = find_file(&proj, "src/components/app.rs");
    let seed_pos = app_rs
        .find("let seed: f64 = 42.0_f64;")
        .expect("seed local");
    let hook_pos = app_rs.find("let (val, set_val)").expect("val hook");
    let handler_pos = app_rs.find("let reset:").expect("reset handler");
    assert!(
        seed_pos < hook_pos && hook_pos < handler_pos,
        "expected Local -> Hook -> Handler order:\n{app_rs}"
    );
}

#[test]
fn recursive_structs_box_cycle_edges_and_wrap_literals() {
    let app = AppIR {
        name: "recursive-test".to_string(),
        title: "Recursive".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![
            TypeDef::Struct {
                name: "Focused".to_string(),
                exported: true,
                fields: vec![FieldDef {
                    name: "parentElement".to_string(),
                    rust_name: "parent_element".to_string(),
                    ty: TypeIR::Option(Box::new(TypeIR::Named("Focused".to_string()))),
                    optional: false,
                }],
            },
            TypeDef::Struct {
                name: "NodeA".to_string(),
                exported: true,
                fields: vec![FieldDef {
                    name: "b".to_string(),
                    rust_name: "b".to_string(),
                    ty: TypeIR::Named("NodeB".to_string()),
                    optional: false,
                }],
            },
            TypeDef::Struct {
                name: "NodeB".to_string(),
                exported: true,
                fields: vec![FieldDef {
                    name: "a".to_string(),
                    rust_name: "a".to_string(),
                    ty: TypeIR::Named("NodeA".to_string()),
                    optional: false,
                }],
            },
        ],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "wrap".to_string(),
                params: vec![ParamIR {
                    name: "parent".to_string(),
                    ty: Some(TypeIR::Named("Focused".to_string())),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Named("Focused".to_string())),
                body: vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                    type_hint: Some("Focused".to_string()),
                    spread: None,
                    extra_spreads: vec![],
                    computed_fields: vec![],
                    fields: vec![ObjectFieldIR {
                        key: "parentElement".to_string(),
                        value: ExprIR::Ident("parent".to_string()),
                    }],
                }))],
                is_async: false,
                takes_cx: false,
            },
            HelperFnIR {
                name: "linkB".to_string(),
                params: vec![ParamIR {
                    name: "a".to_string(),
                    ty: Some(TypeIR::Named("NodeA".to_string())),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Named("NodeB".to_string())),
                body: vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                    type_hint: Some("NodeB".to_string()),
                    spread: None,
                    extra_spreads: vec![],
                    computed_fields: vec![],
                    fields: vec![ObjectFieldIR {
                        key: "a".to_string(),
                        value: ExprIR::Ident("a".to_string()),
                    }],
                }))],
                is_async: false,
                takes_cx: false,
            },
        ],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        types_rs.contains("pub parent_element: Option<Box<Focused>>,"),
        "expected self-recursive optional field boxed:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub a: Box<NodeA>,"),
        "expected mutual recursion cycle edge boxed:\n{types_rs}"
    );
    assert!(
        helpers_rs.contains("Focused { parent_element: Some(Box::new(parent.clone())) }"),
        "expected self-recursive literal wrapped in Some(Box::new(...)):\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("NodeB { a: Box::new(a.clone()) }"),
        "expected mutual-recursive literal wrapped in Box::new(...):\n{helpers_rs}"
    );
}

#[test]
fn inline_structs_collected_inside_hooks_and_handlers() {
    let ref_inline = vec![FieldDef {
        name: "count".to_string(),
        rust_name: "count".to_string(),
        ty: TypeIR::Number,
        optional: false,
    }];
    let state_inline = vec![FieldDef {
        name: "title".to_string(),
        rust_name: "title".to_string(),
        ty: TypeIR::String,
        optional: false,
    }];
    let handler_inline = vec![FieldDef {
        name: "active".to_string(),
        rust_name: "active".to_string(),
        ty: TypeIR::Bool,
        optional: false,
    }];

    let app = AppIR {
        name: "inline-collect-test".to_string(),
        title: "Inline Collect".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![
                HookIR::UseRef {
                    var_name: "refObj".to_string(),
                    value_type: TypeIR::InlineStruct(ref_inline),
                    initial: ExprIR::NullLit,
                },
                HookIR::UseState {
                    state_var: "stateObj".to_string(),
                    setter_var: "setStateObj".to_string(),
                    value_type: TypeIR::InlineStruct(state_inline),
                    initial: ExprIR::NullLit,
                },
            ],
            locals: vec![],
            handlers: vec![HandlerIR {
                name: "onClick".to_string(),
                params: vec![],
                return_type: None,
                is_async: false,
                body: vec![StmtIR::Let {
                    name: "flag".to_string(),
                    ty: Some(TypeIR::InlineStruct(handler_inline)),
                    init: ExprIR::NullLit,
                    mutable: false,
                }],
            }],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    assert!(
        types_rs.contains("pub struct InlineCountH"),
        "expected inline struct from useRef:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub struct InlineTitleH"),
        "expected inline struct from useState:\n{types_rs}"
    );
    assert!(
        types_rs.contains("pub struct InlineActiveH"),
        "expected inline struct from handler body:\n{types_rs}"
    );
}

#[test]
fn await_in_sync_fn_and_nullish_coalesce_in_async_fn() {
    let app = AppIR {
        name: "await-test".to_string(),
        title: "Await Test".to_string(),
        entry_file: "src/App.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/App.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "syncFn".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                is_async: false,
                takes_cx: false,
                body: vec![StmtIR::Return(Some(ExprIR::Await(Box::new(
                    ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("load".to_string())),
                        args: vec![],
                    },
                ))))],
            },
            HelperFnIR {
                name: "asyncFn".to_string(),
                params: vec![ParamIR {
                    name: "opt".to_string(),
                    ty: Some(TypeIR::Option(Box::new(TypeIR::Number))),
                    default_value: None,
                }],
                return_type: Some(TypeIR::Number),
                is_async: true,
                takes_cx: false,
                body: vec![StmtIR::Return(Some(ExprIR::Binary {
                    op: BinaryOp::NullishCoalesce,
                    left: Box::new(ExprIR::Ident("opt".to_string())),
                    right: Box::new(ExprIR::Await(Box::new(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("load".to_string())),
                        args: vec![],
                    }))),
                }))],
            },
            HelperFnIR {
                name: "load".to_string(),
                params: vec![],
                return_type: Some(TypeIR::Number),
                is_async: true,
                takes_cx: false,
                body: vec![StmtIR::Return(Some(ExprIR::NumberLit(1.0)))],
            },
        ],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/App.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains("pub fn sync_fn() -> f64 {\n    return crate::helpers::load();\n}"),
        "expected .await dropped inside sync fn:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("match opt { Some(__v) => __v, None => crate::helpers::load().await }"),
        "expected match instead of unwrap_or_else for awaited nullish coalesce:\n{helpers_rs}"
    );
    assert!(
        !helpers_rs.contains("unwrap_or_else(|| crate::helpers::load().await)"),
        "must not emit .await inside closure:\n{helpers_rs}"
    );
}

#[test]
fn lucide_icons_zustand_tsl_dom_types_and_const_index_assign() {
    let app = AppIR {
        name: "globals-test".to_string(),
        title: "Globals Test".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![ModuleIR {
            source_path: "src/main.tsx".to_string(),
            mod_path: vec!["main".to_string()],
            imports: vec![ModuleImportIR {
                source: "lucide-react".to_string(),
                resolved_module: None,
                specifiers: vec![ImportSpecIR {
                    imported: "Search".to_string(),
                    local: "SearchIcon".to_string(),
                    is_type: false,
                }],
            }],
            re_exports: vec![],
            default_export: Some("App".to_string()),
            named_exports: vec!["App".to_string()],
            types: vec![TypeDef::Struct {
                name: "UiHolder".to_string(),
                exported: true,
                fields: vec![
                    FieldDef {
                        name: "el".to_string(),
                        rust_name: "el".to_string(),
                        ty: TypeIR::Named("HTMLDivElement".to_string()),
                        optional: false,
                    },
                    FieldDef {
                        name: "drag".to_string(),
                        rust_name: "drag".to_string(),
                        ty: TypeIR::Named("DragEvent".to_string()),
                        optional: false,
                    },
                ],
            }],
            classes: vec![],
            constants: vec![LocalBindingIR {
                name: "f32".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                init: ExprIR::ArrayLit(vec![SpreadItem::Item(ExprIR::NumberLit(0.0))]),
            }],
            helpers: vec![HelperFnIR {
                name: "run".to_string(),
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
                return_type: None,
                is_async: false,
                takes_cx: false,
                body: vec![
                    StmtIR::Let {
                        name: "icon".to_string(),
                        ty: Some(TypeIR::String),
                        init: ExprIR::Ident("SearchIcon".to_string()),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "sel".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("useShallow".to_string())),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "s".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::Ident("s".to_string()))),
                                is_async: false,
                            }],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "store".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("create".to_string())),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "set".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::NumberLit(1.0))),
                                is_async: false,
                            }],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "v1".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("vec4".to_string())),
                            args: vec![ExprIR::NumberLit(0.0)],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "v2".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("vec4".to_string())),
                            args: vec![
                                ExprIR::Ident("a".to_string()),
                                ExprIR::Ident("b".to_string()),
                            ],
                        },
                        mutable: false,
                    },
                    StmtIR::Assign {
                        target: ExprIR::Index {
                            object: Box::new(ExprIR::Ident("f32".to_string())),
                            index: Box::new(ExprIR::NumberLit(0.0)),
                        },
                        op: AssignOp::Assign,
                        value: ExprIR::Ident("a".to_string()),
                    },
                ],
            }],
            contexts: vec![],
            components: vec![ComponentIR {
                name: "App".to_string(),
                source_file: "src/main.tsx".to_string(),
                exported: true,
                is_default_export: true,
                props: vec![],
                has_children: false,
                hooks: vec![],
                locals: vec![],
                handlers: vec![],
                body_order: vec![],
                native_directives: vec![],
                body: ViewNodeIR::Text("ok".to_string()),
            }],
        }],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let main_rs = find_file(&proj, "src/modules/main.rs");

    assert!(
        main_rs.contains("pub el: HTMLElement,"),
        "expected HTMLDivElement -> HTMLElement:\n{main_rs}"
    );
    assert!(
        main_rs.contains("pub drag: (),"),
        "expected DragEvent -> ():\n{main_rs}"
    );
    assert!(
        main_rs.contains("pub el: HTMLElement,")
            && main_rs.contains("#[serde(skip)]\n    pub el: HTMLElement,"),
        "expected HTMLElement field to be skipped for serde:\n{main_rs}"
    );
    assert!(
        main_rs.contains("pub struct UiHolder {") && {
            let idx = main_rs.find("pub struct UiHolder {").unwrap();
            let derive_line = main_rs[..idx]
                .lines()
                .rev()
                .find(|l| l.starts_with("#[derive("))
                .unwrap_or("");
            derive_line.contains("Clone") && derive_line.contains("Default")
        },
        "expected struct with HTMLElement to derive Clone and Default:\n{main_rs}"
    );
    assert!(
        main_rs.contains("#[allow(unused_imports)]\nuse serde::{Deserialize, Serialize};"),
        "expected serde import guarded with allow(unused_imports):\n{main_rs}"
    );
    assert!(
        main_rs.contains("let icon: String = \"Search\".to_string();"),
        "expected lucide-react import resolved to icon name string:\n{main_rs}"
    );
    assert!(
        main_rs.contains("use_shallow(move |s| s.clone())"),
        "expected useShallow call:\n{main_rs}"
    );
    assert!(
        main_rs.contains("zustand_create_1(move |set| 1.0_f64)"),
        "expected zustand create arity dispatch:\n{main_rs}"
    );
    assert!(
        main_rs.contains("tsl_vec4_1(0.0_f64)"),
        "expected tsl_vec4_1:\n{main_rs}"
    );
    assert!(
        main_rs.contains("tsl_vec4_2(a, b)"),
        "expected tsl_vec4_2:\n{main_rs}"
    );
    assert!(
        main_rs.contains("static CELL_CONST_F32: std::cell::RefCell<Vec<f64>>"),
        "expected thread_local cell for mutated const f32:\n{main_rs}"
    );
    assert!(
        main_rs.contains("CELL_CONST_F32.with(|__c| { let mut __g = __c.borrow_mut(); (*__g)[0.0_f64 as usize] = __val; });"),
        "expected const index assignment to mutate thread_local cell:\n{main_rs}"
    );
}

#[test]
fn cross_module_import_pulls_private_inline_structs_and_sync_arrow_drops_await() {
    let custom_type = TypeDef::Struct {
        name: "CustomPayload".to_string(),
        exported: true,
        fields: vec![FieldDef {
            name: "id".to_string(),
            rust_name: "id".to_string(),
            ty: TypeIR::Number,
            optional: false,
        }],
    };
    let private_inline = vec![FieldDef {
        name: "payload".to_string(),
        rust_name: "payload".to_string(),
        ty: TypeIR::Named("CustomPayload".to_string()),
        optional: false,
    }];
    let app = AppIR {
        name: "xmod-inline-test".to_string(),
        title: "XMod Inline".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/types_mod.ts".to_string(), "src/main.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![
            ModuleIR {
                source_path: "src/types_mod.ts".to_string(),
                mod_path: vec!["types_mod".to_string()],
                imports: vec![],
                re_exports: vec![],
                default_export: None,
                named_exports: vec!["CustomPayload".to_string(), "Wrapper".to_string()],
                types: vec![
                    custom_type,
                    TypeDef::Struct {
                        name: "Wrapper".to_string(),
                        exported: true,
                        fields: vec![FieldDef {
                            name: "meta".to_string(),
                            rust_name: "meta".to_string(),
                            ty: TypeIR::InlineStruct(private_inline),
                            optional: false,
                        }],
                    },
                ],
                classes: vec![],
                constants: vec![],
                helpers: vec![],
                contexts: vec![],
                components: vec![],
            },
            ModuleIR {
                source_path: "src/main.tsx".to_string(),
                mod_path: vec!["main".to_string()],
                imports: vec![ModuleImportIR {
                    source: "./types_mod".to_string(),
                    resolved_module: Some("src/types_mod.ts".to_string()),
                    specifiers: vec![ImportSpecIR {
                        imported: "Wrapper".to_string(),
                        local: "Wrapper".to_string(),
                        is_type: true,
                    }],
                }],
                re_exports: vec![],
                default_export: Some("App".to_string()),
                named_exports: vec!["App".to_string()],
                types: vec![],
                classes: vec![],
                constants: vec![],
                helpers: vec![HelperFnIR {
                    name: "useWrap".to_string(),
                    params: vec![ParamIR {
                        name: "w".to_string(),
                        ty: Some(TypeIR::Named("Wrapper".to_string())),
                        default_value: None,
                    }],
                    return_type: Some(TypeIR::Number),
                    is_async: true,
                    takes_cx: false,
                    body: vec![
                        StmtIR::Let {
                            name: "cb".to_string(),
                            ty: None,
                            init: ExprIR::ArrowFn {
                                params: vec![],
                                body: ArrowBody::Expr(Box::new(ExprIR::Await(Box::new(
                                    ExprIR::Ident("w".to_string()),
                                )))),
                                is_async: false,
                            },
                            mutable: false,
                        },
                        StmtIR::Return(Some(ExprIR::NumberLit(0.0))),
                    ],
                }],
                contexts: vec![],
                components: vec![ComponentIR {
                    name: "App".to_string(),
                    source_file: "src/main.tsx".to_string(),
                    exported: true,
                    is_default_export: true,
                    props: vec![],
                    has_children: false,
                    hooks: vec![],
                    locals: vec![],
                    handlers: vec![],
                    body_order: vec![],
                    native_directives: vec![],
                    body: ViewNodeIR::Text("ok".to_string()),
                }],
            },
        ],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_mod_rs = find_file(&proj, "src/modules/types_mod.rs");
    let main_rs = find_file(&proj, "src/modules/main.rs");

    assert!(
        types_mod_rs.contains("pub struct InlinePayloadH"),
        "expected module-private inline struct in defining module:\n{types_mod_rs}"
    );
    assert!(
        main_rs.contains("use crate::modules::types_mod::InlinePayloadH"),
        "expected cross-module import of private inline struct:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let cb = { let w = w.clone(); move || w };"),
        "expected sync arrow inside async fn to drop .await:\n{main_rs}"
    );
    assert!(
        !main_rs.contains(".await"),
        "sync arrow inside async fn must not emit .await:\n{main_rs}"
    );
}

#[test]
fn wave4_slice3_event_binding_callbacks_type_paths_mutable_consts_and_expr_fixes() {
    let app = AppIR {
        name: "wave4-slice3".to_string(),
        title: "Wave 4 Slice 3".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/types_lib.ts".to_string(), "src/main.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![
            ModuleIR {
                source_path: "src/types_lib.ts".to_string(),
                mod_path: vec!["types_lib".to_string()],
                imports: vec![],
                named_exports: vec![
                    "AgentTool".to_string(),
                    "hoursFor".to_string(),
                    "Formatter".to_string(),
                ],
                default_export: None,
                re_exports: vec![],
                types: vec![
                    TypeDef::Struct {
                        name: "AgentTool".to_string(),
                        exported: true,
                        fields: vec![FieldDef {
                            name: "name".to_string(),
                            rust_name: "name".to_string(),
                            ty: TypeIR::String,
                            optional: false,
                        }],
                    },
                    TypeDef::Struct {
                        name: "Formatter".to_string(),
                        exported: true,
                        fields: vec![FieldDef {
                            name: "fmt".to_string(),
                            rust_name: "fmt".to_string(),
                            ty: TypeIR::Callback {
                                params: vec![TypeIR::Number],
                                ret: Box::new(TypeIR::String),
                            },
                            optional: false,
                        }],
                    },
                ],
                classes: vec![],
                constants: vec![],
                helpers: vec![HelperFnIR {
                    name: "hoursFor".to_string(),
                    params: vec![ParamIR {
                        name: "n".to_string(),
                        ty: Some(TypeIR::Number),
                        default_value: None,
                    }],
                    return_type: Some(TypeIR::String),
                    is_async: false,
                    takes_cx: false,
                    body: vec![StmtIR::Return(Some(ExprIR::StringLit("1h".to_string())))],
                }],
                contexts: vec![],
                components: vec![],
            },
            ModuleIR {
                source_path: "src/main.tsx".to_string(),
                mod_path: vec!["main".to_string()],
                imports: vec![],
                named_exports: vec![],
                default_export: Some("App".to_string()),
                re_exports: vec![],
                types: vec![],
                classes: vec![],
                constants: vec![
                    LocalBindingIR {
                        name: "defaultTool".to_string(),
                        ty: Some(TypeIR::Named("AgentTool".to_string())),
                        init: ExprIR::ObjectLit {
                            type_hint: Some("AgentTool".to_string()),
                            spread: None,
                            extra_spreads: vec![],
                            computed_fields: vec![],
                            fields: vec![ObjectFieldIR {
                                key: "name".to_string(),
                                value: ExprIR::StringLit("ping".to_string()),
                            }],
                        },
                    },
                    LocalBindingIR {
                        name: "timer".to_string(),
                        ty: Some(TypeIR::Option(Box::new(TypeIR::Number))),
                        init: ExprIR::NullLit,
                    },
                    LocalBindingIR {
                        name: "spot".to_string(),
                        ty: Some(TypeIR::JsonValue),
                        init: ExprIR::ObjectLit {
                            type_hint: None,
                            spread: None,
                            extra_spreads: vec![],
                            computed_fields: vec![],
                            fields: vec![],
                        },
                    },
                    LocalBindingIR {
                        name: "count".to_string(),
                        ty: Some(TypeIR::Number),
                        init: ExprIR::NumberLit(0.0),
                    },
                    LocalBindingIR {
                        name: "useAppStore".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("create".to_string())),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "set".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::NumberLit(1.0))),
                                is_async: false,
                            }],
                        },
                    },
                ],
                helpers: vec![
                    HelperFnIR {
                        name: "makeTool".to_string(),
                        params: vec![],
                        return_type: Some(TypeIR::Named("AgentTool".to_string())),
                        is_async: false,
                        takes_cx: false,
                        body: vec![StmtIR::Return(Some(ExprIR::Ident(
                            "defaultTool".to_string(),
                        )))],
                    },
                    HelperFnIR {
                        name: "makeFormatter".to_string(),
                        params: vec![],
                        return_type: Some(TypeIR::Named("Formatter".to_string())),
                        is_async: false,
                        takes_cx: false,
                        body: vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                            type_hint: Some("Formatter".to_string()),
                            spread: None,
                            extra_spreads: vec![],
                            computed_fields: vec![],
                            fields: vec![ObjectFieldIR {
                                key: "fmt".to_string(),
                                value: ExprIR::ArrowFn {
                                    params: vec![ParamIR {
                                        name: "x".to_string(),
                                        ty: Some(TypeIR::Number),
                                        default_value: None,
                                    }],
                                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident("hoursFor".to_string())),
                                        args: vec![ExprIR::Ident("x".to_string())],
                                    })),
                                    is_async: false,
                                },
                            }],
                        }))],
                    },
                    HelperFnIR {
                        name: "exercise".to_string(),
                        params: vec![
                            ParamIR {
                                name: "m".to_string(),
                                ty: Some(TypeIR::Map(
                                    Box::new(TypeIR::String),
                                    Box::new(TypeIR::Number),
                                )),
                                default_value: None,
                            },
                            ParamIR {
                                name: "data".to_string(),
                                ty: Some(TypeIR::JsonValue),
                                default_value: None,
                            },
                            ParamIR {
                                name: "key".to_string(),
                                ty: Some(TypeIR::String),
                                default_value: None,
                            },
                        ],
                        return_type: None,
                        is_async: true,
                        takes_cx: false,
                        body: vec![
                            StmtIR::Let {
                                name: "cbRef".to_string(),
                                ty: None,
                                init: ExprIR::Ident("hoursFor".to_string()),
                                mutable: false,
                            },
                            StmtIR::Assign {
                                target: ExprIR::Ident("timer".to_string()),
                                op: AssignOp::Assign,
                                value: ExprIR::NumberLit(42.0),
                            },
                            StmtIR::Assign {
                                target: ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("spot".to_string())),
                                    property: "lat".to_string(),
                                },
                                op: AssignOp::Assign,
                                value: ExprIR::NumberLit(1.5),
                            },
                            StmtIR::Expr(ExprIR::Delete(Box::new(ExprIR::Member {
                                object: Box::new(ExprIR::Ident("spot".to_string())),
                                property: "lat".to_string(),
                            }))),
                            StmtIR::Expr(ExprIR::Update {
                                target: Box::new(ExprIR::Ident("count".to_string())),
                                op: UpdateOp::Inc,
                                prefix: false,
                            }),
                            StmtIR::Let {
                                name: "err".to_string(),
                                ty: None,
                                init: ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("Error".to_string())),
                                    args: vec![ExprIR::StringLit("boom".to_string())],
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "res".to_string(),
                                ty: None,
                                init: ExprIR::New {
                                    callee: Box::new(ExprIR::Ident("Response".to_string())),
                                    args: vec![ExprIR::StringLit("hello".to_string())],
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "txt".to_string(),
                                ty: None,
                                init: ExprIR::Await(Box::new(ExprIR::MethodCall {
                                    receiver: Box::new(ExprIR::Ident("res".to_string())),
                                    method: "text".to_string(),
                                    args: vec![],
                                })),
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "buf".to_string(),
                                ty: None,
                                init: ExprIR::Await(Box::new(ExprIR::MethodCall {
                                    receiver: Box::new(ExprIR::Ident("res".to_string())),
                                    method: "arrayBuffer".to_string(),
                                    args: vec![],
                                })),
                                mutable: false,
                            },
                            StmtIR::Expr(ExprIR::MethodCall {
                                receiver: Box::new(ExprIR::Ident("m".to_string())),
                                method: "set".to_string(),
                                args: vec![
                                    ExprIR::Ident("key".to_string()),
                                    ExprIR::NumberLit(7.0),
                                ],
                            }),
                            StmtIR::Let {
                                name: "dynVal".to_string(),
                                ty: None,
                                init: ExprIR::Index {
                                    object: Box::new(ExprIR::Ident("data".to_string())),
                                    index: Box::new(ExprIR::Ident("key".to_string())),
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "memoVal".to_string(),
                                ty: None,
                                init: ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("useMemo".to_string())),
                                    args: vec![
                                        ExprIR::ArrowFn {
                                            params: vec![],
                                            body: ArrowBody::Expr(Box::new(ExprIR::NumberLit(3.0))),
                                            is_async: false,
                                        },
                                        ExprIR::ArrayLit(vec![]),
                                    ],
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "cbMemo".to_string(),
                                ty: None,
                                init: ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("useCallback".to_string())),
                                    args: vec![
                                        ExprIR::ArrowFn {
                                            params: vec![ParamIR {
                                                name: "x".to_string(),
                                                ty: Some(TypeIR::Number),
                                                default_value: None,
                                            }],
                                            body: ArrowBody::Expr(Box::new(ExprIR::Ident(
                                                "x".to_string(),
                                            ))),
                                            is_async: false,
                                        },
                                        ExprIR::ArrayLit(vec![]),
                                    ],
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "fmtVal".to_string(),
                                ty: None,
                                init: ExprIR::MethodCall {
                                    receiver: Box::new(ExprIR::Call {
                                        callee: Box::new(ExprIR::Ident(
                                            "makeFormatter".to_string(),
                                        )),
                                        args: vec![],
                                    }),
                                    method: "fmt".to_string(),
                                    args: vec![ExprIR::NumberLit(2.0)],
                                },
                                mutable: false,
                            },
                            StmtIR::Let {
                                name: "s".to_string(),
                                ty: None,
                                init: ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("useAppStore".to_string())),
                                    args: vec![ExprIR::ArrowFn {
                                        params: vec![ParamIR {
                                            name: "st".to_string(),
                                            ty: None,
                                            default_value: None,
                                        }],
                                        body: ArrowBody::Expr(Box::new(ExprIR::Ident(
                                            "st".to_string(),
                                        ))),
                                        is_async: false,
                                    }],
                                },
                                mutable: false,
                            },
                        ],
                    },
                ],
                contexts: vec![],
                components: vec![ComponentIR {
                    name: "App".to_string(),
                    source_file: "src/main.tsx".to_string(),
                    exported: true,
                    is_default_export: true,
                    props: vec![],
                    has_children: false,
                    hooks: vec![],
                    locals: vec![],
                    handlers: vec![],
                    body_order: vec![],
                    native_directives: vec![],
                    body: ViewNodeIR::Element(ElementNode {
                        tag: "input".to_string(),
                        style: NativeStyle::default(),
                        static_class: None,
                        dynamic_class: None,
                        dynamic_style: vec![],
                        id_attr: None,
                        key: None,
                        attrs: vec![],
                        events: vec![EventBinding {
                            event: EventKind::Focus,
                            handler: ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "e".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::MethodCall {
                                    receiver: Box::new(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("e".to_string())),
                                        property: "currentTarget".to_string(),
                                    }),
                                    method: "select".to_string(),
                                    args: vec![],
                                })),
                                is_async: false,
                            },
                        }],
                        children: vec![],
                    }),
                }],
            },
        ],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_lib_rs = find_file(&proj, "src/modules/types_lib.rs");
    let main_rs = find_file(&proj, "src/modules/main.rs");

    assert!(
        types_lib_rs.contains("#[serde(skip)]\n    pub fmt: Callback<f64, String>,")
            && {
                let idx = types_lib_rs.find("pub struct Formatter {").unwrap();
                types_lib_rs[..idx]
                    .lines()
                    .rev()
                    .find(|l| l.starts_with("#[derive("))
                    .is_some_and(|l| l.contains("Clone") && l.contains("Default"))
            },
        "expected Callback<f64, String> struct deriving Clone/Default with skipped callback serde:\n{types_lib_rs}"
    );
    assert!(
        main_rs.contains("let mut e = DomEvent::default(); e.current_target.select();"),
        "expected onFocus event param bound as mut DomEvent:\n{main_rs}"
    );
    assert!(
        main_rs.contains("Callback::new(move |x: f64| { crate::modules::types_lib::hours_for(x) })"),
        "expected returning Callback::new without trailing semicolon:\n{main_rs}"
    );
    assert!(
        main_rs.contains("pub fn const_default_tool() -> crate::modules::types_lib::AgentTool")
            && main_rs.contains("pub fn make_tool() -> crate::modules::types_lib::AgentTool"),
        "expected Priority-1 type qualified in const_fn and helper_fn:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let cb_ref = crate::modules::types_lib::hours_for;"),
        "expected helper passed as value resolved to qualified path:\n{main_rs}"
    );
    assert!(
        main_rs.contains("static CELL_CONST_TIMER: std::cell::RefCell<Option<f64>>")
            && main_rs.contains("pub fn set_const_timer(__val: Option<f64>)")
            && main_rs.contains("set_const_timer(Some(42.0_f64));"),
        "expected thread_local cell + setter for mutated timer:\n{main_rs}"
    );
    assert!(
        main_rs.contains("static CELL_CONST_SPOT: std::cell::RefCell<serde_json::Value>")
            && main_rs.contains("CELL_CONST_SPOT.with(|__c| { let mut __g = __c.borrow_mut(); if let Some(__obj) = (*__g).as_object_mut() { __obj.insert(\"lat\".to_string(), __val); } });")
            && main_rs.contains("CELL_CONST_SPOT.with(|__c| { let mut __g = __c.borrow_mut(); js_delete_json_key(&mut (*__g), \"lat\") });"),
        "expected thread_local mutation and delete for spot:\n{main_rs}"
    );
    assert!(
        main_rs.contains("CELL_CONST_COUNT.with(|__c| { let mut __g = __c.borrow_mut(); let __prev = *__g; *__g += 1.0_f64; __prev })"),
        "expected thread_local update for count++:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let err = JsError { message: \"boom\".to_string() };"),
        "expected Error(...) call emitted as JsError:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let res = FetchResponse::new(\"hello\".to_string());"),
        "expected new Response(...) emitted as FetchResponse::new:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let txt = res.text().to_string();")
            && main_rs.contains("let buf = res.array_buffer();")
            && !main_rs.contains(".await"),
        "expected await res.text()/arrayBuffer() to omit .await:\n{main_rs}"
    );
    assert!(
        main_rs.contains("m.insert(key.clone(), 7.0_f64);"),
        "expected HashMap set(k, v) emitted as insert:\n{main_rs}"
    );
    assert!(
        main_rs.contains("js_index_value(&data, &key)"),
        "expected Value[string_key] emitted as js_index_value:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let memo_val = (move || 3.0_f64)();")
            && main_rs.contains("let cb_memo = move |x: f64| x;"),
        "expected expr-position useMemo/useCallback lowering:\n{main_rs}"
    );
    assert!(
        main_rs.contains("let fmt_val = make_formatter().fmt.call(2.0_f64);"),
        "expected struct field Callback call emitted as .call(...):\n{main_rs}"
    );
    assert!(
        main_rs.contains("pub fn const_use_app_store() -> ZustandStore")
            && main_rs.contains("const_use_app_store().select(move |st| st.clone())"),
        "expected ZustandStore inference and .select():\n{main_rs}"
    );
}

#[test]
fn wave5_json_value_propagation_iteration_optional_chain_and_coercion() {
    let app = AppIR {
        name: "wave5-json".to_string(),
        title: "Wave 5 JSON".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "processJson".to_string(),
            params: vec![
                ParamIR {
                    name: "s".to_string(),
                    ty: Some(TypeIR::Any),
                    default_value: None,
                },
                ParamIR {
                    name: "optS".to_string(),
                    ty: Some(TypeIR::Option(Box::new(TypeIR::JsonValue))),
                    default_value: None,
                },
                ParamIR {
                    name: "el".to_string(),
                    ty: Some(TypeIR::Named("HTMLElement".to_string())),
                    default_value: None,
                },
            ],
            return_type: None,
            is_async: false,
            takes_cx: false,
            body: vec![
                StmtIR::Let {
                    name: "scenes".to_string(),
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "doc".to_string(),
                        }),
                        property: "scenes".to_string(),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "len".to_string(),
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "items".to_string(),
                        }),
                        property: "length".to_string(),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "optLen".to_string(),
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("optS".to_string())),
                        property: "length".to_string(),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "optProp".to_string(),
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("optS".to_string())),
                        property: "name".to_string(),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "optChain".to_string(),
                    ty: None,
                    init: ExprIR::OptionalChain {
                        object: Box::new(ExprIR::OptionalChain {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            op: OptionalChainOp::Member("doc".to_string()),
                        }),
                        op: OptionalChainOp::Member("title".to_string()),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "optIdx".to_string(),
                    ty: None,
                    init: ExprIR::OptionalChain {
                        object: Box::new(ExprIR::Ident("s".to_string())),
                        op: OptionalChainOp::Index(Box::new(ExprIR::NumberLit(0.0))),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "optCall".to_string(),
                    ty: None,
                    init: ExprIR::OptionalChain {
                        object: Box::new(ExprIR::Ident("s".to_string())),
                        op: OptionalChainOp::MethodCall {
                            method: "run".to_string(),
                            args: vec![],
                        },
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "mapped".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "items".to_string(),
                        }),
                        method: "map".to_string(),
                        args: vec![ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "item".to_string(),
                                ty: None,
                                default_value: None,
                            }],
                            body: ArrowBody::Expr(Box::new(ExprIR::Member {
                                object: Box::new(ExprIR::Ident("item".to_string())),
                                property: "label".to_string(),
                            })),
                            is_async: false,
                        }],
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "filtered".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("s".to_string())),
                        method: "filter".to_string(),
                        args: vec![ExprIR::Ident("Boolean".to_string())],
                    },
                    mutable: false,
                },
                StmtIR::ForOf {
                    binding: "row".to_string(),
                    iterable: ExprIR::Member {
                        object: Box::new(ExprIR::Ident("s".to_string())),
                        property: "rows".to_string(),
                    },
                    body: vec![StmtIR::Expr(ExprIR::Member {
                        object: Box::new(ExprIR::Ident("row".to_string())),
                        property: "id".to_string(),
                    })],
                },
                StmtIR::Let {
                    name: "neg".to_string(),
                    ty: None,
                    init: ExprIR::Unary {
                        op: UnaryOp::Neg,
                        operand: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "offset".to_string(),
                        }),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "sum".to_string(),
                    ty: None,
                    init: ExprIR::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "a".to_string(),
                        }),
                        right: Box::new(ExprIR::NumberLit(1.0)),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "notVal".to_string(),
                    ty: None,
                    init: ExprIR::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "flag".to_string(),
                        }),
                    },
                    mutable: false,
                },
                StmtIR::If {
                    test: ExprIR::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(ExprIR::Ident("el".to_string())),
                    },
                    consequent: vec![StmtIR::Return(None)],
                    alternate: None,
                },
                StmtIR::If {
                    test: ExprIR::Ident("el".to_string()),
                    consequent: vec![StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("clearTimeout".to_string())),
                        args: vec![ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "timerId".to_string(),
                        }],
                    })],
                    alternate: None,
                },
            ],
        }],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/main.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains("let scenes = s[\"doc\"].clone()[\"scenes\"].clone();"),
        "expected chained Value member access:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let len = js_val_len(&s[\"items\"].clone());"),
        "expected Value .length via js_val_len:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "let opt_len = opt_s.as_ref().map(|__opt| js_val_len(__opt)).unwrap_or(0.0_f64);"
        ),
        "expected Option<Value> .length:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "let opt_prop = opt_s.as_ref().map(|__opt| __opt[\"name\"].clone()).unwrap_or(serde_json::Value::Null).clone();"
        ),
        "expected Option<Value> member access:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let opt_chain = s[\"doc\"].clone()[\"title\"].clone();")
            && helpers_rs.contains("let opt_idx = js_index_value(&s, &0.0_f64);")
            && helpers_rs.contains("if !__opt.is_null() { __opt.run() } else { serde_json::Value::Null }"),
        "expected Value optional chaining without .as_ref():\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("js_iter(&s[\"items\"].clone()).iter().map(|__item| { let item = __item.clone(); item[\"label\"].clone() })"),
        "expected Value .map using js_iter and typing item as JsonValue:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("js_iter(&s).iter().filter(|__x| js_value_truthy(__x))"),
        "expected Value .filter(Boolean) using js_iter and js_value_truthy:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("for __row in js_iter(&s[\"rows\"].clone()).iter() {")
            && helpers_rs.contains("row[\"id\"].clone();"),
        "expected ForOf over Value using js_iter and typing row as JsonValue:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let neg = (-js_as_f64(&s[\"offset\"].clone()));")
            && helpers_rs.contains("let sum = (js_as_f64(&s[\"a\"].clone()) + 1.0_f64);")
            && helpers_rs.contains("let not_val = !js_value_truthy(&s[\"flag\"].clone());"),
        "expected Value unary neg, arithmetic, and not coercion:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("if false {") && helpers_rs.contains("if true {"),
        "expected non-Option HTMLElement truthiness:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("rusty_runtime::timers::clear_timer((js_as_f64(&s[\"timerId\"].clone())) as u64);"),
        "expected clearTimeout coercing Value via js_as_f64:\n{helpers_rs}"
    );
}

#[test]
fn wave5_zustand_store_set_get_and_aliased_callback_calls() {
    let app = AppIR {
        name: "wave5-zustand".to_string(),
        title: "Wave 5 Zustand".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![TypeDef::Alias {
            name: "Round".to_string(),
            exported: true,
            target: TypeIR::Callback {
                params: vec![TypeIR::Number],
                ret: Box::new(TypeIR::Number),
            },
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "useZustand".to_string(),
            params: vec![ParamIR {
                name: "round".to_string(),
                ty: Some(TypeIR::Named("Round".to_string())),
                default_value: None,
            }],
            return_type: None,
            is_async: false,
            takes_cx: false,
            body: vec![
                StmtIR::Let {
                    name: "store".to_string(),
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("create".to_string())),
                        args: vec![ExprIR::ArrowFn {
                            params: vec![
                                ParamIR {
                                    name: "set".to_string(),
                                    ty: None,
                                    default_value: None,
                                },
                                ParamIR {
                                    name: "get".to_string(),
                                    ty: None,
                                    default_value: None,
                                },
                            ],
                            body: ArrowBody::Block(vec![
                                StmtIR::Let {
                                    name: "seed".to_string(),
                                    ty: None,
                                    init: ExprIR::Member {
                                        object: Box::new(ExprIR::Call {
                                            callee: Box::new(ExprIR::Ident("get".to_string())),
                                            args: vec![],
                                        }),
                                        property: "seed".to_string(),
                                    },
                                    mutable: false,
                                },
                                StmtIR::Expr(ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("set".to_string())),
                                    args: vec![ExprIR::ObjectLit {
                                        type_hint: None,
                                        spread: None,
                                        extra_spreads: vec![],
                                        fields: vec![ObjectFieldIR {
                                            key: "count".to_string(),
                                            value: ExprIR::NumberLit(0.0),
                                        }],
                                        computed_fields: vec![],
                                    }],
                                }),
                                StmtIR::Expr(ExprIR::Call {
                                    callee: Box::new(ExprIR::Ident("set".to_string())),
                                    args: vec![ExprIR::ArrowFn {
                                        params: vec![ParamIR {
                                            name: "st".to_string(),
                                            ty: None,
                                            default_value: None,
                                        }],
                                        body: ArrowBody::Expr(Box::new(ExprIR::ObjectLit {
                                            type_hint: None,
                                            spread: None,
                                            extra_spreads: vec![],
                                            fields: vec![ObjectFieldIR {
                                                key: "count".to_string(),
                                                value: ExprIR::Binary {
                                                    op: BinaryOp::Add,
                                                    left: Box::new(ExprIR::Member {
                                                        object: Box::new(ExprIR::Ident(
                                                            "st".to_string(),
                                                        )),
                                                        property: "count".to_string(),
                                                    }),
                                                    right: Box::new(ExprIR::NumberLit(1.0)),
                                                },
                                            }],
                                            computed_fields: vec![],
                                        })),
                                        is_async: false,
                                    }],
                                }),
                                StmtIR::Return(Some(ExprIR::Ident("seed".to_string()))),
                            ]),
                            is_async: false,
                        }],
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "scenes".to_string(),
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("store".to_string())),
                        args: vec![ExprIR::ArrowFn {
                            params: vec![ParamIR {
                                name: "s".to_string(),
                                ty: None,
                                default_value: None,
                            }],
                            body: ArrowBody::Expr(Box::new(ExprIR::Member {
                                object: Box::new(ExprIR::Member {
                                    object: Box::new(ExprIR::Ident("s".to_string())),
                                    property: "doc".to_string(),
                                }),
                                property: "scenes".to_string(),
                            })),
                            is_async: false,
                        }],
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "shallowScenes".to_string(),
                    ty: None,
                    init: ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("store".to_string())),
                        args: vec![ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("useShallow".to_string())),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![ParamIR {
                                    name: "s".to_string(),
                                    ty: None,
                                    default_value: None,
                                }],
                                body: ArrowBody::Expr(Box::new(ExprIR::Member {
                                    object: Box::new(ExprIR::Member {
                                        object: Box::new(ExprIR::Ident("s".to_string())),
                                        property: "doc".to_string(),
                                    }),
                                    property: "scenes".to_string(),
                                })),
                                is_async: false,
                            }],
                        }],
                    },
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("store".to_string())),
                    method: "setState".to_string(),
                    args: vec![ExprIR::ArrowFn {
                        params: vec![ParamIR {
                            name: "s".to_string(),
                            ty: None,
                            default_value: None,
                        }],
                        body: ArrowBody::Expr(Box::new(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("s".to_string())),
                            property: "next".to_string(),
                        })),
                        is_async: false,
                    }],
                }),
                StmtIR::Let {
                    name: "snap".to_string(),
                    ty: None,
                    init: ExprIR::Member {
                        object: Box::new(ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("store".to_string())),
                            method: "getState".to_string(),
                            args: vec![],
                        }),
                        property: "count".to_string(),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "rounded".to_string(),
                    ty: None,
                    init: ExprIR::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("round".to_string())),
                            args: vec![ExprIR::NumberLit(1.5)],
                        }),
                        right: Box::new(ExprIR::NumberLit(1.0)),
                    },
                    mutable: false,
                },
            ],
        }],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/main.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains("zustand_create_2(move |set, get| {"),
        "expected zustand_create_2:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let seed = get.call()[\"seed\"].clone();"),
        "expected get().seed -> get.call()[\"seed\"].clone():\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "set.call(serde_json::from_str::<serde_json::Value>(r#\"{\"count\":0.0}\"#).unwrap());"
        ),
        "expected set({{ ... }}) -> set.call(serde_json::Value):\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "set.update(move |st| { let mut __map = serde_json::Map::with_capacity(1); __map.insert(\"count\".to_string(), serde_json::to_value((js_as_f64(&st[\"count\"].clone()) + 1.0_f64)).unwrap_or(serde_json::Value::Null)); serde_json::Value::Object(__map) });"
        ),
        "expected set(fn) -> set.update(...):\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let scenes = store.select(move |s| s[\"doc\"].clone()[\"scenes\"].clone());"),
        "expected store(selector) typing s as JsonValue:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let shallow_scenes = store.select(use_shallow(move |s| s[\"doc\"].clone()[\"scenes\"].clone()));"),
        "expected store(useShallow(selector)) typing s as JsonValue:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("store.set_state_fn(move |s| s[\"next\"].clone());"),
        "expected store.setState(fn) -> store.set_state_fn(...):\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let snap = store.get_state()[\"count\"].clone();"),
        "expected store.getState().count:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let rounded = (round.call(1.5_f64) + 1.0_f64);"),
        "expected aliased Callback call:\n{helpers_rs}"
    );
}

#[test]
fn wave5_map_methods_typed_array_set_at_and_for_of_tuples() {
    let app = AppIR {
        name: "wave5-map".to_string(),
        title: "Wave 5 Map".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "useMaps".to_string(),
            params: vec![
                ParamIR {
                    name: "k".to_string(),
                    ty: Some(TypeIR::String),
                    default_value: None,
                },
                ParamIR {
                    name: "arr".to_string(),
                    ty: Some(TypeIR::Named("Float32Array".to_string())),
                    default_value: None,
                },
                ParamIR {
                    name: "src".to_string(),
                    ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                    default_value: None,
                },
                ParamIR {
                    name: "obj".to_string(),
                    ty: Some(TypeIR::Any),
                    default_value: None,
                },
            ],
            return_type: None,
            is_async: false,
            takes_cx: false,
            body: vec![
                StmtIR::Let {
                    name: "m".to_string(),
                    ty: None,
                    init: ExprIR::New {
                        callee: Box::new(ExprIR::Ident("Map".to_string())),
                        args: vec![],
                    },
                    mutable: true,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("m".to_string())),
                    method: "set".to_string(),
                    args: vec![ExprIR::Ident("k".to_string()), ExprIR::NumberLit(42.0)],
                }),
                StmtIR::Let {
                    name: "got".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("m".to_string())),
                        method: "get".to_string(),
                        args: vec![ExprIR::Ident("k".to_string())],
                    },
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("m".to_string())),
                    method: "delete".to_string(),
                    args: vec![ExprIR::Ident("k".to_string())],
                }),
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(ExprIR::Ident("arr".to_string())),
                    method: "set".to_string(),
                    args: vec![ExprIR::Ident("src".to_string()), ExprIR::NumberLit(0.0)],
                }),
                StmtIR::ForOf {
                    binding: "entry".to_string(),
                    iterable: ExprIR::Ident("m".to_string()),
                    body: vec![StmtIR::Expr(ExprIR::Index {
                        object: Box::new(ExprIR::Ident("entry".to_string())),
                        index: Box::new(ExprIR::NumberLit(0.0)),
                    })],
                },
                StmtIR::ForOf {
                    binding: "pair".to_string(),
                    iterable: ExprIR::MethodCall {
                        receiver: Box::new(ExprIR::Ident("Object".to_string())),
                        method: "entries".to_string(),
                        args: vec![ExprIR::Ident("obj".to_string())],
                    },
                    body: vec![StmtIR::Expr(ExprIR::Index {
                        object: Box::new(ExprIR::Ident("pair".to_string())),
                        index: Box::new(ExprIR::NumberLit(1.0)),
                    })],
                },
            ],
        }],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![ComponentIR {
            name: "App".to_string(),
            source_file: "src/main.tsx".to_string(),
            exported: true,
            is_default_export: true,
            props: vec![],
            has_children: false,
            hooks: vec![],
            locals: vec![],
            handlers: vec![],
            body_order: vec![],
            native_directives: vec![],
            body: ViewNodeIR::Text("ok".to_string()),
        }],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains("m.insert(k.clone(), 42.0_f64);")
            && helpers_rs.contains("let got = m.get(&k.clone()).cloned();")
            && helpers_rs.contains("m.remove(&k.clone());"),
        "expected HashMap insert/get/remove:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("arr.set_at(src.clone(), 0.0_f64);"),
        "expected TypedArray set(src, off) to emit set_at:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let entry = (__entry.0.clone(), __entry.1.clone());")
            && helpers_rs.contains("entry.0.clone();"),
        "expected ForOf over Map to bind tuple:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("pair.1.clone();"),
        "expected ForOf over Object.entries to bind tuple:\n{helpers_rs}"
    );
}

#[test]
fn wave5_flatmap_index_default_param_sub_props_alias_and_web_globals() {
    let app = AppIR {
        name: "wave5-misc".to_string(),
        title: "Wave 5 Misc".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![TypeDef::Struct {
            name: "WebHolder".to_string(),
            exported: true,
            fields: vec![
                FieldDef {
                    name: "p".to_string(),
                    rust_name: "p".to_string(),
                    ty: TypeIR::Named("Promise".to_string()),
                    optional: false,
                },
                FieldDef {
                    name: "ws".to_string(),
                    rust_name: "ws".to_string(),
                    ty: TypeIR::Named("WebSocket".to_string()),
                    optional: false,
                },
                FieldDef {
                    name: "uni".to_string(),
                    rust_name: "uni".to_string(),
                    ty: TypeIR::Named("IUniform".to_string()),
                    optional: false,
                },
                FieldDef {
                    name: "win".to_string(),
                    rust_name: "win".to_string(),
                    ty: TypeIR::Named("Window".to_string()),
                    optional: false,
                },
                FieldDef {
                    name: "ev".to_string(),
                    rust_name: "ev".to_string(),
                    ty: TypeIR::Named("ReactPointerEvent".to_string()),
                    optional: false,
                },
                FieldDef {
                    name: "pe".to_string(),
                    rust_name: "pe".to_string(),
                    ty: TypeIR::Named("PointerEvent".to_string()),
                    optional: false,
                },
            ],
        }],
        classes: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "countWords".to_string(),
                params: vec![
                    ParamIR {
                        name: "count".to_string(),
                        ty: Some(TypeIR::Number),
                        default_value: None,
                    },
                    ParamIR {
                        name: "one".to_string(),
                        ty: Some(TypeIR::String),
                        default_value: None,
                    },
                    ParamIR {
                        name: "many".to_string(),
                        ty: Some(TypeIR::String),
                        default_value: Some(ExprIR::Template(vec![
                            TemplatePart::Expr(ExprIR::Ident("one".to_string())),
                            TemplatePart::Literal("s".to_string()),
                        ])),
                    },
                ],
                return_type: Some(TypeIR::String),
                is_async: false,
                takes_cx: false,
                body: vec![StmtIR::Return(Some(ExprIR::Ident("many".to_string())))],
            },
            HelperFnIR {
                name: "checkMisc".to_string(),
                params: vec![
                    ParamIR {
                        name: "items".to_string(),
                        ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                        default_value: None,
                    },
                    ParamIR {
                        name: "style".to_string(),
                        ty: Some(TypeIR::Named("CSSStyleDeclaration".to_string())),
                        default_value: None,
                    },
                ],
                return_type: None,
                is_async: false,
                takes_cx: false,
                body: vec![
                    StmtIR::Let {
                        name: "flat".to_string(),
                        ty: None,
                        init: ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("items".to_string())),
                            method: "flatMap".to_string(),
                            args: vec![ExprIR::ArrowFn {
                                params: vec![
                                    ParamIR {
                                        name: "x".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                    ParamIR {
                                        name: "idx".to_string(),
                                        ty: None,
                                        default_value: None,
                                    },
                                ],
                                body: ArrowBody::Expr(Box::new(ExprIR::ArrayLit(vec![
                                    SpreadItem::Item(ExprIR::Binary {
                                        op: BinaryOp::Add,
                                        left: Box::new(ExprIR::Ident("x".to_string())),
                                        right: Box::new(ExprIR::Ident("idx".to_string())),
                                    }),
                                ]))),
                                is_async: false,
                            }],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "label".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("countWords".to_string())),
                            args: vec![
                                ExprIR::NumberLit(2.0),
                                ExprIR::StringLit("field".to_string()),
                            ],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "w".to_string(),
                        ty: None,
                        init: ExprIR::Binary {
                            op: BinaryOp::Add,
                            left: Box::new(ExprIR::Ident("innerWidth".to_string())),
                            right: Box::new(ExprIR::Ident("innerHeight".to_string())),
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "sRef".to_string(),
                        ty: None,
                        init: ExprIR::Ident("self".to_string()),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "cssRef".to_string(),
                        ty: None,
                        init: ExprIR::Ident("CSS".to_string()),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "wasmRef".to_string(),
                        ty: None,
                        init: ExprIR::Ident("WebAssembly".to_string()),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "fin".to_string(),
                        ty: None,
                        init: ExprIR::Call {
                            callee: Box::new(ExprIR::Ident("isFinite".to_string())),
                            args: vec![ExprIR::NumberLit(3.0)],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "sig1".to_string(),
                        ty: None,
                        init: ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("AbortSignal".to_string())),
                            method: "abort".to_string(),
                            args: vec![],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "sig2".to_string(),
                        ty: None,
                        init: ExprIR::MethodCall {
                            receiver: Box::new(ExprIR::Ident("AbortSignal".to_string())),
                            method: "timeout".to_string(),
                            args: vec![ExprIR::NumberLit(500.0)],
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "cur".to_string(),
                        ty: None,
                        init: ExprIR::Member {
                            object: Box::new(ExprIR::Ident("style".to_string())),
                            property: "cursor".to_string(),
                        },
                        mutable: false,
                    },
                ],
            },
        ],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![
            ComponentIR {
                name: "AliasedComp".to_string(),
                source_file: "src/main.tsx".to_string(),
                exported: true,
                is_default_export: false,
                props: vec![],
                has_children: false,
                hooks: vec![],
                locals: vec![LocalBindingIR {
                    name: "p".to_string(),
                    ty: None,
                    init: ExprIR::Ident("props".to_string()),
                }],
                handlers: vec![],
                body_order: vec![ComponentBodyItem::Local(0)],
                native_directives: vec![],
                body: ViewNodeIR::Text("alias".to_string()),
            },
            ComponentIR {
                name: "App".to_string(),
                source_file: "src/main.tsx".to_string(),
                exported: true,
                is_default_export: true,
                props: vec![],
                has_children: false,
                hooks: vec![],
                locals: vec![],
                handlers: vec![],
                body_order: vec![],
                native_directives: vec![],
                body: ViewNodeIR::ComponentCall {
                    name: "AliasedComp".to_string(),
                    props: vec![],
                    children: vec![],
                    key: None,
                },
            },
        ],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");
    let aliased_rs = find_file(&proj, "src/components/aliased_comp.rs");
    let app_rs = find_file(&proj, "src/components/app.rs");

    assert!(
        types_rs.contains("pub p: Promise,")
            && types_rs.contains("pub ws: WebSocket,")
            && types_rs.contains("pub uni: IUniform,")
            && types_rs.contains("pub win: Window,")
            && types_rs.contains("pub ev: DomEvent,")
            && types_rs.contains("pub pe: DomEvent,"),
        "expected Web and event type mappings:\n{types_rs}"
    );
    assert!(
        helpers_rs.contains("items.iter().enumerate().flat_map(|(__rusty_idx, __rusty_item)| { let x = __rusty_item.clone(); let idx = __rusty_idx as f64; vec![(x + idx)] }).collect::<Vec<_>>()"),
        "expected flatMap with 2nd index param:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("count_words(2.0_f64, \"field\".to_string(), format!(\"{}s\", \"field\".to_string()))"),
        "expected default-param earlier-arg substitution:\n{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let w = (js_window().inner_width + js_window().inner_height);")
            && helpers_rs.contains("let s_ref = js_window();")
            && helpers_rs.contains("let css_ref = js_css();")
            && helpers_rs.contains("let wasm_ref = js_web_assembly();")
            && helpers_rs.contains("let fin = js_is_finite(3.0_f64);")
            && helpers_rs.contains("let sig1 = AbortSignal::abort();")
            && helpers_rs.contains("let sig2 = AbortSignal::timeout(500.0_f64);")
            && helpers_rs.contains("let cur = style.cursor.clone();"),
        "expected browser globals, isFinite, AbortSignal, and CSSStyleDeclaration fields:\n{helpers_rs}"
    );
    assert!(
        aliased_rs.contains("pub fn aliased_comp(cx: &mut Cx, props: serde_json::Value) -> VNode")
            && aliased_rs.contains("let p = props.clone();"),
        "expected props_alias component signature and binding:\n{aliased_rs}"
    );
    assert!(
        app_rs.contains("pub fn app(cx: &mut Cx) -> VNode")
            && app_rs.contains("crate::components::aliased_comp(cx, serde_json::Value::Null)"),
        "expected plain component unchanged and caller passing serde_json::Value::Null:\n{app_rs}"
    );
}

#[test]
fn wave6_equality_null_string_and_mixed_json() {
    let p = |name: &str, ty: TypeIR| ParamIR {
        name: name.to_string(),
        ty: Some(ty),
        default_value: None,
    };
    let id = |name: &str| ExprIR::Ident(name.to_string());
    let bin = |op: BinaryOp, l: ExprIR, r: ExprIR| ExprIR::Binary {
        op,
        left: Box::new(l),
        right: Box::new(r),
    };
    let let_stmt = |name: &str, init: ExprIR| StmtIR::Let {
        name: name.to_string(),
        ty: None,
        init,
        mutable: false,
    };

    let app = AppIR {
        name: "wave6-eq".to_string(),
        title: "Wave 6 Eq".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "makeStr".to_string(),
                is_async: false,
                takes_cx: false,
                params: vec![],
                return_type: Some(TypeIR::String),
                body: vec![StmtIR::Return(Some(ExprIR::StringLit("ok".to_string())))],
            },
            HelperFnIR {
                name: "checks".to_string(),
                is_async: false,
                takes_cx: false,
                params: vec![
                    p("v", TypeIR::JsonValue),
                    p("optV", TypeIR::Option(Box::new(TypeIR::JsonValue))),
                    p("optS", TypeIR::Option(Box::new(TypeIR::String))),
                    p("s", TypeIR::String),
                    p("n", TypeIR::Number),
                    p("flag", TypeIR::Bool),
                ],
                return_type: Some(TypeIR::Void),
                body: vec![
                    let_stmt("v_null", bin(BinaryOp::Eq, id("v"), ExprIR::NullLit)),
                    let_stmt("v_not_null", bin(BinaryOp::Ne, ExprIR::NullLit, id("v"))),
                    let_stmt("opt_null", bin(BinaryOp::Eq, id("optS"), ExprIR::NullLit)),
                    let_stmt("opt_not_null", bin(BinaryOp::Ne, id("optS"), ExprIR::NullLit)),
                    let_stmt("s_null", bin(BinaryOp::Eq, id("s"), ExprIR::NullLit)),
                    let_stmt("s_not_null", bin(BinaryOp::Ne, id("s"), ExprIR::NullLit)),
                    let_stmt(
                        "call_null",
                        bin(
                            BinaryOp::Eq,
                            ExprIR::Call {
                                callee: Box::new(id("makeStr")),
                                args: vec![],
                            },
                            ExprIR::NullLit,
                        ),
                    ),
                    let_stmt(
                        "v_str_eq",
                        bin(BinaryOp::Eq, id("v"), ExprIR::StringLit("foo".to_string())),
                    ),
                    let_stmt(
                        "str_v_ne",
                        bin(BinaryOp::Ne, ExprIR::StringLit("foo".to_string()), id("v")),
                    ),
                    let_stmt(
                        "opt_v_eq",
                        bin(
                            BinaryOp::Eq,
                            id("optV"),
                            ExprIR::StringLit("foo".to_string()),
                        ),
                    ),
                    let_stmt(
                        "str_opt_v_eq",
                        bin(
                            BinaryOp::Eq,
                            ExprIR::StringLit("bar".to_string()),
                            id("optV"),
                        ),
                    ),
                    let_stmt(
                        "opt_s_eq",
                        bin(
                            BinaryOp::Eq,
                            id("optS"),
                            ExprIR::StringLit("foo".to_string()),
                        ),
                    ),
                    let_stmt(
                        "s_eq",
                        bin(BinaryOp::Eq, id("s"), ExprIR::StringLit("foo".to_string())),
                    ),
                    let_stmt("v_eq_s", bin(BinaryOp::Eq, id("v"), id("s"))),
                    let_stmt("s_eq_v", bin(BinaryOp::Eq, id("s"), id("v"))),
                    let_stmt("v_eq_n", bin(BinaryOp::Eq, id("v"), id("n"))),
                    let_stmt("n_ne_v", bin(BinaryOp::Ne, id("n"), id("v"))),
                    let_stmt("v_eq_b", bin(BinaryOp::Eq, id("v"), id("flag"))),
                    let_stmt("b_ne_v", bin(BinaryOp::Ne, id("flag"), id("v"))),
                ],
            },
        ],
        classes: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(helpers_rs.contains("let v_null = v.is_null();"), "{helpers_rs}");
    assert!(helpers_rs.contains("let v_not_null = !v.is_null();"), "{helpers_rs}");
    assert!(helpers_rs.contains("let opt_null = opt_s.is_none();"), "{helpers_rs}");
    assert!(helpers_rs.contains("let opt_not_null = opt_s.is_some();"), "{helpers_rs}");
    assert!(helpers_rs.contains("let s_null = false;"), "{helpers_rs}");
    assert!(helpers_rs.contains("let s_not_null = true;"), "{helpers_rs}");
    assert!(
        helpers_rs.contains("let call_null = { let _ = crate::helpers::make_str(); false };"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let v_str_eq = (v.as_str() == Some(\"foo\"));")
            && helpers_rs.contains("let str_v_ne = (v.as_str() != Some(\"foo\"));"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs
            .contains("let opt_v_eq = (opt_v.as_ref().and_then(|__v| __v.as_str()) == Some(\"foo\"));")
            && helpers_rs.contains(
                "let str_opt_v_eq = (opt_v.as_ref().and_then(|__v| __v.as_str()) == Some(\"bar\"));"
            ),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let opt_s_eq = (opt_s.as_deref() == Some(\"foo\"));")
            && helpers_rs.contains("let s_eq = (s.as_str() == \"foo\");"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let v_eq_s = (js_as_string(&v) == s);")
            && helpers_rs.contains("let s_eq_v = (s == js_as_string(&v));")
            && helpers_rs.contains("let v_eq_n = (js_as_f64(&v) == n);")
            && helpers_rs.contains("let n_ne_v = (n != js_as_f64(&v));")
            && helpers_rs.contains("let v_eq_b = (js_value_truthy(&v) == flag);")
            && helpers_rs.contains("let b_ne_v = (flag != js_value_truthy(&v));"),
        "{helpers_rs}"
    );
}

#[test]
fn wave6_coerce_emitted_return_args_conditional_and_let() {
    let p = |name: &str, ty: TypeIR| ParamIR {
        name: name.to_string(),
        ty: Some(ty),
        default_value: None,
    };
    let id = |name: &str| ExprIR::Ident(name.to_string());
    let cb_ty = TypeIR::Callback {
        params: vec![TypeIR::String],
        ret: Box::new(TypeIR::Void),
    };
    let item_ty = TypeIR::Named("Item".to_string());
    let tsl_ty = TypeIR::Named("TslNode".to_string());
    let make_ret_helper = |name: &str, rt: TypeIR, param_ty: TypeIR, body_stmt: StmtIR| HelperFnIR {
        name: name.to_string(),
        is_async: false,
        takes_cx: false,
        params: vec![p("x", param_ty)],
        return_type: Some(rt),
        body: vec![body_stmt],
    };

    let app = AppIR {
        name: "wave6-coerce".to_string(),
        title: "Wave 6 Coerce".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![TypeDef::Struct {
            name: "Item".to_string(),
            fields: vec![FieldDef {
                name: "id".to_string(),
                rust_name: "id".to_string(),
                ty: TypeIR::String,
                optional: false,
            }],
            exported: true,
        }],
        constants: vec![],
        helpers: vec![
            HelperFnIR {
                name: "onMsg".to_string(),
                is_async: false,
                takes_cx: false,
                params: vec![p("s", TypeIR::String)],
                return_type: Some(TypeIR::Void),
                body: vec![],
            },
            HelperFnIR {
                name: "takeAll".to_string(),
                is_async: false,
                takes_cx: false,
                params: vec![
                    p("s", TypeIR::String),
                    p("v", TypeIR::JsonValue),
                    p("optS", TypeIR::Option(Box::new(TypeIR::String))),
                    p("cb", cb_ty.clone()),
                ],
                return_type: Some(TypeIR::Void),
                body: vec![],
            },
            make_ret_helper(
                "retStrToJson",
                TypeIR::JsonValue,
                TypeIR::String,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retVoidToJson",
                TypeIR::JsonValue,
                TypeIR::String,
                StmtIR::Return(Some(ExprIR::Call {
                    callee: Box::new(id("onMsg")),
                    args: vec![id("x")],
                })),
            ),
            make_ret_helper(
                "retJsonToStr",
                TypeIR::String,
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToOptStr",
                TypeIR::Option(Box::new(TypeIR::String)),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToOptNum",
                TypeIR::Option(Box::new(TypeIR::Number)),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToOptBool",
                TypeIR::Option(Box::new(TypeIR::Bool)),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToOptJson",
                TypeIR::Option(Box::new(TypeIR::JsonValue)),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToOptItem",
                TypeIR::Option(Box::new(item_ty.clone())),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToVecItem",
                TypeIR::Array(Box::new(item_ty.clone())),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retJsonToItem",
                item_ty.clone(),
                TypeIR::JsonValue,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retArrowToCb",
                cb_ty.clone(),
                TypeIR::String,
                StmtIR::Return(Some(ExprIR::ArrowFn {
                    params: vec![p("msg", TypeIR::String)],
                    body: ArrowBody::Expr(Box::new(ExprIR::Call {
                        callee: Box::new(id("onMsg")),
                        args: vec![id("msg")],
                    })),
                    is_async: false,
                })),
            ),
            make_ret_helper(
                "retHelperToCb",
                cb_ty.clone(),
                TypeIR::String,
                StmtIR::Return(Some(id("onMsg"))),
            ),
            make_ret_helper(
                "retStrToOptStr",
                TypeIR::Option(Box::new(TypeIR::String)),
                TypeIR::String,
                StmtIR::Return(Some(id("x"))),
            ),
            make_ret_helper(
                "retEmptyVoid",
                TypeIR::Void,
                TypeIR::Bool,
                StmtIR::Return(None),
            ),
            make_ret_helper(
                "retEmptyOpt",
                TypeIR::Option(Box::new(TypeIR::String)),
                TypeIR::Bool,
                StmtIR::Return(None),
            ),
            make_ret_helper(
                "retEmptyJson",
                TypeIR::JsonValue,
                TypeIR::Bool,
                StmtIR::Return(None),
            ),
            make_ret_helper(
                "retEmptyStr",
                TypeIR::String,
                TypeIR::Bool,
                StmtIR::Return(None),
            ),
            HelperFnIR {
                name: "useSites".to_string(),
                is_async: false,
                takes_cx: false,
                params: vec![
                    p("cond", TypeIR::Bool),
                    p("v", TypeIR::JsonValue),
                    p("s", TypeIR::String),
                    p("n", TypeIR::Number),
                    p("node", tsl_ty.clone()),
                ],
                return_type: Some(TypeIR::Void),
                body: vec![
                    StmtIR::Let {
                        name: "ls".to_string(),
                        ty: Some(TypeIR::String),
                        init: id("v"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "li".to_string(),
                        ty: Some(item_ty.clone()),
                        init: id("v"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "ln".to_string(),
                        ty: Some(tsl_ty.clone()),
                        init: id("v"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "lv_node".to_string(),
                        ty: Some(TypeIR::JsonValue),
                        init: id("node"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "lc".to_string(),
                        ty: Some(cb_ty.clone()),
                        init: id("onMsg"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "lo".to_string(),
                        ty: Some(TypeIR::Option(Box::new(TypeIR::String))),
                        init: id("s"),
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "cond_exp".to_string(),
                        ty: Some(TypeIR::String),
                        init: ExprIR::Conditional {
                            test: Box::new(id("cond")),
                            consequent: Box::new(id("v")),
                            alternate: Box::new(id("s")),
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "cond_harm".to_string(),
                        ty: None,
                        init: ExprIR::Conditional {
                            test: Box::new(id("cond")),
                            consequent: Box::new(id("v")),
                            alternate: Box::new(id("n")),
                        },
                        mutable: false,
                    },
                    StmtIR::Let {
                        name: "cond_null".to_string(),
                        ty: None,
                        init: ExprIR::Conditional {
                            test: Box::new(id("cond")),
                            consequent: Box::new(id("v")),
                            alternate: Box::new(ExprIR::NullLit),
                        },
                        mutable: false,
                    },
                    StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(id("takeAll")),
                        args: vec![id("v"), id("s"), id("v"), id("onMsg")],
                    }),
                    StmtIR::Expr(ExprIR::Call {
                        callee: Box::new(id("takeAll")),
                        args: vec![id("s"), id("node"), id("s"), id("onMsg")],
                    }),
                ],
            },
        ],
        classes: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains("return serde_json::to_value(x.clone()).unwrap_or(serde_json::Value::Null);"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("return { crate::helpers::on_msg(x.clone()); serde_json::Value::Null };"),
        "{helpers_rs}"
    );
    assert!(helpers_rs.contains("return js_as_string(&x.clone());"), "{helpers_rs}");
    assert!(
        helpers_rs.contains("return x.clone().as_str().map(str::to_string);")
            && helpers_rs.contains("return x.clone().as_f64();")
            && helpers_rs.contains("return x.clone().as_bool();")
            && helpers_rs.contains(
                "return { let __v = x.clone(); if __v.is_null() { None } else { Some(__v) } };"
            )
            && helpers_rs.contains(
                "return serde_json::from_value::<Option<Item>>(x.clone()).unwrap_or(None);"
            )
            && helpers_rs.contains(
                "return serde_json::from_value::<Vec<Item>>(x.clone()).unwrap_or_default();"
            )
            && helpers_rs.contains(
                "return serde_json::from_value::<Item>(x.clone()).unwrap_or_default();"
            ),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "return Callback::new(move |msg: String| { crate::helpers::on_msg(msg.clone()); });"
        ) && helpers_rs.contains(
            "return Callback::new(move |__a0: String| { crate::helpers::on_msg(__a0); });"
        ) && helpers_rs.contains("return Some(x.clone());"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("pub fn ret_empty_void(x: bool) {\n    return;\n}")
            && helpers_rs.contains("return None;")
            && helpers_rs.contains("return serde_json::Value::Null;")
            && helpers_rs.contains("return Default::default();"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let ls: String = js_as_string(&v.clone());")
            && helpers_rs.contains(
                "let li: Item = serde_json::from_value::<Item>(v.clone()).unwrap_or_default();"
            )
            && helpers_rs.contains(
                "let ln: TslNode = serde_json::from_value::<TslNode>(v.clone()).unwrap_or_default();"
            )
            && helpers_rs.contains(
                "let lv_node: serde_json::Value = serde_json::to_value(node.clone()).unwrap_or(serde_json::Value::Null);"
            )
            && helpers_rs.contains(
                "let lc: Callback<String> = Callback::new(move |__a0: String| { crate::helpers::on_msg(__a0); });"
            )
            && helpers_rs.contains("let lo: Option<String> = Some(s.clone());"),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains("let cond_exp: String = if cond { js_as_string(&v.clone()) } else { s.clone() };")
            && helpers_rs.contains(
                "let cond_harm = if cond { v.clone() } else { serde_json::to_value(n).unwrap_or(serde_json::Value::Null) };"
            )
            && helpers_rs.contains(
                "let cond_null = if cond { v.clone() } else { serde_json::Value::Null };"
            ),
        "{helpers_rs}"
    );
    assert!(
        helpers_rs.contains(
            "crate::helpers::take_all(js_as_string(&v.clone()), serde_json::to_value(s.clone()).unwrap_or(serde_json::Value::Null), v.clone().as_str().map(str::to_string), Callback::new(move |__a0: String| { crate::helpers::on_msg(__a0); }));"
        ) && helpers_rs.contains(
            "crate::helpers::take_all(s.clone(), serde_json::to_value(node.clone()).unwrap_or(serde_json::Value::Null), Some(s.clone()), Callback::new(move |__a0: String| { crate::helpers::on_msg(__a0); }));"
        ),
        "{helpers_rs}"
    );
}

#[test]
fn wave6_template_options_maps_react_class_props_and_builtins() {
    let p = |name: &str, ty: TypeIR| ParamIR {
        name: name.to_string(),
        ty: Some(ty),
        default_value: None,
    };
    let id = |name: &str| ExprIR::Ident(name.to_string());
    let mem = |obj: ExprIR, prop: &str| ExprIR::Member {
        object: Box::new(obj),
        property: prop.to_string(),
    };
    let num_map_ty = TypeIR::Map(Box::new(TypeIR::Number), Box::new(TypeIR::String));
    let any_map_ty = TypeIR::Map(Box::new(TypeIR::Any), Box::new(TypeIR::Number));

    let app = AppIR {
        name: "wave6-misc".to_string(),
        title: "Wave 6 Misc".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types: vec![
            TypeDef::Struct {
                name: "Item".to_string(),
                fields: vec![FieldDef {
                    name: "id".to_string(),
                    rust_name: "id".to_string(),
                    ty: TypeIR::String,
                    optional: false,
                }],
                exported: true,
            },
            TypeDef::Struct {
                name: "MapHolder".to_string(),
                fields: vec![
                    FieldDef {
                        name: "byNum".to_string(),
                        rust_name: "by_num".to_string(),
                        ty: num_map_ty.clone(),
                        optional: false,
                    },
                    FieldDef {
                        name: "byAny".to_string(),
                        rust_name: "by_any".to_string(),
                        ty: any_map_ty.clone(),
                        optional: false,
                    },
                ],
                exported: true,
            },
        ],
        constants: vec![],
        helpers: vec![HelperFnIR {
            name: "misc".to_string(),
            is_async: false,
            takes_cx: false,
            params: vec![
                p("optS", TypeIR::Option(Box::new(TypeIR::String))),
                p("optN", TypeIR::Option(Box::new(TypeIR::Number))),
                p("optB", TypeIR::Option(Box::new(TypeIR::Bool))),
                p(
                    "optItem",
                    TypeIR::Option(Box::new(TypeIR::Named("Item".to_string()))),
                ),
                p("nm", num_map_ty),
                p("am", any_map_ty),
                p("kNum", TypeIR::Number),
                p("kJson", TypeIR::JsonValue),
                p("ctx2d", TypeIR::Named("CanvasRenderingContext2D".to_string())),
            ],
            return_type: Some(TypeIR::Void),
            body: vec![
                StmtIR::Let {
                    name: "tpl".to_string(),
                    ty: None,
                    init: ExprIR::Template(vec![
                        TemplatePart::Expr(id("optS")),
                        TemplatePart::Literal("-".to_string()),
                        TemplatePart::Expr(id("optN")),
                        TemplatePart::Literal("-".to_string()),
                        TemplatePart::Expr(id("optB")),
                        TemplatePart::Literal("-".to_string()),
                        TemplatePart::Expr(id("optItem")),
                    ]),
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(id("nm")),
                    method: "set".to_string(),
                    args: vec![id("kNum"), ExprIR::StringLit("v".to_string())],
                }),
                StmtIR::Let {
                    name: "g1".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(id("nm")),
                        method: "get".to_string(),
                        args: vec![id("kNum")],
                    },
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(id("nm")),
                    method: "delete".to_string(),
                    args: vec![id("kNum")],
                }),
                StmtIR::Let {
                    name: "h1".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(id("nm")),
                        method: "has".to_string(),
                        args: vec![id("kNum")],
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "idx1".to_string(),
                    ty: None,
                    init: ExprIR::Index {
                        object: Box::new(id("nm")),
                        index: Box::new(id("kNum")),
                    },
                    mutable: false,
                },
                StmtIR::Expr(ExprIR::MethodCall {
                    receiver: Box::new(id("am")),
                    method: "set".to_string(),
                    args: vec![id("kJson"), ExprIR::NumberLit(1.0)],
                }),
                StmtIR::Let {
                    name: "g2".to_string(),
                    ty: None,
                    init: ExprIR::MethodCall {
                        receiver: Box::new(id("am")),
                        method: "get".to_string(),
                        args: vec![id("kJson")],
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "idx2".to_string(),
                    ty: None,
                    init: ExprIR::Index {
                        object: Box::new(id("am")),
                        index: Box::new(id("kJson")),
                    },
                    mutable: false,
                },
                StmtIR::Let {
                    name: "tb".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "textBaseline"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "ml".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "miterLimit"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "gco".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "globalCompositeOperation"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "sox".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "shadowOffsetX"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "soy".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "shadowOffsetY"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "ise".to_string(),
                    ty: None,
                    init: mem(id("ctx2d"), "imageSmoothingEnabled"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "ls_ref".to_string(),
                    ty: None,
                    init: mem(id("window"), "localStorage"),
                    mutable: false,
                },
                StmtIR::Let {
                    name: "ss_ref".to_string(),
                    ty: None,
                    init: mem(id("window"), "sessionStorage"),
                    mutable: false,
                },
            ],
        }],
        classes: vec![
            ClassDefIR {
                name: "ErrorBoundary".to_string(),
                super_class: Some("React.Component".to_string()),
                fields: vec![],
                constructor_params: vec![],
                constructor_body: vec![],
                methods: vec![ClassMethodIR {
                    name: "getChildren".to_string(),
                    params: vec![],
                    return_type: Some(TypeIR::JsonValue),
                    is_async: false,
                    body: vec![StmtIR::Return(Some(mem(mem(id("this"), "props"), "children")))],
                }],
                exported: true,
            },
            ClassDefIR {
                name: "PureBox".to_string(),
                super_class: Some("PureComponent".to_string()),
                fields: vec![ClassFieldIR {
                    name: "props".to_string(),
                    rust_name: "props".to_string(),
                    ty: TypeIR::String,
                    initial: None,
                }],
                constructor_params: vec![],
                constructor_body: vec![],
                methods: vec![],
                exported: true,
            },
        ],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(
        helpers_rs.contains(
            "opt_s.as_deref().unwrap_or(\"\"), opt_n.map(|__v| __v.to_string()).unwrap_or_default(), opt_b.map(|__v| __v.to_string()).unwrap_or_default(), opt_item.as_ref().map(|__v| format!(\"{__v:?}\")).unwrap_or_default()"
        ),
        "{helpers_rs}"
    );
    assert!(
        types_rs.contains("pub by_num: HashMap<i64, String>,")
            && types_rs.contains("pub by_any: HashMap<String, f64>,"),
        "{types_rs}"
    );
    assert!(
        helpers_rs.contains("nm.insert((k_num as i64), \"v\".to_string());")
            && helpers_rs.contains("let g1 = nm.get(&(k_num as i64)).cloned();")
            && helpers_rs.contains("nm.remove(&(k_num as i64));")
            && helpers_rs.contains("let h1 = nm.contains_key(&(k_num as i64));")
            && helpers_rs.contains("let idx1 = nm.get(&(k_num as i64)).cloned().unwrap_or_default();")
            && helpers_rs.contains("am.insert(js_as_string(&k_json), 1.0_f64);")
            && helpers_rs.contains("let g2 = am.get(&js_as_string(&k_json)).cloned();")
            && helpers_rs.contains("let idx2 = am.get(&js_as_string(&k_json)).cloned().unwrap_or_default();"),
        "{helpers_rs}"
    );
    assert!(
        types_rs.contains("pub(crate) struct ErrorBoundaryInner {\n    pub(crate) base: serde_json::Value,\n    pub(crate) props: serde_json::Value,\n}")
            && types_rs.contains("props: serde_json::Value::Null,")
            && types_rs.contains("self.inner.lock().unwrap().props.clone(); __v }[\"children\"].clone()")
            && types_rs.matches("pub(crate) props:").count() == 2,
        "expected React component props field and no duplicate on PureBox:\n{types_rs}"
    );
    assert!(
        helpers_rs.contains("ctx2d.text_baseline.clone()")
            && helpers_rs.contains("ctx2d.miter_limit")
            && helpers_rs.contains("ctx2d.global_composite_operation.clone()")
            && helpers_rs.contains("ctx2d.shadow_offset_x")
            && helpers_rs.contains("ctx2d.shadow_offset_y")
            && helpers_rs.contains("ctx2d.image_smoothing_enabled")
            && helpers_rs.contains("js_window().local_storage.clone()")
            && helpers_rs.contains("js_window().session_storage.clone()"),
        "{helpers_rs}"
    );
}

fn wave7_s6_gen_helpers(types: Vec<TypeDef>, constants: Vec<LocalBindingIR>, helpers: Vec<HelperFnIR>) -> String {
    let app = AppIR {
        name: "wave7-s6".to_string(),
        title: "Wave 7 S6".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec!["src/main.tsx".to_string()],
        types,
        constants,
        helpers,
        components: vec![],
        classes: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    find_file(&proj, "src/helpers.rs").to_string()
}

fn wave7_s6_p(name: &str, ty: TypeIR) -> ParamIR {
    ParamIR { name: name.to_string(), ty: Some(ty), default_value: None }
}

fn wave7_s6_helper(name: &str, ret: TypeIR, params: Vec<ParamIR>, body: Vec<StmtIR>) -> HelperFnIR {
    HelperFnIR {
        name: name.to_string(),
        params,
        return_type: Some(ret),
        body,
        is_async: false,
        takes_cx: false,
    }
}

#[test]
fn wave7_s6_nullish_conditional_and_option_unification() {
    let id = |s: &str| ExprIR::Ident(s.to_string());
    let num = |n: f64| ExprIR::NumberLit(n);
    let bin = |op: BinaryOp, l: ExprIR, r: ExprIR| ExprIR::Binary {
        op,
        left: Box::new(l),
        right: Box::new(r),
    };
    let helpers = vec![
        wave7_s6_helper(
            "nullNum",
            TypeIR::Number,
            vec![wave7_s6_p("v", TypeIR::JsonValue)],
            vec![StmtIR::Return(Some(bin(BinaryOp::NullishCoalesce, id("v"), num(0.0))))],
        ),
        wave7_s6_helper(
            "nullVec",
            TypeIR::Array(Box::new(TypeIR::String)),
            vec![
                wave7_s6_p("v", TypeIR::JsonValue),
                wave7_s6_p("s", TypeIR::Array(Box::new(TypeIR::String))),
            ],
            vec![StmtIR::Return(Some(bin(BinaryOp::NullishCoalesce, id("v"), id("s"))))],
        ),
        wave7_s6_helper(
            "condOpt",
            TypeIR::Option(Box::new(TypeIR::String)),
            vec![
                wave7_s6_p("cond", TypeIR::Bool),
                wave7_s6_p("s", TypeIR::String),
            ],
            vec![StmtIR::Return(Some(ExprIR::Conditional {
                test: Box::new(id("cond")),
                consequent: Box::new(id("s")),
                alternate: Box::new(ExprIR::NullLit),
            }))],
        ),
        wave7_s6_helper(
            "condUnannot",
            TypeIR::Void,
            vec![
                wave7_s6_p("cond", TypeIR::Bool),
                wave7_s6_p("n", TypeIR::Number),
                wave7_s6_p("s", TypeIR::String),
            ],
            vec![StmtIR::Let {
                name: "u".to_string(),
                ty: None,
                init: ExprIR::Conditional {
                    test: Box::new(id("cond")),
                    consequent: Box::new(id("n")),
                    alternate: Box::new(id("s")),
                },
                mutable: false,
            }],
        ),
        wave7_s6_helper(
            "addMix",
            TypeIR::Number,
            vec![
                wave7_s6_p("a", TypeIR::Number),
                wave7_s6_p("v", TypeIR::JsonValue),
            ],
            vec![StmtIR::Return(Some(bin(BinaryOp::Mul, id("a"), id("v"))))],
        ),
    ];
    let rs = wave7_s6_gen_helpers(vec![], vec![], helpers);
    assert!(
        rs.contains("if __nv.is_null() { 0.0_f64 } else { js_as_f64(&__nv) }"),
        "nullish f64 unification failed:\n{rs}"
    );
    assert!(
        rs.contains("if __nv.is_null() {") && rs.contains("serde_json::from_value::<Vec<String>>(__nv).unwrap_or_default()"),
        "nullish Vec unification failed:\n{rs}"
    );
    assert!(
        rs.contains("Some(") && rs.contains("else { None }") && rs.contains("else { None }"),
        "conditional Option unification failed:\n{rs}"
    );
    assert!(
        rs.contains("let u = if cond {") && rs.contains("serde_json::to_value(n)"),
        "unannotated conditional must unify branches to JsonValue:\n{rs}"
    );
    assert!(
        rs.contains("(a * js_as_f64(&v))"),
        "multiplication of f64 and Value must coerce Value to f64:\n{rs}"
    );
}

#[test]
fn wave7_s6_struct_fields_templates_and_container_keys() {
    let id = |s: &str| ExprIR::Ident(s.to_string());
    let str_ty = TypeIR::String;
    let field = |name: &str, ty: TypeIR, optional: bool| FieldDef {
        name: name.to_string(),
        rust_name: name.to_string(),
        ty,
        optional,
    };
    let types = vec![TypeDef::Struct {
        name: "Cfg".to_string(),
        fields: vec![
            field("count", TypeIR::Number, false),
            field("label", TypeIR::Option(Box::new(str_ty.clone())), false),
            field("title", str_ty.clone(), true),
        ],
        exported: true,
    }];
    let helpers = vec![
        wave7_s6_helper(
            "buildCfg",
            TypeIR::Named("Cfg".to_string()),
            vec![
                wave7_s6_p("v", TypeIR::JsonValue),
                wave7_s6_p("optS", TypeIR::Option(Box::new(str_ty.clone()))),
            ],
            vec![StmtIR::Return(Some(ExprIR::ObjectLit {
                type_hint: Some("Cfg".to_string()),
                spread: None,
                extra_spreads: vec![],
                fields: vec![
                    ObjectFieldIR { key: "count".to_string(), value: ExprIR::Member { object: Box::new(id("v")), property: "count".to_string() } },
                    ObjectFieldIR { key: "label".to_string(), value: id("optS") },
                    ObjectFieldIR { key: "title".to_string(), value: ExprIR::StringLit("hi".to_string()) },
                ],
                computed_fields: vec![],
            }))],
        ),
        wave7_s6_helper(
            "tplRet",
            TypeIR::Option(Box::new(str_ty.clone())),
            vec![wave7_s6_p("optS", TypeIR::Option(Box::new(str_ty.clone())))],
            vec![StmtIR::Return(Some(ExprIR::Template(vec![
                TemplatePart::Literal("v=".to_string()),
                TemplatePart::Expr(id("optS")),
            ])))],
        ),
    ];
    let rs = wave7_s6_gen_helpers(types, vec![], helpers);
    assert!(rs.contains("js_as_f64"), "struct Number field from Value must use js_as_f64:\n{rs}");
    assert!(rs.contains("count: js_as_f64"), "count field:\n{rs}");
    assert!(rs.contains("title: Some("), "optional String field must wrap Some(...):\n{rs}");
    assert!(
        rs.contains("as_deref().unwrap_or(\"\")") && rs.contains("Some(format!(\"v={}\""),
        "template Option<String> in Option<String> return must not double-Some or use Display on Option:\n{rs}"
    );
}

#[test]
fn wave7_s6_sets_map_keys_callbacks_and_assign_ops() {
    let id = |s: &str| ExprIR::Ident(s.to_string());
    let map_ty = TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::Number));
    let str_set_ty = TypeIR::Named("JsSet<String>".to_string());
    let helpers = vec![
        wave7_s6_helper(
            "lookupNumKey",
            TypeIR::Option(Box::new(TypeIR::Number)),
            vec![
                wave7_s6_p("m", map_ty.clone()),
                wave7_s6_p("k", TypeIR::Number),
            ],
            vec![StmtIR::Return(Some(ExprIR::MethodCall {
                receiver: Box::new(id("m")),
                method: "get".to_string(),
                args: vec![id("k")],
            }))],
        ),
        wave7_s6_helper(
            "setHasJsonKey",
            TypeIR::Bool,
            vec![
                wave7_s6_p("s", str_set_ty),
                wave7_s6_p("v", TypeIR::JsonValue),
            ],
            vec![StmtIR::Return(Some(ExprIR::MethodCall {
                receiver: Box::new(id("s")),
                method: "has".to_string(),
                args: vec![id("v")],
            }))],
        ),
        wave7_s6_helper(
            "addAssignVal",
            TypeIR::Number,
            vec![
                wave7_s6_p("base", TypeIR::Number),
                wave7_s6_p("v", TypeIR::JsonValue),
            ],
            vec![
                StmtIR::Let {
                    name: "acc".to_string(),
                    ty: Some(TypeIR::Number),
                    init: id("base"),
                    mutable: true,
                },
                StmtIR::Assign {
                    target: id("acc"),
                    op: AssignOp::AddAssign,
                    value: id("v"),
                },
                StmtIR::Return(Some(id("acc"))),
            ],
        ),
    ];
    let rs = wave7_s6_gen_helpers(vec![], vec![], helpers);
    assert!(
        rs.contains("format!(\"{}\", k)") || rs.contains("m.get(&format!("),
        "HashMap<String, f64>.get(f64 key) must convert numeric key to String:\n{rs}"
    );
    assert!(
        rs.contains("s.has(") && rs.contains("js_as_string"),
        "JsSet<String>.has(Value) must coerce Value key via js_as_string:\n{rs}"
    );
    assert!(
        rs.contains("acc += ") && !rs.contains("acc += v;"),
        "+= on f64 with Value rhs must coerce rhs:\n{rs}"
    );
}

#[test]
fn wave7_s6_void_helper_and_arrow_return_isolation() {
    let id = |s: &str| ExprIR::Ident(s.to_string());
    let helpers = vec![
        wave7_s6_helper(
            "voidWork",
            TypeIR::Void,
            vec![wave7_s6_p("k", TypeIR::String)],
            vec![StmtIR::Expr(ExprIR::StringLit("done".to_string()))],
        ),
        // Simulate an unannotated return type in IR (`None` -> Rust signature returns `()`).
        HelperFnIR {
            name: "implicitUnit".to_string(),
            params: vec![],
            return_type: None,
            body: vec![],
            is_async: false,
            takes_cx: false,
        },
        wave7_s6_helper(
            "callerValue",
            TypeIR::JsonValue,
            vec![],
            vec![StmtIR::Return(Some(ExprIR::Call {
                callee: Box::new(id("implicitUnit")),
                args: vec![],
            }))],
        ),
        wave7_s6_helper(
            "outerClosureNum",
            TypeIR::JsonValue,
            vec![],
            vec![StmtIR::Expr(ExprIR::Call {
                callee: Box::new(ExprIR::Ident("useFn".to_string())),
                args: vec![ExprIR::ArrowFn {
                    params: vec![],
                    body: ArrowBody::Block(vec![StmtIR::Return(Some(ExprIR::NumberLit(7.0)))]),
                    is_async: false,
                }],
            })],
        ),
    ];
    let mut hs = helpers;
    hs.push(wave7_s6_helper(
        "useFn",
        TypeIR::Void,
        vec![wave7_s6_p("cb", TypeIR::Callback { params: vec![], ret: Box::new(TypeIR::Number) })],
        vec![],
    ));
    let rs = wave7_s6_gen_helpers(vec![], vec![], hs);
    assert!(
        rs.contains("pub fn implicit_unit() {"),
        "unannotated helper return type emits unit fn:\n{rs}"
    );
    assert!(
        rs.contains("return { implicit_unit(); serde_json::Value::Null };")
            || rs.contains("return { crate::helpers::implicit_unit(); serde_json::Value::Null };"),
        "call to unit-returning helper in Value-returning fn must emit Value after call:\n{rs}"
    );
    assert!(
        rs.contains("return 7.0_f64;") && !rs.contains("return serde_json::to_value(7.0_f64)"),
        "inner arrow `return` must not be coerced to outer function's Value return type:\n{rs}"
    );
}

fn w7s4_id(name: &str) -> ExprIR {
    ExprIR::Ident(name.to_string())
}

fn w7s4_mc(recv: ExprIR, method: &str, args: Vec<ExprIR>) -> ExprIR {
    ExprIR::MethodCall {
        receiver: Box::new(recv),
        method: method.to_string(),
        args,
    }
}

fn w7s4_arrow1(param: &str, body: ExprIR) -> ExprIR {
    ExprIR::ArrowFn {
        params: vec![ParamIR {
            name: param.to_string(),
            ty: None,
            default_value: None,
        }],
        body: ArrowBody::Expr(Box::new(body)),
        is_async: false,
    }
}

fn w7s4_app(helpers: Vec<HelperFnIR>, classes: Vec<ClassDefIR>) -> AppIR {
    AppIR {
        name: "w7s4".to_string(),
        title: "w7s4".to_string(),
        entry_file: "src/main.tsx".to_string(),
        root_component: "App".to_string(),
        source_files: vec![],
        types: vec![],
        classes,
        constants: vec![],
        helpers,
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    }
}

#[test]
fn wave7_slice4_hashmap_methods_and_iterator_results() {
    let items_member = ExprIR::Member {
        object: Box::new(w7s4_id("this")),
        property: "items".to_string(),
    };

    let methods = vec![ClassMethodIR {
        name: "touch".to_string(),
        params: vec![ParamIR {
            name: "key".to_string(),
            ty: Some(TypeIR::String),
            default_value: None,
        }],
        return_type: None,
        is_async: false,
        body: vec![
            StmtIR::Expr(w7s4_mc(items_member.clone(), "delete", vec![w7s4_id("key")])),
            StmtIR::Expr(w7s4_mc(items_member.clone(), "has", vec![w7s4_id("key")])),
            StmtIR::Expr(w7s4_mc(
                items_member.clone(),
                "set",
                vec![w7s4_id("key"), ExprIR::StringLit("val".to_string())],
            )),
            StmtIR::Let {
                name: "first_key".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(w7s4_mc(w7s4_mc(items_member.clone(), "keys", vec![]), "next", vec![])),
                    property: "value".to_string(),
                },
                mutable: false,
            },
            StmtIR::Let {
                name: "first_pair".to_string(),
                ty: None,
                init: ExprIR::Member {
                    object: Box::new(w7s4_mc(w7s4_mc(items_member.clone(), "entries", vec![]), "next", vec![])),
                    property: "value".to_string(),
                },
                mutable: false,
            },
            StmtIR::Expr(w7s4_mc(
                items_member.clone(),
                "delete",
                vec![ExprIR::Member {
                    object: Box::new(w7s4_mc(
                        w7s4_mc(items_member.clone(), "keys", vec![]),
                        "next",
                        vec![],
                    )),
                    property: "value".to_string(),
                }],
            )),
        ],
    }];

    let cls = ClassDefIR {
        name: "Cache".to_string(),
        super_class: None,
        fields: vec![ClassFieldIR {
            name: "items".to_string(),
            rust_name: "items".to_string(),
            ty: TypeIR::Named("Map".to_string()),
            initial: None,
        }],
        constructor_params: vec![],
        constructor_body: vec![],
        methods,
        exported: true,
    };

    // Typed Map<String, f64> param: set/get/delete/has.
    let num_map_helper = HelperFnIR {
        name: "typedMapOps".to_string(),
        params: vec![
            ParamIR {
                name: "m".to_string(),
                ty: Some(TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::Number),
                )),
                default_value: None,
            },
            ParamIR {
                name: "k".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            },
        ],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(w7s4_mc(
                w7s4_id("m"),
                "set",
                vec![w7s4_id("k"), ExprIR::NumberLit(42.0)],
            )),
            StmtIR::Expr(w7s4_mc(w7s4_id("m"), "delete", vec![w7s4_id("k")])),
            StmtIR::Expr(w7s4_mc(w7s4_id("m"), "has", vec![w7s4_id("k")])),
            StmtIR::ForOf {
                binding: "v".to_string(),
                iterable: w7s4_mc(w7s4_id("m"), "values", vec![]),
                body: vec![],
            },
        ],
    };

    let proj = generate_project(&w7s4_app(vec![num_map_helper], vec![cls]), &CodegenOptions::default())
        .expect("generate project");
    let types_rs = find_file(&proj, "src/types.rs");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(types_rs.contains("pub(crate) items: HashMap<String, serde_json::Value>,"), "{types_rs}");
    assert!(
        types_rs.contains(".remove(&key.clone())")
            && types_rs.contains(".contains_key(&key.clone())")
            && types_rs.contains("if let Some(__dk) = __del_key.as_ref()")
            && !types_rs.contains(".delete(key.clone())"),
        "class HashMap method lowering:\n{types_rs}"
    );
    assert!(
        !types_rs.contains(".next().value"),
        "next().value should be lowered to iterator Option access:\n{types_rs}"
    );
    assert!(
        helpers_rs.contains("m.insert(k.clone(), 42.0_f64);")
            && helpers_rs.contains("m.remove(&k.clone())")
            && helpers_rs.contains("m.contains_key(&k.clone())")
            && !helpers_rs.contains(".values().iter()"),
        "typed HashMap methods and values() ForOf:\n{helpers_rs}"
    );
}

#[test]
fn wave7_slice4_value_iteration_spread_and_methods() {
    let v = w7s4_id("v");
    let helper = HelperFnIR {
        name: "valueOps".to_string(),
        params: vec![
            ParamIR {
                name: "v".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            },
            ParamIR {
                name: "target".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                default_value: None,
            },
        ],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(w7s4_mc(
                v.clone(),
                "map",
                vec![w7s4_arrow1("x", ExprIR::Index {
                    object: Box::new(w7s4_id("x")),
                    index: Box::new(ExprIR::StringLit("k".to_string())),
                })],
            )),
            StmtIR::Expr(w7s4_mc(
                v.clone(),
                "filter",
                vec![w7s4_arrow1("x", ExprIR::BoolLit(true))],
            )),
            StmtIR::ForOf {
                binding: "item".to_string(),
                iterable: v.clone(),
                body: vec![StmtIR::Expr(ExprIR::Index {
                    object: Box::new(w7s4_id("item")),
                    index: Box::new(ExprIR::StringLit("id".to_string())),
                })],
            },
            StmtIR::Let {
                name: "merged".to_string(),
                ty: Some(TypeIR::Array(Box::new(TypeIR::Number))),
                init: ExprIR::ArrayLit(vec![
                    SpreadItem::Spread(v.clone()),
                    SpreadItem::Item(ExprIR::NumberLit(1.0)),
                ]),
                mutable: false,
            },
            StmtIR::Expr(ExprIR::MethodCall {
                receiver: Box::new(w7s4_id("Math")),
                method: "max".to_string(),
                args: vec![ExprIR::Spread(Box::new(v.clone()))],
            }),
            StmtIR::Expr(w7s4_mc(v.clone(), "includes", vec![ExprIR::NumberLit(3.0)])),
            StmtIR::Expr(w7s4_mc(v.clone(), "join", vec![ExprIR::StringLit(", ".to_string())])),
            StmtIR::Expr(w7s4_mc(
                v.clone(),
                "slice",
                vec![ExprIR::NumberLit(0.0), ExprIR::NumberLit(2.0)],
            )),
            StmtIR::Expr(w7s4_mc(v.clone(), "at", vec![ExprIR::NumberLit(0.0)])),
        ],
    };

    let proj = generate_project(&w7s4_app(vec![helper], vec![]), &CodegenOptions::default())
        .expect("generate project");
    let hs = find_file(&proj, "src/helpers.rs");

    assert!(hs.contains("js_iter(&v).iter().map("), "{hs}");
    assert!(hs.contains("js_iter(&v).iter().filter("), "{hs}");
    assert!(hs.contains("for __item in js_iter(&v).iter()"), "{hs}");
    assert!(
        hs.contains("js_iter(&v).iter().map(|__x| js_as_f64(__x))"),
        "spread Value into Vec<f64> must convert via js_as_f64:\n{hs}"
    );
    assert!(hs.contains("__v.push(1.0_f64);"), "{hs}");
    assert!(
        !hs.contains(".copied()"),
        "Value spread must not emit .copied():\n{hs}"
    );
    assert!(hs.contains("__v == __inc_arg"), "Value.includes lowering:\n{hs}");
    assert!(hs.contains("js_iter(&v).iter()"), "{hs}");
    assert!(hs.contains("__slice_src[__start..__end].to_vec()"), "{hs}");
    assert!(!hs.contains("v.join("), "Value.join must not call Value.join:\n{hs}");
    assert!(!hs.contains("v.contains("), "Value.includes must not call Value.contains:\n{hs}");
}

#[test]
fn wave7_slice4_math_min_max_value_spread_no_copied() {
    let helper = HelperFnIR {
        name: "minMaxOps".to_string(),
        params: vec![ParamIR {
            name: "xs".to_string(),
            ty: Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
            default_value: None,
        }],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![StmtIR::Expr(ExprIR::MethodCall {
            receiver: Box::new(w7s4_id("Math")),
            method: "min".to_string(),
            args: vec![
                ExprIR::NumberLit(0.0),
                ExprIR::Spread(Box::new(w7s4_id("xs"))),
            ],
        })],
    };
    let proj = generate_project(&w7s4_app(vec![helper], vec![]), &CodegenOptions::default())
        .expect("generate project");
    let hs = find_file(&proj, "src/helpers.rs");
    assert!(
        hs.contains(".map(|__v| js_as_f64(__v))") && !hs.contains(".copied()"),
        "Math.min(...Vec<Value>) must map js_as_f64 without copied():\n{hs}"
    );
}

#[test]
fn wave7_slice4_await_skips_sync_values_and_callbacks() {
    let sync_helper = HelperFnIR {
        name: "syncLoad".to_string(),
        params: vec![],
        return_type: Some(TypeIR::Array(Box::new(TypeIR::Number))),
        is_async: false,
        takes_cx: false,
        body: vec![StmtIR::Return(Some(ExprIR::ArrayLit(vec![
            SpreadItem::Item(ExprIR::NumberLit(1.0)),
        ])))],
    };
    let async_helper = HelperFnIR {
        name: "asyncLoad".to_string(),
        params: vec![],
        return_type: Some(TypeIR::JsonValue),
        is_async: true,
        takes_cx: false,
        body: vec![StmtIR::Return(Some(ExprIR::NullLit))],
    };

    let async_caller = HelperFnIR {
        name: "caller".to_string(),
        params: vec![
            ParamIR {
                name: "cb".to_string(),
                ty: Some(TypeIR::Callback {
                    params: vec![],
                    ret: Box::new(TypeIR::JsonValue),
                }),
                default_value: None,
            },
            ParamIR {
                name: "val".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            },
            ParamIR {
                name: "unitCb".to_string(),
                ty: Some(TypeIR::Callback {
                    params: vec![],
                    ret: Box::new(TypeIR::Void),
                }),
                default_value: None,
            },
        ],
        return_type: Some(TypeIR::JsonValue),
        is_async: true,
        takes_cx: false,
        body: vec![
            StmtIR::Let {
                name: "r1".to_string(),
                ty: None,
                init: ExprIR::Await(Box::new(w7s4_mc(w7s4_id("cb"), "call", vec![]))),
                mutable: false,
            },
            StmtIR::Expr(ExprIR::Await(Box::new(w7s4_mc(w7s4_id("unitCb"), "call", vec![])))),
            StmtIR::Let {
                name: "r2".to_string(),
                ty: None,
                init: ExprIR::Await(Box::new(w7s4_id("val"))),
                mutable: false,
            },
            StmtIR::Let {
                name: "r3".to_string(),
                ty: None,
                init: ExprIR::Await(Box::new(ExprIR::Call {
                    callee: Box::new(w7s4_id("syncLoad")),
                    args: vec![],
                })),
                mutable: false,
            },
            StmtIR::Return(Some(ExprIR::Await(Box::new(ExprIR::Call {
                callee: Box::new(w7s4_id("asyncLoad")),
                args: vec![],
            })))),
        ],
    };

    let proj = generate_project(
        &w7s4_app(vec![sync_helper, async_helper, async_caller], vec![]),
        &CodegenOptions::default(),
    )
    .expect("generate project");
    let hs = find_file(&proj, "src/helpers.rs");

    assert!(hs.contains("let r1 = cb.call(());"), "{hs}");
    assert!(hs.contains("unit_cb.call(());"), "{hs}");
    assert!(!hs.contains("unit_cb.call(()).await"), "{hs}");
    assert!(hs.contains("let r2 = val.clone();"), "{hs}");
    assert!(hs.contains("let r3 = crate::helpers::sync_load();"), "{hs}");
    assert!(hs.contains("crate::helpers::async_load().await"), "{hs}");
}

#[test]
fn wave7_slice4_js_set_methods_and_iteration() {
    let helper = HelperFnIR {
        name: "setOps".to_string(),
        params: vec![
            ParamIR {
                name: "s".to_string(),
                ty: Some(TypeIR::Named("JsSet<String>".to_string())),
                default_value: None,
            },
            ParamIR {
                name: "k".to_string(),
                ty: Some(TypeIR::String),
                default_value: None,
            },
            ParamIR {
                name: "v".to_string(),
                ty: Some(TypeIR::JsonValue),
                default_value: None,
            },
        ],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(w7s4_mc(w7s4_id("s"), "has", vec![w7s4_id("k")])),
            StmtIR::Expr(w7s4_mc(w7s4_id("s"), "delete", vec![w7s4_id("k")])),
            StmtIR::ForOf {
                binding: "x".to_string(),
                iterable: w7s4_id("s"),
                body: vec![],
            },
            StmtIR::Let {
                name: "s2".to_string(),
                ty: None,
                init: ExprIR::New {
                    callee: Box::new(w7s4_id("Set")),
                    args: vec![w7s4_id("v")],
                },
                mutable: false,
            },
        ],
    };
    let proj = generate_project(&w7s4_app(vec![helper], vec![]), &CodegenOptions::default())
        .expect("generate project");
    let hs = find_file(&proj, "src/helpers.rs");

    assert!(hs.contains("s.has(&k.clone())"), "{hs}");
    assert!(hs.contains("s.delete(&k.clone())"), "{hs}");
    assert!(hs.contains("for __x in s.0.iter()"), "{hs}");
    assert!(
        hs.contains("JsSet::new(js_iter(&v)") && !hs.contains("JsSet::new(v)"),
        "new Set(Value) must iterate via js_iter:\n{hs}"
    );
}

#[test]
fn wave7_slice2_value_property_map_size_ref_optional_and_slice_lowering() {
    let member = |obj: ExprIR, prop: &str| ExprIR::Member {
        object: Box::new(obj),
        property: prop.to_string(),
    };
    let ident = |n: &str| ExprIR::Ident(n.to_string());
    let method = |recv: ExprIR, m: &str, args: Vec<ExprIR>| ExprIR::MethodCall {
        receiver: Box::new(recv),
        method: m.to_string(),
        args,
    };
    let static_call = |m: &str, args: Vec<ExprIR>| ExprIR::MethodCall {
        receiver: Box::new(ident("Object")),
        method: m.to_string(),
        args,
    };

    let helper = HelperFnIR {
        name: "checkMembers".to_string(),
        params: vec![
            ParamIR { name: "v".into(), ty: Some(TypeIR::JsonValue), default_value: None },
            ParamIR { name: "p".into(), ty: Some(TypeIR::Named("Point".into())), default_value: None },
            ParamIR {
                name: "m".into(),
                ty: Some(TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::JsonValue))),
                default_value: None,
            },
            ParamIR { name: "nm".into(), ty: Some(TypeIR::Named("Map".into())), default_value: None },
            ParamIR {
                name: "optV".into(),
                ty: Some(TypeIR::Option(Box::new(TypeIR::JsonValue))),
                default_value: None,
            },
            ParamIR {
                name: "optItem".into(),
                ty: Some(TypeIR::Option(Box::new(TypeIR::Named("Item".into())))),
                default_value: None,
            },
            ParamIR { name: "it".into(), ty: Some(TypeIR::Named("Item".into())), default_value: None },
            ParamIR { name: "rf".into(), ty: Some(TypeIR::Named("RefObject".into())), default_value: None },
        ],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(member(ident("v"), "title")),
            StmtIR::Expr(ExprIR::Binary {
                op: BinaryOp::Add,
                left: Box::new(member(ident("p"), "x")),
                right: Box::new(ExprIR::NumberLit(1.0)),
            }),
            StmtIR::Expr(member(ident("m"), "size")),
            StmtIR::Expr(member(ident("nm"), "size")),
            StmtIR::Expr(member(ident("optV"), "x")),
            StmtIR::Expr(member(ident("optItem"), "name")),
            StmtIR::Expr(member(ident("it"), "name")),
            StmtIR::Expr(member(ident("rf"), "current")),
            StmtIR::Expr(method(ident("v"), "slice", vec![ExprIR::NumberLit(1.0), ExprIR::NumberLit(3.0)])),
            StmtIR::Expr(static_call("keys", vec![ident("v")])),
            StmtIR::Expr(static_call("values", vec![ident("v")])),
            StmtIR::Expr(static_call("entries", vec![ident("v")])),
            StmtIR::Expr(ExprIR::OptionalChain {
                object: Box::new(ident("v")),
                op: OptionalChainOp::Member("name".into()),
            }),
            StmtIR::Expr(ExprIR::OptionalChain {
                object: Box::new(ident("optV")),
                op: OptionalChainOp::Member("x".into()),
            }),
            StmtIR::Expr(method(ident("v"), "next", vec![])),
        ],
    };

    let app = AppIR {
        name: "wave7-s2".into(),
        title: "Wave 7 Slice 2".into(),
        entry_file: "src/main.tsx".into(),
        root_component: "App".into(),
        source_files: vec!["src/main.tsx".into()],
        types: vec![
            TypeDef::Alias { name: "Point".into(), target: TypeIR::JsonValue, exported: true },
            TypeDef::Struct {
                name: "Item".into(),
                exported: true,
                fields: vec![FieldDef { name: "name".into(), rust_name: "name".into(), ty: TypeIR::String, optional: false }],
            },
        ],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");

    assert!(helpers_rs.contains("v[\"title\"].clone()"), "{helpers_rs}");
    assert!(!helpers_rs.contains("v.title"), "{helpers_rs}");
    assert!(helpers_rs.contains("js_as_f64(") && helpers_rs.contains("p[\"x\"].clone()"), "{helpers_rs}");
    assert!(!helpers_rs.contains("p.x"), "{helpers_rs}");
    assert!(helpers_rs.contains("(m.len() as f64)") && helpers_rs.contains("(nm.len() as f64)"), "{helpers_rs}");
    assert!(helpers_rs.contains("opt_v.as_ref().map(") && helpers_rs.contains("unwrap_or(serde_json::Value::Null)"), "{helpers_rs}");
    assert!(helpers_rs.contains("opt_item.as_ref().unwrap().name"), "{helpers_rs}");
    assert!(helpers_rs.contains("it.name") && !helpers_rs.contains("it[\"name\"]"), "{helpers_rs}");
    assert!(helpers_rs.contains("rf.get()") && !helpers_rs.contains("rf.current"), "{helpers_rs}");
    assert!(helpers_rs.contains("__slice_src[__start..__end].to_vec()"), "{helpers_rs}");
    assert!(helpers_rs.contains("js_object_keys(&v)")
        && helpers_rs.contains("js_object_values(&v)")
        && helpers_rs.contains("js_object_entries(&v)"), "{helpers_rs}");
    assert!(helpers_rs.contains("v[\"name\"].clone()"), "{helpers_rs}");
}

#[test]
fn wave7_slice2_cross_module_ambiguous_alias_return_type_resolves_to_json() {
    let obj_lit = ExprIR::ObjectLit {
        type_hint: None,
        spread: None,
        extra_spreads: vec![],
        computed_fields: vec![],
        fields: vec![
            ObjectFieldIR { key: "x".into(), value: ExprIR::NumberLit(1.0) },
            ObjectFieldIR { key: "y".into(), value: ExprIR::NumberLit(2.0) },
        ],
    };

    let app = AppIR {
        name: "wave7-s2-mod".into(),
        title: "Wave 7 Slice 2 Mod".into(),
        entry_file: "src/main.ts".into(),
        root_component: "App".into(),
        source_files: vec!["src/lib_types.ts".into(), "src/other.ts".into(), "src/geo.ts".into(), "src/main.ts".into()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![
            ModuleIR {
                source_path: "src/lib_types.ts".into(),
                mod_path: vec!["lib_types".into()],
                imports: vec![],
                named_exports: vec!["Point".into()],
                default_export: None,
                re_exports: vec![],
                types: vec![TypeDef::Alias { name: "Point".into(), target: TypeIR::JsonValue, exported: true }],
                classes: vec![],
                constants: vec![],
                contexts: vec![],
                helpers: vec![],
                components: vec![],
            },
            ModuleIR {
                source_path: "src/other.ts".into(),
                mod_path: vec!["other".into()],
                imports: vec![],
                named_exports: vec!["Point".into()],
                default_export: None,
                re_exports: vec![],
                types: vec![TypeDef::Struct {
                    name: "Point".into(),
                    exported: true,
                    fields: vec![FieldDef { name: "x".into(), rust_name: "x".into(), ty: TypeIR::Number, optional: false }],
                }],
                classes: vec![],
                constants: vec![],
                contexts: vec![],
                helpers: vec![],
                components: vec![],
            },
            ModuleIR {
                source_path: "src/geo.ts".into(),
                mod_path: vec!["geo".into()],
                imports: vec![ModuleImportIR {
                    source: "./lib_types".into(),
                    resolved_module: Some("src/lib_types.ts".into()),
                    specifiers: vec![ImportSpecIR { imported: "Point".into(), local: "Point".into(), is_type: true }],
                }],
                named_exports: vec!["world".into()],
                default_export: None,
                re_exports: vec![],
                types: vec![],
                classes: vec![],
                constants: vec![],
                contexts: vec![],
                helpers: vec![HelperFnIR {
                    name: "world".into(),
                    params: vec![],
                    return_type: Some(TypeIR::Named("Point".into())),
                    is_async: false,
                    takes_cx: false,
                    body: vec![StmtIR::Return(Some(obj_lit))],
                }],
                components: vec![],
            },
            ModuleIR {
                source_path: "src/main.ts".into(),
                mod_path: vec!["main".into()],
                imports: vec![ModuleImportIR {
                    source: "./geo".into(),
                    resolved_module: Some("src/geo.ts".into()),
                    specifiers: vec![ImportSpecIR { imported: "world".into(), local: "world".into(), is_type: false }],
                }],
                named_exports: vec![],
                default_export: None,
                re_exports: vec![],
                types: vec![],
                classes: vec![],
                constants: vec![],
                contexts: vec![],
                helpers: vec![HelperFnIR {
                    name: "run".into(),
                    params: vec![],
                    return_type: None,
                    is_async: false,
                    takes_cx: false,
                    body: vec![
                        StmtIR::Let {
                            name: "p".into(),
                            ty: None,
                            init: ExprIR::Call {
                                callee: Box::new(ExprIR::Ident("world".into())),
                                args: vec![],
                            },
                            mutable: false,
                        },
                        StmtIR::Expr(ExprIR::Member {
                            object: Box::new(ExprIR::Ident("p".into())),
                            property: "x".into(),
                        }),
                    ],
                }],
                components: vec![],
            },
        ],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };

    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let main_rs = find_file(&proj, "src/modules/main.rs");
    assert!(main_rs.contains("p[\"x\"].clone()"), "{main_rs}");
    assert!(!main_rs.contains("p.x"), "{main_rs}");
}

#[test]
fn wave7_slice2_ref_current_assignments_and_updates() {
    let member = |obj: ExprIR, prop: &str| ExprIR::Member {
        object: Box::new(obj),
        property: prop.to_string(),
    };
    let helper = HelperFnIR {
        name: "touchRefs".to_string(),
        params: vec![
            ParamIR { name: "nref".into(), ty: Some(TypeIR::Named("RefHandle<f64>".into())), default_value: None },
            ParamIR { name: "rf".into(), ty: Some(TypeIR::Named("RefObject".into())), default_value: None },
        ],
        return_type: None,
        is_async: false,
        takes_cx: false,
        body: vec![
            StmtIR::Expr(ExprIR::Update {
                target: Box::new(member(ExprIR::Ident("nref".into()), "current")),
                op: UpdateOp::Inc,
                prefix: true,
            }),
            StmtIR::Assign {
                target: member(member(ExprIR::Ident("rf".into()), "current"), "value"),
                op: AssignOp::Assign,
                value: ExprIR::StringLit("hello".into()),
            },
        ],
    };
    let app = AppIR {
        name: "wave7-s2-ref".into(),
        title: "Ref".into(),
        entry_file: "src/main.tsx".into(),
        root_component: "App".into(),
        source_files: vec!["src/main.tsx".into()],
        types: vec![],
        classes: vec![],
        constants: vec![],
        helpers: vec![helper],
        contexts: vec![],
        shaders: vec![],
        assets: vec![],
        components: vec![],
        routes: vec![],
        modules: vec![],
        stylesheet: CssStylesheet::default(),
        diagnostics: vec![],
    };
    let proj = generate_project(&app, &CodegenOptions::default()).expect("generate project");
    let helpers_rs = find_file(&proj, "src/helpers.rs");
    assert!(helpers_rs.contains("__r.update(|__v| *__v += 1.0_f64); __r.get()"), "{helpers_rs}");
    assert!(!helpers_rs.contains("nref.current"), "{helpers_rs}");
    assert!(helpers_rs.contains("rf.update(|__cur|"), "{helpers_rs}");
    assert!(!helpers_rs.contains("rf.current"), "{helpers_rs}");
}
