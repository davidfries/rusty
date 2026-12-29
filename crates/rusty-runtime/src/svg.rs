use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use rusty_style::{Color, parse_color};
use tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use crate::layout::LayoutTree;

const BEZIER_KAPPA: f32 = 0.552_284_8;

struct SvgCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SvgCursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_commas(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\n' | b'\r' | b'\x0C' | b',' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn is_eof(&mut self) -> bool {
        self.skip_ws_and_commas();
        self.pos >= self.bytes.len()
    }

    fn next_command(&mut self) -> Option<char> {
        self.skip_ws_and_commas();
        let b = self.peek()?;
        if b.is_ascii_alphabetic() {
            self.pos += 1;
            Some(b as char)
        } else {
            None
        }
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_ws_and_commas();
        match self.peek()? {
            b'0' => {
                self.pos += 1;
                Some(false)
            }
            b'1' => {
                self.pos += 1;
                Some(true)
            }
            _ => None,
        }
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_ws_and_commas();
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }

        let mut has_digits = false;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            has_digits = true;
            self.pos += 1;
        }

        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                has_digits = true;
                self.pos += 1;
            }
        }

        if !has_digits {
            self.pos = start;
            return None;
        }

        // Optional scientific exponent (e.g. 1e-3, 2.5E+2).
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exp_start = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut has_exp_digits = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                has_exp_digits = true;
                self.pos += 1;
            }
            if !has_exp_digits {
                self.pos = exp_start;
            }
        }

        let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let val = slice.parse::<f32>().ok()?;
        val.is_finite().then_some(val)
    }
}

/// Parse an SVG `<path d="...">` attribute into a [`tiny_skia::Path`].
///
/// Supports all SVG 1.1/2.0 path commands (`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`, `Q/q`, `T/t`,
/// `A/a`, `Z/z`), implicit repeat commands, compact numbers (`M10-5.5.25`, `1e-3`), and compact
/// elliptical arc flags (`a4 4 0 014 4`).
pub fn parse_svg_path(d: &str) -> Option<Path> {
    let mut cur = SvgCursor::new(d);
    let mut pb = PathBuilder::new();
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    let mut last_cubic_ctrl = (0.0f32, 0.0f32);
    let mut last_quad_ctrl = (0.0f32, 0.0f32);
    let mut last_cmd: Option<char> = None;
    let mut has_current = false;

    while !cur.is_eof() {
        let cmd = if let Some(c) = cur.next_command() {
            c
        } else {
            match last_cmd {
                Some('M') => 'L',
                Some('m') => 'l',
                Some('Z' | 'z') | None => break,
                Some(prev) => prev,
            }
        };

        let rel = cmd.is_ascii_lowercase();
        match cmd.to_ascii_uppercase() {
            'M' => {
                let (Some(x), Some(y)) = (cur.next_number(), cur.next_number()) else {
                    break;
                };
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                pb.move_to(nx, ny);
                cx = nx;
                cy = ny;
                sx = nx;
                sy = ny;
                has_current = true;
                last_cmd = Some(cmd);
            }
            'L' => {
                let (Some(x), Some(y)) = (cur.next_number(), cur.next_number()) else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                pb.line_to(nx, ny);
                cx = nx;
                cy = ny;
                last_cmd = Some(cmd);
            }
            'H' => {
                let Some(x) = cur.next_number() else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                cx = if rel { cx + x } else { x };
                pb.line_to(cx, cy);
                last_cmd = Some(cmd);
            }
            'V' => {
                let Some(y) = cur.next_number() else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                cy = if rel { cy + y } else { y };
                pb.line_to(cx, cy);
                last_cmd = Some(cmd);
            }
            'C' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                ) else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (ax1, ay1, ax2, ay2, ax, ay) = if rel {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                pb.cubic_to(ax1, ay1, ax2, ay2, ax, ay);
                last_cubic_ctrl = (ax2, ay2);
                cx = ax;
                cy = ay;
                last_cmd = Some(cmd);
            }
            'S' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                ) else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (ax1, ay1) = if matches!(last_cmd, Some('C' | 'c' | 'S' | 's')) {
                    (2.0 * cx - last_cubic_ctrl.0, 2.0 * cy - last_cubic_ctrl.1)
                } else {
                    (cx, cy)
                };
                let (ax2, ay2, ax, ay) = if rel {
                    (cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x2, y2, x, y)
                };
                pb.cubic_to(ax1, ay1, ax2, ay2, ax, ay);
                last_cubic_ctrl = (ax2, ay2);
                cx = ax;
                cy = ay;
                last_cmd = Some(cmd);
            }
            'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                ) else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (ax1, ay1, ax, ay) = if rel {
                    (cx + x1, cy + y1, cx + x, cy + y)
                } else {
                    (x1, y1, x, y)
                };
                pb.quad_to(ax1, ay1, ax, ay);
                last_quad_ctrl = (ax1, ay1);
                cx = ax;
                cy = ay;
                last_cmd = Some(cmd);
            }
            'T' => {
                let (Some(x), Some(y)) = (cur.next_number(), cur.next_number()) else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (ax1, ay1) = if matches!(last_cmd, Some('Q' | 'q' | 'T' | 't')) {
                    (2.0 * cx - last_quad_ctrl.0, 2.0 * cy - last_quad_ctrl.1)
                } else {
                    (cx, cy)
                };
                let (ax, ay) = if rel { (cx + x, cy + y) } else { (x, y) };
                pb.quad_to(ax1, ay1, ax, ay);
                last_quad_ctrl = (ax1, ay1);
                cx = ax;
                cy = ay;
                last_cmd = Some(cmd);
            }
            'A' => {
                let (
                    Some(rx),
                    Some(ry),
                    Some(x_rot_deg),
                    Some(large_arc),
                    Some(sweep),
                    Some(x),
                    Some(y),
                ) = (
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_number(),
                    cur.next_flag(),
                    cur.next_flag(),
                    cur.next_number(),
                    cur.next_number(),
                )
                else {
                    break;
                };
                if !has_current {
                    pb.move_to(cx, cy);
                    has_current = true;
                }
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                arc_to_cubics(
                    &mut pb,
                    cx as f64,
                    cy as f64,
                    rx as f64,
                    ry as f64,
                    x_rot_deg as f64,
                    large_arc,
                    sweep,
                    nx as f64,
                    ny as f64,
                );
                cx = nx;
                cy = ny;
                last_cmd = Some(cmd);
            }
            'Z' => {
                if has_current {
                    pb.close();
                    cx = sx;
                    cy = sy;
                }
                last_cmd = Some(cmd);
            }
            _ => break,
        }
    }

    has_current.then(|| pb.finish()).flatten()
}

fn vec_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    (ux * vy - uy * vx).atan2(ux * vx + uy * vy)
}

#[allow(clippy::too_many_arguments)]
fn arc_to_cubics(
    pb: &mut PathBuilder,
    x1: f64,
    y1: f64,
    mut rx: f64,
    mut ry: f64,
    x_rot_deg: f64,
    large_arc: bool,
    sweep: bool,
    x2: f64,
    y2: f64,
) {
    if (x1 - x2).abs() < 1e-9 && (y1 - y2).abs() < 1e-9 {
        return;
    }
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-9 || ry < 1e-9 {
        pb.line_to(x2 as f32, y2 as f32);
        return;
    }

    let phi = x_rot_deg.to_radians();
    let cos_phi = phi.cos();
    let sin_phi = phi.sin();

    // SVG 1.1 Appendix F.6.5 Step 1: transform to rotated coordinate space.
    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    // Step 2 (F.6.6): ensure radii are large enough to reach both endpoints.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }

    // Step 2 (F.6.5.2): compute center in primed coordinates.
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = rx2 * y1p2 + ry2 * x1p2;
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = if den > 0.0 {
        sign * (num / den).sqrt()
    } else {
        0.0
    };
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * -(ry * x1p / rx);

    // Step 3 (F.6.5.3): transform center back to user coordinates.
    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) * 0.5;

    // Step 4 (F.6.5.5 & F.6.5.6): start and sweep angles.
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }

    let segments = (dtheta.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
    let seg_angle = dtheta / segments as f64;
    let alpha = (4.0 / 3.0) * (seg_angle * 0.25).tan();

    let map_point = |px: f64, py: f64| -> (f32, f32) {
        let sx = rx * px;
        let sy = ry * py;
        (
            (cos_phi * sx - sin_phi * sy + cx) as f32,
            (sin_phi * sx + cos_phi * sy + cy) as f32,
        )
    };

    for i in 0..segments {
        let t0 = theta1 + seg_angle * i as f64;
        let t1 = theta1 + seg_angle * (i + 1) as f64;
        let (sin0, cos0) = t0.sin_cos();
        let (sin1, cos1) = t1.sin_cos();

        let (c1x, c1y) = map_point(cos0 - alpha * sin0, sin0 + alpha * cos0);
        let (c2x, c2y) = map_point(cos1 + alpha * sin1, sin1 - alpha * cos1);
        let (ex, ey) = if i + 1 == segments {
            (x2 as f32, y2 as f32)
        } else {
            map_point(cos1, sin1)
        };
        pb.cubic_to(c1x, c1y, c2x, c2y, ex, ey);
    }
}

/// Parse an SVG `points` attribute (used by `<polygon>` and `<polyline>`) into `(x, y)` pairs.
pub fn parse_svg_points(points: &str) -> Vec<(f32, f32)> {
    let mut cur = SvgCursor::new(points);
    let mut out = Vec::new();
    while !cur.is_eof() {
        let (Some(x), Some(y)) = (cur.next_number(), cur.next_number()) else {
            break;
        };
        out.push((x, y));
    }
    out
}

/// Parse an SVG `transform` attribute supporting `translate`, `scale`, `rotate`, and `matrix`.
pub fn parse_svg_transform(attr: &str) -> Transform {
    let mut acc = Transform::identity();
    let mut rest = attr;

    while let Some(open_idx) = rest.find('(') {
        let name = rest[..open_idx]
            .trim()
            .trim_matches(',')
            .trim()
            .to_ascii_lowercase();
        let after_open = &rest[open_idx + 1..];
        let Some(close_idx) = after_open.find(')') else {
            break;
        };
        let args_str = &after_open[..close_idx];
        rest = &after_open[close_idx + 1..];

        let mut cur = SvgCursor::new(args_str);
        let mut args = Vec::new();
        while !cur.is_eof() {
            let Some(n) = cur.next_number() else {
                break;
            };
            args.push(n);
        }

        let t = match (name.as_str(), args.as_slice()) {
            ("translate", [tx]) => Some(Transform::from_translate(*tx, 0.0)),
            ("translate", [tx, ty, ..]) => Some(Transform::from_translate(*tx, *ty)),
            ("scale", [sx]) => Some(Transform::from_scale(*sx, *sx)),
            ("scale", [sx, sy, ..]) => Some(Transform::from_scale(*sx, *sy)),
            ("rotate", [deg]) => Some(Transform::from_rotate(*deg)),
            ("rotate", [deg, cx, cy, ..]) => Some(Transform::from_rotate_at(*deg, *cx, *cy)),
            ("matrix", [a, b, c, d, e, f, ..]) => Some(Transform::from_row(*a, *b, *c, *d, *e, *f)),
            _ => None,
        };
        if let Some(transform) = t {
            acc = acc.pre_concat(transform);
        }
    }

    acc
}

#[derive(Clone, Copy)]
struct SvgPaintState {
    fill: Option<Color>,
    stroke: Option<Color>,
    stroke_width: f32,
    line_cap: LineCap,
    line_join: LineJoin,
    fill_opacity: f32,
    stroke_opacity: f32,
    fill_rule: FillRule,
    current_color: Color,
    opacity: f32,
}

impl SvgPaintState {
    fn root(current_color: Color, opacity: f32) -> Self {
        Self {
            fill: Some(Color::BLACK),
            stroke: None,
            stroke_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            fill_rule: FillRule::Winding,
            current_color,
            opacity: opacity.clamp(0.0, 1.0),
        }
    }

    fn apply_attrs(&self, attrs: &HashMap<String, String>, style_opacity: Option<f32>) -> Self {
        let mut next = *self;
        if let Some(raw_fill) = attr_any(attrs, &["fill"]) {
            next.fill = parse_paint_attr(raw_fill, self.current_color);
        }
        if let Some(raw_stroke) = attr_any(attrs, &["stroke"]) {
            next.stroke = parse_paint_attr(raw_stroke, self.current_color);
        }
        if let Some(raw_sw) = attr_any(attrs, &["stroke-width", "strokeWidth"])
            && let Some(sw) = parse_len(raw_sw)
        {
            next.stroke_width = sw.max(0.0);
        }
        if let Some(raw_cap) = attr_any(attrs, &["stroke-linecap", "strokeLinecap"]) {
            next.line_cap = match raw_cap.trim().to_ascii_lowercase().as_str() {
                "round" => LineCap::Round,
                "square" => LineCap::Square,
                _ => LineCap::Butt,
            };
        }
        if let Some(raw_join) = attr_any(attrs, &["stroke-linejoin", "strokeLinejoin"]) {
            next.line_join = match raw_join.trim().to_ascii_lowercase().as_str() {
                "round" => LineJoin::Round,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Miter,
            };
        }
        if let Some(raw_fo) = attr_any(attrs, &["fill-opacity", "fillOpacity"])
            && let Ok(v) = raw_fo.trim().parse::<f32>()
        {
            next.fill_opacity = (next.fill_opacity * v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        }
        if let Some(raw_so) = attr_any(attrs, &["stroke-opacity", "strokeOpacity"])
            && let Ok(v) = raw_so.trim().parse::<f32>()
        {
            next.stroke_opacity = (next.stroke_opacity * v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        }
        if let Some(raw_fr) = attr_any(attrs, &["fill-rule", "fillRule"]) {
            next.fill_rule = if raw_fr.trim().eq_ignore_ascii_case("evenodd") {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
        }
        if let Some(raw_op) = attr_any(attrs, &["opacity"])
            && let Ok(v) = raw_op.trim().parse::<f32>()
        {
            next.opacity = (next.opacity * v.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        }
        if let Some(op) = style_opacity {
            next.opacity = (next.opacity * op.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        }
        next
    }
}

fn attr_any<'a>(attrs: &'a HashMap<String, String>, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(val) = attrs.get(*key) {
            return Some(val.as_str());
        }
    }
    None
}

fn parse_len(raw: &str) -> Option<f32> {
    raw.trim()
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn attr_f32(attrs: &HashMap<String, String>, key: &str, default: f32) -> f32 {
    attrs.get(key).and_then(|s| parse_len(s)).unwrap_or(default)
}

fn parse_paint_attr(raw: &str, current_color: Color) -> Option<Color> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(current_color);
    }
    parse_color(s)
}

pub(crate) fn parse_svg_view_box(
    attrs: &HashMap<String, String>,
    w: f32,
    h: f32,
) -> (f32, f32, f32, f32) {
    if let Some(vb) = attr_any(attrs, &["viewBox", "viewbox"]) {
        let mut cur = SvgCursor::new(vb);
        if let (Some(vx), Some(vy), Some(vw), Some(vh)) = (
            cur.next_number(),
            cur.next_number(),
            cur.next_number(),
            cur.next_number(),
        ) && vw > 0.0
            && vh > 0.0
        {
            return (vx, vy, vw, vh);
        }
    }
    (0.0, 0.0, w.max(1.0), h.max(1.0))
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rx = rx.clamp(0.0, w * 0.5);
    let ry = ry.clamp(0.0, h * 0.5);
    if rx <= 0.0 || ry <= 0.0 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }

    let kx = rx * BEZIER_KAPPA;
    let ky = ry * BEZIER_KAPPA;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rx, y);
    pb.line_to(x + w - rx, y);
    pb.cubic_to(x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry);
    pb.line_to(x + w, y + h - ry);
    pb.cubic_to(
        x + w,
        y + h - ry + ky,
        x + w - rx + kx,
        y + h,
        x + w - rx,
        y + h,
    );
    pb.line_to(x + rx, y + h);
    pb.cubic_to(x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry);
    pb.line_to(x, y + ry);
    pb.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
    pb.close();
    pb.finish()
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let kx = rx * BEZIER_KAPPA;
    let ky = ry * BEZIER_KAPPA;
    let mut pb = PathBuilder::new();
    pb.move_to(cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.close();
    pb.finish()
}

fn points_path(points: &str, close: bool) -> Option<Path> {
    let pts = parse_svg_points(points);
    let (first, rest) = pts.split_first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.0, first.1);
    for &(px, py) in rest {
        pb.line_to(px, py);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

/// Paint an `<svg>` layout node and its vector descendants into `pixmap`.
///
/// Uses aspect-preserving centered scaling from `viewBox` (defaulting to `0 0 w h`) to the
/// target rectangle `(x, y, w, h)` scaled by `scale_factor`.
#[allow(clippy::too_many_arguments)]
pub fn paint_svg_tree(
    pixmap: &mut Pixmap,
    tree: &LayoutTree,
    svg_node_id: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale_factor: f32,
    current_color: Color,
    opacity: f32,
    mask: Option<&Mask>,
) {
    if w <= 0.0 || h <= 0.0 || scale_factor <= 0.0 || opacity <= 0.0 {
        return;
    }
    let Some(svg_node) = tree.nodes.get(svg_node_id) else {
        return;
    };

    let (vb_x, vb_y, vb_w, vb_h) = parse_svg_view_box(&svg_node.attrs, w, h);
    let s = (w / vb_w).min(h / vb_h);
    let ox = x + (w - vb_w * s) * 0.5;
    let oy = y + (h - vb_h * s) * 0.5;
    let base_transform = Transform::from_scale(scale_factor, scale_factor)
        .pre_concat(Transform::from_translate(ox, oy))
        .pre_concat(Transform::from_scale(s, s))
        .pre_concat(Transform::from_translate(-vb_x, -vb_y));

    let root_state = SvgPaintState::root(current_color, opacity).apply_attrs(&svg_node.attrs, None);
    for &child_id in &svg_node.children {
        paint_svg_node(pixmap, tree, child_id, base_transform, root_state, mask);
    }
}

fn paint_svg_node(
    pixmap: &mut Pixmap,
    tree: &LayoutTree,
    node_id: usize,
    parent_transform: Transform,
    inherited: SvgPaintState,
    mask: Option<&Mask>,
) {
    let Some(node) = tree.nodes.get(node_id) else {
        return;
    };
    let Some(raw_tag) = node.tag() else {
        return;
    };
    let tag = raw_tag.to_ascii_lowercase();
    let transform = if let Some(raw_t) = node.attrs.get("transform") {
        parent_transform.pre_concat(parse_svg_transform(raw_t))
    } else {
        parent_transform
    };
    let state = inherited.apply_attrs(&node.attrs, node.style.opacity);
    if state.opacity <= 0.0 {
        return;
    }

    if tag == "g" {
        for &child_id in &node.children {
            paint_svg_node(pixmap, tree, child_id, transform, state, mask);
        }
        return;
    }

    let path = match tag.as_str() {
        "path" => node.attrs.get("d").and_then(|d| parse_svg_path(d)),
        "rect" => {
            let rx_pos = attr_f32(&node.attrs, "x", 0.0);
            let ry_pos = attr_f32(&node.attrs, "y", 0.0);
            let rw = attr_f32(&node.attrs, "width", 0.0);
            let rh = attr_f32(&node.attrs, "height", 0.0);
            let rx_opt = node.attrs.get("rx").and_then(|s| parse_len(s));
            let ry_opt = node.attrs.get("ry").and_then(|s| parse_len(s));
            let rx = rx_opt.or(ry_opt).unwrap_or(0.0);
            let ry = ry_opt.or(rx_opt).unwrap_or(0.0);
            rounded_rect_path(rx_pos, ry_pos, rw, rh, rx, ry)
        }
        "circle" => {
            let cx = attr_f32(&node.attrs, "cx", 0.0);
            let cy = attr_f32(&node.attrs, "cy", 0.0);
            let r = attr_f32(&node.attrs, "r", 0.0);
            if r > 0.0 {
                PathBuilder::from_circle(cx, cy, r)
            } else {
                None
            }
        }
        "ellipse" => {
            let cx = attr_f32(&node.attrs, "cx", 0.0);
            let cy = attr_f32(&node.attrs, "cy", 0.0);
            let rx = attr_f32(&node.attrs, "rx", 0.0);
            let ry = attr_f32(&node.attrs, "ry", 0.0);
            ellipse_path(cx, cy, rx, ry)
        }
        "line" => {
            let x1 = attr_f32(&node.attrs, "x1", 0.0);
            let y1 = attr_f32(&node.attrs, "y1", 0.0);
            let x2 = attr_f32(&node.attrs, "x2", 0.0);
            let y2 = attr_f32(&node.attrs, "y2", 0.0);
            let mut pb = PathBuilder::new();
            pb.move_to(x1, y1);
            pb.line_to(x2, y2);
            pb.finish()
        }
        "polyline" => node
            .attrs
            .get("points")
            .and_then(|pts| points_path(pts, false)),
        "polygon" => node
            .attrs
            .get("points")
            .and_then(|pts| points_path(pts, true)),
        _ => None,
    };

    let Some(path) = path else {
        return;
    };

    if tag != "line"
        && let Some(c) = state.fill
    {
        let alpha = ((c.a as f32) * state.opacity * state.fill_opacity).clamp(0.0, 255.0) as u8;
        if alpha > 0 {
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, alpha);
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, state.fill_rule, transform, mask);
        }
    }

    if let Some(c) = state.stroke
        && state.stroke_width > 0.0
    {
        let alpha = ((c.a as f32) * state.opacity * state.stroke_opacity).clamp(0.0, 255.0) as u8;
        if alpha > 0 {
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, alpha);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: state.stroke_width,
                line_cap: state.line_cap,
                line_join: state.line_join,
                ..Default::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, transform, mask);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FontEngine;
    use crate::layout::compute_layout;
    use crate::vdom::el;

    #[test]
    fn parse_svg_path_supports_all_commands_and_compact_syntax() {
        // Lucide/Heroicons-style path with compact negative numbers, decimals, scientific notation,
        // implicit lineTo after M, smooth cubic/quadratic, and compact arc flags `01`.
        let lucide_bell = "M6 8a6 6 0 0112 0c0 7 3 9 3 9H3s3-2 3-9";
        let path = parse_svg_path(lucide_bell).expect("bell path should parse");
        assert!(path.bounds().width() > 10.0);
        assert!(path.bounds().height() > 10.0);

        let all_cmds = "M10-5.5.25 1e-3 L20 0 H25 V10 C25 15 20 20 15 20 S5 25 5 15 Q5 10 0 10 T-5 5 A4 4 0 014 4 Z";
        let path2 = parse_svg_path(all_cmds).expect("all commands should parse");
        let b = path2.bounds();
        assert!(b.width() > 25.0);
        assert!(b.height() > 20.0);

        // Relative lowercase commands + implicit lineTo pairs after `m`
        let rel = "m2 2 8 0 0 8h-4v-4l-4 0c0-2 0-2 2-2s2-2 0-2q-1-1-2 0t-1 1a2 2 0 104 0z";
        assert!(parse_svg_path(rel).is_some());

        // Empty or invalid paths return None
        assert!(parse_svg_path("").is_none());
        assert!(parse_svg_path("   ").is_none());
    }

    #[test]
    fn parse_svg_points_and_transform_work() {
        let pts = parse_svg_points("0,0 10-5 20.5.5 30 1e1");
        assert_eq!(pts.len(), 4);
        assert!((pts[1].0 - 10.0).abs() < 1e-4);
        assert!((pts[1].1 + 5.0).abs() < 1e-4);
        assert!((pts[2].0 - 20.5).abs() < 1e-4);
        assert!((pts[2].1 - 0.5).abs() < 1e-4);
        assert!((pts[3].1 - 10.0).abs() < 1e-4);

        let t = parse_svg_transform("translate(10, 20) scale(2, 3)");
        let mut p = tiny_skia::Point::from_xy(3.0, 4.0);
        t.map_point(&mut p);
        assert!((p.x - 16.0).abs() < 1e-3);
        assert!((p.y - 32.0).abs() < 1e-3);

        let rot = parse_svg_transform("rotate(90 10 10)");
        let mut rp = tiny_skia::Point::from_xy(20.0, 10.0);
        rot.map_point(&mut rp);
        assert!((rp.x - 10.0).abs() < 1e-3);
        assert!((rp.y - 20.0).abs() < 1e-3);

        let mat = parse_svg_transform("matrix(1 0 0 1 5 -3)");
        let mut mp = tiny_skia::Point::from_xy(2.0, 4.0);
        mat.map_point(&mut mp);
        assert!((mp.x - 7.0).abs() < 1e-3);
        assert!((mp.y - 1.0).abs() < 1e-3);
    }

    #[test]
    fn paint_svg_tree_renders_path_circle_group_and_inherits_presentation() {
        let vnode = el("svg")
            .attr("viewBox", "0 0 24 24")
            .attr("fill", "none")
            .attr("stroke", "currentColor")
            .attr("stroke-width", "2")
            .attr("stroke-linecap", "round")
            .attr("stroke-linejoin", "round")
            .child(el("path").attr("d", "M2 12L12 2l10 10"))
            .child(
                el("g")
                    .attr("transform", "translate(12, 14)")
                    .attr("fill", "#22c55e")
                    .attr("stroke", "none")
                    .child(el("circle").attr("cx", "0").attr("cy", "0").attr("r", "4")),
            )
            .child(
                el("polygon")
                    .attr("points", "4,20 8,16 12,20")
                    .attr("fill", "#ef4444")
                    .attr("fill-rule", "evenodd")
                    .attr("stroke", "none"),
            )
            .child(
                el("ellipse")
                    .attr("cx", "18")
                    .attr("cy", "18")
                    .attr("rx", "3")
                    .attr("ry", "2")
                    .attr("fill", "#3b82f6")
                    .attr("fill-opacity", "0.8")
                    .attr("stroke", "none"),
            )
            .build();

        let engine = FontEngine::bitmap_only();
        let tree = compute_layout(&vnode, 200.0, 200.0, &engine);
        let svg_id = tree.root.expect("svg root");
        let mut pixmap = Pixmap::new(48, 48).expect("pixmap");
        paint_svg_tree(
            &mut pixmap,
            &tree,
            svg_id,
            0.0,
            0.0,
            24.0,
            24.0,
            2.0,
            Color::rgb(255, 255, 255),
            1.0,
            None,
        );

        // Circle center (12, 14) * scale 2 = (24, 28) should be green.
        let green = pixmap.pixel(24, 28).expect("green pixel");
        assert!(green.green() > 150 && green.alpha() > 200, "{green:?}");

        // Polygon interior (8, 19) * scale 2 = (16, 38) should be red.
        let red = pixmap.pixel(16, 38).expect("red pixel");
        assert!(red.red() > 150 && red.alpha() > 200, "{red:?}");

        // Ellipse center (18, 18) * scale 2 = (36, 36) should be translucent blue.
        let blue = pixmap.pixel(36, 36).expect("blue pixel");
        assert!(blue.blue() > 120 && blue.alpha() > 150, "{blue:?}");

        // Stroke path midpoint (12, 2) * scale 2 = (24, 4) should be white (currentColor).
        let white = pixmap.pixel(24, 4).expect("stroke pixel");
        assert!(
            white.red() > 180 && white.green() > 180 && white.blue() > 180,
            "{white:?}"
        );
    }
}
