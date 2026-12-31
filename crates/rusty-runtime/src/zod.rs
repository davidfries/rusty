//! Pure-Rust runtime Zod validation library mirroring Zod v3 semantics.
//!
//! Operates over `serde_json::Value` (with `Serialize` inputs converted on entry),
//! providing fluent immutable schema builders, coercion, refinements, transforms,
//! object modes (`strip`, `strict`, `passthrough`, `catchall`), unions,
//! discriminated unions, intersections, lazy schemas, and structured `ZodError`
//! formatting (`format()` / `flatten()`).

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::js_web::{JsDate, JsRegExp, js_value_truthy};

// ---------------------------------------------------------------------------
// Public error & result types
// ---------------------------------------------------------------------------

/// A single validation issue reported by [`ZodSchema::safe_parse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZodIssue {
    pub code: String,
    pub path: Vec<Value>,
    pub message: String,
}

/// Validation failure returned by [`ZodSchema::safe_parse`] and [`ZodSchema::try_parse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ZodError {
    pub issues: Vec<ZodIssue>,
    pub message: String,
}

impl ZodError {
    pub fn new(issues: Vec<ZodIssue>) -> Self {
        let message = if issues.is_empty() {
            String::new()
        } else {
            serde_json::to_string_pretty(&issues).unwrap_or_default()
        };
        Self { issues, message }
    }

    /// Nest issues by path segment, placing messages in `_errors` arrays (Zod's `error.format()`).
    pub fn format(&self) -> Value {
        let mut root = Map::new();
        root.insert("_errors".to_string(), Value::Array(Vec::new()));
        let mut root_val = Value::Object(root);

        for issue in &self.issues {
            let mut cursor = &mut root_val;
            for seg in &issue.path {
                let key = path_segment_key(seg);
                let obj = cursor.as_object_mut().expect("format node is an object");
                cursor = obj.entry(key).or_insert_with(|| {
                    let mut node = Map::new();
                    node.insert("_errors".to_string(), Value::Array(Vec::new()));
                    Value::Object(node)
                });
            }
            if let Some(errors) = cursor.get_mut("_errors").and_then(Value::as_array_mut) {
                errors.push(Value::String(issue.message.clone()));
            }
        }

        root_val
    }

    /// Split issues into `formErrors` (empty path) and `fieldErrors` (grouped by first path segment).
    pub fn flatten(&self) -> Value {
        let mut form_errors = Vec::new();
        let mut field_errors: Map<String, Value> = Map::new();

        for issue in &self.issues {
            if let Some(first) = issue.path.first() {
                let key = path_segment_key(first);
                let entry = field_errors
                    .entry(key)
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(arr) = entry.as_array_mut() {
                    arr.push(Value::String(issue.message.clone()));
                }
            } else {
                form_errors.push(Value::String(issue.message.clone()));
            }
        }

        let mut out = Map::new();
        out.insert("formErrors".to_string(), Value::Array(form_errors));
        out.insert("fieldErrors".to_string(), Value::Object(field_errors));
        Value::Object(out)
    }
}

impl fmt::Display for ZodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.message.is_empty() {
            write!(f, "{}", self.message)
        } else {
            let summary = self
                .issues
                .iter()
                .map(|i| i.message.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            write!(f, "{summary}")
        }
    }
}

impl std::error::Error for ZodError {}

/// Outcome returned by [`ZodSchema::safe_parse`] and [`ZodSchema::safe_parse_async`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZodSafeParseResult {
    pub success: bool,
    pub data: Value,
    pub error: Option<ZodError>,
}

/// String constants mirroring Zod's `ZodIssueCode` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZodIssueCode {
    pub custom: &'static str,
    pub invalid_type: &'static str,
    pub invalid_literal: &'static str,
    pub unrecognized_keys: &'static str,
    pub invalid_union: &'static str,
    pub invalid_union_discriminator: &'static str,
    pub invalid_enum_value: &'static str,
    pub invalid_arguments: &'static str,
    pub invalid_return_type: &'static str,
    pub invalid_date: &'static str,
    pub invalid_string: &'static str,
    pub too_small: &'static str,
    pub too_big: &'static str,
    pub not_multiple_of: &'static str,
    pub not_finite: &'static str,
}

impl ZodIssueCode {
    pub const fn new() -> Self {
        Self {
            custom: "custom",
            invalid_type: "invalid_type",
            invalid_literal: "invalid_literal",
            unrecognized_keys: "unrecognized_keys",
            invalid_union: "invalid_union",
            invalid_union_discriminator: "invalid_union_discriminator",
            invalid_enum_value: "invalid_enum_value",
            invalid_arguments: "invalid_arguments",
            invalid_return_type: "invalid_return_type",
            invalid_date: "invalid_date",
            invalid_string: "invalid_string",
            too_small: "too_small",
            too_big: "too_big",
            not_multiple_of: "not_multiple_of",
            not_finite: "not_finite",
        }
    }
}

impl Default for ZodIssueCode {
    fn default() -> Self {
        Self::new()
    }
}

const CODE: ZodIssueCode = ZodIssueCode::new();

// ---------------------------------------------------------------------------
// Type aliases matching common TS/Zod annotations
// ---------------------------------------------------------------------------

pub type ZodType = ZodSchema;
pub type ZodTypeAny = ZodSchema;
pub type ZodObject = ZodSchema;
pub type ZodString = ZodSchema;
pub type ZodNumber = ZodSchema;
pub type ZodBoolean = ZodSchema;
pub type ZodArray = ZodSchema;
pub type ZodEnum = ZodSchema;
pub type ZodRawShape = HashMap<String, ZodSchema>;

// ---------------------------------------------------------------------------
// Conversion helper traits
// ---------------------------------------------------------------------------

/// Converts enum variant lists into `Vec<String>` for [`Zod::enum_`].
pub trait IntoZodEnumValues {
    fn into_zod_enum_values(self) -> Vec<String>;
}

impl IntoZodEnumValues for Vec<String> {
    fn into_zod_enum_values(self) -> Vec<String> {
        self
    }
}

impl IntoZodEnumValues for &[String] {
    fn into_zod_enum_values(self) -> Vec<String> {
        self.to_vec()
    }
}

impl IntoZodEnumValues for Vec<&str> {
    fn into_zod_enum_values(self) -> Vec<String> {
        self.into_iter().map(str::to_string).collect()
    }
}

impl IntoZodEnumValues for &[&str] {
    fn into_zod_enum_values(self) -> Vec<String> {
        self.iter().map(|s| (*s).to_string()).collect()
    }
}

impl IntoZodEnumValues for Value {
    fn into_zod_enum_values(self) -> Vec<String> {
        (&self).into_zod_enum_values()
    }
}

impl IntoZodEnumValues for &Value {
    fn into_zod_enum_values(self) -> Vec<String> {
        match self {
            Value::Array(items) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Value::Object(map) => map
                .values()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Converts object shape definitions into `HashMap<String, ZodSchema>`.
pub trait IntoZodShape {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema>;
}

impl IntoZodShape for HashMap<String, ZodSchema> {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema> {
        self
    }
}

impl IntoZodShape for &HashMap<String, ZodSchema> {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema> {
        self.clone()
    }
}

impl IntoZodShape for Vec<(String, ZodSchema)> {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema> {
        self.into_iter().collect()
    }
}

impl IntoZodShape for Vec<(&str, ZodSchema)> {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema> {
        self.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }
}

impl IntoZodShape for Value {
    fn into_zod_shape(self) -> HashMap<String, ZodSchema> {
        match self {
            Value::Object(map) => map
                .into_iter()
                .map(|(k, _)| (k, ZodSchema::any()))
                .collect(),
            _ => HashMap::new(),
        }
    }
}

/// Converts key masks into `Vec<String>` for [`ZodSchema::pick`] and [`ZodSchema::omit`].
pub trait IntoZodKeyMask {
    fn into_zod_key_mask(self) -> Vec<String>;
}

impl IntoZodKeyMask for HashMap<String, bool> {
    fn into_zod_key_mask(self) -> Vec<String> {
        self.into_iter()
            .filter_map(|(k, keep)| keep.then_some(k))
            .collect()
    }
}

impl IntoZodKeyMask for Vec<String> {
    fn into_zod_key_mask(self) -> Vec<String> {
        self
    }
}

impl IntoZodKeyMask for Vec<&str> {
    fn into_zod_key_mask(self) -> Vec<String> {
        self.into_iter().map(str::to_string).collect()
    }
}

impl IntoZodKeyMask for Value {
    fn into_zod_key_mask(self) -> Vec<String> {
        match self {
            Value::Object(map) => map
                .into_iter()
                .filter_map(|(k, v)| (v.as_bool() == Some(true)).then_some(k))
                .collect(),
            Value::Array(items) => items
                .into_iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Namespace structs: ZodCoerce and Zod
// ---------------------------------------------------------------------------

/// Coercing schema constructors mirroring `z.coerce`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZodCoerce;

impl ZodCoerce {
    pub fn string(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::String).with_coerce(CoerceKind::String)
    }

    pub fn number(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Number).with_coerce(CoerceKind::Number)
    }

    pub fn boolean(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Boolean).with_coerce(CoerceKind::Boolean)
    }

    pub fn date(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Date).with_coerce(CoerceKind::Date)
    }

    pub fn bigint(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::BigInt).with_coerce(CoerceKind::BigInt)
    }
}

/// Top-level `z` namespace mirroring Zod's exports.
#[derive(Debug, Clone, Copy)]
pub struct Zod {
    pub coerce: ZodCoerce,
    pub zod_issue_code: ZodIssueCode,
}

impl Default for Zod {
    fn default() -> Self {
        Self {
            coerce: ZodCoerce,
            zod_issue_code: ZodIssueCode::new(),
        }
    }
}

/// Return the default [`Zod`] namespace instance (analogous to `import { z } from "zod"`).
pub fn js_zod() -> Zod {
    Zod::default()
}

impl Zod {
    pub fn string(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::String)
    }

    pub fn number(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Number)
    }

    pub fn boolean(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Boolean)
    }

    pub fn null(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Null)
    }

    pub fn undefined(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Undefined)
    }

    pub fn void(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Void)
    }

    pub fn any(&self) -> ZodSchema {
        ZodSchema::any()
    }

    pub fn unknown(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Unknown)
    }

    pub fn never(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Never)
    }

    pub fn date(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Date)
    }

    pub fn bigint(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::BigInt)
    }

    pub fn nan(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::NaN)
    }

    pub fn symbol(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Symbol)
    }

    pub fn literal<T: Serialize>(&self, value: T) -> ZodSchema {
        let val = serde_json::to_value(value).unwrap_or(Value::Null);
        ZodSchema::from_kind(SchemaKind::Literal(val))
    }

    pub fn enum_<V: IntoZodEnumValues>(&self, values: V) -> ZodSchema {
        let options = values.into_zod_enum_values();
        ZodSchema {
            shape: HashMap::new(),
            options: options.clone(),
            inner: Arc::new(ZodSchemaInner::new(SchemaKind::Enum(options))),
        }
    }

    pub fn native_enum<T: Serialize>(&self, values: T) -> ZodSchema {
        let raw = serde_json::to_value(values).unwrap_or(Value::Null);
        let (vals, options) = match raw {
            Value::Object(map) => {
                let mut vals = Vec::new();
                let mut options = Vec::new();
                for v in map.into_values() {
                    if let Some(s) = value_as_enum_label(&v) {
                        options.push(s);
                    }
                    vals.push(v);
                }
                (vals, options)
            }
            Value::Array(items) => {
                let mut options = Vec::new();
                for v in &items {
                    if let Some(s) = value_as_enum_label(v) {
                        options.push(s);
                    }
                }
                (items, options)
            }
            other => {
                let options = value_as_enum_label(&other).into_iter().collect();
                (vec![other], options)
            }
        };
        ZodSchema {
            shape: HashMap::new(),
            options,
            inner: Arc::new(ZodSchemaInner::new(SchemaKind::NativeEnum { values: vals })),
        }
    }

    pub fn object<S: IntoZodShape>(&self, shape: S) -> ZodSchema {
        let shape = shape.into_zod_shape();
        ZodSchema {
            shape,
            options: Vec::new(),
            inner: Arc::new(ZodSchemaInner::new(SchemaKind::Object {
                mode: ObjectMode::Strip,
                catchall: None,
            })),
        }
    }

    pub fn array(&self, elem: ZodSchema) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Array(Box::new(elem)))
    }

    pub fn tuple(&self, items: Vec<ZodSchema>) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Tuple(items))
    }

    pub fn record(&self, value: ZodSchema) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Record {
            key: None,
            value: Box::new(value),
        })
    }

    pub fn record_kv(&self, key: ZodSchema, value: ZodSchema) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Record {
            key: Some(Box::new(key)),
            value: Box::new(value),
        })
    }

    pub fn union(&self, options: Vec<ZodSchema>) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Union(options))
    }

    pub fn discriminated_union(
        &self,
        discriminator: impl Into<String>,
        options: Vec<ZodSchema>,
    ) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::DiscriminatedUnion {
            discriminator: discriminator.into(),
            options,
        })
    }

    pub fn intersection(&self, left: ZodSchema, right: ZodSchema) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Intersection(Box::new(left), Box::new(right)))
    }

    pub fn optional(&self, inner: ZodSchema) -> ZodSchema {
        inner.optional()
    }

    pub fn nullable(&self, inner: ZodSchema) -> ZodSchema {
        inner.nullable()
    }

    pub fn preprocess<F>(&self, f: F, schema: ZodSchema) -> ZodSchema
    where
        F: Fn(Value) -> Value + Send + Sync + 'static,
    {
        ZodSchema::from_kind(SchemaKind::Preprocess {
            transform: Arc::new(f),
            inner: Box::new(schema),
        })
    }

    pub fn custom(&self) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::Custom(None))
    }

    pub fn custom_with<F>(&self, check: F) -> ZodSchema
    where
        F: Fn(Value) -> bool + Send + Sync + 'static,
    {
        ZodSchema::from_kind(SchemaKind::Custom(Some(Arc::new(check))))
    }

    pub fn lazy<F>(&self, f: F) -> ZodSchema
    where
        F: Fn() -> ZodSchema + Send + Sync + 'static,
    {
        ZodSchema::from_kind(SchemaKind::Lazy(Arc::new(f)))
    }

    pub fn instanceof(&self, _name: impl Into<String>) -> ZodSchema {
        ZodSchema::from_kind(SchemaKind::InstanceOf)
    }
}

// ---------------------------------------------------------------------------
// Internal schema representation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoerceKind {
    String,
    Number,
    Boolean,
    Date,
    BigInt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectMode {
    Strip,
    Strict,
    Passthrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringTransform {
    Trim,
    ToLowerCase,
    ToUpperCase,
}

#[derive(Debug, Clone)]
enum Check {
    Min(f64),
    Max(f64),
    Length(f64),
    Gt(f64),
    Lt(f64),
    NonEmpty,
    Int,
    Finite,
    Safe,
    MultipleOf(f64),
    Regex(JsRegExp),
    Email,
    Url,
    Uuid,
    Cuid,
    Cuid2,
    Ulid,
    Datetime,
    Date,
    Time,
    Ip,
    StartsWith(String),
    EndsWith(String),
    Includes(String),
}

type RefineFn = Arc<dyn Fn(Value) -> bool + Send + Sync>;
type SuperRefineFn = Arc<dyn Fn(Value) -> Option<String> + Send + Sync>;
type TransformFn = Arc<dyn Fn(Value) -> Value + Send + Sync>;
type LazyFn = Arc<dyn Fn() -> ZodSchema + Send + Sync>;

#[derive(Clone)]
enum PostStep {
    Refine { check: RefineFn, message: String },
    SuperRefine(SuperRefineFn),
    Transform(TransformFn),
}

impl fmt::Debug for PostStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PostStep::Refine { message, .. } => {
                f.debug_struct("Refine").field("message", message).finish()
            }
            PostStep::SuperRefine(_) => f.write_str("SuperRefine(<fn>)"),
            PostStep::Transform(_) => f.write_str("Transform(<fn>)"),
        }
    }
}

#[derive(Clone)]
enum SchemaKind {
    String,
    Number,
    Boolean,
    Null,
    Undefined,
    Void,
    Any,
    Unknown,
    Never,
    Date,
    BigInt,
    NaN,
    Symbol,
    Literal(Value),
    Enum(Vec<String>),
    NativeEnum {
        values: Vec<Value>,
    },
    Object {
        mode: ObjectMode,
        catchall: Option<Box<ZodSchema>>,
    },
    Array(Box<ZodSchema>),
    Tuple(Vec<ZodSchema>),
    Record {
        key: Option<Box<ZodSchema>>,
        value: Box<ZodSchema>,
    },
    Union(Vec<ZodSchema>),
    DiscriminatedUnion {
        discriminator: String,
        options: Vec<ZodSchema>,
    },
    Intersection(Box<ZodSchema>, Box<ZodSchema>),
    Optional(Box<ZodSchema>),
    Nullable(Box<ZodSchema>),
    Default {
        inner: Box<ZodSchema>,
        value: Value,
    },
    Catch {
        inner: Box<ZodSchema>,
        value: Value,
    },
    Preprocess {
        transform: TransformFn,
        inner: Box<ZodSchema>,
    },
    Pipe {
        from: Box<ZodSchema>,
        to: Box<ZodSchema>,
    },
    Custom(Option<RefineFn>),
    Lazy(LazyFn),
    InstanceOf,
}

impl fmt::Debug for SchemaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaKind::String => f.write_str("String"),
            SchemaKind::Number => f.write_str("Number"),
            SchemaKind::Boolean => f.write_str("Boolean"),
            SchemaKind::Null => f.write_str("Null"),
            SchemaKind::Undefined => f.write_str("Undefined"),
            SchemaKind::Void => f.write_str("Void"),
            SchemaKind::Any => f.write_str("Any"),
            SchemaKind::Unknown => f.write_str("Unknown"),
            SchemaKind::Never => f.write_str("Never"),
            SchemaKind::Date => f.write_str("Date"),
            SchemaKind::BigInt => f.write_str("BigInt"),
            SchemaKind::NaN => f.write_str("NaN"),
            SchemaKind::Symbol => f.write_str("Symbol"),
            SchemaKind::Literal(v) => f.debug_tuple("Literal").field(v).finish(),
            SchemaKind::Enum(v) => f.debug_tuple("Enum").field(v).finish(),
            SchemaKind::NativeEnum { values } => f
                .debug_struct("NativeEnum")
                .field("values", values)
                .finish(),
            SchemaKind::Object { mode, catchall } => f
                .debug_struct("Object")
                .field("mode", mode)
                .field("catchall", catchall)
                .finish(),
            SchemaKind::Array(elem) => f.debug_tuple("Array").field(elem).finish(),
            SchemaKind::Tuple(items) => f.debug_tuple("Tuple").field(items).finish(),
            SchemaKind::Record { key, value } => f
                .debug_struct("Record")
                .field("key", key)
                .field("value", value)
                .finish(),
            SchemaKind::Union(opts) => f.debug_tuple("Union").field(opts).finish(),
            SchemaKind::DiscriminatedUnion {
                discriminator,
                options,
            } => f
                .debug_struct("DiscriminatedUnion")
                .field("discriminator", discriminator)
                .field("options", options)
                .finish(),
            SchemaKind::Intersection(l, r) => {
                f.debug_tuple("Intersection").field(l).field(r).finish()
            }
            SchemaKind::Optional(inner) => f.debug_tuple("Optional").field(inner).finish(),
            SchemaKind::Nullable(inner) => f.debug_tuple("Nullable").field(inner).finish(),
            SchemaKind::Default { inner, value } => f
                .debug_struct("Default")
                .field("inner", inner)
                .field("value", value)
                .finish(),
            SchemaKind::Catch { inner, value } => f
                .debug_struct("Catch")
                .field("inner", inner)
                .field("value", value)
                .finish(),
            SchemaKind::Preprocess { inner, .. } => {
                f.debug_struct("Preprocess").field("inner", inner).finish()
            }
            SchemaKind::Pipe { from, to } => f
                .debug_struct("Pipe")
                .field("from", from)
                .field("to", to)
                .finish(),
            SchemaKind::Custom(check) => f.debug_tuple("Custom").field(&check.is_some()).finish(),
            SchemaKind::Lazy(_) => f.write_str("Lazy(<fn>)"),
            SchemaKind::InstanceOf => f.write_str("InstanceOf"),
        }
    }
}

#[derive(Debug, Clone)]
struct ZodSchemaInner {
    kind: SchemaKind,
    coerce: Option<CoerceKind>,
    description: Option<String>,
    readonly: bool,
    checks: Vec<Check>,
    string_transforms: Vec<StringTransform>,
    post_steps: Vec<PostStep>,
}

impl ZodSchemaInner {
    fn new(kind: SchemaKind) -> Self {
        Self {
            kind,
            coerce: None,
            description: None,
            readonly: false,
            checks: Vec::new(),
            string_transforms: Vec::new(),
            post_steps: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Public ZodSchema
// ---------------------------------------------------------------------------

/// Immutable, cloneable schema handle matching Zod's fluent builder API.
#[derive(Debug, Clone)]
pub struct ZodSchema {
    pub shape: HashMap<String, ZodSchema>,
    pub options: Vec<String>,
    inner: Arc<ZodSchemaInner>,
}

impl Default for ZodSchema {
    fn default() -> Self {
        Self::any()
    }
}

impl Serialize for ZodSchema {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Value::Null.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for ZodSchema {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let _ = serde::de::IgnoredAny::deserialize(deserializer)?;
        Ok(<Self as Default>::default())
    }
}

impl ZodSchema {
    fn from_kind(kind: SchemaKind) -> Self {
        Self {
            shape: HashMap::new(),
            options: Vec::new(),
            inner: Arc::new(ZodSchemaInner::new(kind)),
        }
    }

    fn any() -> Self {
        Self::from_kind(SchemaKind::Any)
    }

    fn with_coerce(&self, coerce: CoerceKind) -> Self {
        let mut inner = (*self.inner).clone();
        inner.coerce = Some(coerce);
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    fn with_check(&self, check: Check) -> Self {
        let mut inner = (*self.inner).clone();
        inner.checks.push(check);
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    fn with_string_transform(&self, tf: StringTransform) -> Self {
        let mut inner = (*self.inner).clone();
        inner.string_transforms.push(tf);
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    fn with_post_step(&self, step: PostStep) -> Self {
        let mut inner = (*self.inner).clone();
        inner.post_steps.push(step);
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    fn wrap_kind(&self, kind: SchemaKind) -> Self {
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(ZodSchemaInner::new(kind)),
        }
    }

    fn with_object_update<F>(&self, f: F) -> Self
    where
        F: FnOnce(&mut HashMap<String, ZodSchema>, &mut ObjectMode, &mut Option<Box<ZodSchema>>),
    {
        let mut shape = self.shape.clone();
        let mut inner = (*self.inner).clone();
        if let SchemaKind::Object { mode, catchall } = &mut inner.kind {
            f(&mut shape, mode, catchall);
        }
        Self {
            shape,
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    fn unwrap_optional(&self) -> Self {
        match &self.inner.kind {
            SchemaKind::Optional(inner) => (**inner).clone(),
            _ => self.clone(),
        }
    }

    // --- Bounds / numeric / length checks ---

    pub fn min(&self, n: f64) -> Self {
        self.with_check(Check::Min(n))
    }

    pub fn max(&self, n: f64) -> Self {
        self.with_check(Check::Max(n))
    }

    pub fn length(&self, n: f64) -> Self {
        self.with_check(Check::Length(n))
    }

    pub fn gt(&self, n: f64) -> Self {
        self.with_check(Check::Gt(n))
    }

    pub fn gte(&self, n: f64) -> Self {
        self.with_check(Check::Min(n))
    }

    pub fn lt(&self, n: f64) -> Self {
        self.with_check(Check::Lt(n))
    }

    pub fn lte(&self, n: f64) -> Self {
        self.with_check(Check::Max(n))
    }

    pub fn int(&self) -> Self {
        self.with_check(Check::Int)
    }

    pub fn finite(&self) -> Self {
        self.with_check(Check::Finite)
    }

    pub fn positive(&self) -> Self {
        self.with_check(Check::Gt(0.0))
    }

    pub fn nonnegative(&self) -> Self {
        self.with_check(Check::Min(0.0))
    }

    pub fn negative(&self) -> Self {
        self.with_check(Check::Lt(0.0))
    }

    pub fn nonpositive(&self) -> Self {
        self.with_check(Check::Max(0.0))
    }

    pub fn multiple_of(&self, n: f64) -> Self {
        self.with_check(Check::MultipleOf(n))
    }

    pub fn safe(&self) -> Self {
        self.with_check(Check::Safe)
    }

    pub fn nonempty(&self) -> Self {
        self.with_check(Check::NonEmpty)
    }

    // --- String checks & transforms ---

    pub fn regex(&self, re: JsRegExp) -> Self {
        self.with_check(Check::Regex(re))
    }

    pub fn email(&self) -> Self {
        self.with_check(Check::Email)
    }

    pub fn url(&self) -> Self {
        self.with_check(Check::Url)
    }

    pub fn uuid(&self) -> Self {
        self.with_check(Check::Uuid)
    }

    pub fn cuid(&self) -> Self {
        self.with_check(Check::Cuid)
    }

    pub fn cuid2(&self) -> Self {
        self.with_check(Check::Cuid2)
    }

    pub fn ulid(&self) -> Self {
        self.with_check(Check::Ulid)
    }

    pub fn datetime(&self) -> Self {
        self.with_check(Check::Datetime)
    }

    pub fn date(&self) -> Self {
        self.with_check(Check::Date)
    }

    pub fn time(&self) -> Self {
        self.with_check(Check::Time)
    }

    pub fn ip(&self) -> Self {
        self.with_check(Check::Ip)
    }

    pub fn starts_with(&self, prefix: impl Into<String>) -> Self {
        self.with_check(Check::StartsWith(prefix.into()))
    }

    pub fn ends_with(&self, suffix: impl Into<String>) -> Self {
        self.with_check(Check::EndsWith(suffix.into()))
    }

    pub fn includes(&self, needle: impl Into<String>) -> Self {
        self.with_check(Check::Includes(needle.into()))
    }

    pub fn trim(&self) -> Self {
        self.with_string_transform(StringTransform::Trim)
    }

    pub fn to_lower_case(&self) -> Self {
        self.with_string_transform(StringTransform::ToLowerCase)
    }

    pub fn to_upper_case(&self) -> Self {
        self.with_string_transform(StringTransform::ToUpperCase)
    }

    // --- Modifiers & combinators ---

    pub fn optional(&self) -> Self {
        self.wrap_kind(SchemaKind::Optional(Box::new(self.clone())))
    }

    pub fn nullable(&self) -> Self {
        self.wrap_kind(SchemaKind::Nullable(Box::new(self.clone())))
    }

    pub fn nullish(&self) -> Self {
        self.nullable().optional()
    }

    pub fn default<T: Serialize>(&self, val: T) -> Self {
        let value = serde_json::to_value(val).unwrap_or(Value::Null);
        self.wrap_kind(SchemaKind::Default {
            inner: Box::new(self.clone()),
            value,
        })
    }

    pub fn catch<T: Serialize>(&self, val: T) -> Self {
        let value = serde_json::to_value(val).unwrap_or(Value::Null);
        self.wrap_kind(SchemaKind::Catch {
            inner: Box::new(self.clone()),
            value,
        })
    }

    pub fn readonly(&self) -> Self {
        let mut inner = (*self.inner).clone();
        inner.readonly = true;
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    pub fn describe(&self, desc: impl Into<String>) -> Self {
        let mut inner = (*self.inner).clone();
        inner.description = Some(desc.into());
        Self {
            shape: self.shape.clone(),
            options: self.options.clone(),
            inner: Arc::new(inner),
        }
    }

    pub fn brand(&self) -> Self {
        self.clone()
    }

    pub fn pipe(&self, next: ZodSchema) -> Self {
        Self::from_kind(SchemaKind::Pipe {
            from: Box::new(self.clone()),
            to: Box::new(next),
        })
    }

    pub fn or(&self, other: ZodSchema) -> Self {
        Self::from_kind(SchemaKind::Union(vec![self.clone(), other]))
    }

    pub fn and(&self, other: ZodSchema) -> Self {
        Self::from_kind(SchemaKind::Intersection(
            Box::new(self.clone()),
            Box::new(other),
        ))
    }

    // --- Object & wrapper helpers ---

    pub fn strict(&self) -> Self {
        self.with_object_update(|_, mode, _| *mode = ObjectMode::Strict)
    }

    pub fn strip(&self) -> Self {
        self.with_object_update(|_, mode, _| *mode = ObjectMode::Strip)
    }

    pub fn passthrough(&self) -> Self {
        self.with_object_update(|_, mode, _| *mode = ObjectMode::Passthrough)
    }

    pub fn catchall(&self, schema: ZodSchema) -> Self {
        self.with_object_update(|_, _, catchall| *catchall = Some(Box::new(schema)))
    }

    pub fn partial(&self) -> Self {
        self.with_object_update(|shape, _, _| {
            for schema in shape.values_mut() {
                *schema = schema.optional();
            }
        })
    }

    pub fn deep_partial(&self) -> Self {
        match &self.inner.kind {
            SchemaKind::Object { .. } => self.with_object_update(|shape, _, _| {
                for schema in shape.values_mut() {
                    let partial = schema.deep_partial();
                    *schema = match &partial.inner.kind {
                        SchemaKind::Optional(_) => partial,
                        _ => partial.optional(),
                    };
                }
            }),
            SchemaKind::Array(elem) => {
                let mut inner = (*self.inner).clone();
                inner.kind = SchemaKind::Array(Box::new(elem.deep_partial()));
                Self {
                    shape: self.shape.clone(),
                    options: self.options.clone(),
                    inner: Arc::new(inner),
                }
            }
            SchemaKind::Optional(inner_schema) => inner_schema.deep_partial().optional(),
            SchemaKind::Nullable(inner_schema) => inner_schema.deep_partial().nullable(),
            _ => self.clone(),
        }
    }

    pub fn required(&self) -> Self {
        self.with_object_update(|shape, _, _| {
            for schema in shape.values_mut() {
                *schema = schema.unwrap_optional();
            }
        })
    }

    pub fn extend<S: IntoZodShape>(&self, extra: S) -> Self {
        let extra_shape = extra.into_zod_shape();
        self.with_object_update(|shape, _, _| {
            for (k, v) in extra_shape {
                shape.insert(k, v);
            }
        })
    }

    pub fn merge(&self, other: ZodSchema) -> Self {
        let other_shape = other.shape;
        let other_obj_meta = match &other.inner.kind {
            SchemaKind::Object { mode, catchall } => Some((*mode, catchall.clone())),
            _ => None,
        };
        self.with_object_update(|shape, mode, catchall| {
            for (k, v) in other_shape {
                shape.insert(k, v);
            }
            if let Some((other_mode, other_catchall)) = other_obj_meta {
                *mode = other_mode;
                *catchall = other_catchall;
            }
        })
    }

    pub fn pick<M: IntoZodKeyMask>(&self, mask: M) -> Self {
        let keys: Vec<String> = mask.into_zod_key_mask();
        self.with_object_update(|shape, _, _| {
            shape.retain(|k, _| keys.iter().any(|allowed| allowed == k));
        })
    }

    pub fn omit<M: IntoZodKeyMask>(&self, mask: M) -> Self {
        let keys: Vec<String> = mask.into_zod_key_mask();
        self.with_object_update(|shape, _, _| {
            shape.retain(|k, _| !keys.iter().any(|dropped| dropped == k));
        })
    }

    pub fn keyof(&self) -> Self {
        let mut keys: Vec<String> = self.shape.keys().cloned().collect();
        keys.sort();
        Self {
            shape: HashMap::new(),
            options: keys.clone(),
            inner: Arc::new(ZodSchemaInner::new(SchemaKind::Enum(keys))),
        }
    }

    pub fn unwrap(&self) -> Self {
        match &self.inner.kind {
            SchemaKind::Optional(inner)
            | SchemaKind::Nullable(inner)
            | SchemaKind::Default { inner, .. }
            | SchemaKind::Catch { inner, .. } => (**inner).clone(),
            _ => self.clone(),
        }
    }

    pub fn element(&self) -> Self {
        match &self.inner.kind {
            SchemaKind::Array(elem) => (**elem).clone(),
            _ => Self::any(),
        }
    }

    // --- Refinements & transforms ---

    pub fn refine<F>(&self, check: F) -> Self
    where
        F: Fn(Value) -> bool + Send + Sync + 'static,
    {
        self.refine_with_message(check, "Invalid input")
    }

    pub fn refine_with_message<F>(&self, check: F, msg: impl Into<String>) -> Self
    where
        F: Fn(Value) -> bool + Send + Sync + 'static,
    {
        self.with_post_step(PostStep::Refine {
            check: Arc::new(check),
            message: msg.into(),
        })
    }

    pub fn super_refine<F>(&self, check: F) -> Self
    where
        F: Fn(Value) -> Option<String> + Send + Sync + 'static,
    {
        self.with_post_step(PostStep::SuperRefine(Arc::new(check)))
    }

    pub fn transform<F>(&self, f: F) -> Self
    where
        F: Fn(Value) -> Value + Send + Sync + 'static,
    {
        self.with_post_step(PostStep::Transform(Arc::new(f)))
    }

    // --- Parsing ---

    pub fn safe_parse<T: Serialize>(&self, input: T) -> ZodSafeParseResult {
        let value = serde_json::to_value(input).unwrap_or(Value::Null);
        match self.parse_internal(value, &[], false) {
            Ok((data, _)) => ZodSafeParseResult {
                success: true,
                data,
                error: None,
            },
            Err(issues) => ZodSafeParseResult {
                success: false,
                data: Value::Null,
                error: Some(ZodError::new(issues)),
            },
        }
    }

    pub fn try_parse<T: Serialize>(&self, input: T) -> Result<Value, ZodError> {
        let result = self.safe_parse(input);
        if result.success {
            Ok(result.data)
        } else {
            Err(result.error.unwrap_or_default())
        }
    }

    pub fn parse<T: Serialize>(&self, input: T) -> Value {
        match self.try_parse(input) {
            Ok(data) => data,
            Err(err) => panic!("ZodError: {err}"),
        }
    }

    pub async fn safe_parse_async<T: Serialize>(&self, input: T) -> ZodSafeParseResult {
        self.safe_parse(input)
    }

    pub async fn parse_async<T: Serialize>(&self, input: T) -> Value {
        self.parse(input)
    }

    // --- Core validation engine ---

    fn parse_internal(
        &self,
        input: Value,
        path: &[Value],
        is_missing_key: bool,
    ) -> Result<(Value, bool), Vec<ZodIssue>> {
        let (base_val, omitted) = self.validate_base(input, path, is_missing_key)?;
        if self.inner.post_steps.is_empty() {
            return Ok((base_val, omitted));
        }
        let transformed = self.run_post_steps(base_val, path)?;
        Ok((transformed, false))
    }

    fn validate_base(
        &self,
        input: Value,
        path: &[Value],
        is_missing_key: bool,
    ) -> Result<(Value, bool), Vec<ZodIssue>> {
        let input = match self.inner.coerce {
            Some(coerce) => apply_coercion(coerce, input),
            None => input,
        };

        match &self.inner.kind {
            SchemaKind::Optional(inner) => {
                if is_missing_key || input.is_null() {
                    return Ok((Value::Null, is_missing_key));
                }
                inner.parse_internal(input, path, false)
            }
            SchemaKind::Nullable(inner) => {
                if !is_missing_key && input.is_null() {
                    return Ok((Value::Null, false));
                }
                inner.parse_internal(input, path, is_missing_key)
            }
            SchemaKind::Default { inner, value } => {
                if is_missing_key || input.is_null() {
                    return Ok((value.clone(), false));
                }
                inner.parse_internal(input, path, false)
            }
            SchemaKind::Catch { inner, value } => {
                match inner.parse_internal(input, path, is_missing_key) {
                    Ok(res) => Ok(res),
                    Err(_) => Ok((value.clone(), false)),
                }
            }
            SchemaKind::String => self.validate_string(input, path).map(|v| (v, false)),
            SchemaKind::Number => self.validate_number(input, path).map(|v| (v, false)),
            SchemaKind::Boolean => match input {
                Value::Bool(_) => Ok((input, false)),
                other => Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected boolean, received {}", json_type_name(&other)),
                )]),
            },
            SchemaKind::Null => match input {
                Value::Null if !is_missing_key => Ok((Value::Null, false)),
                other => Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!(
                        "Expected null, received {}",
                        if is_missing_key {
                            "undefined"
                        } else {
                            json_type_name(&other)
                        }
                    ),
                )]),
            },
            SchemaKind::Undefined | SchemaKind::Void => match input {
                Value::Null => Ok((Value::Null, is_missing_key)),
                other => Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected undefined, received {}", json_type_name(&other)),
                )]),
            },
            SchemaKind::Any | SchemaKind::Unknown => Ok((input, is_missing_key)),
            SchemaKind::Never => Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected never, received {}", json_type_name(&input)),
            )]),
            SchemaKind::Date => validate_date(input, path).map(|v| (v, false)),
            SchemaKind::BigInt => self.validate_bigint(input, path).map(|v| (v, false)),
            SchemaKind::NaN => Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected nan, received {}", json_type_name(&input)),
            )]),
            SchemaKind::Symbol => Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected symbol, received {}", json_type_name(&input)),
            )]),
            SchemaKind::Literal(expected) => {
                if !is_missing_key && json_values_equal(&input, expected) {
                    Ok((input, false))
                } else {
                    Err(vec![make_issue(
                        CODE.invalid_literal,
                        path,
                        format!("Invalid literal value, expected {expected}"),
                    )])
                }
            }
            SchemaKind::Enum(allowed) => match input {
                Value::String(ref s) if allowed.iter().any(|opt| opt == s) => Ok((input, false)),
                Value::String(s) => Err(vec![make_issue(
                    CODE.invalid_enum_value,
                    path,
                    format!(
                        "Invalid enum value. Expected {}, received '{s}'",
                        format_enum_options(allowed)
                    ),
                )]),
                other => Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!(
                        "Expected {}, received {}",
                        format_enum_options(allowed),
                        json_type_name(&other)
                    ),
                )]),
            },
            SchemaKind::NativeEnum { values } => {
                if !is_missing_key && values.iter().any(|v| json_values_equal(&input, v)) {
                    Ok((input, false))
                } else {
                    Err(vec![make_issue(
                        CODE.invalid_enum_value,
                        path,
                        format!(
                            "Invalid enum value. Expected {}, received {}",
                            format_enum_options(&self.options),
                            input
                        ),
                    )])
                }
            }
            SchemaKind::Object { mode, catchall } => self
                .validate_object(input, path, *mode, catchall.as_deref())
                .map(|v| (v, false)),
            SchemaKind::Array(elem) => self.validate_array(input, path, elem).map(|v| (v, false)),
            SchemaKind::Tuple(items) => validate_tuple(input, path, items).map(|v| (v, false)),
            SchemaKind::Record { key, value } => {
                validate_record(input, path, key.as_deref(), value).map(|v| (v, false))
            }
            SchemaKind::Union(options) => {
                for opt in options {
                    if let Ok(res) = opt.parse_internal(input.clone(), path, is_missing_key) {
                        return Ok(res);
                    }
                }
                Err(vec![make_issue(CODE.invalid_union, path, "Invalid input")])
            }
            SchemaKind::DiscriminatedUnion {
                discriminator,
                options,
            } => validate_discriminated_union(input, path, discriminator, options)
                .map(|v| (v, false)),
            SchemaKind::Intersection(left, right) => {
                validate_intersection(input, path, is_missing_key, left, right).map(|v| (v, false))
            }
            SchemaKind::Preprocess { transform, inner } => {
                let processed = transform(input);
                inner.parse_internal(processed, path, false)
            }
            SchemaKind::Pipe { from, to } => {
                let (intermediate, omitted) = from.parse_internal(input, path, is_missing_key)?;
                to.parse_internal(intermediate, path, omitted)
            }
            SchemaKind::Custom(None) => Ok((input, is_missing_key)),
            SchemaKind::Custom(Some(check)) => {
                if check(input.clone()) {
                    Ok((input, false))
                } else {
                    Err(vec![make_issue(CODE.custom, path, "Invalid input")])
                }
            }
            SchemaKind::Lazy(factory) => factory().parse_internal(input, path, is_missing_key),
            SchemaKind::InstanceOf => {
                if !is_missing_key && !input.is_null() {
                    Ok((input, false))
                } else {
                    Err(vec![make_issue(
                        CODE.invalid_type,
                        path,
                        format!(
                            "Input not instance of expected class, received {}",
                            json_type_name(&input)
                        ),
                    )])
                }
            }
        }
    }

    fn validate_string(&self, input: Value, path: &[Value]) -> Result<Value, Vec<ZodIssue>> {
        let mut s = match input {
            Value::String(s) => s,
            other => {
                return Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected string, received {}", json_type_name(&other)),
                )]);
            }
        };

        for tf in &self.inner.string_transforms {
            s = match tf {
                StringTransform::Trim => s.trim().to_string(),
                StringTransform::ToLowerCase => s.to_lowercase(),
                StringTransform::ToUpperCase => s.to_uppercase(),
            };
        }

        let char_len = s.chars().count() as f64;
        let mut issues = Vec::new();
        for check in &self.inner.checks {
            match check {
                Check::Min(n) => {
                    if char_len < *n {
                        issues.push(make_issue(
                            CODE.too_small,
                            path,
                            format!("String must contain at least {n} character(s)"),
                        ));
                    }
                }
                Check::Gt(n) => {
                    if char_len <= *n {
                        issues.push(make_issue(
                            CODE.too_small,
                            path,
                            format!("String must contain more than {n} character(s)"),
                        ));
                    }
                }
                Check::Max(n) => {
                    if char_len > *n {
                        issues.push(make_issue(
                            CODE.too_big,
                            path,
                            format!("String must contain at most {n} character(s)"),
                        ));
                    }
                }
                Check::Lt(n) => {
                    if char_len >= *n {
                        issues.push(make_issue(
                            CODE.too_big,
                            path,
                            format!("String must contain fewer than {n} character(s)"),
                        ));
                    }
                }
                Check::Length(n) => {
                    if char_len < *n {
                        issues.push(make_issue(
                            CODE.too_small,
                            path,
                            format!("String must contain exactly {n} character(s)"),
                        ));
                    } else if char_len > *n {
                        issues.push(make_issue(
                            CODE.too_big,
                            path,
                            format!("String must contain exactly {n} character(s)"),
                        ));
                    }
                }
                Check::NonEmpty => {
                    if s.is_empty() {
                        issues.push(make_issue(
                            CODE.too_small,
                            path,
                            "String must contain at least 1 character(s)",
                        ));
                    }
                }
                Check::Regex(re) => {
                    if !re.test(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid"));
                    }
                }
                Check::Email => {
                    if !is_valid_email(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid email"));
                    }
                }
                Check::Url => {
                    if !is_valid_url(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid url"));
                    }
                }
                Check::Uuid => {
                    if !is_valid_uuid(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid uuid"));
                    }
                }
                Check::Cuid => {
                    if !is_valid_cuid(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid cuid"));
                    }
                }
                Check::Cuid2 => {
                    if !is_valid_cuid2(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid cuid2"));
                    }
                }
                Check::Ulid => {
                    if !is_valid_ulid(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid ulid"));
                    }
                }
                Check::Datetime => {
                    if !is_valid_datetime(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid datetime"));
                    }
                }
                Check::Date => {
                    if !is_valid_date(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid date"));
                    }
                }
                Check::Time => {
                    if !is_valid_time(&s) {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid time"));
                    }
                }
                Check::Ip => {
                    if s.parse::<IpAddr>().is_err() {
                        issues.push(make_issue(CODE.invalid_string, path, "Invalid ip"));
                    }
                }
                Check::StartsWith(prefix) => {
                    if !s.starts_with(prefix.as_str()) {
                        issues.push(make_issue(
                            CODE.invalid_string,
                            path,
                            format!("Invalid input: must start with \"{prefix}\""),
                        ));
                    }
                }
                Check::EndsWith(suffix) => {
                    if !s.ends_with(suffix.as_str()) {
                        issues.push(make_issue(
                            CODE.invalid_string,
                            path,
                            format!("Invalid input: must end with \"{suffix}\""),
                        ));
                    }
                }
                Check::Includes(needle) => {
                    if !s.contains(needle.as_str()) {
                        issues.push(make_issue(
                            CODE.invalid_string,
                            path,
                            format!("Invalid input: must include \"{needle}\""),
                        ));
                    }
                }
                Check::Int | Check::Finite | Check::Safe | Check::MultipleOf(_) => {}
            }
        }

        if issues.is_empty() {
            Ok(Value::String(s))
        } else {
            Err(issues)
        }
    }

    fn validate_number(&self, input: Value, path: &[Value]) -> Result<Value, Vec<ZodIssue>> {
        let num = match &input {
            Value::Number(n) => match n.as_f64() {
                Some(f) if !f.is_nan() => f,
                _ => {
                    return Err(vec![make_issue(
                        CODE.invalid_type,
                        path,
                        "Expected number, received nan",
                    )]);
                }
            },
            other => {
                return Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected number, received {}", json_type_name(other)),
                )]);
            }
        };

        let issues = check_numeric_bounds(&self.inner.checks, num, path);
        if issues.is_empty() {
            Ok(input)
        } else {
            Err(issues)
        }
    }

    fn validate_bigint(&self, input: Value, path: &[Value]) -> Result<Value, Vec<ZodIssue>> {
        let num = match &input {
            Value::Number(n) => match n.as_f64() {
                Some(f) if f.is_finite() && f.fract() == 0.0 => f,
                _ => {
                    return Err(vec![make_issue(
                        CODE.invalid_type,
                        path,
                        "Expected bigint, received number",
                    )]);
                }
            },
            other => {
                return Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected bigint, received {}", json_type_name(other)),
                )]);
            }
        };

        let issues = check_numeric_bounds(&self.inner.checks, num, path);
        if issues.is_empty() {
            Ok(input)
        } else {
            Err(issues)
        }
    }

    fn validate_object(
        &self,
        input: Value,
        path: &[Value],
        mode: ObjectMode,
        catchall: Option<&ZodSchema>,
    ) -> Result<Value, Vec<ZodIssue>> {
        let mut map = match input {
            Value::Object(m) => m,
            other => {
                return Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected object, received {}", json_type_name(&other)),
                )]);
            }
        };

        let mut out = Map::new();
        let mut issues = Vec::new();

        let mut keys: Vec<&String> = self.shape.keys().collect();
        keys.sort();
        for key in keys {
            let field_schema = &self.shape[key];
            let mut field_path = path.to_vec();
            field_path.push(Value::String(key.clone()));
            let (raw_val, is_missing) = match map.remove(key) {
                Some(v) => (v, false),
                None => (Value::Null, true),
            };
            match field_schema.parse_internal(raw_val, &field_path, is_missing) {
                Ok((parsed, omitted)) => {
                    if !omitted {
                        out.insert(key.clone(), parsed);
                    }
                }
                Err(mut field_issues) => issues.append(&mut field_issues),
            }
        }

        if let Some(catchall_schema) = catchall {
            let mut extra_keys: Vec<String> = map.keys().cloned().collect();
            extra_keys.sort();
            for key in extra_keys {
                let val = map.remove(&key).unwrap();
                let mut field_path = path.to_vec();
                field_path.push(Value::String(key.clone()));
                match catchall_schema.parse_internal(val, &field_path, false) {
                    Ok((parsed, omitted)) => {
                        if !omitted {
                            out.insert(key, parsed);
                        }
                    }
                    Err(mut field_issues) => issues.append(&mut field_issues),
                }
            }
        } else {
            match mode {
                ObjectMode::Strip => {}
                ObjectMode::Passthrough => {
                    for (k, v) in map {
                        out.insert(k, v);
                    }
                }
                ObjectMode::Strict => {
                    if !map.is_empty() {
                        let mut unrecognized: Vec<String> =
                            map.into_iter().map(|(k, _)| k).collect();
                        unrecognized.sort();
                        let quoted = unrecognized
                            .iter()
                            .map(|k| format!("'{k}'"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        issues.push(make_issue(
                            CODE.unrecognized_keys,
                            path,
                            format!("Unrecognized key(s) in object: {quoted}"),
                        ));
                    }
                }
            }
        }

        if issues.is_empty() {
            Ok(Value::Object(out))
        } else {
            Err(issues)
        }
    }

    fn validate_array(
        &self,
        input: Value,
        path: &[Value],
        elem: &ZodSchema,
    ) -> Result<Value, Vec<ZodIssue>> {
        let items = match input {
            Value::Array(arr) => arr,
            other => {
                return Err(vec![make_issue(
                    CODE.invalid_type,
                    path,
                    format!("Expected array, received {}", json_type_name(&other)),
                )]);
            }
        };

        let len = items.len() as f64;
        let mut issues = Vec::new();
        for check in &self.inner.checks {
            match check {
                Check::Min(n) if len < *n => issues.push(make_issue(
                    CODE.too_small,
                    path,
                    format!("Array must contain at least {n} element(s)"),
                )),
                Check::Gt(n) if len <= *n => issues.push(make_issue(
                    CODE.too_small,
                    path,
                    format!("Array must contain more than {n} element(s)"),
                )),
                Check::Max(n) if len > *n => issues.push(make_issue(
                    CODE.too_big,
                    path,
                    format!("Array must contain at most {n} element(s)"),
                )),
                Check::Lt(n) if len >= *n => issues.push(make_issue(
                    CODE.too_big,
                    path,
                    format!("Array must contain fewer than {n} element(s)"),
                )),
                Check::Length(n) if len < *n => issues.push(make_issue(
                    CODE.too_small,
                    path,
                    format!("Array must contain exactly {n} element(s)"),
                )),
                Check::Length(n) if len > *n => issues.push(make_issue(
                    CODE.too_big,
                    path,
                    format!("Array must contain exactly {n} element(s)"),
                )),
                Check::NonEmpty if items.is_empty() => issues.push(make_issue(
                    CODE.too_small,
                    path,
                    "Array must contain at least 1 element(s)",
                )),
                _ => {}
            }
        }

        let mut out = Vec::with_capacity(items.len());
        for (idx, item) in items.into_iter().enumerate() {
            let mut item_path = path.to_vec();
            item_path.push(Value::from(idx));
            match elem.parse_internal(item, &item_path, false) {
                Ok((parsed, _)) => out.push(parsed),
                Err(mut item_issues) => issues.append(&mut item_issues),
            }
        }

        if issues.is_empty() {
            Ok(Value::Array(out))
        } else {
            Err(issues)
        }
    }

    fn run_post_steps(&self, mut value: Value, path: &[Value]) -> Result<Value, Vec<ZodIssue>> {
        let mut issues = Vec::new();
        for step in &self.inner.post_steps {
            match step {
                PostStep::Refine { check, message } => {
                    if !check(value.clone()) {
                        issues.push(make_issue(CODE.custom, path, message.clone()));
                    }
                }
                PostStep::SuperRefine(check) => {
                    if let Some(msg) = check(value.clone()) {
                        issues.push(make_issue(CODE.custom, path, msg));
                    }
                }
                PostStep::Transform(tf) => {
                    if !issues.is_empty() {
                        return Err(issues);
                    }
                    value = tf(value);
                }
            }
        }
        if issues.is_empty() {
            Ok(value)
        } else {
            Err(issues)
        }
    }
}

// ---------------------------------------------------------------------------
// Standalone validation helpers
// ---------------------------------------------------------------------------

fn validate_tuple(
    input: Value,
    path: &[Value],
    items: &[ZodSchema],
) -> Result<Value, Vec<ZodIssue>> {
    let arr = match input {
        Value::Array(a) => a,
        other => {
            return Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected array, received {}", json_type_name(&other)),
            )]);
        }
    };

    let mut issues = Vec::new();
    if arr.len() < items.len() {
        issues.push(make_issue(
            CODE.too_small,
            path,
            format!("Array must contain at least {} element(s)", items.len()),
        ));
    } else if arr.len() > items.len() {
        issues.push(make_issue(
            CODE.too_big,
            path,
            format!("Array must contain at most {} element(s)", items.len()),
        ));
    }

    let mut out = Vec::with_capacity(items.len());
    for (idx, (val, schema)) in arr.into_iter().zip(items.iter()).enumerate() {
        let mut item_path = path.to_vec();
        item_path.push(Value::from(idx));
        match schema.parse_internal(val, &item_path, false) {
            Ok((parsed, _)) => out.push(parsed),
            Err(mut item_issues) => issues.append(&mut item_issues),
        }
    }

    if issues.is_empty() {
        Ok(Value::Array(out))
    } else {
        Err(issues)
    }
}

fn validate_record(
    input: Value,
    path: &[Value],
    key_schema: Option<&ZodSchema>,
    value_schema: &ZodSchema,
) -> Result<Value, Vec<ZodIssue>> {
    let map = match input {
        Value::Object(m) => m,
        other => {
            return Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected object, received {}", json_type_name(&other)),
            )]);
        }
    };

    let mut out = Map::new();
    let mut issues = Vec::new();
    let mut keys: Vec<(String, Value)> = map.into_iter().collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));

    for (k, v) in keys {
        let mut entry_path = path.to_vec();
        entry_path.push(Value::String(k.clone()));
        if let Some(ks) = key_schema
            && let Err(mut key_issues) =
                ks.parse_internal(Value::String(k.clone()), &entry_path, false)
        {
            issues.append(&mut key_issues);
        }
        match value_schema.parse_internal(v, &entry_path, false) {
            Ok((parsed, _)) => {
                out.insert(k, parsed);
            }
            Err(mut val_issues) => issues.append(&mut val_issues),
        }
    }

    if issues.is_empty() {
        Ok(Value::Object(out))
    } else {
        Err(issues)
    }
}

fn validate_discriminated_union(
    input: Value,
    path: &[Value],
    discriminator: &str,
    options: &[ZodSchema],
) -> Result<Value, Vec<ZodIssue>> {
    let map = match &input {
        Value::Object(m) => m,
        other => {
            return Err(vec![make_issue(
                CODE.invalid_type,
                path,
                format!("Expected object, received {}", json_type_name(other)),
            )]);
        }
    };

    let disc_val = map.get(discriminator).cloned().unwrap_or(Value::Null);
    for opt in options {
        if let Some(disc_schema) = opt.shape.get(discriminator)
            && disc_schema
                .parse_internal(disc_val.clone(), path, !map.contains_key(discriminator))
                .is_ok()
        {
            return opt.parse_internal(input, path, false).map(|(v, _)| v);
        }
    }

    // Fallback: try all options in case an option wraps its discriminator shape.
    for opt in options {
        if let Ok((v, _)) = opt.parse_internal(input.clone(), path, false) {
            return Ok(v);
        }
    }

    Err(vec![make_issue(
        CODE.invalid_union_discriminator,
        &{
            let mut p = path.to_vec();
            p.push(Value::String(discriminator.to_string()));
            p
        },
        format!("Invalid discriminator value for '{discriminator}'"),
    )])
}

fn validate_intersection(
    input: Value,
    path: &[Value],
    is_missing_key: bool,
    left: &ZodSchema,
    right: &ZodSchema,
) -> Result<Value, Vec<ZodIssue>> {
    let left_res = left.parse_internal(input.clone(), path, is_missing_key);
    let right_res = right.parse_internal(input, path, is_missing_key);

    match (left_res, right_res) {
        (Ok((lv, _)), Ok((rv, _))) => merge_intersection_values(lv, rv).ok_or_else(|| {
            vec![make_issue(
                CODE.invalid_type,
                path,
                "Intersection results could not be merged",
            )]
        }),
        (Err(mut li), Err(mut ri)) => {
            li.append(&mut ri);
            Err(li)
        }
        (Err(li), Ok(_)) => Err(li),
        (Ok(_), Err(ri)) => Err(ri),
    }
}

fn merge_intersection_values(left: Value, right: Value) -> Option<Value> {
    if json_values_equal(&left, &right) {
        return Some(left);
    }
    match (left, right) {
        (Value::Object(mut lm), Value::Object(rm)) => {
            for (k, rv) in rm {
                if let Some(lv) = lm.remove(&k) {
                    let merged = merge_intersection_values(lv, rv)?;
                    lm.insert(k, merged);
                } else {
                    lm.insert(k, rv);
                }
            }
            Some(Value::Object(lm))
        }
        (Value::Array(la), Value::Array(ra)) if la.len() == ra.len() => {
            let mut out = Vec::with_capacity(la.len());
            for (l, r) in la.into_iter().zip(ra) {
                out.push(merge_intersection_values(l, r)?);
            }
            Some(Value::Array(out))
        }
        _ => None,
    }
}

fn check_numeric_bounds(checks: &[Check], num: f64, path: &[Value]) -> Vec<ZodIssue> {
    let mut issues = Vec::new();
    for check in checks {
        match check {
            Check::Min(n) if num < *n => issues.push(make_issue(
                CODE.too_small,
                path,
                format!("Number must be greater than or equal to {n}"),
            )),
            Check::Gt(n) if num <= *n => issues.push(make_issue(
                CODE.too_small,
                path,
                format!("Number must be greater than {n}"),
            )),
            Check::Max(n) if num > *n => issues.push(make_issue(
                CODE.too_big,
                path,
                format!("Number must be less than or equal to {n}"),
            )),
            Check::Lt(n) if num >= *n => issues.push(make_issue(
                CODE.too_big,
                path,
                format!("Number must be less than {n}"),
            )),
            Check::Int if !num.is_finite() || num.fract() != 0.0 => issues.push(make_issue(
                CODE.invalid_type,
                path,
                "Expected integer, received float",
            )),
            Check::Finite if !num.is_finite() => {
                issues.push(make_issue(CODE.not_finite, path, "Number must be finite"))
            }
            Check::Safe if num < -9_007_199_254_740_991.0 => issues.push(make_issue(
                CODE.too_small,
                path,
                "Number must be greater than or equal to -9007199254740991",
            )),
            Check::Safe if num > 9_007_199_254_740_991.0 => issues.push(make_issue(
                CODE.too_big,
                path,
                "Number must be less than or equal to 9007199254740991",
            )),
            Check::MultipleOf(step) if !is_multiple_of(num, *step) => issues.push(make_issue(
                CODE.not_multiple_of,
                path,
                format!("Number must be a multiple of {step}"),
            )),
            _ => {}
        }
    }
    issues
}

fn validate_date(input: Value, path: &[Value]) -> Result<Value, Vec<ZodIssue>> {
    match &input {
        Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => Ok(input),
        Value::String(s) if is_valid_date(s) || is_valid_datetime(s) => Ok(input),
        Value::Object(map)
            if map
                .get("epoch_ms")
                .and_then(Value::as_f64)
                .is_some_and(f64::is_finite) =>
        {
            Ok(input)
        }
        Value::String(_) => Err(vec![make_issue(CODE.invalid_date, path, "Invalid date")]),
        other => Err(vec![make_issue(
            CODE.invalid_type,
            path,
            format!("Expected date, received {}", json_type_name(other)),
        )]),
    }
}

fn apply_coercion(coerce: CoerceKind, input: Value) -> Value {
    match coerce {
        CoerceKind::String => Value::String(js_coerce_to_string(&input)),
        CoerceKind::Number => match input {
            Value::Number(_) => input,
            Value::Bool(true) => json_number(1.0),
            Value::Bool(false) | Value::Null => json_number(0.0),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    json_number(0.0)
                } else if let Ok(n) = trimmed.parse::<f64>() {
                    if n.is_finite() {
                        json_number(n)
                    } else {
                        Value::String(s)
                    }
                } else {
                    Value::String(s)
                }
            }
            other => other,
        },
        CoerceKind::Boolean => Value::Bool(js_value_truthy(&input)),
        CoerceKind::Date => match input {
            Value::Number(ref n) => match n.as_f64() {
                Some(ms) if ms.is_finite() => Value::String(JsDate::from_ms(ms).to_iso_string()),
                _ => input,
            },
            Value::String(ref s) => {
                let trimmed = s.trim();
                if let Ok(ms) = trimmed.parse::<f64>()
                    && ms.is_finite()
                {
                    Value::String(JsDate::from_ms(ms).to_iso_string())
                } else if is_valid_date(trimmed) || is_valid_datetime(trimmed) {
                    Value::String(trimmed.to_string())
                } else {
                    input
                }
            }
            Value::Bool(b) => {
                Value::String(JsDate::from_ms(if b { 1.0 } else { 0.0 }).to_iso_string())
            }
            Value::Null => Value::String(JsDate::from_ms(0.0).to_iso_string()),
            other => other,
        },
        CoerceKind::BigInt => match input {
            Value::Number(_) => input,
            Value::Bool(true) => Value::from(1i64),
            Value::Bool(false) => Value::from(0i64),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    Value::from(0i64)
                } else if let Ok(i) = trimmed.parse::<i64>() {
                    Value::from(i)
                } else {
                    Value::String(s)
                }
            }
            other => other,
        },
    }
}

fn js_coerce_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    js_coerce_to_string(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

fn json_number(n: f64) -> Value {
    serde_json::Number::from_f64(n)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn json_values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => na.as_f64() == nb.as_f64(),
        (Value::Array(aa), Value::Array(ab)) => {
            aa.len() == ab.len() && aa.iter().zip(ab).all(|(x, y)| json_values_equal(x, y))
        }
        (Value::Object(ma), Value::Object(mb)) => {
            ma.len() == mb.len()
                && ma
                    .iter()
                    .all(|(k, va)| mb.get(k).is_some_and(|vb| json_values_equal(va, vb)))
        }
        _ => a == b,
    }
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn value_as_enum_label(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn format_enum_options(options: &[String]) -> String {
    options
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn path_segment_key(seg: &Value) -> String {
    match seg {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn make_issue(code: &str, path: &[Value], message: impl Into<String>) -> ZodIssue {
    ZodIssue {
        code: code.to_string(),
        path: path.to_vec(),
        message: message.into(),
    }
}

fn is_multiple_of(val: f64, step: f64) -> bool {
    if step == 0.0 || !step.is_finite() || !val.is_finite() {
        return false;
    }
    let dec = decimal_count(val).max(decimal_count(step));
    if dec == 0 {
        return (val % step).abs() == 0.0;
    }
    let factor = 10_f64.powi(dec as i32);
    let val_scaled = (val * factor).round();
    let step_scaled = (step * factor).round();
    if step_scaled != 0.0 && val_scaled.is_finite() && step_scaled.is_finite() {
        (val_scaled % step_scaled).abs() == 0.0
    } else {
        (val % step).abs() < 1e-12
    }
}

fn decimal_count(n: f64) -> usize {
    let s = format!("{n}");
    if s.contains('e') || s.contains('E') {
        return 0;
    }
    match s.split_once('.') {
        Some((_, frac)) => frac.len(),
        None => 0,
    }
}

// ---------------------------------------------------------------------------
// String format validators
// ---------------------------------------------------------------------------

fn is_valid_email(s: &str) -> bool {
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if domain.contains('@') || local.is_empty() || domain.is_empty() {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    if !local
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
    {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
    }
    let tld = labels[labels.len() - 1];
    tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_valid_url(s: &str) -> bool {
    if s.is_empty() || s.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return false;
    }
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    let mut scheme_bytes = scheme.bytes();
    let Some(first) = scheme_bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic()
        || !scheme_bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return false;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return false;
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return false;
    }
    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((addr, remainder)) = after_open.split_once(']') else {
            return false;
        };
        if addr.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        if !remainder.is_empty() {
            return remainder.strip_prefix(':').is_some_and(is_valid_port);
        }
        return true;
    }
    if let Some((host, port)) = host_port.rsplit_once(':') {
        !host.is_empty() && is_valid_port(port)
    } else {
        !host_port.contains(' ')
    }
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_valid_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (idx, &ch) in b.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_valid_cuid(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    matches!(first, 'c' | 'C') && s.len() >= 9 && chars.all(|c| !c.is_whitespace() && c != '-')
}

fn is_valid_cuid2(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

fn is_valid_ulid(s: &str) -> bool {
    s.len() == 26
        && s.bytes().all(|b| {
            let u = b.to_ascii_uppercase();
            u.is_ascii_digit()
                || (u.is_ascii_uppercase() && !matches!(u, b'I' | b'L' | b'O' | b'U'))
        })
}

fn is_valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Some(year) = parse_ascii_u32(&b[0..4]) else {
        return false;
    };
    let Some(month) = parse_ascii_u32(&b[5..7]) else {
        return false;
    };
    let Some(day) = parse_ascii_u32(&b[8..10]) else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    day <= days_in_month(year, month)
}

fn is_valid_time(s: &str) -> bool {
    let (base, frac) = match s.split_once('.') {
        Some((b, f)) => (b, Some(f)),
        None => (s, None),
    };
    if let Some(f) = frac
        && (f.is_empty() || !f.bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let b = base.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return false;
    }
    let Some(hour) = parse_ascii_u32(&b[0..2]) else {
        return false;
    };
    let Some(minute) = parse_ascii_u32(&b[3..5]) else {
        return false;
    };
    let Some(second) = parse_ascii_u32(&b[6..8]) else {
        return false;
    };
    hour <= 23 && minute <= 59 && second <= 59
}

fn is_valid_datetime(s: &str) -> bool {
    let Some((date_part, rest)) = s.split_once('T') else {
        return false;
    };
    if !is_valid_date(date_part) {
        return false;
    }
    if let Some(time_part) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
        return is_valid_time(time_part);
    }
    if rest.len() > 6 {
        let split_at = rest.len() - 6;
        let (time_part, offset) = rest.split_at(split_at);
        let ob = offset.as_bytes();
        if matches!(ob[0], b'+' | b'-') && ob[3] == b':' {
            let valid_offset = parse_ascii_u32(&ob[1..3]).is_some_and(|h| h <= 23)
                && parse_ascii_u32(&ob[4..6]).is_some_and(|m| m <= 59);
            return valid_offset && is_valid_time(time_part);
        }
    }
    false
}

fn parse_ascii_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}
