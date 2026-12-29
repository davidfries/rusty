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

#[test]
fn hover_propagates_text_color_to_child_text() {
    let mut app = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 100,
            ..Default::default()
        },
        |_| {
            let mut btn_style = NativeStyle {
                display: Some(Display::Flex),
                width: Some(Dimension::Px(200.0)),
                height: Some(Dimension::Px(60.0)),
                padding: Edges::all(Dimension::Px(12.0)),
                background_color: Some(Color::rgb(15, 23, 42)),
                color: Some(Color::rgb(255, 255, 255)),
                ..Default::default()
            };
            btn_style.hover = Some(Box::new(NativeStyle {
                color: Some(Color::rgb(255, 0, 0)),
                ..Default::default()
            }));
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(240.0)),
                    height: Some(Dimension::Px(100.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    ..Default::default()
                })
                .child(el("button").style(btn_style).child(text("HELLO")))
                .build()
        },
    );

    let has_dominant_red = |pixels: &[u8]| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > 180 && px[1] < 80 && px[2] < 80)
    };

    assert!(
        !has_dominant_red(app.pixels()),
        "child text should not be red before hover"
    );
    app.hover_at(40.0, 25.0);
    assert!(
        has_dominant_red(app.pixels()),
        "parent :hover color should propagate to child text"
    );
}

#[test]
fn disabled_button_and_opacity_zero_overlay_click_rules() {
    let parent_clicks = Arc::new(Mutex::new(0usize));
    let underlay_clicks = Arc::new(Mutex::new(0usize));
    let pc = Arc::clone(&parent_clicks);
    let uc = Arc::clone(&underlay_clicks);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 200,
            ..Default::default()
        },
        move |_| {
            let pc = Arc::clone(&pc);
            let uc = Arc::clone(&uc);
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(200.0)),
                    ..Default::default()
                })
                .child(
                    el("div")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(60.0)),
                            ..Default::default()
                        })
                        .on_click(move || *pc.lock().unwrap() += 1)
                        .child(
                            el("button")
                                .disabled(true)
                                .style(NativeStyle {
                                    width: Some(Dimension::Px(120.0)),
                                    height: Some(Dimension::Px(40.0)),
                                    ..Default::default()
                                })
                                .child(text("Disabled")),
                        ),
                )
                .child(
                    el("div")
                        .style(NativeStyle {
                            position: Some(Position::Relative),
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(60.0)),
                            ..Default::default()
                        })
                        .child(
                            el("button")
                                .style(NativeStyle {
                                    width: Some(Dimension::Px(120.0)),
                                    height: Some(Dimension::Px(40.0)),
                                    ..Default::default()
                                })
                                .on_click(move || *uc.lock().unwrap() += 1)
                                .child(text("Underlay")),
                        )
                        .child(
                            el("div")
                                .style(NativeStyle {
                                    position: Some(Position::Absolute),
                                    inset: Edges::all(Dimension::Px(0.0)),
                                    opacity: Some(0.0),
                                    ..Default::default()
                                })
                                .on_click(|| {}),
                        ),
                )
                .build()
        },
    );

    assert!(!app.click_text("Disabled"));
    assert!(!app.click_at(30.0, 20.0));
    assert_eq!(*parent_clicks.lock().unwrap(), 0);

    // Click right through the opacity: 0 overlay onto the underlay button.
    assert!(app.click_at(30.0, 80.0));
    assert_eq!(*underlay_clicks.lock().unwrap(), 1);
}

#[test]
fn sibling_inputs_identical_placeholder_distinct_focus_keys() {
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::layout::compute_layout;

    let tree = el("div")
        .child(el("input").placeholder("Filter"))
        .child(el("input").placeholder("Filter"))
        .build();
    let layout = compute_layout(&tree, 400.0, 200.0, &FontEngine::new());
    let keys: Vec<&str> = layout
        .nodes
        .iter()
        .filter(|n| n.is_input())
        .map(|n| n.focus_key.as_str())
        .collect();
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1]);
}

#[test]
fn multiline_textarea_renders_multiple_lines_and_wraps_long_words() {
    use rusty_runtime::font::FontEngine;

    let engine = FontEngine::new();
    let wrapped = engine.wrap_text(
        "SUPERCALIFRAGILISTICEXPIALIDOCIOUS",
        16.0,
        FontWeight::Normal,
        0.0,
        Some(60.0),
    );
    assert!(wrapped.len() >= 3, "long word must wrap across lines");

    let app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 200,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(200.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    padding: Edges::all(Dimension::Px(10.0)),
                    ..Default::default()
                })
                .child(
                    el("textarea")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(120.0)),
                            padding: Edges::all(Dimension::Px(6.0)),
                            background_color: Some(Color::rgb(255, 255, 255)),
                            color: Some(Color::rgb(0, 0, 0)),
                            font_size: Some(16.0),
                            ..Default::default()
                        })
                        .value("FIRST\nSECOND\nTHIRD"),
                )
                .build()
        },
    );

    let width = app.width() as usize;
    let pixels = app.pixels();
    let row_has_dark_ink = |y: usize| {
        (16..180).any(|x| {
            let off = (y * width + x) * 4;
            pixels[off] < 120 && pixels[off + 1] < 120 && pixels[off + 2] < 120
        })
    };
    let line_height = FontEngine::resolve_line_height(16.0, None) as usize;
    let band_has_ink = |band_idx: usize| {
        let start = 16 + band_idx * line_height;
        (start..start + line_height).any(row_has_dark_ink)
    };
    assert!(band_has_ink(0), "first textarea line must render ink");
    assert!(band_has_ink(1), "second textarea line must render ink");
    assert!(band_has_ink(2), "third textarea line must render ink");
}

#[test]
fn rounded_clip_mask_intersection_clips_nested_child_and_text() {
    let app = HeadlessApp::new(
        AppConfig {
            width: 160,
            height: 160,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(160.0)),
                    height: Some(Dimension::Px(160.0)),
                    background_color: Some(Color::rgb(0, 0, 0)),
                    ..Default::default()
                })
                .child(
                    el("div")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(120.0)),
                            height: Some(Dimension::Px(120.0)),
                            border_radius: Some(40.0),
                            overflow_x: Some(Overflow::Hidden),
                            overflow_y: Some(Overflow::Hidden),
                            background_color: Some(Color::rgb(20, 20, 20)),
                            ..Default::default()
                        })
                        .child(
                            el("div")
                                .style(NativeStyle {
                                    width: Some(Dimension::Px(120.0)),
                                    height: Some(Dimension::Px(120.0)),
                                    border_radius: Some(4.0),
                                    overflow_x: Some(Overflow::Hidden),
                                    overflow_y: Some(Overflow::Hidden),
                                    background_color: Some(Color::rgb(0, 255, 0)),
                                    color: Some(Color::rgb(255, 0, 0)),
                                    ..Default::default()
                                })
                                .child(text("XXXXXXXX")),
                        ),
                )
                .build()
        },
    );

    let width = app.width() as usize;
    let pixels = app.pixels();
    // Pixel (2, 2) lies outside the outer container's r=40 rounded corner, even though
    // it lies inside the inner container's r=4 rounded corner.
    let corner_off = (2 * width + 2) * 4;
    assert_eq!(
        (
            pixels[corner_off],
            pixels[corner_off + 1],
            pixels[corner_off + 2]
        ),
        (0, 0, 0),
        "outer rounded clip mask must not be dropped by nested clipped child"
    );

    // Center pixel (60, 60) should be inside both masks (green bg or red text).
    let center_off = (60 * width + 60) * 4;
    assert!(
        pixels[center_off] > 0 || pixels[center_off + 1] > 0,
        "interior of nested rounded containers should render"
    );
}

#[test]
fn router_forward_go_percent_decode_and_slashes() {
    use rusty_runtime::router::match_route;

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 120,
            ..Default::default()
        },
        |cx| {
            let nav = cx.use_navigate();
            let nav_fwd = nav.clone();
            let nav_back = nav.clone();
            let nav_go = nav.clone();
            let page = routes(
                cx,
                vec![
                    route("/", |_| text("Home")),
                    route("/users/:name", |cx| {
                        let name = cx.use_params().get("name").cloned().unwrap_or_default();
                        text(format!("User: {name}"))
                    }),
                    route("/final", |_| text("Final")),
                ],
            );
            el("div")
                .child(page)
                .child(
                    el("button")
                        .on_click(move || nav_back.back())
                        .child(text("Back")),
                )
                .child(
                    el("button")
                        .on_click(move || nav_fwd.forward())
                        .child(text("Forward")),
                )
                .child(
                    el("button")
                        .on_click(move || nav_go.go(-2))
                        .child(text("GoMinus2")),
                )
                .build()
        },
    );

    app.navigate("//users///Jane%20Doe/");
    assert_eq!(app.current_path(), "/users/Jane%20Doe");
    assert!(app.text_content().contains(&"User: Jane Doe".to_string()));

    app.navigate("/final");
    assert!(app.text_content().contains(&"Final".to_string()));

    assert!(app.click_text("GoMinus2"));
    assert_eq!(app.current_path(), "/");
    assert!(app.click_text("Forward"));
    assert_eq!(app.current_path(), "/users/Jane%20Doe");
    assert!(app.click_text("Back"));
    assert_eq!(app.current_path(), "/");

    let params = match_route("/items/:label", "/items/hello%20world").unwrap();
    assert_eq!(params.get("label").map(String::as_str), Some("hello world"));
}

#[test]
fn headless_scroll_resize_press_key_and_focus_rerender() {
    let keys = Arc::new(Mutex::new(Vec::<String>::new()));
    let keys_capture = Arc::clone(&keys);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 150,
            ..Default::default()
        },
        move |_| {
            let keys_capture = Arc::clone(&keys_capture);
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    width: Some(Dimension::Px(300.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    ..Default::default()
                })
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(220.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    ..Default::default()
                }))
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(200.0)),
                    background_color: Some(Color::rgb(34, 197, 94)),
                    ..Default::default()
                }))
                .child(
                    el("input")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(30.0)),
                            background_color: Some(Color::rgb(255, 255, 255)),
                            ..Default::default()
                        })
                        .placeholder("Type here")
                        .on_key_down(move |k| keys_capture.lock().unwrap().push(k)),
                )
                .child(
                    el("button")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(100.0)),
                            height: Some(Dimension::Px(30.0)),
                            ..Default::default()
                        })
                        .child(text("Blur")),
                )
                .build()
        },
    );

    let before_scroll = app.pixels().to_vec();
    app.scroll(200.0);
    assert_ne!(
        app.pixels(),
        before_scroll.as_slice(),
        "scroll must shift rendered pixels"
    );

    // Resize updates viewport dimensions and pixel buffer size.
    app.resize(400, 250);
    assert_eq!(app.width(), 400);
    assert_eq!(app.height(), 250);
    assert_eq!(app.pixels().len(), 400 * 250 * 4);

    // Tab focuses input without dirtying HookStore and must re-render focus ring/caret.
    let before_focus = app.pixels().to_vec();
    assert!(app.press_key("Tab"));
    assert_ne!(
        app.pixels(),
        before_focus.as_slice(),
        "focusing input must re-render even when store is clean"
    );
    assert!(app.press_key("Enter"));
    assert_eq!(*keys.lock().unwrap(), vec!["Enter"]);

    // Click at empty area blurs and re-renders.
    let while_focused = app.pixels().to_vec();
    assert!(!app.click_at(380.0, 20.0));
    assert_ne!(app.pixels(), while_focused.as_slice());

    // Verify per-node orbit fallback and write_pixels_xrgb_u32 consistency.
    use rusty_runtime::renderer::{InteractionState, SkiaSoftwareRenderer};
    let mut state = InteractionState {
        orbit_yaw: 1.0,
        orbit_pitch: 0.25,
        orbit_zoom: 1.5,
        ..Default::default()
    };
    assert_eq!(state.orbit_for(7).yaw, 1.0);
    state.per_node_orbit.insert(
        7,
        OrbitState {
            yaw: -0.5,
            pitch: 0.1,
            zoom: 2.0,
        },
    );
    assert_eq!(state.orbit_for(7).yaw, -0.5);
    assert_eq!(state.orbit_for(8).yaw, 1.0);

    let r = SkiaSoftwareRenderer::new(4, 4);
    let expected = r.pixels_xrgb_u32();
    let mut actual = vec![0u32; 16];
    r.write_pixels_xrgb_u32(&mut actual);
    assert_eq!(actual, expected);
}

#[test]
fn rectangular_overflow_hidden_clips_overflowing_child_box() {
    let app = HeadlessApp::new(
        AppConfig {
            width: 200,
            height: 200,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(200.0)),
                    background_color: Some(Color::rgb(10, 10, 10)),
                    ..Default::default()
                })
                .child(
                    el("div")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(80.0)),
                            height: Some(Dimension::Px(80.0)),
                            overflow_x: Some(Overflow::Hidden),
                            overflow_y: Some(Overflow::Hidden),
                            background_color: Some(Color::rgb(20, 20, 20)),
                            ..Default::default()
                        })
                        .child(el("div").style(NativeStyle {
                            width: Some(Dimension::Px(160.0)),
                            height: Some(Dimension::Px(160.0)),
                            background_color: Some(Color::rgb(240, 40, 40)),
                            ..Default::default()
                        }))
                        .build(),
                )
                .build()
        },
    );

    let px = app.pixels();
    let sample = |x: usize, y: usize| -> (u8, u8, u8) {
        let i = (y * 200 + x) * 4;
        (px[i], px[i + 1], px[i + 2])
    };
    // Inside the 80x80 clipping box: child red box is visible.
    assert_eq!(sample(40, 40), (240, 40, 40));
    // Outside the 80x80 clipping box: child red box MUST be clipped to outer background.
    assert_eq!(sample(120, 40), (10, 10, 10));
    assert_eq!(sample(40, 120), (10, 10, 10));
}

#[test]
fn hooks_reducer_context_id_callback_deps_layout_effect_and_search_params() {
    use rusty_runtime::hooks::HookStore;
    use std::sync::{Arc, Mutex};

    let store = HookStore::new(parse_css("#hero { color: #ff0000; }"));
    let dispatch_slot = Arc::new(Mutex::new(None::<Callback<i32>>));
    let seen_ctx = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_ids = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let cb_ptrs = Arc::new(Mutex::new(Vec::<usize>::new()));
    let effect_log = Arc::new(Mutex::new(Vec::<String>::new()));
    let dep_val = Arc::new(Mutex::new(1i32));
    let search_setter_slot = Arc::new(Mutex::new(None::<Callback<HashMap<String, String>>>));
    let seen_search = Arc::new(Mutex::new(String::new()));

    let render = {
        let dispatch_slot = Arc::clone(&dispatch_slot);
        let seen_ctx = Arc::clone(&seen_ctx);
        let seen_ids = Arc::clone(&seen_ids);
        let cb_ptrs = Arc::clone(&cb_ptrs);
        let effect_log = Arc::clone(&effect_log);
        let dep_val = Arc::clone(&dep_val);
        let search_setter_slot = Arc::clone(&search_setter_slot);
        let seen_search = Arc::clone(&seen_search);
        move |cx: &mut Cx| {
            let (count, dispatch) = cx.use_reducer(|state: &i32, delta: i32| state + delta, 10);
            *dispatch_slot.lock().unwrap() = Some(dispatch);

            let d = *dep_val.lock().unwrap();
            let cb = cx.use_callback_deps(d, move |_: ()| {});
            cb_ptrs
                .lock()
                .unwrap()
                .push(Arc::as_ptr(&cb.0) as *const () as usize);

            let eff_log = Arc::clone(&effect_log);
            cx.use_layout_effect(d, move || {
                eff_log.lock().unwrap().push(format!("layout:{d}"));
                Some(Box::new(move || {
                    eff_log.lock().unwrap().push(format!("cleanup:{d}"));
                }))
            });

            let id_a = cx.use_id();
            let id_b = cx.component("Sibling", |cx| {
                let sid = cx.use_id();
                text(sid)
            });
            let id_b_str = match id_b {
                VNode::Text(s) => s,
                _ => String::new(),
            };
            seen_ids.lock().unwrap().push((id_a, id_b_str));

            seen_ctx.lock().unwrap().clear();
            let default_theme = cx.use_context("theme", "fallback".to_string());
            seen_ctx.lock().unwrap().push(default_theme);
            let ctx_log = Arc::clone(&seen_ctx);
            cx.provide_context("theme", "light".to_string(), |cx| {
                ctx_log
                    .lock()
                    .unwrap()
                    .push(cx.use_context("theme", "fallback".to_string()));
                cx.provide_context("theme", "dark".to_string(), |cx| {
                    ctx_log
                        .lock()
                        .unwrap()
                        .push(cx.use_context("theme", "fallback".to_string()));
                    // Wrong type does not match String context entry.
                    assert_eq!(cx.use_context("theme", 42i32), 42);
                });
                ctx_log
                    .lock()
                    .unwrap()
                    .push(cx.use_context("theme", "fallback".to_string()));
                empty()
            });

            let (sp, set_sp) = cx.use_search_params();
            *seen_search.lock().unwrap() = sp.get("q").unwrap_or_default();
            *search_setter_slot.lock().unwrap() = Some(set_sp);

            // Style cache with id selector
            let hero_style = cx.style_classes_with_id("div", Some("hero"), "text-lg");
            assert_eq!(hero_style.color, Some(Color::rgb(255, 0, 0)));
            let hero_style_cached = cx.style_classes_with_id("div", Some("hero"), "text-lg");
            assert_eq!(hero_style, hero_style_cached);

            text(count.to_string())
        }
    };

    store.render_and_flush(&render);
    assert_eq!(
        *seen_ctx.lock().unwrap(),
        vec!["fallback", "light", "dark", "light"]
    );
    let ids = seen_ids.lock().unwrap().clone();
    assert_ne!(ids[0].0, ids[0].1);
    assert_eq!(*effect_log.lock().unwrap(), vec!["layout:1"]);

    // Dispatch reducer update and re-render with unchanged deps -> stable callback Arc & IDs
    dispatch_slot.lock().unwrap().as_ref().unwrap().call(5);
    assert!(store.take_dirty());
    let out = store.render_and_flush(&render);
    assert!(matches!(out, VNode::Text(ref t) if t == "15"));
    let ids = seen_ids.lock().unwrap().clone();
    assert_eq!(ids[0], ids[1]);
    let ptrs = cb_ptrs.lock().unwrap().clone();
    assert_eq!(ptrs[0], ptrs[1]);
    assert_eq!(*effect_log.lock().unwrap(), vec!["layout:1"]);

    // Changing deps recreates callback and runs layout effect cleanup + new effect
    *dep_val.lock().unwrap() = 2;
    store.render_and_flush(&render);
    let ptrs = cb_ptrs.lock().unwrap().clone();
    assert_ne!(ptrs[1], ptrs[2]);
    assert_eq!(
        *effect_log.lock().unwrap(),
        vec!["layout:1", "cleanup:1", "layout:2"]
    );

    // Updating search params pushes encoded query string onto current pathname
    let mut next_params = HashMap::new();
    next_params.insert("q".to_string(), "hello world".to_string());
    search_setter_slot
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .call(next_params);
    assert_eq!(store.router().current_path(), "/?q=hello%20world");
    store.render_and_flush(&render);
    assert_eq!(*seen_search.lock().unwrap(), "hello world");
}

#[test]
fn nested_routes_outlet_nav_link_navigate_and_search_params() {
    let sp = SearchParams::parse("?a=1&b=hello+world&c=caf%C3%A9");
    assert_eq!(sp.get("a").as_deref(), Some("1"));
    assert_eq!(sp.get("b").as_deref(), Some("hello world"));
    assert_eq!(sp.get("c").as_deref(), Some("café"));
    assert!(sp.has("b"));
    assert!(!sp.has("missing"));
    assert_eq!(sp.entries().len(), 3);
    assert_eq!(sp.to_string(), "?a=1&b=hello%20world&c=caf%C3%A9");

    let standalone = rusty_runtime::router::RouterState::with_initial_path("/dashboard");
    assert_eq!(standalone.current_path(), "/dashboard");

    let mut app = HeadlessApp::new(AppConfig::default(), |cx| {
        let base_nav = NativeStyle {
            color: Some(Color::rgb(100, 100, 100)),
            ..Default::default()
        };
        let active_nav = NativeStyle {
            color: Some(Color::rgb(255, 0, 0)),
            ..Default::default()
        };
        router([
            nav_link(
                cx,
                "/dashboard",
                base_nav.clone(),
                Some(active_nav),
                [text("DashLink")],
            ),
            routes(
                cx,
                vec![
                    route_with_children(
                        "/dashboard",
                        |cx| {
                            let id = cx.use_params().get("section").cloned().unwrap_or_default();
                            el("div")
                                .child(text(format!("LAYOUT:{id}")))
                                .child(outlet(cx))
                                .build()
                        },
                        vec![
                            index_route(|_| text("DASH INDEX")),
                            route_with_children(
                                "section/:section",
                                |cx| el("div").child(text("SECTION")).child(outlet(cx)).build(),
                                vec![route("detail", |cx| {
                                    let s =
                                        cx.use_params().get("section").cloned().unwrap_or_default();
                                    text(format!("DETAIL:{s}"))
                                })],
                            ),
                        ],
                    ),
                    route("/old", |cx| navigate(cx, "/dashboard", true)),
                    route("/files/*", |cx| {
                        let rest = cx.use_params().get("*").cloned().unwrap_or_default();
                        text(format!("SPLAT:{rest}"))
                    }),
                    route("*", |_| text("NOT FOUND")),
                ],
            ),
        ])
    });

    assert!(app.text_content().contains(&"NOT FOUND".to_string()));

    app.navigate("/dashboard");
    let texts = app.text_content();
    assert!(texts.contains(&"LAYOUT:".to_string()));
    assert!(texts.contains(&"DASH INDEX".to_string()));

    app.navigate("/dashboard/section/alpha/detail");
    let texts = app.text_content();
    assert!(texts.contains(&"LAYOUT:alpha".to_string()));
    assert!(texts.contains(&"SECTION".to_string()));
    assert!(texts.contains(&"DETAIL:alpha".to_string()));

    // Unknown child under /dashboard falls through to wildcard route rather than swallowing it
    app.navigate("/dashboard/unknown");
    assert!(app.text_content().contains(&"NOT FOUND".to_string()));

    app.navigate("/files/a/b/c.txt");
    assert!(app.text_content().contains(&"SPLAT:a/b/c.txt".to_string()));

    // Declarative <Navigate replace /> redirects during settle loop
    app.navigate("/old");
    assert_eq!(app.current_path(), "/dashboard");
}

#[test]
fn nav_link_applies_active_style_and_aria_current() {
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::hooks::HookStore;
    use rusty_runtime::layout::compute_layout;

    let store = HookStore::new(CssStylesheet::default());
    let base = NativeStyle {
        color: Some(Color::rgb(100, 100, 100)),
        ..Default::default()
    };
    let active = NativeStyle {
        color: Some(Color::rgb(10, 200, 50)),
        ..Default::default()
    };

    let render = move |cx: &mut Cx| {
        fragment([
            nav_link(cx, "/", base.clone(), Some(active.clone()), [text("Home")]),
            nav_link(
                cx,
                "/about",
                base.clone(),
                Some(active.clone()),
                [text("About")],
            ),
        ])
    };

    let tree = store.render_and_flush(&render);
    let layout = compute_layout(&tree, 400.0, 200.0, &FontEngine::new());
    let anchors: Vec<_> = layout
        .nodes
        .iter()
        .filter(|n| n.tag() == Some("a"))
        .collect();
    assert_eq!(anchors.len(), 2);
    assert_eq!(anchors[0].style.color, Some(Color::rgb(10, 200, 50)));
    assert_eq!(
        anchors[0].attrs.get("aria-current").map(String::as_str),
        Some("page")
    );
    assert_eq!(anchors[1].style.color, Some(Color::rgb(100, 100, 100)));
    assert!(!anchors[1].attrs.contains_key("aria-current"));
}

#[test]
fn storage_timers_and_style_helpers_work() {
    use rusty_runtime::storage;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    storage::clear();
    assert_eq!(storage::length(), 0);
    assert_eq!(storage::get_item("k"), None);
    storage::set_item("k", "v1");
    storage::set_item("other", "v2");
    assert_eq!(storage::length(), 2);
    assert_eq!(storage::get_item("k").as_deref(), Some("v1"));
    storage::remove_item("k");
    assert_eq!(storage::get_item("k"), None);
    assert_eq!(storage::length(), 1);
    storage::clear();
    assert_eq!(storage::length(), 0);

    // Timers: timeout fires, cleared timeout does not, interval ticks until cleared
    let fired = Arc::new(AtomicUsize::new(0));
    let f1 = Arc::clone(&fired);
    let _t1 = set_timeout(
        move || {
            f1.fetch_add(1, Ordering::SeqCst);
        },
        15.0,
    );
    let cancelled = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&cancelled);
    let t_cancel = set_timeout(
        move || {
            c1.fetch_add(1, Ordering::SeqCst);
        },
        30.0,
    );
    clear_timer(t_cancel);

    let ticks = Arc::new(AtomicUsize::new(0));
    let tk = Arc::clone(&ticks);
    let iv = set_interval(
        move || {
            tk.fetch_add(1, Ordering::SeqCst);
        },
        15.0,
    );
    std::thread::sleep(Duration::from_millis(85));
    clear_timer(iv);
    let ticks_at_clear = ticks.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(45));
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    assert_eq!(cancelled.load(Ordering::SeqCst), 0);
    assert!(ticks_at_clear >= 1, "expected at least 1 interval tick");
    assert_eq!(ticks.load(Ordering::SeqCst), ticks_at_clear);

    assert!(now_ms() > 0.0);
    for _ in 0..16 {
        let r = math_random();
        assert!((0.0..1.0).contains(&r));
    }

    // Style & JS helpers
    assert_eq!(clsx(&[Some("a"), None, Some("  "), Some("b c")]), "a b c");
    assert_eq!(
        join_classes(&["foo".to_string(), "".to_string(), " bar ".to_string()]),
        "foo bar"
    );
    let mut s = NativeStyle::default();
    apply_dynamic_style(&mut s, "background-color", "#00ff00");
    assert_eq!(s.background_color, Some(Color::rgb(0, 255, 0)));
    let s2 = merge_dynamic_style(s, &[("opacity", "0.5".to_string())]);
    assert_eq!(s2.background_color, Some(Color::rgb(0, 255, 0)));
    assert_eq!(s2.opacity, Some(0.5));

    let sheet = parse_css("#badge { font-size: 20px; }");
    let badged = style_from_classes_with_id("span", Some("badge"), "font-bold", &sheet);
    assert_eq!(badged.font_size, Some(20.0));
    assert_eq!(badged.font_weight, Some(FontWeight::Bold));

    assert_eq!(js_typeof(&"hi"), "string");
    assert_eq!(js_typeof(&String::from("hi")), "string");
    assert_eq!(js_typeof(&42i32), "number");
    assert_eq!(js_typeof(&2.5f64), "number");
    assert_eq!(js_typeof(&true), "boolean");
    assert_eq!(js_typeof(&()), "undefined");
    assert_eq!(js_typeof(&vec![1, 2]), "object");

    let e1 = JsError::from("boom");
    let e2 = JsError::from(String::from("boom"));
    let e3 = JsError::from(anyhow::anyhow!("boom"));
    assert_eq!(e1, e2);
    assert_eq!(e1, e3);
    assert_eq!(e1.to_string(), "boom");
}

#[test]
fn layout_grid_tracks_span_gaps_responsive_z_index_pointer_events_and_body_bg() {
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::layout::{compute_layout, compute_layout_with_scroll};

    let engine = FontEngine::new();

    // 1. row_gap/column_gap promote Display::Block to column flex
    let gap_tree = el("div")
        .style(NativeStyle {
            display: Some(Display::Block),
            row_gap: Some(12.0),
            width: Some(Dimension::Px(200.0)),
            ..Default::default()
        })
        .child(el("div").style(NativeStyle {
            height: Some(Dimension::Px(20.0)),
            ..Default::default()
        }))
        .child(el("div").style(NativeStyle {
            height: Some(Dimension::Px(20.0)),
            ..Default::default()
        }))
        .build();
    let gap_layout = compute_layout(&gap_tree, 800.0, 600.0, &engine);
    assert!((gap_layout.nodes[2].y - 32.0).abs() < 0.5);

    // 2. grid_template_columns (200px 1fr) + grid_column_span + aspect_ratio + per-side border
    let grid_tree = el("div")
        .style(NativeStyle {
            display: Some(Display::Grid),
            width: Some(Dimension::Px(500.0)),
            grid_template_columns: Some(vec![GridTrack::Px(200.0), GridTrack::Fr(1.0)]),
            grid_template_rows: Some(vec![GridTrack::Px(50.0), GridTrack::Auto]),
            ..Default::default()
        })
        .child(el("div").style(NativeStyle {
            border_widths: BorderWidths {
                top: Some(5.0),
                left: Some(10.0),
                ..Default::default()
            },
            ..Default::default()
        }))
        .child(el("div").style(NativeStyle {
            aspect_ratio: Some(2.0),
            ..Default::default()
        }))
        .child(el("div").style(NativeStyle {
            grid_column_span: Some(2),
            height: Some(Dimension::Px(30.0)),
            ..Default::default()
        }))
        .build();
    let grid_layout = compute_layout(&grid_tree, 800.0, 600.0, &engine);
    assert!((grid_layout.nodes[1].width - 200.0).abs() < 0.5);
    assert!((grid_layout.nodes[1].height - 50.0).abs() < 0.5);
    assert!((grid_layout.nodes[1].content_x - 10.0).abs() < 0.5);
    assert!((grid_layout.nodes[1].content_y - 5.0).abs() < 0.5);
    assert!((grid_layout.nodes[2].width - 300.0).abs() < 0.5);
    assert!((grid_layout.nodes[3].width - 500.0).abs() < 0.5);

    // Aspect ratio 2.0 on width=100 -> height=50
    let ar_tree = el("div")
        .style(NativeStyle {
            width: Some(Dimension::Px(100.0)),
            aspect_ratio: Some(2.0),
            ..Default::default()
        })
        .build();
    let ar_layout = compute_layout(&ar_tree, 400.0, 300.0, &engine);
    assert!((ar_layout.nodes[0].height - 50.0).abs() < 0.5);

    // 3. Responsive breakpoint resolution changes layout across viewport widths
    let resp_style = parse_tailwind_classes("w-[100px] md:w-[300px]").0;
    let resp_tree = el("div").style(resp_style).build();
    let narrow = compute_layout(&resp_tree, 500.0, 400.0, &engine);
    let wide = compute_layout(&resp_tree, 900.0, 400.0, &engine);
    assert!((narrow.nodes[0].width - 100.0).abs() < 0.5);
    assert!((wide.nodes[0].width - 300.0).abs() < 0.5);

    // 4. z_index hit-test ordering, pointer-events: none passthrough, visibility: hidden skip
    let hit_tree = el("div")
        .style(NativeStyle {
            width: Some(Dimension::Px(200.0)),
            height: Some(Dimension::Px(200.0)),
            ..Default::default()
        })
        .child(el("div").attr("id", "back-high-z").style(NativeStyle {
            position: Some(Position::Absolute),
            inset: Edges::all(Dimension::Px(0.0)),
            z_index: Some(10),
            ..Default::default()
        }))
        .child(el("div").attr("id", "front-low-z").style(NativeStyle {
            position: Some(Position::Absolute),
            inset: Edges::all(Dimension::Px(0.0)),
            z_index: Some(1),
            ..Default::default()
        }))
        .child(el("div").attr("id", "transparent-top").style(NativeStyle {
            position: Some(Position::Absolute),
            inset: Edges::all(Dimension::Px(0.0)),
            z_index: Some(99),
            pointer_events: Some(PointerEvents::None),
            ..Default::default()
        }))
        .child(el("div").attr("id", "hidden-top").style(NativeStyle {
            position: Some(Position::Absolute),
            inset: Edges::all(Dimension::Px(0.0)),
            z_index: Some(100),
            visibility: Some(Visibility::Hidden),
            ..Default::default()
        }))
        .build();
    let hit_layout = compute_layout(&hit_tree, 200.0, 200.0, &engine);
    let hit_id = hit_layout.hit_test(50.0, 50.0, 0.0).unwrap();
    assert_eq!(
        hit_layout.nodes[hit_id].attrs.get("id").map(String::as_str),
        Some("back-high-z")
    );

    // 5. content_height respects clipping containers + nested scroll offset hit-testing
    let scroll_tree = el("div")
        .style(NativeStyle {
            width: Some(Dimension::Px(200.0)),
            ..Default::default()
        })
        .child(
            el("div")
                .key("scroller")
                .style(NativeStyle {
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(100.0)),
                    overflow_y: Some(Overflow::Scroll),
                    ..Default::default()
                })
                .child(
                    el("div")
                        .attr("id", "tall-inner")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(500.0)),
                            ..Default::default()
                        })
                        .child(el("div").attr("id", "scrolled-target").style(NativeStyle {
                            position: Some(Position::Absolute),
                            inset: Edges {
                                top: Some(Dimension::Px(180.0)),
                                left: Some(Dimension::Px(0.0)),
                                right: Some(Dimension::Px(0.0)),
                                bottom: None,
                            },
                            height: Some(Dimension::Px(40.0)),
                            ..Default::default()
                        })),
                )
                .build(),
        )
        .build();
    let mut scrolls = HashMap::new();
    let scroller_key = "root/div:0/div:scroller".to_string();
    scrolls.insert(scroller_key, (0.0, 150.0));
    let sheet = parse_css("body { background-color: #123456; }");
    let scroll_layout =
        compute_layout_with_scroll(&scroll_tree, 200.0, 200.0, &engine, Some(&sheet), &scrolls);
    assert_eq!(scroll_layout.background_color, Color::rgb(0x12, 0x34, 0x56));
    assert!((scroll_layout.content_height - 100.0).abs() < 0.5);
    assert!((scroll_layout.nodes[1].content_scroll_height - 500.0).abs() < 0.5);
    assert!((scroll_layout.nodes[1].scroll_offset_y - 150.0).abs() < 0.5);
    // Child at layout y=180..220 with scroll_offset_y=150 appears at viewport y=30..70
    let scrolled_hit = scroll_layout.hit_test(50.0, 50.0, 0.0).unwrap();
    assert_eq!(
        scroll_layout.nodes[scrolled_hit]
            .attrs
            .get("id")
            .map(String::as_str),
        Some("scrolled-target")
    );

    // 6. Intrinsic form controls & <hr> + new VElement fields propagated to ComputedNode
    let form_tree = el("div")
        .style(NativeStyle {
            display: Some(Display::Flex),
            flex_direction: Some(FlexDirection::Column),
            width: Some(Dimension::Px(300.0)),
            ..Default::default()
        })
        .child(
            el("input")
                .input_type("checkbox")
                .checked(true)
                .tab_index(3)
                .on_change_checked(|_| {})
                .on_key_up(|_| {})
                .on_focus(|| {})
                .on_blur(|| {})
                .on_mouse_enter(|| {})
                .on_mouse_leave(|| {}),
        )
        .child(el("input").input_type("radio"))
        .child(
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    align_items: Some(AlignItems::FlexStart),
                    ..Default::default()
                })
                .child(el("input").input_type("range"))
                .child(el("select")),
        )
        .child(el("hr"))
        .build();
    let form_layout = compute_layout(&form_tree, 300.0, 400.0, &engine);
    let cb = &form_layout.nodes[1];
    assert!((cb.width - 18.0).abs() < 0.5 && (cb.height - 18.0).abs() < 0.5);
    assert_eq!(cb.checked, Some(true));
    assert_eq!(cb.tab_index, Some(3));
    assert!(cb.on_change_checked.is_some());
    assert!(cb.on_key_up.is_some());
    assert!(cb.on_focus.is_some());
    assert!(cb.on_blur.is_some());
    assert!(cb.on_mouse_enter.is_some());
    assert!(cb.on_mouse_leave.is_some());
    assert!((form_layout.nodes[2].width - 18.0).abs() < 0.5);
    assert!((form_layout.nodes[4].width - 160.0).abs() < 0.5);
    assert!((form_layout.nodes[4].height - 24.0).abs() < 0.5);
    assert!((form_layout.nodes[5].width - 160.0).abs() < 0.5);
    assert!((form_layout.nodes[5].height - 36.0).abs() < 0.5);
    assert!((form_layout.nodes[6].width - 300.0).abs() < 0.5);
    assert!((form_layout.nodes[6].height - 2.0).abs() < 0.5);
}

#[test]
fn per_side_border_linear_gradient_z_index_and_fixed_position() {
    let app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 400,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    width: Some(Dimension::Px(300.0)),
                    background_color: Some(Color::rgb(10, 10, 10)),
                    ..Default::default()
                })
                // Box 1: bottom border only (red)
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(100.0)),
                    height: Some(Dimension::Px(40.0)),
                    background_color: Some(Color::rgb(20, 20, 20)),
                    border_widths: BorderWidths {
                        bottom: Some(4.0),
                        ..Default::default()
                    },
                    border_color: Some(Color::rgb(255, 0, 0)),
                    ..Default::default()
                }))
                // Box 2: horizontal linear gradient (red -> blue)
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(40.0)),
                    background_gradient: Some(LinearGradient {
                        angle_deg: 90.0,
                        stops: vec![
                            GradientStop {
                                color: Color::rgb(255, 0, 0),
                                position: Some(0.0),
                            },
                            GradientStop {
                                color: Color::rgb(0, 0, 255),
                                position: Some(1.0),
                            },
                        ],
                    }),
                    ..Default::default()
                }))
                // Box 3: z_index ordering (higher z painted on top even if earlier in DOM)
                .child(
                    el("div")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(100.0)),
                            height: Some(Dimension::Px(60.0)),
                            ..Default::default()
                        })
                        .child(el("div").style(NativeStyle {
                            position: Some(Position::Absolute),
                            inset: Edges::all(Dimension::Px(0.0)),
                            z_index: Some(10),
                            background_color: Some(Color::rgb(0, 255, 0)),
                            ..Default::default()
                        }))
                        .child(el("div").style(NativeStyle {
                            position: Some(Position::Absolute),
                            inset: Edges::all(Dimension::Px(0.0)),
                            z_index: Some(1),
                            background_color: Some(Color::rgb(255, 255, 0)),
                            ..Default::default()
                        })),
                )
                // Tall spacer so page can scroll
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(100.0)),
                    height: Some(Dimension::Px(600.0)),
                    background_color: Some(Color::rgb(10, 10, 10)),
                    ..Default::default()
                }))
                // Fixed header badge at top-right (220..280, 0..30)
                .child(el("div").style(NativeStyle {
                    position: Some(Position::Fixed),
                    inset: Edges {
                        top: Some(Dimension::Px(0.0)),
                        left: Some(Dimension::Px(220.0)),
                        right: None,
                        bottom: None,
                    },
                    width: Some(Dimension::Px(60.0)),
                    height: Some(Dimension::Px(30.0)),
                    background_color: Some(Color::rgb(180, 0, 255)),
                    ..Default::default()
                }))
                .build()
        },
    );

    let sample = |app: &HeadlessApp, x: usize, y: usize| -> (u8, u8, u8) {
        let off = (y * app.width() as usize + x) * 4;
        let px = app.pixels();
        (px[off], px[off + 1], px[off + 2])
    };

    // 1. Per-side bottom border only: bottom edge is red, top/left/right remain box fill.
    assert_eq!(sample(&app, 50, 38), (255, 0, 0));
    assert_eq!(sample(&app, 50, 1), (20, 20, 20));
    assert_eq!(sample(&app, 1, 20), (20, 20, 20));
    assert_eq!(sample(&app, 98, 20), (20, 20, 20));

    // 2. Linear gradient: left side reddish, right side bluish, distinct colors.
    let g_left = sample(&app, 5, 60);
    let g_right = sample(&app, 195, 60);
    assert!(
        g_left.0 > 200 && g_left.2 < 60,
        "expected red start, got {g_left:?}"
    );
    assert!(
        g_right.2 > 200 && g_right.0 < 60,
        "expected blue end, got {g_right:?}"
    );
    assert_ne!(g_left, g_right);

    // 3. z_index: green (z=10) paints over yellow (z=1) even though yellow is later in DOM.
    assert_eq!(sample(&app, 50, 100), (0, 255, 0));

    // 4. Position::Fixed stays anchored at top-right after scrolling.
    let mut app = app;
    assert_eq!(sample(&app, 250, 15), (180, 0, 255));
    app.scroll(200.0);
    assert_eq!(sample(&app, 250, 15), (180, 0, 255));
    // Non-fixed Box 1 scrolled off-screen.
    assert_eq!(sample(&app, 50, 38), (10, 10, 10));
}

#[test]
fn text_transform_and_truncate_with_ellipsis() {
    use rusty_runtime::font::FontEngine;

    assert_eq!(
        FontEngine::apply_text_transform("hello world", TextTransform::Uppercase),
        "HELLO WORLD"
    );
    assert_eq!(
        FontEngine::apply_text_transform("Hello WORLD", TextTransform::Lowercase),
        "hello world"
    );
    assert_eq!(
        FontEngine::apply_text_transform("hello rusty world", TextTransform::Capitalize),
        "Hello Rusty World"
    );

    let engine = FontEngine::new();
    let full = "This is a very long string that must be truncated";
    let truncated = engine.truncate_with_ellipsis(full, 80.0, 16.0, FontWeight::Normal, 0.0);
    assert!(
        truncated.ends_with('…'),
        "expected ellipsis in {truncated:?}"
    );
    assert!(truncated.len() < full.len());

    let app_upper = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 80,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(240.0)),
                    height: Some(Dimension::Px(80.0)),
                    background_color: Some(Color::rgb(0, 0, 0)),
                    color: Some(Color::rgb(255, 255, 255)),
                    text_transform: Some(TextTransform::Uppercase),
                    ..Default::default()
                })
                .child(text("hello"))
                .build()
        },
    );
    let app_lower = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 80,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(240.0)),
                    height: Some(Dimension::Px(80.0)),
                    background_color: Some(Color::rgb(0, 0, 0)),
                    color: Some(Color::rgb(255, 255, 255)),
                    text_transform: Some(TextTransform::Lowercase),
                    ..Default::default()
                })
                .child(text("hello"))
                .build()
        },
    );
    assert_ne!(
        app_upper.pixels(),
        app_lower.pixels(),
        "text_transform: Uppercase must render differently from Lowercase"
    );
}

#[test]
fn native_form_controls_checkbox_range_and_select_interaction() {
    let checked_log = Arc::new(Mutex::new(Vec::<bool>::new()));
    let range_log = Arc::new(Mutex::new(Vec::<String>::new()));
    let select_log = Arc::new(Mutex::new(Vec::<String>::new()));

    let c_log = Arc::clone(&checked_log);
    let r_log = Arc::clone(&range_log);
    let s_log = Arc::clone(&select_log);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 300,
            ..Default::default()
        },
        move |cx| {
            let (checked, set_checked) = cx.use_state(|| false);
            let (range_val, set_range_val) = cx.use_state(|| "20".to_string());
            let (selected, set_selected) = cx.use_state(|| "alpha".to_string());

            let c_log = Arc::clone(&c_log);
            let r_log = Arc::clone(&r_log);
            let s_log = Arc::clone(&s_log);

            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    align_items: Some(AlignItems::FlexStart),
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(300.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    ..Default::default()
                })
                // Checkbox at y = 0..18, x = 0..18
                .child(
                    el("input")
                        .input_type("checkbox")
                        .checked(checked)
                        .on_change_checked(move |v| {
                            c_log.lock().unwrap().push(v);
                            set_checked.set(v);
                        }),
                )
                // Range slider at y = 18..42, x = 0..160
                .child(
                    el("input")
                        .input_type("range")
                        .attr("min", "0")
                        .attr("max", "100")
                        .attr("step", "10")
                        .value(range_val)
                        .on_change(move |v| {
                            r_log.lock().unwrap().push(v.clone());
                            set_range_val.set(v);
                        }),
                )
                // Select at y = 42..78, x = 0..160
                .child(
                    el("select")
                        .value(selected)
                        .on_change(move |v| {
                            s_log.lock().unwrap().push(v.clone());
                            set_selected.set(v);
                        })
                        .child(el("option").value("alpha").child(text("Alpha")))
                        .child(el("option").value("beta").child(text("Beta"))),
                )
                .build()
        },
    );

    let checkbox_before = app.pixels().to_vec();
    assert!(app.click_at(9.0, 9.0));
    assert_eq!(*checked_log.lock().unwrap(), vec![true]);
    assert_ne!(
        app.pixels(),
        checkbox_before.as_slice(),
        "checking checkbox must render checked visual state"
    );
    // Blue fill inside checked checkbox
    let cb_px = &app.pixels()[(2 * app.width() as usize + 9) * 4..];
    assert!(
        cb_px[2] > cb_px[0],
        "expected blue accent inside checked checkbox"
    );

    // Click near the right edge of the range slider (x=152 -> near 100).
    assert!(app.click_at(152.0, 30.0));
    assert_eq!(*range_log.lock().unwrap(), vec!["100"]);

    // Click select box to open dropdown; dropdown renders below y=80 (rows 32px each).
    let select_closed = app.pixels().to_vec();
    assert!(app.click_at(80.0, 60.0));
    assert_ne!(
        app.pixels(),
        select_closed.as_slice(),
        "opening select dropdown must paint overlay menu"
    );

    // Click second option ("Beta") at y = 80 + 32 + 16 = 128.
    assert!(app.click_at(80.0, 128.0));
    assert_eq!(*select_log.lock().unwrap(), vec!["beta"]);
}

#[test]
fn focus_blur_hover_enter_leave_key_up_and_button_activation() {
    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let ev = Arc::clone(&events);

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 200,
            ..Default::default()
        },
        move |_| {
            let e1 = Arc::clone(&ev);
            let e2 = Arc::clone(&ev);
            let e3 = Arc::clone(&ev);
            let e4 = Arc::clone(&ev);
            let e5 = Arc::clone(&ev);
            let e6 = Arc::clone(&ev);
            let e7 = Arc::clone(&ev);
            let e8 = Arc::clone(&ev);
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    align_items: Some(AlignItems::FlexStart),
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(200.0)),
                    ..Default::default()
                })
                .child(
                    el("button")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(120.0)),
                            height: Some(Dimension::Px(40.0)),
                            ..Default::default()
                        })
                        .on_click(move || e1.lock().unwrap().push("btn_click".to_string()))
                        .on_focus(move || e2.lock().unwrap().push("btn_focus".to_string()))
                        .on_blur(move || e3.lock().unwrap().push("btn_blur".to_string()))
                        .on_key_up(move |k| e4.lock().unwrap().push(format!("btn_up:{k}")))
                        .on_mouse_enter(move || e5.lock().unwrap().push("btn_enter".to_string()))
                        .on_mouse_leave(move || e6.lock().unwrap().push("btn_leave".to_string()))
                        .child(text("Go")),
                )
                .child(
                    el("input")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(160.0)),
                            height: Some(Dimension::Px(32.0)),
                            ..Default::default()
                        })
                        .placeholder("Uncontrolled")
                        .on_focus(move || e7.lock().unwrap().push("input_focus".to_string()))
                        .on_blur(move || e8.lock().unwrap().push("input_blur".to_string())),
                )
                .build()
        },
    );

    // Hover enters and leaves button
    app.hover_at(50.0, 20.0);
    app.hover_at(250.0, 150.0);

    // Tab focuses button; Space and Enter activate it; key_up fires.
    assert!(app.press_key("Tab"));
    assert!(app.press_key(" "));
    assert!(app.release_key(" "));
    assert!(app.press_key("Enter"));

    // Tab moves focus to uncontrolled input (blurs button, focuses input).
    assert!(app.press_key("Tab"));
    let before_typing = app.pixels().to_vec();
    assert!(app.press_key("a"));
    assert!(app.press_key("b"));
    assert_ne!(
        app.pixels(),
        before_typing.as_slice(),
        "typing printable chars into uncontrolled input must update rendered pixels"
    );

    // Shift+Tab cycles focus back to button.
    assert!(app.press_shift_tab());

    assert_eq!(
        *events.lock().unwrap(),
        vec![
            "btn_enter",
            "btn_leave",
            "btn_focus",
            "btn_click",
            "btn_up: ",
            "btn_click",
            "btn_blur",
            "input_focus",
            "input_blur",
            "btn_focus",
        ]
    );
}

#[test]
fn headless_nested_scroll_container_scroll_at() {
    let mut app = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 200,
            ..Default::default()
        },
        |_| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(240.0)),
                    height: Some(Dimension::Px(200.0)),
                    background_color: Some(Color::rgb(10, 10, 10)),
                    ..Default::default()
                })
                .child(
                    el("div")
                        .key("inner-scroller")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(100.0)),
                            overflow_y: Some(Overflow::Scroll),
                            ..Default::default()
                        })
                        .child(
                            el("div")
                                .style(NativeStyle {
                                    display: Some(Display::Flex),
                                    flex_direction: Some(FlexDirection::Column),
                                    width: Some(Dimension::Px(200.0)),
                                    ..Default::default()
                                })
                                .child(el("div").style(NativeStyle {
                                    width: Some(Dimension::Px(200.0)),
                                    height: Some(Dimension::Px(120.0)),
                                    background_color: Some(Color::rgb(220, 40, 40)),
                                    ..Default::default()
                                }))
                                .child(el("div").style(NativeStyle {
                                    width: Some(Dimension::Px(200.0)),
                                    height: Some(Dimension::Px(120.0)),
                                    background_color: Some(Color::rgb(40, 220, 40)),
                                    ..Default::default()
                                })),
                        ),
                )
                .build()
        },
    );

    let sample = |app: &HeadlessApp, x: usize, y: usize| -> (u8, u8, u8) {
        let off = (y * app.width() as usize + x) * 4;
        let px = app.pixels();
        (px[off], px[off + 1], px[off + 2])
    };

    // Before scrolling: red section visible at y=50, scrollbar indicator visible near right edge.
    assert_eq!(sample(&app, 50, 50), (220, 40, 40));
    assert_ne!(sample(&app, 196, 10), (220, 40, 40));

    // Scroll inner container down by 130px; green section moves into view at y=50.
    app.scroll_at(50.0, 50.0, 0.0, 130.0);
    assert_eq!(sample(&app, 50, 50), (40, 220, 40));
}

#[test]
fn wave_c_hooks_clsx_map_and_new_vdom_events_propagate_to_layout() {
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::layout::compute_layout;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    assert_eq!(
        clsx_map(&[
            ("btn", true),
            ("active", false),
            ("  primary ", true),
            ("", true)
        ]),
        "btn primary"
    );
    assert_eq!(clsx_map(&[("hidden", false)]), "");

    let ran_transition = Arc::new(AtomicBool::new(false));
    let dbl_clicks = Arc::new(AtomicUsize::new(0));
    let downs = Arc::new(AtomicUsize::new(0));
    let ups = Arc::new(AtomicUsize::new(0));
    let scroll_sum = Arc::new(std::sync::Mutex::new((0.0f32, 0.0f32)));

    let app = HeadlessApp::new(
        AppConfig {
            width: 320,
            height: 240,
            ..Default::default()
        },
        {
            let ran_transition = Arc::clone(&ran_transition);
            let dbl_clicks = Arc::clone(&dbl_clicks);
            let downs = Arc::clone(&downs);
            let ups = Arc::clone(&ups);
            let scroll_sum = Arc::clone(&scroll_sum);
            move |cx| {
                let (pending, start_transition) = cx.use_transition();
                assert!(!pending);
                let deferred = cx.use_deferred_value("hello".to_string());
                assert_eq!(deferred, "hello");
                let flag = Arc::clone(&ran_transition);
                start_transition.call(Arc::new(move || {
                    flag.store(true, Ordering::SeqCst);
                }));

                let dc = Arc::clone(&dbl_clicks);
                let md = Arc::clone(&downs);
                let mu = Arc::clone(&ups);
                let sc = Arc::clone(&scroll_sum);
                el("div")
                    .style(NativeStyle {
                        width: Some(Dimension::Px(120.0)),
                        height: Some(Dimension::Px(80.0)),
                        ..Default::default()
                    })
                    .on_double_click(move || {
                        dc.fetch_add(1, Ordering::SeqCst);
                    })
                    .on_mouse_down(move || {
                        md.fetch_add(1, Ordering::SeqCst);
                    })
                    .on_mouse_up(move || {
                        mu.fetch_add(1, Ordering::SeqCst);
                    })
                    .on_scroll(move |sx, sy| {
                        let mut g = sc.lock().unwrap();
                        g.0 += sx;
                        g.1 += sy;
                    })
                    .child(text(deferred))
                    .build()
            }
        },
    );
    assert!(ran_transition.load(Ordering::SeqCst));
    let _ = app;

    let dc = Arc::clone(&dbl_clicks);
    let md = Arc::clone(&downs);
    let mu = Arc::clone(&ups);
    let sc = Arc::clone(&scroll_sum);
    let vnode = el("div")
        .on_double_click(move || {
            dc.fetch_add(1, Ordering::SeqCst);
        })
        .on_mouse_down(move || {
            md.fetch_add(1, Ordering::SeqCst);
        })
        .on_mouse_up(move || {
            mu.fetch_add(1, Ordering::SeqCst);
        })
        .on_scroll(move |sx, sy| {
            let mut g = sc.lock().unwrap();
            g.0 += sx;
            g.1 += sy;
        })
        .build();
    let tree = compute_layout(&vnode, 320.0, 240.0, &FontEngine::new());
    let root = &tree.nodes[tree.root.unwrap()];
    (root.on_double_click.as_ref().unwrap())();
    (root.on_mouse_down.as_ref().unwrap())();
    (root.on_mouse_up.as_ref().unwrap())();
    (root.on_scroll.as_ref().unwrap())(12.5, 34.0);
    assert_eq!(dbl_clicks.load(Ordering::SeqCst), 1);
    assert_eq!(downs.load(Ordering::SeqCst), 1);
    assert_eq!(ups.load(Ordering::SeqCst), 1);
    assert_eq!(*scroll_sum.lock().unwrap(), (12.5, 34.0));
}

#[test]
fn wave_c_css_combinators_compound_structural_rules_and_tailwind_variants() {
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::layout::compute_layout_with_scroll;
    use rusty_style::{parse_css, parse_tailwind_classes};

    let sheet = parse_css(
        r#"
        .card > .title { color: #ff0000; }
        .card .sub { color: #00ff00; }
        .card > .title:hover { color: #0000ff; }
        .btn.primary { background-color: #112233; }
        li:first-child { color: #111111; }
        li:last-child { color: #999999; }
        li:nth-child(odd) { background-color: #222222; }
        li:nth-child(even) { background-color: #444444; }
        "#,
    );
    assert!(!sheet.rules.is_empty());

    let engine = FontEngine::new();
    let tree_vnode = el("div")
        .attr("class", "card")
        .style(parse_tailwind_classes("group").0)
        .child(el("h2").attr("class", "title").child(text("Title")))
        .child(
            el("div")
                .child(el("span").attr("class", "title").child(text("NestedTitle")))
                .child(el("span").attr("class", "sub").child(text("Sub"))),
        )
        .child(el("button").attr("class", "btn primary").child(text("Go")))
        .child(el("button").attr("class", "btn").child(text("Plain")))
        .child(
            el("ul")
                .child(el("li").child(text("One")))
                .child(el("li").style(NativeStyle {
                    display: Some(Display::None),
                    ..Default::default()
                }))
                .child(fragment([
                    el("li").child(text("Two")).build(),
                    el("li").child(text("Three")).build(),
                ])),
        )
        .build();

    let layout = compute_layout_with_scroll(
        &tree_vnode,
        800.0,
        600.0,
        &engine,
        Some(&sheet),
        &HashMap::new(),
    );
    let find_el_by_text = |needle: &str| {
        let tid = layout.find_node_by_text(needle).expect(needle);
        let pid = layout.nodes[tid].parent.expect("parent");
        &layout.nodes[pid]
    };

    // Group host flag propagated
    assert!(layout.nodes[layout.root.unwrap()].is_group_host);

    // .card > .title matches direct child, not nested descendant
    let title = find_el_by_text("Title");
    assert_eq!(title.style.color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(
        title.style.hover.as_deref().and_then(|h| h.color),
        Some(Color::rgb(0, 0, 255))
    );
    let nested_title = find_el_by_text("NestedTitle");
    assert_ne!(nested_title.style.color, Some(Color::rgb(255, 0, 0)));

    // .card .sub matches nested descendant
    let sub = find_el_by_text("Sub");
    assert_eq!(sub.style.color, Some(Color::rgb(0, 255, 0)));

    // .btn.primary matches only element with both classes
    let primary_btn = find_el_by_text("Go");
    assert_eq!(
        primary_btn.style.background_color,
        Some(Color::rgb(0x11, 0x22, 0x33))
    );
    let plain_btn = find_el_by_text("Plain");
    assert_ne!(
        plain_btn.style.background_color,
        Some(Color::rgb(0x11, 0x22, 0x33))
    );

    // Hidden <li> excluded from sibling count; fragment children flattened cleanly -> 3 siblings
    let li1 = find_el_by_text("One");
    let li2 = find_el_by_text("Two");
    let li3 = find_el_by_text("Three");
    assert_eq!((li1.sibling_index, li1.sibling_count), (0, 3));
    assert_eq!((li2.sibling_index, li2.sibling_count), (1, 3));
    assert_eq!((li3.sibling_index, li3.sibling_count), (2, 3));
    assert_eq!(li1.style.color, Some(Color::rgb(0x11, 0x11, 0x11)));
    assert_eq!(
        li1.style.background_color,
        Some(Color::rgb(0x22, 0x22, 0x22))
    );
    assert_eq!(
        li2.style.background_color,
        Some(Color::rgb(0x44, 0x44, 0x44))
    );
    assert_eq!(li3.style.color, Some(Color::rgb(0x99, 0x99, 0x99)));
    assert_eq!(
        li3.style.background_color,
        Some(Color::rgb(0x22, 0x22, 0x22))
    );

    // Tailwind first:/last:/odd:/even: structural variants applied during layout
    let tw_item_style =
        parse_tailwind_classes("first:bg-red-500 last:bg-blue-500 odd:p-2 even:p-4").0;
    let tw_list = el("div")
        .children((0..3).map(|i| {
            el("div")
                .style(tw_item_style.clone())
                .child(text(format!("TW{i}")))
                .build()
        }))
        .build();
    let tw_layout =
        compute_layout_with_scroll(&tw_list, 400.0, 300.0, &engine, None, &HashMap::new());
    let tw_node = |needle: &str| {
        let tid = tw_layout.find_node_by_text(needle).unwrap();
        &tw_layout.nodes[tw_layout.nodes[tid].parent.unwrap()]
    };
    assert_eq!(
        tw_node("TW0").style.background_color,
        Some(Color::rgb(239, 68, 68))
    );
    assert_eq!(tw_node("TW0").style.padding.top, Some(Dimension::Px(8.0)));
    assert_eq!(tw_node("TW1").style.padding.top, Some(Dimension::Px(16.0)));
    assert_eq!(tw_node("TW1").style.background_color, None);
    assert_eq!(
        tw_node("TW2").style.background_color,
        Some(Color::rgb(59, 130, 246))
    );
    assert_eq!(tw_node("TW2").style.padding.top, Some(Dimension::Px(8.0)));
}

#[test]
fn wave_c_semantic_html_details_dialog_progress_table_svg_and_img() {
    use base64::Engine as _;
    use rusty_runtime::font::FontEngine;
    use rusty_runtime::layout::compute_layout;
    use rusty_style::resolve_element_style;

    let engine = FontEngine::new();

    // 1. <details> closed hides body children while keeping <summary> visible
    let closed_details = el("details")
        .child(el("summary").child(text("Toggle")))
        .child(el("p").child(text("Secret Body")))
        .build();
    let closed_layout = compute_layout(&closed_details, 400.0, 300.0, &engine);
    assert_eq!(closed_layout.text_content(), vec!["Toggle"]);

    // <details open> shows body children
    let open_details = el("details")
        .attr("open", "true")
        .child(el("summary").child(text("Toggle")))
        .child(el("p").child(text("Visible Body")))
        .build();
    let open_layout = compute_layout(&open_details, 400.0, 300.0, &engine);
    assert_eq!(open_layout.text_content(), vec!["Toggle", "Visible Body"]);

    // 2. <dialog> closed is hidden; <dialog open> is visible and centered in viewport
    let closed_dialog = el("dialog").child(text("Hidden Modal")).build();
    let closed_dlg_layout = compute_layout(&closed_dialog, 400.0, 300.0, &engine);
    assert!(closed_dlg_layout.nodes[closed_dlg_layout.root.unwrap()].hidden);
    assert!(closed_dlg_layout.text_content().is_empty());

    let open_dialog = el("div")
        .style(NativeStyle {
            width: Some(Dimension::Px(400.0)),
            height: Some(Dimension::Px(300.0)),
            ..Default::default()
        })
        .child(
            el("dialog")
                .attr("open", "")
                .style(NativeStyle {
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(100.0)),
                    ..Default::default()
                })
                .child(text("Open Modal")),
        )
        .build();
    let open_dlg_layout = compute_layout(&open_dialog, 400.0, 300.0, &engine);
    let dlg_node = open_dlg_layout
        .nodes
        .iter()
        .find(|n| n.tag() == Some("dialog"))
        .expect("dialog node");
    assert!(!dlg_node.hidden);
    assert_eq!(dlg_node.style.position, Some(Position::Fixed));
    assert!((dlg_node.x - 100.0).abs() < 0.5);
    assert!((dlg_node.y - 100.0).abs() < 0.5);
    assert!(dlg_node.style.z_index.unwrap_or(0) > 0);

    // 3. <progress> intrinsic default size 180x12
    let prog_layout = compute_layout(&el("progress").build(), 400.0, 300.0, &engine);
    let prog = &prog_layout.nodes[prog_layout.root.unwrap()];
    assert!((prog.width - 180.0).abs() < 0.5);
    assert!((prog.height - 12.0).abs() < 0.5);

    // 4. <table> layout via default styles places cells side-by-side in equal columns
    let st = |tag: &str| resolve_element_style(tag, None, &[], None).0;
    let table = el("table")
        .style(st("table"))
        .child(
            el("tbody")
                .style(st("tbody"))
                .child(
                    el("tr")
                        .style(st("tr"))
                        .child(el("th").style(st("th")).child(text("A")))
                        .child(el("th").style(st("th")).child(text("B"))),
                )
                .child(
                    el("tr")
                        .style(st("tr"))
                        .child(el("td").style(st("td")).child(text("1")))
                        .child(el("td").style(st("td")).child(text("2"))),
                ),
        )
        .build();
    let tbl_layout = compute_layout(&table, 400.0, 300.0, &engine);
    let ths: Vec<_> = tbl_layout
        .nodes
        .iter()
        .filter(|n| n.tag() == Some("th"))
        .collect();
    assert_eq!(ths.len(), 2);
    assert!((ths[0].width - 200.0).abs() < 1.0);
    assert!((ths[1].width - 200.0).abs() < 1.0);
    assert!((ths[1].x - 200.0).abs() < 1.0);

    // 5. <svg> preserves hidden primitive children and sizes from viewBox / attrs / default 24x24
    let svg_vb = el("svg")
        .attr("viewBox", "0 0 32 48")
        .child(el("g").child(el("path").attr("d", "M0 0L10 10")))
        .build();
    let svg_layout = compute_layout(&svg_vb, 200.0, 200.0, &engine);
    let svg_node = &svg_layout.nodes[svg_layout.root.unwrap()];
    assert!((svg_node.width - 32.0).abs() < 0.5);
    assert!((svg_node.height - 48.0).abs() < 0.5);
    assert_eq!(svg_node.children.len(), 1);
    let g_node = &svg_layout.nodes[svg_node.children[0]];
    assert!(g_node.hidden);
    let path_node = &svg_layout.nodes[g_node.children[0]];
    assert!(path_node.hidden);
    assert_eq!(path_node.tag(), Some("path"));

    let svg_default = compute_layout(&el("svg").build(), 200.0, 200.0, &engine);
    let svg_def_node = &svg_default.nodes[svg_default.root.unwrap()];
    assert!((svg_def_node.width - 24.0).abs() < 0.5);
    assert!((svg_def_node.height - 24.0).abs() < 0.5);

    // 6. <img> intrinsic sizing from data-URL PNG and 100x100 fallback
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, 16, 10);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer
            .write_image_data(&vec![255u8; 16 * 10 * 4])
            .expect("png data");
    }
    let src = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    );
    let img_layout = compute_layout(&el("img").attr("src", src).build(), 200.0, 200.0, &engine);
    let img_node = &img_layout.nodes[img_layout.root.unwrap()];
    assert!((img_node.width - 16.0).abs() < 0.5);
    assert!((img_node.height - 10.0).abs() < 0.5);

    let missing_img = compute_layout(
        &el("img").attr("src", "/no/such/file_rusty.png").build(),
        200.0,
        200.0,
        &engine,
    );
    let missing_node = &missing_img.nodes[missing_img.root.unwrap()];
    assert!((missing_node.width - 100.0).abs() < 0.5);
    assert!((missing_node.height - 100.0).abs() < 0.5);
}

fn px_rgba(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn encode_test_png_data_url(w: u32, h: u32, rgba: &[u8]) -> String {
    use base64::Engine as _;
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(rgba).expect("png data");
    }
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    )
}

#[test]
fn wave_d_shadows_radial_gradient_ring_offset_overline_dividers_and_group_hover() {
    // 1. Multi-layer & inset box shadows
    let mut app_shadow = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 160,
            ..Default::default()
        },
        |_cx| {
            let mut s = NativeStyle::new();
            s.width = Some(Dimension::Px(100.0));
            s.height = Some(Dimension::Px(60.0));
            s.margin = Edges::all(Dimension::Px(40.0));
            s.background_color = Some(Color::rgb(255, 255, 255));
            s.box_shadows = vec![
                BoxShadow {
                    offset_x: 0.0,
                    offset_y: 8.0,
                    blur: 4.0,
                    spread: 0.0,
                    color: Color::rgba(255, 0, 0, 200),
                    inset: false,
                },
                BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur: 0.0,
                    spread: 6.0,
                    color: Color::rgba(0, 0, 255, 255),
                    inset: true,
                },
            ];
            el("div")
                .style(NativeStyle {
                    background_color: Some(Color::rgb(10, 10, 10)),
                    width: Some(Dimension::Px(240.0)),
                    height: Some(Dimension::Px(160.0)),
                    ..Default::default()
                })
                .child(el("div").style(s))
                .build()
        },
    );
    let sp = app_shadow.pixels();
    // Outer red shadow below box (x=90, y=104)
    let outer_px = px_rgba(sp, 240, 90, 104);
    assert!(
        outer_px[0] > outer_px[2] + 30,
        "expected red outer shadow pixel below box, got {outer_px:?}"
    );
    // Inset blue shadow just inside top edge (x=90, y=42) vs white center (x=90, y=70)
    let inner_edge = px_rgba(sp, 240, 90, 42);
    let inner_center = px_rgba(sp, 240, 90, 70);
    assert!(
        inner_edge[2] > 200 && inner_edge[0] < 40,
        "expected blue inset shadow inside edge, got {inner_edge:?}"
    );
    assert_eq!(inner_center, [255, 255, 255, 255]);
    let _ = &mut app_shadow;

    // 2. Radial gradient
    let app_rad = HeadlessApp::new(
        AppConfig {
            width: 120,
            height: 120,
            ..Default::default()
        },
        |_cx| {
            let mut s = NativeStyle::new();
            s.width = Some(Dimension::Px(120.0));
            s.height = Some(Dimension::Px(120.0));
            s.background_radial_gradient = Some(RadialGradient {
                stops: vec![
                    GradientStop {
                        color: Color::rgb(255, 0, 0),
                        position: Some(0.0),
                    },
                    GradientStop {
                        color: Color::rgb(0, 0, 255),
                        position: Some(1.0),
                    },
                ],
            });
            el("div").style(s).build()
        },
    );
    let rp = app_rad.pixels();
    let center = px_rgba(rp, 120, 60, 60);
    let corner = px_rgba(rp, 120, 4, 4);
    assert!(
        center[0] > center[2] + 100,
        "radial gradient center should be red-dominant, got {center:?}"
    );
    assert!(
        corner[2] > corner[0] + 100,
        "radial gradient corner should be blue-dominant, got {corner:?}"
    );

    // 3. Ring offset width & color
    let app_ring = HeadlessApp::new(
        AppConfig {
            width: 120,
            height: 120,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    background_color: Some(Color::rgb(10, 10, 10)),
                    width: Some(Dimension::Px(120.0)),
                    height: Some(Dimension::Px(120.0)),
                    ..Default::default()
                })
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(40.0)),
                    height: Some(Dimension::Px(40.0)),
                    margin: Edges::all(Dimension::Px(40.0)),
                    background_color: Some(Color::rgb(255, 255, 255)),
                    ring_offset_width: Some(4.0),
                    ring_offset_color: Some(Color::rgb(0, 255, 0)),
                    ring_width: Some(4.0),
                    ring_color: Some(Color::rgb(255, 0, 0)),
                    ..Default::default()
                }))
                .build()
        },
    );
    let rg = app_ring.pixels();
    let gap_px = px_rgba(rg, 120, 60, 38); // 2px outside box -> green offset ring
    let outer_ring_px = px_rgba(rg, 120, 60, 34); // 6px outside box -> red ring
    assert!(
        gap_px[1] > 200 && gap_px[0] < 40,
        "expected green ring-offset gap, got {gap_px:?}"
    );
    assert!(
        outer_ring_px[0] > 200 && outer_ring_px[1] < 40,
        "expected red outer ring, got {outer_ring_px:?}"
    );

    // 4. Overline text decoration (inherited)
    let without_overline = HeadlessApp::new(
        AppConfig {
            width: 160,
            height: 60,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    background_color: Some(Color::rgb(0, 0, 0)),
                    color: Some(Color::rgb(255, 255, 255)),
                    font_size: Some(20.0),
                    padding: Edges::all(Dimension::Px(10.0)),
                    ..Default::default()
                })
                .child(el("span").child(text("_____")))
                .build()
        },
    );
    let with_overline = HeadlessApp::new(
        AppConfig {
            width: 160,
            height: 60,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    background_color: Some(Color::rgb(0, 0, 0)),
                    color: Some(Color::rgb(255, 255, 255)),
                    font_size: Some(20.0),
                    padding: Edges::all(Dimension::Px(10.0)),
                    text_decoration_overline: Some(true),
                    ..Default::default()
                })
                .child(el("span").child(text("_____")))
                .build()
        },
    );
    let diff_top = (10u32..20)
        .flat_map(|y| (10u32..90).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            px_rgba(with_overline.pixels(), 160, x, y)
                != px_rgba(without_overline.pixels(), 160, x, y)
        })
        .count();
    assert!(
        diff_top > 20,
        "expected overline pixels near top of text line, diff={diff_top}"
    );

    // 5. divide-y & divide-x divider rendering
    let app_div = HeadlessApp::new(
        AppConfig {
            width: 200,
            height: 120,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(120.0)),
                    background_color: Some(Color::rgb(0, 0, 0)),
                    divide_y_width: Some(2.0),
                    divide_color: Some(Color::rgb(0, 255, 0)),
                    ..Default::default()
                })
                .child(el("div").style(NativeStyle {
                    height: Some(Dimension::Px(60.0)),
                    ..Default::default()
                }))
                .child(el("div").style(NativeStyle {
                    height: Some(Dimension::Px(60.0)),
                    ..Default::default()
                }))
                .build()
        },
    );
    let div_px = px_rgba(app_div.pixels(), 200, 100, 60);
    assert!(
        div_px[1] > 200 && div_px[0] < 30,
        "expected green divide-y line at y=60, got {div_px:?}"
    );

    let app_div_x = HeadlessApp::new(
        AppConfig {
            width: 200,
            height: 80,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Row),
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(80.0)),
                    background_color: Some(Color::rgb(0, 0, 0)),
                    divide_x_width: Some(2.0),
                    divide_color: Some(Color::rgb(255, 0, 255)),
                    ..Default::default()
                })
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(100.0)),
                    height: Some(Dimension::Px(80.0)),
                    ..Default::default()
                }))
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(100.0)),
                    height: Some(Dimension::Px(80.0)),
                    ..Default::default()
                }))
                .build()
        },
    );
    let div_x_px = px_rgba(app_div_x.pixels(), 200, 100, 40);
    assert!(
        div_x_px[0] > 200 && div_x_px[2] > 200 && div_x_px[1] < 30,
        "expected magenta divide-x line at x=100, got {div_x_px:?}"
    );

    // 6. group-hover: updates child background when parent `group` is hovered (or descendant hovered)
    let mut app_gh = HeadlessApp::new(
        AppConfig {
            width: 200,
            height: 120,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Row),
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(120.0)),
                    group: Some(true),
                    background_color: Some(Color::rgb(20, 20, 20)),
                    ..Default::default()
                })
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(60.0)),
                    height: Some(Dimension::Px(60.0)),
                    background_color: Some(Color::rgb(0, 0, 255)),
                    group_hover: Some(Box::new(NativeStyle {
                        background_color: Some(Color::rgb(255, 0, 0)),
                        ..Default::default()
                    })),
                    ..Default::default()
                }))
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(60.0)),
                    height: Some(Dimension::Px(60.0)),
                    background_color: Some(Color::rgb(0, 255, 0)),
                    ..Default::default()
                }))
                .build()
        },
    );
    let before = px_rgba(app_gh.pixels(), 200, 30, 30);
    assert_eq!(before, [0, 0, 255, 255]);
    // Hover over sibling (still inside parent `group` host!)
    app_gh.hover_at(90.0, 30.0);
    let after = px_rgba(app_gh.pixels(), 200, 30, 30);
    assert_eq!(
        after,
        [255, 0, 0, 255],
        "group-hover child should turn red when parent group descendant is hovered"
    );
}

#[test]
fn wave_d_img_object_fit_svg_path_progress_dialog_and_details_toggle() {
    // 1. <img> data-URL PNG with ObjectFit::Fill / Contain / Cover
    // 2x1 PNG: left pixel red, right pixel green
    let img_src = encode_test_png_data_url(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
    let make_img_app = |fit: ObjectFit| {
        let src = img_src.clone();
        HeadlessApp::new(
            AppConfig {
                width: 80,
                height: 80,
                ..Default::default()
            },
            move |_cx| {
                el("div")
                    .style(NativeStyle {
                        width: Some(Dimension::Px(80.0)),
                        height: Some(Dimension::Px(80.0)),
                        background_color: Some(Color::rgb(0, 0, 255)),
                        ..Default::default()
                    })
                    .child(el("img").attr("src", src.clone()).style(NativeStyle {
                        width: Some(Dimension::Px(80.0)),
                        height: Some(Dimension::Px(80.0)),
                        object_fit: Some(fit),
                        ..Default::default()
                    }))
                    .build()
            },
        )
    };
    let fill_app = make_img_app(ObjectFit::Fill);
    assert!(px_rgba(fill_app.pixels(), 80, 10, 5)[0] > 200);
    assert!(px_rgba(fill_app.pixels(), 80, 70, 5)[1] > 200);

    let contain_app = make_img_app(ObjectFit::Contain);
    // 2x1 fitted into 80x80 occupies y=20..60; top (y=5) stays blue background
    let top_bar = px_rgba(contain_app.pixels(), 80, 40, 5);
    assert_eq!(top_bar, [0, 0, 255, 255]);
    assert!(px_rgba(contain_app.pixels(), 80, 10, 40)[0] > 200);
    assert!(px_rgba(contain_app.pixels(), 80, 70, 40)[1] > 200);

    let cover_app = make_img_app(ObjectFit::Cover);
    // 2x1 covering 80x80 scales to 160x80 centered at x=-40, so x=5 is red and x=75 is green
    assert!(px_rgba(cover_app.pixels(), 80, 5, 5)[0] > 200);
    assert!(px_rgba(cover_app.pixels(), 80, 75, 5)[1] > 200);

    // 2. Full <svg><path d="..." /></svg> Lucide-style icon
    let svg_app = HeadlessApp::new(
        AppConfig {
            width: 80,
            height: 80,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(80.0)),
                    height: Some(Dimension::Px(80.0)),
                    background_color: Some(Color::rgb(15, 23, 42)),
                    display: Some(Display::Flex),
                    align_items: Some(AlignItems::Center),
                    justify_content: Some(JustifyContent::Center),
                    ..Default::default()
                })
                .child(
                    el("svg")
                        .attr("viewBox", "0 0 24 24")
                        .attr("width", "48")
                        .attr("height", "48")
                        .attr("fill", "none")
                        .attr("stroke", "#22c55e")
                        .attr("stroke-width", "2.5")
                        .child(el("path").attr("d", "M20 6 9 17l-5-5")),
                )
                .build()
        },
    );
    let green_svg_pixels = svg_app
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[1] > 150 && px[0] < 100)
        .count();
    assert!(
        green_svg_pixels > 40,
        "expected Lucide <svg><path> icon to render green pixels, got {green_svg_pixels}"
    );

    // 3. <progress> bar rendering
    let prog_app =
        HeadlessApp::new(
            AppConfig {
                width: 220,
                height: 60,
                ..Default::default()
            },
            |_cx| {
                el("div")
                    .style(NativeStyle {
                        width: Some(Dimension::Px(220.0)),
                        height: Some(Dimension::Px(60.0)),
                        padding: Edges::all(Dimension::Px(10.0)),
                        background_color: Some(Color::rgb(0, 0, 0)),
                        ..Default::default()
                    })
                    .child(el("progress").attr("value", "50").attr("max", "100").style(
                        NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(16.0)),
                            background_color: Some(Color::rgb(30, 41, 59)),
                            ..Default::default()
                        },
                    ))
                    .build()
            },
        );
    let filled_px = px_rgba(prog_app.pixels(), 220, 50, 18); // 20% along track -> blue fill
    let empty_px = px_rgba(prog_app.pixels(), 220, 180, 18); // 85% along track -> track bg
    assert!(
        filled_px[2] > 200 && filled_px[0] < 100,
        "expected blue <progress> fill, got {filled_px:?}"
    );
    assert_eq!(empty_px, [30, 41, 59, 255]);

    // 4. <dialog open> backdrop & visibility
    let dlg_app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 200,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(200.0)),
                    background_color: Some(Color::rgb(200, 200, 200)),
                    ..Default::default()
                })
                .child(
                    el("dialog")
                        .attr("open", "true")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(120.0)),
                            height: Some(Dimension::Px(80.0)),
                            background_color: Some(Color::rgb(255, 255, 255)),
                            ..Default::default()
                        })
                        .child(text("Modal")),
                )
                .build()
        },
    );
    let backdrop_px = px_rgba(dlg_app.pixels(), 300, 10, 10);
    let dialog_px = px_rgba(dlg_app.pixels(), 300, 150, 100);
    assert!(
        backdrop_px[0] < 120 && backdrop_px[0] > 60,
        "expected semi-transparent backdrop dimming gray bg, got {backdrop_px:?}"
    );
    assert_eq!(dialog_px, [255, 255, 255, 255]);

    // 5. <details>/<summary> click toggle expanding hidden content
    let mut det_app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 160,
            ..Default::default()
        },
        |_cx| {
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(160.0)),
                    padding: Edges::all(Dimension::Px(12.0)),
                    ..Default::default()
                })
                .child(
                    el("details")
                        .child(
                            el("summary")
                                .style(NativeStyle {
                                    padding: Edges {
                                        left: Some(Dimension::Px(16.0)),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                })
                                .child(text("Toggle info")),
                        )
                        .child(el("p").child(text("Secret body"))),
                )
                .build()
        },
    );
    assert!(!det_app.text_content().iter().any(|t| t == "Secret body"));
    let closed_frame = det_app.pixels().to_vec();
    assert!(det_app.click_text("Toggle info"));
    assert!(det_app.text_content().iter().any(|t| t == "Secret body"));
    assert_ne!(det_app.pixels(), closed_frame.as_slice());
    assert!(det_app.click_text("Toggle info"));
    assert!(!det_app.text_content().iter().any(|t| t == "Secret body"));
}

#[test]
fn wave_d_pointer_and_scroll_events_dispatch() {
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_down = events.clone();
    let ev_up = events.clone();
    let ev_dbl = events.clone();
    let ev_scroll = events.clone();

    let mut app = HeadlessApp::new(
        AppConfig {
            width: 300,
            height: 200,
            ..Default::default()
        },
        move |_cx| {
            let d = ev_down.clone();
            let u = ev_up.clone();
            let db = ev_dbl.clone();
            let sc = ev_scroll.clone();
            el("div")
                .style(NativeStyle {
                    width: Some(Dimension::Px(300.0)),
                    height: Some(Dimension::Px(100.0)),
                    overflow_y: Some(Overflow::Scroll),
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    ..Default::default()
                })
                .on_scroll(move |sx, sy| {
                    sc.lock().unwrap().push(format!("scroll:{sx:.0},{sy:.0}"));
                })
                .child(
                    el("div")
                        .style(NativeStyle {
                            width: Some(Dimension::Px(280.0)),
                            height: Some(Dimension::Px(60.0)),
                            flex_shrink: Some(0.0),
                            ..Default::default()
                        })
                        .on_mouse_down(move || d.lock().unwrap().push("down".to_string()))
                        .on_mouse_up(move || u.lock().unwrap().push("up".to_string()))
                        .on_double_click(move || db.lock().unwrap().push("dbl".to_string()))
                        .child(text("Target")),
                )
                .child(el("div").style(NativeStyle {
                    width: Some(Dimension::Px(280.0)),
                    height: Some(Dimension::Px(240.0)),
                    flex_shrink: Some(0.0),
                    ..Default::default()
                }))
                .build()
        },
    );

    assert!(app.click_at(40.0, 20.0));
    assert!(app.double_click_at(40.0, 20.0));
    app.scroll_at(40.0, 20.0, 0.0, 50.0);

    let log = events.lock().unwrap().clone();
    assert_eq!(log, vec!["down", "up", "dbl", "scroll:0,50"]);
}

#[test]
fn wave_d_rich_text_editing_selection_clipboard_textarea_nav_and_scroll() {
    // 1. Single-line input: click-to-place caret, Shift+Arrow selection + replace, Ctrl+C/X/V
    let mut app = HeadlessApp::new(
        AppConfig {
            width: 400,
            height: 240,
            ..Default::default()
        },
        |cx| {
            let (val, set_val) = cx.use_state(|| "abcdef".to_string());
            let (area, set_area) = cx.use_state(|| "line1\nline22\nli3".to_string());
            let set_v = set_val.clone();
            let set_a = set_area.clone();
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    gap: Some(12.0),
                    padding: Edges::all(Dimension::Px(10.0)),
                    width: Some(Dimension::Px(400.0)),
                    ..Default::default()
                })
                .child(
                    el("input")
                        .attr("id", "single")
                        .placeholder("single")
                        .value(val)
                        .style(NativeStyle {
                            width: Some(Dimension::Px(200.0)),
                            height: Some(Dimension::Px(32.0)),
                            font_size: Some(16.0),
                            padding: Edges::xy(Dimension::Px(6.0), Dimension::Px(4.0)),
                            ..Default::default()
                        })
                        .on_change(move |s| set_v.set(s)),
                )
                .child(
                    el("textarea")
                        .attr("id", "multi")
                        .placeholder("multi")
                        .value(area)
                        .style(NativeStyle {
                            width: Some(Dimension::Px(240.0)),
                            height: Some(Dimension::Px(100.0)),
                            font_size: Some(16.0),
                            padding: Edges::xy(Dimension::Px(6.0), Dimension::Px(4.0)),
                            ..Default::default()
                        })
                        .on_change(move |s| set_a.set(s)),
                )
                .build()
        },
    );

    // Click near start of single-line input to place caret at index 0
    assert!(app.click_at(16.0, 26.0));
    assert_eq!(app.interaction_state().caret_pos, Some(0));

    // Select first two chars ("ab") via Shift+ArrowRight twice
    assert!(app.press_key_with_modifiers("ArrowRight", true, false));
    assert!(app.press_key_with_modifiers("ArrowRight", true, false));
    assert_eq!(app.interaction_state().selection_anchor, Some(0));
    assert_eq!(app.interaction_state().caret_pos, Some(2));

    // Copy ("ab") with Ctrl+C
    assert!(app.press_key_with_modifiers("c", false, true));
    assert_eq!(app.clipboard(), "ab");

    // Replace selection with "X"
    assert!(app.press_key("X"));
    assert!(app.text_content().iter().any(|t| t == "Xcdef"));

    // Select last char ("f") with End, Shift+ArrowLeft, cut with Ctrl+X
    assert!(app.press_key("End"));
    assert!(app.press_key_with_modifiers("ArrowLeft", true, false));
    assert!(app.press_key_with_modifiers("x", false, true));
    assert_eq!(app.clipboard(), "f");
    assert!(app.text_content().iter().any(|t| t == "Xcde"));

    // Move to start and paste ("f") with Ctrl+V
    assert!(app.press_key("Home"));
    assert!(app.press_key_with_modifiers("v", false, true));
    assert!(app.text_content().iter().any(|t| t == "fXcde"));

    // Multiline textarea ArrowUp / ArrowDown navigation ("line1\nline22\nli3")
    assert!(app.click_at(20.0, 66.0)); // top line of textarea
    assert!(app.press_key("End")); // caret at end of text (index 16, line 2 col 3: "li3")
    assert_eq!(app.interaction_state().caret_pos, Some(16));
    assert!(app.press_key("ArrowUp")); // line 1 ("line22", starts at 6), col 3 -> index 9
    assert_eq!(app.interaction_state().caret_pos, Some(9));
    assert!(app.press_key("ArrowUp")); // line 0 ("line1", starts at 0), col 3 -> index 3
    assert_eq!(app.interaction_state().caret_pos, Some(3));
    assert!(app.press_key("ArrowDown")); // back to line 1 col 3 -> index 9
    assert_eq!(app.interaction_state().caret_pos, Some(9));
    // Insert 'Z' at index 9 -> "line1\nlinZe22\nli3"
    assert!(app.press_key("Z"));
    assert!(
        app.text_content()
            .iter()
            .any(|t| t == "line1\nlinZe22\nli3")
    );

    // 2. Stateful input_scroll_x does not snap to 0 when stepping caret left
    let mut scroll_app = HeadlessApp::new(
        AppConfig {
            width: 240,
            height: 80,
            ..Default::default()
        },
        |cx| {
            let (val, set_val) = cx.use_state(|| {
                "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyz"
                    .to_string()
            });
            el("input")
                .placeholder("wide")
                .value(val)
                .style(NativeStyle {
                    width: Some(Dimension::Px(120.0)),
                    height: Some(Dimension::Px(32.0)),
                    font_size: Some(16.0),
                    padding: Edges::xy(Dimension::Px(4.0), Dimension::Px(4.0)),
                    ..Default::default()
                })
                .on_change(move |s| set_val.set(s))
                .build()
        },
    );
    assert!(scroll_app.click_at(100.0, 16.0));
    assert!(scroll_app.press_key("End"));
    let fk = scroll_app
        .interaction_state()
        .focused_key
        .clone()
        .expect("input should be focused");
    let scroll_at_end = scroll_app
        .interaction_state()
        .input_scroll_x
        .get(&fk)
        .copied()
        .unwrap_or(0.0);
    assert!(
        scroll_at_end > 50.0,
        "long input should scroll horizontally at End, got {scroll_at_end}"
    );
    assert!(scroll_app.press_key("ArrowLeft"));
    let scroll_after_left = scroll_app
        .interaction_state()
        .input_scroll_x
        .get(&fk)
        .copied()
        .unwrap_or(0.0);
    assert!(
        (scroll_after_left - scroll_at_end).abs() < 0.01,
        "stepping caret left inside visible range must not snap scroll_x to 0 ({scroll_at_end} -> {scroll_after_left})"
    );
}
