use std::collections::BTreeMap;

use crate::css::{apply_css_property, resolve_css_vars};
use crate::types::NativeStyle;

/// Parse React inline style entries (camelCase keys, bare numeric lengths in px).
pub fn parse_inline_style(entries: &[(String, String)]) -> (NativeStyle, Vec<String>) {
    let mut style = NativeStyle::new();
    let mut warnings = Vec::new();

    for (raw_key, raw_val) in entries {
        let kebab = camel_to_kebab(raw_key.trim());
        let val = normalize_inline_value(&kebab, raw_val.trim());

        if !apply_css_property(&mut style, &kebab, &val) {
            warnings.push(format!(
                "unsupported inline style property or value: {}: {}",
                raw_key.trim(),
                raw_val.trim()
            ));
        }
    }

    (style, warnings)
}

/// Parse React inline style entries while resolving CSS custom properties (`var(--...)`).
/// Custom property declarations (`--*`) in `entries` are collected first without warning
/// and override entries from `vars`.
pub fn parse_inline_style_with_vars(
    entries: &[(String, String)],
    vars: &BTreeMap<String, String>,
) -> (NativeStyle, Vec<String>) {
    let mut merged_vars = vars.clone();
    for (raw_key, raw_val) in entries {
        let key = raw_key.trim();
        if key.starts_with("--") {
            merged_vars.insert(key.to_string(), raw_val.trim().to_string());
        }
    }

    let mut style = NativeStyle::new();
    let mut warnings = Vec::new();

    for (raw_key, raw_val) in entries {
        let key = raw_key.trim();
        if key.starts_with("--") {
            continue;
        }
        let kebab = camel_to_kebab(key);
        let raw_trimmed = raw_val.trim();
        let resolved = resolve_css_vars(raw_trimmed, &merged_vars, 0);
        let val = normalize_inline_value(&kebab, resolved.trim());

        if !apply_css_property(&mut style, &kebab, &val) {
            warnings.push(format!(
                "unsupported inline style property or value: {}: {}",
                key, raw_trimmed
            ));
        }
    }

    (style, warnings)
}

fn camel_to_kebab(key: &str) -> String {
    if key.starts_with("--") {
        return key.to_string();
    }

    let vendor_prefix = ["Webkit", "Moz", "Ms", "O"].iter().any(|prefix| {
        key.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|ch| ch.is_ascii_uppercase())
    });

    let mut out = String::with_capacity(key.len() + 5);
    if vendor_prefix {
        out.push('-');
    }
    for ch in key.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn normalize_inline_value(kebab_prop: &str, value: &str) -> String {
    if !is_unitless_property(kebab_prop)
        && let Ok(num) = value.parse::<f32>()
        && num.is_finite()
    {
        return format!("{value}px");
    }
    value.to_string()
}

fn is_unitless_property(kebab: &str) -> bool {
    matches!(
        kebab,
        "opacity"
            | "flex-grow"
            | "flex-shrink"
            | "flex"
            | "font-weight"
            | "line-height"
            | "z-index"
            | "order"
            | "grid-row"
            | "grid-column"
            | "column-count"
            | "tab-size"
            | "fill-opacity"
            | "stroke-opacity"
            | "stroke-width"
            | "animation-iteration-count"
            | "-webkit-line-clamp"
    )
}
