use crate::colors::{parse_color, tailwind_color};
use crate::css::{parse_dimension, parse_grid_tracks, parse_px};
use crate::types::{
    AlignItems, AlignSelf, BorderStyle, BoxShadow, Breakpoint, Color, Cursor, Dimension, Display,
    Edges, FlexDirection, FlexWrap, FontFamily, FontVariantNumeric, FontWeight, GradientStop,
    GridTrack, JustifyContent, LinearGradient, NativeStyle, ObjectFit, Overflow, PointerEvents,
    Position, RadialGradient, TextAlign, TextTransform, TouchAction, Visibility, WhiteSpace,
};

#[derive(Default)]
pub(crate) struct GradientBuilder {
    angle_deg: Option<f32>,
    is_radial: bool,
    from_color: Option<Color>,
    from_pos: Option<f32>,
    via_color: Option<Color>,
    via_pos: Option<f32>,
    to_color: Option<Color>,
    to_pos: Option<f32>,
}

impl GradientBuilder {
    pub(crate) fn consume(&mut self, tok: &str) -> bool {
        let tok = tok.strip_prefix('!').unwrap_or(tok);
        if tok == "bg-radial" {
            self.is_radial = true;
            return true;
        }
        if let Some(dir) = tok.strip_prefix("bg-gradient-to-")
            && let Some(angle) = tw_gradient_angle(dir)
        {
            self.angle_deg = Some(angle);
            self.is_radial = false;
            return true;
        }
        if let Some(rest) = tok.strip_prefix("from-") {
            if let Some(pos) = parse_gradient_stop_pct(rest) {
                self.from_pos = Some(pos);
                return true;
            }
            if let Some(c) = tw_color(rest) {
                self.from_color = Some(c);
                return true;
            }
            return false;
        }
        if let Some(rest) = tok.strip_prefix("via-") {
            if let Some(pos) = parse_gradient_stop_pct(rest) {
                self.via_pos = Some(pos);
                return true;
            }
            if let Some(c) = tw_color(rest) {
                self.via_color = Some(c);
                return true;
            }
            return false;
        }
        if let Some(rest) = tok.strip_prefix("to-") {
            if let Some(pos) = parse_gradient_stop_pct(rest) {
                self.to_pos = Some(pos);
                return true;
            }
            if let Some(c) = tw_color(rest) {
                self.to_color = Some(c);
                return true;
            }
            return false;
        }
        false
    }

    pub(crate) fn apply_to(self, style: &mut NativeStyle) {
        let mut stops = Vec::with_capacity(3);
        if let Some(color) = self.from_color {
            stops.push(GradientStop {
                color,
                position: self.from_pos,
            });
        }
        if let Some(color) = self.via_color {
            stops.push(GradientStop {
                color,
                position: self.via_pos,
            });
        }
        if let Some(color) = self.to_color {
            stops.push(GradientStop {
                color,
                position: self.to_pos,
            });
        }
        if stops.is_empty() {
            return;
        }
        if self.is_radial {
            style.background_radial_gradient = Some(RadialGradient { stops });
        } else if let Some(angle_deg) = self.angle_deg {
            style.background_gradient = Some(LinearGradient { angle_deg, stops });
        }
    }
}

fn tw_gradient_angle(dir: &str) -> Option<f32> {
    match dir {
        "t" => Some(0.0),
        "tr" => Some(45.0),
        "r" => Some(90.0),
        "br" => Some(135.0),
        "b" => Some(180.0),
        "bl" => Some(225.0),
        "l" => Some(270.0),
        "tl" => Some(315.0),
        _ => None,
    }
}

fn parse_gradient_stop_pct(val: &str) -> Option<f32> {
    let pct = val.strip_suffix('%')?;
    let v: f32 = pct.parse().ok()?;
    v.is_finite().then(|| (v / 100.0).clamp(0.0, 1.0))
}

/// Parse a single Tailwind utility class token (including `!`, `hover:`, `group-hover:`,
/// `focus:`, `active:`, `disabled:`, `first:`, `last:`, `odd:`, `even:`, `dark:`, and
/// `sm:`..`2xl:` prefixes).
pub fn parse_tailwind_class(token: &str) -> Option<NativeStyle> {
    let tok = token.trim();
    if tok.is_empty() {
        return None;
    }
    let tok = tok.strip_prefix('!').unwrap_or(tok);
    if tok.is_empty() {
        return None;
    }

    if let Some(rest) = tok.strip_prefix("group-hover:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            group_hover: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("hover:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            hover: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok
        .strip_prefix("focus-visible:")
        .or_else(|| tok.strip_prefix("focus-within:"))
        .or_else(|| tok.strip_prefix("focus:"))
    {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            focus: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("active:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            active: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("disabled:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            disabled: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("dark:") {
        return parse_tailwind_class(rest);
    }

    for (prefix, bp) in [
        ("sm:", Breakpoint::Sm),
        ("md:", Breakpoint::Md),
        ("lg:", Breakpoint::Lg),
        ("xl:", Breakpoint::Xl),
        ("2xl:", Breakpoint::Xl2),
    ] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            let inner = parse_tailwind_class(rest)?;
            let mut s = NativeStyle::new();
            s.responsive.insert(bp, inner);
            return Some(s);
        }
    }

    if let Some(rest) = tok.strip_prefix("first:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            first_child: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("last:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            last_child: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("odd:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            odd_child: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("even:") {
        let inner = parse_tailwind_class(rest)?;
        return Some(NativeStyle {
            even_child: Some(Box::new(inner)),
            ..Default::default()
        });
    }

    if let Some(rest) = tok.strip_prefix("placeholder:") {
        let _ = parse_tailwind_class(rest)?;
        return Some(NativeStyle::new());
    }

    let mut grad = GradientBuilder::default();
    if grad.consume(tok) {
        return Some(NativeStyle::new());
    }

    let mut style = NativeStyle::new();
    if apply_utility(&mut style, tok) {
        Some(style)
    } else {
        None
    }
}

/// Parse a space-separated Tailwind class list into a merged `NativeStyle`
/// (assembling gradient tokens into `background_gradient`) and a list of
/// unrecognized class tokens.
pub fn parse_tailwind_classes(classes: &str) -> (NativeStyle, Vec<String>) {
    let mut style = NativeStyle::new();
    let mut unknown = Vec::new();
    let mut grad = GradientBuilder::default();

    for token in classes.split_whitespace() {
        if grad.consume(token) {
            continue;
        }
        match parse_tailwind_class(token) {
            Some(parsed) => style = style.merge(&parsed),
            None => unknown.push(token.to_string()),
        }
    }

    grad.apply_to(&mut style);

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
        "relative" | "static" => {
            s.position = Some(Position::Relative);
            return true;
        }
        "absolute" => {
            s.position = Some(Position::Absolute);
            return true;
        }
        "fixed" => {
            s.position = Some(Position::Fixed);
            return true;
        }
        "sticky" => {
            s.position = Some(Position::Sticky);
            return true;
        }

        // Border & radius defaults
        "border" => {
            s.border_width = Some(1.0);
            return true;
        }
        "border-solid" => {
            s.border_style = Some(BorderStyle::Solid);
            return true;
        }
        "border-dashed" => {
            s.border_style = Some(BorderStyle::Dashed);
            return true;
        }
        "border-dotted" => {
            s.border_style = Some(BorderStyle::Dotted);
            return true;
        }
        "border-none" => {
            s.border_style = Some(BorderStyle::None);
            s.border_width = Some(0.0);
            return true;
        }
        "rounded" => {
            s.border_radius = Some(4.0);
            return true;
        }

        // Ring & outline defaults
        "ring" => {
            s.ring_width = Some(3.0);
            return true;
        }
        "ring-inset" => return true,
        "outline" => {
            s.outline_width = Some(2.0);
            return true;
        }
        "outline-none" => {
            s.outline_width = Some(0.0);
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
                inset: false,
            });
            return true;
        }

        // Order keywords
        "order-first" => {
            s.order = Some(-9999);
            return true;
        }
        "order-last" => {
            s.order = Some(9999);
            return true;
        }
        "order-none" => {
            s.order = Some(0);
            return true;
        }

        // Visibility, interactivity, accessibility
        "visible" => {
            s.visibility = Some(Visibility::Visible);
            return true;
        }
        "invisible" => {
            s.visibility = Some(Visibility::Hidden);
            return true;
        }
        "pointer-events-none" => {
            s.pointer_events = Some(PointerEvents::None);
            return true;
        }
        "pointer-events-auto" => {
            s.pointer_events = Some(PointerEvents::Auto);
            return true;
        }
        "sr-only" => {
            s.position = Some(Position::Absolute);
            s.width = Some(Dimension::Px(1.0));
            s.height = Some(Dimension::Px(1.0));
            s.overflow_x = Some(Overflow::Hidden);
            s.overflow_y = Some(Overflow::Hidden);
            return true;
        }

        // Typography helpers
        "truncate" => {
            s.overflow_x = Some(Overflow::Hidden);
            s.white_space = Some(WhiteSpace::Nowrap);
            s.text_overflow_ellipsis = Some(true);
            return true;
        }
        "italic" => {
            s.font_italic = Some(true);
            return true;
        }
        "not-italic" => {
            s.font_italic = Some(false);
            return true;
        }
        "uppercase" => {
            s.text_transform = Some(TextTransform::Uppercase);
            return true;
        }
        "lowercase" => {
            s.text_transform = Some(TextTransform::Lowercase);
            return true;
        }
        "capitalize" => {
            s.text_transform = Some(TextTransform::Capitalize);
            return true;
        }
        "normal-case" => {
            s.text_transform = Some(TextTransform::None);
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
        "overline" => {
            s.text_decoration_overline = Some(true);
            return true;
        }
        "no-underline" => {
            s.text_decoration_underline = Some(false);
            s.text_decoration_line_through = Some(false);
            s.text_decoration_overline = Some(false);
            return true;
        }

        // Dividers & group marker
        "divide-x" => {
            s.divide_x_width = Some(1.0);
            return true;
        }
        "divide-y" => {
            s.divide_y_width = Some(1.0);
            return true;
        }
        "group" => {
            s.group = Some(true);
            return true;
        }

        // Font variant numeric
        "tabular-nums" => {
            s.font_variant_numeric = Some(FontVariantNumeric::TabularNums);
            return true;
        }
        "normal-nums" => {
            s.font_variant_numeric = Some(FontVariantNumeric::Normal);
            return true;
        }
        "proportional-nums" => {
            s.font_variant_numeric = Some(FontVariantNumeric::ProportionalNums);
            return true;
        }
        "slashed-zero" => {
            s.font_variant_numeric = Some(FontVariantNumeric::SlashedZero);
            return true;
        }

        // Touch action
        "touch-auto" => {
            s.touch_action = Some(TouchAction::Auto);
            return true;
        }
        "touch-none" => {
            s.touch_action = Some(TouchAction::None);
            return true;
        }
        "touch-pan-x" => {
            s.touch_action = Some(TouchAction::PanX);
            return true;
        }
        "touch-pan-y" => {
            s.touch_action = Some(TouchAction::PanY);
            return true;
        }
        "touch-manipulation" => {
            s.touch_action = Some(TouchAction::Manipulation);
            return true;
        }
        "touch-pinch-zoom" => {
            s.touch_action = Some(TouchAction::PinchZoom);
            return true;
        }

        // Backdrop blur default
        "backdrop-blur" => {
            s.backdrop_blur = Some(8.0);
            return true;
        }

        // Harmless non-layout utility tokens
        "transition"
        | "peer"
        | "antialiased"
        | "subpixel-antialiased"
        | "box-border"
        | "box-content"
        | "blur"
        | "appearance-none"
        | "resize"
        | "transform"
        | "transform-gpu"
        | "filter"
        | "isolate" => return true,

        _ => {}
    }

    // Alignment
    if let Some(v) = tok.strip_prefix("items-") {
        let Some(ai) = tw_align_items(v) else {
            return false;
        };
        s.align_items = Some(ai);
        return true;
    }
    if let Some(v) = tok.strip_prefix("place-items-") {
        let Some(ai) = tw_align_items(v) else {
            return false;
        };
        s.align_items = Some(ai);
        s.justify_items = Some(ai);
        return true;
    }
    if let Some(v) = tok.strip_prefix("justify-items-") {
        let Some(ai) = tw_align_items(v) else {
            return false;
        };
        s.justify_items = Some(ai);
        return true;
    }
    if let Some(v) = tok.strip_prefix("justify-self-") {
        let Some(a) = tw_align_self(v) else {
            return false;
        };
        s.justify_self = Some(a);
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
        let Some(a) = tw_align_self(v) else {
            return false;
        };
        s.align_self = Some(a);
        return true;
    }

    // Grid tracks & spans
    if let Some(v) = tok.strip_prefix("grid-cols-") {
        return apply_grid_template(v, &mut s.grid_columns, &mut s.grid_template_columns);
    }
    if let Some(v) = tok.strip_prefix("grid-rows-") {
        return apply_grid_template(v, &mut s.grid_rows, &mut s.grid_template_rows);
    }
    if let Some(v) = tok.strip_prefix("col-span-") {
        if let Some(span) = tw_grid_span(v) {
            s.grid_column_span = Some(span);
            return true;
        }
        return false;
    }
    if let Some(v) = tok.strip_prefix("row-span-") {
        if let Some(span) = tw_grid_span(v) {
            s.grid_row_span = Some(span);
            return true;
        }
        return false;
    }

    // Aspect ratio
    if let Some(v) = tok.strip_prefix("aspect-") {
        match v {
            "auto" => return true,
            "square" => {
                s.aspect_ratio = Some(1.0);
                return true;
            }
            "video" => {
                s.aspect_ratio = Some(16.0 / 9.0);
                return true;
            }
            other => {
                if let Some(inner) = strip_brackets(other)
                    && let Some(r) = parse_aspect_bracket(inner)
                {
                    s.aspect_ratio = Some(r);
                    return true;
                }
                return false;
            }
        }
    }

    // Signed utilities (z-index, order, inset, margin, translate, scale, rotate)
    let (negative, body) = match tok.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, tok),
    };
    if let Some(v) = body.strip_prefix("z-") {
        if v == "auto" && !negative {
            return true;
        }
        let raw = strip_brackets(v).unwrap_or(v);
        if let Ok(n) = raw.parse::<i32>() {
            s.z_index = Some(if negative { -n } else { n });
            return true;
        }
        return false;
    }
    if let Some(v) = body.strip_prefix("order-") {
        if let Some(inner) = strip_brackets(v)
            && let Ok(n) = inner.parse::<i32>()
        {
            s.order = Some(if negative { -n } else { n });
            return true;
        }
        if let Ok(n) = v.parse::<i32>()
            && (1..=12).contains(&n)
        {
            s.order = Some(if negative { -n } else { n });
            return true;
        }
        return false;
    }
    if let Some(v) = body.strip_prefix("inset-x-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.left = Some(dim);
        s.inset.right = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("inset-y-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.top = Some(dim);
        s.inset.bottom = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("inset-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset = Edges::all(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("top-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.top = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("right-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.right = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("bottom-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.bottom = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("left-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.inset.left = Some(dim);
        return true;
    }

    // Transforms
    if let Some(v) = body.strip_prefix("translate-x-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.transform.translate_x = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("translate-y-")
        && let Some(dim) = tw_signed_offset(v, negative)
    {
        s.transform.translate_y = Some(dim);
        return true;
    }
    if let Some(v) = body.strip_prefix("scale-x-")
        && let Some(sc) = tw_scale(v, negative)
    {
        s.transform.scale_x = Some(sc);
        return true;
    }
    if let Some(v) = body.strip_prefix("scale-y-")
        && let Some(sc) = tw_scale(v, negative)
    {
        s.transform.scale_y = Some(sc);
        return true;
    }
    if let Some(v) = body.strip_prefix("scale-")
        && let Some(sc) = tw_scale(v, negative)
    {
        s.transform.scale_x = Some(sc);
        s.transform.scale_y = Some(sc);
        return true;
    }
    if let Some(v) = body.strip_prefix("rotate-")
        && let Some(deg) = tw_rotate(v, negative)
    {
        s.transform.rotate_deg = Some(deg);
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

    // Sizing & flex basis
    if let Some(v) = tok.strip_prefix("basis-") {
        return set_dim(&mut s.flex_basis, v, Dimension::Percent(100.0));
    }
    if let Some(v) = tok.strip_prefix("size-") {
        if let Some(d) = tw_size(v, Dimension::Percent(100.0)) {
            s.width = Some(d);
            s.height = Some(d);
            return true;
        }
        return false;
    }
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

    // Borders (per-side widths, uniform widths, colors)
    if let Some(v) = tok.strip_prefix("border-") {
        if apply_border_side(s, v) {
            return true;
        }
        if let Some(w) = parse_tw_border_width(v) {
            s.border_width = Some(w);
            return true;
        }
        if let Some(inner) = strip_brackets(v)
            && let Some(c) = parse_color(inner)
        {
            s.border_color = Some(c);
            return true;
        }
        if let Some(c) = tw_color(v) {
            s.border_color = Some(c);
            return true;
        }
        return false;
    }

    // Border radius (per-corner/side and uniform)
    if let Some(v) = tok.strip_prefix("rounded-") {
        return apply_rounded(s, v);
    }

    // Ring
    if let Some(v) = tok.strip_prefix("ring-") {
        if let Some(off) = v.strip_prefix("offset-") {
            if let Some(w) = parse_tw_ring_width(off) {
                s.ring_offset_width = Some(w);
                return true;
            }
            if let Some(c) = tw_color(off) {
                s.ring_offset_color = Some(c);
                return true;
            }
            return false;
        }
        if let Some(w) = parse_tw_ring_width(v) {
            s.ring_width = Some(w);
            return true;
        }
        if let Some(c) = tw_color(v) {
            s.ring_color = Some(c);
            return true;
        }
        return false;
    }

    // Outline
    if let Some(v) = tok.strip_prefix("outline-") {
        if let Some(off) = v.strip_prefix("offset-") {
            if let Ok(n) = off.parse::<f32>()
                && n.is_finite()
                && matches!(n as u32, 0 | 1 | 2 | 4 | 8)
                && n.fract() == 0.0
            {
                s.outline_offset = Some(n);
                return true;
            }
            return false;
        }
        if let Some(w) = parse_tw_ring_width_no_bracket(v) {
            s.outline_width = Some(w);
            return true;
        }
        if let Some(c) = tw_color(v) {
            s.outline_color = Some(c);
            return true;
        }
        return false;
    }

    // Shadows
    if let Some(v) = tok.strip_prefix("shadow-") {
        match v {
            "none" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur: 0.0,
                    spread: 0.0,
                    color: Color::TRANSPARENT,
                    inset: false,
                });
                return true;
            }
            "inner" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 2.0,
                    blur: 4.0,
                    spread: 0.0,
                    color: Color::rgba(0, 0, 0, 15),
                    inset: true,
                });
                return true;
            }
            "sm" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 1.0,
                    blur: 2.0,
                    spread: 0.0,
                    color: Color::rgba(0, 0, 0, 13),
                    inset: false,
                });
                return true;
            }
            "md" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 4.0,
                    blur: 6.0,
                    spread: -1.0,
                    color: Color::rgba(0, 0, 0, 26),
                    inset: false,
                });
                return true;
            }
            "lg" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 10.0,
                    blur: 15.0,
                    spread: -3.0,
                    color: Color::rgba(0, 0, 0, 26),
                    inset: false,
                });
                return true;
            }
            "xl" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 20.0,
                    blur: 25.0,
                    spread: -5.0,
                    color: Color::rgba(0, 0, 0, 26),
                    inset: false,
                });
                return true;
            }
            "2xl" => {
                s.box_shadow = Some(BoxShadow {
                    offset_x: 0.0,
                    offset_y: 25.0,
                    blur: 50.0,
                    spread: -12.0,
                    color: Color::rgba(0, 0, 0, 64),
                    inset: false,
                });
                return true;
            }
            other => {
                return strip_brackets(other).is_some() || tw_color(other).is_some();
            }
        }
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

    // Typography: font weight & family
    if let Some(v) = tok.strip_prefix("font-") {
        match v {
            "thin" => s.font_weight = Some(FontWeight::Custom(100)),
            "extralight" => s.font_weight = Some(FontWeight::Custom(200)),
            "light" => s.font_weight = Some(FontWeight::Custom(300)),
            "normal" => s.font_weight = Some(FontWeight::Normal),
            "medium" => s.font_weight = Some(FontWeight::Medium),
            "semibold" => s.font_weight = Some(FontWeight::SemiBold),
            "bold" => s.font_weight = Some(FontWeight::Bold),
            "extrabold" => s.font_weight = Some(FontWeight::Custom(800)),
            "black" => s.font_weight = Some(FontWeight::Custom(900)),
            "sans" => s.font_family = Some(FontFamily::Sans),
            "serif" => s.font_family = Some(FontFamily::Serif),
            "mono" => s.font_family = Some(FontFamily::Mono),
            other => {
                if let Some(inner) = strip_brackets(other)
                    && let Ok(n) = inner.parse::<u16>()
                    && (100..=900).contains(&n)
                {
                    s.font_weight = Some(match n {
                        400 => FontWeight::Normal,
                        500 => FontWeight::Medium,
                        600 => FontWeight::SemiBold,
                        700 => FontWeight::Bold,
                        w => FontWeight::Custom(w),
                    });
                } else {
                    return false;
                }
            }
        }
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
            "6xl" => {
                s.font_size = Some(60.0);
                return true;
            }
            "7xl" => {
                s.font_size = Some(72.0);
                return true;
            }
            "8xl" => {
                s.font_size = Some(96.0);
                return true;
            }
            "9xl" => {
                s.font_size = Some(128.0);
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

    // Line clamp & whitespace & wrap
    if let Some(v) = tok.strip_prefix("line-clamp-") {
        if v == "none" {
            return true;
        }
        if let Ok(n) = v.parse::<u16>()
            && (1..=6).contains(&n)
        {
            s.line_clamp = Some(n);
            return true;
        }
        return false;
    }
    if let Some(v) = tok.strip_prefix("whitespace-") {
        s.white_space = Some(match v {
            "normal" => WhiteSpace::Normal,
            "nowrap" => WhiteSpace::Nowrap,
            "pre" => WhiteSpace::Pre,
            "pre-line" | "pre-wrap" => WhiteSpace::PreWrap,
            _ => return false,
        });
        return true;
    }
    if let Some(v) = tok.strip_prefix("break-") {
        return matches!(v, "normal" | "words" | "all");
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
        });
        return true;
    }

    // Dividers
    if let Some(v) = tok.strip_prefix("divide-") {
        if let Some(rest) = v.strip_prefix("x-") {
            if let Some(w) = parse_tw_border_width(rest) {
                s.divide_x_width = Some(w);
                return true;
            }
            return rest == "reverse";
        }
        if let Some(rest) = v.strip_prefix("y-") {
            if let Some(w) = parse_tw_border_width(rest) {
                s.divide_y_width = Some(w);
                return true;
            }
            return rest == "reverse";
        }
        if matches!(v, "solid" | "dashed" | "dotted" | "double" | "none") {
            return true;
        }
        if let Some(c) = tw_color(v) {
            s.divide_color = Some(c);
            return true;
        }
        return false;
    }

    // Object fit (and position keywords)
    if let Some(v) = tok.strip_prefix("object-") {
        match v {
            "fill" => {
                s.object_fit = Some(ObjectFit::Fill);
                return true;
            }
            "contain" => {
                s.object_fit = Some(ObjectFit::Contain);
                return true;
            }
            "cover" => {
                s.object_fit = Some(ObjectFit::Cover);
                return true;
            }
            "none" => {
                s.object_fit = Some(ObjectFit::None);
                return true;
            }
            "scale-down" => {
                s.object_fit = Some(ObjectFit::ScaleDown);
                return true;
            }
            "bottom" | "center" | "left" | "left-bottom" | "left-top" | "right"
            | "right-bottom" | "right-top" | "top" => return true,
            _ => return false,
        }
    }

    // Backdrop blur
    if let Some(v) = tok.strip_prefix("backdrop-blur-") {
        let blur = match v {
            "none" => 0.0,
            "xs" => 2.0,
            "sm" => 4.0,
            "md" => 12.0,
            "lg" => 16.0,
            "xl" => 24.0,
            "2xl" => 40.0,
            "3xl" => 64.0,
            other => match strip_brackets(other).and_then(parse_px) {
                Some(px) => px,
                None => return false,
            },
        };
        s.backdrop_blur = Some(blur);
        return true;
    }

    // Selection, origin, harmless non-layout utility prefixes
    if let Some(v) = tok.strip_prefix("select-") {
        return matches!(v, "none" | "text" | "all" | "auto");
    }
    tok.starts_with("origin-")
        || tok.starts_with("transition-")
        || tok.starts_with("duration-")
        || tok.starts_with("ease-")
        || tok.starts_with("delay-")
        || tok.starts_with("animate-")
        || tok.starts_with("blur-")
        || tok.starts_with("scroll-")
        || tok.starts_with("snap-")
        || tok.starts_with("touch-")
        || tok.starts_with("will-change-")
        || tok.starts_with("resize-")
        || tok.starts_with("accent-")
        || tok.starts_with("caret-")
        || tok.starts_with("fill-")
        || tok.starts_with("stroke-")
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

fn tw_align_items(v: &str) -> Option<AlignItems> {
    match v {
        "start" => Some(AlignItems::FlexStart),
        "end" => Some(AlignItems::FlexEnd),
        "center" => Some(AlignItems::Center),
        "baseline" => Some(AlignItems::Baseline),
        "stretch" => Some(AlignItems::Stretch),
        _ => None,
    }
}

fn tw_align_self(v: &str) -> Option<AlignSelf> {
    match v {
        "auto" => Some(AlignSelf::Auto),
        "start" => Some(AlignSelf::FlexStart),
        "end" => Some(AlignSelf::FlexEnd),
        "center" => Some(AlignSelf::Center),
        "stretch" => Some(AlignSelf::Stretch),
        "baseline" => Some(AlignSelf::Baseline),
        _ => None,
    }
}

fn apply_grid_template(
    v: &str,
    count_slot: &mut Option<u16>,
    tracks_slot: &mut Option<Vec<GridTrack>>,
) -> bool {
    if v == "none" {
        return true;
    }
    if let Some(inner) = strip_brackets(v) {
        let normalized = inner.replace('_', " ");
        if let Some(tracks) = parse_grid_tracks(&normalized) {
            *count_slot = u16::try_from(tracks.len()).ok();
            *tracks_slot = Some(tracks);
            return true;
        }
        return false;
    }
    if let Ok(n) = v.parse::<u16>()
        && (1..=12).contains(&n)
    {
        *count_slot = Some(n);
        *tracks_slot = Some(vec![
            GridTrack::MinMax {
                min_px: 0.0,
                max_fr: 1.0,
            };
            n as usize
        ]);
        return true;
    }
    false
}

fn tw_grid_span(v: &str) -> Option<u16> {
    if v == "full" {
        return Some(u16::MAX);
    }
    let n: u16 = v.parse().ok()?;
    (1..=12).contains(&n).then_some(n)
}

fn parse_aspect_bracket(inner: &str) -> Option<f32> {
    if let Some((w_s, h_s)) = inner.split_once('/') {
        let w: f32 = w_s.trim().parse().ok()?;
        let h: f32 = h_s.trim().parse().ok()?;
        return (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some(w / h);
    }
    let r: f32 = inner.trim().parse().ok()?;
    (r.is_finite() && r > 0.0).then_some(r)
}

fn parse_tw_border_width(v: &str) -> Option<f32> {
    match v {
        "0" => Some(0.0),
        "2" => Some(2.0),
        "4" => Some(4.0),
        "8" => Some(8.0),
        other => strip_brackets(other).and_then(parse_px),
    }
}

fn apply_border_side(s: &mut NativeStyle, v: &str) -> bool {
    match v {
        "t" => {
            s.border_widths.top = Some(1.0);
            return true;
        }
        "r" => {
            s.border_widths.right = Some(1.0);
            return true;
        }
        "b" => {
            s.border_widths.bottom = Some(1.0);
            return true;
        }
        "l" => {
            s.border_widths.left = Some(1.0);
            return true;
        }
        "x" => {
            s.border_widths.left = Some(1.0);
            s.border_widths.right = Some(1.0);
            return true;
        }
        "y" => {
            s.border_widths.top = Some(1.0);
            s.border_widths.bottom = Some(1.0);
            return true;
        }
        _ => {}
    }

    if let Some(rest) = v.strip_prefix("t-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.top = Some(w);
        return true;
    }
    if let Some(rest) = v.strip_prefix("r-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.right = Some(w);
        return true;
    }
    if let Some(rest) = v.strip_prefix("b-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.bottom = Some(w);
        return true;
    }
    if let Some(rest) = v.strip_prefix("l-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.left = Some(w);
        return true;
    }
    if let Some(rest) = v.strip_prefix("x-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.left = Some(w);
        s.border_widths.right = Some(w);
        return true;
    }
    if let Some(rest) = v.strip_prefix("y-")
        && let Some(w) = parse_tw_border_width(rest)
    {
        s.border_widths.top = Some(w);
        s.border_widths.bottom = Some(w);
        return true;
    }
    false
}

fn parse_tw_radius(v: &str) -> Option<f32> {
    match v {
        "" => Some(4.0),
        "none" => Some(0.0),
        "sm" => Some(2.0),
        "md" => Some(6.0),
        "lg" => Some(8.0),
        "xl" => Some(12.0),
        "2xl" => Some(16.0),
        "3xl" => Some(24.0),
        "full" => Some(9999.0),
        other => strip_brackets(other).and_then(parse_px),
    }
}

fn apply_rounded(s: &mut NativeStyle, v: &str) -> bool {
    for (prefix, corners) in [
        ("tl", [true, false, false, false]),
        ("tr", [false, true, false, false]),
        ("br", [false, false, true, false]),
        ("bl", [false, false, false, true]),
        ("t", [true, true, false, false]),
        ("r", [false, true, true, false]),
        ("b", [false, false, true, true]),
        ("l", [true, false, false, true]),
    ] {
        let maybe_scale = if v == prefix {
            Some("")
        } else {
            v.strip_prefix(prefix).and_then(|r| r.strip_prefix('-'))
        };
        if let Some(scale) = maybe_scale {
            let Some(r) = parse_tw_radius(scale) else {
                return false;
            };
            if corners[0] {
                s.border_radii.top_left = Some(r);
            }
            if corners[1] {
                s.border_radii.top_right = Some(r);
            }
            if corners[2] {
                s.border_radii.bottom_right = Some(r);
            }
            if corners[3] {
                s.border_radii.bottom_left = Some(r);
            }
            return true;
        }
    }

    let Some(r) = parse_tw_radius(v) else {
        return false;
    };
    s.border_radius = Some(r);
    true
}

fn parse_tw_ring_width_no_bracket(v: &str) -> Option<f32> {
    match v {
        "0" => Some(0.0),
        "1" => Some(1.0),
        "2" => Some(2.0),
        "4" => Some(4.0),
        "8" => Some(8.0),
        _ => None,
    }
}

fn parse_tw_ring_width(v: &str) -> Option<f32> {
    parse_tw_ring_width_no_bracket(v).or_else(|| strip_brackets(v).and_then(parse_px))
}

fn tw_scale(v: &str, negative: bool) -> Option<f32> {
    let val = if let Some(inner) = strip_brackets(v) {
        let n: f32 = inner.parse().ok()?;
        n.is_finite().then_some(n)?
    } else {
        let pct = match v {
            "0" => 0.0,
            "50" => 50.0,
            "75" => 75.0,
            "90" => 90.0,
            "95" => 95.0,
            "100" => 100.0,
            "105" => 105.0,
            "110" => 110.0,
            "125" => 125.0,
            "150" => 150.0,
            _ => return None,
        };
        pct / 100.0
    };
    Some(if negative { -val } else { val })
}

fn tw_rotate(v: &str, negative: bool) -> Option<f32> {
    let deg = if let Some(inner) = strip_brackets(v) {
        let s = inner.trim().to_ascii_lowercase();
        let num = s.strip_suffix("deg").unwrap_or(&s);
        let n: f32 = num.trim().parse().ok()?;
        n.is_finite().then_some(n)?
    } else {
        match v {
            "0" => 0.0,
            "1" => 1.0,
            "2" => 2.0,
            "3" => 3.0,
            "6" => 6.0,
            "12" => 12.0,
            "45" => 45.0,
            "90" => 90.0,
            "180" => 180.0,
            _ => return None,
        }
    };
    Some(if negative { -deg } else { deg })
}

fn tw_signed_offset(val: &str, negative: bool) -> Option<Dimension> {
    if val == "auto" {
        return (!negative).then_some(Dimension::Auto);
    }
    if val == "full" {
        return Some(Dimension::Percent(if negative { -100.0 } else { 100.0 }));
    }
    if let Some((num_s, den_s)) = val.split_once('/') {
        let num: f32 = num_s.parse().ok()?;
        let den: f32 = den_s.parse().ok()?;
        if num.is_finite() && den.is_finite() && num >= 0.0 && den > 0.0 {
            let pct = (num / den) * 100.0;
            return Some(Dimension::Percent(if negative { -pct } else { pct }));
        }
        return None;
    }
    if let Some(inner) = strip_brackets(val) {
        return match parse_dimension(inner)? {
            Dimension::Px(v) => Some(Dimension::Px(if negative { -v } else { v })),
            Dimension::Percent(v) => Some(Dimension::Percent(if negative { -v } else { v })),
            Dimension::Vw(v) => Some(Dimension::Vw(if negative { -v } else { v })),
            Dimension::Vh(v) => Some(Dimension::Vh(if negative { -v } else { v })),
            Dimension::Auto => (!negative).then_some(Dimension::Auto),
        };
    }
    let px = tw_spacing(val)?;
    Some(Dimension::Px(if negative { -px } else { px }))
}

fn tw_overflow(val: &str) -> Option<Overflow> {
    match val {
        "hidden" => Some(Overflow::Hidden),
        "scroll" => Some(Overflow::Scroll),
        "auto" => Some(Overflow::Auto),
        "clip" => Some(Overflow::Clip),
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

fn split_opacity_outside_brackets(val: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    for (idx, ch) in val.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '/' if depth == 0 => return Some((&val[..idx], &val[idx + 1..])),
            _ => {}
        }
    }
    None
}

fn tw_color(val: &str) -> Option<Color> {
    let (base, opacity) = match split_opacity_outside_brackets(val) {
        Some((b, op)) => {
            let factor = if let Some(inner) = strip_brackets(op) {
                let f: f32 = inner.parse().ok()?;
                if !f.is_finite() || !(0.0..=1.0).contains(&f) {
                    return None;
                }
                f
            } else {
                let pct: f32 = op.parse().ok()?;
                if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                    return None;
                }
                pct / 100.0
            };
            (b, Some(factor))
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
