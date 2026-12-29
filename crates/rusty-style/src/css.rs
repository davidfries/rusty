use std::collections::BTreeMap;

use crate::colors::parse_color;
use crate::types::{
    AlignItems, AlignSelf, BorderRadii, BorderStyle, BoxShadow, Breakpoint, Color, CssCombinator,
    CssRule, CssSelectorPart, CssStylesheet, Cursor, Dimension, Display, Edges, FlexDirection,
    FlexWrap, FontFamily, FontWeight, GradientStop, GridTrack, JustifyContent, LinearGradient,
    NativeStyle, ObjectFit, Overflow, PointerEvents, Position, PseudoSelector, RadialGradient,
    TextAlign, TextTransform, Transform2D, Visibility, WhiteSpace,
};

/// Parse a CSS dimension (`auto`, `0`, `<n>px`, `<n>rem`, `<n>em`, `<n>pt`, `<n>ch`,
/// `<n>%`, `<n>vw`, `<n>vh`, `<n>dvh`, `<n>svh`, `<n>lvh`, or basic `calc(...)`).
pub fn parse_dimension(input: &str) -> Option<Dimension> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s == "auto" {
        return Some(Dimension::Auto);
    }
    if s == "0" {
        return Some(Dimension::Px(0.0));
    }

    if let Some(rest) = s.strip_prefix("calc(")
        && let Some(inner) = rest.strip_suffix(')')
    {
        return parse_calc(inner);
    }

    if let Some(num) = s.strip_suffix("px") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Px(v));
    }
    if let Some(num) = s.strip_suffix("rem") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Px(v * 16.0));
    }
    if let Some(num) = s.strip_suffix("em") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Px(v * 16.0));
    }
    if let Some(num) = s.strip_suffix("pt") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Px(v * (4.0 / 3.0)));
    }
    if let Some(num) = s.strip_suffix("ch") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Px(v * 8.0));
    }
    if let Some(num) = s.strip_suffix('%') {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Percent(v));
    }
    if let Some(num) = s.strip_suffix("vw") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Vw(v));
    }
    if let Some(num) = s
        .strip_suffix("dvh")
        .or_else(|| s.strip_suffix("svh"))
        .or_else(|| s.strip_suffix("lvh"))
        .or_else(|| s.strip_suffix("vh"))
    {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Vh(v));
    }

    None
}

fn parse_calc(inner: &str) -> Option<Dimension> {
    let s = inner.trim();
    if s.is_empty() {
        return None;
    }

    // Split on `+` / `-` surrounded by whitespace (per CSS Values & Units spec).
    let mut terms: Vec<(f32, &str)> = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut sign = 1.0_f32;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'+' | b'-' if depth == 0 && i > start => {
                let prev_ws = bytes[i - 1].is_ascii_whitespace();
                let next_ws = bytes.get(i + 1).is_some_and(|b| b.is_ascii_whitespace());
                if prev_ws && next_ws {
                    let seg = s[start..i].trim();
                    if !seg.is_empty() {
                        terms.push((sign, seg));
                    }
                    sign = if bytes[i] == b'-' { -1.0 } else { 1.0 };
                    start = i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        terms.push((sign, tail));
    }
    if terms.is_empty() {
        return None;
    }

    let mut px_sum = 0.0_f32;
    let mut pct_sum = 0.0_f32;
    let mut vw_sum = 0.0_f32;
    let mut vh_sum = 0.0_f32;
    let mut has_px = false;
    let mut has_pct = false;
    let mut has_vw = false;
    let mut has_vh = false;

    for (term_sign, raw_term) in terms {
        let dim = eval_calc_term(raw_term)?;
        match dim {
            Dimension::Px(v) => {
                px_sum += term_sign * v;
                has_px = true;
            }
            Dimension::Percent(v) => {
                pct_sum += term_sign * v;
                has_pct = true;
            }
            Dimension::Vw(v) => {
                vw_sum += term_sign * v;
                has_vw = true;
            }
            Dimension::Vh(v) => {
                vh_sum += term_sign * v;
                has_vh = true;
            }
            Dimension::Auto => return None,
        }
    }

    // Prefer exact single-unit result; for mixed relative +/- px fall back to the relative unit.
    match (has_pct, has_vw, has_vh, has_px) {
        (true, false, false, _) => Some(Dimension::Percent(pct_sum)),
        (false, true, false, _) => Some(Dimension::Vw(vw_sum)),
        (false, false, true, _) => Some(Dimension::Vh(vh_sum)),
        (false, false, false, true) => Some(Dimension::Px(px_sum)),
        _ => None,
    }
}

fn eval_calc_term(term: &str) -> Option<Dimension> {
    let t = term.trim();
    let t = if let Some(inner) = t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        return parse_calc(inner);
    } else {
        t
    };

    if let Some((lhs, rhs)) = split_once_top_level(t, '*') {
        if let Some(d) = eval_calc_term(lhs) {
            let k = parse_finite_f32(rhs)?;
            return scale_dimension(d, k);
        }
        let k = parse_finite_f32(lhs)?;
        let d = eval_calc_term(rhs)?;
        return scale_dimension(d, k);
    }
    if let Some((lhs, rhs)) = split_once_top_level(t, '/') {
        let d = eval_calc_term(lhs)?;
        let k = parse_finite_f32(rhs)?;
        if k == 0.0 {
            return None;
        }
        return scale_dimension(d, 1.0 / k);
    }

    parse_dimension(t)
}

fn scale_dimension(d: Dimension, k: f32) -> Option<Dimension> {
    if !k.is_finite() {
        return None;
    }
    match d {
        Dimension::Px(v) => Some(Dimension::Px(v * k)),
        Dimension::Percent(v) => Some(Dimension::Percent(v * k)),
        Dimension::Vw(v) => Some(Dimension::Vw(v * k)),
        Dimension::Vh(v) => Some(Dimension::Vh(v * k)),
        Dimension::Auto => None,
    }
}

fn parse_angle_deg(input: &str) -> Option<f32> {
    let s = input.trim().to_ascii_lowercase();
    if s == "0" {
        return Some(0.0);
    }
    let deg = if let Some(n) = s.strip_suffix("deg") {
        parse_finite_f32(n)?
    } else if let Some(n) = s.strip_suffix("rad") {
        parse_finite_f32(n)?.to_degrees()
    } else if let Some(n) = s.strip_suffix("grad") {
        parse_finite_f32(n)? * 0.9
    } else {
        let n = s.strip_suffix("turn")?;
        parse_finite_f32(n)? * 360.0
    };
    deg.is_finite().then_some(deg)
}

pub(crate) fn parse_px(input: &str) -> Option<f32> {
    match parse_dimension(input)? {
        Dimension::Px(v) => Some(v),
        _ => None,
    }
}

fn parse_finite_f32(input: &str) -> Option<f32> {
    let v: f32 = input.trim().parse().ok()?;
    v.is_finite().then_some(v)
}

fn strip_important(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 10 {
        let split_at = trimmed.len() - 10;
        if trimmed.is_char_boundary(split_at)
            && trimmed[split_at..].eq_ignore_ascii_case("!important")
        {
            return trimmed[..split_at].trim();
        }
    }
    trimmed
}

/// Apply a single kebab-case CSS property/value pair to `style`.
/// Returns `true` if the property and value were understood and applied.
pub fn apply_css_property(style: &mut NativeStyle, prop: &str, value: &str) -> bool {
    let prop = prop.trim().to_ascii_lowercase();
    let val = strip_important(value);
    if prop.is_empty() || val.is_empty() {
        return false;
    }
    let val_lower = val.to_ascii_lowercase();

    match prop.as_str() {
        "display" => {
            let d = match val_lower.as_str() {
                "flex" | "inline-flex" => Display::Flex,
                "grid" | "inline-grid" => Display::Grid,
                "block" | "flow-root" => Display::Block,
                "inline" | "inline-block" => Display::Inline,
                "none" => Display::None,
                _ => return false,
            };
            style.display = Some(d);
            true
        }
        "flex-direction" => {
            let dir = match val_lower.as_str() {
                "row" => FlexDirection::Row,
                "column" => FlexDirection::Column,
                "row-reverse" => FlexDirection::RowReverse,
                "column-reverse" => FlexDirection::ColumnReverse,
                _ => return false,
            };
            style.flex_direction = Some(dir);
            true
        }
        "flex-wrap" => {
            let wrap = match val_lower.as_str() {
                "nowrap" => FlexWrap::NoWrap,
                "wrap" => FlexWrap::Wrap,
                "wrap-reverse" => FlexWrap::WrapReverse,
                _ => return false,
            };
            style.flex_wrap = Some(wrap);
            true
        }
        "justify-content" => {
            let jc = match val_lower.as_str() {
                "flex-start" | "start" | "left" => JustifyContent::FlexStart,
                "flex-end" | "end" | "right" => JustifyContent::FlexEnd,
                "center" => JustifyContent::Center,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                _ => return false,
            };
            style.justify_content = Some(jc);
            true
        }
        "align-items" => match parse_align_items(&val_lower) {
            Some(ai) => {
                style.align_items = Some(ai);
                true
            }
            None => false,
        },
        "align-self" => match parse_align_self(&val_lower) {
            Some(a) => {
                style.align_self = Some(a);
                true
            }
            None => false,
        },
        "justify-items" => match parse_align_items(&val_lower) {
            Some(ai) => {
                style.justify_items = Some(ai);
                true
            }
            None => false,
        },
        "justify-self" => match parse_align_self(&val_lower) {
            Some(a) => {
                style.justify_self = Some(a);
                true
            }
            None => false,
        },
        "place-items" => {
            let parts = split_ws_top_level(&val_lower);
            match parts.as_slice() {
                [both] => match parse_align_items(both) {
                    Some(ai) => {
                        style.align_items = Some(ai);
                        style.justify_items = Some(ai);
                        true
                    }
                    None => false,
                },
                [align, justify] => match (parse_align_items(align), parse_align_items(justify)) {
                    (Some(a), Some(j)) => {
                        style.align_items = Some(a);
                        style.justify_items = Some(j);
                        true
                    }
                    _ => false,
                },
                _ => false,
            }
        }
        "flex-grow" => match parse_finite_f32(&val_lower) {
            Some(v) => {
                style.flex_grow = Some(v);
                true
            }
            None => false,
        },
        "flex-shrink" => match parse_finite_f32(&val_lower) {
            Some(v) => {
                style.flex_shrink = Some(v);
                true
            }
            None => false,
        },
        "flex-basis" => match parse_dimension(&val_lower) {
            Some(d) => {
                style.flex_basis = Some(d);
                true
            }
            None => false,
        },
        "flex" => apply_flex_shorthand(style, &val_lower),
        "gap" => {
            let parts = split_ws_top_level(&val_lower);
            match parts.as_slice() {
                [all] => match parse_px(all) {
                    Some(v) => {
                        style.gap = Some(v);
                        true
                    }
                    None => false,
                },
                [row, col] => match (parse_px(row), parse_px(col)) {
                    (Some(r), Some(c)) => {
                        style.row_gap = Some(r);
                        style.column_gap = Some(c);
                        true
                    }
                    _ => false,
                },
                _ => false,
            }
        }
        "row-gap" => match parse_px(&val_lower) {
            Some(v) => {
                style.row_gap = Some(v);
                true
            }
            None => false,
        },
        "column-gap" => match parse_px(&val_lower) {
            Some(v) => {
                style.column_gap = Some(v);
                true
            }
            None => false,
        },
        "grid-template-columns" => {
            if val_lower == "none" {
                return true;
            }
            match parse_grid_tracks(&val_lower) {
                Some(tracks) => {
                    style.grid_columns = u16::try_from(tracks.len()).ok();
                    style.grid_template_columns = Some(tracks);
                    true
                }
                None => false,
            }
        }
        "grid-template-rows" => {
            if val_lower == "none" {
                return true;
            }
            match parse_grid_tracks(&val_lower) {
                Some(tracks) => {
                    style.grid_rows = u16::try_from(tracks.len()).ok();
                    style.grid_template_rows = Some(tracks);
                    true
                }
                None => false,
            }
        }
        "grid-column" => match parse_grid_span(&val_lower) {
            Some(span) => {
                style.grid_column_span = span;
                true
            }
            None => false,
        },
        "grid-row" => match parse_grid_span(&val_lower) {
            Some(span) => {
                style.grid_row_span = span;
                true
            }
            None => false,
        },
        "aspect-ratio" => {
            if val_lower == "auto" {
                return true;
            }
            match parse_aspect_ratio(&val_lower) {
                Some(r) => {
                    style.aspect_ratio = Some(r);
                    true
                }
                None => false,
            }
        }
        "order" => match val_lower.parse::<i32>() {
            Ok(n) => {
                style.order = Some(n);
                true
            }
            Err(_) => false,
        },
        "z-index" => {
            if val_lower == "auto" {
                return true;
            }
            match val_lower.parse::<i32>() {
                Ok(n) => {
                    style.z_index = Some(n);
                    true
                }
                Err(_) => false,
            }
        }
        "position" => {
            let p = match val_lower.as_str() {
                "relative" | "static" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" => Position::Sticky,
                _ => return false,
            };
            style.position = Some(p);
            true
        }
        "inset" => apply_edges_shorthand(&mut style.inset, &val_lower),
        "top" => set_edge_dim(&mut style.inset.top, &val_lower),
        "right" => set_edge_dim(&mut style.inset.right, &val_lower),
        "bottom" => set_edge_dim(&mut style.inset.bottom, &val_lower),
        "left" => set_edge_dim(&mut style.inset.left, &val_lower),
        "width" => set_edge_dim(&mut style.width, &val_lower),
        "height" => set_edge_dim(&mut style.height, &val_lower),
        "min-width" => set_edge_dim(&mut style.min_width, &val_lower),
        "max-width" => set_max_dim(&mut style.max_width, &val_lower),
        "min-height" => set_edge_dim(&mut style.min_height, &val_lower),
        "max-height" => set_max_dim(&mut style.max_height, &val_lower),
        "padding" => apply_edges_shorthand(&mut style.padding, &val_lower),
        "padding-top" => set_edge_dim(&mut style.padding.top, &val_lower),
        "padding-right" => set_edge_dim(&mut style.padding.right, &val_lower),
        "padding-bottom" => set_edge_dim(&mut style.padding.bottom, &val_lower),
        "padding-left" => set_edge_dim(&mut style.padding.left, &val_lower),
        "margin" => apply_edges_shorthand(&mut style.margin, &val_lower),
        "margin-top" => set_edge_dim(&mut style.margin.top, &val_lower),
        "margin-right" => set_edge_dim(&mut style.margin.right, &val_lower),
        "margin-bottom" => set_edge_dim(&mut style.margin.bottom, &val_lower),
        "margin-left" => set_edge_dim(&mut style.margin.left, &val_lower),
        "overflow" => match parse_overflow(&val_lower) {
            Some(ov) => {
                style.overflow_x = Some(ov);
                style.overflow_y = Some(ov);
                true
            }
            None => false,
        },
        "overflow-x" => match parse_overflow(&val_lower) {
            Some(ov) => {
                style.overflow_x = Some(ov);
                true
            }
            None => false,
        },
        "overflow-y" => match parse_overflow(&val_lower) {
            Some(ov) => {
                style.overflow_y = Some(ov);
                true
            }
            None => false,
        },
        "background-color" => match parse_color(val) {
            Some(c) => {
                style.background_color = Some(c);
                true
            }
            None => false,
        },
        "background" => {
            if val_lower == "none" {
                style.background_color = Some(Color::TRANSPARENT);
                return true;
            }
            if let Some(grad) = parse_linear_gradient(val) {
                style.background_gradient = Some(grad);
                return true;
            }
            if let Some(grad) = parse_radial_gradient(val) {
                style.background_radial_gradient = Some(grad);
                return true;
            }
            match parse_color(val) {
                Some(c) => {
                    style.background_color = Some(c);
                    true
                }
                None => false,
            }
        }
        "background-image" => {
            if val_lower == "none" {
                return true;
            }
            if let Some(grad) = parse_linear_gradient(val) {
                style.background_gradient = Some(grad);
                return true;
            }
            if let Some(grad) = parse_radial_gradient(val) {
                style.background_radial_gradient = Some(grad);
                return true;
            }
            false
        }
        "color" => match parse_color(val) {
            Some(c) => {
                style.color = Some(c);
                true
            }
            None => false,
        },
        "border" => apply_border_shorthand(style, val),
        "border-top" => apply_border_side_shorthand(style, val, BorderSide::Top),
        "border-right" => apply_border_side_shorthand(style, val, BorderSide::Right),
        "border-bottom" => apply_border_side_shorthand(style, val, BorderSide::Bottom),
        "border-left" => apply_border_side_shorthand(style, val, BorderSide::Left),
        "border-width" => match parse_border_width(&val_lower) {
            Some(w) => {
                style.border_width = Some(w);
                true
            }
            None => false,
        },
        "border-top-width" => set_border_side_width(&mut style.border_widths.top, &val_lower),
        "border-right-width" => set_border_side_width(&mut style.border_widths.right, &val_lower),
        "border-bottom-width" => set_border_side_width(&mut style.border_widths.bottom, &val_lower),
        "border-left-width" => set_border_side_width(&mut style.border_widths.left, &val_lower),
        "border-style" => match parse_border_style(&val_lower) {
            Some(bs) => {
                style.border_style = Some(bs);
                true
            }
            None => false,
        },
        "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => match parse_color(val) {
            Some(c) => {
                style.border_color = Some(c);
                true
            }
            None => false,
        },
        "border-radius" => apply_border_radius_shorthand(style, &val_lower),
        "border-top-left-radius" => set_radius_corner(&mut style.border_radii.top_left, &val_lower),
        "border-top-right-radius" => {
            set_radius_corner(&mut style.border_radii.top_right, &val_lower)
        }
        "border-bottom-right-radius" => {
            set_radius_corner(&mut style.border_radii.bottom_right, &val_lower)
        }
        "border-bottom-left-radius" => {
            set_radius_corner(&mut style.border_radii.bottom_left, &val_lower)
        }
        "outline" => apply_outline_shorthand(style, val),
        "outline-width" => match parse_border_width(&val_lower) {
            Some(w) => {
                style.outline_width = Some(w);
                true
            }
            None => false,
        },
        "outline-color" => match parse_color(val) {
            Some(c) => {
                style.outline_color = Some(c);
                true
            }
            None => false,
        },
        "outline-offset" => match parse_px(&val_lower) {
            Some(o) => {
                style.outline_offset = Some(o);
                true
            }
            None => false,
        },
        "transform" => apply_transform(style, val),
        "visibility" => {
            let v = match val_lower.as_str() {
                "visible" => Visibility::Visible,
                "hidden" | "collapse" => Visibility::Hidden,
                _ => return false,
            };
            style.visibility = Some(v);
            true
        }
        "pointer-events" => {
            let pe = match val_lower.as_str() {
                "auto" => PointerEvents::Auto,
                "none" => PointerEvents::None,
                _ => return false,
            };
            style.pointer_events = Some(pe);
            true
        }
        "opacity" => match parse_finite_f32(&val_lower) {
            Some(v) => {
                style.opacity = Some(v.clamp(0.0, 1.0));
                true
            }
            None => false,
        },
        "box-shadow" => apply_box_shadow(style, val),
        "cursor" => {
            let c = match val_lower.as_str() {
                "default" | "auto" => Cursor::Default,
                "pointer" => Cursor::Pointer,
                "text" => Cursor::Text,
                "not-allowed" => Cursor::NotAllowed,
                "grab" => Cursor::Grab,
                "grabbing" => Cursor::Grabbing,
                "move" => Cursor::Move,
                "crosshair" => Cursor::Crosshair,
                "wait" => Cursor::Wait,
                "help" => Cursor::Help,
                "col-resize" => Cursor::ColResize,
                "row-resize" => Cursor::RowResize,
                "nwse-resize" => Cursor::NwseResize,
                "nesw-resize" => Cursor::NeswResize,
                "zoom-in" => Cursor::ZoomIn,
                "zoom-out" => Cursor::ZoomOut,
                _ => return false,
            };
            style.cursor = Some(c);
            true
        }
        "font-family" => {
            style.font_family = Some(parse_font_family(val));
            true
        }
        "font-style" => {
            let italic = match val_lower.as_str() {
                "italic" | "oblique" => true,
                "normal" => false,
                _ => return false,
            };
            style.font_italic = Some(italic);
            true
        }
        "font-size" => match parse_px(&val_lower) {
            Some(v) => {
                style.font_size = Some(v);
                true
            }
            None => false,
        },
        "font-weight" => {
            let fw = match val_lower.as_str() {
                "normal" => FontWeight::Normal,
                "bold" => FontWeight::Bold,
                other => {
                    let Ok(n) = other.parse::<u16>() else {
                        return false;
                    };
                    if !(100..=900).contains(&n) {
                        return false;
                    }
                    match n {
                        400 => FontWeight::Normal,
                        500 => FontWeight::Medium,
                        600 => FontWeight::SemiBold,
                        700 => FontWeight::Bold,
                        w => FontWeight::Custom(w),
                    }
                }
            };
            style.font_weight = Some(fw);
            true
        }
        "line-height" => {
            if val_lower == "normal" {
                style.line_height = None;
                return true;
            }
            if let Some(v) = parse_px(&val_lower) {
                style.line_height = Some(v);
                return true;
            }
            if let Some(v) = parse_finite_f32(&val_lower) {
                style.line_height = Some(v);
                return true;
            }
            false
        }
        "text-align" => {
            let ta = match val_lower.as_str() {
                "left" | "start" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => return false,
            };
            style.text_align = Some(ta);
            true
        }
        "text-transform" => {
            let tt = match val_lower.as_str() {
                "none" => TextTransform::None,
                "uppercase" => TextTransform::Uppercase,
                "lowercase" => TextTransform::Lowercase,
                "capitalize" => TextTransform::Capitalize,
                _ => return false,
            };
            style.text_transform = Some(tt);
            true
        }
        "white-space" => {
            let ws = match val_lower.as_str() {
                "normal" => WhiteSpace::Normal,
                "nowrap" => WhiteSpace::Nowrap,
                "pre" => WhiteSpace::Pre,
                "pre-wrap" | "pre-line" => WhiteSpace::PreWrap,
                _ => return false,
            };
            style.white_space = Some(ws);
            true
        }
        "text-overflow" => {
            let ellipsis = match val_lower.as_str() {
                "ellipsis" => true,
                "clip" => false,
                _ => return false,
            };
            style.text_overflow_ellipsis = Some(ellipsis);
            true
        }
        "-webkit-line-clamp" => {
            if val_lower == "none" {
                return true;
            }
            match val_lower.parse::<u16>() {
                Ok(n) if n > 0 => {
                    style.line_clamp = Some(n);
                    true
                }
                _ => false,
            }
        }
        "letter-spacing" => {
            if val_lower == "normal" {
                style.letter_spacing = Some(0.0);
                return true;
            }
            match parse_px(&val_lower) {
                Some(v) => {
                    style.letter_spacing = Some(v);
                    true
                }
                None => false,
            }
        }
        "object-fit" => {
            let fit = match val_lower.as_str() {
                "fill" => ObjectFit::Fill,
                "contain" => ObjectFit::Contain,
                "cover" => ObjectFit::Cover,
                "none" => ObjectFit::None,
                "scale-down" => ObjectFit::ScaleDown,
                _ => return false,
            };
            style.object_fit = Some(fit);
            true
        }
        "text-decoration" | "text-decoration-line" => {
            if val_lower == "none" {
                style.text_decoration_line_through = Some(false);
                style.text_decoration_underline = Some(false);
                style.text_decoration_overline = Some(false);
                return true;
            }
            let mut matched = false;
            for tok in val_lower.split_whitespace() {
                match tok {
                    "line-through" => {
                        style.text_decoration_line_through = Some(true);
                        matched = true;
                    }
                    "underline" => {
                        style.text_decoration_underline = Some(true);
                        matched = true;
                    }
                    "overline" => {
                        style.text_decoration_overline = Some(true);
                        matched = true;
                    }
                    _ => {}
                }
            }
            matched
        }
        // Harmless non-layout properties accepted without warnings.
        "box-sizing"
        | "transition"
        | "animation"
        | "user-select"
        | "-webkit-user-select"
        | "appearance"
        | "-webkit-appearance"
        | "will-change"
        | "resize"
        | "scroll-behavior"
        | "object-position" => true,
        other if other.starts_with("transition-") || other.starts_with("animation-") => true,
        _ => false,
    }
}

fn set_edge_dim(slot: &mut Option<Dimension>, val: &str) -> bool {
    match parse_dimension(val) {
        Some(d) => {
            *slot = Some(d);
            true
        }
        None => false,
    }
}

fn set_max_dim(slot: &mut Option<Dimension>, val: &str) -> bool {
    if val == "none" {
        *slot = Some(Dimension::Auto);
        return true;
    }
    set_edge_dim(slot, val)
}

fn apply_edges_shorthand(edges: &mut Edges, val: &str) -> bool {
    let parts = split_ws_top_level(val);
    let dims: Option<Vec<Dimension>> = parts.iter().map(|p| parse_dimension(p)).collect();
    let Some(dims) = dims else {
        return false;
    };
    match dims.as_slice() {
        [all] => {
            *edges = Edges::all(*all);
            true
        }
        [v, h] => {
            *edges = Edges::xy(*h, *v);
            true
        }
        [top, h, bottom] => {
            *edges = Edges {
                top: Some(*top),
                right: Some(*h),
                bottom: Some(*bottom),
                left: Some(*h),
            };
            true
        }
        [top, right, bottom, left] => {
            *edges = Edges {
                top: Some(*top),
                right: Some(*right),
                bottom: Some(*bottom),
                left: Some(*left),
            };
            true
        }
        _ => false,
    }
}

fn apply_flex_shorthand(style: &mut NativeStyle, val: &str) -> bool {
    match val {
        "none" => {
            style.flex_grow = Some(0.0);
            style.flex_shrink = Some(0.0);
            style.flex_basis = Some(Dimension::Auto);
            return true;
        }
        "auto" => {
            style.flex_grow = Some(1.0);
            style.flex_shrink = Some(1.0);
            style.flex_basis = Some(Dimension::Auto);
            return true;
        }
        "initial" => {
            style.flex_grow = Some(0.0);
            style.flex_shrink = Some(1.0);
            style.flex_basis = Some(Dimension::Auto);
            return true;
        }
        _ => {}
    }

    let parts = split_ws_top_level(val);
    match parts.as_slice() {
        [single] => {
            if let Some(grow) = parse_finite_f32(single) {
                style.flex_grow = Some(grow);
                style.flex_shrink = Some(1.0);
                style.flex_basis = Some(Dimension::Px(0.0));
                true
            } else if let Some(basis) = parse_dimension(single) {
                style.flex_grow = Some(1.0);
                style.flex_shrink = Some(1.0);
                style.flex_basis = Some(basis);
                true
            } else {
                false
            }
        }
        [first, second] => {
            let Some(grow) = parse_finite_f32(first) else {
                return false;
            };
            if let Some(shrink) = parse_finite_f32(second) {
                style.flex_grow = Some(grow);
                style.flex_shrink = Some(shrink);
                style.flex_basis = Some(Dimension::Px(0.0));
                true
            } else if let Some(basis) = parse_dimension(second) {
                style.flex_grow = Some(grow);
                style.flex_shrink = Some(1.0);
                style.flex_basis = Some(basis);
                true
            } else {
                false
            }
        }
        [first, second, third] => {
            match (
                parse_finite_f32(first),
                parse_finite_f32(second),
                parse_dimension(third),
            ) {
                (Some(grow), Some(shrink), Some(basis)) => {
                    style.flex_grow = Some(grow);
                    style.flex_shrink = Some(shrink);
                    style.flex_basis = Some(basis);
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn parse_align_items(val: &str) -> Option<AlignItems> {
    match val {
        "stretch" => Some(AlignItems::Stretch),
        "flex-start" | "start" => Some(AlignItems::FlexStart),
        "flex-end" | "end" => Some(AlignItems::FlexEnd),
        "center" => Some(AlignItems::Center),
        "baseline" => Some(AlignItems::Baseline),
        _ => None,
    }
}

fn parse_align_self(val: &str) -> Option<AlignSelf> {
    match val {
        "auto" => Some(AlignSelf::Auto),
        "stretch" => Some(AlignSelf::Stretch),
        "flex-start" | "start" => Some(AlignSelf::FlexStart),
        "flex-end" | "end" => Some(AlignSelf::FlexEnd),
        "center" => Some(AlignSelf::Center),
        "baseline" => Some(AlignSelf::Baseline),
        _ => None,
    }
}

pub(crate) fn parse_grid_tracks(val: &str) -> Option<Vec<GridTrack>> {
    let mut tracks = Vec::new();
    for tok in split_ws_top_level(val) {
        if let Some(rest) = tok.strip_prefix("repeat(")
            && let Some(inner) = rest.strip_suffix(')')
        {
            let (count_str, track_str) = split_once_top_level(inner, ',')?;
            let count: usize = count_str.trim().parse().ok()?;
            if count == 0 {
                return None;
            }
            let track = parse_single_grid_track(track_str.trim())?;
            tracks.extend(std::iter::repeat_n(track, count));
        } else {
            tracks.push(parse_single_grid_track(tok)?);
        }
    }
    (!tracks.is_empty()).then_some(tracks)
}

fn parse_single_grid_track(tok: &str) -> Option<GridTrack> {
    let s = tok.trim().to_ascii_lowercase();
    if s == "auto" || s == "min-content" || s == "max-content" {
        return Some(GridTrack::Auto);
    }
    if let Some(rest) = s.strip_prefix("minmax(")
        && let Some(inner) = rest.strip_suffix(')')
    {
        let (min_s, max_s) = split_once_top_level(inner, ',')?;
        let min_px = parse_px(min_s.trim()).unwrap_or(0.0);
        let max_s = max_s.trim();
        let max_fr = if let Some(fr) = max_s.strip_suffix("fr") {
            parse_finite_f32(fr)?
        } else {
            1.0
        };
        return Some(GridTrack::MinMax { min_px, max_fr });
    }
    if let Some(num) = s.strip_suffix("fr") {
        let v = parse_finite_f32(num)?;
        return (v >= 0.0).then_some(GridTrack::Fr(v));
    }
    match parse_dimension(&s)? {
        Dimension::Px(v) => Some(GridTrack::Px(v)),
        Dimension::Percent(v) => Some(GridTrack::Percent(v)),
        Dimension::Auto => Some(GridTrack::Auto),
        Dimension::Vw(_) | Dimension::Vh(_) => None,
    }
}

fn parse_grid_span(val: &str) -> Option<Option<u16>> {
    if val == "auto" {
        return Some(None);
    }
    let first = split_once_top_level(val, '/').map_or(val, |(a, _)| a.trim());
    if let Some(rest) = first.strip_prefix("span") {
        let n: u16 = rest.trim().parse().ok()?;
        return (n > 0).then_some(Some(n));
    }
    None
}

fn parse_aspect_ratio(val: &str) -> Option<f32> {
    if let Some((w_s, h_s)) = split_once_top_level(val, '/') {
        let w = parse_finite_f32(w_s)?;
        let h = parse_finite_f32(h_s)?;
        return (w > 0.0 && h > 0.0).then_some(w / h);
    }
    let r = parse_finite_f32(val)?;
    (r > 0.0).then_some(r)
}

fn parse_overflow(val: &str) -> Option<Overflow> {
    match val {
        "visible" => Some(Overflow::Visible),
        "hidden" => Some(Overflow::Hidden),
        "scroll" => Some(Overflow::Scroll),
        "auto" => Some(Overflow::Auto),
        "clip" => Some(Overflow::Clip),
        _ => None,
    }
}

fn parse_border_width(val: &str) -> Option<f32> {
    match val {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        other => parse_px(other),
    }
}

fn parse_border_style(val: &str) -> Option<BorderStyle> {
    match val {
        "solid" => Some(BorderStyle::Solid),
        "dashed" => Some(BorderStyle::Dashed),
        "dotted" => Some(BorderStyle::Dotted),
        "none" => Some(BorderStyle::None),
        _ => None,
    }
}

enum BorderSide {
    Top,
    Right,
    Bottom,
    Left,
}

fn set_border_side_width(slot: &mut Option<f32>, val: &str) -> bool {
    match parse_border_width(val) {
        Some(w) => {
            *slot = Some(w);
            true
        }
        None => false,
    }
}

fn set_radius_corner(slot: &mut Option<f32>, val: &str) -> bool {
    match parse_px(val) {
        Some(r) => {
            *slot = Some(r);
            true
        }
        None => false,
    }
}

fn apply_border_radius_shorthand(style: &mut NativeStyle, val: &str) -> bool {
    let base = split_once_top_level(val, '/').map_or(val, |(a, _)| a.trim());
    let parts = split_ws_top_level(base);
    let radii: Option<Vec<f32>> = parts.iter().map(|p| parse_px(p)).collect();
    let Some(radii) = radii else {
        return false;
    };
    match radii.as_slice() {
        [all] => {
            style.border_radius = Some(*all);
            true
        }
        [tl_br, tr_bl] => {
            style.border_radii = BorderRadii {
                top_left: Some(*tl_br),
                top_right: Some(*tr_bl),
                bottom_right: Some(*tl_br),
                bottom_left: Some(*tr_bl),
            };
            true
        }
        [tl, tr_bl, br] => {
            style.border_radii = BorderRadii {
                top_left: Some(*tl),
                top_right: Some(*tr_bl),
                bottom_right: Some(*br),
                bottom_left: Some(*tr_bl),
            };
            true
        }
        [tl, tr, br, bl] => {
            style.border_radii = BorderRadii {
                top_left: Some(*tl),
                top_right: Some(*tr),
                bottom_right: Some(*br),
                bottom_left: Some(*bl),
            };
            true
        }
        _ => false,
    }
}

fn apply_border_shorthand(style: &mut NativeStyle, val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    if lower == "none" {
        style.border_width = Some(0.0);
        style.border_style = Some(BorderStyle::None);
        return true;
    }
    if lower == "0" {
        style.border_width = Some(0.0);
        return true;
    }

    let tokens = split_ws_top_level(val);
    let mut matched = false;
    for tok in tokens {
        let tok_lower = tok.to_ascii_lowercase();
        if let Some(bs) = parse_border_style(&tok_lower) {
            style.border_style = Some(bs);
            if bs == BorderStyle::None {
                style.border_width = Some(0.0);
            }
            matched = true;
            continue;
        }
        if matches!(
            tok_lower.as_str(),
            "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            continue;
        }
        if let Some(w) = parse_border_width(&tok_lower) {
            style.border_width = Some(w);
            matched = true;
        } else if let Some(c) = parse_color(tok) {
            style.border_color = Some(c);
            matched = true;
        }
    }
    matched
}

fn apply_border_side_shorthand(style: &mut NativeStyle, val: &str, side: BorderSide) -> bool {
    let slot = match side {
        BorderSide::Top => &mut style.border_widths.top,
        BorderSide::Right => &mut style.border_widths.right,
        BorderSide::Bottom => &mut style.border_widths.bottom,
        BorderSide::Left => &mut style.border_widths.left,
    };
    let lower = val.to_ascii_lowercase();
    if lower == "none" {
        *slot = Some(0.0);
        style.border_style = Some(BorderStyle::None);
        return true;
    }
    if lower == "0" {
        *slot = Some(0.0);
        return true;
    }

    let mut matched = false;
    for tok in split_ws_top_level(val) {
        let tok_lower = tok.to_ascii_lowercase();
        if let Some(bs) = parse_border_style(&tok_lower) {
            style.border_style = Some(bs);
            if bs == BorderStyle::None {
                *slot = Some(0.0);
            }
            matched = true;
            continue;
        }
        if matches!(
            tok_lower.as_str(),
            "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            continue;
        }
        if let Some(w) = parse_border_width(&tok_lower) {
            *slot = Some(w);
            matched = true;
        } else if let Some(c) = parse_color(tok) {
            style.border_color = Some(c);
            matched = true;
        }
    }
    matched
}

fn apply_outline_shorthand(style: &mut NativeStyle, val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    if lower == "none" || lower == "0" {
        style.outline_width = Some(0.0);
        return true;
    }
    let mut matched = false;
    for tok in split_ws_top_level(val) {
        let tok_lower = tok.to_ascii_lowercase();
        if matches!(
            tok_lower.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            continue;
        }
        if tok_lower == "none" {
            style.outline_width = Some(0.0);
            matched = true;
            continue;
        }
        if let Some(w) = parse_border_width(&tok_lower) {
            style.outline_width = Some(w);
            matched = true;
        } else if let Some(c) = parse_color(tok) {
            style.outline_color = Some(c);
            matched = true;
        }
    }
    matched
}

fn parse_linear_gradient(val: &str) -> Option<LinearGradient> {
    let trimmed = val.trim();
    if trimmed.len() < 17 || !trimmed[..16].eq_ignore_ascii_case("linear-gradient(") {
        return None;
    }
    let inner = trimmed[16..].strip_suffix(')')?;
    let args = split_top_level(inner, ',');
    if args.len() < 2 {
        return None;
    }

    let (angle_deg, stop_args) = if let Some(deg) = parse_gradient_direction(args[0]) {
        (deg, &args[1..])
    } else {
        (180.0, args.as_slice())
    };
    let stops = parse_gradient_stops(stop_args)?;
    Some(LinearGradient { angle_deg, stops })
}

fn parse_radial_gradient(val: &str) -> Option<RadialGradient> {
    let trimmed = val.trim();
    if trimmed.len() < 17 || !trimmed[..16].eq_ignore_ascii_case("radial-gradient(") {
        return None;
    }
    let inner = trimmed[16..].strip_suffix(')')?;
    let args = split_top_level(inner, ',');
    if args.len() < 2 {
        return None;
    }

    let stop_args = if parse_gradient_stop(args[0]).is_none() && is_radial_prelude(args[0]) {
        &args[1..]
    } else {
        args.as_slice()
    };
    let stops = parse_gradient_stops(stop_args)?;
    Some(RadialGradient { stops })
}

fn is_radial_prelude(arg: &str) -> bool {
    let tokens = split_ws_top_level(arg);
    !tokens.is_empty()
        && tokens.iter().all(|tok| {
            let lower = tok.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "circle"
                    | "ellipse"
                    | "closest-side"
                    | "closest-corner"
                    | "farthest-side"
                    | "farthest-corner"
                    | "at"
                    | "top"
                    | "bottom"
                    | "left"
                    | "right"
                    | "center"
            ) || parse_dimension(&lower).is_some()
        })
}

fn parse_gradient_stops(stop_args: &[&str]) -> Option<Vec<GradientStop>> {
    if stop_args.len() < 2 {
        return None;
    }
    let mut stops = Vec::with_capacity(stop_args.len());
    for raw_stop in stop_args {
        stops.push(parse_gradient_stop(raw_stop)?);
    }
    Some(stops)
}

fn parse_gradient_stop(raw_stop: &str) -> Option<GradientStop> {
    let parts = split_ws_top_level(raw_stop);
    let (color_tok, pos_tok) = match parts.as_slice() {
        [c] => (*c, None),
        [c, p] => (*c, Some(*p)),
        _ => return None,
    };
    let color = parse_color(color_tok)?;
    let position = match pos_tok {
        Some(p) => {
            let pct = p.trim().strip_suffix('%')?;
            let v = parse_finite_f32(pct)?;
            Some((v / 100.0).clamp(0.0, 1.0))
        }
        None => None,
    };
    Some(GradientStop { color, position })
}

fn parse_gradient_direction(arg: &str) -> Option<f32> {
    let lower = arg.trim().to_ascii_lowercase();
    if let Some(deg) = parse_angle_deg(&lower) {
        return Some(deg);
    }
    match lower.as_str() {
        "to top" => Some(0.0),
        "to top right" | "to right top" => Some(45.0),
        "to right" => Some(90.0),
        "to bottom right" | "to right bottom" => Some(135.0),
        "to bottom" => Some(180.0),
        "to bottom left" | "to left bottom" => Some(225.0),
        "to left" => Some(270.0),
        "to top left" | "to left top" => Some(315.0),
        _ => None,
    }
}

fn apply_transform(style: &mut NativeStyle, val: &str) -> bool {
    if val.trim().eq_ignore_ascii_case("none") {
        style.transform = Transform2D::default();
        return true;
    }

    let mut parsed = Transform2D::default();
    let tokens = split_ws_top_level(val);
    if tokens.is_empty() {
        return false;
    }

    for tok in tokens {
        let Some(open) = tok.find('(') else {
            return false;
        };
        let Some(inner) = tok[open + 1..].strip_suffix(')') else {
            return false;
        };
        let name = tok[..open].trim().to_ascii_lowercase();
        let args = split_top_level(inner, ',');
        match name.as_str() {
            "translate" => match args.as_slice() {
                [x] => {
                    let Some(tx) = parse_dimension(x) else {
                        return false;
                    };
                    parsed.translate_x = Some(tx);
                    parsed.translate_y = Some(Dimension::Px(0.0));
                }
                [x, y] => {
                    let (Some(tx), Some(ty)) = (parse_dimension(x), parse_dimension(y)) else {
                        return false;
                    };
                    parsed.translate_x = Some(tx);
                    parsed.translate_y = Some(ty);
                }
                _ => return false,
            },
            "translatex" => match args.as_slice() {
                [x] => {
                    let Some(tx) = parse_dimension(x) else {
                        return false;
                    };
                    parsed.translate_x = Some(tx);
                }
                _ => return false,
            },
            "translatey" => match args.as_slice() {
                [y] => {
                    let Some(ty) = parse_dimension(y) else {
                        return false;
                    };
                    parsed.translate_y = Some(ty);
                }
                _ => return false,
            },
            "scale" => match args.as_slice() {
                [s] => {
                    let Some(v) = parse_finite_f32(s) else {
                        return false;
                    };
                    parsed.scale_x = Some(v);
                    parsed.scale_y = Some(v);
                }
                [sx, sy] => {
                    let (Some(vx), Some(vy)) = (parse_finite_f32(sx), parse_finite_f32(sy)) else {
                        return false;
                    };
                    parsed.scale_x = Some(vx);
                    parsed.scale_y = Some(vy);
                }
                _ => return false,
            },
            "scalex" => match args.as_slice() {
                [sx] => {
                    let Some(vx) = parse_finite_f32(sx) else {
                        return false;
                    };
                    parsed.scale_x = Some(vx);
                }
                _ => return false,
            },
            "scaley" => match args.as_slice() {
                [sy] => {
                    let Some(vy) = parse_finite_f32(sy) else {
                        return false;
                    };
                    parsed.scale_y = Some(vy);
                }
                _ => return false,
            },
            "rotate" => match args.as_slice() {
                [a] => {
                    let Some(deg) = parse_angle_deg(a) else {
                        return false;
                    };
                    parsed.rotate_deg = Some(deg);
                }
                _ => return false,
            },
            _ => return false,
        }
    }

    style.transform = style.transform.merge(&parsed);
    true
}

fn parse_font_family(val: &str) -> FontFamily {
    let first = split_top_level(val, ',')
        .into_iter()
        .next()
        .unwrap_or(val)
        .trim()
        .trim_matches(['\'', '"']);
    let lower = first.to_ascii_lowercase();
    match lower.as_str() {
        "sans" | "sans-serif" | "system-ui" | "ui-sans-serif" | "inter" | "arial" | "helvetica" => {
            FontFamily::Sans
        }
        "serif" | "ui-serif" | "georgia" | "times" | "times new roman" => FontFamily::Serif,
        "mono" | "monospace" | "ui-monospace" | "consolas" | "menlo" | "courier"
        | "courier new" | "fira code" | "jetbrains mono" => FontFamily::Mono,
        _ => FontFamily::Custom(first.to_string()),
    }
}

fn apply_box_shadow(style: &mut NativeStyle, val: &str) -> bool {
    if val.eq_ignore_ascii_case("none") {
        style.box_shadow = Some(BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::TRANSPARENT,
            inset: false,
        });
        style.box_shadows.clear();
        return true;
    }

    let layers = split_top_level(val, ',');
    let mut all_shadows = Vec::with_capacity(layers.len());

    for layer in layers {
        let tokens = split_ws_top_level(layer);
        let mut lengths = Vec::new();
        let mut color = None;
        let mut inset = false;

        for tok in tokens {
            if tok.eq_ignore_ascii_case("inset") {
                inset = true;
                continue;
            }
            if let Some(px) = parse_px(tok) {
                lengths.push(px);
            } else if color.is_none()
                && let Some(c) = parse_color(tok)
            {
                color = Some(c);
            } else {
                return false;
            }
        }

        if lengths.len() < 2 || lengths.len() > 4 {
            return false;
        }

        all_shadows.push(BoxShadow {
            offset_x: lengths[0],
            offset_y: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0.0),
            spread: lengths.get(3).copied().unwrap_or(0.0),
            color: color.unwrap_or(Color::rgba(0, 0, 0, 64)),
            inset,
        });
    }

    if all_shadows.is_empty() {
        return false;
    }

    style.box_shadow = Some(all_shadows[0]);
    style.box_shadows = all_shadows;
    true
}

struct RawRule {
    selectors: Vec<String>,
    breakpoint: Option<Breakpoint>,
    declarations: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
enum PseudoState {
    Base,
    Hover,
    Focus,
    Active,
    Disabled,
}

/// Parse a CSS stylesheet into class/id/tag/variable maps and collect warnings
/// for unsupported properties.
pub fn parse_css(input: &str) -> CssStylesheet {
    let cleaned = strip_comments(input);
    let mut sheet = CssStylesheet::default();
    let mut rules = Vec::new();
    collect_css_rules(&cleaned, None, &mut sheet.variables, &mut rules);

    for rule in rules {
        if rule.declarations.is_empty() {
            continue;
        }
        let mut rule_style = NativeStyle::new();
        for (prop, raw_val) in rule.declarations {
            if prop.starts_with("--") {
                continue;
            }
            let resolved_val = resolve_css_vars(&raw_val, &sheet.variables, 0);
            if !apply_css_property(&mut rule_style, &prop, &resolved_val) {
                sheet.warnings.push(format!(
                    "unsupported CSS property or value: {}: {}",
                    prop.trim(),
                    raw_val.trim()
                ));
            }
        }
        if rule_style.is_default() {
            continue;
        }
        for sel in rule.selectors {
            apply_selector_rule(&mut sheet, sel.trim(), rule.breakpoint, &rule_style);
        }
    }

    sheet
}

fn collect_css_rules(
    input: &str,
    breakpoint: Option<Breakpoint>,
    variables: &mut BTreeMap<String, String>,
    rules: &mut Vec<RawRule>,
) {
    let mut pos = 0;

    while pos < input.len() {
        let rest = &input[pos..];
        let trimmed_start = rest.trim_start();
        pos = input.len() - trimmed_start.len();
        if pos >= input.len() {
            break;
        }

        let rest = &input[pos..];
        let next_brace = find_outside_quotes(rest, '{');
        let next_semi = find_outside_quotes(rest, ';');

        // Skip standalone at-rules like `@import "...";` or `@charset "utf-8";`
        if rest.starts_with('@')
            && let Some(semi) = next_semi
            && next_brace.is_none_or(|b| semi < b)
        {
            pos += semi + 1;
            continue;
        }

        let Some(open_rel) = next_brace else {
            break;
        };
        let prelude = rest[..open_rel].trim();
        let body_start = pos + open_rel + 1;
        let Some(close_abs) = find_matching_brace(input, body_start) else {
            break;
        };
        let body = &input[body_start..close_abs];
        pos = close_abs + 1;

        if prelude.is_empty() {
            continue;
        }
        if prelude.starts_with('@') {
            if let Some(bp) = parse_media_min_width(prelude) {
                collect_css_rules(body, Some(bp), variables, rules);
            }
            continue;
        }

        let parents: Vec<String> = split_top_level(prelude, ',')
            .into_iter()
            .map(str::to_string)
            .collect();
        collect_rule_body(&parents, body, breakpoint, variables, rules);
    }
}

fn collect_rule_body(
    parent_selectors: &[String],
    body: &str,
    breakpoint: Option<Breakpoint>,
    variables: &mut BTreeMap<String, String>,
    rules: &mut Vec<RawRule>,
) {
    let mut declarations = Vec::new();
    let mut i = 0;
    let mut seg_start = 0;
    let mut paren_depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let bytes = body.as_bytes();

    while i < bytes.len() {
        let ch = body[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();

        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            i += ch_len;
            continue;
        }

        match ch {
            '\'' | '"' => {
                in_quote = Some(ch);
                i += ch_len;
            }
            '(' => {
                paren_depth += 1;
                i += ch_len;
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                i += ch_len;
            }
            ';' if paren_depth == 0 => {
                push_declaration(&body[seg_start..i], variables, &mut declarations);
                i += ch_len;
                seg_start = i;
            }
            '{' if paren_depth == 0 => {
                let nested_prelude = body[seg_start..i].trim();
                let nested_start = i + ch_len;
                let Some(nested_close) = find_matching_brace(body, nested_start) else {
                    break;
                };
                let nested_body = &body[nested_start..nested_close];
                let expanded: Vec<String> = split_top_level(nested_prelude, ',')
                    .into_iter()
                    .filter(|ns| ns.contains('&'))
                    .flat_map(|ns| {
                        parent_selectors
                            .iter()
                            .map(move |parent| ns.replace('&', parent))
                    })
                    .collect();
                if !expanded.is_empty() {
                    collect_rule_body(&expanded, nested_body, breakpoint, variables, rules);
                }
                i = nested_close + 1;
                seg_start = i;
            }
            _ => i += ch_len,
        }
    }

    if seg_start < body.len() {
        push_declaration(&body[seg_start..], variables, &mut declarations);
    }

    if !declarations.is_empty() {
        rules.push(RawRule {
            selectors: parent_selectors.to_vec(),
            breakpoint,
            declarations,
        });
    }
}

fn push_declaration(
    raw: &str,
    variables: &mut BTreeMap<String, String>,
    out: &mut Vec<(String, String)>,
) {
    let decl = raw.trim();
    if decl.is_empty() {
        return;
    }
    let Some((prop, val)) = decl.split_once(':') else {
        return;
    };
    let prop = prop.trim();
    let val = val.trim();
    if prop.is_empty() || val.is_empty() {
        return;
    }
    if prop.starts_with("--") {
        variables.insert(prop.to_string(), val.to_string());
    } else {
        out.push((prop.to_string(), val.to_string()));
    }
}

fn parse_media_min_width(prelude: &str) -> Option<Breakpoint> {
    let lower = prelude.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("@media")?;
    let idx = rest.find("min-width")?;
    let after = rest[idx + "min-width".len()..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let end = after.find([')', ',', ' ']).unwrap_or(after.len());
    let px = parse_px(&after[..end])?;
    let bp = if px >= 1536.0 {
        Breakpoint::Xl2
    } else if px >= 1280.0 {
        Breakpoint::Xl
    } else if px >= 1024.0 {
        Breakpoint::Lg
    } else if px >= 768.0 {
        Breakpoint::Md
    } else {
        Breakpoint::Sm
    };
    Some(bp)
}

fn resolve_css_vars(value: &str, vars: &BTreeMap<String, String>, depth: usize) -> String {
    if depth >= 8 || !value.contains("var(") && !value.contains("VAR(") {
        return value.to_string();
    }

    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        let rest = &value[i..];
        if rest.len() >= 4
            && rest[..4].eq_ignore_ascii_case("var(")
            && let Some(close_rel) = find_matching_paren(rest, 4)
        {
            let inner = &rest[4..close_rel];
            let (name, fallback) = match split_once_top_level(inner, ',') {
                Some((n, fb)) => (n.trim(), Some(fb.trim())),
                None => (inner.trim(), None),
            };
            if let Some(replacement) = vars.get(name) {
                out.push_str(&resolve_css_vars(replacement, vars, depth + 1));
            } else if let Some(fb) = fallback {
                out.push_str(&resolve_css_vars(fb, vars, depth + 1));
            } else {
                out.push_str(&rest[..=close_rel]);
            }
            i += close_rel + 1;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn apply_selector_rule(
    sheet: &mut CssStylesheet,
    selector: &str,
    breakpoint: Option<Breakpoint>,
    rule_style: &NativeStyle,
) {
    let selector = selector.trim();
    if selector.is_empty() || selector == ":root" {
        return;
    }

    let Some(segments) = parse_css_selector(selector) else {
        return;
    };

    if segments.len() == 1
        && let Some((part, None)) = segments.first()
        && let Some(pseudo) = pseudo_to_simple_state(part.pseudo)
        && is_simple_selector_part(part)
    {
        let target = if let Some(class_name) = part.classes.first() {
            sheet.classes.entry(class_name.clone()).or_default()
        } else if let Some(id_name) = &part.id {
            sheet.ids.entry(id_name.clone()).or_default()
        } else if let Some(tag_name) = &part.tag {
            sheet.tags.entry(tag_name.clone()).or_default()
        } else {
            return;
        };

        match breakpoint {
            Some(bp) => {
                let entry = target.responsive.entry(bp).or_default();
                merge_rule_entry(entry, rule_style, pseudo);
            }
            None => merge_rule_entry(target, rule_style, pseudo),
        }
        return;
    }

    let specificity = compute_specificity(&segments);
    let style = match breakpoint {
        Some(bp) => NativeStyle {
            responsive: BTreeMap::from([(bp, rule_style.clone())]),
            ..Default::default()
        },
        None => rule_style.clone(),
    };
    sheet.rules.push(CssRule {
        segments,
        style,
        specificity,
    });
}

fn is_simple_selector_part(part: &CssSelectorPart) -> bool {
    let atom_count =
        usize::from(part.tag.is_some()) + usize::from(part.id.is_some()) + part.classes.len();
    atom_count == 1
}

fn pseudo_to_simple_state(pseudo: Option<PseudoSelector>) -> Option<PseudoState> {
    match pseudo {
        None => Some(PseudoState::Base),
        Some(PseudoSelector::Hover) => Some(PseudoState::Hover),
        Some(PseudoSelector::Focus) => Some(PseudoState::Focus),
        Some(PseudoSelector::Active) => Some(PseudoState::Active),
        Some(PseudoSelector::Disabled) => Some(PseudoState::Disabled),
        Some(
            PseudoSelector::FirstChild
            | PseudoSelector::LastChild
            | PseudoSelector::NthChildOdd
            | PseudoSelector::NthChildEven,
        ) => None,
    }
}

fn compute_specificity(segments: &[(CssSelectorPart, Option<CssCombinator>)]) -> (u16, u16, u16) {
    let mut ids = 0u16;
    let mut classes = 0u16;
    let mut tags = 0u16;
    for (part, _) in segments {
        if part.id.is_some() {
            ids = ids.saturating_add(1);
        }
        classes = classes.saturating_add(u16::try_from(part.classes.len()).unwrap_or(u16::MAX));
        if part.pseudo.is_some() {
            classes = classes.saturating_add(1);
        }
        if part.tag.is_some() {
            tags = tags.saturating_add(1);
        }
    }
    (ids, classes, tags)
}

fn parse_css_selector(selector: &str) -> Option<Vec<(CssSelectorPart, Option<CssCombinator>)>> {
    let mut raw_segments: Vec<(&str, Option<CssCombinator>)> = Vec::new();
    let bytes = selector.as_bytes();
    let mut i = 0usize;
    let mut paren_depth = 0usize;

    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }

    while i < bytes.len() {
        let seg_start = i;
        while i < bytes.len() {
            let b = bytes[i];
            match b {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'+' | b'~' | b'[' if paren_depth == 0 => return None,
                b'>' if paren_depth == 0 => break,
                _ if b.is_ascii_whitespace() && paren_depth == 0 => break,
                _ => {}
            }
            i += 1;
        }
        if paren_depth != 0 {
            return None;
        }
        let seg = selector[seg_start..i].trim();
        if seg.is_empty() {
            return None;
        }

        let mut saw_ws = false;
        let mut saw_child = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                saw_ws = true;
                i += 1;
            } else if b == b'>' {
                if saw_child {
                    return None;
                }
                saw_child = true;
                i += 1;
            } else {
                break;
            }
        }

        let combinator = if i >= bytes.len() {
            if saw_child {
                return None;
            }
            None
        } else if saw_child {
            Some(CssCombinator::Child)
        } else if saw_ws {
            Some(CssCombinator::Descendant)
        } else {
            return None;
        };

        raw_segments.push((seg, combinator));
    }

    if raw_segments.is_empty() {
        return None;
    }

    let mut segments = Vec::with_capacity(raw_segments.len());
    for (raw, combinator) in raw_segments {
        let part = parse_selector_part(raw)?;
        segments.push((part, combinator));
    }
    Some(segments)
}

fn parse_selector_part(raw: &str) -> Option<CssSelectorPart> {
    let mut part = CssSelectorPart {
        tag: None,
        id: None,
        classes: Vec::new(),
        pseudo: None,
    };

    let bytes = raw.as_bytes();
    let mut i = 0usize;
    if bytes.is_empty() {
        return None;
    }

    if bytes[i] == b'*' {
        i += 1;
    } else if !matches!(bytes[i], b'.' | b'#' | b':') {
        let start = i;
        while i < bytes.len() && is_selector_ident_char(bytes[i]) {
            i += 1;
        }
        if i == start {
            return None;
        }
        part.tag = Some(raw[start..i].to_ascii_lowercase());
    }

    while i < bytes.len() {
        match bytes[i] {
            b'.' => {
                i += 1;
                let start = i;
                while i < bytes.len() && is_selector_ident_char(bytes[i]) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                part.classes.push(raw[start..i].to_string());
            }
            b'#' => {
                if part.id.is_some() {
                    return None;
                }
                i += 1;
                let start = i;
                while i < bytes.len() && is_selector_ident_char(bytes[i]) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                part.id = Some(raw[start..i].to_string());
            }
            b':' => {
                if part.pseudo.is_some() {
                    return None;
                }
                i += 1;
                // Reject pseudo-elements like `::before` / `::after`.
                if bytes.get(i) == Some(&b':') {
                    return None;
                }
                let start = i;
                while i < bytes.len() && is_selector_ident_char(bytes[i]) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let name = raw[start..i].to_ascii_lowercase();
                let arg = if bytes.get(i) == Some(&b'(') {
                    let close_rel = find_matching_paren(&raw[i..], 1)?;
                    let inner = &raw[i + 1..i + close_rel];
                    i += close_rel + 1;
                    Some(inner)
                } else {
                    None
                };
                part.pseudo = Some(parse_pseudo_selector(&name, arg)?);
            }
            _ => return None,
        }
    }

    Some(part)
}

fn is_selector_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn parse_pseudo_selector(name: &str, arg: Option<&str>) -> Option<PseudoSelector> {
    match (name, arg) {
        ("hover", None) => Some(PseudoSelector::Hover),
        ("focus" | "focus-visible", None) => Some(PseudoSelector::Focus),
        ("active", None) => Some(PseudoSelector::Active),
        ("disabled", None) => Some(PseudoSelector::Disabled),
        ("first-child", None) => Some(PseudoSelector::FirstChild),
        ("last-child", None) => Some(PseudoSelector::LastChild),
        ("nth-child", Some(raw_arg)) => {
            let normalized: String = raw_arg
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            match normalized.as_str() {
                "odd" | "2n+1" => Some(PseudoSelector::NthChildOdd),
                "even" | "2n" | "2n+0" => Some(PseudoSelector::NthChildEven),
                _ => None,
            }
        }
        _ => None,
    }
}

fn merge_rule_entry(target: &mut NativeStyle, rule_style: &NativeStyle, pseudo: PseudoState) {
    let slot = match pseudo {
        PseudoState::Base => {
            *target = target.merge(rule_style);
            return;
        }
        PseudoState::Hover => &mut target.hover,
        PseudoState::Focus => &mut target.focus,
        PseudoState::Active => &mut target.active,
        PseudoState::Disabled => &mut target.disabled,
    };
    let merged = match slot {
        Some(existing) => existing.merge(rule_style),
        None => rule_style.clone(),
    };
    *slot = Some(Box::new(merged));
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q as char {
                in_quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'\'' || b == b'"' {
            in_quote = Some(b);
            out.push(b as char);
            i += 1;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn find_outside_quotes(input: &str, needle: char) -> Option<usize> {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            in_quote = Some(ch);
        } else if ch == needle {
            return Some(idx);
        }
    }
    None
}

fn find_matching_brace(input: &str, start_after_open: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in input[start_after_open..].char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start_after_open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_matching_paren(input: &str, start_after_open: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in input[start_after_open..].char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start_after_open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_once_top_level(input: &str, sep: char) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == sep && depth == 0 => {
                return Some((&input[..idx], &input[idx + ch.len_utf8()..]));
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(input: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;

    for (idx, ch) in input.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == sep && depth == 0 => {
                let seg = input[start..idx].trim();
                if !seg.is_empty() {
                    parts.push(seg);
                }
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }

    let tail = input[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn split_ws_top_level(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut start = None;

    for (idx, ch) in input.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                if start.is_none() {
                    start = Some(idx);
                }
                in_quote = Some(ch);
            }
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
            }
            c if c.is_ascii_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    parts.push(&input[s..idx]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }

    if let Some(s) = start {
        parts.push(&input[s..]);
    }
    parts
}
