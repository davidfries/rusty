//! Wave 8 runtime-gap coverage: promise-style `JsValueExt` shims, DOM child
//! conversion, blob stream stubs, typed-array/Date/WebGL additions and the
//! misc `Display`/`From` impls added to silence generated-code errors.

use rusty_runtime::prelude::*;

/// Minimal single-future executor so async stubs can be exercised in tests.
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

#[derive(serde::Deserialize, PartialEq, Debug)]
struct Point {
    x: u32,
}

// ---------------------------------------------------------------------------
// JsValueExt promise-style shims
// ---------------------------------------------------------------------------

#[test]
fn value_catch_substitutes_null_and_passes_the_rest() {
    let null = serde_json::Value::Null;
    let got = null.catch(|| serde_json::json!({ "detail": "fallback" }));
    assert_eq!(got["detail"], serde_json::json!("fallback"));

    let ok = serde_json::json!({ "a": 1 });
    assert_eq!(
        ok.catch(|| serde_json::json!({ "detail": "fallback" })),
        ok,
        "non-null values must pass through unchanged"
    );

    // Handler results convert back into JSON (Option/Map/String shapes).
    assert!(null.catch(|| None::<serde_json::Value>).is_null());
    assert_eq!(null.catch(|| "plain".to_string()), serde_json::json!("plain"));
}

#[test]
fn value_then_applies_handler_and_chains() {
    let ok = serde_json::json!({ "a": 2 });
    let doubled = ok.then(|v| v["a"].as_f64().map(|x| x * 2.0));
    assert_eq!(doubled, serde_json::json!(4.0));

    // Generated chains: `.catch(...).then(...)` / `.then(...).catch(...)`.
    let chained = serde_json::Value::Null
        .catch(|| serde_json::json!({ "a": 1 }))
        .then(|v| v["a"].clone());
    assert_eq!(chained, serde_json::json!(1));
}

#[test]
fn value_finally_runs_side_effect_and_preserves_value() {
    let ok = serde_json::json!({ "a": 1 });
    let mut side = 0;
    let result = ok.finally(|| side += 1);
    assert_eq!(side, 1);
    assert_eq!(result, ok);
}

#[test]
fn value_unwrap_or_else_matches_nullish_thunk_shape() {
    let ok = serde_json::json!({ "site": "kuff" });
    assert_eq!(
        serde_json::Value::Null.unwrap_or_else(|| 42),
        serde_json::json!(42)
    );
    assert_eq!(ok.unwrap_or_else(|| 42), ok);
}

#[test]
fn value_json_shim_roundtrips_and_errors() {
    let value = serde_json::json!({ "x": 7 });
    let parsed: Point = value.json().expect("valid point payload");
    assert_eq!(parsed, Point { x: 7 });

    let bad = serde_json::json!("not a point");
    assert!(bad.json::<Point>().is_err());
}

#[test]
fn value_signal_shims_are_noops() {
    let signal = serde_json::json!({ "aborted": false });
    signal.abort();
    signal.throw_if_aborted();
    signal.add_event_listener("abort".to_string(), || {});
    // Shims must not alter the value or panic.
    assert_eq!(signal, serde_json::json!({ "aborted": false }));
}

// ---------------------------------------------------------------------------
// URLSearchParams / canvas / blob streams
// ---------------------------------------------------------------------------

#[test]
fn url_search_params_insert_replaces_and_stringifies() {
    let mut query = URLSearchParams::new("?lat=1&lon=2");
    query.insert("days".to_string(), 7);
    query.insert("profile".to_string(), "full".to_string());
    assert_eq!(query.get("days").as_deref(), Some("7"));
    assert_eq!(query.get("profile").as_deref(), Some("full"));

    // Map-style values serialize to their JS string form …
    query.insert("periods".to_string(), vec![1.0_f64, 2.0]);
    assert_eq!(query.get("periods").as_deref(), Some("[1.0,2.0]"));

    // … and insertion replaces existing keys instead of appending duplicates.
    query.insert("lat", 5);
    assert_eq!(query.get_all("lat"), vec!["5".to_string()]);
}

#[test]
fn canvas_to_data_url_returns_prefixed_url() {
    let canvas = HTMLCanvasElement::default();
    let png = canvas.to_data_url(String::from("image/png"));
    assert!(png.starts_with("data:image/png;base64,"));
    let jpeg = canvas.to_data_url("image/jpeg");
    assert!(jpeg.starts_with("data:image/jpeg;base64,"));
}

#[test]
fn blob_stream_pipe_reader_chain_completes() {
    let blob = Blob::new(Vec::new(), serde_json::json!({ "type": "application/zip" }));
    let stream = blob.stream().pipe_through(());
    assert_eq!(stream.to_string(), "[object Blob]");

    let reader = stream.get_reader();
    let result = block_on(reader.read());
    assert!(result.done, "headless streams report completion immediately");
    assert!(result.value.is_empty());

    // Generated inflate loops break on the first done flag.
    let mut length = 0.0_f64;
    loop {
        let chunk = block_on(reader.read());
        if chunk.done {
            break;
        }
        length += chunk.value.len() as f64;
    }
    assert_eq!(length, 0.0);

    block_on(reader.cancel());
}

// ---------------------------------------------------------------------------
// DOM child conversion
// ---------------------------------------------------------------------------

#[test]
fn dom_append_accepts_child_shapes() {
    let mut root = HTMLElement::new("div");
    root.append(HTMLElement::new("span"));
    root.append("text node".to_string());
    root.append("literal");
    root.append(serde_json::json!({ "a": 1 }));
    let extra = HTMLElement::new("b");
    root.append(&extra);

    assert_eq!(root.children.len(), 5);
    assert_eq!(root.children[0].tag_name, "SPAN");
    assert_eq!(root.children[1].text_content, "text node");
    assert_eq!(root.children[1].tag_name, "SPAN");
    assert_eq!(root.children[4].tag_name, "B");
}

#[test]
fn dom_replace_children_swaps_the_tree() {
    let mut root = HTMLElement::new("div");
    root.append(HTMLElement::new("old"));
    root.append("stale");

    root.replace_children(vec![HTMLElement::new("old2"), HTMLElement::new("i")]);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].tag_name, "OLD2");
    assert_eq!(root.children[1].tag_name, "I");

    root.replace_children(vec![serde_json::json!("fresh")]);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].text_content, "fresh");

    // Single-node and string forms also work.
    root.replace_children(HTMLElement::new("solo"));
    assert_eq!(root.children.len(), 1);
    root.scroll_into_view(serde_json::json!({ "block": "nearest" }));
}

// ---------------------------------------------------------------------------
// Typed arrays, dates, regex, errors, URLs
// ---------------------------------------------------------------------------

#[test]
fn uint8array_insert_copies_at_offset_and_displays_like_js() {
    let source = Uint8Array::from_bytes(&[7u8, 8, 9]);
    let mut target = Uint8Array::new(10.0);
    target.insert(source.clone(), 2.0);
    assert_eq!(target.0.len(), 10);
    assert_eq!(&target.0[2..5], &[7.0, 8.0, 9.0]);
    assert_eq!(source.to_string(), "7,8,9");
    assert_eq!(Uint8Array::default().to_string(), "");
}

#[test]
fn js_date_field_getters_are_utc_based() {
    let epoch = JsDate::from_ms(0.0);
    assert_eq!(epoch.get_hours(), 0.0);
    assert_eq!(epoch.get_full_year(), 1970.0);
    assert_eq!(epoch.get_month(), 0.0);
    assert_eq!(epoch.get_date(), 1.0);

    let date = JsDate::from_str_input("2024-02-29T12:34:56Z");
    assert_eq!(date.get_hours(), 12.0);
    assert_eq!(date.get_minutes(), 34.0);
    assert_eq!(date.get_seconds(), 56.0);
    assert_eq!(date.get_full_year(), 2024.0);
    assert_eq!(date.get_month(), 1.0);
    assert_eq!(date.get_date(), 29.0);
}

#[test]
fn regexp_display_matches_js_tostring() {
    let re = JsRegExp::new("^a+$", "gi");
    assert_eq!(re.to_string(), "/^a+$/gi");
}

#[test]
fn js_error_and_js_url_convert_to_string() {
    let err = JsError {
        message: "boom".to_string(),
    };
    assert_eq!(String::from(err), "boom");

    let url = JsUrl {
        href: "https://example.com/radar".to_string(),
        ..JsUrl::default()
    };
    assert_eq!(String::from(url), "https://example.com/radar");
}

// ---------------------------------------------------------------------------
// Response / hooks / three / webgl / media / document / promise stub
// ---------------------------------------------------------------------------

#[test]
fn fetch_response_blob_wraps_body_with_content_type() {
    let mut response = FetchResponse::new(r#"{"a":1}"#);
    response.headers.insert(
        "content-type".to_string(),
        "application/json".to_string(),
    );
    let blob = response.blob();
    assert_eq!(blob.bytes, br#"{"a":1}"#.to_vec());
    assert_eq!(blob.r#type, "application/json");
}

#[test]
fn ref_handle_callback_call_invokes_stored_fn() {
    let handle: RefHandle<Callback<i32, i32>> = RefHandle::new(Callback::new(|v| v * 2));
    assert_eq!(handle.call(21), 42);

    let optionals: RefHandle<Callback<Option<String>, String>> =
        RefHandle::new(Callback::new(|v: Option<String>| {
            v.unwrap_or_else(|| "none".to_string())
        }));
    assert_eq!(optionals.call(None), "none");
    assert_eq!(optionals.call(Some("kit".to_string())), "kit");
}

#[test]
fn vector3_insert_updates_xy_and_keeps_z() {
    let mut v = Vector3::new(1.0, 2.0, 3.0);
    v.insert(9.0, 8.0);
    assert_eq!((v.x, v.y, v.z), (9.0, 8.0, 3.0));
}

#[test]
fn webgl2_wave8_consts_and_buffer_sub_data() {
    assert_eq!(WebGL2RenderingContext::STREAM_READ, 0x88EB as f64);
    assert_eq!(WebGL2RenderingContext::PACK_ALIGNMENT, 0x0D05 as f64);
    assert_eq!(WebGL2RenderingContext::CONDITION_SATISFIED, 0x92BB as f64);
    assert_eq!(WebGL2RenderingContext::WAIT_FAILED, 0x92DC as f64);

    let gl = WebGL2RenderingContext::default();
    let data = Float32Array(vec![0.0; 4]);
    gl.get_buffer_sub_data(WebGL2RenderingContext::PIXEL_PACK_BUFFER, 0.0, data);
    assert!(!gl.is_context_lost());
}

#[test]
fn media_stream_track_accessors_exist() {
    let stream = MediaStream::default();
    assert!(stream.get_video_tracks().is_empty());
    assert!(stream.get_audio_tracks().is_empty());
    assert!(stream.get_tracks().is_empty());
}

#[test]
fn document_exec_command_reports_failure() {
    assert!(!js_document().exec_command(String::from("copy")));
    assert!(!js_document().exec_command("paste"));
}

#[test]
fn promise_stub_iteration_and_chains_survive() {
    let stub = JsPromiseStub;
    assert_eq!(stub.iter().count(), 0);

    let mut ran = 0;
    let stepped = stub.finally(|| ran += 1);
    assert_eq!(ran, 1);
    assert_eq!(stepped, stub);

    // catch now returns Self so chains keep working.
    let chained = stub.catch(|| {}).then(|| {});
    assert_eq!(chained, stub);

    // The stub remains awaitable with its original Null output.
    assert!(block_on(stub).is_null());
}
