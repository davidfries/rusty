use crate::colors::parse_color;
use crate::types::{
    AlignItems, AlignSelf, BoxShadow, Color, CssStylesheet, Cursor, Dimension, Display, Edges,
    FlexDirection, FlexWrap, FontWeight, JustifyContent, NativeStyle, Overflow, Position,
    TextAlign,
};

/// Parse a CSS dimension (`auto`, `0`, `<n>px`, `<n>rem`, `<n>em`, `<n>%`, `<n>vw`, `<n>vh`).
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
    if let Some(num) = s.strip_suffix('%') {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Percent(v));
    }
    if let Some(num) = s.strip_suffix("vw") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Vw(v));
    }
    if let Some(num) = s.strip_suffix("vh") {
        let v = parse_finite_f32(num)?;
        return Some(Dimension::Vh(v));
    }

    None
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
        "align-items" => {
            let ai = match val_lower.as_str() {
                "stretch" => AlignItems::Stretch,
                "flex-start" | "start" => AlignItems::FlexStart,
                "flex-end" | "end" => AlignItems::FlexEnd,
                "center" => AlignItems::Center,
                "baseline" => AlignItems::Baseline,
                _ => return false,
            };
            style.align_items = Some(ai);
            true
        }
        "align-self" => {
            let a = match val_lower.as_str() {
                "auto" => AlignSelf::Auto,
                "stretch" => AlignSelf::Stretch,
                "flex-start" | "start" => AlignSelf::FlexStart,
                "flex-end" | "end" => AlignSelf::FlexEnd,
                "center" => AlignSelf::Center,
                "baseline" => AlignSelf::Baseline,
                _ => return false,
            };
            style.align_self = Some(a);
            true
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
        "grid-template-columns" => match parse_grid_columns(&val_lower) {
            Some(cols) => {
                style.grid_columns = Some(cols);
                true
            }
            None => false,
        },
        "position" => {
            let p = match val_lower.as_str() {
                "relative" | "static" => Position::Relative,
                "absolute" | "fixed" | "sticky" => Position::Absolute,
                _ => return false,
            };
            style.position = Some(p);
            true
        }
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
            match parse_color(val) {
                Some(c) => {
                    style.background_color = Some(c);
                    true
                }
                None => false,
            }
        }
        "color" => match parse_color(val) {
            Some(c) => {
                style.color = Some(c);
                true
            }
            None => false,
        },
        "border" => apply_border_shorthand(style, val),
        "border-width" => match parse_border_width(&val_lower) {
            Some(w) => {
                style.border_width = Some(w);
                true
            }
            None => false,
        },
        "border-color" => match parse_color(val) {
            Some(c) => {
                style.border_color = Some(c);
                true
            }
            None => false,
        },
        "border-radius" => {
            let parts = split_ws_top_level(&val_lower);
            if parts.is_empty() {
                return false;
            }
            let first = parse_px(parts[0]);
            if parts.iter().all(|p| parse_px(p).is_some())
                && let Some(r) = first
            {
                style.border_radius = Some(r);
                true
            } else {
                false
            }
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
                _ => return false,
            };
            style.cursor = Some(c);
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
        "text-decoration" | "text-decoration-line" => {
            if val_lower == "none" {
                style.text_decoration_line_through = Some(false);
                style.text_decoration_underline = Some(false);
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
                    _ => {}
                }
            }
            matched
        }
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

fn parse_grid_columns(val: &str) -> Option<u16> {
    if let Some(rest) = val.strip_prefix("repeat(")
        && let Some(inner) = rest.strip_suffix(')')
    {
        let count_str = inner.split(',').next()?.trim();
        let count: u16 = count_str.parse().ok()?;
        return (count > 0).then_some(count);
    }

    let tracks = split_ws_top_level(val);
    let count = u16::try_from(tracks.len()).ok()?;
    (count > 0).then_some(count)
}

fn parse_overflow(val: &str) -> Option<Overflow> {
    match val {
        "visible" => Some(Overflow::Visible),
        "hidden" | "clip" => Some(Overflow::Hidden),
        "scroll" | "auto" => Some(Overflow::Scroll),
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

fn apply_border_shorthand(style: &mut NativeStyle, val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    if lower == "none" || lower == "0" {
        style.border_width = Some(0.0);
        return true;
    }

    let tokens = split_ws_top_level(val);
    let mut matched = false;
    for tok in tokens {
        let tok_lower = tok.to_ascii_lowercase();
        if matches!(
            tok_lower.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) {
            continue;
        }
        if tok_lower == "none" {
            style.border_width = Some(0.0);
            matched = true;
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

fn apply_box_shadow(style: &mut NativeStyle, val: &str) -> bool {
    if val.eq_ignore_ascii_case("none") {
        style.box_shadow = Some(BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::TRANSPARENT,
        });
        return true;
    }

    let first_layer = split_top_level(val, ',').into_iter().next().unwrap_or("");
    let tokens = split_ws_top_level(first_layer);
    let mut lengths = Vec::new();
    let mut color = None;

    for tok in tokens {
        if tok.eq_ignore_ascii_case("inset") {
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

    style.box_shadow = Some(BoxShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        color: color.unwrap_or(Color::rgba(0, 0, 0, 64)),
    });
    true
}

/// Parse a CSS stylesheet into class/tag maps and collect warnings for unsupported properties.
pub fn parse_css(input: &str) -> CssStylesheet {
    let cleaned = strip_comments(input);
    let mut sheet = CssStylesheet::default();
    let mut pos = 0;

    while pos < cleaned.len() {
        let rest = &cleaned[pos..];
        let trimmed_start = rest.trim_start();
        pos = cleaned.len() - trimmed_start.len();
        if pos >= cleaned.len() {
            break;
        }

        let rest = &cleaned[pos..];
        let next_brace = rest.find('{');
        let next_semi = rest.find(';');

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
        let Some(close_abs) = find_matching_brace(&cleaned, body_start) else {
            break;
        };
        let body = &cleaned[body_start..close_abs];
        pos = close_abs + 1;

        if prelude.is_empty() || prelude.starts_with('@') {
            continue;
        }

        let mut rule_style = NativeStyle::new();
        for decl in body.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let Some((prop, val)) = decl.split_once(':') else {
                continue;
            };
            if !apply_css_property(&mut rule_style, prop, val) {
                sheet.warnings.push(format!(
                    "unsupported CSS property or value: {}: {}",
                    prop.trim(),
                    val.trim()
                ));
            }
        }

        if rule_style.is_default() {
            continue;
        }

        for raw_sel in prelude.split(',') {
            apply_selector_rule(&mut sheet, raw_sel.trim(), &rule_style);
        }
    }

    sheet
}

fn apply_selector_rule(sheet: &mut CssStylesheet, selector: &str, rule_style: &NativeStyle) {
    if selector.is_empty() {
        return;
    }

    let (base, is_hover) = match selector.strip_suffix(":hover") {
        Some(b) => (b.trim(), true),
        None => (selector, false),
    };

    if base.is_empty()
        || base.contains(char::is_whitespace)
        || base.contains(['>', '+', '~', ':', '['])
    {
        return;
    }

    if let Some(class_name) = base.strip_prefix('.') {
        if !class_name.is_empty() && !class_name.contains(['.', '#']) {
            merge_rule_entry(
                sheet.classes.entry(class_name.to_string()).or_default(),
                rule_style,
                is_hover,
            );
        }
    } else if let Some(id_name) = base.strip_prefix('#') {
        if !id_name.is_empty() && !id_name.contains(['.', '#']) {
            merge_rule_entry(
                sheet.classes.entry(format!("#{id_name}")).or_default(),
                rule_style,
                is_hover,
            );
        }
    } else if base
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        let tag = base.to_ascii_lowercase();
        merge_rule_entry(sheet.tags.entry(tag).or_default(), rule_style, is_hover);
    }
}

fn merge_rule_entry(target: &mut NativeStyle, rule_style: &NativeStyle, is_hover: bool) {
    if is_hover {
        let merged_hover = match &target.hover {
            Some(existing) => existing.merge(rule_style),
            None => rule_style.clone(),
        };
        target.hover = Some(Box::new(merged_hover));
    } else {
        *target = target.merge(rule_style);
    }
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 2..];
        match after_start.find("*/") {
            Some(end) => rest = &after_start[end + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn find_matching_brace(input: &str, start_after_open: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (offset, ch) in input[start_after_open..].char_indices() {
        match ch {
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

fn split_top_level(input: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;

    for (idx, ch) in input.char_indices() {
        match ch {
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
    let mut start = None;

    for (idx, ch) in input.char_indices() {
        match ch {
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
