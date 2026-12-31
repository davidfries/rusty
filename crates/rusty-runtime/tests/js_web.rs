use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rusty_runtime::js_web::{
    AbortController, AbortSignal, CSSStyleDeclaration, DOMRect, FontFace, HTMLImageElement,
    IntlDateTimeFormat, JsEventTarget, JsRegExp, JsWorker, Path2D, TextDecoder, TextEncoder,
    URLSearchParams, js_delete_json_key, js_document, js_import_meta, js_intl,
};
use rusty_runtime::prelude::*;

#[test]
fn typed_arrays_array_buffer_and_dataview_roundtrip() {
    let mut f = Float32Array::new(4.0);
    assert_eq!(f.len(), 4);
    f[0] = 0.25;
    f[1] = -0.5;
    let sub = f.subarray(0.0, 2.0);
    assert_eq!(sub.len(), 2);
    assert!((sub[1] + 0.5).abs() < 1e-9);

    let mut dst = Float32Array::new(4.0);
    dst.set_at(sub, 2.0);
    assert!((dst[2] - 0.25).abs() < 1e-9);
    assert!((dst[3] + 0.5).abs() < 1e-9);

    let u = Uint8Array::new(3.0);
    assert_eq!(u.len(), 3);

    let buf = ArrayBuffer::new(8.0);
    let view = DataView::new(buf.clone());
    view.set_uint16(0.0, 0x1234 as f64, true);
    view.set_int16(2.0, -1234.0, true);
    view.set_uint32(4.0, 0xdeadbeefu32 as f64, true);
    assert_eq!(view.get_uint16(0.0, true), 0x1234 as f64);
    assert_eq!(view.get_int16(2.0, true), -1234.0);
    assert_eq!(view.get_uint32(4.0, true), 0xdeadbeefu32 as f64);
}

#[test]
fn js_date_set_crypto_url_and_helpers_work() {
    let d = JsDate::from_str_input("2026-04-15T12:34:56.000Z");
    assert_eq!(d.to_iso_string(), "2026-04-15T12:34:56.000Z");
    assert_eq!(
        d.to_locale_time_string(vec![], serde_json::json!({})),
        "12:34"
    );

    let mut set = JsSet::new(vec!["a".to_string(), "b".to_string()]);
    assert!(set.has("a"));
    assert_eq!(set.size(), 2.0);
    assert!(set.add("c".to_string()));
    assert!(set.delete("b"));
    assert!(!set.has("b"));

    let fset = JsSet::new(vec![1.5_f64, 2.5, 1.5]);
    assert_eq!(fset.size(), 2.0);
    assert!(fset.has(&1.5_f64));
    assert!(!fset.has(&9.0_f64));
    let mut fset = fset;
    assert!(fset.add(3.0_f64));
    assert!(!fset.add(3.0_f64));
    assert!(fset.delete(&2.5_f64));
    let mut collected = Vec::new();
    collected.extend(fset.clone());
    assert_eq!(collected, vec![1.5, 3.0]);
    assert_eq!(serde_json::to_value(&fset).unwrap(), serde_json::json!([1.5, 3.0]));
    let str_set: JsSet<String> = JsSet::default();
    assert!(str_set.is_empty() && str_set.len() as f64 == 0.0);

    use rusty_runtime::js_web::{js_to_bool, js_to_f64};
    assert!(js_to_bool(&1.5_f64));
    assert!(!js_to_bool(&0.0_f64));
    assert!(!js_to_bool(&None::<String>));
    assert!(js_to_bool(&Some("x")));
    assert_eq!(js_to_f64(&"2.5".to_string()), 2.5);
    assert_eq!(js_to_f64(&Some(4.0_f64)), 4.0);

    let uuid = js_crypto().random_uuid();
    assert_eq!(uuid.len(), 36);
    assert_eq!(&uuid[14..15], "4");

    let blob = Blob::from_bytes(b"hello".to_vec(), "text/plain");
    let url = js_url().create_object_url(blob.clone());
    assert!(url.starts_with("blob:rusty://"));
    assert_eq!(js_url().get_blob(&url), Some(blob));
    js_url().revoke_object_url(Some(url.clone()));
    assert_eq!(js_url().get_blob(&url), None);

    assert_eq!(js_char_code_at("ABC", 1.0), 66.0);
    assert_eq!(js_number_to_radix(255.0, 16.0), "ff");
    assert!(js_value_truthy(&serde_json::json!("non-empty")));
    assert!(!js_value_truthy(&serde_json::json!("")));
    assert!(!js_value_truthy(&serde_json::json!(0)));
    assert!(!js_value_truthy(&serde_json::Value::Null));
}

#[test]
fn audio_context_decodes_16bit_pcm_wav() {
    // Build a minimal 4-sample mono 16-bit PCM WAV buffer at 16000 Hz.
    let samples: [i16; 4] = [0, 16384, -16384, 32767];
    let data_len = (samples.len() * 2) as u32;
    let buf = ArrayBuffer::new((44 + data_len) as f64);
    let view = DataView::new(buf.clone());
    for (i, b) in b"RIFF".iter().enumerate() {
        view.set_uint8(i as f64, *b as f64);
    }
    view.set_uint32(4.0, (36 + data_len) as f64, true);
    for (i, b) in b"WAVEfmt ".iter().enumerate() {
        view.set_uint8((8 + i) as f64, *b as f64);
    }
    view.set_uint32(16.0, 16.0, true);
    view.set_uint16(20.0, 1.0, true); // PCM
    view.set_uint16(22.0, 1.0, true); // mono
    view.set_uint32(24.0, 16000.0, true);
    view.set_uint32(28.0, 32000.0, true);
    view.set_uint16(32.0, 2.0, true);
    view.set_uint16(34.0, 16.0, true);
    for (i, b) in b"data".iter().enumerate() {
        view.set_uint8((36 + i) as f64, *b as f64);
    }
    view.set_uint32(40.0, data_len as f64, true);
    for (i, s) in samples.iter().enumerate() {
        view.set_int16((44 + i * 2) as f64, *s as f64, true);
    }

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let decoded = rt.block_on(async { AudioContext::new().decode_audio_data(buf).await });
    assert_eq!(decoded.sample_rate, 16000.0);
    assert_eq!(decoded.number_of_channels, 1.0);
    let ch = decoded.get_channel_data(0.0);
    assert_eq!(ch.len(), 4);
    assert!((ch[1] - 0.5).abs() < 1e-4);
    assert!((ch[2] + 0.5).abs() < 1e-4);
}

#[test]
fn js_map_array_and_set_method_compatibility() {
    // HashMap.delete and HashMap.has via prelude-exported JsMapExt.
    let mut map: HashMap<String, serde_json::Value> = HashMap::new();
    map.insert("alpha".to_string(), serde_json::json!(1));
    map.insert("beta".to_string(), serde_json::json!(2));
    assert!(map.has(&"alpha".to_string()));
    assert!(map.has("beta")); // &str lookup via Borrow
    assert!(!map.has("missing"));
    assert!(map.delete("alpha".to_string()));
    assert!(!map.delete("alpha".to_string()));
    let beta_key = "beta".to_string();
    let beta_ref = &beta_key;
    assert!(map.delete(beta_ref)); // &String reference accepted via Borrow
    assert!(map.is_empty());

    // HashMap keys()/values() .iter() compatibility via JsMapIterExt.
    let mut other = HashMap::new();
    other.insert("x".to_string(), 10);
    other.insert("y".to_string(), 20);
    let mut keys: Vec<String> = other.keys().iter().cloned().collect();
    keys.sort();
    assert_eq!(keys, vec!["x".to_string(), "y".to_string()]);
    let mut vals: Vec<i32> = other.values().iter().copied().collect();
    vals.sort();
    assert_eq!(vals, vec![10, 20]);
    let mut seen = 0;
    for _k in other.keys().iter() {
        seen += 1;
    }
    assert_eq!(seen, 2);

    // JsSet.iter and Vec.has.
    let set = JsSet::new(vec!["a".to_string(), "b".to_string()]);
    assert_eq!(set.iter().count(), 2);
    assert!(set.iter().any(|s| s == "b"));
    let items = vec!["a".to_string(), "b".to_string()];
    assert!(items.has("a"));
    assert!(!items.has("z"));
    let values = vec![serde_json::json!(1), serde_json::json!(2)];
    assert!(values.has(&serde_json::json!(2)));
    assert!(!values.has("not-there"));
}

#[test]
fn js_value_extension_methods_cover_generated_shapes() {
    use serde_json::{Value, json};

    // as_ref: non-null -> Some(&Value), null -> None.
    let obj = json!({"theme": "dark", "id": "abc"});
    assert_eq!(
        obj.as_ref().map(|opt| opt["theme"].clone()),
        Some(json!("dark"))
    );
    assert_eq!(Value::Null.as_ref(), None);
    let via_and_then = json!([10, 20]).as_ref().and_then(|opt| opt.get(1).cloned());
    assert_eq!(via_and_then, Some(json!(20)));
    assert!(obj.as_ref().is_some());
    assert!(Value::Null.is_none());
    assert!(!Value::Null.is_some());
    assert!(obj.is_some());

    // len / is_empty / to_vec / iter array shapes.
    let arr = json!([3, 1, 2]);
    assert_eq!(arr.len(), 3);
    assert_eq!((arr.len() as f64), 3.0_f64);
    assert_eq!(json!("héllo").len(), 5);
    assert_eq!(obj.len(), 2);
    assert_eq!(Value::Null.len(), 0);
    assert!(Value::Null.is_empty());
    assert!(!arr.is_empty());
    assert_eq!(arr.to_vec(), vec![json!(3), json!(1), json!(2)]);
    let doubled: Vec<Value> = arr.iter().map(|v| json!(js_as_f64(v) * 2.0)).collect();
    assert_eq!(doubled, vec![json!(6.0), json!(2.0), json!(4.0)]);
    let enumerated: Vec<usize> = arr.iter().enumerate().map(|(i, _)| i).collect();
    assert_eq!(enumerated, vec![0, 1, 2]);
    let mut sum = 0.0;
    for v in arr.iter() {
        sum += js_as_f64(v);
    }
    assert_eq!(sum, 6.0);
    assert_eq!(obj.iter().count(), 0);

    // keys / values (both .cloned() and .iter() chains).
    let mut keys: Vec<String> = obj.keys().cloned().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, vec!["id".to_string(), "theme".to_string()]);
    assert_eq!(obj.keys().len(), 2);
    assert_eq!(obj.keys().iter().count(), 2);
    assert_eq!(Value::Null.keys().count(), 0);
    assert_eq!(obj.values().count(), 2);
    assert_eq!(obj.values().iter().count(), 2);
    let vals: Vec<Value> = obj.values().cloned().collect();
    assert_eq!(vals.len(), 2);

    // contains / has with references to String, &str, and Value.
    let tags = json!(["radar", "mrms"]);
    let id = "radar".to_string();
    assert!(tags.contains(&id));
    assert!(tags.has(&id));
    assert!(tags.has("mrms"));
    assert!(!tags.contains(&"hail".to_string()));
    assert!(json!({"radar": true}).has("radar"));
    assert!(json!("hello world").contains("lo w"));
    assert_eq!(arr.get_state(), arr);

    // Numeric helpers.
    assert_eq!(json!(-4.5).abs(), 4.5);
    assert_eq!(json!(4.5).round(), 5.0);
    assert_eq!(json!(4.5).floor(), 4.0);
    assert_eq!(json!(4.2).ceil(), 5.0);
    assert_eq!(json!(9.0).sqrt(), 3.0);
    assert_eq!(json!(3.0).hypot(4.0_f64), 5.0);
    assert_eq!(json!(10.0).min(4.0_f64), 4.0);
    assert_eq!(json!(2.0).min(json!(5.0)), 2.0);
    assert_eq!(json!(2.0).max(5.0_f64), 5.0);
    assert_eq!(json!(std::f64::consts::E).ln().round(), 1.0);

    // String helpers.
    assert_eq!(json!("  Hello \n").trim(), "Hello");
    assert_eq!(json!("  Hello ").trim_start(), "Hello ");
    assert_eq!(json!("  Hello ").trim_end(), "  Hello");
    assert_eq!(json!("AbC").to_lowercase(), "abc");
    assert_eq!(json!("AbC").to_uppercase(), "ABC");
    assert!(json!("station:123").starts_with("station:"));
    assert!(json!("hello.rs").ends_with(".rs"));
    assert_eq!(json!(["a", "b", "c"]).join(", "), "a, b, c");
    let parts: Vec<String> = json!("a/b/c").split("/").map(|s| s.to_string()).collect();
    assert_eq!(
        parts,
        vec!["a".to_string(), "b".to_string(), "c".to_string()]
    );
    assert_eq!(json!("a b b").replacen(" ", "_", 1), "a_b b");
    assert_eq!(json!(-3.0).signum(), -1.0);
    assert_eq!(
        json!("abc").chars().nth(1).map(|c| c.to_string()),
        Some("b".to_string())
    );
    assert_eq!(obj.close(), Value::Null);
    assert!(obj.delete("theme"));
    assert!(!obj.delete("missing"));
    assert_eq!(Value::Null.unwrap_or(2.5), 2.5);
    assert_eq!(json!(4.0).unwrap_or(2.5), 4.0);

    // Store snapshot updates on immutable bindings, temporaries, and Fn callbacks.
    let immutable_state = json!({"playing": true, "count": 1});
    let next_state = immutable_state.patch(json!({"playing": false}));
    assert_eq!(next_state["playing"], json!(false));
    assert_eq!(next_state["count"], json!(1));
    immutable_state.set(json!({"count": 2}));
    immutable_state.set_state(json!({"count": 3}));

    let state_with_doc = json!({"doc": {"title": "Old", "scenes": []}, "playing": false});
    let updated = state_with_doc.update_doc(json!({"title": "New"}));
    assert_eq!(updated["doc"]["title"], json!("New"));
    assert_eq!(updated["playing"], json!(false));

    let cb_state = immutable_state.clone();
    let cb: Callback<(), Value> = Callback::new(move |_: ()| cb_state.update_doc(json!({"x": 1})));
    assert_eq!(cb.call(())["x"], json!(1));

    // Set/add/remove/push/reverse/sort/insert entries.
    let list = json!(["a"]);
    let added = list.add("b".to_string()).add("a".to_string());
    assert_eq!(added, json!(["a", "b"]));
    assert_eq!(added.remove(0), json!("a"));
    assert_eq!(obj.remove("theme"), json!("dark"));

    let mut mutable_arr = json!([3, 1, 2]);
    mutable_arr.push(4);
    assert_eq!(mutable_arr.len(), 4);
    mutable_arr.sort();
    assert_eq!(mutable_arr, json!([1, 2, 3, 4]));
    mutable_arr.reverse();
    assert_eq!(mutable_arr, json!([4, 3, 2, 1]));
    mutable_arr.insert(0, "unused".to_string());

    let entries: Vec<(String, Value)> = obj.entries().into_iter().collect();
    assert_eq!(entries.len(), 2);
}

#[test]
fn ref_handle_new_callback_eq_and_change_event() {
    let r = RefHandle::new(10.0_f64);
    assert_eq!(r.get(), 10.0);
    r.set(42.0);
    assert_eq!(r.get(), 42.0);

    let cb1 = Callback::new(|_: ()| {});
    let cb2 = cb1.clone();
    let cb3 = Callback::new(|_: ()| {});
    assert_eq!(cb1, cb2);
    assert_ne!(cb1, cb3);

    let ev = ChangeEvent::from_value("hello.wav".to_string());
    assert_eq!(ev.target.value, "hello.wav");
    assert!(ev.target.files.is_none());
}

#[test]
fn js_regexp_patterns_and_methods() {
    let ws = JsRegExp::new(r"\s+", "g");
    assert!(ws.global);
    assert!(!ws.ignore_case);
    assert!(!ws.multiline);
    assert!(!ws.dot_all);
    assert_eq!(ws.source, r"\s+");
    assert_eq!(ws.flags, "g");
    assert!(ws.test("hello   world"));
    assert!(!ws.test("helloworld"));
    assert_eq!(
        ws.match_str("a  b\tc\nd"),
        Some(vec!["  ".into(), "\t".into(), "\n".into()])
    );
    assert_eq!(ws.replace_str("a   b\t\tc", " "), "a b c");
    assert_eq!(ws.split_str("a  b\tc"), vec!["a", "b", "c"]);
    assert_eq!(ws.split_str("  a  b  "), vec!["", "a", "b", ""]);
    assert_eq!(ws.search_str("abc  def"), 3.0);
    assert_eq!(ws.search_str("abcdef"), -1.0);

    let phone = JsRegExp::new(r"^\d{10}$", "");
    assert!(phone.test("1234567890"));
    assert!(!phone.test("123456789"));
    assert!(!phone.test("12345678901"));
    assert!(!phone.test("12345abcde"));
    assert!(!phone.test("1234567890\n"));

    let hex = JsRegExp::new(r"^#[0-9a-f]{6}$", "i");
    assert!(hex.ignore_case);
    assert!(hex.test("#a1B2c3"));
    assert!(hex.test("#00FF99"));
    assert!(!hex.test("#12345"));
    assert!(!hex.test("#zzzzzz"));
    assert!(!hex.test("a1b2c3"));

    // Capture groups & replacement expansion
    let pair = JsRegExp::new(r"(\w+)=(\d+)", "");
    assert_eq!(
        pair.exec("foo=42 bar=99"),
        Some(vec!["foo=42".into(), "foo".into(), "42".into()])
    );
    assert_eq!(
        pair.replace_str("foo=42 bar=99", "$2:$1 [$&] $$"),
        "42:foo [foo=42] $ bar=99"
    );
    assert_eq!(
        pair.replace_all_str("foo=42 bar=99", "$1:$2"),
        "foo:42 bar:99"
    );

    // Lazy vs greedy quantifiers
    let lazy = JsRegExp::new(r"<.*?>", "");
    let greedy = JsRegExp::new(r"<.*>", "");
    assert_eq!(lazy.exec("<b>hi</b>"), Some(vec!["<b>".into()]));
    assert_eq!(greedy.exec("<b>hi</b>"), Some(vec!["<b>hi</b>".into()]));

    // Non-capturing group & alternation
    let alt = JsRegExp::new(r"(?:cat|dog)s?\b", "g");
    assert_eq!(
        alt.match_str("cat dogs catalog"),
        Some(vec!["cat".into(), "dogs".into()])
    );

    // Multiline and dotAll flags
    let ml = JsRegExp::new(r"^bar$", "m");
    assert!(ml.multiline);
    assert!(ml.test("foo\nbar\nbaz"));
    let no_dot_all = JsRegExp::new(r"a.b", "");
    let with_dot_all = JsRegExp::new(r"a.b", "s");
    assert!(!no_dot_all.test("a\nb"));
    assert!(with_dot_all.dot_all);
    assert!(with_dot_all.test("a\nb"));

    // Negated class, Unicode safety, malformed braces, and empty-pattern split
    let non_digit = JsRegExp::new(r"[^0-9]+", "");
    assert_eq!(non_digit.exec("123abc456"), Some(vec!["abc".into()]));
    assert_eq!(
        JsRegExp::new(r"\s+", "g").split_str("café  naïve"),
        vec!["café", "naïve"]
    );
    assert!(JsRegExp::new(r"a{abc}b", "").test("a{abc}b"));
    assert_eq!(JsRegExp::new("", "g").split_str("abc"), vec!["a", "b", "c"]);
    assert_eq!(
        JsRegExp::new("", "g").match_str("ab"),
        Some(vec!["".into(), "".into(), "".into()])
    );
}

#[test]
fn text_encoder_and_decoder_encodings() {
    let enc = TextEncoder::new();
    assert_eq!(enc.encoding, "utf-8");
    let encoded = enc.encode("hello 🌍");
    let dec = TextDecoder::default_utf8();
    assert_eq!(dec.encoding, "utf-8");
    assert_eq!(dec.decode(encoded.clone()), "hello 🌍");
    assert_eq!(dec.decode(&encoded), "hello 🌍");

    let raw = b"rusty".to_vec();
    let ab = ArrayBuffer::from_bytes(raw.clone());
    assert_eq!(dec.decode(ab.clone()), "rusty");
    assert_eq!(dec.decode(&ab), "rusty");
    assert_eq!(dec.decode(raw.clone()), "rusty");
    assert_eq!(dec.decode(raw.as_slice()), "rusty");

    let f64_bytes = vec![65.0_f64, 66.0, 67.0];
    assert_eq!(dec.decode(f64_bytes.clone()), "ABC");
    assert_eq!(dec.decode(f64_bytes.as_slice()), "ABC");

    let json_arr = serde_json::json!([72, 105]);
    assert_eq!(dec.decode(json_arr.clone()), "Hi");
    assert_eq!(dec.decode(&json_arr), "Hi");

    let f32_arr = Float32Array::from_vec(vec![0.0]);
    assert_eq!(dec.decode(f32_arr.clone()).len(), 4);
    assert_eq!(dec.decode(&f32_arr).len(), 4);

    let latin1 = TextDecoder::new("ISO-8859-1");
    assert_eq!(latin1.decode(vec![0x41u8, 0xe9]), "Aé");

    let utf16 = TextDecoder::new("utf-16le");
    assert_eq!(utf16.decode(vec![b'H', 0, b'i', 0]), "Hi");
}

#[test]
fn url_search_params_and_js_url_parsing() {
    let mut sp = URLSearchParams::new("?a=1&b=hello+world&a=2&c=%C3%A9");
    assert_eq!(sp.size(), 4.0);
    assert!(sp.has("a"));
    assert_eq!(sp.get("a"), Some("1".into()));
    assert_eq!(sp.get_all("a"), vec!["1", "2"]);
    assert_eq!(sp.get("b"), Some("hello world".into()));
    assert_eq!(sp.get("c"), Some("é".into()));
    assert_eq!(sp.keys(), vec!["a", "b", "a", "c"]);
    assert_eq!(sp.values(), vec!["1", "hello world", "2", "é"]);
    assert_eq!(sp.entries().len(), 4);

    sp.set("a", "9");
    assert_eq!(sp.get_all("a"), vec!["9"]);
    sp.append("d", "last");
    sp.delete("b");
    sp.sort();
    assert_eq!(sp.to_string(), "a=9&c=%C3%A9&d=last");

    let mut map = HashMap::new();
    map.insert("k".into(), "v 1".into());
    assert_eq!(URLSearchParams::from_map(&map).to_string(), "k=v+1");
    assert_eq!(URLSearchParams::empty().size(), 0.0);

    let parsed = JsUrl::parse("https://Example.COM:8443/path/to/file?x=1&x=2#frag");
    assert_eq!(parsed.protocol, "https:");
    assert_eq!(parsed.hostname, "example.com");
    assert_eq!(parsed.port, "8443");
    assert_eq!(parsed.host, "example.com:8443");
    assert_eq!(parsed.origin, "https://example.com:8443");
    assert_eq!(parsed.pathname, "/path/to/file");
    assert_eq!(parsed.search, "?x=1&x=2");
    assert_eq!(parsed.hash, "#frag");
    assert_eq!(parsed.search_params.get_all("x"), vec!["1", "2"]);
    assert_eq!(
        parsed.href,
        "https://example.com:8443/path/to/file?x=1&x=2#frag"
    );

    let default_port = JsUrl::parse("https://example.com:443/a");
    assert_eq!(default_port.port, "");
    assert_eq!(default_port.host, "example.com");

    let ipv6 = JsUrl::parse("http://[::1]:3000/api");
    assert_eq!(ipv6.hostname, "[::1]");
    assert_eq!(ipv6.port, "3000");

    assert_eq!(
        JsUrl::parse_with_base("/next?k=v", "https://example.com/a/b").href,
        "https://example.com/next?k=v"
    );
    assert_eq!(
        JsUrl::parse_with_base("sibling.js", "https://example.com/a/b").href,
        "https://example.com/a/sibling.js"
    );
    assert_eq!(
        JsUrl::parse_with_base("?q=1", "https://example.com/a").href,
        "https://example.com/a?q=1"
    );
}

#[test]
fn path2d_and_expanded_canvas_context() {
    let p = Path2D::new();
    assert!(p.is_empty());
    let shared = p.clone();
    p.move_to(0.0, 0.0);
    p.line_to(10.0, 10.0);
    p.bezier_curve_to(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    p.quadratic_curve_to(1.0, 2.0, 3.0, 4.0);
    p.arc(5.0, 5.0, 3.0, 0.0, std::f64::consts::PI);
    p.arc_ccw(5.0, 5.0, 3.0, 0.0, std::f64::consts::PI, true);
    p.arc_to(1.0, 2.0, 3.0, 4.0, 5.0);
    p.ellipse(5.0, 5.0, 3.0, 2.0, 0.0, 0.0, std::f64::consts::TAU);
    p.rect(0.0, 0.0, 20.0, 10.0);
    p.round_rect(0.0, 0.0, 20.0, 10.0, 4.0);
    p.round_rect(0.0, 0.0, 20.0, 10.0, vec![2.0, 4.0]);
    p.close_path();
    assert_eq!(shared.len(), 12);

    let copy = Path2D::from_path(&p);
    copy.line_to(99.0, 99.0);
    assert_eq!(p.len(), 12);
    assert_eq!(copy.len(), 13);

    let svg = Path2D::from_svg("M0 0 L10 10");
    assert_eq!(svg.len(), 1);
    p.add_path(&svg);
    assert_eq!(p.len(), 13);
    p.add_path(&p); // must not deadlock
    assert_eq!(p.len(), 26);

    let ctx = CanvasRenderingContext2D::default();
    ctx.save();
    ctx.translate(1.0, 2.0);
    ctx.rotate(0.5);
    ctx.scale(2.0, 2.0);
    ctx.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    ctx.reset_transform();
    ctx.clip();
    ctx.clear_rect(0.0, 0.0, 10.0, 10.0);
    ctx.stroke_rect(0.0, 0.0, 10.0, 10.0);
    ctx.bezier_curve_to(0.0, 0.0, 1.0, 1.0, 2.0, 2.0);
    ctx.quadratic_curve_to(0.0, 0.0, 2.0, 2.0);
    ctx.rect(0.0, 0.0, 5.0, 5.0);
    ctx.round_rect(0.0, 0.0, 5.0, 5.0, 2.0);
    ctx.ellipse(0.0, 0.0, 2.0, 1.0, 0.0, 0.0, std::f64::consts::TAU);
    ctx.fill_path(&p);
    ctx.stroke_path(&p);
    let metrics = ctx.measure_text("hello");
    assert!(metrics.width > 0.0);
    let grad = ctx.create_linear_gradient(0.0, 0.0, 10.0, 10.0);
    grad.add_color_stop(0.0, "#000");
    let rgrad = ctx.create_radial_gradient(0.0, 0.0, 1.0, 0.0, 0.0, 10.0);
    rgrad.add_color_stop(1.0, "#fff");
    let img = ctx.get_image_data(0.0, 0.0, 4.0, 3.0);
    assert_eq!(img.data.len(), 48);
    ctx.put_image_data(&img, 0.0, 0.0);
    ctx.draw_image(HTMLImageElement::with_size(4.0, 3.0), 0.0, 0.0);
    ctx.restore();
}

#[test]
fn abort_controller_and_signal_live_state_and_listeners() {
    let controller = AbortController::new();
    let cloned_signal = controller.signal.clone();
    assert!(!cloned_signal.aborted());
    assert!(cloned_signal.reason().is_none());
    assert!(cloned_signal.throw_if_aborted().is_ok());

    let fired = Arc::new(AtomicUsize::new(0));
    let saw_aborted = Arc::new(AtomicBool::new(false));
    let fired_cb = Arc::clone(&fired);
    let saw_cb = Arc::clone(&saw_aborted);
    let sig_cb = cloned_signal.clone();
    cloned_signal.add_event_listener("abort", move || {
        fired_cb.fetch_add(1, Ordering::SeqCst);
        saw_cb.store(sig_cb.aborted(), Ordering::SeqCst);
    });

    controller.abort_with_reason("cancelled");
    assert!(cloned_signal.aborted());
    assert_eq!(cloned_signal.reason().as_deref(), Some("cancelled"));
    assert!(cloned_signal.throw_if_aborted().is_err());
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    assert!(saw_aborted.load(Ordering::SeqCst));

    // Subsequent aborts are no-ops
    controller.abort_with_reason("second");
    assert_eq!(cloned_signal.reason().as_deref(), Some("cancelled"));
    assert_eq!(fired.load(Ordering::SeqCst), 1);

    let pre = AbortSignal::abort_signal();
    assert!(pre.aborted());
    assert_eq!(pre.reason().as_deref(), Some("AbortError"));

    let timeout_sig = AbortSignal::timeout(10.0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !timeout_sig.aborted() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(timeout_sig.aborted());
    assert_eq!(timeout_sig.reason().as_deref(), Some("TimeoutError"));
}

#[test]
fn intl_date_time_format_and_number_format() {
    // 2026-04-15T14:05:09.000Z is a Wednesday.
    let d = JsDate::from_str_input("2026-04-15T14:05:09.000Z");

    let full = IntlDateTimeFormat::new("en-US", serde_json::json!({ "dateStyle": "full" }));
    assert_eq!(full.format(&d), "Wednesday, April 15, 2026");

    let med_time = IntlDateTimeFormat::new(
        "en-US",
        serde_json::json!({ "dateStyle": "medium", "timeStyle": "short", "timeZone": "UTC" }),
    );
    assert_eq!(med_time.format(d.clone()), "Apr 15, 2026, 2:05 PM");

    let time_24 = IntlDateTimeFormat::new(
        "en-US",
        serde_json::json!({ "timeStyle": "medium", "hour12": false }),
    );
    assert_eq!(time_24.format(d.epoch_ms), "14:05:09");

    let json_val = serde_json::json!("2026-04-15T14:05:09.000Z");
    let short_dt = IntlDateTimeFormat::new("en-US", serde_json::json!({ "dateStyle": "short" }));
    assert_eq!(short_dt.format(json_val), "4/15/26");

    let parts = full.format_to_parts(&d);
    assert!(
        parts
            .iter()
            .any(|p| p["type"] == "weekday" && p["value"] == "Wednesday")
    );
    let resolved = med_time.resolved_options();
    assert_eq!(resolved["timeZone"], "UTC");
    assert_eq!(resolved["calendar"], "gregory");

    let intl = js_intl();
    let num = intl.number_format("en-US", serde_json::json!({}));
    assert_eq!(num.format(1234567.89), "1,234,567.89");
    let usd = intl.number_format(
        "en-US",
        serde_json::json!({ "style": "currency", "currency": "USD" }),
    );
    assert_eq!(usd.format(-1234.5), "-$1,234.50");
    let pct = intl.number_format(
        "en-US",
        serde_json::json!({ "style": "percent", "minimumFractionDigits": 1 }),
    );
    assert_eq!(pct.format(0.256), "25.6%");
    assert_eq!(num.format(f64::NAN), "NaN");
}

#[test]
fn worker_image_document_import_meta_event_target_window_and_delete() {
    let worker = JsWorker::new("worker.js");
    assert_eq!(worker.script_url, "worker.js");
    assert!(!worker.terminated.load(Ordering::Acquire));
    worker.post_message(serde_json::json!({ "ping": true }));
    worker.terminate();
    assert!(worker.terminated.load(Ordering::Acquire));

    let img = HTMLImageElement::with_size(640.0, 480.0);
    assert_eq!(img.natural_width, 640.0);
    assert_eq!(img.natural_height, 480.0);
    let _p = img.decode();

    let doc = js_document();
    assert_eq!(doc.body.tag_name, "BODY");
    assert_eq!(doc.head.tag_name, "HEAD");
    assert_eq!(doc.document_element.tag_name, "HTML");
    assert_eq!(doc.visibility_state, "visible");
    assert!(!doc.hidden);
    assert!(doc.fullscreen_element.is_none());
    assert_eq!(doc.fonts.status, "loaded");
    assert!(doc.fonts.check("12px sans-serif"));
    doc.fonts.add(FontFace::new("Inter", "url(inter.woff2)"));
    assert!(doc.has_focus());

    let mut el = doc.create_element("div");
    assert_eq!(el.tag_name, "DIV");
    el.set_attribute("data-role", "panel");
    assert_eq!(el.get_attribute("data-role").as_deref(), Some("panel"));
    el.remove_attribute("data-role");
    assert!(el.get_attribute("data-role").is_none());

    let style = CSSStyleDeclaration::default();
    style.set_property("color", "red");
    assert_eq!(style.get_property_value("color"), "red");
    assert_eq!(style.remove_property("color"), "red");
    el.style = style;

    let mut child = doc.create_element("span");
    child.id = "c1".into();
    el.append_child(child.clone());
    assert_eq!(el.children.len(), 1);
    assert!(el.clone_node(false).children.is_empty());
    assert_eq!(el.clone_node(true).children.len(), 1);
    assert!(el.remove_child(&child).is_some());
    assert!(el.children.is_empty());

    let rect: DOMRect = el.get_bounding_client_rect();
    assert_eq!(rect.width, 0.0);
    assert!(el.get_context("2d".into()).is_some());
    assert!(el.get_context("webgl".into()).is_none());
    let _canvas = doc.create_element_canvas();

    let meta = js_import_meta();
    assert_eq!(meta.env.get("MODE").map(String::as_str), Some("production"));
    assert_eq!(meta.env.get("PROD").map(String::as_str), Some("true"));
    assert_eq!(meta.env.get("DEV").map(String::as_str), Some("false"));
    assert_eq!(meta.env.get("BASE_URL").map(String::as_str), Some("/"));

    let target = JsEventTarget::new();
    let count = Arc::new(AtomicUsize::new(0));
    let count_cb = Arc::clone(&count);
    target.add_event_listener("custom", move || {
        count_cb.fetch_add(1, Ordering::SeqCst);
    });
    assert!(target.dispatch_event("custom"));
    assert_eq!(count.load(Ordering::SeqCst), 1);

    let win = js_window();
    assert_eq!(win.inner_width, 1100.0);
    assert_eq!(win.inner_height, 760.0);
    assert_eq!(win.document.visibility_state, "visible");
    assert!(win.performance_now() >= 0.0);

    let mut obj = serde_json::json!({ "a": 1, "b": 2 });
    assert!(js_delete_json_key(&mut obj, "a"));
    assert!(!js_delete_json_key(&mut obj, "a"));
    assert_eq!(obj, serde_json::json!({ "b": 2 }));
}

#[test]
fn performance_location_uri_base64_microtask_and_promise_helpers() {
    let perf = js_performance();
    assert!(perf.now() >= 0.0);
    perf.mark("start");
    assert!(perf.get_entries_by_type("mark").is_empty());

    let loc = js_location();
    assert_eq!(loc.pathname, "/");
    assert_eq!(loc.origin, "http://localhost");

    let encoded = js_encode_uri_component("hello world/a?b=1&c=2");
    assert_eq!(encoded, "hello%20world%2Fa%3Fb%3D1%26c%3D2");
    assert_eq!(js_decode_uri_component(&encoded), "hello world/a?b=1&c=2");
    assert_eq!(
        js_encode_uri("https://example.com/a b?q=1"),
        "https://example.com/a%20b?q=1"
    );

    let b64 = js_btoa("rusty!");
    assert_eq!(b64, "cnVzdHkh");
    assert_eq!(js_atob(&b64), "rusty!");

    let ran = Arc::new(AtomicUsize::new(0));
    let ran_clone = ran.clone();
    js_queue_microtask(move || {
        ran_clone.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    let style = js_get_computed_style(&HTMLElement::new("div"));
    assert!(style.get_property_value("display").is_empty());

    let rt = tokio::runtime::Runtime::new().unwrap();
    let all = rt.block_on(js_promise_all(vec![1.0_f64, 2.0_f64]));
    assert_eq!(all, vec![1.0_f64, 2.0_f64]);
    let settled = rt.block_on(js_promise_all_settled(vec!["ok".to_string()]));
    assert_eq!(settled[0]["status"], "fulfilled");
    assert_eq!(settled[0]["value"], "ok");
    let raced = rt.block_on(js_promise_race(vec![42.0_f64, 99.0_f64]));
    assert_eq!(raced, 42.0_f64);
}

#[test]
fn zustand_store_merge_replace_select_subscribe_and_serde() {
    let selector = |s: serde_json::Value| s["count"].as_i64().unwrap_or(0);
    assert_eq!(use_shallow(selector)(serde_json::json!({ "count": 7 })), 7);

    let store0 = zustand_create_0(|| serde_json::json!({ "count": 1, "label": "a" }));
    assert_eq!(
        store0.get_state(),
        serde_json::json!({ "count": 1, "label": "a" })
    );
    store0.set_state(serde_json::json!({ "count": 2, "extra": true }));
    assert_eq!(
        store0.get_state(),
        serde_json::json!({ "count": 2, "label": "a", "extra": true })
    );
    assert_eq!(store0.select(|s| s["count"].as_i64()), Some(2));

    let mut unsub = store0.subscribe(|_| {});
    unsub();

    // Non-object replaces object state.
    store0.set_state(serde_json::json!(42));
    assert_eq!(store0.get_state(), serde_json::json!(42));

    let serialized = serde_json::to_string(&store0).expect("serialize ZustandStore");
    let roundtrip: ZustandStore =
        serde_json::from_str(&serialized).expect("deserialize ZustandStore");
    assert_eq!(roundtrip.get_state(), serde_json::json!(42));

    // Object replaces non-object state.
    roundtrip.set_state(serde_json::json!({ "ok": true }));
    assert_eq!(roundtrip.get_state(), serde_json::json!({ "ok": true }));

    let store1 = zustand_create_1(|set: ZustandSet| {
        set.call(serde_json::json!({ "from_init": true }));
        serde_json::json!({ "count": 10 })
    });
    assert_eq!(
        store1.get_state(),
        serde_json::json!({ "from_init": true, "count": 10 })
    );

    let store2 = zustand_create_2(|set: ZustandSet, get: ZustandGet| {
        set.call(serde_json::json!({ "step": 1 }));
        assert_eq!(get.call(), serde_json::json!({ "step": 1 }));
        serde_json::json!({ "done": true })
    });
    assert_eq!(
        store2.get_state(),
        serde_json::json!({ "step": 1, "done": true })
    );

    let fallback = create(|| serde_json::json!({ "ignored": true }));
    assert_eq!(fallback.get_state(), serde_json::Value::Null);
}

#[test]
fn tsl_nodes_conversions_methods_and_free_functions() {
    let n = TslNode::from_f64(1.5);
    assert_eq!(n.value, serde_json::json!(1.5));
    assert_eq!(TslNode::from_f64(f64::NAN).value, serde_json::Value::Null);
    assert_eq!(TslNode::from(true).value, serde_json::json!(true));
    assert_eq!(TslNode::from("uv").value, serde_json::json!("uv"));
    assert_eq!(
        TslNode::from(String::from("pos")).value,
        serde_json::json!("pos")
    );
    assert_eq!(
        TslNode::from(Vector2::new(1.0, 2.0)).value,
        serde_json::json!([1.0, 2.0])
    );
    assert_eq!(
        TslNode::from(Vector3::new(1.0, 2.0, 3.0)).value,
        serde_json::json!([1.0, 2.0, 3.0])
    );
    assert_eq!(
        TslNode::from(Vector4::new(1.0, 2.0, 3.0, 4.0)).value,
        serde_json::json!([1.0, 2.0, 3.0, 4.0])
    );
    assert_eq!(
        TslNode::from(ThreeColor {
            r: 0.25,
            g: 0.5,
            b: 0.75
        })
        .value,
        serde_json::json!([0.25, 0.5, 0.75])
    );

    let chained: ShaderNodeObject = n
        .add(1.0)
        .sub(0.5)
        .mul(2.0)
        .div(1.0)
        .mod_(3.0)
        .pow(2.0)
        .min(5.0)
        .max(0.0)
        .clamp(0.0, 1.0)
        .mix(0.5, 0.25)
        .step(0.1)
        .smoothstep(0.0, 1.0)
        .abs()
        .floor()
        .ceil()
        .fract()
        .round()
        .sin()
        .cos()
        .tan()
        .sqrt()
        .exp()
        .log()
        .negate()
        .one_minus()
        .saturate()
        .dot(n.clone())
        .length()
        .normalize()
        .equal(1.0)
        .not_equal(0.0)
        .less_than(2.0)
        .greater_than(0.0)
        .less_than_equal(2.0)
        .greater_than_equal(0.0)
        .and(true)
        .or(false)
        .not()
        .assign(0.0)
        .add_assign(1.0)
        .sub_assign(1.0)
        .mul_assign(2.0)
        .div_assign(2.0)
        .to_var()
        .to_const()
        .to_float()
        .to_int()
        .to_vec2()
        .to_vec3()
        .to_vec4()
        .sample(vec2(0.0, 0.0))
        .level(0.0)
        .bias(0.0)
        .grad(0.0, 0.0)
        .size()
        .context("ctx")
        .bypass(n.clone())
        .element(0);
    assert_eq!(chained.value, serde_json::json!(1.5));

    let _u: UniformNode = uniform(1.0);
    let _t: TextureNode = texture(TslNode::default(), vec2(0.0, 0.0));
    let _t3: Texture3DNode = texture3_d(TslNode::default(), vec3(0.0, 0.0, 0.0));
    let nodes = [float(1.0), int(2), uint(3), tsl_bool(true)];
    let _ = (
        tsl_vec2(&nodes),
        tsl_vec2_1(1.0),
        tsl_vec2_2(1.0, 2.0),
        tsl_vec3(&nodes),
        tsl_vec3_1(1.0),
        tsl_vec3_2(1.0, 2.0),
        tsl_vec3_3(1.0, 2.0, 3.0),
        tsl_vec4(&nodes),
        tsl_vec4_1(1.0),
        tsl_vec4_2(1.0, 2.0),
        tsl_vec4_3(1.0, 2.0, 3.0),
        tsl_vec4_4(1.0, 2.0, 3.0, 4.0),
        vec4(1.0, 2.0, 3.0, 4.0),
        tsl_texture(&nodes),
        tsl_texture_1(0),
        tsl_texture_2(0, 1),
        tsl_texture_3(0, 1, 2),
        tsl_texture3d(&nodes),
        tsl_texture3d_1(0),
        tsl_texture3d_2(0, 1),
        tsl_texture3d_3(0, 1, 2),
        select(true, 1.0, 0.0),
        if_(true, || {}),
        fn_(|| 1.0),
        break_(),
        continue_(),
        loop_(10, || {}),
        exp(1.0),
        log(1.0),
        floor(1.0),
        ceil(1.0),
        abs(-1.0),
        sqrt(4.0),
        sin(0.0),
        cos(0.0),
        pow(2.0, 3.0),
        min(1.0, 2.0),
        max(1.0, 2.0),
        clamp(0.5, 0.0, 1.0),
        mix(0.0, 1.0, 0.5),
        step(0.5, 0.6),
        smoothstep(0.0, 1.0, 0.5),
        attribute("position", "vec3"),
        working_to_color_space(n.clone(), "srgb"),
        color_space_to_working(n.clone(), "srgb"),
        node_object(n),
        tsl_position_local(),
    );
}

#[test]
fn match_media_global_listeners_three_lazy_and_require_shims() {
    let win = js_window();
    let mql_win: MediaQueryList = win.match_media("(prefers-color-scheme: dark)");
    assert!(!mql_win.matches);
    assert_eq!(mql_win.media, "(prefers-color-scheme: dark)");
    mql_win.add_event_listener("change", || {});
    mql_win.remove_event_listener("change", || {});
    mql_win.add_listener(|| {});
    mql_win.remove_listener(|| {});

    let mql = match_media("(min-width: 768px)");
    assert!(!mql.matches);
    assert_eq!(mql.media, "(min-width: 768px)");

    add_event_listener("resize", || {});
    remove_event_listener("resize", || {});

    let _three: ThreeNamespace = js_three();
    assert_eq!(js_lazy(|| ()), serde_json::Value::Null);
    assert_eq!(js_require("fs"), serde_json::Value::Null);
}

#[test]
fn generic_callback_supports_return_values_and_preserves_default_unit() {
    let unit_cb: Callback<i32> = Callback::new(|_| {});
    unit_cb.call(5);

    let ret_cb: Callback<f64, f64> = Callback::new(|x| x * 2.5);
    assert_eq!(ret_cb.call(4.0), 10.0);
    assert_eq!(ret_cb, ret_cb.clone());
    assert_eq!(format!("{ret_cb:?}"), "Callback(..)");

    let store = rusty_runtime::hooks::HookStore::new(CssStylesheet::default());
    let mut cx = store.begin_render();
    let hook_cb: Callback<i32, String> = cx.use_callback(|n| format!("n={n}"));
    assert_eq!(hook_cb.call(7), "n=7");
    let memo_cb: Callback<i32, i32> = cx.use_callback_deps(1i32, |n| n + 10);
    assert_eq!(memo_cb.call(3), 13);
}

#[test]
fn response_fetch_enhancements_and_error_info() {
    let resp: Response = FetchResponse::new("hello bytes");
    assert_eq!(resp.status, 200);
    assert!(resp.ok);
    assert!(resp.url.is_empty());
    assert!(resp.headers.is_empty());
    assert_eq!(resp.text(), "hello bytes");
    assert_eq!(resp.array_buffer(), b"hello bytes".to_vec());

    let default_resp = FetchResponse::default();
    assert_eq!(default_resp.status, 0);
    assert!(!default_resp.ok);
    assert!(default_resp.body.is_empty());

    let root_resp: rusty_runtime::Response = resp;
    assert_eq!(root_resp.text(), "hello bytes");

    let info = ErrorInfo {
        component_stack: Some("at App\n  at Root".to_string()),
    };
    let json = serde_json::to_string(&info).expect("serialize ErrorInfo");
    let parsed: ErrorInfo = serde_json::from_str(&json).expect("deserialize ErrorInfo");
    assert_eq!(parsed, info);
    assert_eq!(ErrorInfo::default().component_stack, None);
    let _root_info: rusty_runtime::ErrorInfo = parsed;
}

#[test]
fn dom_event_and_element_additions_work() {
    let ev = DomEvent {
        value: "typed".to_string(),
        checked: true,
        key: "Enter".to_string(),
        code: "Enter".to_string(),
        client_x: 10.0,
        client_y: 20.0,
        page_x: 30.0,
        page_y: 40.0,
        offset_x: 5.0,
        offset_y: 6.0,
        button: 0.0,
        buttons: 1.0,
        shift_key: true,
        ctrl_key: false,
        alt_key: false,
        meta_key: true,
        delta_x: 1.0,
        delta_y: -2.0,
        delta_z: 0.0,
        pointer_id: 7.0,
        pointer_type: "mouse".to_string(),
        ..DomEvent::default()
    };
    ev.prevent_default();
    ev.stop_propagation();
    ev.stop_immediate_propagation();
    assert_eq!(ev.value, "typed");
    assert!(ev.checked);
    assert_eq!(ev.pointer_type, "mouse");
    let _root_ev: rusty_runtime::DomEvent = ev;

    let mut parent = HTMLElement::new("div");
    let child = HTMLElement::new("input");
    let grandchild = HTMLElement::new("span");
    let unrelated = HTMLElement::new("input");
    assert!(!parent.is_connected);
    assert!(parent.dataset.is_object());
    child.select();
    child.focus();
    child.blur();
    child.click();
    child.remove();

    let mut child_mut = child.clone();
    child_mut.append_child(grandchild.clone());
    parent.append_child(child_mut);
    assert!(parent.contains(&parent));
    assert!(parent.contains(&child));
    assert!(parent.contains(&grandchild));
    assert!(!parent.contains(&unrelated));
    assert!(!parent.contains(&parent.clone_node(true)));

    let canvas = HTMLCanvasElement::default();
    canvas.style.set_property("width", "100%");
    assert_eq!(canvas.style.get_property_value("width"), "100%");
    assert!(canvas.dataset.is_object());
}

#[test]
fn three_data_utils_half_float_roundtrips() {
    let three = js_three();
    let du: ThreeDataUtils = three.data_utils;
    let _root_du: rusty_runtime::ThreeDataUtils = du.clone();

    assert_eq!(du.to_half_float(0.0), 0x0000 as f64);
    assert_eq!(du.to_half_float(-0.0), 0x8000 as f64);
    assert_eq!(du.to_half_float(1.0), 0x3c00 as f64);
    assert_eq!(du.to_half_float(-1.0), 0xbc00 as f64);
    assert_eq!(du.to_half_float(0.5), 0x3800 as f64);
    assert_eq!(du.to_half_float(65504.0), 0x7bff as f64);
    assert_eq!(du.to_half_float(f64::INFINITY), 0x7c00 as f64);
    assert_eq!(du.to_half_float(f64::NEG_INFINITY), 0xfc00 as f64);
    assert_eq!(du.to_half_float(100_000.0), 0x7c00 as f64);
    assert!(du.from_half_float(du.to_half_float(f64::NAN)).is_nan());

    for val in [0.0, 1.0, -1.0, 0.5, 2.25, 65504.0, 5.960464477539063e-8] {
        let h = du.to_half_float(val);
        let back = du.from_half_float(h);
        assert_eq!(back, val, "half-float roundtrip failed for {val} (h={h})");
    }
    assert!(du.from_half_float(0x8000 as f64).is_sign_negative());
    assert_eq!(du.from_half_float(0x7c00 as f64), f64::INFINITY);
    assert_eq!(du.from_half_float(0xfc00 as f64), f64::NEG_INFINITY);
    assert!(du.from_half_float(0x7e00 as f64).is_nan());
    // Subnormal rounding carry into smallest normal half (0x0400)
    assert_eq!(
        du.to_half_float(f32::from_bits(0x387f_ffff) as f64),
        0x0400 as f64
    );
}

#[test]
fn js_index_value_handles_strings_numbers_and_serializable_enums() {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "lowercase")]
    enum Field {
        Name,
        Count,
    }

    let obj = serde_json::json!({ "name": "studio", "count": 3, "1": "one" });
    assert_eq!(js_index_value(&obj, "name"), serde_json::json!("studio"));
    assert_eq!(
        js_index_value(&obj, String::from("name")),
        serde_json::json!("studio")
    );
    assert_eq!(js_index_value(&obj, Field::Name), serde_json::json!("studio"));
    assert_eq!(js_index_value(&obj, Field::Count), serde_json::json!(3));
    assert_eq!(js_index_value(&obj, 1usize), serde_json::json!("one"));
    assert_eq!(js_index_value(&obj, 1.0_f64), serde_json::json!("one"));
    assert_eq!(
        js_index_value(&obj, serde_json::json!("name")),
        serde_json::json!("studio")
    );
    assert_eq!(js_index_value(&obj, "missing"), serde_json::Value::Null);
    assert_eq!(js_index_value(&obj, true), serde_json::Value::Null);

    let arr = serde_json::json!(["a", "b", "c"]);
    assert_eq!(js_index_value(&arr, 0usize), serde_json::json!("a"));
    assert_eq!(js_index_value(&arr, 2.0_f64), serde_json::json!("c"));
    assert_eq!(js_index_value(&arr, 1.5_f64), serde_json::Value::Null);
    assert_eq!(js_index_value(&arr, -1.0_f64), serde_json::Value::Null);
    assert_eq!(js_index_value(&arr, f64::NAN), serde_json::Value::Null);
    assert_eq!(js_index_value(&arr, 9usize), serde_json::Value::Null);
    assert_eq!(
        rusty_runtime::js_index_value(&arr, 1usize),
        serde_json::json!("b")
    );
}

#[test]
fn wave5_runtime_helpers_traits_and_shims() {
    // Callback::default()
    let unit_cb: Callback<i32> = Callback::default();
    unit_cb.call(123);
    let num_cb: Callback<String, f64> = Callback::default();
    assert_eq!(num_cb.call("ignored".to_string()), 0.0);

    // JsError Serialize / Deserialize roundtrip
    let err = JsError {
        message: "boom".to_string(),
    };
    let err_json = serde_json::to_string(&err).expect("serialize JsError");
    let err_back: JsError = serde_json::from_str(&err_json).expect("deserialize JsError");
    assert_eq!(err_back, err);

    // ZustandSet::update, ZustandStore::set_state_fn, and Serialize for ZustandSet / ZustandGet
    let store = zustand_create_2(|set: ZustandSet, get: ZustandGet| {
        assert_eq!(
            serde_json::to_value(&set).expect("serialize ZustandSet"),
            serde_json::Value::Null
        );
        assert_eq!(
            serde_json::to_value(&get).expect("serialize ZustandGet"),
            serde_json::Value::Null
        );
        set.call(serde_json::json!({ "count": 1 }));
        set.update(|prev| {
            let n = prev["count"].as_i64().unwrap_or(0);
            serde_json::json!({ "count": n + 4 })
        });
        serde_json::json!({ "patch": set, "read": get })
    });
    assert_eq!(store.get_state()["count"], serde_json::json!(5));
    assert_eq!(store.get_state()["patch"], serde_json::Value::Null);
    assert_eq!(store.get_state()["read"], serde_json::Value::Null);
    store.set_state_fn(|prev| {
        let n = prev["count"].as_i64().unwrap_or(0);
        serde_json::json!({ "count": n * 2 })
    });
    assert_eq!(store.get_state()["count"], serde_json::json!(10));

    // serde_json::Value helpers
    let arr = serde_json::json!([10, 20]);
    assert_eq!(
        js_iter(&arr),
        &[serde_json::json!(10), serde_json::json!(20)]
    );
    assert!(js_iter(&serde_json::json!({ "a": 1 })).is_empty());

    let obj = serde_json::json!({ "x": 42 });
    assert_eq!(js_prop(&obj, "x"), serde_json::json!(42));
    assert_eq!(js_prop(&obj, "missing"), serde_json::Value::Null);
    assert_eq!(js_prop(&arr, "x"), serde_json::Value::Null);

    assert_eq!(js_as_f64(&serde_json::json!(3.5)), 3.5);
    assert_eq!(js_as_f64(&serde_json::json!(true)), 1.0);
    assert_eq!(js_as_f64(&serde_json::json!(false)), 0.0);
    assert_eq!(js_as_f64(&serde_json::json!("  42.25 ")), 42.25);
    assert_eq!(js_as_f64(&serde_json::json!("")), 0.0);
    assert_eq!(js_as_f64(&serde_json::json!("   ")), 0.0);
    assert!(js_as_f64(&serde_json::json!("nope")).is_nan());
    assert_eq!(js_as_f64(&serde_json::Value::Null), 0.0);

    assert!(js_is_finite(0.0));
    assert!(js_is_finite(-12.5));
    assert!(!js_is_finite(f64::NAN));
    assert!(!js_is_finite(f64::INFINITY));
    assert!(!js_is_finite(f64::NEG_INFINITY));

    // Web/JS type shims and crate-root re-exports
    let _p: Promise = rusty_runtime::Promise::default();
    let _w: Window = rusty_runtime::Window::default();
    assert_eq!(_w.inner_width, 1100.0);
    assert_eq!(_w.inner_height, 760.0);
    let _u: IUniform = serde_json::json!({ "value": 1.0 });
    let _root_u: rusty_runtime::IUniform = _u;

    let ws = WebSocket::new("wss://example.com/ws");
    assert_eq!(ws.url, "wss://example.com/ws");
    assert_eq!(ws.ready_state, 0.0);
    ws.send(serde_json::json!({ "hi": true }));
    ws.add_event_listener("open", || {});
    ws.remove_event_listener("open", || {});
    ws.close();
    let _root_ws: rusty_runtime::WebSocket = ws;

    let css: JsCss = js_css();
    assert_eq!(css.escape("foo.bar"), r"foo\.bar");
    assert_eq!(css.escape("1abc"), r"\31 abc");
    assert_eq!(css.escape("-2x"), r"-\32 x");
    assert_eq!(css.escape("-"), r"\-");
    assert_eq!(css.escape("a\0b"), "a\u{FFFD}b");
    assert!(css.supports("display", "grid"));
    let _root_css: rusty_runtime::JsCss = rusty_runtime::js_css();

    let wasm: JsWebAssembly = js_web_assembly();
    assert!(!wasm.validate(&[0x00, 0x61, 0x73, 0x6d]));
    let _root_wasm: rusty_runtime::JsWebAssembly = rusty_runtime::js_web_assembly();

    let _root_iter = rusty_runtime::js_iter(&arr);
    assert_eq!(rusty_runtime::js_prop(&obj, "x"), serde_json::json!(42));
    assert_eq!(rusty_runtime::js_as_f64(&serde_json::json!(7)), 7.0);
    assert!(rusty_runtime::js_is_finite(1.0));

    // AbortSignal::abort()
    let aborted = AbortSignal::abort();
    assert!(aborted.aborted());
    assert_eq!(aborted.reason().as_deref(), Some("AbortError"));

    // CSSStyleDeclaration explicit fields
    let mut style = CSSStyleDeclaration::default();
    style.width = "100px".into();
    style.height = "50px".into();
    style.left = "1px".into();
    style.top = "2px".into();
    style.right = "3px".into();
    style.bottom = "4px".into();
    style.display = "flex".into();
    style.opacity = "0.5".into();
    style.transform = "scale(1)".into();
    style.cursor = "pointer".into();
    assert_eq!(style.width, "100px");
    assert_eq!(style.height, "50px");
    assert_eq!(style.cursor, "pointer");
}

#[test]
fn wave6_runtime_helpers_promise_future_canvas_and_window_storage() {
    // js_as_string (prelude & crate root)
    assert_eq!(js_as_string(&serde_json::json!("hello")), "hello");
    assert_eq!(js_as_string(&serde_json::Value::Null), "");
    assert_eq!(js_as_string(&serde_json::json!(true)), "true");
    assert_eq!(js_as_string(&serde_json::json!(false)), "false");
    assert_eq!(js_as_string(&serde_json::json!(42)), "42");
    assert_eq!(js_as_string(&serde_json::json!(3.5)), "3.5");
    assert_eq!(
        rusty_runtime::js_as_string(&serde_json::json!([1, 2])),
        "[1,2]"
    );

    // js_val_len (prelude & crate root)
    assert_eq!(js_val_len(&serde_json::json!([10, 20, 30])), 3.0);
    assert_eq!(js_val_len(&serde_json::json!("héllo")), 5.0);
    assert_eq!(js_val_len(&serde_json::json!({ "a": 1, "b": 2 })), 2.0);
    assert_eq!(rusty_runtime::js_val_len(&serde_json::json!(123)), 0.0);
    assert_eq!(js_val_len(&serde_json::json!(true)), 0.0);
    assert_eq!(js_val_len(&serde_json::Value::Null), 0.0);

    // Future impl for JsPromiseStub
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let resolved = rt.block_on(JsPromiseStub);
    assert_eq!(resolved, serde_json::Value::Null);

    // CanvasRenderingContext2D defaults and new fields
    let mut ctx = CanvasRenderingContext2D::default();
    assert_eq!(ctx.text_baseline, "alphabetic");
    assert_eq!(ctx.text_align, "start");
    assert_eq!(ctx.miter_limit, 10.0);
    assert_eq!(ctx.global_composite_operation, "source-over");
    assert_eq!(ctx.shadow_offset_x, 0.0);
    assert_eq!(ctx.shadow_offset_y, 0.0);
    assert!(ctx.image_smoothing_enabled);
    ctx.text_baseline = "middle".to_string();
    ctx.miter_limit = 4.0;
    ctx.global_composite_operation = "multiply".to_string();
    ctx.shadow_offset_x = 2.0;
    ctx.shadow_offset_y = -3.0;
    ctx.image_smoothing_enabled = false;
    assert_eq!(ctx.text_baseline, "middle");
    assert_eq!(ctx.miter_limit, 4.0);
    assert_eq!(ctx.global_composite_operation, "multiply");
    assert_eq!(ctx.shadow_offset_x, 2.0);
    assert_eq!(ctx.shadow_offset_y, -3.0);
    assert!(!ctx.image_smoothing_enabled);

    // JsWindow.local_storage and JsWindow.session_storage are independent
    let win = js_window();
    win.local_storage.clear();
    win.session_storage.clear();
    assert_eq!(win.local_storage.length(), 0.0);
    assert_eq!(win.session_storage.length(), 0.0);

    win.local_storage.set_item("theme", "dark");
    assert_eq!(win.local_storage.get_item("theme").as_deref(), Some("dark"));
    assert_eq!(
        rusty_runtime::storage::get_item("theme").as_deref(),
        Some("dark")
    );
    assert_eq!(win.session_storage.get_item("theme"), None);

    win.session_storage.set_item("draft", "hello");
    assert_eq!(
        win.session_storage.get_item("draft").as_deref(),
        Some("hello")
    );
    assert_eq!(win.local_storage.get_item("draft"), None);
    assert_eq!(win.local_storage.length(), 1.0);
    assert_eq!(win.session_storage.length(), 1.0);

    win.local_storage.remove_item("theme");
    assert_eq!(win.local_storage.get_item("theme"), None);
    win.session_storage.clear();
    assert_eq!(win.session_storage.length(), 0.0);
}

#[test]
fn js_set_supports_floats_iteration_serde_and_unconstrained_default() {
    // Numeric sets no longer require f64: Eq + Hash.
    let mut s = JsSet::new(vec![1.5_f64, 2.5, 1.5]);
    assert_eq!(s.size(), 2.0);
    assert!(s.has(&1.5));
    assert!(!s.has(&9.0));
    assert!(!s.add(2.5));
    assert!(s.add(4.5));
    assert!(s.delete(&1.5));
    assert!(!s.delete(&1.5));
    assert_eq!(s.iter().count(), 2);

    // Owned and borrowed iteration, FromIterator, Extend.
    let doubled: Vec<f64> = (&s).into_iter().map(|v| v * 2.0).collect();
    assert_eq!(doubled, vec![5.0, 9.0]);
    let collected: JsSet<f64> = vec![7.0_f64, 7.0, 8.0].into_iter().collect();
    assert_eq!(collected.len(), 2);
    let mut extended = collected.clone();
    extended.extend(vec![8.0_f64, 10.0]);
    assert_eq!(extended.len(), 3);

    // Transparent JSON array serde.
    let json_val = serde_json::to_value(&extended).expect("JsSet serializes");
    assert!(json_val.is_array(), "expected JSON array, got {json_val}");
    let roundtrip: JsSet<f64> = serde_json::from_value(json_val).expect("JsSet deserializes");
    assert_eq!(roundtrip, extended);

    // Default/Clone/clear/size work even when T does not implement Default/PartialEq.
    #[derive(Clone)]
    struct NotDefaultOrEq;
    let mut bare: JsSet<NotDefaultOrEq> = JsSet::default();
    assert_eq!(bare.size(), 0.0);
    assert!(bare.is_empty());
    bare.clear();
    let _cloned = bare.clone();
    assert_eq!(bare.iter().count(), 0);
}

#[test]
fn runtime_helpers_implement_expected_derive_traits() {
    use serde_json::json;

    // RefHandle: Default, Debug, PartialEq (identity), Clone.
    let r: RefHandle<serde_json::Value> = RefHandle::default();
    assert_eq!(r.get(), json!(null));
    assert_eq!(r.clone(), r);
    let r2: RefHandle<serde_json::Value> = RefHandle::new(json!(null));
    assert_ne!(r, r2);
    assert!(format!("{r:?}").contains("RefHandle"));

    // AbortSignal: Serialize/Deserialize, Debug, PartialEq, Default, Clone.
    let sig = AbortSignal::default();
    assert_eq!(serde_json::to_value(&sig).unwrap(), json!(null));
    let sig2: AbortSignal = serde_json::from_value(json!(null)).unwrap();
    assert!(!sig2.aborted());
    assert_eq!(sig, sig);
    assert!(format!("{sig:?}").contains("AbortSignal"));

    // WebGL handles: Serialize/Deserialize roundtrip plus Copy/Default/Eq/Hash.
    let prog = WebGLProgram::default();
    let tex = WebGLTexture::default();
    let loc = WebGLUniformLocation(42);
    let p2: WebGLProgram = serde_json::from_value(serde_json::to_value(prog).unwrap()).unwrap();
    assert_eq!(prog, p2);
    let l2: WebGLUniformLocation =
        serde_json::from_value(serde_json::to_value(loc).unwrap()).unwrap();
    assert_eq!(loc, l2);
    assert_eq!(serde_json::to_value(tex).unwrap(), json!(0));

    // ZodSchema deserializes from null; TslNode aliases serialize.
    let schema: ZodSchema = serde_json::from_value(json!(null)).unwrap();
    assert_eq!(serde_json::to_value(&schema).unwrap(), json!(null));
    let t: UniformNode = TslNode::new(json!({"k": 1}));
    let t2: UniformNode = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
    assert_eq!(t, t2);

    // VNode defaults to Empty and JsError implements Default.
    assert!(matches!(VNode::default(), VNode::Empty));
    assert_eq!(JsError::default().message, "");
}

#[test]
fn js_slice_value_handles_arrays_strings_and_bounds() {
    use rusty_runtime::js_web::js_slice_value;
    use serde_json::json;

    let arr = json!([0, 1, 2, 3, 4]);
    assert_eq!(js_slice_value(&arr, 1.0, Some(3.0)), json!([1, 2]));
    assert_eq!(js_slice_value(&arr, -2.0, None), json!([3, 4]));
    assert_eq!(js_slice_value(&arr, 0.0, Some(-1.0)), json!([0, 1, 2, 3]));
    assert_eq!(js_slice_value(&arr, 10.0, Some(20.0)), json!([]));
    assert_eq!(js_slice_value(&arr, 3.0, Some(1.0)), json!([]));
    assert_eq!(js_slice_value(&json!(null), 0.0, None), json!([]));

    let s = json!("hello world");
    assert_eq!(js_slice_value(&s, 6.0, None), json!("world"));
    assert_eq!(js_slice_value(&s, 0.0, Some(5.0)), json!("hello"));
}

#[test]
fn js_object_helpers_work_on_json_arrays_objects_and_hashmaps() {
    use rusty_runtime::js_web::{
        js_object_entries, js_object_from_entries, js_object_keys, js_object_values,
    };
    use serde_json::json;

    let obj = json!({"a": 1, "b": 2});
    let mut keys = js_object_keys(&obj);
    keys.sort();
    assert_eq!(keys, vec!["a".to_string(), "b".to_string()]);
    assert_eq!(js_object_values(&obj).len(), 2);
    let entries = js_object_entries(&obj);
    assert_eq!(entries.len(), 2);
    for e in &entries {
        assert!(e.get(0).is_some_and(|k| k.is_string()));
        assert!(e.get(1).is_some_and(|v| v.is_number()));
    }
    assert_eq!(js_object_from_entries(&entries), obj);

    let arr = json!([10, 20]);
    assert_eq!(js_object_keys(&arr), vec!["0".to_string(), "1".to_string()]);
    assert_eq!(js_object_values(&arr), vec![json!(10), json!(20)]);
    let a_entries = js_object_entries(&arr);
    assert_eq!(a_entries[0], json!(["0", 10]));
    assert_eq!(js_object_from_entries(&a_entries), json!({"0": 10, "1": 20}));

    let mut hm: HashMap<String, i32> = HashMap::new();
    hm.insert("x".to_string(), 7);
    assert_eq!(js_object_keys(&hm), vec!["x".to_string()]);
    assert_eq!(js_object_values(&hm), vec![json!(7)]);
    assert_eq!(js_object_entries(&hm)[0][1], json!(7));
    assert_eq!(js_object_keys(&json!(null)), Vec::<String>::new());
}
