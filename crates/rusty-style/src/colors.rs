use crate::types::Color;

/// Parse a CSS color string (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`,
/// `rgba(...)`, common CSS named colors, or Tailwind color tokens).
pub fn parse_color(input: &str) -> Option<Color> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    if s.starts_with('#') {
        return Color::from_hex(s);
    }

    let lower = s.to_ascii_lowercase();
    if let Some(color) = parse_rgb_function(&lower) {
        return Some(color);
    }

    if let Some(color) = named_css_color(&lower) {
        return Some(color);
    }

    tailwind_color(&lower)
}

fn named_css_color(name: &str) -> Option<Color> {
    let color = match name {
        "white" => Color::WHITE,
        "black" => Color::BLACK,
        "transparent" => Color::TRANSPARENT,
        "red" => Color::rgb(255, 0, 0),
        "green" => Color::rgb(0, 128, 0),
        "blue" => Color::rgb(0, 0, 255),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "slate" => Color::rgb(100, 116, 139),
        "orange" => Color::rgb(255, 165, 0),
        "yellow" => Color::rgb(255, 255, 0),
        "purple" => Color::rgb(128, 0, 128),
        "pink" => Color::rgb(255, 192, 203),
        "cyan" => Color::rgb(0, 255, 255),
        "indigo" => Color::rgb(75, 0, 130),
        "emerald" => Color::rgb(16, 185, 129),
        "teal" => Color::rgb(0, 128, 128),
        "navy" => Color::rgb(0, 0, 128),
        "silver" => Color::rgb(192, 192, 192),
        "maroon" => Color::rgb(128, 0, 0),
        "olive" => Color::rgb(128, 128, 0),
        "aqua" => Color::rgb(0, 255, 255),
        "fuchsia" => Color::rgb(255, 0, 255),
        "lime" => Color::rgb(0, 255, 0),
        _ => return None,
    };
    Some(color)
}

fn parse_rgb_function(lower: &str) -> Option<Color> {
    let (is_rgba, inner) = if let Some(rest) = lower.strip_prefix("rgba(") {
        (true, rest.strip_suffix(')')?)
    } else {
        let rest = lower.strip_prefix("rgb(")?;
        (false, rest.strip_suffix(')')?)
    };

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
            None => (inner, None),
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
        "red" => &RED,
        "orange" => &ORANGE,
        "amber" => &AMBER,
        "yellow" => &YELLOW,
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
