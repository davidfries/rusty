use crate::css::{find_matching_paren, split_top_level, split_ws_top_level};
use crate::types::Color;

/// Parse a CSS color string (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`,
/// `rgba(...)`, `hsl(...)`, `hsla(...)`, `oklch(...)`, `oklab(...)`, `color(srgb ...)`,
/// `color-mix(...)`, CSS3 named colors, `currentcolor`, or Tailwind color tokens).
pub fn parse_color(input: &str) -> Option<Color> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    if s.starts_with('#') {
        return Color::from_hex(s);
    }

    let lower = s.to_ascii_lowercase();
    if let Some(color) = parse_color_mix(&lower) {
        return Some(color);
    }
    if let Some(color) = parse_rgb_function(&lower) {
        return Some(color);
    }
    if let Some(color) = parse_hsl_function(&lower) {
        return Some(color);
    }
    if let Some(color) = parse_oklab_function(&lower) {
        return Some(color);
    }
    if let Some(color) = parse_oklch_function(&lower) {
        return Some(color);
    }
    if let Some(color) = parse_color_function(&lower) {
        return Some(color);
    }

    if let Some(color) = named_css_color(&lower) {
        return Some(color);
    }

    tailwind_color(&lower)
}

fn named_css_color(name: &str) -> Option<Color> {
    let color = match name {
        "transparent" => Color::TRANSPARENT,
        "currentcolor" => Color::BLACK,
        // Existing aliases preserved for compatibility
        "slate" => Color::rgb(100, 116, 139),
        "emerald" => Color::rgb(16, 185, 129),
        // Standard CSS Color Level 3 / SVG named colors
        "aliceblue" => Color::rgb(240, 248, 255),
        "antiquewhite" => Color::rgb(250, 235, 215),
        "aqua" => Color::rgb(0, 255, 255),
        "aquamarine" => Color::rgb(127, 255, 212),
        "azure" => Color::rgb(240, 255, 255),
        "beige" => Color::rgb(245, 245, 220),
        "bisque" => Color::rgb(255, 228, 196),
        "black" => Color::BLACK,
        "blanchedalmond" => Color::rgb(255, 235, 205),
        "blue" => Color::rgb(0, 0, 255),
        "blueviolet" => Color::rgb(138, 43, 226),
        "brown" => Color::rgb(165, 42, 42),
        "burlywood" => Color::rgb(222, 184, 135),
        "cadetblue" => Color::rgb(95, 158, 160),
        "chartreuse" => Color::rgb(127, 255, 0),
        "chocolate" => Color::rgb(210, 105, 30),
        "coral" => Color::rgb(255, 127, 80),
        "cornflowerblue" => Color::rgb(100, 149, 237),
        "cornsilk" => Color::rgb(255, 248, 220),
        "crimson" => Color::rgb(220, 20, 60),
        "cyan" => Color::rgb(0, 255, 255),
        "darkblue" => Color::rgb(0, 0, 139),
        "darkcyan" => Color::rgb(0, 139, 139),
        "darkgoldenrod" => Color::rgb(184, 134, 11),
        "darkgray" | "darkgrey" => Color::rgb(169, 169, 169),
        "darkgreen" => Color::rgb(0, 100, 0),
        "darkkhaki" => Color::rgb(189, 183, 107),
        "darkmagenta" => Color::rgb(139, 0, 139),
        "darkolivegreen" => Color::rgb(85, 107, 47),
        "darkorange" => Color::rgb(255, 140, 0),
        "darkorchid" => Color::rgb(153, 50, 204),
        "darkred" => Color::rgb(139, 0, 0),
        "darksalmon" => Color::rgb(233, 150, 122),
        "darkseagreen" => Color::rgb(143, 188, 143),
        "darkslateblue" => Color::rgb(72, 61, 139),
        "darkslategray" | "darkslategrey" => Color::rgb(47, 79, 79),
        "darkturquoise" => Color::rgb(0, 206, 209),
        "darkviolet" => Color::rgb(148, 0, 211),
        "deeppink" => Color::rgb(255, 20, 147),
        "deepskyblue" => Color::rgb(0, 191, 255),
        "dimgray" | "dimgrey" => Color::rgb(105, 105, 105),
        "dodgerblue" => Color::rgb(30, 144, 255),
        "firebrick" => Color::rgb(178, 34, 34),
        "floralwhite" => Color::rgb(255, 250, 240),
        "forestgreen" => Color::rgb(34, 139, 34),
        "fuchsia" => Color::rgb(255, 0, 255),
        "gainsboro" => Color::rgb(220, 220, 220),
        "ghostwhite" => Color::rgb(248, 248, 255),
        "gold" => Color::rgb(255, 215, 0),
        "goldenrod" => Color::rgb(218, 165, 32),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "green" => Color::rgb(0, 128, 0),
        "greenyellow" => Color::rgb(173, 255, 47),
        "honeydew" => Color::rgb(240, 255, 240),
        "hotpink" => Color::rgb(255, 105, 180),
        "indianred" => Color::rgb(205, 92, 92),
        "indigo" => Color::rgb(75, 0, 130),
        "ivory" => Color::rgb(255, 255, 240),
        "khaki" => Color::rgb(240, 230, 140),
        "lavender" => Color::rgb(230, 230, 250),
        "lavenderblush" => Color::rgb(255, 240, 245),
        "lawngreen" => Color::rgb(124, 252, 0),
        "lemonchiffon" => Color::rgb(255, 250, 205),
        "lightblue" => Color::rgb(173, 216, 230),
        "lightcoral" => Color::rgb(240, 128, 128),
        "lightcyan" => Color::rgb(224, 255, 255),
        "lightgoldenrodyellow" => Color::rgb(250, 250, 210),
        "lightgray" | "lightgrey" => Color::rgb(211, 211, 211),
        "lightgreen" => Color::rgb(144, 238, 144),
        "lightpink" => Color::rgb(255, 182, 193),
        "lightsalmon" => Color::rgb(255, 160, 122),
        "lightseagreen" => Color::rgb(32, 178, 170),
        "lightskyblue" => Color::rgb(135, 206, 250),
        "lightslategray" | "lightslategrey" => Color::rgb(119, 136, 153),
        "lightsteelblue" => Color::rgb(176, 196, 222),
        "lightyellow" => Color::rgb(255, 255, 224),
        "lime" => Color::rgb(0, 255, 0),
        "limegreen" => Color::rgb(50, 205, 50),
        "linen" => Color::rgb(250, 240, 230),
        "magenta" => Color::rgb(255, 0, 255),
        "maroon" => Color::rgb(128, 0, 0),
        "mediumaquamarine" => Color::rgb(102, 205, 170),
        "mediumblue" => Color::rgb(0, 0, 205),
        "mediumorchid" => Color::rgb(186, 85, 211),
        "mediumpurple" => Color::rgb(147, 112, 219),
        "mediumseagreen" => Color::rgb(60, 179, 113),
        "mediumslateblue" => Color::rgb(123, 104, 238),
        "mediumspringgreen" => Color::rgb(0, 250, 154),
        "mediumturquoise" => Color::rgb(72, 209, 204),
        "mediumvioletred" => Color::rgb(199, 21, 133),
        "midnightblue" => Color::rgb(25, 25, 112),
        "mintcream" => Color::rgb(245, 255, 250),
        "mistyrose" => Color::rgb(255, 228, 225),
        "moccasin" => Color::rgb(255, 228, 181),
        "navajowhite" => Color::rgb(255, 222, 173),
        "navy" => Color::rgb(0, 0, 128),
        "oldlace" => Color::rgb(253, 245, 230),
        "olive" => Color::rgb(128, 128, 0),
        "olivedrab" => Color::rgb(107, 142, 35),
        "orange" => Color::rgb(255, 165, 0),
        "orangered" => Color::rgb(255, 69, 0),
        "orchid" => Color::rgb(218, 112, 214),
        "palegoldenrod" => Color::rgb(238, 232, 170),
        "palegreen" => Color::rgb(152, 251, 152),
        "paleturquoise" => Color::rgb(175, 238, 238),
        "palevioletred" => Color::rgb(219, 112, 147),
        "papayawhip" => Color::rgb(255, 239, 213),
        "peachpuff" => Color::rgb(255, 218, 185),
        "peru" => Color::rgb(205, 133, 63),
        "pink" => Color::rgb(255, 192, 203),
        "plum" => Color::rgb(221, 160, 221),
        "powderblue" => Color::rgb(176, 224, 230),
        "purple" => Color::rgb(128, 0, 128),
        "rebeccapurple" => Color::rgb(102, 51, 153),
        "red" => Color::rgb(255, 0, 0),
        "rosybrown" => Color::rgb(188, 143, 143),
        "royalblue" => Color::rgb(65, 105, 225),
        "saddlebrown" => Color::rgb(139, 69, 19),
        "salmon" => Color::rgb(250, 128, 114),
        "sandybrown" => Color::rgb(244, 164, 96),
        "seagreen" => Color::rgb(46, 139, 87),
        "seashell" => Color::rgb(255, 245, 238),
        "sienna" => Color::rgb(160, 82, 45),
        "silver" => Color::rgb(192, 192, 192),
        "skyblue" => Color::rgb(135, 206, 235),
        "slateblue" => Color::rgb(106, 90, 205),
        "slategray" | "slategrey" => Color::rgb(112, 128, 144),
        "snow" => Color::rgb(255, 250, 250),
        "springgreen" => Color::rgb(0, 255, 127),
        "steelblue" => Color::rgb(70, 130, 180),
        "tan" => Color::rgb(210, 180, 140),
        "teal" => Color::rgb(0, 128, 128),
        "thistle" => Color::rgb(216, 191, 216),
        "tomato" => Color::rgb(255, 99, 71),
        "turquoise" => Color::rgb(64, 224, 208),
        "violet" => Color::rgb(238, 130, 238),
        "wheat" => Color::rgb(245, 222, 179),
        "white" => Color::WHITE,
        "whitesmoke" => Color::rgb(245, 245, 245),
        "yellow" => Color::rgb(255, 255, 0),
        "yellowgreen" => Color::rgb(154, 205, 50),
        _ => return None,
    };
    Some(color)
}

fn parse_rgb_function(lower: &str) -> Option<Color> {
    let (is_rgba, raw_inner) = if let Some(rest) = lower.strip_prefix("rgba(") {
        (true, rest.strip_suffix(')')?)
    } else {
        let rest = lower.strip_prefix("rgb(")?;
        (false, rest.strip_suffix(')')?)
    };
    let inner = raw_inner.replace('_', " ");

    // Support both comma-separated (`rgb(r, g, b)` / `rgba(r, g, b, a)`) and
    // modern space-separated (`rgb(r g b / a)`) syntax.
    if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        match (is_rgba, parts.as_slice()) {
            (false, [r, g, b]) => Some(Color::rgb(
                parse_channel(r)?,
                parse_channel(g)?,
                parse_channel(b)?,
            )),
            (_, [r, g, b, a]) => Some(Color::rgba(
                parse_channel(r)?,
                parse_channel(g)?,
                parse_channel(b)?,
                parse_alpha(a)?,
            )),
            _ => None,
        }
    } else {
        let (rgb_part, alpha_part) = match inner.split_once('/') {
            Some((rgb, a)) => (rgb, Some(a.trim())),
            None => (inner.as_str(), None),
        };
        let parts: Vec<&str> = rgb_part.split_whitespace().collect();
        if parts.len() != 3 {
            return None;
        }
        let r = parse_channel(parts[0])?;
        let g = parse_channel(parts[1])?;
        let b = parse_channel(parts[2])?;
        let a = match alpha_part {
            Some(a) => parse_alpha(a)?,
            None => 255,
        };
        Some(Color::rgba(r, g, b, a))
    }
}

fn parse_hsl_function(lower: &str) -> Option<Color> {
    let (is_hsla, raw_inner) = if let Some(rest) = lower.strip_prefix("hsla(") {
        (true, rest.strip_suffix(')')?)
    } else {
        let rest = lower.strip_prefix("hsl(")?;
        (false, rest.strip_suffix(')')?)
    };
    let inner = raw_inner.replace('_', " ");

    let (h, s, l, a) = if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        match (is_hsla, parts.as_slice()) {
            (false, [h, s, l]) => (
                parse_hue(h)?,
                parse_percent_unit(s)?,
                parse_percent_unit(l)?,
                255,
            ),
            (_, [h, s, l, a]) => (
                parse_hue(h)?,
                parse_percent_unit(s)?,
                parse_percent_unit(l)?,
                parse_alpha(a)?,
            ),
            _ => return None,
        }
    } else {
        let (hsl_part, alpha_part) = match inner.split_once('/') {
            Some((hsl, a)) => (hsl, Some(a.trim())),
            None => (inner.as_str(), None),
        };
        let parts: Vec<&str> = hsl_part.split_whitespace().collect();
        if parts.len() != 3 {
            return None;
        }
        let h = parse_hue(parts[0])?;
        let s = parse_percent_unit(parts[1])?;
        let l = parse_percent_unit(parts[2])?;
        let a = match alpha_part {
            Some(a) => parse_alpha(a)?,
            None => 255,
        };
        (h, s, l, a)
    };

    Some(hsl_to_rgb(h, s, l, a))
}

fn parse_hue(input: &str) -> Option<f32> {
    let s = input.trim();
    let deg = if let Some(v) = s.strip_suffix("deg") {
        v.trim().parse::<f32>().ok()?
    } else if let Some(v) = s.strip_suffix("rad") {
        v.trim().parse::<f32>().ok()?.to_degrees()
    } else if let Some(v) = s.strip_suffix("grad") {
        v.trim().parse::<f32>().ok()? * 0.9
    } else if let Some(v) = s.strip_suffix("turn") {
        v.trim().parse::<f32>().ok()? * 360.0
    } else {
        s.parse::<f32>().ok()?
    };
    deg.is_finite().then(|| deg.rem_euclid(360.0))
}

fn parse_percent_unit(input: &str) -> Option<f32> {
    let pct = input.trim().strip_suffix('%')?;
    let v: f32 = pct.trim().parse().ok()?;
    v.is_finite().then(|| (v / 100.0).clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32, a: u8) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = h / 60.0;
    let x = c * (1.0 - (h_prime % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h_prime as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::rgba(
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        a,
    )
}

fn parse_channel(input: &str) -> Option<u8> {
    let s = input.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v: f32 = pct.trim().parse().ok()?;
        if !v.is_finite() {
            return None;
        }
        return Some((v * 2.55).round().clamp(0.0, 255.0) as u8);
    }
    let v: f32 = s.parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(v.round().clamp(0.0, 255.0) as u8)
}

fn parse_alpha(input: &str) -> Option<u8> {
    let s = input.trim();
    let v = if let Some(pct) = s.strip_suffix('%') {
        let p: f32 = pct.trim().parse().ok()?;
        if !p.is_finite() {
            return None;
        }
        p / 100.0
    } else {
        let a: f32 = s.parse().ok()?;
        if !a.is_finite() {
            return None;
        }
        a
    };
    Some((v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn parse_color_mix(lower: &str) -> Option<Color> {
    let prefix = "color-mix(";
    if !lower.starts_with(prefix)
        || find_matching_paren(lower, prefix.len()) != Some(lower.len() - 1)
    {
        return None;
    }
    let inner = lower[prefix.len()..lower.len() - 1].replace('_', " ");
    let args = split_top_level(&inner, ',');
    if args.len() != 3 {
        return None;
    }

    let space = args[0].trim();
    let space_name = space.strip_prefix("in ")?;
    if space_name.trim().is_empty() {
        return None;
    }

    let (c1, p1) = parse_color_mix_arg(args[1])?;
    let (c2, p2) = parse_color_mix_arg(args[2])?;

    let (w1, w2) = match (p1, p2) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, (100.0 - a).max(0.0)),
        (None, Some(b)) => ((100.0 - b).max(0.0), b),
        (None, None) => (50.0, 50.0),
    };
    let sum = w1 + w2;
    if sum <= 0.0 {
        return None;
    }
    let alpha_mult = if sum < 100.0 { sum / 100.0 } else { 1.0 };
    let f1 = w1 / sum;
    let f2 = w2 / sum;

    // Premultiplied alpha blending matches CSS Color 5 interpolation.
    let a1 = c1.a as f32 / 255.0;
    let a2 = c2.a as f32 / 255.0;
    let a_interp = a1 * f1 + a2 * f2;
    if a_interp <= 0.0 {
        return Some(Color::TRANSPARENT);
    }

    let r = (c1.r as f32 * a1 * f1 + c2.r as f32 * a2 * f2) / a_interp;
    let g = (c1.g as f32 * a1 * f1 + c2.g as f32 * a2 * f2) / a_interp;
    let b = (c1.b as f32 * a1 * f1 + c2.b as f32 * a2 * f2) / a_interp;
    let a = (a_interp * alpha_mult).clamp(0.0, 1.0) * 255.0;

    Some(Color::rgba(
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        a.round().clamp(0.0, 255.0) as u8,
    ))
}

fn parse_color_mix_arg(arg: &str) -> Option<(Color, Option<f32>)> {
    let parts = split_ws_top_level(arg);
    match parts.as_slice() {
        [single] => Some((parse_color(single)?, None)),
        [first, second] => {
            if let Some(pct) = parse_mix_pct(first) {
                Some((parse_color(second)?, Some(pct)))
            } else if let Some(pct) = parse_mix_pct(second) {
                Some((parse_color(first)?, Some(pct)))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_mix_pct(input: &str) -> Option<f32> {
    let pct = input.trim().strip_suffix('%')?;
    let v: f32 = pct.trim().parse().ok()?;
    (v.is_finite() && (0.0..=100.0).contains(&v)).then_some(v)
}

fn parse_oklab_function(lower: &str) -> Option<Color> {
    let inner = lower
        .strip_prefix("oklab(")?
        .strip_suffix(')')?
        .replace('_', " ");
    let (coords_part, alpha_part) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner.as_str(), None),
    };
    let parts: Vec<&str> = coords_part.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let l = parse_unit_or_percent(parts[0], 1.0)?.clamp(0.0, 1.0);
    let a = parse_unit_or_percent(parts[1], 0.4)?;
    let b = parse_unit_or_percent(parts[2], 0.4)?;
    let alpha = match alpha_part {
        Some(al) => parse_alpha(al)?,
        None => 255,
    };
    Some(oklab_to_rgb(l, a, b, alpha))
}

fn parse_oklch_function(lower: &str) -> Option<Color> {
    let inner = lower
        .strip_prefix("oklch(")?
        .strip_suffix(')')?
        .replace('_', " ");
    let (coords_part, alpha_part) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner.as_str(), None),
    };
    let parts: Vec<&str> = coords_part.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let l = parse_unit_or_percent(parts[0], 1.0)?.clamp(0.0, 1.0);
    let c = parse_unit_or_percent(parts[1], 0.4)?.max(0.0);
    let h = if parts[2].trim() == "none" {
        0.0
    } else {
        parse_hue(parts[2])?
    };
    let alpha = match alpha_part {
        Some(al) => parse_alpha(al)?,
        None => 255,
    };
    let rad = h.to_radians();
    Some(oklab_to_rgb(l, c * rad.cos(), c * rad.sin(), alpha))
}

fn parse_color_function(lower: &str) -> Option<Color> {
    let inner = lower
        .strip_prefix("color(")?
        .strip_suffix(')')?
        .replace('_', " ");
    let (coords_part, alpha_part) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner.as_str(), None),
    };
    let parts: Vec<&str> = coords_part.split_whitespace().collect();
    if parts.len() != 4 {
        return None;
    }
    let space = parts[0];
    if !matches!(space, "srgb" | "srgb-linear") {
        return None;
    }
    let mut r = parse_unit_or_percent(parts[1], 1.0)?;
    let mut g = parse_unit_or_percent(parts[2], 1.0)?;
    let mut b = parse_unit_or_percent(parts[3], 1.0)?;
    if space == "srgb-linear" {
        r = linear_to_srgb(r);
        g = linear_to_srgb(g);
        b = linear_to_srgb(b);
    }
    let alpha = match alpha_part {
        Some(al) => parse_alpha(al)?,
        None => 255,
    };
    Some(Color::rgba(
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
        alpha,
    ))
}

fn parse_unit_or_percent(input: &str, pct_scale: f32) -> Option<f32> {
    let s = input.trim();
    if s == "none" {
        return Some(0.0);
    }
    if let Some(pct) = s.strip_suffix('%') {
        let v: f32 = pct.trim().parse().ok()?;
        return v.is_finite().then_some((v / 100.0) * pct_scale);
    }
    let v: f32 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

fn oklab_to_rgb(l: f32, a: f32, b: f32, alpha: u8) -> Color {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;

    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;

    let r_lin = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g_lin = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let b_lin = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;

    Color::rgba(
        (linear_to_srgb(r_lin).clamp(0.0, 1.0) * 255.0).round() as u8,
        (linear_to_srgb(g_lin).clamp(0.0, 1.0) * 255.0).round() as u8,
        (linear_to_srgb(b_lin).clamp(0.0, 1.0) * 255.0).round() as u8,
        alpha,
    )
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Look up a Tailwind v3/v4 color token (e.g. `slate-900`, `blue-500`, `white`, `transparent`).
pub fn tailwind_color(name: &str) -> Option<Color> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "white" => return Some(Color::WHITE),
        "black" => return Some(Color::BLACK),
        "transparent" => return Some(Color::TRANSPARENT),
        _ => {}
    }

    let (family, shade) = lower.rsplit_once('-')?;
    let shade_idx = match shade {
        "50" => 0,
        "100" => 1,
        "200" => 2,
        "300" => 3,
        "400" => 4,
        "500" => 5,
        "600" => 6,
        "700" => 7,
        "800" => 8,
        "900" => 9,
        "950" => 10,
        _ => return None,
    };

    let palette: &[u32; 11] = match family {
        "slate" => &SLATE,
        "gray" => &GRAY,
        "zinc" => &ZINC,
        "neutral" => &NEUTRAL,
        "stone" => &STONE,
        "red" => &RED,
        "orange" => &ORANGE,
        "amber" => &AMBER,
        "yellow" => &YELLOW,
        "lime" => &LIME,
        "green" => &GREEN,
        "emerald" => &EMERALD,
        "teal" => &TEAL,
        "cyan" => &CYAN,
        "sky" => &SKY,
        "blue" => &BLUE,
        "indigo" => &INDIGO,
        "violet" => &VIOLET,
        "purple" => &PURPLE,
        "pink" => &PINK,
        "rose" => &ROSE,
        _ => return None,
    };

    Some(hex_u32(palette[shade_idx]))
}

const fn hex_u32(v: u32) -> Color {
    Color::rgb(
        ((v >> 16) & 0xff) as u8,
        ((v >> 8) & 0xff) as u8,
        (v & 0xff) as u8,
    )
}

const SLATE: [u32; 11] = [
    0xf8fafc, 0xf1f5f9, 0xe2e8f0, 0xcbd5e1, 0x94a3b8, 0x64748b, 0x475569, 0x334155, 0x1e293b,
    0x0f172a, 0x020617,
];
const GRAY: [u32; 11] = [
    0xf9fafb, 0xf3f4f6, 0xe5e7eb, 0xd1d5db, 0x9ca3af, 0x6b7280, 0x4b5563, 0x374151, 0x1f2937,
    0x111827, 0x030712,
];
const ZINC: [u32; 11] = [
    0xfafafa, 0xf4f4f5, 0xe4e4e7, 0xd4d4d8, 0xa1a1aa, 0x71717a, 0x52525b, 0x3f3f46, 0x27272a,
    0x18181b, 0x09090b,
];
const NEUTRAL: [u32; 11] = [
    0xfafafa, 0xf5f5f5, 0xe5e5e5, 0xd4d4d4, 0xa3a3a3, 0x737373, 0x525252, 0x404040, 0x262626,
    0x171717, 0x0a0a0a,
];
const STONE: [u32; 11] = [
    0xfafaf9, 0xf5f5f4, 0xe7e5e4, 0xd6d3d1, 0xa8a29e, 0x78716c, 0x57534e, 0x44403c, 0x292524,
    0x1c1917, 0x0c0a09,
];
const RED: [u32; 11] = [
    0xfef2f2, 0xfee2e2, 0xfecaca, 0xfca5a5, 0xf87171, 0xef4444, 0xdc2626, 0xb91c1c, 0x991b1b,
    0x7f1d1d, 0x450a0a,
];
const ORANGE: [u32; 11] = [
    0xfff7ed, 0xffedd5, 0xfed7aa, 0xfdba74, 0xfb923c, 0xf97316, 0xea580c, 0xc2410c, 0x9a3412,
    0x7c2d12, 0x431407,
];
const AMBER: [u32; 11] = [
    0xfffbeb, 0xfef3c7, 0xfde68a, 0xfcd34d, 0xfbbf24, 0xf59e0b, 0xd97706, 0xb45309, 0x92400e,
    0x78350f, 0x451a03,
];
const YELLOW: [u32; 11] = [
    0xfefce8, 0xfef9c3, 0xfef08a, 0xfde047, 0xfacc15, 0xeab308, 0xca8a04, 0xa16207, 0x854d0e,
    0x713f12, 0x422006,
];
const LIME: [u32; 11] = [
    0xf7fee7, 0xecfccb, 0xd9f99d, 0xbef264, 0xa3e635, 0x84cc16, 0x65a30d, 0x4d7c0f, 0x3f6212,
    0x365314, 0x1a2e05,
];
const GREEN: [u32; 11] = [
    0xf0fdf4, 0xdcfce7, 0xbbf7d0, 0x86efac, 0x4ade80, 0x22c55e, 0x16a34a, 0x15803d, 0x166534,
    0x14532d, 0x052e16,
];
const EMERALD: [u32; 11] = [
    0xecfdf5, 0xd1fae5, 0xa7f3d0, 0x6ee7b7, 0x34d399, 0x10b981, 0x059669, 0x047857, 0x065f46,
    0x064e3b, 0x022c22,
];
const TEAL: [u32; 11] = [
    0xf0fdfa, 0xccfbf1, 0x99f6e4, 0x5eead4, 0x2dd4bf, 0x14b8a6, 0x0d9488, 0x0f766e, 0x115e59,
    0x134e4a, 0x042f2e,
];
const CYAN: [u32; 11] = [
    0xecfeff, 0xcffafe, 0xa5f3fc, 0x67e8f9, 0x22d3ee, 0x06b6d4, 0x0891b2, 0x0e7490, 0x155e75,
    0x164e63, 0x083344,
];
const SKY: [u32; 11] = [
    0xf0f9ff, 0xe0f2fe, 0xbae6fd, 0x7dd3fc, 0x38bdf8, 0x0ea5e9, 0x0284c7, 0x0369a1, 0x075985,
    0x0c4a6e, 0x082f49,
];
const BLUE: [u32; 11] = [
    0xeff6ff, 0xdbeafe, 0xbfdbfe, 0x93c5fd, 0x60a5fa, 0x3b82f6, 0x2563eb, 0x1d4ed8, 0x1e40af,
    0x1e3a8a, 0x172554,
];
const INDIGO: [u32; 11] = [
    0xeef2ff, 0xe0e7ff, 0xc7d2fe, 0xa5b4fc, 0x818cf8, 0x6366f1, 0x4f46e5, 0x4338ca, 0x3730a3,
    0x312e81, 0x1e1b4b,
];
const VIOLET: [u32; 11] = [
    0xf5f3ff, 0xede9fe, 0xddd6fe, 0xc4b5fd, 0xa78bfa, 0x8b5cf6, 0x7c3aed, 0x6d28d9, 0x5b21b6,
    0x4c1d95, 0x2e1065,
];
const PURPLE: [u32; 11] = [
    0xfaf5ff, 0xf3e8ff, 0xe9d5ff, 0xd8b4fe, 0xc084fc, 0xa855f7, 0x9333ea, 0x7e22ce, 0x6b21a8,
    0x581c87, 0x3b0764,
];
const PINK: [u32; 11] = [
    0xfdf2f8, 0xfce7f3, 0xfbcfe8, 0xf9a8d4, 0xf472b6, 0xec4899, 0xdb2777, 0xbe185d, 0x9d174d,
    0x831843, 0x500724,
];
const ROSE: [u32; 11] = [
    0xfff1f2, 0xffe4e6, 0xfecdd3, 0xfda4af, 0xfb7185, 0xf43f5e, 0xe11d48, 0xbe123c, 0x9f1239,
    0x881337, 0x4c0519,
];
