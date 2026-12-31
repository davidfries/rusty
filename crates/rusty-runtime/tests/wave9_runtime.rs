//! Wave 9 runtime-gap coverage: `js_object_omit`, `idb-keyval` async store,
//! DOM/Web additions, `JsError` helpers, Three/WebGPU gaps, and `JsValueExt` shims.

use rusty_runtime::prelude::*;
use serde_json::json;

/// Minimal single-future executor so async helpers can be exercised in tests.
fn block_on<Fut: std::future::Future>(fut: Fut) -> Fut::Output {
    use std::sync::{Arc, Condvar, Mutex};
    use std::task::{Context, Poll, Wake, Waker};

    #[derive(Clone)]
    struct WakeHandle(Arc<(Mutex<bool>, Condvar)>);

    impl Wake for WakeHandle {
        fn wake(self: Arc<Self>) {
            let (lock, cvar) = &*self.0;
            let mut ready = lock.lock().unwrap();
            *ready = true;
            drop(ready);
            cvar.notify_all();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.clone().wake();
        }
    }

    let state = Arc::new((Mutex::new(false), Condvar::new()));
    let waker = Waker::from(Arc::new(WakeHandle(Arc::clone(&state))));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                let (lock, cvar) = &*state;
                let mut ready = lock.lock().unwrap();
                while !*ready {
                    ready = cvar.wait(ready).unwrap();
                }
                *ready = false;
            }
        }
    }
}

#[test]
fn js_object_omit_filters_keys_and_handles_non_objects() {
    let obj = json!({ "a": 1, "b": 2, "c": 3 });
    assert_eq!(js_object_omit(&obj, &["b"]), json!({ "a": 1, "c": 3 }));
    assert_eq!(js_object_omit(&obj, &["a", "c", "missing"]), json!({ "b": 2 }));
    assert_eq!(js_object_omit(&obj, &[]), obj);

    assert_eq!(js_object_omit(&json!(null), &["a"]), json!({}));
    assert_eq!(js_object_omit(&json!([1, 2, 3]), &["0"]), json!({}));
    assert_eq!(js_object_omit(&json!("hello"), &["a"]), json!({}));
}

#[test]
fn idb_keyval_roundtrip_del_keys_and_clear() {
    block_on(async {
        idb_clear().await;
        assert!(idb_keys().await.is_empty());
        assert!(idb_get("missing").await.is_null());

        idb_set("alpha", json!({ "n": 1 })).await;
        idb_set(String::from("beta"), "two").await;
        idb_set(42, true).await;
        idb_set(json!("gamma"), 3).await;

        assert_eq!(idb_get("alpha").await, json!({ "n": 1 }));
        assert_eq!(idb_get(json!("beta")).await, json!("two"));
        assert_eq!(idb_get(42).await, json!(true));
        assert_eq!(idb_get("42").await, json!(true));
        assert_eq!(idb_get("gamma").await, json!(3));

        let mut keys = idb_keys().await;
        keys.sort();
        assert_eq!(keys, vec!["42", "alpha", "beta", "gamma"]);

        idb_del("beta").await;
        assert!(idb_get("beta").await.is_null());
        idb_del(42).await;
        assert!(idb_get(42).await.is_null());

        let mut remaining = idb_keys().await;
        remaining.sort();
        assert_eq!(remaining, vec!["alpha", "gamma"]);

        idb_clear().await;
        assert!(idb_keys().await.is_empty());
        assert!(idb_get("alpha").await.is_null());
    });
}

#[test]
fn abort_signal_any_and_create_image_bitmap() {
    let sig_from_typed = AbortSignal::any(vec![AbortSignal::new(), AbortSignal::abort()]);
    assert!(!sig_from_typed.aborted());

    let sig_from_json = AbortSignal::any(vec![json!({ "aborted": false })]);
    assert!(!sig_from_json.aborted());

    let empty_sig = AbortSignal::any(Vec::<AbortSignal>::new());
    assert!(!empty_sig.aborted());

    let bitmap = block_on(create_image_bitmap(json!({ "width": 16, "height": 16 })));
    assert!(bitmap.is_null());
}

#[test]
fn css_style_css_text_and_dom_token_list_behavior() {
    let mut style = CSSStyleDeclaration::default();
    assert_eq!(style.css_text, "");
    style.css_text = "color: red;".to_string();
    assert_eq!(style.css_text, "color: red;");

    let el = HTMLElement::new("div");
    let list = el.class_list.clone();
    assert_eq!(list.length(), 0.0);
    assert!(!list.contains("active"));

    list.add("active");
    list.add("active");
    list.add("");
    list.add(String::from("open"));
    assert_eq!(list.length(), 2.0);
    assert!(el.class_list.contains("active"));
    assert!(el.class_list.contains("open"));

    list.remove("active");
    assert!(!el.class_list.contains("active"));
    assert_eq!(el.class_list.length(), 1.0);

    assert!(el.class_list.toggle("selected"));
    assert!(el.class_list.contains("selected"));
    assert!(!el.class_list.toggle("selected"));
    assert!(!el.class_list.contains("selected"));
    assert!(!el.class_list.toggle(""));

    let cloned = el.clone_node(true);
    cloned.class_list.add("isolated");
    assert!(cloned.class_list.contains("isolated"));
    assert!(!el.class_list.contains("isolated"));
    assert_ne!(cloned.class_list, el.class_list);
}

#[test]
fn dom_child_option_and_dom_children_unit() {
    let mut root = HTMLElement::new("div");
    root.append(None::<HTMLElement>);
    assert!(root.children.is_empty());

    root.append(Some(HTMLElement::new("span")));
    root.append(Some("hello"));
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].tag_name, "SPAN");
    assert_eq!(root.children[1].text_content, "hello");

    root.replace_children(());
    assert!(root.children.is_empty());
}

#[test]
fn js_window_fetch_and_js_error_methods() {
    let win = JsWindow::default();
    assert!(win.fetch.is_null());

    let err = JsError::new("network failed");
    assert_eq!(err.message, "network failed");
    assert_eq!(err.status(), 0.0);
    assert_eq!(err.detail(), "");

    let literal = JsError {
        message: "legacy".to_string(),
    };
    assert_eq!(literal.status(), 0.0);
    assert_eq!(literal.detail(), "");
}

#[test]
fn material_color_node_and_webgpu_renderer_api() {
    assert_eq!(Material::default().color_node, None);

    let with_node = Material::new(json!({ "colorNode": { "kind": "vec4" } }));
    assert_eq!(with_node.color_node, Some(json!({ "kind": "vec4" })));

    let with_null_node = Material::new(json!({ "colorNode": null }));
    assert_eq!(with_null_node.color_node, None);

    block_on(async {
        let mut renderer = WebGPURenderer::new(json!({ "width": 320.0, "height": 240.0 }));
        assert!(renderer.backend.is_null());
        assert_eq!(renderer.dom_element.width, 320.0);
        assert_eq!(renderer.dom_element.height, 240.0);

        // init / set_render_target / read_render_target_pixels_async work via &self
        // including on temporary owned values.
        WebGPURenderer::default().init().await;
        renderer.init().await;

        let target = WebGLRenderTarget::new(4.0, 4.0, json!({}));
        renderer.set_render_target(&target);
        renderer.set_render_target(None::<&WebGLRenderTarget>);

        let mut scene = Scene::new();
        let mut camera = PerspectiveCamera::new(60.0, 320.0 / 240.0, 0.1, 100.0);
        renderer.render(&mut scene, &mut camera);

        let pixels = renderer
            .read_render_target_pixels_async(&target, 0.0, 0.0, 2.0, 3.0)
            .await;
        assert_eq!(pixels.len(), 24);
        assert_eq!(pixels[0], 0.0);

        let empty_pixels = renderer
            .read_render_target_pixels_async(&target, 0.0, 0.0, f64::NAN, 3.0)
            .await;
        assert!(empty_pixels.is_empty());

        assert!(!renderer.disposed);
        renderer.dispose();
        assert!(renderer.disposed);
    });
}

#[test]
fn js_value_ext_append_array_buffer_and_get_time() {
    let val = json!({ "ok": true });
    val.append(HTMLElement::new("span"));
    assert!(val.array_buffer().to_vec().is_empty());
    assert_eq!(val.get_time(), 0.0);

    let ts = json!(1_700_000_000_000.0);
    assert_eq!(ts.get_time(), 1_700_000_000_000.0);
}

#[test]
fn html_canvas_element_event_listener_methods() {
    let canvas = HTMLCanvasElement::default();
    let handler = || {};
    canvas.add_event_listener("pointerdown", handler);
    canvas.add_event_listener(String::from("resize"), || {});
    canvas.remove_event_listener("pointerdown", handler);
    canvas.remove_event_listener(String::from("resize"), || {});
}
