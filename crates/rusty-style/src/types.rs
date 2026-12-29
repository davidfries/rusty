use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// RGBA color with 8-bit channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parse `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Self::rgb(r * 17, g * 17, b * 17))
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
                Some(Self::rgba(r * 17, g * 17, b * 17, a * 17))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Self::rgba(r, g, b, a))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Dimension {
    Auto,
    Px(f32),
    Percent(f32),
    Vw(f32),
    Vh(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Edges {
    pub top: Option<Dimension>,
    pub right: Option<Dimension>,
    pub bottom: Option<Dimension>,
    pub left: Option<Dimension>,
}

impl Edges {
    pub const fn all(dim: Dimension) -> Self {
        Self {
            top: Some(dim),
            right: Some(dim),
            bottom: Some(dim),
            left: Some(dim),
        }
    }

    pub const fn xy(x: Dimension, y: Dimension) -> Self {
        Self {
            top: Some(y),
            right: Some(x),
            bottom: Some(y),
            left: Some(x),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.top.is_none() && self.right.is_none() && self.bottom.is_none() && self.left.is_none()
    }

    pub fn merge(&self, other: &Self) -> Self {
        Self {
            top: other.top.or(self.top),
            right: other.right.or(self.right),
            bottom: other.bottom.or(self.bottom),
            left: other.left.or(self.left),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Display {
    Flex,
    Grid,
    Block,
    Inline,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlexDirection {
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JustifyContent {
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    Baseline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlignSelf {
    Auto,
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    Baseline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Position {
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
    Clip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontWeight {
    Normal,
    Medium,
    SemiBold,
    Bold,
    Custom(u16),
}

impl FontWeight {
    pub fn numeric(self) -> u16 {
        match self {
            Self::Normal => 400,
            Self::Medium => 500,
            Self::SemiBold => 600,
            Self::Bold => 700,
            Self::Custom(w) => w,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
    NotAllowed,
    Grab,
    Grabbing,
    Move,
    Crosshair,
    Wait,
    Help,
    ColResize,
    RowResize,
    NwseResize,
    NeswResize,
    ZoomIn,
    ZoomOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BorderStyle {
    Solid,
    Dashed,
    Dotted,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BorderWidths {
    pub top: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    pub left: Option<f32>,
}

impl BorderWidths {
    pub const fn all(v: f32) -> Self {
        Self {
            top: Some(v),
            right: Some(v),
            bottom: Some(v),
            left: Some(v),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.top.is_none() && self.right.is_none() && self.bottom.is_none() && self.left.is_none()
    }

    pub fn merge(&self, other: &Self) -> Self {
        Self {
            top: other.top.or(self.top),
            right: other.right.or(self.right),
            bottom: other.bottom.or(self.bottom),
            left: other.left.or(self.left),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BorderRadii {
    pub top_left: Option<f32>,
    pub top_right: Option<f32>,
    pub bottom_right: Option<f32>,
    pub bottom_left: Option<f32>,
}

impl BorderRadii {
    pub const fn all(v: f32) -> Self {
        Self {
            top_left: Some(v),
            top_right: Some(v),
            bottom_right: Some(v),
            bottom_left: Some(v),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.top_left.is_none()
            && self.top_right.is_none()
            && self.bottom_right.is_none()
            && self.bottom_left.is_none()
    }

    pub fn merge(&self, other: &Self) -> Self {
        Self {
            top_left: other.top_left.or(self.top_left),
            top_right: other.top_right.or(self.top_right),
            bottom_right: other.bottom_right.or(self.bottom_right),
            bottom_left: other.bottom_left.or(self.bottom_left),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GridTrack {
    Fr(f32),
    Px(f32),
    Percent(f32),
    Auto,
    MinMax { min_px: f32, max_fr: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub color: Color,
    pub position: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinearGradient {
    pub angle_deg: f32,
    pub stops: Vec<GradientStop>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Transform2D {
    pub translate_x: Option<Dimension>,
    pub translate_y: Option<Dimension>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub rotate_deg: Option<f32>,
}

impl Transform2D {
    pub fn is_empty(&self) -> bool {
        self.translate_x.is_none()
            && self.translate_y.is_none()
            && self.scale_x.is_none()
            && self.scale_y.is_none()
            && self.rotate_deg.is_none()
    }

    pub fn merge(&self, other: &Self) -> Self {
        Self {
            translate_x: other.translate_x.or(self.translate_x),
            translate_y: other.translate_y.or(self.translate_y),
            scale_x: other.scale_x.or(self.scale_x),
            scale_y: other.scale_y.or(self.scale_y),
            rotate_deg: other.rotate_deg.or(self.rotate_deg),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontFamily {
    Sans,
    Serif,
    Mono,
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhiteSpace {
    Normal,
    Nowrap,
    Pre,
    PreWrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visibility {
    Visible,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerEvents {
    Auto,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Breakpoint {
    Sm,
    Md,
    Lg,
    Xl,
    Xl2,
}

impl Breakpoint {
    pub const fn min_width(self) -> f32 {
        match self {
            Self::Sm => 640.0,
            Self::Md => 768.0,
            Self::Lg => 1024.0,
            Self::Xl => 1280.0,
            Self::Xl2 => 1536.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

/// Platform-independent native style resolved from CSS, Tailwind, and inline styles.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NativeStyle {
    // Layout
    pub display: Option<Display>,
    pub flex_direction: Option<FlexDirection>,
    pub flex_wrap: Option<FlexWrap>,
    pub justify_content: Option<JustifyContent>,
    pub align_items: Option<AlignItems>,
    pub align_self: Option<AlignSelf>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub flex_basis: Option<Dimension>,
    pub gap: Option<f32>,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub grid_columns: Option<u16>,
    #[serde(default)]
    pub grid_rows: Option<u16>,
    #[serde(default)]
    pub grid_template_columns: Option<Vec<GridTrack>>,
    #[serde(default)]
    pub grid_template_rows: Option<Vec<GridTrack>>,
    #[serde(default)]
    pub grid_column_span: Option<u16>,
    #[serde(default)]
    pub grid_row_span: Option<u16>,
    #[serde(default)]
    pub justify_items: Option<AlignItems>,
    #[serde(default)]
    pub justify_self: Option<AlignSelf>,
    #[serde(default)]
    pub aspect_ratio: Option<f32>,
    #[serde(default)]
    pub order: Option<i32>,
    #[serde(default)]
    pub z_index: Option<i32>,
    pub position: Option<Position>,
    pub inset: Edges,

    // Box model
    pub width: Option<Dimension>,
    pub height: Option<Dimension>,
    pub min_width: Option<Dimension>,
    pub max_width: Option<Dimension>,
    pub min_height: Option<Dimension>,
    pub max_height: Option<Dimension>,
    pub padding: Edges,
    pub margin: Edges,
    pub overflow_x: Option<Overflow>,
    pub overflow_y: Option<Overflow>,

    // Visual
    pub background_color: Option<Color>,
    #[serde(default)]
    pub background_gradient: Option<LinearGradient>,
    pub color: Option<Color>,
    pub border_width: Option<f32>,
    #[serde(default)]
    pub border_widths: BorderWidths,
    #[serde(default)]
    pub border_style: Option<BorderStyle>,
    pub border_color: Option<Color>,
    pub border_radius: Option<f32>,
    #[serde(default)]
    pub border_radii: BorderRadii,
    #[serde(default)]
    pub ring_width: Option<f32>,
    #[serde(default)]
    pub ring_color: Option<Color>,
    #[serde(default)]
    pub outline_width: Option<f32>,
    #[serde(default)]
    pub outline_color: Option<Color>,
    #[serde(default)]
    pub outline_offset: Option<f32>,
    #[serde(default)]
    pub transform: Transform2D,
    #[serde(default)]
    pub visibility: Option<Visibility>,
    #[serde(default)]
    pub pointer_events: Option<PointerEvents>,
    pub opacity: Option<f32>,
    pub box_shadow: Option<BoxShadow>,
    pub cursor: Option<Cursor>,

    // Typography
    pub font_size: Option<f32>,
    pub font_weight: Option<FontWeight>,
    #[serde(default)]
    pub font_family: Option<FontFamily>,
    #[serde(default)]
    pub font_italic: Option<bool>,
    pub line_height: Option<f32>,
    pub text_align: Option<TextAlign>,
    pub letter_spacing: Option<f32>,
    #[serde(default)]
    pub text_transform: Option<TextTransform>,
    #[serde(default)]
    pub white_space: Option<WhiteSpace>,
    #[serde(default)]
    pub text_overflow_ellipsis: Option<bool>,
    #[serde(default)]
    pub line_clamp: Option<u16>,
    pub text_decoration_line_through: Option<bool>,
    pub text_decoration_underline: Option<bool>,

    // Interactive state overrides & responsive breakpoints
    pub hover: Option<Box<NativeStyle>>,
    #[serde(default)]
    pub focus: Option<Box<NativeStyle>>,
    #[serde(default)]
    pub active: Option<Box<NativeStyle>>,
    #[serde(default)]
    pub disabled: Option<Box<NativeStyle>>,
    #[serde(default)]
    pub responsive: BTreeMap<Breakpoint, NativeStyle>,
}

fn merge_opt_box(
    base: &Option<Box<NativeStyle>>,
    overlay: &Option<Box<NativeStyle>>,
) -> Option<Box<NativeStyle>> {
    match (base, overlay) {
        (Some(a), Some(b)) => Some(Box::new(a.merge(b))),
        (Some(a), None) => Some(a.clone()),
        (None, Some(b)) => Some(b.clone()),
        (None, None) => None,
    }
}

impl NativeStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merge `other` over `self`, with `other`'s `Some(...)` fields taking precedence.
    pub fn merge(&self, other: &Self) -> Self {
        let mut responsive = self.responsive.clone();
        for (bp, bp_style) in &other.responsive {
            responsive
                .entry(*bp)
                .and_modify(|existing| *existing = existing.merge(bp_style))
                .or_insert_with(|| bp_style.clone());
        }

        Self {
            display: other.display.or(self.display),
            flex_direction: other.flex_direction.or(self.flex_direction),
            flex_wrap: other.flex_wrap.or(self.flex_wrap),
            justify_content: other.justify_content.or(self.justify_content),
            align_items: other.align_items.or(self.align_items),
            align_self: other.align_self.or(self.align_self),
            flex_grow: other.flex_grow.or(self.flex_grow),
            flex_shrink: other.flex_shrink.or(self.flex_shrink),
            flex_basis: other.flex_basis.or(self.flex_basis),
            gap: other.gap.or(self.gap),
            row_gap: other.row_gap.or(self.row_gap),
            column_gap: other.column_gap.or(self.column_gap),
            grid_columns: other.grid_columns.or(self.grid_columns),
            grid_rows: other.grid_rows.or(self.grid_rows),
            grid_template_columns: other
                .grid_template_columns
                .clone()
                .or_else(|| self.grid_template_columns.clone()),
            grid_template_rows: other
                .grid_template_rows
                .clone()
                .or_else(|| self.grid_template_rows.clone()),
            grid_column_span: other.grid_column_span.or(self.grid_column_span),
            grid_row_span: other.grid_row_span.or(self.grid_row_span),
            justify_items: other.justify_items.or(self.justify_items),
            justify_self: other.justify_self.or(self.justify_self),
            aspect_ratio: other.aspect_ratio.or(self.aspect_ratio),
            order: other.order.or(self.order),
            z_index: other.z_index.or(self.z_index),
            position: other.position.or(self.position),
            inset: self.inset.merge(&other.inset),
            width: other.width.or(self.width),
            height: other.height.or(self.height),
            min_width: other.min_width.or(self.min_width),
            max_width: other.max_width.or(self.max_width),
            min_height: other.min_height.or(self.min_height),
            max_height: other.max_height.or(self.max_height),
            padding: self.padding.merge(&other.padding),
            margin: self.margin.merge(&other.margin),
            overflow_x: other.overflow_x.or(self.overflow_x),
            overflow_y: other.overflow_y.or(self.overflow_y),
            background_color: other.background_color.or(self.background_color),
            background_gradient: other
                .background_gradient
                .clone()
                .or_else(|| self.background_gradient.clone()),
            color: other.color.or(self.color),
            border_width: other.border_width.or(self.border_width),
            border_widths: self.border_widths.merge(&other.border_widths),
            border_style: other.border_style.or(self.border_style),
            border_color: other.border_color.or(self.border_color),
            border_radius: other.border_radius.or(self.border_radius),
            border_radii: self.border_radii.merge(&other.border_radii),
            ring_width: other.ring_width.or(self.ring_width),
            ring_color: other.ring_color.or(self.ring_color),
            outline_width: other.outline_width.or(self.outline_width),
            outline_color: other.outline_color.or(self.outline_color),
            outline_offset: other.outline_offset.or(self.outline_offset),
            transform: self.transform.merge(&other.transform),
            visibility: other.visibility.or(self.visibility),
            pointer_events: other.pointer_events.or(self.pointer_events),
            opacity: other.opacity.or(self.opacity),
            box_shadow: other.box_shadow.or(self.box_shadow),
            cursor: other.cursor.or(self.cursor),
            font_size: other.font_size.or(self.font_size),
            font_weight: other.font_weight.or(self.font_weight),
            font_family: other
                .font_family
                .clone()
                .or_else(|| self.font_family.clone()),
            font_italic: other.font_italic.or(self.font_italic),
            line_height: other.line_height.or(self.line_height),
            text_align: other.text_align.or(self.text_align),
            letter_spacing: other.letter_spacing.or(self.letter_spacing),
            text_transform: other.text_transform.or(self.text_transform),
            white_space: other.white_space.or(self.white_space),
            text_overflow_ellipsis: other.text_overflow_ellipsis.or(self.text_overflow_ellipsis),
            line_clamp: other.line_clamp.or(self.line_clamp),
            text_decoration_line_through: other
                .text_decoration_line_through
                .or(self.text_decoration_line_through),
            text_decoration_underline: other
                .text_decoration_underline
                .or(self.text_decoration_underline),
            hover: merge_opt_box(&self.hover, &other.hover),
            focus: merge_opt_box(&self.focus, &other.focus),
            active: merge_opt_box(&self.active, &other.active),
            disabled: merge_opt_box(&self.disabled, &other.disabled),
            responsive,
        }
    }

    /// Return a copy of `self` with all responsive breakpoint overrides whose
    /// `min_width() <= viewport_width` merged in ascending order.
    pub fn resolve_for_viewport(&self, viewport_width: f32) -> NativeStyle {
        let mut resolved = self.clone();
        let responsive = std::mem::take(&mut resolved.responsive);
        for (bp, bp_style) in &responsive {
            if bp.min_width() <= viewport_width {
                resolved = resolved.merge(bp_style);
            }
        }
        resolved.responsive.clear();
        resolved
    }

    /// Return `(top, right, bottom, left)` effective border widths, falling back to `border_width`.
    pub fn effective_border_widths(&self) -> (f32, f32, f32, f32) {
        (
            self.border_widths.top.or(self.border_width).unwrap_or(0.0),
            self.border_widths
                .right
                .or(self.border_width)
                .unwrap_or(0.0),
            self.border_widths
                .bottom
                .or(self.border_width)
                .unwrap_or(0.0),
            self.border_widths.left.or(self.border_width).unwrap_or(0.0),
        )
    }

    /// Return `(top_left, top_right, bottom_right, bottom_left)` effective border radii,
    /// falling back to `border_radius`.
    pub fn effective_border_radii(&self) -> (f32, f32, f32, f32) {
        (
            self.border_radii
                .top_left
                .or(self.border_radius)
                .unwrap_or(0.0),
            self.border_radii
                .top_right
                .or(self.border_radius)
                .unwrap_or(0.0),
            self.border_radii
                .bottom_right
                .or(self.border_radius)
                .unwrap_or(0.0),
            self.border_radii
                .bottom_left
                .or(self.border_radius)
                .unwrap_or(0.0),
        )
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Parsed CSS stylesheet mapping selectors (`.class`, `#id`, `tag`, pseudo-classes) to styles.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CssStylesheet {
    /// Class selector name (without leading `.`) -> base style
    pub classes: BTreeMap<String, NativeStyle>,
    /// Element tag selector (lowercase, e.g. `body`, `button`) -> base style
    pub tags: BTreeMap<String, NativeStyle>,
    /// ID selector name (without leading `#`) -> base style
    #[serde(default)]
    pub ids: BTreeMap<String, NativeStyle>,
    /// CSS custom properties (e.g. `--primary` -> `#3b82f6`)
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    /// Warnings for unsupported CSS properties encountered while parsing
    pub warnings: Vec<String>,
}
