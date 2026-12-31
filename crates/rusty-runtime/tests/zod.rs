use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusty_runtime::prelude::*;
use rusty_runtime::zod::{IntoZodEnumValues, IntoZodKeyMask, IntoZodShape};
use serde_json::{Value, json};

#[test]
fn primitives_and_special_types_validate_accurately() {
    let z = js_zod();

    assert!(z.string().safe_parse("hello").success);
    let err = z.string().safe_parse(123).error.unwrap();
    assert_eq!(err.issues[0].code, z.zod_issue_code.invalid_type);

    assert!(z.number().safe_parse(42.5).success);
    assert!(!z.number().safe_parse("42").success);

    assert!(z.boolean().safe_parse(true).success);
    assert!(!z.boolean().safe_parse(1).success);

    assert!(z.null().safe_parse(Value::Null).success);
    assert!(!z.null().safe_parse("null").success);

    assert!(z.undefined().safe_parse(Value::Null).success);
    assert!(!z.undefined().safe_parse(false).success);

    assert!(z.void().safe_parse(Value::Null).success);
    assert!(!z.void().safe_parse(0).success);

    assert!(z.any().safe_parse(json!({ "nested": [1, 2] })).success);
    assert!(z.unknown().safe_parse("anything").success);
    assert!(!z.never().safe_parse(Value::Null).success);
    assert!(!z.never().safe_parse("x").success);

    assert!(z.bigint().safe_parse(42).success);
    assert!(!z.bigint().safe_parse(42.5).success);
    assert!(!z.bigint().safe_parse("42").success);

    assert!(!z.nan().safe_parse(1).success);
    assert!(!z.nan().safe_parse(Value::Null).success);
    assert!(!z.symbol().safe_parse("sym").success);

    // Date accepts ISO dates, datetimes, finite ms timestamps, and JsDate objects.
    assert!(z.date().safe_parse("2024-02-29").success);
    assert!(z.date().safe_parse("2024-02-29T12:34:56.789Z").success);
    assert!(z.date().safe_parse(1_700_000_000_000.0).success);
    assert!(z.date().safe_parse(JsDate::from_ms(0.0)).success);
    let date_err = z.date().safe_parse("not-a-date").error.unwrap();
    assert_eq!(date_err.issues[0].code, z.zod_issue_code.invalid_date);
    assert!(!z.date().safe_parse("2023-02-29").success);
    assert!(!z.date().safe_parse(false).success);

    // Literal compares numbers numerically across int/float JSON forms.
    assert!(z.literal("ok").safe_parse("ok").success);
    assert!(!z.literal("ok").safe_parse("no").success);
    assert!(z.literal(1.0).safe_parse(1).success);
    assert!(z.literal(1).safe_parse(1.0).success);
    let lit_err = z.literal(true).safe_parse(false).error.unwrap();
    assert_eq!(lit_err.issues[0].code, z.zod_issue_code.invalid_literal);

    assert!(
        z.instanceof("Date")
            .safe_parse(json!({ "epoch_ms": 0 }))
            .success
    );
    assert!(!z.instanceof("Date").safe_parse(Value::Null).success);
}

#[test]
fn string_transforms_run_before_checks_and_formats_validate() {
    let z = js_zod();

    // trim / to_lower_case / to_upper_case execute before length and format checks.
    let trimmed = z.string().trim().min(3.0).max(5.0);
    assert_eq!(trimmed.parse("  abc  "), json!("abc"));
    assert!(!trimmed.safe_parse("  ab  ").success);
    assert!(!trimmed.safe_parse("  abcdef  ").success);

    let lower_email = z.string().trim().to_lower_case().email();
    assert_eq!(
        lower_email.parse("  USER@Example.COM "),
        json!("user@example.com")
    );
    assert_eq!(z.string().to_upper_case().parse("hi"), json!("HI"));

    assert_eq!(z.string().length(3.0).parse("abc"), json!("abc"));
    assert!(!z.string().length(3.0).safe_parse("ab").success);
    assert!(!z.string().length(3.0).safe_parse("abcd").success);
    assert!(z.string().gt(2.0).lt(5.0).safe_parse("abc").success);
    assert!(!z.string().gt(2.0).safe_parse("ab").success);
    assert!(!z.string().lt(5.0).safe_parse("abcde").success);
    assert!(z.string().nonempty().safe_parse("x").success);
    assert!(!z.string().nonempty().safe_parse("").success);
    // Multi-byte UTF-8 counts Unicode scalar values, not bytes.
    assert!(z.string().length(3.0).safe_parse("ééé").success);

    let re_schema = z.string().regex(JsRegExp::new("^rust-[0-9]+$", ""));
    assert!(re_schema.safe_parse("rust-2026").success);
    let re_err = re_schema.safe_parse("go-2026").error.unwrap();
    assert_eq!(re_err.issues[0].code, z.zod_issue_code.invalid_string);

    // Email edge cases
    assert!(
        z.string()
            .email()
            .safe_parse("user.name+tag@sub.example.com")
            .success
    );
    assert!(!z.string().email().safe_parse("bad").success);
    assert!(!z.string().email().safe_parse("@example.com").success);
    assert!(!z.string().email().safe_parse("a..b@example.com").success);
    assert!(!z.string().email().safe_parse("a@b..com").success);
    assert!(!z.string().email().safe_parse("a b@example.com").success);
    assert!(!z.string().email().safe_parse("a@b.c").success);
    assert!(!z.string().email().safe_parse("a@b.com.").success);

    // URL edge cases
    assert!(
        z.string()
            .url()
            .safe_parse("https://example.com/path?a=1#h")
            .success
    );
    assert!(z.string().url().safe_parse("http://localhost:8080").success);
    assert!(z.string().url().safe_parse("http://[::1]:8080/ok").success);
    assert!(!z.string().url().safe_parse("not a url").success);
    assert!(!z.string().url().safe_parse("://example.com").success);
    assert!(!z.string().url().safe_parse("http://").success);
    assert!(
        !z.string()
            .url()
            .safe_parse("http://example.com:99999")
            .success
    );

    // UUID / CUID / CUID2 / ULID
    assert!(
        z.string()
            .uuid()
            .safe_parse("550e8400-e29b-41d4-a716-446655440000")
            .success
    );
    assert!(
        !z.string()
            .uuid()
            .safe_parse("550e8400-e29b-41d4-a716")
            .success
    );
    assert!(
        z.string()
            .cuid()
            .safe_parse("cjld2cjxh0000qzrmn831i7rn")
            .success
    );
    assert!(!z.string().cuid().safe_parse("bad-id").success);
    assert!(
        z.string()
            .cuid2()
            .safe_parse("tz4a98xxat96iws9zmbrgj3a")
            .success
    );
    assert!(!z.string().cuid2().safe_parse("Invalid_Cuid2").success);
    assert!(
        z.string()
            .ulid()
            .safe_parse("01ARZ3NDEKTSV4RRFFQ69G5FAV")
            .success
    );
    assert!(
        !z.string()
            .ulid()
            .safe_parse("01ARZ3NDEKTSV4RRFFQ69G5FAI")
            .success
    );

    // Datetime / date / time / IP
    assert!(
        z.string()
            .datetime()
            .safe_parse("2024-02-29T12:34:56Z")
            .success
    );
    assert!(
        z.string()
            .datetime()
            .safe_parse("2024-02-29T12:34:56+05:30")
            .success
    );
    assert!(
        !z.string()
            .datetime()
            .safe_parse("2024-02-29T12:34:56+25:00")
            .success
    );
    assert!(
        !z.string()
            .datetime()
            .safe_parse("2024-02-29T12:34:56")
            .success
    );
    assert!(
        !z.string()
            .datetime()
            .safe_parse("2023-02-29T00:00:00Z")
            .success
    );
    assert!(z.string().date().safe_parse("2024-02-29").success);
    assert!(!z.string().date().safe_parse("2023-02-29").success);
    assert!(!z.string().date().safe_parse("2024-13-01").success);
    assert!(z.string().time().safe_parse("23:59:59.123").success);
    assert!(!z.string().time().safe_parse("24:00:00").success);
    assert!(z.string().ip().safe_parse("127.0.0.1").success);
    assert!(z.string().ip().safe_parse("2001:db8::1").success);
    assert!(!z.string().ip().safe_parse("999.0.0.1").success);

    // Substring checks
    assert!(
        z.string()
            .starts_with("pre_")
            .includes("_mid_")
            .ends_with("_suf")
            .safe_parse("pre_mid_suf")
            .success
    );
    assert!(!z.string().starts_with("pre_").safe_parse("nopre_").success);
    assert!(!z.string().ends_with("_suf").safe_parse("_sufx").success);
    assert!(!z.string().includes("mid").safe_parse("abc").success);
}

#[test]
fn number_checks_handle_bounds_integers_safe_and_float_multiple_of() {
    let z = js_zod();

    assert!(z.number().min(1.0).max(5.0).safe_parse(1).success);
    assert!(z.number().gte(1.0).lte(5.0).safe_parse(5).success);
    let low_err = z.number().min(1.0).safe_parse(0).error.unwrap();
    assert_eq!(low_err.issues[0].code, z.zod_issue_code.too_small);
    let high_err = z.number().max(5.0).safe_parse(6).error.unwrap();
    assert_eq!(high_err.issues[0].code, z.zod_issue_code.too_big);

    assert!(z.number().gt(0.0).lt(10.0).safe_parse(5).success);
    assert!(!z.number().gt(0.0).safe_parse(0).success);
    assert!(!z.number().lt(10.0).safe_parse(10).success);

    assert!(z.number().positive().safe_parse(0.1).success);
    assert!(!z.number().positive().safe_parse(0).success);
    assert!(z.number().nonnegative().safe_parse(0).success);
    assert!(!z.number().nonnegative().safe_parse(-0.1).success);
    assert!(z.number().negative().safe_parse(-0.1).success);
    assert!(!z.number().negative().safe_parse(0).success);
    assert!(z.number().nonpositive().safe_parse(0).success);
    assert!(!z.number().nonpositive().safe_parse(0.1).success);

    assert!(z.number().int().safe_parse(10.0).success);
    assert!(!z.number().int().safe_parse(10.5).success);
    assert!(z.number().finite().safe_parse(123.45).success);

    assert!(
        z.number()
            .safe()
            .safe_parse(9_007_199_254_740_991.0)
            .success
    );
    assert!(
        !z.number()
            .safe()
            .safe_parse(9_007_199_254_740_992.0)
            .success
    );
    assert!(
        !z.number()
            .safe()
            .safe_parse(-9_007_199_254_740_992.0)
            .success
    );

    // Floating-point safe multiple_of (0.3 is a multiple of 0.1 in decimal arithmetic).
    assert!(z.number().multiple_of(0.1).safe_parse(0.3).success);
    let mul_err = z.number().multiple_of(0.1).safe_parse(0.35).error.unwrap();
    assert_eq!(mul_err.issues[0].code, z.zod_issue_code.not_multiple_of);
}

#[test]
fn coercion_converts_inputs_and_respects_optional_order() {
    let z = js_zod();

    assert_eq!(z.coerce.string().parse(42), json!("42"));
    assert_eq!(z.coerce.string().parse(true), json!("true"));
    assert_eq!(z.coerce.string().parse(Value::Null), json!("null"));
    assert_eq!(z.coerce.string().parse(json!([1, 2])), json!("1,2"));
    assert_eq!(
        z.coerce.string().parse(json!({ "a": 1 })),
        json!("[object Object]")
    );
    assert!(z.coerce.string().min(3.0).safe_parse(123).success);

    assert_eq!(z.coerce.number().int().positive().parse("42"), json!(42.0));
    assert_eq!(z.coerce.number().parse(true), json!(1.0));
    assert_eq!(z.coerce.number().parse(false), json!(0.0));
    assert_eq!(z.coerce.number().parse("   "), json!(0.0));
    assert!(!z.coerce.number().safe_parse("abc").success);

    assert_eq!(z.coerce.boolean().parse("non-empty"), json!(true));
    assert_eq!(z.coerce.boolean().parse(""), json!(false));
    assert_eq!(z.coerce.boolean().parse(0), json!(false));
    assert_eq!(z.coerce.boolean().parse(1), json!(true));
    assert_eq!(z.coerce.boolean().parse(Value::Null), json!(false));

    assert!(z.coerce.date().safe_parse("2025-01-01").success);
    assert_eq!(z.coerce.date().parse(0), json!("1970-01-01T00:00:00.000Z"));
    assert_eq!(
        z.coerce.date().parse("0"),
        json!("1970-01-01T00:00:00.000Z")
    );
    assert!(!z.coerce.date().safe_parse("not-a-date").success);

    assert_eq!(z.coerce.bigint().parse("99"), json!(99));
    assert_eq!(z.coerce.bigint().parse(true), json!(1));
    assert!(!z.coerce.bigint().safe_parse("12.3").success);

    // optional() wraps coerced number so null does not coerce to 0.
    let opt_num = z.coerce.number().optional();
    assert_eq!(opt_num.parse(Value::Null), Value::Null);
    assert_eq!(opt_num.parse("7"), json!(7.0));
}

#[test]
fn enum_native_enum_and_conversion_traits_work() {
    let z = js_zod();

    let colors = z.enum_(vec!["red", "green", "blue"]);
    assert_eq!(colors.options, vec!["red", "green", "blue"]);
    assert_eq!(colors.parse("green"), json!("green"));
    let err = colors.safe_parse("yellow").error.unwrap();
    assert_eq!(err.issues[0].code, z.zod_issue_code.invalid_enum_value);
    let type_err = colors.safe_parse(123).error.unwrap();
    assert_eq!(type_err.issues[0].code, z.zod_issue_code.invalid_type);

    assert_eq!(
        json!(["a", "b"]).into_zod_enum_values(),
        vec!["a".to_string(), "b".to_string()]
    );
    assert_eq!(
        json!({ "X": "alpha", "Y": "beta" })
            .into_zod_enum_values()
            .len(),
        2
    );

    let native = z.native_enum(json!({ "Ok": 200, "NotFound": 404 }));
    assert!(native.safe_parse(200).success);
    assert!(native.safe_parse(200.0).success);
    assert!(!native.safe_parse(500).success);
    assert!(!native.safe_parse("Ok").success);

    let shape = json!({ "a": 1, "b": 2 }).into_zod_shape();
    assert!(shape.contains_key("a") && shape.contains_key("b"));
    assert_eq!(
        json!({ "keep": true, "drop": false }).into_zod_key_mask(),
        vec!["keep".to_string()]
    );
    assert_eq!(
        json!(["x", "y"]).into_zod_key_mask(),
        vec!["x".to_string(), "y".to_string()]
    );
}

#[test]
fn object_modes_shape_helpers_and_missing_key_semantics() {
    let z = js_zod();

    let user = z.object(vec![
        ("name", z.string().min(1.0)),
        ("role", z.string().default("viewer")),
        ("nick", z.string().optional()),
        ("bio", z.string().nullable()),
    ]);
    assert!(user.shape.contains_key("name"));

    // Default strips unknown keys, populates missing default, omits missing optional.
    let parsed = user.parse(json!({
        "name": "Ada",
        "bio": null,
        "extra": 123
    }));
    assert_eq!(
        parsed,
        json!({
            "name": "Ada",
            "role": "viewer",
            "bio": null
        })
    );

    // Missing nullable (non-optional) key fails.
    assert!(!user.safe_parse(json!({ "name": "Ada" })).success);

    // Passthrough preserves extra keys; strict rejects them.
    let pass = user.passthrough();
    assert_eq!(
        pass.parse(json!({ "name": "Ada", "bio": null, "extra": 123 }))["extra"],
        json!(123)
    );
    assert_eq!(
        pass.strip()
            .parse(json!({ "name": "Ada", "bio": null, "extra": 123 }))
            .get("extra"),
        None
    );
    let strict_err = user
        .strict()
        .safe_parse(json!({ "name": "Ada", "bio": null, "extra": 123 }))
        .error
        .unwrap();
    assert_eq!(
        strict_err.issues[0].code,
        z.zod_issue_code.unrecognized_keys
    );

    // Catchall validates unknown keys.
    let with_catchall = z.object(vec![("id", z.number())]).catchall(z.string());
    assert!(
        with_catchall
            .safe_parse(json!({ "id": 1, "meta": "ok" }))
            .success
    );
    assert!(
        !with_catchall
            .safe_parse(json!({ "id": 1, "meta": 99 }))
            .success
    );

    // extend / merge / pick / omit / partial / required / keyof
    let extended = z
        .object(vec![("a", z.string())])
        .extend(vec![("b", z.number())]);
    assert!(extended.shape.contains_key("a") && extended.shape.contains_key("b"));
    assert!(extended.safe_parse(json!({ "a": "x", "b": 1 })).success);

    let merged = z.object(vec![("a", z.string())]).merge(
        z.object(vec![("a", z.number()), ("c", z.boolean())])
            .strict(),
    );
    assert!(merged.safe_parse(json!({ "a": 1, "c": true })).success);
    assert!(!merged.safe_parse(json!({ "a": "x", "c": true })).success);
    assert!(
        !merged
            .safe_parse(json!({ "a": 1, "c": true, "extra": 0 }))
            .success
    );

    let mut pick_mask = HashMap::new();
    pick_mask.insert("a".to_string(), true);
    pick_mask.insert("b".to_string(), false);
    let picked = extended.pick(pick_mask);
    assert_eq!(picked.shape.len(), 1);
    assert!(picked.shape.contains_key("a"));

    let omitted = extended.omit(vec!["a"]);
    assert_eq!(omitted.shape.len(), 1);
    assert!(omitted.shape.contains_key("b"));

    let partial = extended.partial();
    assert!(partial.safe_parse(json!({})).success);
    let required = partial.required();
    assert!(!required.safe_parse(json!({ "a": "x" })).success);
    assert!(required.safe_parse(json!({ "a": "x", "b": 1 })).success);

    let deep = z
        .object(vec![(
            "nested",
            z.object(vec![("x", z.number()), ("y", z.string())]),
        )])
        .deep_partial();
    assert!(deep.safe_parse(json!({})).success);
    assert!(deep.safe_parse(json!({ "nested": {} })).success);
    assert!(!deep.safe_parse(json!({ "nested": { "x": "bad" } })).success);

    let keys = extended.keyof();
    assert_eq!(keys.options, vec!["a", "b"]);
    assert!(keys.safe_parse("a").success);
    assert!(!keys.safe_parse("c").success);
}

#[test]
fn arrays_tuples_records_unions_intersections_and_lazy_schemas() {
    let z = js_zod();

    let arr = z.array(z.string().min(2.0)).min(1.0).max(3.0);
    assert!(arr.safe_parse(json!(["ab", "cd"])).success);
    assert_eq!(arr.element().parse("ok"), json!("ok"));
    let arr_err = arr.safe_parse(json!(["ok", "x"])).error.unwrap();
    assert_eq!(arr_err.issues[0].path, vec![json!(1)]);
    assert!(!z.array(z.number()).nonempty().safe_parse(json!([])).success);
    assert!(
        z.array(z.number())
            .length(2.0)
            .safe_parse(json!([1, 2]))
            .success
    );

    let tuple = z.tuple(vec![z.string(), z.number()]);
    assert!(tuple.safe_parse(json!(["a", 1])).success);
    assert!(!tuple.safe_parse(json!(["a"])).success);
    assert!(!tuple.safe_parse(json!(["a", 1, true])).success);
    let tuple_err = tuple.safe_parse(json!(["a", "bad"])).error.unwrap();
    assert_eq!(tuple_err.issues[0].path, vec![json!(1)]);

    let rec = z.record(z.number());
    assert!(rec.safe_parse(json!({ "k1": 1, "k2": 2 })).success);
    let rec_err = rec.safe_parse(json!({ "bad": "str" })).error.unwrap();
    assert_eq!(rec_err.issues[0].path, vec![json!("bad")]);

    let rec_kv = z.record_kv(z.enum_(vec!["a", "b"]), z.number());
    assert!(rec_kv.safe_parse(json!({ "a": 1 })).success);
    assert!(!rec_kv.safe_parse(json!({ "c": 1 })).success);

    let union = z.union(vec![z.string(), z.number()]);
    assert!(union.safe_parse("hi").success);
    assert!(union.safe_parse(7).success);
    let union_err = union.safe_parse(false).error.unwrap();
    assert_eq!(union_err.issues[0].code, z.zod_issue_code.invalid_union);

    let or_schema = z.boolean().or(z.number());
    assert!(or_schema.safe_parse(true).success);
    assert!(or_schema.safe_parse(2).success);

    let disc = z.discriminated_union(
        "kind",
        vec![
            z.object(vec![("kind", z.literal("a")), ("val", z.number())]),
            z.object(vec![("kind", z.literal("b")), ("msg", z.string())]),
        ],
    );
    assert!(disc.safe_parse(json!({ "kind": "a", "val": 1 })).success);
    assert!(disc.safe_parse(json!({ "kind": "b", "msg": "hi" })).success);
    let field_err = disc
        .safe_parse(json!({ "kind": "a", "val": "no" }))
        .error
        .unwrap();
    assert_eq!(field_err.issues[0].path, vec![json!("val")]);
    let disc_err = disc.safe_parse(json!({ "kind": "c" })).error.unwrap();
    assert_eq!(
        disc_err.issues[0].code,
        z.zod_issue_code.invalid_union_discriminator
    );

    let inter = z.intersection(
        z.object(vec![("a", z.string())]),
        z.object(vec![("b", z.number())]),
    );
    assert_eq!(
        inter.parse(json!({ "a": "ok", "b": 3, "extra": 9 })),
        json!({ "a": "ok", "b": 3 })
    );
    assert!(
        z.object(vec![("x", z.number())])
            .and(z.object(vec![("y", z.boolean())]))
            .safe_parse(json!({ "x": 1, "y": true }))
            .success
    );

    // Recursive tree via lazy()
    fn node_schema() -> ZodSchema {
        let z = js_zod();
        z.object(vec![
            ("value", z.number()),
            ("children", z.array(z.lazy(node_schema)).default(json!([]))),
        ])
    }
    let tree = node_schema();
    assert!(
        tree.safe_parse(json!({
            "value": 1,
            "children": [{ "value": 2 }, { "value": 3, "children": [{ "value": 4 }] }]
        }))
        .success
    );
    assert!(
        !tree
            .safe_parse(json!({
                "value": 1,
                "children": [{ "value": "bad" }]
            }))
            .success
    );
}

#[test]
fn modifiers_refinements_transforms_pipe_preprocess_and_error_helpers() {
    let z = js_zod();

    // nullish / optional / nullable / unwrap / default / catch
    let opt = z.string().optional();
    assert_eq!(opt.parse(Value::Null), Value::Null);
    assert!(!opt.unwrap().safe_parse(Value::Null).success);

    let nullish = z.string().nullish();
    assert_eq!(nullish.parse(Value::Null), Value::Null);
    assert_eq!(nullish.parse("ok"), json!("ok"));

    assert_eq!(z.optional(z.number()).parse(Value::Null), Value::Null);
    assert_eq!(z.nullable(z.number()).parse(Value::Null), Value::Null);

    assert_eq!(
        z.string().min(5.0).catch("fallback").parse("no"),
        json!("fallback")
    );
    assert_eq!(
        z.string().min(5.0).catch("fallback").parse("valid!"),
        json!("valid!")
    );

    // Immutable chaining: branching from a base schema does not mutate it.
    let base = z.string().min(2.0).readonly().describe("desc").brand();
    let branch_a = base.max(3.0);
    let branch_b = base.max(10.0);
    assert!(!branch_a.safe_parse("abcd").success);
    assert!(branch_b.safe_parse("abcd").success);

    // preprocess / refine / super_refine / transform / pipe / custom
    let pre = z.preprocess(
        |v| match v {
            Value::String(s) => Value::String(s.trim().to_string()),
            other => other,
        },
        z.string().min(3.0),
    );
    assert_eq!(pre.parse("  abc  "), json!("abc"));

    let refined = z
        .number()
        .refine(|v| v.as_f64().is_some_and(|n| n % 2.0 == 0.0));
    assert!(refined.safe_parse(4).success);
    assert!(!refined.safe_parse(3).success);

    let refined_msg = z.string().refine_with_message(
        |v| v.as_str().is_some_and(|s| s != "banned"),
        "Value is banned",
    );
    let r_err = refined_msg.safe_parse("banned").error.unwrap();
    assert_eq!(r_err.issues[0].message, "Value is banned");
    assert_eq!(r_err.issues[0].code, z.zod_issue_code.custom);

    let super_ref = z.string().super_refine(|v| {
        if v.as_str().is_some_and(|s| s.contains('!')) {
            Some("No bangs allowed".to_string())
        } else {
            None
        }
    });
    assert!(super_ref.safe_parse("ok").success);
    assert_eq!(
        super_ref.safe_parse("no!").error.unwrap().issues[0].message,
        "No bangs allowed"
    );

    // Transform skipped if an earlier refinement failed.
    let transform_calls = Arc::new(AtomicUsize::new(0));
    let tc = transform_calls.clone();
    let gated = z
        .string()
        .refine(|v| v.as_str().is_some_and(|s| s.len() >= 3))
        .transform(move |v| {
            tc.fetch_add(1, Ordering::SeqCst);
            json!(v.as_str().unwrap_or("").len())
        });
    assert!(!gated.safe_parse("ab").success);
    assert_eq!(transform_calls.load(Ordering::SeqCst), 0);
    assert_eq!(gated.parse("hello"), json!(5));
    assert_eq!(transform_calls.load(Ordering::SeqCst), 1);

    // Default feeds into chained transform.
    assert_eq!(
        z.number()
            .default(3)
            .transform(|v| json!(v.as_f64().unwrap() * 2.0))
            .parse(Value::Null),
        json!(6.0)
    );

    let piped = z
        .string()
        .transform(|v| json!(v.as_str().unwrap_or("").len()))
        .pipe(z.number().min(3.0));
    assert_eq!(piped.parse("hello"), json!(5));
    assert!(!piped.safe_parse("hi").success);

    assert!(z.custom().safe_parse(json!({ "ok": true })).success);
    assert!(
        z.custom_with(|v| v.as_i64() == Some(7))
            .safe_parse(7)
            .success
    );
    assert!(
        !z.custom_with(|v| v.as_i64() == Some(7))
            .safe_parse(8)
            .success
    );

    // ZodError format() / flatten() / Display / try_parse
    let err = ZodError::new(vec![
        ZodIssue {
            code: z.zod_issue_code.custom.to_string(),
            path: vec![],
            message: "root error".to_string(),
        },
        ZodIssue {
            code: z.zod_issue_code.invalid_type.to_string(),
            path: vec![json!("user"), json!("email")],
            message: "bad email".to_string(),
        },
    ]);
    assert!(err.to_string().contains("bad email"));
    let formatted = err.format();
    assert_eq!(formatted["_errors"], json!(["root error"]));
    assert_eq!(formatted["user"]["email"]["_errors"], json!(["bad email"]));

    let flattened = err.flatten();
    assert_eq!(flattened["formErrors"], json!(["root error"]));
    assert_eq!(flattened["fieldErrors"]["user"], json!(["bad email"]));

    assert!(z.string().try_parse("ok").is_ok());
    assert!(z.string().try_parse(123).is_err());

    // Type aliases are exported from prelude.
    let _t: ZodType = z.string();
    let _ta: ZodTypeAny = z.any();
    let _obj: ZodObject = z.object(ZodRawShape::new());
    let _s: ZodString = z.string();
    let _n: ZodNumber = z.number();
    let _b: ZodBoolean = z.boolean();
    let _arr: ZodArray = z.array(z.string());
    let _e: ZodEnum = z.enum_(vec!["x"]);
}

#[test]
fn parse_panics_on_invalid_input_and_async_helpers_work() {
    let z = js_zod();

    let panicked = std::panic::catch_unwind(|| {
        z.number().parse("nope");
    });
    assert!(panicked.is_err());

    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        let res = z.string().min(2.0).safe_parse_async("ok").await;
        assert!(res.success);
        assert_eq!(res.data, json!("ok"));
        assert_eq!(z.number().parse_async(9).await, json!(9));
    });
}
