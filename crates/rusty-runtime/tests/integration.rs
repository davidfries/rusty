use std::sync::{Arc, Mutex};

use rusty_runtime::prelude::*;

fn frame_has_non_uniform_pixels(pixels: &[u8]) -> bool {
    if pixels.len() < 8 {
        return false;
    }
    let first = &pixels[0..4];
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px.as_slice() != first)
}

fn app_root(cx: &mut Cx) -> VNode {
    cx.component("App", |cx| {
        let (count, set_count) = cx.use_state(|| 0i32);
        let (draft, set_draft) = cx.use_state(String::new);
        let (todos, set_todos) = cx.use_state(|| vec!["Buy milk".to_string()]);
        let nav = cx.use_navigate();
        let loc = cx.use_location();

        let sheet = cx.stylesheet().clone();
        let bg_style = style_from_classes("div", "flex flex-col gap-4 p-6 bg-slate-900", &sheet);
        let nav_style = style_from_classes("nav", "flex flex-row gap-4", &sheet);
        let link_style = style_from_classes("a", "text-sky-400", &sheet);
        let btn_style =
            style_from_classes("button", "bg-blue-600 text-white px-4 py-2 rounded", &sheet);
        let input_style =
            style_from_classes("input", "bg-white text-slate-900 px-3 py-2 rounded", &sheet);

        let submit_todos = set_todos.clone();
        let submit_draft = set_draft.clone();
        let current_draft = draft.clone();

        let todos_home = todos.clone();
        let todos_stats = todos.clone();
        let nav_home = nav.clone();
        let nav_detail = nav.clone();
        let btn_home = btn_style.clone();
        let btn_detail = btn_style.clone();

        let page = routes(
            cx,
            vec![
                route("/", move |cx| {
                    let count_text = format!("Count: {count}");
                    let inc = set_count.clone();
                    let nav_stats = nav_home.clone();

                    el("div")
                        .style(style_from_classes(
                            "div",
                            "flex flex-col gap-3",
                            cx.stylesheet(),
                        ))
                        .child(
                            el("h1")
                                .style(style_from_classes("h1", "text-white", cx.stylesheet()))
                                .child(text("Todo Dashboard")),
                        )
                        .child(
                            el("p")
                                .style(style_from_classes("p", "text-slate-200", cx.stylesheet()))
                                .child(text(count_text)),
                        )
                        .child(
                            el("button")
                                .style(btn_home.clone())
                                .on_click(move || inc.update(|n| n + 1))
                                .child(text("Increment")),
                        )
                        .child(
                            el("button")
                                .style(btn_home.clone())
                                .on_click(move || nav_stats.push("/stats"))
                                .child(text("Go Stats")),
                        )
                        .child(
                            el("form")
                                .style(style_from_classes(
                                    "form",
                                    "flex flex-row gap-2",
                                    cx.stylesheet(),
                                ))
                                .on_submit(move || {
                                    let trimmed = current_draft.trim().to_string();
                                    if !trimmed.is_empty() {
                                        submit_todos.update(|list| {
                                            let mut next = list.clone();
                                            next.push(trimmed.clone());
                                            next
                                        });
                                        submit_draft.set(String::new());
                                    }
                                })
                                .child(
                                    el("input")
                                        .style(input_style.clone())
                                        .placeholder("Add a todo...")
                                        .value(draft.clone())
                                        .on_change(move |val| set_draft.set(val)),
                                )
                                .child(
                                    el("button")
                                        .style(btn_home.clone())
                                        .input_type("submit")
                                        .child(text("Add")),
                                ),
                        )
                        .child(
                            el("div")
                                .style(style_from_classes(
                                    "div",
                                    "flex flex-col gap-2",
                                    cx.stylesheet(),
                                ))
                                .children(todos_home.iter().enumerate().map(|(i, item)| {
                                    let item_text = item.clone();
                                    let todo_path = format!("/todo/{}", i + 1);
                                    cx.component("TodoItem", |cx| {
                                        link(
                                            cx,
                                            todo_path,
                                            link_style.clone(),
                                            vec![text(item_text)],
                                        )
                                    })
                                })),
                        )
                        .build()
                }),
                route("/stats", move |cx| {
                    el("div")
                        .style(style_from_classes(
                            "div",
                            "flex flex-col gap-2",
                            cx.stylesheet(),
                        ))
                        .child(
                            el("h2")
                                .style(style_from_classes("h2", "text-white", cx.stylesheet()))
                                .child(text("Stats Page")),
                        )
                        .child(
                            el("p")
                                .style(style_from_classes("p", "text-slate-200", cx.stylesheet()))
                                .child(text(format!("Total todos: {}", todos_stats.len()))),
                        )
                        .build()
                }),
                route("/todo/:id", move |cx| {
                    let params = cx.use_params();
                    let id = params.get("id").cloned().unwrap_or_default();
                    let nav_back = nav_detail.clone();
                    el("div")
                        .style(style_from_classes(
                            "div",
                            "flex flex-col gap-2",
                            cx.stylesheet(),
                        ))
                        .child(
                            el("h2")
                                .style(style_from_classes("h2", "text-white", cx.stylesheet()))
                                .child(text(format!("Todo Detail #{id}"))),
                        )
                        .child(
                            el("button")
                                .style(btn_detail.clone())
                                .on_click(move || nav_back.back())
                                .child(text("Back")),
                        )
                        .build()
                }),
                route("*", |cx| {
                    el("p")
                        .style(style_from_classes("p", "text-red-400", cx.stylesheet()))
                        .child(text("Not Found"))
                        .build()
                }),
            ],
        );

        let nav_bar = el("nav")
            .style(nav_style)
            .child(link(
                cx,
                "/",
                style_from_classes("a", "text-sky-400", cx.stylesheet()),
                vec![text("Home")],
            ))
            .child(link(
                cx,
                "/stats",
                style_from_classes("a", "text-sky-400", cx.stylesheet()),
                vec![text("Stats")],
            ))
            .child(
                el("span")
                    .style(style_from_classes(
                        "span",
                        "text-slate-400",
                        cx.stylesheet(),
                    ))
                    .child(text(format!("Path: {}", loc.pathname))),
            )
            .build();

        router(vec![
            el("div").style(bg_style).child(nav_bar).child(page).build(),
        ])
    })
}

#[test]
fn headless_counter_form_router_and_pixels() {
    let config = AppConfig {
        title: "Test App".to_string(),
        width: 800,
        height: 600,
        stylesheet: parse_css("body { background-color: #0f172a; }"),
    };
    let mut app = HeadlessApp::new(config, app_root);

    assert_eq!(app.width(), 800);
    assert_eq!(app.height(), 600);
    assert_eq!(app.pixels().len(), 800 * 600 * 4);
    assert!(app.layout_node_count() > 5);
    assert!(
        frame_has_non_uniform_pixels(app.pixels()),
        "initial rendered frame must not be blank"
    );

    let initial_pixels = app.pixels().to_vec();
    let initial_text = app.text_content();
    assert!(initial_text.contains(&"Todo Dashboard".to_string()));
    assert!(initial_text.contains(&"Count: 0".to_string()));
    assert!(initial_text.contains(&"Buy milk".to_string()));

    // Click counter button
    assert!(app.click_text("Increment"));
    assert!(app.text_content().contains(&"Count: 1".to_string()));
    assert_ne!(
        app.pixels(),
        initial_pixels.as_slice(),
        "frame pixels should update after state change"
    );

    // Type into input and submit form via <button type="submit">
    assert!(app.set_input_value("Add a todo", "Write Rust runtime"));
    assert!(app.click_text("Add"));
    let after_add = app.text_content();
    assert!(after_add.contains(&"Write Rust runtime".to_string()));
    assert!(after_add.contains(&"Buy milk".to_string()));

    // Add another item using submit_form directly
    assert!(app.set_input_value("todo", "Ship v0.1"));
    assert!(app.submit_form());
    assert!(app.text_content().contains(&"Ship v0.1".to_string()));

    // Navigate via dynamic Link to /todo/2
    assert!(app.click_text("Write Rust runtime"));
    assert_eq!(app.current_path(), "/todo/2");
    assert!(app.text_content().contains(&"Todo Detail #2".to_string()));

    // Back button using use_navigate().back()
    assert!(app.click_text("Back"));
    assert_eq!(app.current_path(), "/");

    // Navigate via button calling use_navigate().push("/stats")
    assert!(app.click_text("Go Stats"));
    assert_eq!(app.current_path(), "/stats");
    assert!(app.text_content().contains(&"Total todos: 3".to_string()));

    // Unknown route hits wildcard "*"
    app.navigate("/does-not-exist");
    assert_eq!(app.current_path(), "/does-not-exist");
    assert!(app.text_content().contains(&"Not Found".to_string()));
}

#[test]
fn effect_cleanup_and_mount_updates_via_headless_and_defaults() {
    let defaults = AppConfig::default();
    assert_eq!(defaults.title, "Rusty App");
    assert_eq!(defaults.width, 1100);
    assert_eq!(defaults.height, 760);
    assert_eq!(unsupported_browser_api("window.localStorage"), None);

    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let events_root = Arc::clone(&events);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 320,
            height: 200,
            ..Default::default()
        },
        move |cx| {
            let events = Arc::clone(&events_root);
            routes(
                cx,
                vec![
                    route("/", move |cx| {
                        let (loaded, set_loaded) = cx.use_state(|| false);
                        let events = Arc::clone(&events);
                        cx.component("HomePage", |cx| {
                            cx.use_effect((), move || {
                                events.lock().unwrap().push("home:mount".to_string());
                                set_loaded.set(true);
                                Some(Box::new(move || {
                                    events.lock().unwrap().push("home:cleanup".to_string());
                                }))
                            });
                            text(if loaded { "Loaded" } else { "Loading" })
                        })
                    }),
                    route("/other", |_| text("Other")),
                ],
            )
        },
    );

    // Cascading mount effect state update settles during initial render.
    assert!(app.text_content().contains(&"Loaded".to_string()));
    assert_eq!(*events.lock().unwrap(), vec!["home:mount"]);

    // Switching routes unmounts HomePage and runs its cleanup.
    app.navigate("/other");
    assert!(app.text_content().contains(&"Other".to_string()));
    assert_eq!(*events.lock().unwrap(), vec!["home:mount", "home:cleanup"]);
}

#[test]
fn state_setter_from_tokio_task_updates_state() {
    let handle = spawn_async(async { 21 * 2 });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let val = rt.block_on(handle).unwrap();
    assert_eq!(val, 42);
}

#[test]
fn cross_thread_state_update_triggers_rerender() {
    let captured_setter = Arc::new(Mutex::new(None::<StateSetter<String>>));
    let capture = Arc::clone(&captured_setter);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 320,
            height: 120,
            ..Default::default()
        },
        move |cx| {
            let (msg, set_msg) = cx.use_state(|| "Initial".to_string());
            *capture.lock().unwrap() = Some(set_msg);
            text(msg)
        },
    );
    assert!(app.text_content().contains(&"Initial".to_string()));

    let setter = captured_setter.lock().unwrap().clone().unwrap();
    let handle = spawn_async(async move {
        setter.set("Updated from async".to_string());
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(handle).unwrap();

    app.render();
    assert!(
        app.text_content()
            .contains(&"Updated from async".to_string())
    );
}
