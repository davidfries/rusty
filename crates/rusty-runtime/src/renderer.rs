use std::collections::HashMap;

use rusty_style::{
    BorderStyle, BoxShadow, Color, Dimension, FontFamily, FontWeight, GradientStop,
    LinearGradient as CssLinearGradient, NativeStyle, ObjectFit, Overflow, Position,
    RadialGradient as CssRadialGradient, TextAlign, TextTransform, Visibility, WhiteSpace,
};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop as SkiaGradientStop,
    LinearGradient as SkiaLinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Point, RadialGradient as SkiaRadialGradient, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};

pub use crate::font::FontEngine;
use crate::font::{bitmap_cell_scale, bitmap_glyph_5x7};
use crate::gpu::{GpuAdapterInfo, GpuEngine, GpuSurface, OrbitState};
use crate::layout::{
    ComputedNode, ComputedNodeKind, InheritedStyle, LayoutTree, expand_shadow_bounds,
    intersect_rect,
};

pub(crate) const SELECT_OPTION_ROW_HEIGHT: f32 = 32.0;

/// Transient UI interaction state fed into a [`Renderer`] for each frame.
#[derive(Debug, Clone)]
pub struct InteractionState {
    pub hovered_node: Option<usize>,
    pub active_node: Option<usize>,
    pub focused_key: Option<String>,
    pub open_select_key: Option<String>,
    pub scroll_y: f32,
    pub node_scrolls: HashMap<String, (f32, f32)>,
    pub elapsed_time: f32,
    pub mouse_pos: (f32, f32),
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    pub orbit_zoom: f32,
    pub per_node_orbit: HashMap<usize, OrbitState>,
    pub caret_pos: Option<usize>,
    pub selection_anchor: Option<usize>,
    pub selection_all: bool,
    pub input_scroll_x: HashMap<String, f32>,
    pub input_scroll_y: HashMap<String, f32>,
    pub details_open: HashMap<String, bool>,
}

impl Default for InteractionState {
    fn default() -> Self {
        Self {
            hovered_node: None,
            active_node: None,
            focused_key: None,
            open_select_key: None,
            scroll_y: 0.0,
            node_scrolls: HashMap::new(),
            elapsed_time: 0.0,
            mouse_pos: (0.0, 0.0),
            orbit_yaw: 0.0,
            orbit_pitch: 0.0,
            orbit_zoom: 1.0,
            per_node_orbit: HashMap::new(),
            caret_pos: None,
            selection_anchor: None,
            selection_all: false,
            input_scroll_x: HashMap::new(),
            input_scroll_y: HashMap::new(),
            details_open: HashMap::new(),
        }
    }
}

/// Extended inherited typography state used during painting so `font-family`, `italic`,
/// `text-transform`, `white-space`, `truncate`, `line-clamp`, and `overline` propagate to
/// descendant text nodes.
#[derive(Debug, Clone)]
struct RenderInherited {
    base: InheritedStyle,
    font_family: Option<FontFamily>,
    font_italic: bool,
    text_transform: TextTransform,
    white_space: WhiteSpace,
    text_overflow_ellipsis: bool,
    line_clamp: Option<u16>,
    text_decoration_overline: bool,
}

impl Default for RenderInherited {
    fn default() -> Self {
        Self {
            base: InheritedStyle::default(),
            font_family: None,
            font_italic: false,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            text_overflow_ellipsis: false,
            line_clamp: None,
            text_decoration_overline: false,
        }
    }
}

impl RenderInherited {
    fn apply(&self, style: &NativeStyle) -> Self {
        Self {
            base: self.base.apply(style),
            font_family: style
                .font_family
                .clone()
                .or_else(|| self.font_family.clone()),
            font_italic: style.font_italic.unwrap_or(self.font_italic),
            text_transform: style.text_transform.unwrap_or(self.text_transform),
            white_space: style.white_space.unwrap_or(self.white_space),
            text_overflow_ellipsis: style
                .text_overflow_ellipsis
                .unwrap_or(self.text_overflow_ellipsis),
            line_clamp: style.line_clamp.or(self.line_clamp),
            text_decoration_overline: style
                .text_decoration_overline
                .unwrap_or(self.text_decoration_overline),
        }
    }
}

struct OpenSelectOverlay {
    node_id: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    inherited: RenderInherited,
    opacity: f32,
}

impl InteractionState {
    /// Return the orbit state for `node_id`, falling back to the legacy global orbit fields.
    pub fn orbit_for(&self, node_id: usize) -> OrbitState {
        self.per_node_orbit
            .get(&node_id)
            .copied()
            .unwrap_or(OrbitState {
                yaw: self.orbit_yaw,
                pitch: self.orbit_pitch,
                zoom: self.orbit_zoom,
            })
    }
}

/// Viewport rectangle collected during GPU-composited UI painting so the native
/// `wgpu::Surface` presenter can render the 3D scene / WGSL shader directly in VRAM
/// without CPU readback.
#[derive(Debug, Clone)]
pub struct GpuViewportLayer {
    pub node_id: usize,
    pub dst_rect_px: [f32; 4],
    pub clip_rect_px: [u32; 4],
    pub gpu_w: u32,
    pub gpu_h: u32,
    pub origin_logical: (f32, f32),
}

/// Platform-agnostic renderer backend interface.
///
/// The default implementation is [`SkiaSoftwareRenderer`] (`tiny-skia` + `fontdue`).
/// Future GPU (`wgpu`/Vello) or native mobile renderers can implement this trait without
/// changing the layout engine, hook store, or component code.
pub trait Renderer {
    fn resize(&mut self, width: u32, height: u32);
    fn set_scale_factor(&mut self, _scale: f32) {}
    fn render_frame(&mut self, tree: &LayoutTree, state: &InteractionState);
    fn pixels(&self) -> &[u8];
}

/// Pure-Rust CPU renderer built on `tiny-skia` and `fontdue`.
pub struct SkiaSoftwareRenderer {
    width: u32,
    height: u32,
    scale_factor: f32,
    pixmap: Pixmap,
    fonts: FontEngine,
    uncontrolled_values: HashMap<String, String>,
    uncontrolled_checked: HashMap<String, bool>,
}

impl SkiaSoftwareRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let pixmap = Pixmap::new(w, h).expect("failed to allocate rendering pixmap");
        Self {
            width: w,
            height: h,
            scale_factor: 1.0,
            pixmap,
            fonts: FontEngine::new(),
            uncontrolled_values: HashMap::new(),
            uncontrolled_checked: HashMap::new(),
        }
    }

    pub(crate) fn set_uncontrolled(
        &mut self,
        values: &HashMap<String, String>,
        checked: &HashMap<String, bool>,
    ) {
        self.uncontrolled_values.clone_from(values);
        self.uncontrolled_checked.clone_from(checked);
    }

    pub fn font_engine(&self) -> &FontEngine {
        &self.fonts
    }

    pub fn gpu_backend_name(&self) -> &'static str {
        GpuEngine::global()
            .lock()
            .expect("gpu engine mutex poisoned")
            .backend_name()
    }

    pub fn gpu_adapter_info(&self) -> GpuAdapterInfo {
        GpuEngine::global()
            .lock()
            .expect("gpu engine mutex poisoned")
            .gpu_adapter_info()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Raw premultiplied RGBA pixel buffer (`width * height * 4` bytes).
    pub fn pixels_rgba(&self) -> &[u8] {
        self.pixmap.data()
    }

    /// Convert the frame into packed `0x00RRGGBB` pixels directly into `dst` without allocating.
    pub fn write_pixels_xrgb_u32(&self, dst: &mut [u32]) {
        for (out, px) in dst
            .iter_mut()
            .zip(self.pixmap.data().as_chunks::<4>().0.iter())
        {
            let (r, g, b, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
            let (r, g, b) = if a > 0 && a < 255 {
                let half = a >> 1;
                (
                    ((r * 255 + half) / a).min(255),
                    ((g * 255 + half) / a).min(255),
                    ((b * 255 + half) / a).min(255),
                )
            } else {
                (r, g, b)
            };
            *out = (r << 16) | (g << 8) | b;
        }
    }

    /// Convert the frame into packed `0x00RRGGBB` pixels for `softbuffer` presentation.
    pub fn pixels_xrgb_u32(&self) -> Vec<u32> {
        let mut out = vec![0u32; self.pixmap.data().len() / 4];
        self.write_pixels_xrgb_u32(&mut out);
        out
    }

    /// Render the 2D UI layer onto the internal `tiny-skia` pixmap while punching
    /// anti-aliased cutouts for GPU surfaces instead of performing CPU readback.
    ///
    /// Returns the list of visible GPU viewports to be rendered and composited directly
    /// on the GPU by `GpuWindowPresenter`.
    pub fn render_ui_layer(
        &mut self,
        tree: &LayoutTree,
        state: &InteractionState,
    ) -> Vec<GpuViewportLayer> {
        let bg = tree.background_color;
        self.pixmap
            .fill(tiny_skia::Color::from_rgba8(bg.r, bg.g, bg.b, bg.a.max(1)));

        let mut viewports = Vec::new();
        let Some(root) = tree.root else {
            return viewports;
        };

        let logical_w = self.width as f32 / self.scale_factor;
        let logical_h = self.height as f32 / self.scale_factor;
        let viewport_logical = [0.0, 0.0, logical_w, logical_h];
        let root_inherited = RenderInherited::default();
        let mut open_select = None;
        self.paint_node(
            tree,
            root,
            state,
            &root_inherited,
            1.0,
            (0.0, state.scroll_y),
            viewport_logical,
            viewport_logical,
            None,
            false,
            Some(&mut viewports),
            &mut open_select,
        );
        if let Some(overlay) = open_select {
            self.paint_open_select_overlay(tree, &overlay, state, viewport_logical);
        }
        viewports
    }

    fn is_node_or_descendant_hovered(
        tree: &LayoutTree,
        node_id: usize,
        hovered: Option<usize>,
    ) -> bool {
        let Some(mut cur) = hovered else {
            return false;
        };
        loop {
            if cur == node_id {
                return true;
            }
            match tree.nodes.get(cur).and_then(|n| n.parent) {
                Some(parent) => cur = parent,
                None => return false,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_node(
        &mut self,
        tree: &LayoutTree,
        node_id: usize,
        state: &InteractionState,
        parent_inherited: &RenderInherited,
        parent_opacity: f32,
        parent_scroll: (f32, f32),
        viewport_logical: [f32; 4],
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
        ancestor_group_hovered: bool,
        mut gpu_out: Option<&mut Vec<GpuViewportLayer>>,
        open_select_out: &mut Option<OpenSelectOverlay>,
    ) {
        let Some(node) = tree.nodes.get(node_id) else {
            return;
        };
        if node.hidden {
            return;
        }

        let is_hovered = Self::is_node_or_descendant_hovered(tree, node.id, state.hovered_node);
        let is_focused = state.focused_key.as_deref() == Some(node.focus_key.as_str());
        let is_active = state.active_node == Some(node.id);
        let effective_style = compute_effective_style(
            node,
            is_hovered,
            is_focused,
            is_active,
            ancestor_group_hovered,
        );
        let child_group_hovered = ancestor_group_hovered || (node.is_group_host && is_hovered);

        if effective_style.visibility == Some(Visibility::Hidden) {
            return;
        }

        let is_fixed = effective_style.position == Some(Position::Fixed);
        let node_scroll = if is_fixed { (0.0, 0.0) } else { parent_scroll };
        let node_clip_ref = if is_fixed {
            viewport_logical
        } else {
            clip_logical
        };
        let node_mask = if is_fixed { None } else { mask };

        let shifted_subtree = [
            node.subtree_bounds[0] - node_scroll.0,
            node.subtree_bounds[1] - node_scroll.1,
            node.subtree_bounds[2],
            node.subtree_bounds[3],
        ];
        if !rects_intersect(shifted_subtree, node_clip_ref) {
            return;
        }

        let x = node.x - node_scroll.0;
        let y = node.y - node_scroll.1;
        let w = node.width;
        let h = node.height;

        let opacity = (parent_opacity * effective_style.opacity.unwrap_or(1.0)).clamp(0.0, 1.0);
        if opacity <= 0.001 {
            return;
        }

        match &node.kind {
            ComputedNodeKind::Text(raw_text) => {
                if !raw_text.is_empty()
                    && w > 0.0
                    && h > 0.0
                    && rects_intersect([x, y, w, h], node_clip_ref)
                {
                    self.paint_text_lines(
                        node,
                        raw_text,
                        parent_inherited,
                        x,
                        y,
                        opacity,
                        node_clip_ref,
                        node_mask,
                    );
                }
            }
            ComputedNodeKind::Element { tag } => {
                let effective_inherited = parent_inherited.apply(&effective_style);
                let is_checkbox = tag == "input" && is_checkbox_node(node);
                let is_radio = tag == "input" && is_radio_node(node);
                let is_range = tag == "input" && is_range_node(node);
                let is_select = tag == "select";
                let is_hr = tag == "hr";
                let is_svg = tag == "svg";
                let is_img = tag == "img";
                let is_progress = tag == "progress";
                let is_dialog = tag == "dialog";
                let is_summary = tag == "summary";
                let is_native_custom_box =
                    is_checkbox || is_radio || is_range || is_hr || is_progress;
                let is_focus_ring_control = node.is_input() || is_select;
                let focus_pad: f32 = if is_focused && is_focus_ring_control {
                    4.0
                } else {
                    0.0
                };
                let ring_pad = effective_style.ring_width.unwrap_or(0.0).max(0.0)
                    + effective_style.ring_offset_width.unwrap_or(0.0).max(0.0);
                let extra_pad = focus_pad.max(ring_pad).max(
                    effective_style.outline_width.unwrap_or(0.0)
                        + effective_style.outline_offset.unwrap_or(0.0).max(0.0),
                );
                let own_bounds = expand_shadow_bounds(&effective_style, x, y, w, h, extra_pad);
                if is_dialog {
                    self.draw_solid_rect(
                        viewport_logical[0],
                        viewport_logical[1],
                        viewport_logical[2],
                        viewport_logical[3],
                        apply_opacity(Color::rgba(0, 0, 0, 140), opacity),
                        viewport_logical,
                        None,
                    );
                }
                if w > 0.0 && h > 0.0 && rects_intersect(own_bounds, node_clip_ref) {
                    self.paint_element_box(
                        &effective_style,
                        x,
                        y,
                        w,
                        h,
                        opacity,
                        node_mask,
                        is_focused,
                        is_focus_ring_control,
                        is_native_custom_box,
                    );

                    if let Some(ref surface) = node.gpu_surface {
                        if let Some(viewports) = gpu_out.as_deref_mut() {
                            self.record_gpu_viewport_cutout(
                                node.id,
                                x,
                                y,
                                w,
                                h,
                                &effective_style,
                                opacity,
                                node_clip_ref,
                                node_mask,
                                viewports,
                            );
                        } else {
                            self.paint_gpu_surface(
                                node.id,
                                surface,
                                x,
                                y,
                                w,
                                h,
                                &effective_style,
                                opacity,
                                node_clip_ref,
                                node_mask,
                                state,
                            );
                        }
                    }

                    if is_checkbox {
                        let checked = effective_checked(node, &self.uncontrolled_checked);
                        self.paint_checkbox(
                            x,
                            y,
                            w,
                            h,
                            checked,
                            &effective_style,
                            opacity,
                            node_mask,
                        );
                    } else if is_radio {
                        let checked = effective_checked(node, &self.uncontrolled_checked);
                        self.paint_radio(x, y, w, h, checked, opacity, node_mask);
                    } else if is_range {
                        self.paint_range(x, y, w, h, node, opacity, node_mask);
                    } else if tag == "input" || tag == "textarea" {
                        self.paint_input_contents(
                            node,
                            &effective_inherited,
                            x,
                            y,
                            opacity,
                            node_clip_ref,
                            node_mask,
                            is_focused,
                            state,
                        );
                    } else if is_select {
                        self.paint_select(
                            tree,
                            node,
                            &effective_inherited,
                            x,
                            y,
                            w,
                            h,
                            opacity,
                            node_clip_ref,
                            node_mask,
                        );
                        if state.open_select_key.as_deref() == Some(node.focus_key.as_str()) {
                            *open_select_out = Some(OpenSelectOverlay {
                                node_id: node.id,
                                x,
                                y,
                                w,
                                h,
                                inherited: effective_inherited.clone(),
                                opacity,
                            });
                        }
                    } else if is_hr {
                        self.paint_hr(x, y, w, h, &effective_style, opacity, node_mask);
                    } else if is_progress {
                        self.paint_progress(x, y, w, h, node, &effective_style, opacity, node_mask);
                    } else if is_img {
                        if let Some(src) = node.attrs.get("src") {
                            self.paint_image(
                                src,
                                &effective_style,
                                x,
                                y,
                                w,
                                h,
                                opacity,
                                node_clip_ref,
                                node_mask,
                            );
                        }
                    } else if is_svg {
                        crate::svg::paint_svg_tree(
                            &mut self.pixmap,
                            tree,
                            node.id,
                            x,
                            y,
                            w,
                            h,
                            self.scale_factor,
                            effective_inherited.base.color,
                            opacity,
                            node_mask,
                        );
                    } else if is_summary {
                        self.paint_summary_disclosure(
                            tree,
                            node,
                            &effective_inherited,
                            x,
                            y,
                            h,
                            opacity,
                            state,
                            node_mask,
                        );
                    }
                }

                // SVG primitives are rendered directly by `paint_svg`.
                if is_svg {
                    return;
                }

                let scrolls_x = matches!(
                    effective_style.overflow_x,
                    Some(Overflow::Scroll | Overflow::Auto)
                );
                let scrolls_y = matches!(
                    effective_style.overflow_y,
                    Some(Overflow::Scroll | Overflow::Auto)
                );
                let child_scroll = (
                    node_scroll.0 + if scrolls_x { node.scroll_offset_x } else { 0.0 },
                    node_scroll.1 + if scrolls_y { node.scroll_offset_y } else { 0.0 },
                );

                let (child_clip, own_mask) =
                    if style_clips_children(&effective_style) && w > 0.0 && h > 0.0 {
                        let next_clip = intersect_rect(node_clip_ref, [x, y, w, h]);
                        if next_clip[2] <= 0.0 || next_clip[3] <= 0.0 {
                            return;
                        }
                        let (tl, tr, br, bl) = effective_style.effective_border_radii();
                        let has_radius = tl > 0.5 || tr > 0.5 || br > 0.5 || bl > 0.5;
                        let children_overflow = node.children.iter().any(|&cid| {
                            let b = tree.nodes[cid].subtree_bounds;
                            b[2] > 0.0
                                && b[3] > 0.0
                                && !rect_contains(
                                    next_clip,
                                    [b[0] - child_scroll.0, b[1] - child_scroll.1, b[2], b[3]],
                                )
                        });
                        let m = if has_radius {
                            let mut m = Mask::new(self.width, self.height);
                            if let Some(ref mut m) = m
                                && let Some(path) =
                                    rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
                            {
                                m.fill_path(
                                    &path,
                                    FillRule::Winding,
                                    true,
                                    Transform::from_scale(self.scale_factor, self.scale_factor),
                                );
                                clip_mask_to_rect_in_place(m, next_clip, self.scale_factor);
                                if let Some(parent) = node_mask {
                                    intersect_mask_in_place(m, parent);
                                }
                            }
                            m
                        } else if children_overflow {
                            let mut m = Mask::new(self.width, self.height);
                            if let Some(ref mut m) = m
                                && let Some(path) = rounded_rect_path(
                                    next_clip[0],
                                    next_clip[1],
                                    next_clip[2],
                                    next_clip[3],
                                    0.0,
                                )
                            {
                                m.fill_path(
                                    &path,
                                    FillRule::Winding,
                                    false,
                                    Transform::from_scale(self.scale_factor, self.scale_factor),
                                );
                                if let Some(parent) = node_mask {
                                    intersect_mask_in_place(m, parent);
                                }
                            }
                            m
                        } else {
                            None
                        };
                        (next_clip, m)
                    } else {
                        (node_clip_ref, None)
                    };

                let child_mask = own_mask.as_ref().or(node_mask);
                let mut ordered_children = node.children.clone();
                ordered_children.sort_by_key(|&cid| tree.nodes[cid].style.z_index.unwrap_or(0));
                for child_id in ordered_children {
                    self.paint_node(
                        tree,
                        child_id,
                        state,
                        &effective_inherited,
                        opacity,
                        child_scroll,
                        viewport_logical,
                        child_clip,
                        child_mask,
                        child_group_hovered,
                        gpu_out.as_deref_mut(),
                        open_select_out,
                    );
                }

                self.paint_dividers(
                    tree,
                    node,
                    &effective_style,
                    x,
                    y,
                    w,
                    h,
                    child_scroll,
                    opacity,
                    child_clip,
                    child_mask,
                );

                if (scrolls_x || scrolls_y) && w > 0.0 && h > 0.0 {
                    self.paint_scrollbars(
                        node, x, y, w, h, scrolls_x, scrolls_y, opacity, child_mask,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_element_box(
        &mut self,
        style: &NativeStyle,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        mask: Option<&Mask>,
        is_focused: bool,
        is_focus_ring_control: bool,
        skip_base_box: bool,
    ) {
        let (tl, tr, br, bl) = style.effective_border_radii();
        let transform = compose_element_transform(style, x, y, w, h, self.scale_factor);

        if !skip_base_box {
            let shadows = style.effective_box_shadows();

            // Outer box shadows (layered soft approximation)
            for shadow in shadows.iter().filter(|s| !s.inset) {
                self.paint_outer_shadow(
                    *shadow, x, y, w, h, tl, tr, br, bl, opacity, transform, mask,
                );
            }

            // Solid background fill
            if let Some(bg) = style.background_color
                && bg.a > 0
                && let Some(path) = rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
            {
                let mut paint = Paint::default();
                paint.set_color_rgba8(
                    bg.r,
                    bg.g,
                    bg.b,
                    ((bg.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                );
                paint.anti_alias = true;
                self.pixmap
                    .fill_path(&path, &paint, FillRule::Winding, transform, mask);
            }

            // Linear gradient background
            if let Some(ref grad) = style.background_gradient
                && grad.stops.len() >= 2
                && let Some(path) = rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
                && let Some(shader) = build_linear_gradient_shader(grad, x, y, w, h, opacity)
            {
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Default::default()
                };
                self.pixmap
                    .fill_path(&path, &paint, FillRule::Winding, transform, mask);
            }

            // Radial gradient background
            if let Some(ref grad) = style.background_radial_gradient
                && grad.stops.len() >= 2
                && let Some(path) = rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
                && let Some(shader) = build_radial_gradient_shader(grad, x, y, w, h, opacity)
            {
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Default::default()
                };
                self.pixmap
                    .fill_path(&path, &paint, FillRule::Winding, transform, mask);
            }

            // Inset box shadows (clipped to the element's rounded rect, above background, below border)
            if shadows.iter().any(|s| s.inset) {
                let mut inset_mask = Mask::new(self.width, self.height);
                if let Some(ref mut m) = inset_mask
                    && let Some(clip_path) = rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
                {
                    m.fill_path(&clip_path, FillRule::Winding, true, transform);
                    if let Some(parent) = mask {
                        intersect_mask_in_place(m, parent);
                    }
                    for shadow in shadows.iter().filter(|s| s.inset) {
                        self.paint_inset_shadow(
                            *shadow, x, y, w, h, tl, tr, br, bl, opacity, transform, m,
                        );
                    }
                }
            }

            // Borders (per-side widths + solid/dashed/dotted/none)
            if style.border_style != Some(BorderStyle::None) {
                let (bt, br_w, bb, bl_w) = style.effective_border_widths();
                let bc = style.border_color.unwrap_or(Color::rgb(203, 213, 225));
                if bc.a > 0 {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(
                        bc.r,
                        bc.g,
                        bc.b,
                        ((bc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                    );
                    paint.anti_alias = true;

                    let uniform = (bt - br_w).abs() < 0.01
                        && (br_w - bb).abs() < 0.01
                        && (bb - bl_w).abs() < 0.01;
                    if uniform && bt > 0.0 {
                        let inset = bt * 0.5;
                        if let Some(path) = rounded_rect_path_radii(
                            x + inset,
                            y + inset,
                            (w - bt).max(0.5),
                            (h - bt).max(0.5),
                            (tl - inset).max(0.0),
                            (tr - inset).max(0.0),
                            (br - inset).max(0.0),
                            (bl - inset).max(0.0),
                        ) {
                            let stroke = make_border_stroke(bt, style.border_style);
                            self.pixmap
                                .stroke_path(&path, &paint, &stroke, transform, mask);
                        }
                    } else if !uniform {
                        if bt > 0.0 {
                            let ly = y + bt * 0.5;
                            let mut pb = PathBuilder::new();
                            pb.move_to(x, ly);
                            pb.line_to(x + w, ly);
                            if let Some(path) = pb.finish() {
                                let stroke = make_border_stroke(bt, style.border_style);
                                self.pixmap
                                    .stroke_path(&path, &paint, &stroke, transform, mask);
                            }
                        }
                        if br_w > 0.0 {
                            let lx = x + w - br_w * 0.5;
                            let mut pb = PathBuilder::new();
                            pb.move_to(lx, y);
                            pb.line_to(lx, y + h);
                            if let Some(path) = pb.finish() {
                                let stroke = make_border_stroke(br_w, style.border_style);
                                self.pixmap
                                    .stroke_path(&path, &paint, &stroke, transform, mask);
                            }
                        }
                        if bb > 0.0 {
                            let ly = y + h - bb * 0.5;
                            let mut pb = PathBuilder::new();
                            pb.move_to(x, ly);
                            pb.line_to(x + w, ly);
                            if let Some(path) = pb.finish() {
                                let stroke = make_border_stroke(bb, style.border_style);
                                self.pixmap
                                    .stroke_path(&path, &paint, &stroke, transform, mask);
                            }
                        }
                        if bl_w > 0.0 {
                            let lx = x + bl_w * 0.5;
                            let mut pb = PathBuilder::new();
                            pb.move_to(lx, y);
                            pb.line_to(lx, y + h);
                            if let Some(path) = pb.finish() {
                                let stroke = make_border_stroke(bl_w, style.border_style);
                                self.pixmap
                                    .stroke_path(&path, &paint, &stroke, transform, mask);
                            }
                        }
                    }
                }
            }
        }

        // Explicit Tailwind ring (with optional ring-offset gap)
        if let Some(rw) = style.ring_width
            && rw > 0.0
        {
            let ro_w = style.ring_offset_width.unwrap_or(0.0).max(0.0);
            if ro_w > 0.0
                && let Some(roc) = style.ring_offset_color
                && roc.a > 0
            {
                let expand = ro_w * 0.5;
                if let Some(path) = rounded_rect_path_radii(
                    x - expand,
                    y - expand,
                    w + expand * 2.0,
                    h + expand * 2.0,
                    (tl + expand).max(0.0),
                    (tr + expand).max(0.0),
                    (br + expand).max(0.0),
                    (bl + expand).max(0.0),
                ) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(
                        roc.r,
                        roc.g,
                        roc.b,
                        ((roc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                    );
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: ro_w,
                        ..Default::default()
                    };
                    self.pixmap
                        .stroke_path(&path, &paint, &stroke, transform, mask);
                }
            }
            let rc = style.ring_color.unwrap_or(Color::rgba(59, 130, 246, 180));
            if rc.a > 0 {
                let expand = ro_w + rw * 0.5;
                if let Some(path) = rounded_rect_path_radii(
                    x - expand,
                    y - expand,
                    w + expand * 2.0,
                    h + expand * 2.0,
                    (tl + expand).max(0.0),
                    (tr + expand).max(0.0),
                    (br + expand).max(0.0),
                    (bl + expand).max(0.0),
                ) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(
                        rc.r,
                        rc.g,
                        rc.b,
                        ((rc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                    );
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: rw,
                        ..Default::default()
                    };
                    self.pixmap
                        .stroke_path(&path, &paint, &stroke, transform, mask);
                }
            }
        }

        // Explicit CSS outline
        if let Some(ow) = style.outline_width
            && ow > 0.0
        {
            let oc = style.outline_color.unwrap_or(Color::rgb(59, 130, 246));
            if oc.a > 0 {
                let offset = style.outline_offset.unwrap_or(0.0);
                let expand = offset + ow * 0.5;
                if let Some(path) = rounded_rect_path_radii(
                    x - expand,
                    y - expand,
                    w + expand * 2.0,
                    h + expand * 2.0,
                    (tl + expand).max(0.0),
                    (tr + expand).max(0.0),
                    (br + expand).max(0.0),
                    (bl + expand).max(0.0),
                ) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(
                        oc.r,
                        oc.g,
                        oc.b,
                        ((oc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                    );
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: ow,
                        ..Default::default()
                    };
                    self.pixmap
                        .stroke_path(&path, &paint, &stroke, transform, mask);
                }
            }
        }

        // Fallback focus ring for focused input/textarea/select unless ring or outline is explicit
        // (including `outline_width == Some(0.0)` from `focus:outline-none`).
        let has_explicit_focus = style.ring_width.is_some() || style.outline_width.is_some();
        if is_focused && is_focus_ring_control && !has_explicit_focus {
            let ring_w = 2.0;
            let expand = ring_w * 0.5;
            if let Some(path) = rounded_rect_path_radii(
                x - expand,
                y - expand,
                w + ring_w,
                h + ring_w,
                tl + expand,
                tr + expand,
                br + expand,
                bl + expand,
            ) {
                let mut paint = Paint::default();
                paint.set_color_rgba8(59, 130, 246, (220.0 * opacity).clamp(0.0, 255.0) as u8);
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: ring_w,
                    ..Default::default()
                };
                self.pixmap
                    .stroke_path(&path, &paint, &stroke, transform, mask);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_gpu_viewport_cutout(
        &mut self,
        node_id: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        style: &NativeStyle,
        opacity: f32,
        clip_logical: [f32; 4],
        parent_mask: Option<&Mask>,
        out: &mut Vec<GpuViewportLayer>,
    ) {
        let bw = style.border_width.unwrap_or(0.0).max(0.0);
        let sx = x + bw;
        let sy = y + bw;
        let sw = (w - bw * 2.0).max(0.0);
        let sh = (h - bw * 2.0).max(0.0);
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }

        let clipped = intersect_rect(clip_logical, [sx, sy, sw, sh]);
        if clipped[2] <= 0.0 || clipped[3] <= 0.0 {
            return;
        }

        let s = self.scale_factor;
        let clip_x0 = (clipped[0] * s).floor().clamp(0.0, self.width as f32) as u32;
        let clip_y0 = (clipped[1] * s).floor().clamp(0.0, self.height as f32) as u32;
        let clip_x1 = ((clipped[0] + clipped[2]) * s)
            .ceil()
            .clamp(0.0, self.width as f32) as u32;
        let clip_y1 = ((clipped[1] + clipped[3]) * s)
            .ceil()
            .clamp(0.0, self.height as f32) as u32;
        let clip_w = clip_x1.saturating_sub(clip_x0);
        let clip_h = clip_y1.saturating_sub(clip_y0);
        if clip_w == 0 || clip_h == 0 {
            return;
        }

        // Punch an anti-aliased cutout in the 2D UI pixmap so the hardware-accelerated
        // GPU viewport composites underneath with exact rounded corners and Z-order.
        let radius = (style.border_radius.unwrap_or(0.0) - bw).max(0.0);
        if let Some(path) = rounded_rect_path(sx, sy, sw, sh, radius) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0, 0, 0, (opacity * 255.0).clamp(0.0, 255.0) as u8);
            paint.anti_alias = true;
            paint.blend_mode = BlendMode::DestinationOut;
            self.pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_scale(s, s),
                parent_mask,
            );
        }

        let dst_w = (sw * s).round().max(1.0);
        let dst_h = (sh * s).round().max(1.0);
        let gpu_w = (dst_w as u32).clamp(1, 4096);
        let gpu_h = (dst_h as u32).clamp(1, 4096);

        out.push(GpuViewportLayer {
            node_id,
            dst_rect_px: [(sx * s).round(), (sy * s).round(), dst_w, dst_h],
            clip_rect_px: [clip_x0, clip_y0, clip_w, clip_h],
            gpu_w,
            gpu_h,
            origin_logical: (sx, sy),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_gpu_surface(
        &mut self,
        node_id: usize,
        surface: &GpuSurface,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        style: &NativeStyle,
        opacity: f32,
        clip_logical: [f32; 4],
        parent_mask: Option<&Mask>,
        state: &InteractionState,
    ) {
        let bw = style.border_width.unwrap_or(0.0).max(0.0);
        let sx = x + bw;
        let sy = y + bw;
        let sw = (w - bw * 2.0).max(0.0);
        let sh = (h - bw * 2.0).max(0.0);
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }

        let s = self.scale_factor;
        let gpu_w = (sw * s).round().clamp(1.0, 1920.0) as u32;
        let gpu_h = (sh * s).round().clamp(1.0, 1080.0) as u32;

        let orbit: OrbitState = state.orbit_for(node_id);
        let local_mouse = ((state.mouse_pos.0 - sx) * s, (state.mouse_pos.1 - sy) * s);
        let rgba = {
            let mut engine = GpuEngine::global()
                .lock()
                .expect("gpu engine mutex poisoned");
            match surface {
                GpuSurface::Scene3D(scene) => engine.render_scene_3d(
                    scene,
                    gpu_w,
                    gpu_h,
                    state.elapsed_time,
                    local_mouse,
                    orbit,
                ),
                GpuSurface::Wgsl(program) => engine.render_wgsl_program(
                    program,
                    gpu_w,
                    gpu_h,
                    state.elapsed_time,
                    local_mouse,
                ),
            }
        };

        let radius = (style.border_radius.unwrap_or(0.0) - bw).max(0.0);
        let local_mask = if radius > 0.5 {
            let mut m = Mask::new(self.width, self.height);
            if let Some(ref mut m) = m
                && let Some(path) = rounded_rect_path(sx, sy, sw, sh, radius)
            {
                m.fill_path(&path, FillRule::Winding, true, Transform::from_scale(s, s));
            }
            m
        } else {
            None
        };

        let clipped = intersect_rect(clip_logical, [sx, sy, sw, sh]);
        if clipped[2] <= 0.0 || clipped[3] <= 0.0 {
            return;
        }

        let dst_x0 = (sx * s).round() as i32;
        let dst_y0 = (sy * s).round() as i32;
        let dst_w = (sw * s).round().max(1.0) as usize;
        let dst_h = (sh * s).round().max(1.0) as usize;

        let clip_x0 = (clipped[0] * s).floor().max(0.0) as i32;
        let clip_y0 = (clipped[1] * s).floor().max(0.0) as i32;
        let clip_x1 = ((clipped[0] + clipped[2]) * s)
            .ceil()
            .min(self.width as f32) as i32;
        let clip_y1 = ((clipped[1] + clipped[3]) * s)
            .ceil()
            .min(self.height as f32) as i32;

        let buf_w = self.width as usize;
        let src_w = gpu_w as usize;
        let src_h = gpu_h as usize;
        let dst_pixels = self.pixmap.data_mut();
        let p_mask = parent_mask.map(Mask::data);
        let l_mask = local_mask.as_ref().map(Mask::data);

        for dy in 0..dst_h {
            let py = dst_y0 + dy as i32;
            if py < clip_y0 || py >= clip_y1 {
                continue;
            }
            let sy_idx = if dst_h == src_h {
                dy
            } else {
                (dy * src_h / dst_h).min(src_h - 1)
            };
            let py_u = py as usize;
            for dx in 0..dst_w {
                let px = dst_x0 + dx as i32;
                if px < clip_x0 || px >= clip_x1 {
                    continue;
                }
                let px_u = px as usize;
                let mask_idx = py_u * buf_w + px_u;
                let mut cov = opacity;
                if let Some(m) = p_mask {
                    cov *= m[mask_idx] as f32 / 255.0;
                }
                if let Some(m) = l_mask {
                    cov *= m[mask_idx] as f32 / 255.0;
                }
                if cov <= 0.001 {
                    continue;
                }

                let sx_idx = if dst_w == src_w {
                    dx
                } else {
                    (dx * src_w / dst_w).min(src_w - 1)
                };
                let s_off = (sy_idx * src_w + sx_idx) * 4;
                let src_a = (rgba[s_off + 3] as f32 / 255.0) * cov;
                if src_a <= 0.001 {
                    continue;
                }
                let inv_a = 1.0 - src_a;
                let d_off = mask_idx * 4;
                // Premultiplied over-compositing onto tiny-skia Pixmap.
                dst_pixels[d_off] = (rgba[s_off] as f32 * src_a + dst_pixels[d_off] as f32 * inv_a)
                    .clamp(0.0, 255.0) as u8;
                dst_pixels[d_off + 1] = (rgba[s_off + 1] as f32 * src_a
                    + dst_pixels[d_off + 1] as f32 * inv_a)
                    .clamp(0.0, 255.0) as u8;
                dst_pixels[d_off + 2] = (rgba[s_off + 2] as f32 * src_a
                    + dst_pixels[d_off + 2] as f32 * inv_a)
                    .clamp(0.0, 255.0) as u8;
                dst_pixels[d_off + 3] =
                    (255.0 * src_a + dst_pixels[d_off + 3] as f32 * inv_a).clamp(0.0, 255.0) as u8;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_text_lines(
        &mut self,
        node: &ComputedNode,
        raw_text: &str,
        inherited: &RenderInherited,
        x: f32,
        y: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        let base = &inherited.base;
        let color = apply_opacity(base.color, opacity);
        let font_size = base.font_size;
        let weight = base.font_weight;
        let letter_spacing = base.letter_spacing;
        let family = inherited.font_family.as_ref();
        let italic = inherited.font_italic;
        let line_height = if base.font_size == node.inherited.font_size
            && base.line_height == node.inherited.line_height
        {
            node.line_height
        } else {
            FontEngine::resolve_line_height(font_size, base.line_height)
        };
        let baseline_off =
            self.fonts
                .baseline_offset_family(font_size, weight, line_height, family);

        let avail_w = {
            let clip_right = clip_logical[0] + clip_logical[2];
            if clip_right < x + node.width {
                (clip_right - x).max(0.0)
            } else {
                node.width.max(0.0)
            }
        };

        let needs_recompute = inherited.text_transform != TextTransform::None
            || inherited.white_space == WhiteSpace::Nowrap
            || inherited.text_overflow_ellipsis
            || inherited.line_clamp.is_some()
            || matches!(family, Some(FontFamily::Mono | FontFamily::Serif));

        let owned_lines: Vec<String>;
        let lines: &[String] = if !needs_recompute {
            &node.text_lines
        } else {
            let transformed = FontEngine::apply_text_transform(raw_text, inherited.text_transform);
            if inherited.white_space == WhiteSpace::Nowrap || inherited.text_overflow_ellipsis {
                let single = transformed.split('\n').collect::<Vec<_>>().join(" ");
                let display = if inherited.text_overflow_ellipsis {
                    self.fonts.truncate_with_ellipsis_family(
                        &single,
                        avail_w,
                        font_size,
                        weight,
                        letter_spacing,
                        family,
                    )
                } else {
                    single
                };
                owned_lines = vec![display];
                &owned_lines
            } else {
                let wrap_w = if node.width > 0.0 {
                    Some(node.width)
                } else {
                    None
                };
                let mut wrapped = self.fonts.wrap_text_with_family(
                    &transformed,
                    font_size,
                    weight,
                    letter_spacing,
                    wrap_w,
                    family,
                );
                if let Some(clamp) = inherited.line_clamp
                    && clamp > 0
                    && wrapped.len() > clamp as usize
                {
                    let keep = clamp as usize;
                    wrapped.truncate(keep);
                    if let Some(last) = wrapped.last_mut() {
                        *last = self.fonts.truncate_forced_ellipsis_family(
                            last,
                            avail_w,
                            font_size,
                            weight,
                            letter_spacing,
                            family,
                        );
                    }
                }
                owned_lines = wrapped;
                &owned_lines
            }
        };

        for (i, line) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let line_w = self.fonts.measure_text_with_family(
                line,
                font_size,
                weight,
                letter_spacing,
                family,
            );
            let line_x = match base.text_align {
                TextAlign::Left => x,
                TextAlign::Center => x + ((node.width - line_w) * 0.5).max(0.0),
                TextAlign::Right => x + (node.width - line_w).max(0.0),
            };
            let baseline_y = y + i as f32 * line_height + baseline_off;

            self.draw_text_run(
                line,
                line_x,
                baseline_y,
                font_size,
                weight,
                letter_spacing,
                family,
                italic,
                color,
                clip_logical,
                mask,
            );

            let deco_thickness = (font_size / 14.0).max(1.0);
            if inherited.text_decoration_overline {
                self.draw_solid_rect(
                    line_x,
                    baseline_y - font_size * 0.88,
                    line_w,
                    deco_thickness,
                    color,
                    clip_logical,
                    mask,
                );
            }
            if base.underline {
                self.draw_solid_rect(
                    line_x,
                    baseline_y + (font_size * 0.14).max(1.5),
                    line_w,
                    deco_thickness,
                    color,
                    clip_logical,
                    mask,
                );
            }
            if base.line_through {
                self.draw_solid_rect(
                    line_x,
                    baseline_y - font_size * 0.30,
                    line_w,
                    deco_thickness,
                    color,
                    clip_logical,
                    mask,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_input_contents(
        &mut self,
        node: &ComputedNode,
        inherited: &RenderInherited,
        node_x: f32,
        node_y: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
        is_focused: bool,
        state: &InteractionState,
    ) {
        let scroll_dx = node.x - node_x;
        let scroll_dy = node.y - node_y;
        let content_x = node.content_x - scroll_dx;
        let content_y = node.content_y - scroll_dy;
        let content_clip = intersect_rect(
            clip_logical,
            [
                content_x,
                content_y,
                node.content_width.max(0.0),
                node.content_height.max(0.0),
            ],
        );
        if content_clip[2] <= 0.0 || content_clip[3] <= 0.0 {
            return;
        }

        let base = &inherited.base;
        let font_size = base.font_size;
        let weight = base.font_weight;
        let letter_spacing = base.letter_spacing;
        let family = inherited.font_family.as_ref();
        let italic = inherited.font_italic;
        let line_height = if base.font_size == node.inherited.font_size
            && base.line_height == node.inherited.line_height
        {
            node.line_height
        } else {
            FontEngine::resolve_line_height(font_size, base.line_height)
        };
        let is_textarea = node.tag() == Some("textarea");
        let is_password = node
            .input_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("password"));

        let value = node
            .input_value
            .as_deref()
            .or_else(|| {
                self.uncontrolled_values
                    .get(&node.focus_key)
                    .map(String::as_str)
            })
            .unwrap_or("");
        let (display, color, is_placeholder) = if !value.is_empty() {
            let masked = if is_password {
                let mask_ch = if self.fonts.has_system_font() {
                    '•'
                } else {
                    '*'
                };
                mask_ch.to_string().repeat(value.chars().count())
            } else {
                value.to_string()
            };
            (masked, apply_opacity(base.color, opacity), false)
        } else if let Some(ph) = node.placeholder.as_deref() {
            (
                ph.to_string(),
                apply_opacity(Color::rgba(148, 163, 184, 220), opacity),
                true,
            )
        } else {
            (String::new(), apply_opacity(base.color, opacity), false)
        };

        let baseline_off =
            self.fonts
                .baseline_offset_family(font_size, weight, line_height, family);
        let caret_h = (font_size * 1.15).max(12.0);
        let caret_color = apply_opacity(base.color, opacity);
        let sel_color = Color::rgba(59, 130, 246, (110.0 * opacity).clamp(0.0, 255.0) as u8);
        let value_char_len = value.chars().count();
        let caret_idx = if is_focused {
            state
                .caret_pos
                .unwrap_or(value_char_len)
                .min(value_char_len)
        } else {
            0
        };

        let sel_range = if is_focused && !is_placeholder {
            active_selection_range(state, value_char_len)
        } else {
            None
        };

        if is_textarea {
            let lines = self.fonts.wrap_preserved_lines(
                &display,
                font_size,
                weight,
                letter_spacing,
                node.content_width.max(1.0),
            );
            let (caret_line_idx, caret_col) = if is_focused && !is_placeholder {
                locate_caret_in_lines(&lines, caret_idx)
            } else {
                (0usize, 0usize)
            };

            let total_h = lines.len() as f32 * line_height;
            let max_scroll_y = (total_h - node.content_height).max(0.0);
            let mut scroll_y_in = state
                .input_scroll_y
                .get(&node.focus_key)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, max_scroll_y);
            if is_focused && !is_placeholder {
                let caret_line_top = caret_line_idx as f32 * line_height;
                let caret_line_bottom = caret_line_top + line_height;
                if caret_line_top < scroll_y_in {
                    scroll_y_in = caret_line_top;
                } else if caret_line_bottom > scroll_y_in + node.content_height {
                    scroll_y_in = caret_line_bottom - node.content_height;
                }
                scroll_y_in = scroll_y_in.clamp(0.0, max_scroll_y);
            }

            for (i, (line_start, line_str)) in lines.iter().enumerate() {
                let baseline_y = content_y - scroll_y_in + i as f32 * line_height + baseline_off;
                if line_str.is_empty() {
                    continue;
                }
                if let Some((sel_start, sel_end)) = sel_range {
                    let line_len = line_str.chars().count();
                    let line_end = line_start + line_len;
                    let ov_start = sel_start.max(*line_start);
                    let ov_end = sel_end.min(line_end);
                    if ov_end > ov_start {
                        let start_b = char_to_byte_idx(line_str, ov_start - line_start);
                        let end_b = char_to_byte_idx(line_str, ov_end - line_start);
                        let sx0 = self.fonts.measure_text_with_family(
                            &line_str[..start_b],
                            font_size,
                            weight,
                            letter_spacing,
                            family,
                        );
                        let sx1 = self.fonts.measure_text_with_family(
                            &line_str[..end_b],
                            font_size,
                            weight,
                            letter_spacing,
                            family,
                        );
                        self.draw_solid_rect(
                            content_x + sx0,
                            baseline_y - font_size * 0.9,
                            (sx1 - sx0).max(1.0),
                            caret_h,
                            sel_color,
                            content_clip,
                            mask,
                        );
                    }
                }
                self.draw_text_run(
                    line_str,
                    content_x,
                    baseline_y,
                    font_size,
                    weight,
                    letter_spacing,
                    family,
                    italic,
                    color,
                    content_clip,
                    mask,
                );
            }

            if is_focused {
                let prefix_w = if !is_placeholder && !display.is_empty() {
                    let line_str = lines
                        .get(caret_line_idx)
                        .map(|(_, s)| s.as_str())
                        .unwrap_or("");
                    let byte_end = char_to_byte_idx(line_str, caret_col);
                    self.fonts.measure_text_with_family(
                        &line_str[..byte_end],
                        font_size,
                        weight,
                        letter_spacing,
                        family,
                    )
                } else {
                    0.0
                };
                let caret_x = (content_x + prefix_w)
                    .min(content_x + node.content_width - 1.5)
                    .max(content_x);
                let caret_y =
                    content_y - scroll_y_in + caret_line_idx as f32 * line_height + baseline_off
                        - font_size * 0.9;
                self.draw_solid_rect(
                    caret_x,
                    caret_y,
                    1.5,
                    caret_h,
                    caret_color,
                    content_clip,
                    mask,
                );
            }
            return;
        }

        let vertical_pad = ((node.content_height - line_height) * 0.5).max(0.0);
        let baseline_y = content_y + vertical_pad + baseline_off;
        let text_w = if !is_placeholder && !display.is_empty() {
            self.fonts
                .measure_text_with_family(&display, font_size, weight, letter_spacing, family)
        } else {
            0.0
        };
        let caret_offset_x = if is_focused && !is_placeholder && !display.is_empty() {
            let byte_end = char_to_byte_idx(&display, caret_idx);
            self.fonts.measure_text_with_family(
                &display[..byte_end],
                font_size,
                weight,
                letter_spacing,
                family,
            )
        } else {
            0.0
        };

        let avail_w = (node.content_width - 2.0).max(0.0);
        let max_scroll_x = (text_w - avail_w).max(0.0);
        let mut scroll_x_in = state
            .input_scroll_x
            .get(&node.focus_key)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, max_scroll_x);
        if is_focused && !is_placeholder {
            if caret_offset_x < scroll_x_in {
                scroll_x_in = caret_offset_x;
            } else if caret_offset_x > scroll_x_in + avail_w {
                scroll_x_in = caret_offset_x - avail_w;
            }
            scroll_x_in = scroll_x_in.clamp(0.0, max_scroll_x);
        }
        let draw_x = content_x - scroll_x_in;

        if let Some((sel_start, sel_end)) = sel_range {
            let start_b = char_to_byte_idx(&display, sel_start);
            let end_b = char_to_byte_idx(&display, sel_end);
            let sx0 = self.fonts.measure_text_with_family(
                &display[..start_b],
                font_size,
                weight,
                letter_spacing,
                family,
            );
            let sx1 = self.fonts.measure_text_with_family(
                &display[..end_b],
                font_size,
                weight,
                letter_spacing,
                family,
            );
            self.draw_solid_rect(
                draw_x + sx0,
                baseline_y - font_size * 0.9,
                (sx1 - sx0).max(1.0),
                caret_h,
                sel_color,
                content_clip,
                mask,
            );
        }

        if !display.is_empty() {
            self.draw_text_run(
                &display,
                draw_x,
                baseline_y,
                font_size,
                weight,
                letter_spacing,
                family,
                italic,
                color,
                content_clip,
                mask,
            );
        }

        if is_focused {
            let caret_x = (draw_x + caret_offset_x)
                .min(content_x + node.content_width - 1.5)
                .max(content_x);
            let caret_y = baseline_y - font_size * 0.9;
            self.draw_solid_rect(
                caret_x,
                caret_y,
                1.5,
                caret_h,
                caret_color,
                content_clip,
                mask,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_scrollbars(
        &mut self,
        node: &ComputedNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        scrolls_x: bool,
        scrolls_y: bool,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);
        let mut paint = Paint::default();
        paint.set_color_rgba8(148, 163, 184, (130.0 * opacity).clamp(0.0, 255.0) as u8);
        paint.anti_alias = true;

        if scrolls_y && node.content_scroll_height > h + 0.5 {
            let track_h = (h - 4.0).max(0.0);
            if track_h > 4.0 {
                let thumb_h = (track_h * (h / node.content_scroll_height))
                    .clamp(16.0_f32.min(track_h), track_h);
                let max_scroll = (node.content_scroll_height - h).max(1.0);
                let ratio = (node.scroll_offset_y / max_scroll).clamp(0.0, 1.0);
                let thumb_y = y + 2.0 + (track_h - thumb_h) * ratio;
                let thumb_x = x + w - 6.0;
                if let Some(path) = rounded_rect_path(thumb_x, thumb_y, 4.0, thumb_h, 2.0) {
                    self.pixmap
                        .fill_path(&path, &paint, FillRule::Winding, transform, mask);
                }
            }
        }

        if scrolls_x && node.content_scroll_width > w + 0.5 {
            let track_w = (w - 4.0).max(0.0);
            if track_w > 4.0 {
                let thumb_w = (track_w * (w / node.content_scroll_width))
                    .clamp(16.0_f32.min(track_w), track_w);
                let max_scroll = (node.content_scroll_width - w).max(1.0);
                let ratio = (node.scroll_offset_x / max_scroll).clamp(0.0, 1.0);
                let thumb_x = x + 2.0 + (track_w - thumb_w) * ratio;
                let thumb_y = y + h - 6.0;
                if let Some(path) = rounded_rect_path(thumb_x, thumb_y, thumb_w, 4.0, 2.0) {
                    self.pixmap
                        .fill_path(&path, &paint, FillRule::Winding, transform, mask);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_checkbox(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        checked: bool,
        style: &NativeStyle,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let size = w.min(h).max(10.0);
        let bx = x + (w - size) * 0.5;
        let by = y + (h - size) * 0.5;
        let radius = style.border_radius.unwrap_or(4.0).min(size * 0.5);
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);

        if let Some(path) = rounded_rect_path(bx, by, size, size, radius) {
            let mut fill_paint = Paint::default();
            let fill = if checked {
                style
                    .background_color
                    .filter(|c| c.a > 0)
                    .unwrap_or(Color::rgb(37, 99, 235))
            } else {
                Color::rgb(30, 41, 59)
            };
            fill_paint.set_color_rgba8(
                fill.r,
                fill.g,
                fill.b,
                ((fill.a as f32) * opacity).clamp(0.0, 255.0) as u8,
            );
            fill_paint.anti_alias = true;
            self.pixmap
                .fill_path(&path, &fill_paint, FillRule::Winding, transform, mask);

            if !checked {
                let mut border_paint = Paint::default();
                let bc = style.border_color.unwrap_or(Color::rgb(100, 116, 139));
                border_paint.set_color_rgba8(
                    bc.r,
                    bc.g,
                    bc.b,
                    ((bc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                );
                border_paint.anti_alias = true;
                let stroke = Stroke {
                    width: 1.5,
                    ..Default::default()
                };
                self.pixmap
                    .stroke_path(&path, &border_paint, &stroke, transform, mask);
            }
        }

        if checked {
            let mut pb = PathBuilder::new();
            pb.move_to(bx + size * 0.24, by + size * 0.52);
            pb.line_to(bx + size * 0.43, by + size * 0.72);
            pb.line_to(bx + size * 0.78, by + size * 0.30);
            if let Some(check_path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color_rgba8(255, 255, 255, (255.0 * opacity).clamp(0.0, 255.0) as u8);
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: (size * 0.13).max(1.8),
                    line_cap: tiny_skia::LineCap::Round,
                    line_join: tiny_skia::LineJoin::Round,
                    ..Default::default()
                };
                self.pixmap
                    .stroke_path(&check_path, &paint, &stroke, transform, mask);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_radio(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        checked: bool,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let size = w.min(h).max(10.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let outer_r = (size * 0.5 - 1.0).max(2.0);
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);

        if let Some(path) = circle_path(cx, cy, outer_r) {
            let mut fill_paint = Paint::default();
            fill_paint.set_color_rgba8(30, 41, 59, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            fill_paint.anti_alias = true;
            self.pixmap
                .fill_path(&path, &fill_paint, FillRule::Winding, transform, mask);

            let mut stroke_paint = Paint::default();
            let bc = if checked {
                Color::rgb(37, 99, 235)
            } else {
                Color::rgb(100, 116, 139)
            };
            stroke_paint.set_color_rgba8(
                bc.r,
                bc.g,
                bc.b,
                ((bc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
            );
            stroke_paint.anti_alias = true;
            let stroke = Stroke {
                width: if checked { 2.0 } else { 1.5 },
                ..Default::default()
            };
            self.pixmap
                .stroke_path(&path, &stroke_paint, &stroke, transform, mask);
        }

        if checked && let Some(dot) = circle_path(cx, cy, (size * 0.24).max(2.0)) {
            let mut dot_paint = Paint::default();
            dot_paint.set_color_rgba8(59, 130, 246, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            dot_paint.anti_alias = true;
            self.pixmap
                .fill_path(&dot, &dot_paint, FillRule::Winding, transform, mask);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_range(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        node: &ComputedNode,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let (min, max, mut val, _) = parse_range_params(node);
        if node.input_value.is_none()
            && let Some(ov) = self.uncontrolled_values.get(&node.focus_key)
            && let Ok(parsed) = ov.trim().parse::<f32>()
        {
            val = parsed;
        }
        let ratio = if max > min {
            ((val - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);
        let track_h = 6.0;
        let track_y = y + (h - track_h) * 0.5;
        let thumb_r = 8.0_f32.min(h * 0.48);
        let travel = (w - thumb_r * 2.0).max(0.0);
        let thumb_cx = x + thumb_r + travel * ratio;
        let thumb_cy = y + h * 0.5;

        if let Some(track) = rounded_rect_path(x, track_y, w, track_h, track_h * 0.5) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(51, 65, 85, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            paint.anti_alias = true;
            self.pixmap
                .fill_path(&track, &paint, FillRule::Winding, transform, mask);
        }

        let fill_w = (thumb_cx - x).clamp(0.0, w);
        if fill_w > 0.5
            && let Some(progress) = rounded_rect_path(x, track_y, fill_w, track_h, track_h * 0.5)
        {
            let mut paint = Paint::default();
            paint.set_color_rgba8(59, 130, 246, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            paint.anti_alias = true;
            self.pixmap
                .fill_path(&progress, &paint, FillRule::Winding, transform, mask);
        }

        if let Some(thumb) = circle_path(thumb_cx, thumb_cy, thumb_r) {
            let mut fill_paint = Paint::default();
            fill_paint.set_color_rgba8(248, 250, 252, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            fill_paint.anti_alias = true;
            self.pixmap
                .fill_path(&thumb, &fill_paint, FillRule::Winding, transform, mask);

            let mut stroke_paint = Paint::default();
            stroke_paint.set_color_rgba8(37, 99, 235, (255.0 * opacity).clamp(0.0, 255.0) as u8);
            stroke_paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.0,
                ..Default::default()
            };
            self.pixmap
                .stroke_path(&thumb, &stroke_paint, &stroke, transform, mask);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_select(
        &mut self,
        tree: &LayoutTree,
        node: &ComputedNode,
        inherited: &RenderInherited,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        let options = collect_select_options(tree, node.id);
        let current_value = node.input_value.as_deref().or_else(|| {
            self.uncontrolled_values
                .get(&node.focus_key)
                .map(String::as_str)
        });
        let selected_label = current_value
            .and_then(|val| options.iter().find(|(v, _)| v == val))
            .or_else(|| options.first())
            .map(|(_, label)| label.as_str())
            .unwrap_or("");

        let base = &inherited.base;
        let font_size = base.font_size;
        let weight = base.font_weight;
        let letter_spacing = base.letter_spacing;
        let family = inherited.font_family.as_ref();
        let line_height = FontEngine::resolve_line_height(font_size, base.line_height);
        let baseline_off =
            self.fonts
                .baseline_offset_family(font_size, weight, line_height, family);
        let color = apply_opacity(base.color, opacity);

        if !selected_label.is_empty() {
            let max_label_w = (w - 34.0).max(0.0);
            let display = self.fonts.truncate_with_ellipsis_family(
                selected_label,
                max_label_w,
                font_size,
                weight,
                letter_spacing,
                family,
            );
            let baseline_y = y + ((h - line_height) * 0.5).max(0.0) + baseline_off;
            let text_clip = intersect_rect(clip_logical, [x + 8.0, y, (w - 28.0).max(0.0), h]);
            self.draw_text_run(
                &display,
                x + 10.0,
                baseline_y,
                font_size,
                weight,
                letter_spacing,
                family,
                inherited.font_italic,
                color,
                text_clip,
                mask,
            );
        }

        // Downward chevron on the right edge
        let cx = x + w - 14.0;
        let cy = y + h * 0.5;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 4.0, cy - 2.0);
        pb.line_to(cx, cy + 2.5);
        pb.line_to(cx + 4.0, cy - 2.0);
        if let Some(chevron) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(
                color.r,
                color.g,
                color.b,
                ((color.a as f32) * 0.85).clamp(0.0, 255.0) as u8,
            );
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.6,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            self.pixmap.stroke_path(
                &chevron,
                &paint,
                &stroke,
                Transform::from_scale(self.scale_factor, self.scale_factor),
                mask,
            );
        }
    }

    fn paint_open_select_overlay(
        &mut self,
        tree: &LayoutTree,
        overlay: &OpenSelectOverlay,
        _state: &InteractionState,
        viewport_logical: [f32; 4],
    ) {
        let Some(node) = tree.nodes.get(overlay.node_id) else {
            return;
        };
        let options = collect_select_options(tree, overlay.node_id);
        if options.is_empty() {
            return;
        }
        let drop_x = overlay.x;
        let drop_y = overlay.y + overlay.h + 2.0;
        let drop_w = overlay.w.max(120.0);
        let drop_h = options.len() as f32 * SELECT_OPTION_ROW_HEIGHT;
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);

        if let Some(bg_path) = rounded_rect_path(drop_x, drop_y, drop_w, drop_h, 6.0) {
            let mut bg = Paint::default();
            bg.set_color_rgba8(
                30,
                41,
                59,
                (250.0 * overlay.opacity).clamp(0.0, 255.0) as u8,
            );
            bg.anti_alias = true;
            self.pixmap
                .fill_path(&bg_path, &bg, FillRule::Winding, transform, None);

            let mut border = Paint::default();
            border.set_color_rgba8(
                71,
                85,
                105,
                (255.0 * overlay.opacity).clamp(0.0, 255.0) as u8,
            );
            border.anti_alias = true;
            let stroke = Stroke {
                width: 1.0,
                ..Default::default()
            };
            self.pixmap
                .stroke_path(&bg_path, &border, &stroke, transform, None);
        }

        let base = &overlay.inherited.base;
        let font_size = base.font_size;
        let weight = base.font_weight;
        let letter_spacing = base.letter_spacing;
        let family = overlay.inherited.font_family.as_ref();
        let line_height = FontEngine::resolve_line_height(font_size, base.line_height);
        let baseline_off =
            self.fonts
                .baseline_offset_family(font_size, weight, line_height, family);
        let text_color = apply_opacity(Color::rgb(241, 245, 249), overlay.opacity);

        let current_value = node
            .input_value
            .clone()
            .or_else(|| self.uncontrolled_values.get(&node.focus_key).cloned());
        for (i, (val, label)) in options.iter().enumerate() {
            let row_y = drop_y + i as f32 * SELECT_OPTION_ROW_HEIGHT;
            let is_selected = current_value.as_deref() == Some(val.as_str());
            if is_selected {
                self.draw_solid_rect(
                    drop_x + 2.0,
                    row_y + 2.0,
                    drop_w - 4.0,
                    SELECT_OPTION_ROW_HEIGHT - 4.0,
                    apply_opacity(Color::rgb(51, 65, 85), overlay.opacity),
                    viewport_logical,
                    None,
                );
            }
            let display = self.fonts.truncate_with_ellipsis_family(
                label,
                (drop_w - 20.0).max(0.0),
                font_size,
                weight,
                letter_spacing,
                family,
            );
            let baseline_y =
                row_y + ((SELECT_OPTION_ROW_HEIGHT - line_height) * 0.5).max(0.0) + baseline_off;
            let row_clip = intersect_rect(
                viewport_logical,
                [drop_x, row_y, drop_w, SELECT_OPTION_ROW_HEIGHT],
            );
            self.draw_text_run(
                &display,
                drop_x + 10.0,
                baseline_y,
                font_size,
                weight,
                letter_spacing,
                family,
                overlay.inherited.font_italic,
                text_color,
                row_clip,
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_hr(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        style: &NativeStyle,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let color = apply_opacity(
            style.border_color.unwrap_or(Color::rgb(51, 65, 85)),
            opacity,
        );
        let thickness = h.clamp(1.0, 2.0);
        let line_y = y + (h - thickness) * 0.5;
        self.draw_solid_rect(x, line_y, w, thickness, color, [x, y, w, h], mask);
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_outer_shadow(
        &mut self,
        shadow: BoxShadow,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tl: f32,
        tr: f32,
        br: f32,
        bl: f32,
        opacity: f32,
        transform: Transform,
        mask: Option<&Mask>,
    ) {
        let blur = shadow.blur.max(0.0);
        let layers = if blur > 0.0 { 4u32 } else { 1u32 };
        let alpha_scale = if layers == 1 {
            1.0
        } else {
            1.0 / (layers as f32 * 0.85)
        };
        for i in (1..=layers).rev() {
            let frac = i as f32 / layers as f32;
            let expand = shadow.spread + blur * frac * 0.5;
            let sx = x + shadow.offset_x - expand;
            let sy = y + shadow.offset_y - expand;
            let sw = w + expand * 2.0;
            let sh = h + expand * 2.0;
            if sw <= 0.0 || sh <= 0.0 {
                continue;
            }
            let layer_alpha = opacity * (shadow.color.a as f32 / 255.0) * alpha_scale;
            if let Some(path) = rounded_rect_path_radii(
                sx,
                sy,
                sw,
                sh,
                (tl + expand * 0.5).max(0.0),
                (tr + expand * 0.5).max(0.0),
                (br + expand * 0.5).max(0.0),
                (bl + expand * 0.5).max(0.0),
            ) {
                let mut paint = Paint::default();
                paint.set_color_rgba8(
                    shadow.color.r,
                    shadow.color.g,
                    shadow.color.b,
                    (layer_alpha.clamp(0.0, 1.0) * 255.0) as u8,
                );
                paint.anti_alias = true;
                self.pixmap
                    .fill_path(&path, &paint, FillRule::Winding, transform, mask);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_inset_shadow(
        &mut self,
        shadow: BoxShadow,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tl: f32,
        tr: f32,
        br: f32,
        bl: f32,
        opacity: f32,
        transform: Transform,
        clip_mask: &Mask,
    ) {
        let blur = shadow.blur.max(0.0);
        let layers = if blur > 0.0 { 4u32 } else { 1u32 };
        let alpha_scale = if layers == 1 {
            1.0
        } else {
            1.0 / (layers as f32 * 0.85)
        };
        let pad = shadow.spread.abs() + blur + shadow.offset_x.abs() + shadow.offset_y.abs() + 2.0;

        for i in (1..=layers).rev() {
            let frac = i as f32 / layers as f32;
            let inset_dist = shadow.spread + blur * frac * 0.5;
            let ix = x + shadow.offset_x + inset_dist;
            let iy = y + shadow.offset_y + inset_dist;
            let iw = w - inset_dist * 2.0;
            let ih = h - inset_dist * 2.0;
            let mut pb = PathBuilder::new();
            if let Some(outer) = Rect::from_xywh(x - pad, y - pad, w + pad * 2.0, h + pad * 2.0) {
                pb.push_rect(outer);
            } else {
                continue;
            }
            if iw > 0.0 && ih > 0.0 {
                push_rounded_rect_radii(
                    &mut pb,
                    ix,
                    iy,
                    iw,
                    ih,
                    (tl - inset_dist).max(0.0),
                    (tr - inset_dist).max(0.0),
                    (br - inset_dist).max(0.0),
                    (bl - inset_dist).max(0.0),
                );
            }
            if let Some(path) = pb.finish() {
                let layer_alpha = opacity * (shadow.color.a as f32 / 255.0) * alpha_scale;
                let mut paint = Paint::default();
                paint.set_color_rgba8(
                    shadow.color.r,
                    shadow.color.g,
                    shadow.color.b,
                    (layer_alpha.clamp(0.0, 1.0) * 255.0) as u8,
                );
                paint.anti_alias = true;
                self.pixmap
                    .fill_path(&path, &paint, FillRule::EvenOdd, transform, Some(clip_mask));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_dividers(
        &mut self,
        tree: &LayoutTree,
        node: &ComputedNode,
        style: &NativeStyle,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        child_scroll: (f32, f32),
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        let dx_w = style.divide_x_width.unwrap_or(0.0);
        let dy_w = style.divide_y_width.unwrap_or(0.0);
        if dx_w <= 0.0 && dy_w <= 0.0 {
            return;
        }
        let color = apply_opacity(
            style.divide_color.unwrap_or(Color::rgb(51, 65, 85)),
            opacity,
        );
        let visible: Vec<&ComputedNode> = node
            .children
            .iter()
            .filter_map(|&cid| tree.nodes.get(cid))
            .filter(|c| {
                !c.hidden
                    && c.style.visibility != Some(Visibility::Hidden)
                    && c.style.opacity.unwrap_or(1.0) > 0.001
                    && c.width > 0.0
                    && c.height > 0.0
            })
            .collect();
        for pair in visible.windows(2) {
            let (prev, next) = (pair[0], pair[1]);
            if dx_w > 0.0 {
                let prev_right = prev.x - child_scroll.0 + prev.width;
                let next_left = next.x - child_scroll.0;
                let line_x = (prev_right + next_left) * 0.5 - dx_w * 0.5;
                self.draw_solid_rect(line_x, y, dx_w, h, color, clip_logical, mask);
            }
            if dy_w > 0.0 {
                let prev_bottom = prev.y - child_scroll.1 + prev.height;
                let next_top = next.y - child_scroll.1;
                let line_y = (prev_bottom + next_top) * 0.5 - dy_w * 0.5;
                self.draw_solid_rect(x, line_y, w, dy_w, color, clip_logical, mask);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_progress(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        node: &ComputedNode,
        style: &NativeStyle,
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let value = node
            .attrs
            .get("value")
            .map(String::as_str)
            .or(node.input_value.as_deref())
            .and_then(|s| s.trim().parse::<f32>().ok())
            .unwrap_or(0.0);
        let max = node
            .attrs
            .get("max")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|&v| v > 0.0)
            .unwrap_or(1.0);
        let ratio = (value / max).clamp(0.0, 1.0);
        let radius = style.border_radius.unwrap_or(h * 0.5).min(h * 0.5);
        let transform = compose_element_transform(style, x, y, w, h, self.scale_factor);

        if let Some(track) = rounded_rect_path(x, y, w, h, radius) {
            let track_color = style
                .background_color
                .filter(|c| c.a > 0)
                .unwrap_or(Color::rgb(30, 41, 59));
            let mut paint = Paint::default();
            paint.set_color_rgba8(
                track_color.r,
                track_color.g,
                track_color.b,
                ((track_color.a as f32) * opacity).clamp(0.0, 255.0) as u8,
            );
            paint.anti_alias = true;
            self.pixmap
                .fill_path(&track, &paint, FillRule::Winding, transform, mask);

            let fill_w = w * ratio;
            if fill_w > 0.5
                && let Some(fill_path) = rounded_rect_path(x, y, fill_w, h, radius)
            {
                let mut track_mask = Mask::new(self.width, self.height);
                let fill_mask = if let Some(ref mut m) = track_mask {
                    m.fill_path(&track, FillRule::Winding, true, transform);
                    if let Some(parent) = mask {
                        intersect_mask_in_place(m, parent);
                    }
                    Some(&*m)
                } else {
                    mask
                };
                let mut fill_paint = Paint::default();
                fill_paint.set_color_rgba8(59, 130, 246, (255.0 * opacity).clamp(0.0, 255.0) as u8);
                fill_paint.anti_alias = true;
                self.pixmap.fill_path(
                    &fill_path,
                    &fill_paint,
                    FillRule::Winding,
                    transform,
                    fill_mask,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_image(
        &mut self,
        src: &str,
        style: &NativeStyle,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        let Some(img_pm) = crate::image_cache::load_image(src) else {
            return;
        };
        let iw = img_pm.width() as f32;
        let ih = img_pm.height() as f32;
        let fit = style.object_fit.unwrap_or(ObjectFit::Fill);
        let (dx, dy, dw, dh) =
            crate::image_cache::compute_object_fit_rects(iw, ih, x, y, w, h, fit);
        if dw <= 0.0 || dh <= 0.0 {
            return;
        }
        let (tl, tr, br, bl) = style.effective_border_radii();
        let base_transform = compose_element_transform(style, x, y, w, h, self.scale_factor);
        let mut img_mask = Mask::new(self.width, self.height);
        let eff_mask = if let Some(ref mut m) = img_mask
            && let Some(clip_path) = rounded_rect_path_radii(x, y, w, h, tl, tr, br, bl)
        {
            m.fill_path(&clip_path, FillRule::Winding, true, base_transform);
            clip_mask_to_rect_in_place(m, clip_logical, self.scale_factor);
            if let Some(parent) = mask {
                intersect_mask_in_place(m, parent);
            }
            Some(&*m)
        } else {
            mask
        };
        let img_transform = Transform::from_scale(dw / iw, dh / ih)
            .post_translate(dx, dy)
            .post_concat(base_transform);
        let paint = PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        };
        self.pixmap.draw_pixmap(
            0,
            0,
            img_pm.as_ref().as_ref(),
            &paint,
            img_transform,
            eff_mask,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_summary_disclosure(
        &mut self,
        tree: &LayoutTree,
        node: &ComputedNode,
        inherited: &RenderInherited,
        x: f32,
        y: f32,
        h: f32,
        opacity: f32,
        state: &InteractionState,
        mask: Option<&Mask>,
    ) {
        let is_open = node
            .parent
            .and_then(|pid| tree.nodes.get(pid))
            .filter(|p| p.tag() == Some("details"))
            .map(|p| {
                state
                    .details_open
                    .get(&p.focus_key)
                    .copied()
                    .unwrap_or_else(|| crate::layout::is_bool_attr_open(&p.attrs))
            })
            .unwrap_or(false);
        let tri_x = if node.content_x - node.x >= 14.0 {
            node.content_x - 10.0 - (node.x - x)
        } else {
            x + 2.0
        };
        let cy = y + h * 0.5;
        let mut pb = PathBuilder::new();
        if is_open {
            pb.move_to(tri_x, cy - 3.0);
            pb.line_to(tri_x + 7.0, cy - 3.0);
            pb.line_to(tri_x + 3.5, cy + 3.5);
        } else {
            pb.move_to(tri_x + 1.0, cy - 4.0);
            pb.line_to(tri_x + 6.5, cy);
            pb.line_to(tri_x + 1.0, cy + 4.0);
        }
        pb.close();
        if let Some(path) = pb.finish() {
            let color = apply_opacity(inherited.base.color, opacity);
            let mut paint = Paint::default();
            paint.set_color_rgba8(color.r, color.g, color.b, color.a);
            paint.anti_alias = true;
            self.pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_scale(self.scale_factor, self.scale_factor),
                mask,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_solid_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        let clipped = intersect_rect([x, y, w, h], clip_logical);
        if clipped[2] <= 0.0 || clipped[3] <= 0.0 {
            return;
        }
        let s = self.scale_factor;
        let Some(rect) = Rect::from_xywh(
            clipped[0] * s,
            clipped[1] * s,
            (clipped[2] * s).max(1.0),
            (clipped[3] * s).max(1.0),
        ) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        paint.anti_alias = false;
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), mask);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_run(
        &mut self,
        text: &str,
        start_x: f32,
        baseline_y: f32,
        font_size: f32,
        weight: FontWeight,
        letter_spacing: f32,
        family: Option<&FontFamily>,
        italic: bool,
        color: Color,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        if color.a == 0 || text.is_empty() {
            return;
        }
        let s = self.scale_factor;
        let clip_px = [
            (clip_logical[0] * s).floor() as i32,
            (clip_logical[1] * s).floor() as i32,
            ((clip_logical[0] + clip_logical[2]) * s).ceil() as i32,
            ((clip_logical[1] + clip_logical[3]) * s).ceil() as i32,
        ];
        let faux_bold = self.fonts.is_faux_bold_family(weight, family);
        let scaled_size = (font_size * s).max(1.0);
        let mut pen_x = start_x * s;
        let base_y_px = baseline_y * s;
        let ls_px = letter_spacing * s;
        let buf_w = self.width as i32;
        let buf_h = self.height as i32;
        let mask_data = mask.map(Mask::data);
        let pixels = self.pixmap.data_mut();

        let used_system_font = self.fonts.with_rasterized_glyphs_family(
            text,
            scaled_size,
            weight,
            family,
            |_ch, metrics, bitmap| {
                let gx = pen_x.round() as i32 + metrics.xmin;
                let gy = base_y_px.round() as i32 - metrics.ymin - metrics.height as i32;

                blit_coverage_bitmap(
                    pixels,
                    buf_w,
                    buf_h,
                    gx,
                    gy,
                    metrics.width,
                    metrics.height,
                    bitmap,
                    color,
                    clip_px,
                    mask_data,
                    italic,
                    base_y_px,
                );
                if faux_bold {
                    blit_coverage_bitmap(
                        pixels,
                        buf_w,
                        buf_h,
                        gx + 1,
                        gy,
                        metrics.width,
                        metrics.height,
                        bitmap,
                        color,
                        clip_px,
                        mask_data,
                        italic,
                        base_y_px,
                    );
                }

                pen_x += metrics.advance_width + ls_px;
            },
        );

        if !used_system_font {
            let cell = bitmap_cell_scale(scaled_size);
            let px_cell = cell.round().max(1.0) as i32;
            let top_y = (base_y_px - 7.0 * cell).round() as i32;

            for ch in text.chars() {
                let rows = bitmap_glyph_5x7(ch);
                let gx = pen_x.round() as i32;
                for (ry, bits) in rows.iter().enumerate() {
                    for rx in 0..5i32 {
                        if (bits >> (4 - rx)) & 1 == 1 {
                            for dy in 0..px_cell {
                                let py = top_y + ry as i32 * px_cell + dy;
                                if py < 0 || py >= buf_h || py < clip_px[1] || py >= clip_px[3] {
                                    continue;
                                }
                                let shear = if italic {
                                    ((base_y_px - py as f32) * 0.2).round() as i32
                                } else {
                                    0
                                };
                                for dx in 0..px_cell {
                                    let px = gx + rx * px_cell + dx + shear;
                                    if px < 0 || px >= buf_w || px < clip_px[0] || px >= clip_px[2]
                                    {
                                        continue;
                                    }
                                    let cov = match mask_data {
                                        Some(m) => m[(py * buf_w + px) as usize],
                                        None => 255,
                                    };
                                    if cov > 0 {
                                        blend_pixel(pixels, buf_w, px, py, color, cov);
                                    }
                                }
                            }
                        }
                    }
                }
                pen_x += 6.0 * cell + ls_px;
            }
        }
    }
}

impl Renderer for SkiaSoftwareRenderer {
    fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if w != self.width || h != self.height {
            self.width = w;
            self.height = h;
            self.pixmap = Pixmap::new(w, h).expect("failed to resize rendering pixmap");
        }
    }

    fn set_scale_factor(&mut self, scale: f32) {
        self.scale_factor = scale.max(0.5);
    }

    fn render_frame(&mut self, tree: &LayoutTree, state: &InteractionState) {
        let bg = tree.background_color;
        self.pixmap
            .fill(tiny_skia::Color::from_rgba8(bg.r, bg.g, bg.b, bg.a.max(1)));

        let Some(root) = tree.root else {
            return;
        };

        let logical_w = self.width as f32 / self.scale_factor;
        let logical_h = self.height as f32 / self.scale_factor;
        let viewport_logical = [0.0, 0.0, logical_w, logical_h];
        let root_inherited = RenderInherited::default();
        let mut open_select = None;
        self.paint_node(
            tree,
            root,
            state,
            &root_inherited,
            1.0,
            (0.0, state.scroll_y),
            viewport_logical,
            viewport_logical,
            None,
            false,
            None,
            &mut open_select,
        );
        if let Some(overlay) = open_select {
            self.paint_open_select_overlay(tree, &overlay, state, viewport_logical);
        }
    }

    fn pixels(&self) -> &[u8] {
        self.pixmap.data()
    }
}

fn rects_intersect(a: [f32; 4], b: [f32; 4]) -> bool {
    a[2] > 0.0
        && a[3] > 0.0
        && b[2] > 0.0
        && b[3] > 0.0
        && a[0] < b[0] + b[2]
        && a[0] + a[2] > b[0]
        && a[1] < b[1] + b[3]
        && a[1] + a[3] > b[1]
}

fn rect_contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

fn clip_mask_to_rect_in_place(dst_mask: &mut Mask, clip_logical: [f32; 4], scale: f32) {
    let w = dst_mask.width() as usize;
    let h = dst_mask.height() as usize;
    let x0 = (clip_logical[0] * scale).floor().clamp(0.0, w as f32) as usize;
    let y0 = (clip_logical[1] * scale).floor().clamp(0.0, h as f32) as usize;
    let x1 = ((clip_logical[0] + clip_logical[2]) * scale)
        .ceil()
        .clamp(0.0, w as f32) as usize;
    let y1 = ((clip_logical[1] + clip_logical[3]) * scale)
        .ceil()
        .clamp(0.0, h as f32) as usize;
    let data = dst_mask.data_mut();
    for row in 0..h {
        let row_start = row * w;
        if row < y0 || row >= y1 {
            data[row_start..row_start + w].fill(0);
        } else {
            if x0 > 0 {
                data[row_start..row_start + x0].fill(0);
            }
            if x1 < w {
                data[row_start + x1..row_start + w].fill(0);
            }
        }
    }
}

fn intersect_mask_in_place(dst_mask: &mut Mask, parent_mask: &Mask) {
    let dst = dst_mask.data_mut();
    let src = parent_mask.data();
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        *d = ((*d as u16 * s as u16 + 127) / 255) as u8;
    }
}

fn apply_opacity(color: Color, opacity: f32) -> Color {
    Color::rgba(
        color.r,
        color.g,
        color.b,
        (color.a as f32 * opacity).clamp(0.0, 255.0) as u8,
    )
}

#[allow(clippy::too_many_arguments)]
fn blit_coverage_bitmap(
    pixels: &mut [u8],
    buf_w: i32,
    buf_h: i32,
    gx: i32,
    gy: i32,
    gw: usize,
    gh: usize,
    bitmap: &[u8],
    color: Color,
    clip_px: [i32; 4],
    mask_data: Option<&[u8]>,
    italic: bool,
    baseline_y_px: f32,
) {
    let min_x = clip_px[0].max(0);
    let min_y = clip_px[1].max(0);
    let max_x = clip_px[2].min(buf_w);
    let max_y = clip_px[3].min(buf_h);

    for row in 0..gh {
        let py = gy + row as i32;
        if py < min_y || py >= max_y {
            continue;
        }
        let shear = if italic {
            ((baseline_y_px - py as f32) * 0.2).round() as i32
        } else {
            0
        };
        let row_off = row * gw;
        for col in 0..gw {
            let cov = bitmap[row_off + col];
            if cov == 0 {
                continue;
            }
            let px = gx + col as i32 + shear;
            if px < min_x || px >= max_x {
                continue;
            }
            let eff_cov = match mask_data {
                Some(m) => {
                    let mc = m[(py * buf_w + px) as usize];
                    if mc == 0 {
                        continue;
                    }
                    ((cov as u16 * mc as u16 + 127) / 255) as u8
                }
                None => cov,
            };
            if eff_cov == 0 {
                continue;
            }
            blend_pixel(pixels, buf_w, px, py, color, eff_cov);
        }
    }
}

#[inline]
fn blend_pixel(pixels: &mut [u8], buf_w: i32, x: i32, y: i32, color: Color, coverage: u8) {
    let idx = ((y * buf_w + x) * 4) as usize;
    let src_a = (color.a as f32 / 255.0) * (coverage as f32 / 255.0);
    if src_a <= 0.0 {
        return;
    }
    let inv_a = 1.0 - src_a;
    // tiny-skia Pixmap stores premultiplied RGBA.
    let dst_r = pixels[idx] as f32;
    let dst_g = pixels[idx + 1] as f32;
    let dst_b = pixels[idx + 2] as f32;
    let dst_a = pixels[idx + 3] as f32;

    pixels[idx] = (color.r as f32 * src_a + dst_r * inv_a).clamp(0.0, 255.0) as u8;
    pixels[idx + 1] = (color.g as f32 * src_a + dst_g * inv_a).clamp(0.0, 255.0) as u8;
    pixels[idx + 2] = (color.b as f32 * src_a + dst_b * inv_a).clamp(0.0, 255.0) as u8;
    pixels[idx + 3] = (255.0 * src_a + dst_a * inv_a).clamp(0.0, 255.0) as u8;
}

fn compute_effective_style(
    node: &ComputedNode,
    is_hovered: bool,
    is_focused: bool,
    is_active: bool,
    ancestor_group_hovered: bool,
) -> NativeStyle {
    let mut style = node.style.clone();
    if node.disabled {
        if let Some(ref disabled) = node.style.disabled {
            style = style.merge(disabled);
        }
        return style;
    }
    if ancestor_group_hovered && let Some(ref group_hover) = node.style.group_hover {
        style = style.merge(group_hover);
    }
    if is_hovered && let Some(ref hover) = node.style.hover {
        style = style.merge(hover);
    }
    if is_focused && let Some(ref focus) = node.style.focus {
        style = style.merge(focus);
    }
    if is_active && let Some(ref active) = node.style.active {
        style = style.merge(active);
    }
    style
}

fn style_clips_children(style: &NativeStyle) -> bool {
    matches!(
        style.overflow_x,
        Some(Overflow::Hidden | Overflow::Scroll | Overflow::Auto | Overflow::Clip)
    ) || matches!(
        style.overflow_y,
        Some(Overflow::Hidden | Overflow::Scroll | Overflow::Auto | Overflow::Clip)
    )
}

fn compose_element_transform(
    style: &NativeStyle,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale_factor: f32,
) -> Transform {
    if style.transform.is_empty() {
        return Transform::from_scale(scale_factor, scale_factor);
    }
    let tx = match style.transform.translate_x {
        Some(Dimension::Px(v)) => v,
        Some(Dimension::Percent(p)) => w * (p / 100.0),
        _ => 0.0,
    };
    let ty = match style.transform.translate_y {
        Some(Dimension::Px(v)) => v,
        Some(Dimension::Percent(p)) => h * (p / 100.0),
        _ => 0.0,
    };
    let sx = style.transform.scale_x.unwrap_or(1.0);
    let sy = style.transform.scale_y.unwrap_or(1.0);
    let deg = style.transform.rotate_deg.unwrap_or(0.0);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    Transform::from_translate(-cx, -cy)
        .post_scale(sx, sy)
        .post_rotate(deg)
        .post_translate(cx + tx, cy + ty)
        .post_scale(scale_factor, scale_factor)
}

fn make_border_stroke(width: f32, border_style: Option<BorderStyle>) -> Stroke {
    let dash = match border_style {
        Some(BorderStyle::Dashed) => {
            StrokeDash::new(vec![(width * 3.0).max(1.0), (width * 2.0).max(1.0)], 0.0)
        }
        Some(BorderStyle::Dotted) => {
            StrokeDash::new(vec![width.max(1.0), (width * 1.5).max(1.0)], 0.0)
        }
        _ => None,
    };
    Stroke {
        width,
        dash,
        ..Default::default()
    }
}

fn resolve_gradient_stops(stops: &[GradientStop], opacity: f32) -> Vec<SkiaGradientStop> {
    let n = stops.len();
    let mut positions: Vec<Option<f32>> = stops
        .iter()
        .map(|s| s.position.map(|p| p.clamp(0.0, 1.0)))
        .collect();
    if positions[0].is_none() {
        positions[0] = Some(0.0);
    }
    if positions[n - 1].is_none() {
        positions[n - 1] = Some(1.0);
    }
    let mut i = 0;
    while i < n {
        if positions[i].is_none() {
            let prev = i - 1;
            let start_pos = positions[prev].unwrap_or(0.0);
            let mut next = i + 1;
            while next < n && positions[next].is_none() {
                next += 1;
            }
            let end_pos = positions[next].unwrap_or(1.0);
            let span = (next - prev) as f32;
            for (offset, slot) in positions[i..next].iter_mut().enumerate() {
                *slot = Some(start_pos + (end_pos - start_pos) * ((offset + 1) as f32 / span));
            }
            i = next;
        } else {
            i += 1;
        }
    }

    let mut last_pos = 0.0_f32;
    let mut skia_stops = Vec::with_capacity(n);
    for (stop, pos_opt) in stops.iter().zip(positions) {
        let pos = pos_opt.unwrap_or(last_pos).clamp(last_pos, 1.0);
        last_pos = pos;
        let a = ((stop.color.a as f32) * opacity).clamp(0.0, 255.0) as u8;
        skia_stops.push(SkiaGradientStop::new(
            pos,
            tiny_skia::Color::from_rgba8(stop.color.r, stop.color.g, stop.color.b, a),
        ));
    }
    skia_stops
}

fn build_linear_gradient_shader(
    grad: &CssLinearGradient,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    opacity: f32,
) -> Option<tiny_skia::Shader<'static>> {
    if grad.stops.len() < 2 || w <= 0.0 || h <= 0.0 {
        return None;
    }

    // CSS gradient angle: 0deg = bottom-to-top, 90deg = left-to-right, 180deg = top-to-bottom.
    let rad = grad.angle_deg.to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let half_len = (w * dx.abs() + h * dy.abs()) * 0.5;
    if half_len <= 0.001 {
        return None;
    }
    let start = Point::from_xy(cx - dx * half_len, cy - dy * half_len);
    let end = Point::from_xy(cx + dx * half_len, cy + dy * half_len);
    let skia_stops = resolve_gradient_stops(&grad.stops, opacity);

    SkiaLinearGradient::new(
        start,
        end,
        skia_stops,
        SpreadMode::Pad,
        Transform::identity(),
    )
}

fn build_radial_gradient_shader(
    grad: &CssRadialGradient,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    opacity: f32,
) -> Option<tiny_skia::Shader<'static>> {
    if grad.stops.len() < 2 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let center = Point::from_xy(x + w * 0.5, y + h * 0.5);
    let radius = (0.5 * w.hypot(h)).max(0.001);
    let skia_stops = resolve_gradient_stops(&grad.stops, opacity);

    SkiaRadialGradient::new(
        center,
        center,
        radius,
        skia_stops,
        SpreadMode::Pad,
        Transform::identity(),
    )
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.5 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }

    // Standard cubic Bezier approximation for a quarter circle.
    const K: f32 = 0.552_284_8;
    let c = r * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

#[allow(clippy::too_many_arguments)]
fn push_rounded_rect_radii(
    pb: &mut PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tl: f32,
    tr: f32,
    br: f32,
    bl: f32,
) {
    let mut tl = tl.max(0.0);
    let mut tr = tr.max(0.0);
    let mut br = br.max(0.0);
    let mut bl = bl.max(0.0);
    let mut scale = 1.0_f32;
    if tl + tr > w && tl + tr > 0.0 {
        scale = scale.min(w / (tl + tr));
    }
    if bl + br > w && bl + br > 0.0 {
        scale = scale.min(w / (bl + br));
    }
    if tl + bl > h && tl + bl > 0.0 {
        scale = scale.min(h / (tl + bl));
    }
    if tr + br > h && tr + br > 0.0 {
        scale = scale.min(h / (tr + br));
    }
    tl *= scale;
    tr *= scale;
    br *= scale;
    bl *= scale;
    if tl <= 0.5 && tr <= 0.5 && br <= 0.5 && bl <= 0.5 {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            pb.push_rect(rect);
        }
        return;
    }
    const K: f32 = 0.552_284_8;
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.5 {
        let c = tr * K;
        pb.cubic_to(x + w - tr + c, y, x + w, y + tr - c, x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0.5 {
        let c = br * K;
        pb.cubic_to(
            x + w,
            y + h - br + c,
            x + w - br + c,
            y + h,
            x + w - br,
            y + h,
        );
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.5 {
        let c = bl * K;
        pb.cubic_to(x + bl - c, y + h, x, y + h - bl + c, x, y + h - bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0.5 {
        let c = tl * K;
        pb.cubic_to(x, y + tl - c, x + tl - c, y, x + tl, y);
    }
    pb.close();
}

#[allow(clippy::too_many_arguments)]
fn rounded_rect_path_radii(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tl: f32,
    tr: f32,
    br: f32,
    bl: f32,
) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    if (tl - tr).abs() < 0.01 && (tr - br).abs() < 0.01 && (br - bl).abs() < 0.01 {
        return rounded_rect_path(x, y, w, h, tl);
    }
    let mut pb = PathBuilder::new();
    push_rounded_rect_radii(&mut pb, x, y, w, h, tl, tr, br, bl);
    pb.finish()
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    if r <= 0.0 {
        return None;
    }
    PathBuilder::from_circle(cx, cy, r)
}

pub(crate) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(byte_idx, _)| byte_idx)
        .unwrap_or(s.len())
}

pub(crate) fn active_selection_range(
    state: &InteractionState,
    char_len: usize,
) -> Option<(usize, usize)> {
    if char_len == 0 {
        return None;
    }
    if state.selection_all {
        return Some((0, char_len));
    }
    let anchor = state.selection_anchor?;
    let caret = state.caret_pos.unwrap_or(char_len).min(char_len);
    let a = anchor.min(char_len);
    if a == caret {
        None
    } else {
        Some((a.min(caret), a.max(caret)))
    }
}

fn locate_caret_in_lines(lines: &[(usize, String)], caret: usize) -> (usize, usize) {
    let mut found = (0usize, 0usize);
    for (i, (start, line_str)) in lines.iter().enumerate() {
        if *start <= caret {
            found = (i, (caret - *start).min(line_str.chars().count()));
        }
    }
    found
}

fn input_display_text(font_engine: &FontEngine, node: &ComputedNode, value: &str) -> String {
    let is_password = node
        .input_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("password"));
    if is_password {
        let mask_ch = if font_engine.has_system_font() {
            '•'
        } else {
            '*'
        };
        mask_ch.to_string().repeat(value.chars().count())
    } else {
        value.to_string()
    }
}

fn nearest_char_in_text(
    font_engine: &FontEngine,
    text: &str,
    rel_x: f32,
    font_size: f32,
    weight: FontWeight,
    letter_spacing: f32,
) -> usize {
    if rel_x <= 0.0 || text.is_empty() {
        return 0;
    }
    let mut prev_w = 0.0f32;
    let mut best = 0usize;
    for (idx, (b_idx, ch)) in text.char_indices().enumerate() {
        let next_b = b_idx + ch.len_utf8();
        let next_w = font_engine.measure_text_with_family(
            &text[..next_b],
            font_size,
            weight,
            letter_spacing,
            None,
        );
        if rel_x < (prev_w + next_w) * 0.5 {
            return idx;
        }
        prev_w = next_w;
        best = idx + 1;
    }
    best
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn hit_test_input_caret(
    font_engine: &FontEngine,
    node: &ComputedNode,
    value: &str,
    screen_x: f32,
    screen_y: f32,
    click_x: f32,
    click_y: f32,
    state: &InteractionState,
) -> usize {
    let content_sx = screen_x + (node.content_x - node.x);
    let content_sy = screen_y + (node.content_y - node.y);
    let font_size = node.inherited.font_size;
    let weight = node.inherited.font_weight;
    let letter_spacing = node.inherited.letter_spacing;
    let display = input_display_text(font_engine, node, value);

    if node.tag() == Some("textarea") {
        let line_height = node.line_height.max(1.0);
        let lines = font_engine.wrap_preserved_lines(
            &display,
            font_size,
            weight,
            letter_spacing,
            node.content_width.max(1.0),
        );
        if lines.is_empty() {
            return 0;
        }
        let scroll_y_in = state
            .input_scroll_y
            .get(&node.focus_key)
            .copied()
            .unwrap_or(0.0);
        let rel_y = (click_y - content_sy + scroll_y_in).max(0.0);
        let line_idx = ((rel_y / line_height).floor() as usize).min(lines.len() - 1);
        let (line_start, ref line_str) = lines[line_idx];
        let rel_x = (click_x - content_sx).max(0.0);
        let col = nearest_char_in_text(
            font_engine,
            line_str,
            rel_x,
            font_size,
            weight,
            letter_spacing,
        );
        return (line_start + col).min(value.chars().count());
    }

    let scroll_x_in = state
        .input_scroll_x
        .get(&node.focus_key)
        .copied()
        .unwrap_or(0.0);
    let rel_x = (click_x - content_sx + scroll_x_in).max(0.0);
    nearest_char_in_text(
        font_engine,
        &display,
        rel_x,
        font_size,
        weight,
        letter_spacing,
    )
    .min(value.chars().count())
}

pub(crate) fn move_textarea_caret_vertical(
    font_engine: &FontEngine,
    node: &ComputedNode,
    value: &str,
    caret: usize,
    delta_lines: isize,
) -> usize {
    let lines = font_engine.wrap_preserved_lines(
        value,
        node.inherited.font_size,
        node.inherited.font_weight,
        node.inherited.letter_spacing,
        node.content_width.max(1.0),
    );
    if lines.is_empty() {
        return caret;
    }
    let (line_idx, col) = locate_caret_in_lines(&lines, caret);
    let target_idx = if delta_lines < 0 {
        line_idx.saturating_sub((-delta_lines) as usize)
    } else {
        (line_idx + delta_lines as usize).min(lines.len() - 1)
    };
    let (target_start, ref target_str) = lines[target_idx];
    target_start + col.min(target_str.chars().count())
}

pub(crate) fn update_input_scroll_for_caret(
    font_engine: &FontEngine,
    node: &ComputedNode,
    value: &str,
    caret: usize,
    state: &mut InteractionState,
) {
    let font_size = node.inherited.font_size;
    let weight = node.inherited.font_weight;
    let letter_spacing = node.inherited.letter_spacing;
    let display = input_display_text(font_engine, node, value);
    let char_len = display.chars().count();
    let caret = caret.min(char_len);

    if node.tag() == Some("textarea") {
        let lines = font_engine.wrap_preserved_lines(
            &display,
            font_size,
            weight,
            letter_spacing,
            node.content_width.max(1.0),
        );
        let (caret_line_idx, _) = locate_caret_in_lines(&lines, caret);
        let lh = node.line_height.max(1.0);
        let total_h = lines.len() as f32 * lh;
        let max_scroll_y = (total_h - node.content_height).max(0.0);
        let mut cur = state
            .input_scroll_y
            .get(&node.focus_key)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, max_scroll_y);
        let caret_top = caret_line_idx as f32 * lh;
        let caret_bottom = caret_top + lh;
        if caret_top < cur {
            cur = caret_top;
        } else if caret_bottom > cur + node.content_height {
            cur = caret_bottom - node.content_height;
        }
        state
            .input_scroll_y
            .insert(node.focus_key.clone(), cur.clamp(0.0, max_scroll_y));
        return;
    }

    let avail_w = (node.content_width - 2.0).max(0.0);
    let text_w =
        font_engine.measure_text_with_family(&display, font_size, weight, letter_spacing, None);
    let max_scroll_x = (text_w - avail_w).max(0.0);
    let byte_end = char_to_byte_idx(&display, caret);
    let caret_x = font_engine.measure_text_with_family(
        &display[..byte_end],
        font_size,
        weight,
        letter_spacing,
        None,
    );
    let mut cur = state
        .input_scroll_x
        .get(&node.focus_key)
        .copied()
        .unwrap_or(0.0)
        .clamp(0.0, max_scroll_x);
    if caret_x < cur {
        cur = caret_x;
    } else if caret_x > cur + avail_w {
        cur = caret_x - avail_w;
    }
    state
        .input_scroll_x
        .insert(node.focus_key.clone(), cur.clamp(0.0, max_scroll_x));
}

pub(crate) fn is_checkbox_node(node: &ComputedNode) -> bool {
    node.tag() == Some("input")
        && node
            .input_type
            .as_deref()
            .or_else(|| node.attrs.get("type").map(String::as_str))
            .is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
}

pub(crate) fn is_radio_node(node: &ComputedNode) -> bool {
    node.tag() == Some("input")
        && node
            .input_type
            .as_deref()
            .or_else(|| node.attrs.get("type").map(String::as_str))
            .is_some_and(|t| t.eq_ignore_ascii_case("radio"))
}

pub(crate) fn is_range_node(node: &ComputedNode) -> bool {
    node.tag() == Some("input")
        && node
            .input_type
            .as_deref()
            .or_else(|| node.attrs.get("type").map(String::as_str))
            .is_some_and(|t| t.eq_ignore_ascii_case("range"))
}

pub(crate) fn effective_checked(
    node: &ComputedNode,
    uncontrolled_checked: &HashMap<String, bool>,
) -> bool {
    node.checked
        .or_else(|| uncontrolled_checked.get(&node.focus_key).copied())
        .unwrap_or_else(|| {
            node.input_value
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        })
}

pub(crate) fn parse_range_params(node: &ComputedNode) -> (f32, f32, f32, Option<f32>) {
    let min = node
        .attrs
        .get("min")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    let max = node
        .attrs
        .get("max")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .unwrap_or(100.0);
    let step = node
        .attrs
        .get("step")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|&v| v > 0.0);
    let value = node
        .input_value
        .as_deref()
        .and_then(|s| s.trim().parse::<f32>().ok())
        .unwrap_or(50.0);
    (min, max, value, step)
}

pub(crate) fn format_range_value(val: f32) -> String {
    if (val - val.round()).abs() < 1e-4 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn collect_raw_text(tree: &LayoutTree, node_id: usize, out: &mut String) {
    let Some(node) = tree.nodes.get(node_id) else {
        return;
    };
    match &node.kind {
        ComputedNodeKind::Text(t) => out.push_str(t),
        ComputedNodeKind::Element { .. } => {
            for &cid in &node.children {
                collect_raw_text(tree, cid, out);
            }
        }
    }
}

/// Extract `(value, label)` pairs from a `<select>` node's child `<option>` elements.
pub(crate) fn collect_select_options(tree: &LayoutTree, select_id: usize) -> Vec<(String, String)> {
    let Some(select) = tree.nodes.get(select_id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &cid in &select.children {
        let Some(child) = tree.nodes.get(cid) else {
            continue;
        };
        if child.tag() != Some("option") {
            continue;
        }
        let mut label = String::new();
        collect_raw_text(tree, cid, &mut label);
        let label = label.trim().to_string();
        let value = child
            .input_value
            .clone()
            .or_else(|| child.attrs.get("value").cloned())
            .unwrap_or_else(|| label.clone());
        let display = if label.is_empty() {
            value.clone()
        } else {
            label
        };
        out.push((value, display));
    }
    out
}

/// Compute a node's logical screen origin `(x, y)` accounting for root `scroll_y`,
/// ancestor nested scroll offsets, and `Position::Fixed`.
pub(crate) fn node_screen_origin(
    tree: &LayoutTree,
    node_id: usize,
    root_scroll_y: f32,
) -> (f32, f32) {
    let Some(node) = tree.nodes.get(node_id) else {
        return (0.0, 0.0);
    };
    if node.style.position == Some(Position::Fixed) {
        return (node.x, node.y);
    }
    let mut sx = 0.0_f32;
    let mut sy = 0.0_f32;
    let mut cur = node.parent;
    while let Some(pid) = cur {
        let Some(parent) = tree.nodes.get(pid) else {
            break;
        };
        if parent.style.position == Some(Position::Fixed) {
            return (node.x - sx, node.y - sy);
        }
        if matches!(
            parent.style.overflow_x,
            Some(Overflow::Scroll | Overflow::Auto)
        ) {
            sx += parent.scroll_offset_x;
        }
        if matches!(
            parent.style.overflow_y,
            Some(Overflow::Scroll | Overflow::Auto)
        ) {
            sy += parent.scroll_offset_y;
        }
        cur = parent.parent;
    }
    (node.x - sx, node.y - root_scroll_y - sy)
}

pub(crate) fn select_dropdown_rect(
    tree: &LayoutTree,
    select_id: usize,
    option_count: usize,
    root_scroll_y: f32,
) -> [f32; 4] {
    let Some(node) = tree.nodes.get(select_id) else {
        return [0.0; 4];
    };
    let (sx, sy) = node_screen_origin(tree, select_id, root_scroll_y);
    [
        sx,
        sy + node.height + 2.0,
        node.width.max(120.0),
        option_count as f32 * SELECT_OPTION_ROW_HEIGHT,
    ]
}
