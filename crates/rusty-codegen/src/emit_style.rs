use rusty_style::{
    AlignItems, AlignSelf, BoxShadow, Color, CssStylesheet, Cursor, Dimension, Display, Edges,
    FlexDirection, FlexWrap, FontWeight, JustifyContent, NativeStyle, Overflow, Position,
    TextAlign,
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
    if let Some(v) = style.color {
        fields.push(format!("color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.border_width {
        fields.push(format!("border_width: Some({})", format_f32(v)));
    }
    if let Some(v) = style.border_color {
        fields.push(format!("border_color: Some({})", emit_color(v)));
    }
    if let Some(v) = style.border_radius {
        fields.push(format!("border_radius: Some({})", format_f32(v)));
    }
    if let Some(v) = style.opacity {
        fields.push(format!("opacity: Some({})", format_f32(v)));
    }
    if let Some(v) = style.box_shadow {
        fields.push(format!("box_shadow: Some({})", emit_box_shadow(v)));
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
    if let Some(v) = style.line_height {
        fields.push(format!("line_height: Some({})", format_f32(v)));
    }
    if let Some(v) = style.text_align {
        fields.push(format!("text_align: Some({})", emit_text_align(v)));
    }
    if let Some(v) = style.letter_spacing {
        fields.push(format!("letter_spacing: Some({})", format_f32(v)));
    }
    if let Some(v) = style.text_decoration_line_through {
        fields.push(format!("text_decoration_line_through: Some({v})"));
    }
    if let Some(v) = style.text_decoration_underline {
        fields.push(format!("text_decoration_underline: Some({v})"));
    }

    if let Some(hover) = &style.hover {
        fields.push(format!("hover: Some(Box::new({}))", emit_style_expr(hover)));
    }

    format!(
        "NativeStyle {{ {}, ..NativeStyle::default() }}",
        fields.join(", ")
    )
}

/// Emit `src/styles.rs` embedding the parsed `CssStylesheet` losslessly via JSON.
pub fn emit_styles_rs(stylesheet: &CssStylesheet) -> anyhow::Result<String> {
    if stylesheet.classes.is_empty() && stylesheet.tags.is_empty() && stylesheet.warnings.is_empty()
    {
        return Ok(
            "use rusty_runtime::prelude::*;\n\npub fn app_stylesheet() -> CssStylesheet {\n    CssStylesheet::default()\n}\n"
                .to_string(),
        );
    }

    let json = serde_json::to_string_pretty(stylesheet)?;
    let raw = rust_raw_string(&json);
    Ok(format!(
        "use rusty_runtime::prelude::*;\n\npub fn app_stylesheet() -> CssStylesheet {{\n    serde_json::from_str({raw}).unwrap_or_default()\n}}\n"
    ))
}

/// Map a simple React dynamic inline style entry `(camelCaseProp, expr)` onto a `NativeStyle` field.
pub fn dynamic_style_field(prop: &str, expr: &str) -> Option<String> {
    match prop {
        "opacity" => Some(format!("opacity: Some(({expr}) as f32)")),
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
        "match format!(\"{{}}\", {expr}).trim().to_ascii_lowercase().as_str() {{ \"visible\" => Some(Overflow::Visible), \"hidden\" => Some(Overflow::Hidden), \"scroll\" | \"auto\" => Some(Overflow::Scroll), _ => None }}"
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
    }
}

fn emit_overflow(v: Overflow) -> &'static str {
    match v {
        Overflow::Visible => "Overflow::Visible",
        Overflow::Hidden => "Overflow::Hidden",
        Overflow::Scroll => "Overflow::Scroll",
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

fn emit_text_align(v: TextAlign) -> &'static str {
    match v {
        TextAlign::Left => "TextAlign::Left",
        TextAlign::Center => "TextAlign::Center",
        TextAlign::Right => "TextAlign::Right",
    }
}

fn emit_cursor(v: Cursor) -> &'static str {
    match v {
        Cursor::Default => "Cursor::Default",
        Cursor::Pointer => "Cursor::Pointer",
        Cursor::Text => "Cursor::Text",
        Cursor::NotAllowed => "Cursor::NotAllowed",
    }
}

fn emit_box_shadow(s: BoxShadow) -> String {
    format!(
        "BoxShadow {{ offset_x: {}, offset_y: {}, blur: {}, spread: {}, color: {} }}",
        format_f32(s.offset_x),
        format_f32(s.offset_y),
        format_f32(s.blur),
        format_f32(s.spread),
        emit_color(s.color),
    )
}
