use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use fontdue::{Font, FontSettings, Metrics};
use rusty_style::{FontFamily, FontWeight, TextTransform};

const MAX_FONT_CACHE_ENTRIES: usize = 4096;
const FAMILY_SANS: u8 = 0;
const FAMILY_MONO: u8 = 1;
const FAMILY_SERIF: u8 = 2;

type GlyphCacheKey = (u8, bool, char, u32);
type CachedGlyph = (Metrics, Arc<[u8]>);

#[derive(Default)]
struct FontCaches {
    glyphs: HashMap<GlyphCacheKey, CachedGlyph>,
    advances: HashMap<GlyphCacheKey, f32>,
}

/// Cached system sans-serif, monospace, and serif fonts (normal + optional bold) with a built-in
/// 5x7 ASCII bitmap fallback so headless CI environments always measure and render visible text.
#[derive(Clone)]
pub struct FontEngine {
    regular: Option<Arc<Font>>,
    bold: Option<Arc<Font>>,
    mono_regular: Option<Arc<Font>>,
    mono_bold: Option<Arc<Font>>,
    serif_regular: Option<Arc<Font>>,
    serif_bold: Option<Arc<Font>>,
    caches: Arc<Mutex<FontCaches>>,
}

struct CachedFonts {
    regular: Option<Arc<Font>>,
    bold: Option<Arc<Font>>,
    mono_regular: Option<Arc<Font>>,
    mono_bold: Option<Arc<Font>>,
    serif_regular: Option<Arc<Font>>,
    serif_bold: Option<Arc<Font>>,
}

fn load_font_face(db: &fontdb::Database, id: fontdb::ID) -> Option<Arc<Font>> {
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
}

fn load_family_pair(
    db: &fontdb::Database,
    families: &[fontdb::Family<'_>],
) -> (Option<Arc<Font>>, Option<Arc<Font>>) {
    let reg_id = db.query(&fontdb::Query {
        families,
        weight: fontdb::Weight::NORMAL,
        ..Default::default()
    });
    let regular = reg_id.and_then(|id| load_font_face(db, id));

    let bold_id = db.query(&fontdb::Query {
        families,
        weight: fontdb::Weight::BOLD,
        ..Default::default()
    });
    let bold = bold_id
        .filter(|id| Some(*id) != reg_id)
        .and_then(|id| load_font_face(db, id));

    (regular, bold)
}

fn load_system_fonts() -> &'static CachedFonts {
    static FONTS: OnceLock<CachedFonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();

        let sans_families = [
            fontdb::Family::SansSerif,
            fontdb::Family::Name("SF Pro Text"),
            fontdb::Family::Name("Helvetica Neue"),
            fontdb::Family::Name("Helvetica"),
            fontdb::Family::Name("Arial"),
            fontdb::Family::Name("DejaVu Sans"),
            fontdb::Family::Name("Liberation Sans"),
            fontdb::Family::Name("Segoe UI"),
        ];
        let mono_families = [
            fontdb::Family::Monospace,
            fontdb::Family::Name("SF Mono"),
            fontdb::Family::Name("Menlo"),
            fontdb::Family::Name("Consolas"),
            fontdb::Family::Name("DejaVu Sans Mono"),
            fontdb::Family::Name("Liberation Mono"),
        ];
        let serif_families = [
            fontdb::Family::Serif,
            fontdb::Family::Name("Georgia"),
            fontdb::Family::Name("Times New Roman"),
            fontdb::Family::Name("DejaVu Serif"),
            fontdb::Family::Name("Liberation Serif"),
        ];

        let (regular, bold) = load_family_pair(&db, &sans_families);
        let (mono_regular, mono_bold) = load_family_pair(&db, &mono_families);
        let (serif_regular, serif_bold) = load_family_pair(&db, &serif_families);

        CachedFonts {
            regular,
            bold,
            mono_regular,
            mono_bold,
            serif_regular,
            serif_bold,
        }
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
            mono_regular: cached.mono_regular.clone(),
            mono_bold: cached.mono_bold.clone(),
            serif_regular: cached.serif_regular.clone(),
            serif_bold: cached.serif_bold.clone(),
            caches: Arc::new(Mutex::new(FontCaches::default())),
        }
    }

    /// Construct a `FontEngine` that exclusively uses the built-in bitmap fallback (useful in tests).
    #[cfg(test)]
    pub(crate) fn bitmap_only() -> Self {
        Self {
            regular: None,
            bold: None,
            mono_regular: None,
            mono_bold: None,
            serif_regular: None,
            serif_bold: None,
            caches: Arc::new(Mutex::new(FontCaches::default())),
        }
    }

    pub fn has_system_font(&self) -> bool {
        self.regular.is_some() || self.mono_regular.is_some() || self.serif_regular.is_some()
    }

    /// Apply CSS `text-transform` (`uppercase`, `lowercase`, `capitalize`, or `none`).
    pub fn apply_text_transform(text: &str, transform: TextTransform) -> String {
        match transform {
            TextTransform::None => text.to_string(),
            TextTransform::Uppercase => text.to_uppercase(),
            TextTransform::Lowercase => text.to_lowercase(),
            TextTransform::Capitalize => {
                let mut out = String::with_capacity(text.len());
                let mut cap_next = true;
                for ch in text.chars() {
                    if ch.is_whitespace() {
                        cap_next = true;
                        out.push(ch);
                    } else if cap_next {
                        for up in ch.to_uppercase() {
                            out.push(up);
                        }
                        cap_next = false;
                    } else {
                        out.push(ch);
                    }
                }
                out
            }
        }
    }

    fn resolve_family_pair(
        &self,
        family: Option<&FontFamily>,
    ) -> (u8, Option<&Font>, Option<&Font>) {
        match family {
            Some(FontFamily::Mono) if self.mono_regular.is_some() => (
                FAMILY_MONO,
                self.mono_regular.as_deref(),
                self.mono_bold.as_deref(),
            ),
            Some(FontFamily::Serif) if self.serif_regular.is_some() => (
                FAMILY_SERIF,
                self.serif_regular.as_deref(),
                self.serif_bold.as_deref(),
            ),
            _ => (FAMILY_SANS, self.regular.as_deref(), self.bold.as_deref()),
        }
    }

    pub(crate) fn select_font_family(
        &self,
        weight: FontWeight,
        family: Option<&FontFamily>,
    ) -> Option<&Font> {
        let (_, reg, bold) = self.resolve_family_pair(family);
        if weight.numeric() >= 600
            && let Some(b) = bold
        {
            return Some(b);
        }
        reg
    }

    fn font_cache_key_family(
        &self,
        weight: FontWeight,
        family: Option<&FontFamily>,
    ) -> Option<(&Font, u8, bool)> {
        let (bucket, reg, bold) = self.resolve_family_pair(family);
        if weight.numeric() >= 600
            && let Some(b) = bold
        {
            return Some((b, bucket, true));
        }
        reg.map(|f| (f, bucket, false))
    }

    pub fn is_faux_bold(&self, weight: FontWeight) -> bool {
        self.is_faux_bold_family(weight, None)
    }

    pub fn is_faux_bold_family(&self, weight: FontWeight, family: Option<&FontFamily>) -> bool {
        let (_, _, bold) = self.resolve_family_pair(family);
        weight.numeric() >= 600 && bold.is_none()
    }

    /// Resolve CSS `line-height` (multiplier when `<= 4.0`, pixels when `> 4.0`) to logical pixels.
    pub fn resolve_line_height(font_size: f32, line_height: Option<f32>) -> f32 {
        match line_height {
            Some(lh) if lh > 0.0 && lh <= 4.0 => (font_size * lh).ceil(),
            Some(lh) if lh > 4.0 => lh,
            _ => (font_size * 1.35).ceil(),
        }
    }

    /// Rasterize each character in `text` through the bounded glyph cache, calling `f`
    /// with `(ch, metrics, coverage_bitmap)`. Returns `false` if no system font is available
    /// and the caller should fall back to the built-in 5x7 bitmap font.
    #[cfg(test)]
    pub(crate) fn with_rasterized_glyphs<F>(
        &self,
        text: &str,
        scaled_size: f32,
        weight: FontWeight,
        f: F,
    ) -> bool
    where
        F: FnMut(char, Metrics, &[u8]),
    {
        self.with_rasterized_glyphs_family(text, scaled_size, weight, None, f)
    }

    /// Family-aware variant of [`Self::with_rasterized_glyphs`].
    pub(crate) fn with_rasterized_glyphs_family<F>(
        &self,
        text: &str,
        scaled_size: f32,
        weight: FontWeight,
        family: Option<&FontFamily>,
        mut f: F,
    ) -> bool
    where
        F: FnMut(char, Metrics, &[u8]),
    {
        let Some((font, family_bucket, is_bold)) = self.font_cache_key_family(weight, family)
        else {
            return false;
        };
        let size_key = (scaled_size.max(1.0) * 4.0).round() as u32;
        let quantized_size = (size_key as f32 * 0.25).max(1.0);
        let mut guard = self.caches.lock().expect("font cache mutex poisoned");
        for ch in text.chars() {
            let key = (family_bucket, is_bold, ch, size_key);
            if !guard.glyphs.contains_key(&key) {
                if guard.glyphs.len() >= MAX_FONT_CACHE_ENTRIES {
                    guard.glyphs.clear();
                }
                let (metrics, bitmap) = font.rasterize(ch, quantized_size);
                guard.glyphs.insert(key, (metrics, Arc::from(bitmap)));
            }
            if let Some((metrics, bitmap)) = guard.glyphs.get(&key) {
                f(ch, *metrics, bitmap.as_ref());
            }
        }
        true
    }

    #[inline]
    fn cached_char_advance(
        font: &Font,
        family_bucket: u8,
        is_bold: bool,
        size_key: u32,
        quantized_size: f32,
        advances: &mut HashMap<GlyphCacheKey, f32>,
        ch: char,
    ) -> f32 {
        let key = (family_bucket, is_bold, ch, size_key);
        if let Some(&adv) = advances.get(&key) {
            return adv;
        }
        if advances.len() >= MAX_FONT_CACHE_ENTRIES {
            advances.clear();
        }
        let adv = font.metrics(ch, quantized_size).advance_width;
        advances.insert(key, adv);
        adv
    }

    /// Measure the advance width of a single line of text in logical pixels.
    pub fn measure_line(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
    ) -> f32 {
        self.measure_text_with_family(text, font_size, weight, letter_spacing, None)
    }

    /// Measure the advance width of a single line of text in logical pixels using `family`.
    pub fn measure_text_with_family(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        family: Option<&FontFamily>,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let font_size = font_size.max(1.0);
        if let Some((font, family_bucket, is_bold)) = self.font_cache_key_family(weight, family) {
            let size_key = (font_size * 4.0).round() as u32;
            let quantized_size = (size_key as f32 * 0.25).max(1.0);
            let mut guard = self.caches.lock().expect("font cache mutex poisoned");
            let mut width = 0.0f32;
            let mut count = 0usize;
            for ch in text.chars() {
                width += Self::cached_char_advance(
                    font,
                    family_bucket,
                    is_bold,
                    size_key,
                    quantized_size,
                    &mut guard.advances,
                    ch,
                );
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

    /// Truncate `text` to fit within `max_width`, appending `…` when characters are dropped.
    pub fn truncate_with_ellipsis(
        &self,
        text: &str,
        max_width: f32,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
    ) -> String {
        self.truncate_with_ellipsis_family(text, max_width, font_size, weight, letter_spacing, None)
    }

    /// Family-aware variant of [`Self::truncate_with_ellipsis`].
    pub fn truncate_with_ellipsis_family(
        &self,
        text: &str,
        max_width: f32,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        family: Option<&FontFamily>,
    ) -> String {
        if text.is_empty() {
            return String::new();
        }
        if self.measure_text_with_family(text, font_size, weight, letter_spacing, family)
            <= max_width
        {
            return text.to_string();
        }
        self.truncate_forced_ellipsis_family(
            text,
            max_width,
            font_size,
            weight,
            letter_spacing,
            family,
        )
    }

    /// Truncate `text` (always appending `…`) so the result fits within `max_width`.
    pub(crate) fn truncate_forced_ellipsis_family(
        &self,
        text: &str,
        max_width: f32,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        family: Option<&FontFamily>,
    ) -> String {
        const ELLIPSIS: &str = "…";
        let ellipsis_w =
            self.measure_text_with_family(ELLIPSIS, font_size, weight, letter_spacing, family);
        if max_width <= ellipsis_w {
            return ELLIPSIS.to_string();
        }
        let mut out = String::new();
        for ch in text.chars() {
            let mut candidate = out.clone();
            candidate.push(ch);
            let candidate_w = self.measure_text_with_family(
                &candidate,
                font_size,
                weight,
                letter_spacing,
                family,
            );
            if candidate_w + letter_spacing + ellipsis_w > max_width {
                break;
            }
            out.push(ch);
        }
        let trimmed = out.trim_end();
        format!("{trimmed}{ELLIPSIS}")
    }

    /// Wrap `text` against an optional maximum width in O(n), preserving explicit `\n` breaks
    /// and breaking overly long words at character boundaries.
    pub fn wrap_text(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> Vec<String> {
        self.wrap_text_with_family(text, font_size, weight, letter_spacing, max_width, None)
    }

    /// Family-aware variant of [`Self::wrap_text`].
    pub fn wrap_text_with_family(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        max_width: Option<f32>,
        family: Option<&FontFamily>,
    ) -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }
        let Some(limit) = max_width else {
            return text.split('\n').map(str::to_string).collect();
        };
        let limit = limit.max(1.0);
        let font_size = font_size.max(1.0);

        let font_info = self.font_cache_key_family(weight, family);
        let size_key = (font_size * 4.0).round() as u32;
        let quantized_size = (size_key as f32 * 0.25).max(1.0);
        let bitmap_adv = 6.0 * bitmap_cell_scale(font_size);
        let mut guard = font_info
            .is_some()
            .then(|| self.caches.lock().expect("font cache mutex poisoned"));

        let mut char_adv = |ch: char| -> f32 {
            if let (Some((font, family_bucket, is_bold)), Some(caches)) =
                (font_info, guard.as_deref_mut())
            {
                Self::cached_char_advance(
                    font,
                    family_bucket,
                    is_bold,
                    size_key,
                    quantized_size,
                    &mut caches.advances,
                    ch,
                )
            } else {
                bitmap_adv
            }
        };

        let space_w = char_adv(' ');
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            if paragraph.is_empty() {
                lines.push(String::new());
                continue;
            }

            let mut current = String::new();
            let mut current_w = 0.0f32;
            let mut saw_word = false;

            for word in paragraph.split_whitespace() {
                saw_word = true;
                let mut word_w = 0.0f32;
                for (word_chars, ch) in word.chars().enumerate() {
                    if word_chars > 0 {
                        word_w += letter_spacing;
                    }
                    word_w += char_adv(ch);
                }

                if current.is_empty() {
                    if word_w <= limit {
                        current.push_str(word);
                        current_w = word_w;
                    } else {
                        push_broken_word(
                            word,
                            limit,
                            letter_spacing,
                            &mut char_adv,
                            &mut lines,
                            &mut current,
                            &mut current_w,
                        );
                    }
                } else {
                    let candidate_w =
                        current_w + letter_spacing + space_w + letter_spacing + word_w;
                    if candidate_w <= limit {
                        current.push(' ');
                        current.push_str(word);
                        current_w = candidate_w;
                    } else {
                        lines.push(std::mem::take(&mut current));
                        current_w = 0.0;
                        if word_w <= limit {
                            current.push_str(word);
                            current_w = word_w;
                        } else {
                            push_broken_word(
                                word,
                                limit,
                                letter_spacing,
                                &mut char_adv,
                                &mut lines,
                                &mut current,
                                &mut current_w,
                            );
                        }
                    }
                }
            }
            if !current.is_empty() {
                lines.push(current);
            } else if !saw_word {
                lines.push(String::new());
            }
        }
        lines
    }

    /// Wrap text for editable controls (`<textarea>`), preserving explicit `\n` breaks,
    /// whitespace, and returning `(start_char_index, line_text)` pairs so caret indices map
    /// accurately across wrapped lines.
    pub(crate) fn wrap_preserved_lines(
        &self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        max_width: f32,
    ) -> Vec<(usize, String)> {
        if text.is_empty() {
            return vec![(0, String::new())];
        }
        let limit = max_width.max(1.0);
        let font_size = font_size.max(1.0);

        let font_info = self.font_cache_key_family(weight, None);
        let size_key = (font_size * 4.0).round() as u32;
        let quantized_size = (size_key as f32 * 0.25).max(1.0);
        let bitmap_adv = 6.0 * bitmap_cell_scale(font_size);
        let mut guard = font_info
            .is_some()
            .then(|| self.caches.lock().expect("font cache mutex poisoned"));

        let mut char_adv = |ch: char| -> f32 {
            if let (Some((font, family_bucket, is_bold)), Some(caches)) =
                (font_info, guard.as_deref_mut())
            {
                Self::cached_char_advance(
                    font,
                    family_bucket,
                    is_bold,
                    size_key,
                    quantized_size,
                    &mut caches.advances,
                    ch,
                )
            } else {
                bitmap_adv
            }
        };

        let mut lines = Vec::new();
        let mut char_offset = 0usize;

        for paragraph in text.split('\n') {
            if paragraph.is_empty() {
                lines.push((char_offset, String::new()));
                char_offset += 1;
                continue;
            }

            let mut current = String::new();
            let mut current_start = char_offset;
            let mut current_w = 0.0f32;
            let mut current_len = 0usize;

            let mut idx = 0usize;
            let bytes = paragraph;
            let mut chars = bytes.char_indices().peekable();
            while let Some((start_b, first_ch)) = chars.next() {
                let is_ws = first_ch.is_whitespace();
                let mut end_b = start_b + first_ch.len_utf8();
                let mut tok_chars = 1usize;
                let mut tok_w = char_adv(first_ch);

                while let Some(&(_, next_ch)) = chars.peek() {
                    if next_ch.is_whitespace() != is_ws {
                        break;
                    }
                    let (nb, ch) = chars.next().expect("peeked char must exist");
                    end_b = nb + ch.len_utf8();
                    tok_w += letter_spacing + char_adv(ch);
                    tok_chars += 1;
                }

                let token = &paragraph[start_b..end_b];
                let tok_start = char_offset + idx;
                idx += tok_chars;

                let added_w = if current.is_empty() {
                    tok_w
                } else {
                    current_w + letter_spacing + tok_w
                };

                if added_w <= limit {
                    current.push_str(token);
                    current_w = added_w;
                    current_len += tok_chars;
                } else {
                    if !current.is_empty() {
                        lines.push((current_start, std::mem::take(&mut current)));
                        current_start = tok_start;
                        current_w = 0.0;
                        current_len = 0;
                    }
                    if tok_w <= limit {
                        current.push_str(token);
                        current_w = tok_w;
                        current_len = tok_chars;
                    } else {
                        for ch in token.chars() {
                            let cw = char_adv(ch);
                            let next_w = if current.is_empty() {
                                cw
                            } else {
                                current_w + letter_spacing + cw
                            };
                            if !current.is_empty() && next_w > limit {
                                let next_start = current_start + current_len;
                                lines.push((current_start, std::mem::take(&mut current)));
                                current_start = next_start;
                                current_w = 0.0;
                                current_len = 0;
                            }
                            if current.is_empty() {
                                current_w = cw;
                            } else {
                                current_w += letter_spacing + cw;
                            }
                            current.push(ch);
                            current_len += 1;
                        }
                    }
                }
            }

            lines.push((current_start, current));
            char_offset += idx + 1;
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
        self.baseline_offset_family(font_size, weight, line_height, None)
    }

    /// Family-aware variant of [`Self::baseline_offset`].
    pub fn baseline_offset_family(
        &self,
        font_size: f32,
        weight: FontWeight,
        line_height: f32,
        family: Option<&FontFamily>,
    ) -> f32 {
        let font_size = font_size.max(1.0);
        if let Some(font) = self.select_font_family(weight, family)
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

fn push_broken_word(
    word: &str,
    limit: f32,
    letter_spacing: f32,
    char_adv: &mut impl FnMut(char) -> f32,
    lines: &mut Vec<String>,
    current: &mut String,
    current_w: &mut f32,
) {
    for ch in word.chars() {
        let cw = char_adv(ch);
        let next_w = if current.is_empty() {
            cw
        } else {
            *current_w + letter_spacing + cw
        };
        if !current.is_empty() && next_w > limit {
            lines.push(std::mem::take(current));
            *current_w = 0.0;
        }
        if current.is_empty() {
            *current_w = cw;
        } else {
            *current_w += letter_spacing + cw;
        }
        current.push(ch);
    }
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
        '…' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x15, 0x00],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_text_preserves_newlines_and_breaks_long_words() {
        let engine = FontEngine::bitmap_only();
        // Bitmap font at size 8 has cell=1 -> 6px per char.
        // max_width = 24.0 fits 4 chars per line.
        let lines = engine.wrap_text("abcdefghij\n\nxy", 8.0, FontWeight::Normal, 0.0, Some(24.0));
        assert_eq!(lines, vec!["abcd", "efgh", "ij", "", "xy"]);
    }

    #[test]
    fn wrap_text_matches_incremental_letter_spacing() {
        let engine = FontEngine::bitmap_only();
        // With font_size=8, char_adv=6.0, letter_spacing=2.0:
        // "ab cd" = 5*6 + 4*2 = 38.0 -> fits in 38, wraps at 37.
        assert_eq!(
            engine.wrap_text("ab cd", 8.0, FontWeight::Normal, 2.0, Some(38.0)),
            vec!["ab cd"]
        );
        assert_eq!(
            engine.wrap_text("ab cd", 8.0, FontWeight::Normal, 2.0, Some(37.0)),
            vec!["ab", "cd"]
        );
    }

    #[test]
    fn wrap_preserved_lines_tracks_char_offsets() {
        let engine = FontEngine::bitmap_only();
        // max_width=24 -> 4 chars per line.
        let lines =
            engine.wrap_preserved_lines("hi there\n\nabcdef", 8.0, FontWeight::Normal, 0.0, 24.0);
        assert_eq!(
            lines,
            vec![
                (0, "hi ".to_string()),
                (3, "ther".to_string()),
                (7, "e".to_string()),
                (9, String::new()),
                (10, "abcd".to_string()),
                (14, "ef".to_string()),
            ]
        );
    }

    #[test]
    fn glyph_cache_is_populated_and_reused() {
        let engine = FontEngine::new();
        if !engine.has_system_font() {
            return;
        }
        let mut count = 0usize;
        assert!(
            engine.with_rasterized_glyphs("aba", 16.0, FontWeight::Normal, |_, _, _| {
                count += 1;
            })
        );
        assert_eq!(count, 3);
        let cache_len = engine.caches.lock().unwrap().glyphs.len();
        assert_eq!(cache_len, 2);
    }
}
