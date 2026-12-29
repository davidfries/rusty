use crate::colors::{parse_color, tailwind_color};
use crate::css::{parse_dimension, parse_px};
use crate::types::{
    AlignItems, AlignSelf, BoxShadow, Color, Cursor, Dimension, Display, Edges, FlexDirection,
    FlexWrap, FontWeight, JustifyContent, NativeStyle, Overflow, Position, TextAlign,
};

/// Parse a single Tailwind utility class token (including `hover:`, `focus:`, `sm:`, `md:`, `lg:`).
pub fn parse_tailwind_class(token: &str) -> Option<NativeStyle> {
    let tok = token.trim();
    if tok.is_empty() {
        return None;
    }

    if let Some(rest) = tok.strip_prefix("hover:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            hover: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("focus:") {
        // Validate syntax while avoiding noisy warnings or altering base visuals.
        let _ = parse_tailwind_class(rest);
        return Some(NativeStyle::new());
    }

    for prefix in ["sm:", "md:", "lg:"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            return parse_tailwind_class(rest);
        }
    }

    let mut style = NativeStyle::new();
    if apply_utility(&mut style, tok) {
        Some(style)
    } else {
        None
    }
}

/// Parse a space-separated Tailwind class list into a merged `NativeStyle`
/// and a list of unrecognized class tokens.
pub fn parse_tailwind_classes(classes: &str) -> (NativeStyle, Vec<String>) {
    let mut style = NativeStyle::new();
    let mut unknown = Vec::new();

    for token in classes.split_whitespace() {
        match parse_tailwind_class(token) {
            Some(parsed) => style = style.merge(&parsed),
            None => unknown.push(token.to_string()),
        }
    }

    (style, unknown)
}

fn apply_utility(s: &mut NativeStyle, tok: &str) -> bool {
    // Handle exact keyword utilities first.
    match tok {
        // Display
        "flex" | "inline-flex" => {
            s.display = Some(Display::Flex);
            return true;
        }
        "grid" | "inline-grid" => {
            s.display = Some(Display::Grid);
            return true;
        }
        "block" => {
            s.display = Some(Display::Block);
            return true;
        }
        "inline" | "inline-block" => {
            s.display = Some(Display::Inline);
            return true;
        }
        "hidden" => {
            s.display = Some(Display::None);
            return true;
        }

        // Flex direction & wrap
        "flex-row" => {
            s.flex_direction = Some(FlexDirection::Row);
            return true;
        }
        "flex-col" => {
            s.flex_direction = Some(FlexDirection::Column);
            return true;
        }
        "flex-row-reverse" => {
            s.flex_direction = Some(FlexDirection::RowReverse);
            return true;
        }
        "flex-col-reverse" => {
            s.flex_direction = Some(FlexDirection::ColumnReverse);
            return true;
        }
        "flex-wrap" => {
            s.flex_wrap = Some(FlexWrap::Wrap);
            return true;
        }
        "flex-wrap-reverse" => {
            s.flex_wrap = Some(FlexWrap::WrapReverse);
            return true;
        }
        "flex-nowrap" => {
            s.flex_wrap = Some(FlexWrap::NoWrap);
            return true;
        }

        // Flex shorthand, grow, shrink
        "flex-1" => {
            s.flex_grow = Some(1.0);
            s.flex_shrink = Some(1.0);
            s.flex_basis = Some(Dimension::Px(0.0));
            return true;
        }
        "flex-auto" => {
            s.flex_grow = Some(1.0);
            s.flex_shrink = Some(1.0);
            s.flex_basis = Some(Dimension::Auto);
            return true;
        }
        "flex-initial" => {
            s.flex_grow = Some(0.0);
            s.flex_shrink = Some(1.0);
            s.flex_basis = Some(Dimension::Auto);
            return true;
        }
        "flex-none" => {
            s.flex_grow = Some(0.0);
            s.flex_shrink = Some(0.0);
            s.flex_basis = Some(Dimension::Auto);
            return true;
        }
        "grow" | "flex-grow" => {
            s.flex_grow = Some(1.0);
            return true;
        }
        "grow-0" | "flex-grow-0" => {
            s.flex_grow = Some(0.0);
            return true;
        }
        "shrink" | "flex-shrink" => {
            s.flex_shrink = Some(1.0);
            return true;
        }
        "shrink-0" | "flex-shrink-0" => {
            s.flex_shrink = Some(0.0);
            return true;
        }

        // Position
        "relative" => {
            s.position = Some(Position::Relative);
            return true;
        }
        "absolute" | "fixed" | "sticky" => {
            s.position = Some(Position::Absolute);
            return true;
        }

        // Border & radius defaults
        "border" => {
            s.border_width = Some(1.0);
            return true;
        }
        "rounded" => {
            s.border_radius = Some(4.0);
            return true;
        }

        // Shadow default
        "shadow" => {
            s.box_shadow = Some(BoxShadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: Color::rgba(0, 0, 0, 26),
            });
            return true;
        }

        // Text decoration
        "line-through" => {
            s.text_decoration_line_through = Some(true);
            return true;
        }
        "underline" => {
            s.text_decoration_underline = Some(true);
            return true;
        }
        "no-underline" => {
            s.text_decoration_underline = Some(false);
            s.text_decoration_line_through = Some(false);
            return true;
        }

        _ => {}
    }

    // Alignment
    if let Some(v) = tok.strip_prefix("items-") {
        s.align_items = Some(match v {
            "start" => AlignItems::FlexStart,
            "end" => AlignItems::FlexEnd,
            "center" => AlignItems::Center,
            "baseline" => AlignItems::Baseline,
            "stretch" => AlignItems::Stretch,
            _ => return false,
        });
        return true;
    }
    if let Some(v) = tok.strip_prefix("justify-") {
        s.justify_content = Some(match v {
            "start" => JustifyContent::FlexStart,
            "end" => JustifyContent::FlexEnd,
            "center" => JustifyContent::Center,
            "between" => JustifyContent::SpaceBetween,
            "around" => JustifyContent::SpaceAround,
            "evenly" => JustifyContent::SpaceEvenly,
            _ => return false,
        });
        return true;
    }
    if let Some(v) = tok.strip_prefix("self-") {
        s.align_self = Some(match v {
            "auto" => AlignSelf::Auto,
            "start" => AlignSelf::FlexStart,
            "end" => AlignSelf::FlexEnd,
            "center" => AlignSelf::Center,
            "stretch" => AlignSelf::Stretch,
            "baseline" => AlignSelf::Baseline,
            _ => return false,
        });
        return true;
    }

    // Grid columns
    if let Some(v) = tok.strip_prefix("grid-cols-") {
        if let Ok(n) = v.parse::<u16>()
            && (1..=12).contains(&n)
        {
            s.grid_columns = Some(n);
            return true;
        }
        return false;
    }

    // Inset / offsets
    let (negative, body) = match tok.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, tok),
    };
    if let Some(v) = body.strip_prefix("inset-")
        && let Some(dim) = tw_signed_dim(v, negative)
    {
        s.inset = Edges::all(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("top-")
        && let Some(dim) = tw_signed_dim(v, negative)
    {
        s.inset.top = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("right-")
        && let Some(dim) = tw_signed_dim(v, negative)
    {
        s.inset.right = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("bottom-")
        && let Some(dim) = tw_signed_dim(v, negative)
    {
        s.inset.bottom = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("left-")
        && let Some(dim) = tw_signed_dim(v, negative)
    {
        s.inset.left = Some(dim);
        return true;
    }

    // Margin (supports `auto` and negative values)
    if apply_margin(s, body, negative) {
        return true;
    }
    if negative {
        return false;
    }

    // Gap / space
    if let Some(v) = tok.strip_prefix("gap-x-") {
        return set_px(&mut s.column_gap, v);
    }
    if let Some(v) = tok.strip_prefix("gap-y-") {
        return set_px(&mut s.row_gap, v);
    }
    if let Some(v) = tok.strip_prefix("gap-") {
        return set_px(&mut s.gap, v);
    }
    if let Some(v) = tok.strip_prefix("space-y-") {
        return set_px(&mut s.row_gap, v);
    }
    if let Some(v) = tok.strip_prefix("space-x-") {
        return set_px(&mut s.column_gap, v);
    }

    // Padding
    if apply_padding(s, tok) {
        return true;
    }

    // Sizing
    if let Some(v) = tok.strip_prefix("min-w-") {
        return set_dim(&mut s.min_width, v, Dimension::Vw(100.0));
    }
    if let Some(v) = tok.strip_prefix("max-w-") {
        if let Some(d) = tw_max_width(v) {
            s.max_width = Some(d);
            return true;
        }
        return false;
    }
    if let Some(v) = tok.strip_prefix("min-h-") {
        return set_dim(&mut s.min_height, v, Dimension::Vh(100.0));
    }
    if let Some(v) = tok.strip_prefix("max-h-") {
        if v == "none" {
            s.max_height = Some(Dimension::Auto);
            return true;
        }
        return set_dim(&mut s.max_height, v, Dimension::Vh(100.0));
    }
    if let Some(v) = tok.strip_prefix("w-") {
        return set_dim(&mut s.width, v, Dimension::Vw(100.0));
    }
    if let Some(v) = tok.strip_prefix("h-") {
        return set_dim(&mut s.height, v, Dimension::Vh(100.0));
    }

    // Colors
    if let Some(v) = tok.strip_prefix("bg-") {
        if let Some(c) = tw_color(v) {
            s.background_color = Some(c);
            return true;
        }
        return false;
    }

    // Borders
    if let Some(v) = tok.strip_prefix("border-") {
        match v {
            "0" | "t-0" | "b-0" | "l-0" | "r-0" | "x-0" | "y-0" => {
                s.border_width = Some(0.0);
                return true;
            }
            "t" | "b" | "l" | "r" | "x" | "y" => {
                s.border_width = Some(1.0);
                return true;
            }
            "2" | "t-2" | "b-2" | "l-2" | "r-2" | "x-2" | "y-2" => {
                s.border_width = Some(2.0);
                return true;
            }
            "4" | "t-4" | "b-4" | "l-4" | "r-4" | "x-4" | "y-4" => {
                s.border_width = Some(4.0);
                return true;
            }
            "8" | "t-8" | "b-8" | "l-8" | "r-8" | "x-8" | "y-8" => {
                s.border_width = Some(8.0);
                return true;
            }
            _ => {}
        }
        if let Some(inner) = strip_brackets(v) {
            if let Some(px) = parse_px(inner) {
                s.border_width = Some(px);
                return true;
            }
            if let Some(c) = parse_color(inner) {
                s.border_color = Some(c);
                return true;
            }
        }
        if let Some(c) = tw_color(v) {
            s.border_color = Some(c);
            return true;
        }
        return false;
    }

    // Border radius
    if let Some(v) = tok.strip_prefix("rounded-") {
        let r = match v {
            "none" => 0.0,
            "sm" => 2.0,
            "md" => 6.0,
            "lg" => 8.0,
            "xl" => 12.0,
            "2xl" => 16.0,
            "3xl" => 24.0,
            "full" => 9999.0,
            other => match strip_brackets(other).and_then(parse_px) {
                Some(px) => px,
                None => return false,
            },
        };
        s.border_radius = Some(r);
        return true;
    }

    // Shadows
    if let Some(v) = tok.strip_prefix("shadow-") {
        s.box_shadow = Some(match v {
            "none" => BoxShadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 0.0,
                spread: 0.0,
                color: Color::TRANSPARENT,
            },
            "sm" => BoxShadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::rgba(0, 0, 0, 13),
            },
            "md" => BoxShadow {
                offset_x: 0.0,
                offset_y: 4.0,
                blur: 6.0,
                spread: -1.0,
                color: Color::rgba(0, 0, 0, 26),
            },
            "lg" => BoxShadow {
                offset_x: 0.0,
                offset_y: 10.0,
                blur: 15.0,
                spread: -3.0,
                color: Color::rgba(0, 0, 0, 26),
            },
            "xl" => BoxShadow {
                offset_x: 0.0,
                offset_y: 20.0,
                blur: 25.0,
                spread: -5.0,
                color: Color::rgba(0, 0, 0, 26),
            },
            "2xl" => BoxShadow {
                offset_x: 0.0,
                offset_y: 25.0,
                blur: 50.0,
                spread: -12.0,
                color: Color::rgba(0, 0, 0, 64),
            },
            _ => return false,
        });
        return true;
    }

    // Opacity
    if let Some(v) = tok.strip_prefix("opacity-") {
        if let Some(inner) = strip_brackets(v)
            && let Ok(n) = inner.parse::<f32>()
            && n.is_finite()
        {
            s.opacity = Some(n.clamp(0.0, 1.0));
            return true;
        }
        if let Ok(n) = v.parse::<f32>()
            && n.is_finite()
            && (0.0..=100.0).contains(&n)
        {
            s.opacity = Some(n / 100.0);
            return true;
        }
        return false;
    }

    // Typography: font weight
    if let Some(v) = tok.strip_prefix("font-") {
        s.font_weight = Some(match v {
            "normal" => FontWeight::Normal,
            "medium" => FontWeight::Medium,
            "semibold" => FontWeight::SemiBold,
            "bold" => FontWeight::Bold,
            _ => return false,
        });
        return true;
    }

    // Typography: text size, alignment, color
    if let Some(v) = tok.strip_prefix("text-") {
        match v {
            "xs" => {
                s.font_size = Some(12.0);
                return true;
            }
            "sm" => {
                s.font_size = Some(14.0);
                return true;
            }
            "base" => {
                s.font_size = Some(16.0);
                return true;
            }
            "lg" => {
                s.font_size = Some(18.0);
                return true;
            }
            "xl" => {
                s.font_size = Some(20.0);
                return true;
            }
            "2xl" => {
                s.font_size = Some(24.0);
                return true;
            }
            "3xl" => {
                s.font_size = Some(30.0);
                return true;
            }
            "4xl" => {
                s.font_size = Some(36.0);
                return true;
            }
            "5xl" => {
                s.font_size = Some(48.0);
                return true;
            }
            "left" => {
                s.text_align = Some(TextAlign::Left);
                return true;
            }
            "center" => {
                s.text_align = Some(TextAlign::Center);
                return true;
            }
            "right" => {
                s.text_align = Some(TextAlign::Right);
                return true;
            }
            _ => {}
        }
        if let Some(inner) = strip_brackets(v) {
            if let Some(px) = parse_px(inner) {
                s.font_size = Some(px);
                return true;
            }
            if let Some(c) = parse_color(inner) {
                s.color = Some(c);
                return true;
            }
        }
        if let Some(c) = tw_color(v) {
            s.color = Some(c);
            return true;
        }
        return false;
    }

    // Line height
    if let Some(v) = tok.strip_prefix("leading-") {
        let lh = match v {
            "none" => 1.0,
            "tight" => 1.25,
            "snug" => 1.375,
            "normal" => 1.5,
            "relaxed" => 1.625,
            "loose" => 2.0,
            other => {
                if let Some(inner) = strip_brackets(other) {
                    if let Some(px) = parse_px(inner) {
                        px
                    } else if let Ok(n) = inner.parse::<f32>()
                        && n.is_finite()
                    {
                        n
                    } else {
                        return false;
                    }
                } else if let Some(px) = tw_spacing(other) {
                    px
                } else {
                    return false;
                }
            }
        };
        s.line_height = Some(lh);
        return true;
    }

    // Letter spacing
    if let Some(v) = tok.strip_prefix("tracking-") {
        let ls = match v {
            "tighter" => -0.8,
            "tight" => -0.4,
            "normal" => 0.0,
            "wide" => 0.4,
            "wider" => 0.8,
            "widest" => 1.6,
            other => match strip_brackets(other).and_then(parse_px) {
                Some(px) => px,
                None => return false,
            },
        };
        s.letter_spacing = Some(ls);
        return true;
    }

    // Overflow
    if let Some(v) = tok.strip_prefix("overflow-") {
        if let Some(rest) = v.strip_prefix("y-") {
            if let Some(ov) = tw_overflow(rest) {
                s.overflow_y = Some(ov);
                return true;
            }
            return false;
        }
        if let Some(rest) = v.strip_prefix("x-") {
            if let Some(ov) = tw_overflow(rest) {
                s.overflow_x = Some(ov);
                return true;
            }
            return false;
        }
        if let Some(ov) = tw_overflow(v) {
            s.overflow_x = Some(ov);
            s.overflow_y = Some(ov);
            return true;
        }
        return false;
    }

    // Cursor
    if let Some(v) = tok.strip_prefix("cursor-") {
        s.cursor = Some(match v {
            "pointer" => Cursor::Pointer,
            "default" => Cursor::Default,
            "text" => Cursor::Text,
            "not-allowed" => Cursor::NotAllowed,
            _ => return false,
        });
        return true;
    }

    false
}

fn apply_padding(s: &mut NativeStyle, tok: &str) -> bool {
    if let Some(v) = tok.strip_prefix("p-") {
        if let Some(px) = tw_spacing(v) {
            s.padding = Edges::all(Dimension::Px(px));
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("px-") {
        if let Some(px) = tw_spacing(v) {
            let d = Dimension::Px(px);
            s.padding.left = Some(d);
            s.padding.right = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("py-") {
        if let Some(px) = tw_spacing(v) {
            let d = Dimension::Px(px);
            s.padding.top = Some(d);
            s.padding.bottom = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("pt-") {
        if let Some(px) = tw_spacing(v) {
            s.padding.top = Some(Dimension::Px(px));
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("pr-") {
        if let Some(px) = tw_spacing(v) {
            s.padding.right = Some(Dimension::Px(px));
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("pb-") {
        if let Some(px) = tw_spacing(v) {
            s.padding.bottom = Some(Dimension::Px(px));
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("pl-")
        && let Some(px) = tw_spacing(v)
    {
        s.padding.left = Some(Dimension::Px(px));
        return true;
    }
    false
}

fn apply_margin(s: &mut NativeStyle, tok: &str, negative: bool) -> bool {
    if let Some(v) = tok.strip_prefix("m-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin = Edges::all(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("mx-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin.left = Some(d);
            s.margin.right = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("my-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin.top = Some(d);
            s.margin.bottom = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("mt-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin.top = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("mr-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin.right = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("mb-") {
        if let Some(d) = tw_signed_dim(v, negative) {
            s.margin.bottom = Some(d);
            return true;
        }
    } else if let Some(v) = tok.strip_prefix("ml-")
        && let Some(d) = tw_signed_dim(v, negative)
    {
        s.margin.left = Some(d);
        return true;
    }
    false
}

fn tw_overflow(val: &str) -> Option<Overflow> {
    match val {
        "hidden" => Some(Overflow::Hidden),
        "scroll" | "auto" => Some(Overflow::Scroll),
        "visible" => Some(Overflow::Visible),
        _ => None,
    }
}

fn set_px(slot: &mut Option<f32>, val: &str) -> bool {
    match tw_spacing(val) {
        Some(px) => {
            *slot = Some(px);
            true
        }
        None => false,
    }
}

fn set_dim(slot: &mut Option<Dimension>, val: &str, screen_dim: Dimension) -> bool {
    match tw_size(val, screen_dim) {
        Some(d) => {
            *slot = Some(d);
            true
        }
        None => false,
    }
}

fn tw_signed_dim(val: &str, negative: bool) -> Option<Dimension> {
    if val == "auto" {
        return (!negative).then_some(Dimension::Auto);
    }
    let px = tw_spacing(val)?;
    Some(Dimension::Px(if negative { -px } else { px }))
}

fn tw_spacing(val: &str) -> Option<f32> {
    if let Some(inner) = strip_brackets(val) {
        return parse_px(inner);
    }

    let px = match val {
        "0" => 0.0,
        "px" => 1.0,
        "0.5" => 2.0,
        "1" => 4.0,
        "1.5" => 6.0,
        "2" => 8.0,
        "2.5" => 10.0,
        "3" => 12.0,
        "3.5" => 14.0,
        "4" => 16.0,
        "5" => 20.0,
        "6" => 24.0,
        "7" => 28.0,
        "8" => 32.0,
        "9" => 36.0,
        "10" => 40.0,
        "11" => 44.0,
        "12" => 48.0,
        "14" => 56.0,
        "16" => 64.0,
        "20" => 80.0,
        "24" => 96.0,
        "28" => 112.0,
        "32" => 128.0,
        "36" => 144.0,
        "40" => 160.0,
        "44" => 176.0,
        "48" => 192.0,
        "52" => 208.0,
        "56" => 224.0,
        "60" => 240.0,
        "64" => 256.0,
        "72" => 288.0,
        "80" => 320.0,
        "96" => 384.0,
        _ => return None,
    };
    Some(px)
}

fn tw_size(val: &str, screen_dim: Dimension) -> Option<Dimension> {
    match val {
        "auto" | "fit" | "min" | "max" => return Some(Dimension::Auto),
        "full" => return Some(Dimension::Percent(100.0)),
        "screen" => return Some(screen_dim),
        _ => {}
    }

    if let Some(inner) = strip_brackets(val) {
        return parse_dimension(inner);
    }

    if let Some((num_s, den_s)) = val.split_once('/') {
        let num: f32 = num_s.parse().ok()?;
        let den: f32 = den_s.parse().ok()?;
        if num.is_finite() && den.is_finite() && num >= 0.0 && den > 0.0 {
            return Some(Dimension::Percent((num / den) * 100.0));
        }
        return None;
    }

    tw_spacing(val).map(Dimension::Px)
}

fn tw_max_width(val: &str) -> Option<Dimension> {
    let px = match val {
        "none" => return Some(Dimension::Auto),
        "xs" => 320.0,
        "sm" => 384.0,
        "md" => 448.0,
        "lg" => 512.0,
        "xl" => 576.0,
        "2xl" => 672.0,
        "3xl" => 768.0,
        "4xl" => 896.0,
        "5xl" => 1024.0,
        "6xl" => 1152.0,
        "7xl" => 1280.0,
        "screen-sm" => 640.0,
        "screen-md" => 768.0,
        "screen-lg" => 1024.0,
        "screen-xl" => 1280.0,
        "screen-2xl" => 1536.0,
        other => return tw_size(other, Dimension::Vw(100.0)),
    };
    Some(Dimension::Px(px))
}

fn tw_color(val: &str) -> Option<Color> {
    let (base, opacity) = match val.split_once('/') {
        Some((b, op)) => {
            let pct: f32 = op.parse().ok()?;
            if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                return None;
            }
            (b, Some(pct / 100.0))
        }
        None => (val, None),
    };

    let mut color = if let Some(inner) = strip_brackets(base) {
        parse_color(inner)?
    } else {
        tailwind_color(base)?
    };

    if let Some(op) = opacity {
        color.a = (color.a as f32 * op).round().clamp(0.0, 255.0) as u8;
    }

    Some(color)
}

fn strip_brackets(val: &str) -> Option<&str> {
    val.strip_prefix('[')?.strip_suffix(']')
}
