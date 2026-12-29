use std::sync::{Arc, OnceLock};

use fontdue::{Font, FontSettings};
use rusty_style::FontWeight;

/// Cached system sans-serif fonts (normal + optional bold) with a built-in 5x7 ASCII bitmap
/// fallback so headless CI environments always measure and render visible text.
#[derive(Clone)]
pub struct FontEngine {
    regular: Option<Arc<Font>>,
    bold: Option<Arc<Font>>,
}

struct CachedFonts {
    regular: Option<Arc<Font>>,
    bold: Option<Arc<Font>>,
}

fn load_system_fonts() -> &'static CachedFonts {
    static FONTS: OnceLock<CachedFonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();

        let families = [
            fontdb::Family::SansSerif,
            fontdb::Family::Name("SF Pro Text"),
            fontdb::Family::Name("Helvetica Neue"),
            fontdb::Family::Name("Helvetica"),
            fontdb::Family::Name("Arial"),
            fontdb::Family::Name("DejaVu Sans"),
            fontdb::Family::Name("Liberation Sans"),
            fontdb::Family::Name("Segoe UI"),
        ];

        let reg_id = db.query(&fontdb::Query {
            families: &families,
            weight: fontdb::Weight::NORMAL,
            ..Default::default()
        });

        let regular = reg_id.and_then(|id| {
            db.with_face_data(id, |bytes, face_index| {
                Font::from_bytes(
                    bytes,
                    FontSettings {
                        collection_index: face_index,
                        ..Default::default()
                    },
                )
                .ok()
                .map(Arc::new)
            })
            .flatten()
        });

        let bold_id = db.query(&fontdb::Query {
            families: &families,
            weight: fontdb::Weight::BOLD,
            ..Default::default()
        });

        let bold = bold_id.filter(|id| Some(*id) != reg_id).and_then(|id| {
            db.with_face_data(id, |bytes, face_index| {
                Font::from_bytes(
                    bytes,
                    FontSettings {
                        collection_index: face_index,
                        ..Default::default()
                    },
                )
                .ok()
                .map(Arc::new)
            })
            .flatten()
        });

        CachedFonts { regular, bold }
    })
}

impl Default for FontEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl FontEngine {
    pub fn new() -> Self {
        let cached = load_system_fonts();
        Self {
            regular: cached.regular.clone(),
            bold: cached.bold.clone(),
        }
    }

    /// Construct a `FontEngine` that exclusively uses the built-in bitmap fallback (useful in tests).
    #[cfg(test)]
    pub(crate) fn bitmap_only() -> Self {
        Self {
            regular: None,
            bold: None,
        }
    }

    pub fn has_system_font(&self) -> bool {
        self.regular.is_some()
    }

    pub(crate) fn select_font(&self, weight: FontWeight) -> Option<&Font> {
        if weight.numeric() >= 600
            && let Some(ref b) = self.bold
        {
            return Some(b.as_ref());
        }
        self.regular.as_deref()
    }

    pub fn is_faux_bold(&self, weight: FontWeight) -> bool {
        weight.numeric() >= 600 && self.bold.is_none()
    }

    /// Resolve CSS `line-height` (multiplier when `<= 4.0`, pixels when `> 4.0`) to logical pixels.
    pub fn resolve_line_height(font_size: f32, line_height: Option<f32>) -> f32 {
        match line_height {
            Some(lh) if lh > 0.0 && lh <= 4.0 => (font_size * lh).ceil(),
            Some(lh) if lh > 4.0 => lh,
            _ => (font_size * 1.35).ceil(),
        }
    }

    /// Measure the advance width of a single line of text in logical pixels.
    pub fn measure_line(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let font_size = font_size.max(1.0);
        if let Some(font) = self.select_font(weight) {
            let mut width = 0.0f32;
            let mut count = 0usize;
            for ch in text.chars() {
                width += font.metrics(ch, font_size).advance_width;
                count += 1;
            }
            if count > 1 {
                width += letter_spacing * (count - 1) as f32;
            }
            width.max(0.0)
        } else {
            let cell = bitmap_cell_scale(font_size);
            let char_adv = 6.0 * cell;
            let count = text.chars().count();
            let extra = if count > 1 {
                letter_spacing * (count - 1) as f32
            } else {
                0.0
            };
            (count as f32 * char_adv + extra).max(0.0)
        }
    }

    /// Wrap `text` against an optional maximum width, preserving explicit `\n` breaks.
    pub fn wrap_text(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }
        let Some(limit) = max_width else {
            return text.split('\n').map(str::to_string).collect();
        };
        let limit = limit.max(1.0);

        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            if paragraph.is_empty() {
                lines.push(String::new());
                continue;
            }

            let mut current = String::new();
            for word in paragraph.split_whitespace() {
                if current.is_empty() {
                    current.push_str(word);
                } else {
                    let candidate = format!("{current} {word}");
                    if self.measure_line(&candidate, font_size, weight, letter_spacing) <= limit {
                        current = candidate;
                    } else {
                        lines.push(std::mem::take(&mut current));
                        current.push_str(word);
                    }
                }
            }
            if !current.is_empty() {
                lines.push(current);
            } else if paragraph.chars().all(char::is_whitespace) {
                lines.push(String::new());
            }
        }
        lines
    }

    /// Measure wrapped text returning `(max_line_width, total_height, lines)`.
    pub fn measure_wrapped(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        line_height: Option<f32>,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> (f32, f32, Vec<String>) {
        let lh = Self::resolve_line_height(font_size, line_height);
        let lines = self.wrap_text(text, font_size, weight, letter_spacing, max_width);
        if lines.is_empty() {
            return (0.0, 0.0, lines);
        }
        let width = lines
            .iter()
            .map(|l| self.measure_line(l, font_size, weight, letter_spacing))
            .fold(0.0f32, f32::max);
        let height = lines.len() as f32 * lh;
        (width.ceil(), height.ceil(), lines)
    }

    /// Baseline offset from top of line box for a given font size and line height.
    pub fn baseline_offset(&self, font_size: f32, weight: FontWeight, line_height: f32) -> f32 {
        let font_size = font_size.max(1.0);
        if let Some(font) = self.select_font(weight)
            && let Some(lm) = font.horizontal_line_metrics(font_size)
        {
            let text_h = lm.ascent - lm.descent;
            let leading = ((line_height - text_h) * 0.5).max(0.0);
            leading + lm.ascent
        } else {
            let glyph_h = 7.0 * bitmap_cell_scale(font_size);
            let leading = ((line_height - glyph_h) * 0.5).max(0.0);
            leading + glyph_h
        }
    }
}

pub(crate) fn bitmap_cell_scale(font_size: f32) -> f32 {
    (font_size / 8.0).max(1.0)
}

/// 5x7 monochrome bitmap glyph (7 rows, bits 4..0 represent columns 0..4 left-to-right).
pub(crate) fn bitmap_glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0x00; 7],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0A, 0x1F, 0x0A, 0x0A, 0x1F, 0x0A, 0x00],
        '$' => [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '*' => [0x00, 0x0A, 0x04, 0x1F, 0x04, 0x0A, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        ';' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        '\\' => [0x10, 0x08, 0x08, 0x04, 0x02, 0x02, 0x01],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '`' => [0x08, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x09, 0x08, 0x1C, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x0F, 0x11, 0x0F, 0x01, 0x11, 0x0E],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0D, 0x13, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        '{' => [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '}' => [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08],
        '~' => [0x00, 0x00, 0x08, 0x15, 0x02, 0x00, 0x00],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}
