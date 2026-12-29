use rusty_style::{CssStylesheet, NativeStyle, resolve_element_style};

/// Resolve an element's style from its HTML tag name, whitespace-separated CSS/Tailwind classes,
/// and the application's parsed stylesheet.
pub fn style_from_classes(tag: &str, classes: &str, stylesheet: &CssStylesheet) -> NativeStyle {
    let class_opt = (!classes.trim().is_empty()).then_some(classes);
    resolve_element_style(tag, class_opt, &[], Some(stylesheet)).0
}

/// Placeholder helper emitted for browser-only APIs (e.g. `window`, `document`, `localStorage`)
/// that have no direct native equivalent. Returns `None` without panicking.
pub fn unsupported_browser_api(_api: &str) -> Option<String> {
    None
}
