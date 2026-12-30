use rusty_style::{
    AlignItems, AlignSelf, BorderRadii, BorderStyle, BorderWidths, BoxShadow, Breakpoint, Color,
    CssStylesheet, Cursor, Dimension, Display, Edges, FlexDirection, FlexWrap, FontFamily,
    FontVariantNumeric, FontWeight, GradientStop, GridTrack, JustifyContent, LinearGradient,
    NativeStyle, ObjectFit, Overflow, PointerEvents, Position, RadialGradient, TextAlign,
    TextTransform, TouchAction, Transform2D, Visibility, WhiteSpace,
};

use crate::util::{format_f32, rust_raw_string};

/// Emit a compact, readable Rust `NativeStyle { ... ..NativeStyle::default() }` expression.
pub fn emit_style_expr(style: &NativeStyle) -> String {
    if style.is_default() {
        return "NativeStyle::default()".to_string();
    }

    let mut fields: Vec<String> = Vec::new();

    if let Some(v) = style.display {
        fields.push(format!("display: Some({})", emit_display(v)));
    }
    if let Some(v) = style.flex_direction {
        fields.push(format!("flex_direction: Some({})", emit_flex_direction(v)));
    }
    if let Some(v) = style.flex_wrap {
        fields.push(format!("flex_wrap: Some({})", emit_flex_wrap(v)));
    }
    if let Some(v) = style.justify_content {
        fields.push(format!(
            "justify_content: Some({})",
            emit_justify_content(v)
        ));
    }
    if let Some(v) = style.align_items {
        fields.push(format!("align_items: Some({})", emit_align_items(v)));
    }
    if let Some(v) = style.align_self {
        fields.push(format!("align_self: Some({})", emit_align_self(v)));
    }
    if let Some(v) = style.flex_grow {
        fields.push(format!("flex_grow: Some({})", format_f32(v)));
    }
    if let Some(v) = style.flex_shrink {
        fields.push(format!("flex_shrink: Some({})", format_f32(v)));
    }
    if let Some(v) = style.flex_basis {
        fields.push(format!("flex_basis: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.gap {
        fields.push(format!("gap: Some({})", format_f32(v)));
    }
    if let Some(v) = style.row_gap {
        fields.push(format!("row_gap: Some({})", format_f32(v)));
    }
    if let Some(v) = style.column_gap {
        fields.push(format!("column_gap: Some({})", format_f32(v)));
    }
    if let Some(v) = style.grid_columns {
        fields.push(format!("grid_columns: Some({v}_u16)"));
    }
    if let Some(v) = style.grid_rows {
        fields.push(format!("grid_rows: Some({v}_u16)"));
    }
    if let Some(ref tracks) = style.grid_template_columns {
        fields.push(format!(
            "grid_template_columns: Some(vec![{}])",
            tracks
                .iter()
                .map(|t| emit_grid_track(*t))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(ref tracks) = style.grid_template_rows {
        fields.push(format!(
            "grid_template_rows: Some(vec![{}])",
            tracks
                .iter()
                .map(|t| emit_grid_track(*t))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(v) = style.grid_column_span {
        fields.push(format!("grid_column_span: Some({v}_u16)"));
    }
    if let Some(v) = style.grid_row_span {
        fields.push(format!("grid_row_span: Some({v}_u16)"));
    }
    if let Some(v) = style.justify_items {
        fields.push(format!("justify_items: Some({})", emit_align_items(v)));
    }
    if let Some(v) = style.justify_self {
        fields.push(format!("justify_self: Some({})", emit_align_self(v)));
    }
    if let Some(v) = style.aspect_ratio {
        fields.push(format!("aspect_ratio: Some({})", format_f32(v)));
    }
    if let Some(v) = style.order {
        fields.push(format!("order: Some({v}_i32)"));
    }
    if let Some(v) = style.z_index {
        fields.push(format!("z_index: Some({v}_i32)"));
    }
    if let Some(v) = style.position {
        fields.push(format!("position: Some({})", emit_position(v)));
    }
    if !style.inset.is_empty() {
        fields.push(format!("inset: {}", emit_edges(&style.inset)));
    }

    if let Some(v) = style.width {
        fields.push(format!("width: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.height {
        fields.push(format!("height: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.min_width {
        fields.push(format!("min_width: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.max_width {
        fields.push(format!("max_width: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.min_height {
        fields.push(format!("min_height: Some({})", emit_dimension(v)));
    }
    if let Some(v) = style.max_height {
        fields.push(format!("max_height: Some({})", emit_dimension(v)));
    }
    if !style.padding.is_empty() {
        fields.push(format!("padding: {}", emit_edges(&style.padding)));
    }
    if !style.margin.is_empty() {
        fields.push(format!("margin: {}", emit_edges(&style.margin)));
    }
    if let Some(v) = style.overflow_x {
        fields.push(format!("overflow_x: Some({})", emit_overflow(v)));
    }
    if let Some(v) = style.overflow_y {
        fields.push(format!("overflow_y: Some({})", emit_overflow(v)));
    }

    if let Some(v) = style.background_color {
        fields.push(format!("background_color: Some({})", emit_color(v)));
    }
    if let Some(ref grad) = style.background_gradient {
        fields.push(format!(
            "background_gradient: Some({})",
            emit_linear_gradient(grad)
        ));
    }
    if let Some(ref grad) = style.background_radial_gradient {
        fields.push(format!(
            "background_radial_gradient: Some({})",
            emit_radial_gradient(grad)
        ));
    }
    if let Some(v) = style.color {
        fields.push(format!("color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.border_width {
        fields.push(format!("border_width: Some({})", format_f32(v)));
    }
    if !style.border_widths.is_empty() {
        fields.push(format!(
            "border_widths: {}",
            emit_border_widths(&style.border_widths)
        ));
    }
    if let Some(v) = style.border_style {
        fields.push(format!("border_style: Some({})", emit_border_style(v)));
    }
    if let Some(v) = style.border_color {
        fields.push(format!("border_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.border_radius {
        fields.push(format!("border_radius: Some({})", format_f32(v)));
    }
    if !style.border_radii.is_empty() {
        fields.push(format!(
            "border_radii: {}",
            emit_border_radii(&style.border_radii)
        ));
    }
    if let Some(v) = style.ring_width {
        fields.push(format!("ring_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.ring_color {
        fields.push(format!("ring_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.ring_offset_width {
        fields.push(format!("ring_offset_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.ring_offset_color {
        fields.push(format!("ring_offset_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.divide_x_width {
        fields.push(format!("divide_x_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.divide_y_width {
        fields.push(format!("divide_y_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.divide_color {
        fields.push(format!("divide_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.outline_width {
        fields.push(format!("outline_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.outline_color {
        fields.push(format!("outline_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.outline_offset {
        fields.push(format!("outline_offset: Some({})", format_f32(v)));
    }
    if !style.transform.is_empty() {
        fields.push(format!("transform: {}", emit_transform(&style.transform)));
    }
    if let Some(v) = style.visibility {
        fields.push(format!("visibility: Some({})", emit_visibility(v)));
    }
    if let Some(v) = style.pointer_events {
        fields.push(format!("pointer_events: Some({})", emit_pointer_events(v)));
    }
    if let Some(v) = style.touch_action {
        fields.push(format!("touch_action: Some({})", emit_touch_action(v)));
    }
    if let Some(v) = style.object_fit {
        fields.push(format!("object_fit: Some({})", emit_object_fit(v)));
    }
    if let Some(v) = style.opacity {
        fields.push(format!("opacity: Some({})", format_f32(v)));
    }
    if let Some(v) = style.backdrop_blur {
        fields.push(format!("backdrop_blur: Some({})", format_f32(v)));
    }
    if let Some(v) = style.box_shadow {
        fields.push(format!("box_shadow: Some({})", emit_box_shadow(v)));
    }
    if !style.box_shadows.is_empty() {
        let shadows = style
            .box_shadows
            .iter()
            .copied()
            .map(emit_box_shadow)
            .collect::<Vec<_>>()
            .join(", ");
        fields.push(format!("box_shadows: vec![{shadows}]"));
    }
    if let Some(v) = style.cursor {
        fields.push(format!("cursor: Some({})", emit_cursor(v)));
    }

    if let Some(v) = style.font_size {
        fields.push(format!("font_size: Some({})", format_f32(v)));
    }
    if let Some(v) = style.font_weight {
        fields.push(format!("font_weight: Some({})", emit_font_weight(v)));
    }
    if let Some(ref v) = style.font_family {
        fields.push(format!("font_family: Some({})", emit_font_family(v)));
    }
    if let Some(v) = style.font_italic {
        fields.push(format!("font_italic: Some({v})"));
    }
    if let Some(v) = style.font_variant_numeric {
        fields.push(format!(
            "font_variant_numeric: Some({})",
            emit_font_variant_numeric(v)
        ));
    }
    if let Some(v) = style.line_height {
        fields.push(format!("line_height: Some({})", format_f32(v)));
    }
    if let Some(v) = style.text_align {
        fields.push(format!("text_align: Some({})", emit_text_align(v)));
    }
    if let Some(v) = style.letter_spacing {
        fields.push(format!("letter_spacing: Some({})", format_f32(v)));
    }
    if let Some(v) = style.text_transform {
        fields.push(format!("text_transform: Some({})", emit_text_transform(v)));
    }
    if let Some(v) = style.white_space {
        fields.push(format!("white_space: Some({})", emit_white_space(v)));
    }
    if let Some(v) = style.text_overflow_ellipsis {
        fields.push(format!("text_overflow_ellipsis: Some({v})"));
    }
    if let Some(v) = style.line_clamp {
        fields.push(format!("line_clamp: Some({v}_u16)"));
    }
    if let Some(v) = style.text_decoration_line_through {
        fields.push(format!("text_decoration_line_through: Some({v})"));
    }
    if let Some(v) = style.text_decoration_underline {
        fields.push(format!("text_decoration_underline: Some({v})"));
    }
    if let Some(v) = style.text_decoration_overline {
        fields.push(format!("text_decoration_overline: Some({v})"));
    }

    if let Some(v) = style.group {
        fields.push(format!("group: Some({v})"));
    }
    if let Some(hover) = &style.hover {
        fields.push(format!("hover: Some(Box::new({}))", emit_style_expr(hover)));
    }
    if let Some(group_hover) = &style.group_hover {
        fields.push(format!(
            "group_hover: Some(Box::new({}))",
            emit_style_expr(group_hover)
        ));
    }
    if let Some(focus) = &style.focus {
        fields.push(format!("focus: Some(Box::new({}))", emit_style_expr(focus)));
    }
    if let Some(active) = &style.active {
        fields.push(format!(
            "active: Some(Box::new({}))",
            emit_style_expr(active)
        ));
    }
    if let Some(disabled) = &style.disabled {
        fields.push(format!(
            "disabled: Some(Box::new({}))",
            emit_style_expr(disabled)
        ));
    }
    if let Some(first_child) = &style.first_child {
        fields.push(format!(
            "first_child: Some(Box::new({}))",
            emit_style_expr(first_child)
        ));
    }
    if let Some(last_child) = &style.last_child {
        fields.push(format!(
            "last_child: Some(Box::new({}))",
            emit_style_expr(last_child)
        ));
    }
    if let Some(odd_child) = &style.odd_child {
        fields.push(format!(
            "odd_child: Some(Box::new({}))",
            emit_style_expr(odd_child)
        ));
    }
    if let Some(even_child) = &style.even_child {
        fields.push(format!(
            "even_child: Some(Box::new({}))",
            emit_style_expr(even_child)
        ));
    }
    if !style.responsive.is_empty() {
        let entries = style
            .responsive
            .iter()
            .map(|(bp, st)| format!("({}, {})", emit_breakpoint(*bp), emit_style_expr(st)))
            .collect::<Vec<_>>()
            .join(", ");
        fields.push(format!(
            "responsive: std::collections::BTreeMap::from([{entries}])"
        ));
    }

    format!(
        "NativeStyle {{ {}, ..NativeStyle::default() }}",
        fields.join(", ")
    )
}

fn is_stylesheet_empty(stylesheet: &CssStylesheet) -> bool {
    stylesheet.classes.is_empty()
        && stylesheet.tags.is_empty()
        && stylesheet.ids.is_empty()
        && stylesheet.rules.is_empty()
        && stylesheet.variables.is_empty()
        && stylesheet.warnings.is_empty()
}

/// Serialize a non-empty `CssStylesheet` to compact single-line JSON for asset embedding.
pub fn emit_styles_json(stylesheet: &CssStylesheet) -> anyhow::Result<Option<String>> {
    if is_stylesheet_empty(stylesheet) {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(stylesheet)?))
}

/// Emit `src/styles.rs` loading `../assets/stylesheet.json` via `include_str!`.
pub fn emit_styles_rs_from_asset(has_asset: bool) -> String {
    if !has_asset {
        return "use rusty_runtime::prelude::*;\n\npub fn app_stylesheet() -> CssStylesheet {\n    CssStylesheet::default()\n}\n"
            .to_string();
    }

    "use rusty_runtime::prelude::*;\n\nconst STYLESHEET_JSON: &str = include_str!(\"../assets/stylesheet.json\");\n\npub fn app_stylesheet() -> CssStylesheet {\n    serde_json::from_str(STYLESHEET_JSON).unwrap_or_default()\n}\n"
        .to_string()
}

/// Emit `src/styles.rs` embedding the parsed `CssStylesheet` losslessly via compact JSON.
pub fn emit_styles_rs(stylesheet: &CssStylesheet) -> anyhow::Result<String> {
    let Some(json) = emit_styles_json(stylesheet)? else {
        return Ok(emit_styles_rs_from_asset(false));
    };

    let raw = rust_raw_string(&json);
    Ok(format!(
        "use rusty_runtime::prelude::*;\n\npub fn app_stylesheet() -> CssStylesheet {{\n    serde_json::from_str({raw}).unwrap_or_default()\n}}\n"
    ))
}

/// Return `true` if the `dynamic_style_field` fast path casts `expr` directly to `f32`.
pub fn dynamic_style_field_expects_number(prop: &str) -> bool {
    matches!(
        prop,
        "opacity"
            | "backdropBlur"
            | "backdrop-blur"
            | "borderRadius"
            | "border-radius"
            | "borderWidth"
            | "border-width"
            | "fontSize"
            | "font-size"
            | "lineHeight"
            | "line-height"
            | "letterSpacing"
            | "letter-spacing"
            | "gap"
            | "rowGap"
            | "row-gap"
            | "columnGap"
            | "column-gap"
            | "flexGrow"
            | "flex-grow"
            | "flexShrink"
            | "flex-shrink"
            | "width"
            | "height"
            | "minWidth"
            | "min-width"
            | "maxWidth"
            | "max-width"
            | "minHeight"
            | "min-height"
            | "maxHeight"
            | "max-height"
    )
}

/// Map a simple React dynamic inline style entry `(camelCaseProp, expr)` onto a `NativeStyle` field.
pub fn dynamic_style_field(prop: &str, expr: &str) -> Option<String> {
    match prop {
        "opacity" => Some(format!("opacity: Some(({expr}) as f32)")),
        "backdropBlur" | "backdrop-blur" => Some(format!("backdrop_blur: Some(({expr}) as f32)")),
        "backdropFilter"
        | "backdrop-filter"
        | "WebkitBackdropFilter"
        | "-webkit-backdrop-filter" => Some(format!(
            "backdrop_blur: {{ let __bf = format!(\"{{}}\", {expr}).to_ascii_lowercase(); __bf.find(\"blur(\").and_then(|__i| {{ let __r = &__bf[__i + 5..]; let __e = __r.find(')')?; __r[..__e].trim().strip_suffix(\"px\").and_then(|__v| __v.trim().parse::<f32>().ok()) }}) }}"
        )),
        "fontVariantNumeric" | "font-variant-numeric" => Some(format!(
            "font_variant_numeric: match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"normal\" => Some(FontVariantNumeric::Normal), \"tabular-nums\" => Some(FontVariantNumeric::TabularNums), \"slashed-zero\" => Some(FontVariantNumeric::SlashedZero), \"ordinal\" => Some(FontVariantNumeric::Ordinal), \"proportional-nums\" => Some(FontVariantNumeric::ProportionalNums), _ => None }}"
        )),
        "touchAction" | "touch-action" => Some(format!(
            "touch_action: match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"auto\" => Some(TouchAction::Auto), \"none\" => Some(TouchAction::None), \"pan-x\" | \"pan-left\" | \"pan-right\" => Some(TouchAction::PanX), \"pan-y\" | \"pan-up\" | \"pan-down\" => Some(TouchAction::PanY), \"manipulation\" => Some(TouchAction::Manipulation), \"pinch-zoom\" => Some(TouchAction::PinchZoom), _ => None }}"
        )),
        "borderRadius" | "border-radius" => Some(format!("border_radius: Some(({expr}) as f32)")),
        "borderWidth" | "border-width" => Some(format!("border_width: Some(({expr}) as f32)")),
        "fontSize" | "font-size" => Some(format!("font_size: Some(({expr}) as f32)")),
        "lineHeight" | "line-height" => Some(format!("line_height: Some(({expr}) as f32)")),
        "letterSpacing" | "letter-spacing" => {
            Some(format!("letter_spacing: Some(({expr}) as f32)"))
        }
        "gap" => Some(format!("gap: Some(({expr}) as f32)")),
        "rowGap" | "row-gap" => Some(format!("row_gap: Some(({expr}) as f32)")),
        "columnGap" | "column-gap" => Some(format!("column_gap: Some(({expr}) as f32)")),
        "flexGrow" | "flex-grow" => Some(format!("flex_grow: Some(({expr}) as f32)")),
        "flexShrink" | "flex-shrink" => Some(format!("flex_shrink: Some(({expr}) as f32)")),
        "width" => Some(format!("width: Some(Dimension::Px(({expr}) as f32))")),
        "height" => Some(format!("height: Some(Dimension::Px(({expr}) as f32))")),
        "minWidth" | "min-width" => {
            Some(format!("min_width: Some(Dimension::Px(({expr}) as f32))"))
        }
        "maxWidth" | "max-width" => {
            Some(format!("max_width: Some(Dimension::Px(({expr}) as f32))"))
        }
        "minHeight" | "min-height" => {
            Some(format!("min_height: Some(Dimension::Px(({expr}) as f32))"))
        }
        "maxHeight" | "max-height" => {
            Some(format!("max_height: Some(Dimension::Px(({expr}) as f32))"))
        }
        "color" => Some(format!("color: parse_color(&format!(\"{{}}\", {expr}))")),
        "backgroundColor" | "background-color" => Some(format!(
            "background_color: parse_color(&format!(\"{{}}\", {expr}))"
        )),
        "borderColor" | "border-color" => Some(format!(
            "border_color: parse_color(&format!(\"{{}}\", {expr}))"
        )),
        "fontWeight" | "font-weight" => Some(format!(
            "font_weight: match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"normal\" | \"400\" => Some(FontWeight::Normal), \"medium\" | \"500\" => Some(FontWeight::Medium), \"semibold\" | \"600\" => Some(FontWeight::SemiBold), \"bold\" | \"700\" => Some(FontWeight::Bold), other => other.parse::<u16>().ok().map(FontWeight::Custom) }}"
        )),
        "display" => Some(format!(
            "display: match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"flex\" => Some(Display::Flex), \"grid\" => Some(Display::Grid), \"block\" => Some(Display::Block), \"inline\" => Some(Display::Inline), \"none\" => Some(Display::None), _ => None }}"
        )),
        "cursor" => Some(format!(
            "cursor: match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"default\" => Some(Cursor::Default), \"pointer\" => Some(Cursor::Pointer), \"text\" => Some(Cursor::Text), \"not-allowed\" => Some(Cursor::NotAllowed), _ => None }}"
        )),
        "overflow" => {
            let overflow_expr = overflow_match_expr(expr);
            Some(format!(
                "overflow_x: {overflow_expr}, overflow_y: {overflow_expr}"
            ))
        }
        "overflowX" | "overflow-x" => Some(format!("overflow_x: {}", overflow_match_expr(expr))),
        "overflowY" | "overflow-y" => Some(format!("overflow_y: {}", overflow_match_expr(expr))),
        "textDecoration" | "text-decoration" => Some(format!(
            "text_decoration_line_through: Some(format!(\"{{}}\", {expr}).contains(\"line-through\")), text_decoration_underline: Some(format!(\"{{}}\", {expr}).contains(\"underline\"))"
        )),
        _ => None,
    }
}

fn overflow_match_expr(expr: &str) -> String {
    format!(
        "match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"visible\" => Some(Overflow::Visible), \"hidden\" => Some(Overflow::Hidden), \"scroll\" => Some(Overflow::Scroll), \"auto\" => Some(Overflow::Auto), \"clip\" => Some(Overflow::Clip), _ => None }}"
    )
}

pub(crate) fn emit_color(c: Color) -> String {
    if c.a == 255 {
        format!("Color::rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        format!("Color::rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a)
    }
}

fn emit_dimension(d: Dimension) -> String {
    match d {
        Dimension::Auto => "Dimension::Auto".to_string(),
        Dimension::Px(v) => format!("Dimension::Px({})", format_f32(v)),
        Dimension::Percent(v) => format!("Dimension::Percent({})", format_f32(v)),
        Dimension::Vw(v) => format!("Dimension::Vw({})", format_f32(v)),
        Dimension::Vh(v) => format!("Dimension::Vh({})", format_f32(v)),
    }
}

fn emit_edges(e: &Edges) -> String {
    if let (Some(t), Some(r), Some(b), Some(l)) = (e.top, e.right, e.bottom, e.left) {
        if t == r && r == b && b == l {
            return format!("Edges::all({})", emit_dimension(t));
        }
        if t == b && l == r {
            return format!("Edges::xy({}, {})", emit_dimension(l), emit_dimension(t));
        }
    }

    let mut parts = Vec::new();
    if let Some(t) = e.top {
        parts.push(format!("top: Some({})", emit_dimension(t)));
    }
    if let Some(r) = e.right {
        parts.push(format!("right: Some({})", emit_dimension(r)));
    }
    if let Some(b) = e.bottom {
        parts.push(format!("bottom: Some({})", emit_dimension(b)));
    }
    if let Some(l) = e.left {
        parts.push(format!("left: Some({})", emit_dimension(l)));
    }
    format!("Edges {{ {}, ..Edges::default() }}", parts.join(", "))
}

fn emit_display(d: Display) -> &'static str {
    match d {
        Display::Flex => "Display::Flex",
        Display::Grid => "Display::Grid",
        Display::Block => "Display::Block",
        Display::Inline => "Display::Inline",
        Display::None => "Display::None",
    }
}

fn emit_flex_direction(v: FlexDirection) -> &'static str {
    match v {
        FlexDirection::Row => "FlexDirection::Row",
        FlexDirection::Column => "FlexDirection::Column",
        FlexDirection::RowReverse => "FlexDirection::RowReverse",
        FlexDirection::ColumnReverse => "FlexDirection::ColumnReverse",
    }
}

fn emit_flex_wrap(v: FlexWrap) -> &'static str {
    match v {
        FlexWrap::NoWrap => "FlexWrap::NoWrap",
        FlexWrap::Wrap => "FlexWrap::Wrap",
        FlexWrap::WrapReverse => "FlexWrap::WrapReverse",
    }
}

fn emit_justify_content(v: JustifyContent) -> &'static str {
    match v {
        JustifyContent::FlexStart => "JustifyContent::FlexStart",
        JustifyContent::FlexEnd => "JustifyContent::FlexEnd",
        JustifyContent::Center => "JustifyContent::Center",
        JustifyContent::SpaceBetween => "JustifyContent::SpaceBetween",
        JustifyContent::SpaceAround => "JustifyContent::SpaceAround",
        JustifyContent::SpaceEvenly => "JustifyContent::SpaceEvenly",
    }
}

fn emit_align_items(v: AlignItems) -> &'static str {
    match v {
        AlignItems::Stretch => "AlignItems::Stretch",
        AlignItems::FlexStart => "AlignItems::FlexStart",
        AlignItems::FlexEnd => "AlignItems::FlexEnd",
        AlignItems::Center => "AlignItems::Center",
        AlignItems::Baseline => "AlignItems::Baseline",
    }
}

fn emit_align_self(v: AlignSelf) -> &'static str {
    match v {
        AlignSelf::Auto => "AlignSelf::Auto",
        AlignSelf::Stretch => "AlignSelf::Stretch",
        AlignSelf::FlexStart => "AlignSelf::FlexStart",
        AlignSelf::FlexEnd => "AlignSelf::FlexEnd",
        AlignSelf::Center => "AlignSelf::Center",
        AlignSelf::Baseline => "AlignSelf::Baseline",
    }
}

fn emit_position(v: Position) -> &'static str {
    match v {
        Position::Relative => "Position::Relative",
        Position::Absolute => "Position::Absolute",
        Position::Fixed => "Position::Fixed",
        Position::Sticky => "Position::Sticky",
    }
}

fn emit_overflow(v: Overflow) -> &'static str {
    match v {
        Overflow::Visible => "Overflow::Visible",
        Overflow::Hidden => "Overflow::Hidden",
        Overflow::Scroll => "Overflow::Scroll",
        Overflow::Auto => "Overflow::Auto",
        Overflow::Clip => "Overflow::Clip",
    }
}

fn emit_font_weight(v: FontWeight) -> String {
    match v {
        FontWeight::Normal => "FontWeight::Normal".to_string(),
        FontWeight::Medium => "FontWeight::Medium".to_string(),
        FontWeight::SemiBold => "FontWeight::SemiBold".to_string(),
        FontWeight::Bold => "FontWeight::Bold".to_string(),
        FontWeight::Custom(w) => format!("FontWeight::Custom({w}_u16)"),
    }
}

fn emit_font_family(v: &FontFamily) -> String {
    match v {
        FontFamily::Sans => "FontFamily::Sans".to_string(),
        FontFamily::Serif => "FontFamily::Serif".to_string(),
        FontFamily::Mono => "FontFamily::Mono".to_string(),
        FontFamily::Custom(name) => format!("FontFamily::Custom({name:?}.to_string())"),
    }
}

fn emit_text_align(v: TextAlign) -> &'static str {
    match v {
        TextAlign::Left => "TextAlign::Left",
        TextAlign::Center => "TextAlign::Center",
        TextAlign::Right => "TextAlign::Right",
    }
}

fn emit_text_transform(v: TextTransform) -> &'static str {
    match v {
        TextTransform::None => "TextTransform::None",
        TextTransform::Uppercase => "TextTransform::Uppercase",
        TextTransform::Lowercase => "TextTransform::Lowercase",
        TextTransform::Capitalize => "TextTransform::Capitalize",
    }
}

fn emit_white_space(v: WhiteSpace) -> &'static str {
    match v {
        WhiteSpace::Normal => "WhiteSpace::Normal",
        WhiteSpace::Nowrap => "WhiteSpace::Nowrap",
        WhiteSpace::Pre => "WhiteSpace::Pre",
        WhiteSpace::PreWrap => "WhiteSpace::PreWrap",
    }
}

fn emit_visibility(v: Visibility) -> &'static str {
    match v {
        Visibility::Visible => "Visibility::Visible",
        Visibility::Hidden => "Visibility::Hidden",
    }
}

fn emit_pointer_events(v: PointerEvents) -> &'static str {
    match v {
        PointerEvents::Auto => "PointerEvents::Auto",
        PointerEvents::None => "PointerEvents::None",
    }
}

fn emit_font_variant_numeric(v: FontVariantNumeric) -> &'static str {
    match v {
        FontVariantNumeric::Normal => "FontVariantNumeric::Normal",
        FontVariantNumeric::TabularNums => "FontVariantNumeric::TabularNums",
        FontVariantNumeric::SlashedZero => "FontVariantNumeric::SlashedZero",
        FontVariantNumeric::Ordinal => "FontVariantNumeric::Ordinal",
        FontVariantNumeric::ProportionalNums => "FontVariantNumeric::ProportionalNums",
    }
}

fn emit_touch_action(v: TouchAction) -> &'static str {
    match v {
        TouchAction::Auto => "TouchAction::Auto",
        TouchAction::None => "TouchAction::None",
        TouchAction::PanX => "TouchAction::PanX",
        TouchAction::PanY => "TouchAction::PanY",
        TouchAction::Manipulation => "TouchAction::Manipulation",
        TouchAction::PinchZoom => "TouchAction::PinchZoom",
    }
}

fn emit_object_fit(v: ObjectFit) -> &'static str {
    match v {
        ObjectFit::Fill => "ObjectFit::Fill",
        ObjectFit::Contain => "ObjectFit::Contain",
        ObjectFit::Cover => "ObjectFit::Cover",
        ObjectFit::None => "ObjectFit::None",
        ObjectFit::ScaleDown => "ObjectFit::ScaleDown",
    }
}

fn emit_border_style(v: BorderStyle) -> &'static str {
    match v {
        BorderStyle::Solid => "BorderStyle::Solid",
        BorderStyle::Dashed => "BorderStyle::Dashed",
        BorderStyle::Dotted => "BorderStyle::Dotted",
        BorderStyle::None => "BorderStyle::None",
    }
}

fn emit_border_widths(bw: &BorderWidths) -> String {
    if let (Some(t), Some(r), Some(b), Some(l)) = (bw.top, bw.right, bw.bottom, bw.left)
        && t == r
        && r == b
        && b == l
    {
        return format!("BorderWidths::all({})", format_f32(t));
    }
    let mut parts = Vec::new();
    if let Some(t) = bw.top {
        parts.push(format!("top: Some({})", format_f32(t)));
    }
    if let Some(r) = bw.right {
        parts.push(format!("right: Some({})", format_f32(r)));
    }
    if let Some(b) = bw.bottom {
        parts.push(format!("bottom: Some({})", format_f32(b)));
    }
    if let Some(l) = bw.left {
        parts.push(format!("left: Some({})", format_f32(l)));
    }
    format!(
        "BorderWidths {{ {}, ..BorderWidths::default() }}",
        parts.join(", ")
    )
}

fn emit_border_radii(br: &BorderRadii) -> String {
    if let (Some(tl), Some(tr), Some(br_c), Some(bl)) =
        (br.top_left, br.top_right, br.bottom_right, br.bottom_left)
        && tl == tr
        && tr == br_c
        && br_c == bl
    {
        return format!("BorderRadii::all({})", format_f32(tl));
    }
    let mut parts = Vec::new();
    if let Some(tl) = br.top_left {
        parts.push(format!("top_left: Some({})", format_f32(tl)));
    }
    if let Some(tr) = br.top_right {
        parts.push(format!("top_right: Some({})", format_f32(tr)));
    }
    if let Some(br_c) = br.bottom_right {
        parts.push(format!("bottom_right: Some({})", format_f32(br_c)));
    }
    if let Some(bl) = br.bottom_left {
        parts.push(format!("bottom_left: Some({})", format_f32(bl)));
    }
    format!(
        "BorderRadii {{ {}, ..BorderRadii::default() }}",
        parts.join(", ")
    )
}

fn emit_grid_track(t: GridTrack) -> String {
    match t {
        GridTrack::Fr(v) => format!("GridTrack::Fr({})", format_f32(v)),
        GridTrack::Px(v) => format!("GridTrack::Px({})", format_f32(v)),
        GridTrack::Percent(v) => format!("GridTrack::Percent({})", format_f32(v)),
        GridTrack::Auto => "GridTrack::Auto".to_string(),
        GridTrack::MinMax { min_px, max_fr } => format!(
            "GridTrack::MinMax {{ min_px: {}, max_fr: {} }}",
            format_f32(min_px),
            format_f32(max_fr)
        ),
    }
}

fn emit_linear_gradient(g: &LinearGradient) -> String {
    let stops = g
        .stops
        .iter()
        .map(emit_gradient_stop)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "LinearGradient {{ angle_deg: {}, stops: vec![{stops}] }}",
        format_f32(g.angle_deg)
    )
}

fn emit_radial_gradient(g: &RadialGradient) -> String {
    let stops = g
        .stops
        .iter()
        .map(emit_gradient_stop)
        .collect::<Vec<_>>()
        .join(", ");
    format!("RadialGradient {{ stops: vec![{stops}] }}")
}

fn emit_gradient_stop(s: &GradientStop) -> String {
    let pos = match s.position {
        Some(p) => format!("Some({})", format_f32(p)),
        None => "None".to_string(),
    };
    format!(
        "GradientStop {{ color: {}, position: {pos} }}",
        emit_color(s.color)
    )
}

fn emit_transform(t: &Transform2D) -> String {
    let mut parts = Vec::new();
    if let Some(v) = t.translate_x {
        parts.push(format!("translate_x: Some({})", emit_dimension(v)));
    }
    if let Some(v) = t.translate_y {
        parts.push(format!("translate_y: Some({})", emit_dimension(v)));
    }
    if let Some(v) = t.scale_x {
        parts.push(format!("scale_x: Some({})", format_f32(v)));
    }
    if let Some(v) = t.scale_y {
        parts.push(format!("scale_y: Some({})", format_f32(v)));
    }
    if let Some(v) = t.rotate_deg {
        parts.push(format!("rotate_deg: Some({})", format_f32(v)));
    }
    format!(
        "Transform2D {{ {}, ..Transform2D::default() }}",
        parts.join(", ")
    )
}

fn emit_breakpoint(bp: Breakpoint) -> &'static str {
    match bp {
        Breakpoint::Sm => "Breakpoint::Sm",
        Breakpoint::Md => "Breakpoint::Md",
        Breakpoint::Lg => "Breakpoint::Lg",
        Breakpoint::Xl => "Breakpoint::Xl",
        Breakpoint::Xl2 => "Breakpoint::Xl2",
    }
}

fn emit_cursor(v: Cursor) -> &'static str {
    match v {
        Cursor::Default => "Cursor::Default",
        Cursor::Pointer => "Cursor::Pointer",
        Cursor::Text => "Cursor::Text",
        Cursor::NotAllowed => "Cursor::NotAllowed",
        Cursor::Grab => "Cursor::Grab",
        Cursor::Grabbing => "Cursor::Grabbing",
        Cursor::Move => "Cursor::Move",
        Cursor::Crosshair => "Cursor::Crosshair",
        Cursor::Wait => "Cursor::Wait",
        Cursor::Help => "Cursor::Help",
        Cursor::ColResize => "Cursor::ColResize",
        Cursor::RowResize => "Cursor::RowResize",
        Cursor::NwseResize => "Cursor::NwseResize",
        Cursor::NeswResize => "Cursor::NeswResize",
        Cursor::ZoomIn => "Cursor::ZoomIn",
        Cursor::ZoomOut => "Cursor::ZoomOut",
    }
}

fn emit_box_shadow(s: BoxShadow) -> String {
    format!(
        "BoxShadow {{ offset_x: {}, offset_y: {}, blur: {}, spread: {}, color: {}, inset: {} }}",
        format_f32(s.offset_x),
        format_f32(s.offset_y),
        format_f32(s.blur),
        format_f32(s.spread),
        emit_color(s.color),
        s.inset,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_style::parse_css;

    #[test]
    fn compact_stylesheet_json_and_asset_emission() {
        assert_eq!(emit_styles_json(&CssStylesheet::default()).unwrap(), None);
        assert!(emit_styles_rs_from_asset(false).contains("CssStylesheet::default()"));
        assert!(
            emit_styles_rs_from_asset(true).contains("include_str!(\"../assets/stylesheet.json\")")
        );

        let sheet = parse_css(
            ".pill { display: flex; backdrop-filter: blur(6px); font-variant-numeric: tabular-nums; touch-action: pan-x; }",
        );
        let json = emit_styles_json(&sheet)
            .expect("serialize")
            .expect("non-empty json");
        assert!(!json.contains('\n'), "expected compact single-line json");
        assert!(!json.contains("\"width\""), "omitted None fields: {json}");
        assert!(!json.contains("\"padding\""), "omitted empty Edges: {json}");
        assert!(
            !json.contains("\"border_widths\""),
            "omitted empty BorderWidths: {json}"
        );
        assert!(
            !json.contains("\"border_radii\""),
            "omitted empty BorderRadii: {json}"
        );
        assert!(
            !json.contains("\"transform\""),
            "omitted empty Transform2D: {json}"
        );
        assert!(!json.contains("\"tags\""), "omitted empty tags: {json}");
        assert!(!json.contains("\"ids\""), "omitted empty ids: {json}");
        assert!(!json.contains("\"rules\""), "omitted empty rules: {json}");
        assert!(
            !json.contains("\"warnings\""),
            "omitted empty warnings: {json}"
        );
        assert!(json.contains("\"backdrop_blur\":6.0"));
        assert!(json.contains("\"font_variant_numeric\":\"TabularNums\""));
        assert!(json.contains("\"touch_action\":\"PanX\""));

        let roundtrip: CssStylesheet = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(roundtrip, sheet);

        let rs = emit_styles_rs(&sheet).expect("emit_styles_rs");
        assert!(rs.contains(&json));
        assert!(!rs.contains("\n    \"classes\""));
    }

    #[test]
    fn emits_new_style_fields_and_dynamic_fields() {
        let style = NativeStyle {
            backdrop_blur: Some(8.0),
            font_variant_numeric: Some(FontVariantNumeric::TabularNums),
            touch_action: Some(TouchAction::Manipulation),
            ..NativeStyle::default()
        };
        let expr = emit_style_expr(&style);
        assert!(expr.contains("backdrop_blur: Some(8.0_f32)"));
        assert!(expr.contains("font_variant_numeric: Some(FontVariantNumeric::TabularNums)"));
        assert!(expr.contains("touch_action: Some(TouchAction::Manipulation)"));

        assert!(dynamic_style_field_expects_number("backdropBlur"));
        assert!(
            dynamic_style_field("backdropBlur", "val")
                .unwrap()
                .contains("backdrop_blur: Some((val) as f32)")
        );
        assert!(
            dynamic_style_field("backdropFilter", "val")
                .unwrap()
                .contains("backdrop_blur:")
        );
        assert!(
            dynamic_style_field("fontVariantNumeric", "val")
                .unwrap()
                .contains("FontVariantNumeric::TabularNums")
        );
        assert!(
            dynamic_style_field("touchAction", "val")
                .unwrap()
                .contains("TouchAction::PanX")
        );
    }
}
