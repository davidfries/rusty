use std::any::TypeId;
use std::fmt;

use serde::{Deserialize, Serialize};

use rusty_style::{
    CssStylesheet, NativeStyle, parse_inline_style, resolve_element_style,
    resolve_element_style_with_id,
};

/// Resolve an element's style from its HTML tag name, whitespace-separated CSS/Tailwind classes,
/// and the application's parsed stylesheet.
pub fn style_from_classes(tag: &str, classes: &str, stylesheet: &CssStylesheet) -> NativeStyle {
    let class_opt = (!classes.trim().is_empty()).then_some(classes);
    resolve_element_style(tag, class_opt, &[], Some(stylesheet)).0
}

/// Resolve an element's style from its HTML tag name, optional `id` attribute,
/// whitespace-separated CSS/Tailwind classes, and the application's parsed stylesheet.
pub fn style_from_classes_with_id(
    tag: &str,
    id: Option<&str>,
    classes: &str,
    stylesheet: &CssStylesheet,
) -> NativeStyle {
    let class_opt = (!classes.trim().is_empty()).then_some(classes);
    resolve_element_style_with_id(tag, id, class_opt, &[], Some(stylesheet)).0
}

/// Join optional class name fragments, trimming whitespace and dropping empty or `None` entries.
pub fn clsx<S: AsRef<str>>(parts: &[Option<S>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|s| s.as_ref().trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Join class name strings, trimming whitespace and dropping empty entries.
pub fn join_classes(parts: &[String]) -> String {
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Join class names whose associated boolean condition is `true`.
pub fn clsx_map(entries: &[(&str, bool)]) -> String {
    entries
        .iter()
        .filter(|(_, active)| *active)
        .map(|(cls, _)| cls.trim())
        .filter(|cls| !cls.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse a single CSS property/value pair and merge it into `style`.
pub fn apply_dynamic_style(style: &mut NativeStyle, prop: &str, value: &str) {
    let (parsed, _) = parse_inline_style(&[(prop.to_string(), value.to_string())]);
    *style = style.merge(&parsed);
}

/// Parse a list of CSS property/value pairs and merge them over `base`.
pub fn merge_dynamic_style(mut base: NativeStyle, entries: &[(&str, String)]) -> NativeStyle {
    if entries.is_empty() {
        return base;
    }
    let owned: Vec<(String, String)> = entries
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect();
    let (parsed, _) = parse_inline_style(&owned);
    base = base.merge(&parsed);
    base
}

/// Approximate JavaScript's `typeof` operator for common static Rust types and `serde_json::Value`.
pub fn js_typeof<T: 'static>(val: &T) -> String {
    if let Some(json) = (val as &dyn std::any::Any).downcast_ref::<serde_json::Value>() {
        let kind = match json {
            serde_json::Value::Null => "undefined",
            serde_json::Value::Bool(_) => "boolean",
            serde_json::Value::Number(_) => "number",
            serde_json::Value::String(_) => "string",
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => "object",
        };
        return kind.to_string();
    }
    if let Some(opt_str) = (val as &dyn std::any::Any).downcast_ref::<Option<String>>() {
        return if opt_str.is_some() {
            "string"
        } else {
            "undefined"
        }
        .to_string();
    }
    if let Some(opt_num) = (val as &dyn std::any::Any).downcast_ref::<Option<f64>>() {
        return if opt_num.is_some() {
            "number"
        } else {
            "undefined"
        }
        .to_string();
    }
    if let Some(opt_bool) = (val as &dyn std::any::Any).downcast_ref::<Option<bool>>() {
        return if opt_bool.is_some() {
            "boolean"
        } else {
            "undefined"
        }
        .to_string();
    }
    let tid = TypeId::of::<T>();
    let kind = if tid == TypeId::of::<String>() || tid == TypeId::of::<&'static str>() {
        "string"
    } else if tid == TypeId::of::<f64>()
        || tid == TypeId::of::<f32>()
        || tid == TypeId::of::<i64>()
        || tid == TypeId::of::<i32>()
        || tid == TypeId::of::<usize>()
        || tid == TypeId::of::<u64>()
        || tid == TypeId::of::<u32>()
    {
        "number"
    } else if tid == TypeId::of::<bool>() {
        "boolean"
    } else if tid == TypeId::of::<()>() {
        "undefined"
    } else {
        "object"
    };
    kind.to_string()
}

/// Lightweight JavaScript-compatible error type carrying a message string.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JsError {
    pub message: String,
}

impl JsError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn status(&self) -> f64 {
        0.0
    }

    pub fn detail(&self) -> String {
        String::new()
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<JsError> for String {
    /// JS `String(error)` shape: the error message.
    fn from(err: JsError) -> Self {
        err.message
    }
}

impl std::error::Error for JsError {}

impl From<String> for JsError {
    fn from(message: String) -> Self {
        Self { message }
    }
}

impl From<&str> for JsError {
    fn from(message: &str) -> Self {
        Self {
            message: message.to_string(),
        }
    }
}

impl From<anyhow::Error> for JsError {
    fn from(err: anyhow::Error) -> Self {
        Self {
            message: err.to_string(),
        }
    }
}

/// Placeholder helper emitted for browser-only APIs (e.g. `window`, `document`, `localStorage`)
/// that have no direct native equivalent. Returns `None` without panicking.
pub fn unsupported_browser_api(_api: &str) -> Option<String> {
    None
}
