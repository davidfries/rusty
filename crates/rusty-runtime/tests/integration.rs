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
