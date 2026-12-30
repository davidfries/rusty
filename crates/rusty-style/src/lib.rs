pub mod colors;
pub mod css;
pub mod defaults;
pub mod inline;
pub mod tailwind;
pub mod types;

pub use colors::{parse_color, tailwind_color};
pub use css::{
    apply_css_property, extract_css_variables, parse_css, parse_css_with_vars, parse_dimension,
};
pub use defaults::default_tag_style;
pub use inline::{parse_inline_style, parse_inline_style_with_vars};
use tailwind::GradientBuilder;
pub use tailwind::{parse_tailwind_class, parse_tailwind_classes};
pub use types::*;

/// Resolve the final style for an element by cascading:
/// 1. `default_tag_style(tag)`
/// 2. `stylesheet.tags[tag]`
/// 3. For each class token: `stylesheet.classes[token]` if present, else `parse_tailwind_class(token)`
///    (with Tailwind gradient tokens assembled into `background_gradient`)
/// 4. `stylesheet.ids[id]`
/// 5. `parse_inline_style(inline_entries)`
///
/// Only records an unknown-class warning if a class is in neither `stylesheet.classes` nor Tailwind.
pub fn resolve_element_style_with_id(
    tag: &str,
    id: Option<&str>,
    class_name: Option<&str>,
    inline_entries: &[(String, String)],
    stylesheet: Option<&CssStylesheet>,
) -> (NativeStyle, Vec<String>) {
    let mut style = default_tag_style(tag);
    let mut warnings = Vec::new();

    if let Some(sheet) = stylesheet
        && let Some(tag_style) = sheet.tags.get(&tag.trim().to_ascii_lowercase())
    {
        style = style.merge(tag_style);
    }

    if let Some(classes) = class_name {
        let mut grad = GradientBuilder::default();
        for token in classes.split_whitespace() {
            if let Some(sheet) = stylesheet
                && let Some(cls_style) = sheet.classes.get(token)
            {
                style = style.merge(cls_style);
            } else if grad.consume(token) {
                continue;
            } else if let Some(tw_style) = parse_tailwind_class(token) {
                style = style.merge(&tw_style);
            } else {
                warnings.push(format!("unknown class: {token}"));
            }
        }
        grad.apply_to(&mut style);
    }

    if let Some(raw_id) = id
        && let Some(sheet) = stylesheet
    {
        let clean_id = raw_id.trim().strip_prefix('#').unwrap_or(raw_id.trim());
        if let Some(id_style) = sheet.ids.get(clean_id) {
            style = style.merge(id_style);
        }
    }

    if !inline_entries.is_empty() {
        let (inline_style, inline_warnings) = match stylesheet {
            Some(sheet) => parse_inline_style_with_vars(inline_entries, &sheet.variables),
            None => {
                parse_inline_style_with_vars(inline_entries, &std::collections::BTreeMap::new())
            }
        };
        style = style.merge(&inline_style);
        warnings.extend(inline_warnings);
    }

    (style, warnings)
}

/// Resolve the final style for an element without an `id` attribute.
pub fn resolve_element_style(
    tag: &str,
    class_name: Option<&str>,
    inline_entries: &[(String, String)],
    stylesheet: Option<&CssStylesheet>,
) -> (NativeStyle, Vec<String>) {
    resolve_element_style_with_id(tag, None, class_name, inline_entries, stylesheet)
}
