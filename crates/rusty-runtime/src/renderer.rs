use std::collections::HashMap;

use rusty_style::{Color, FontWeight, NativeStyle, TextAlign};
use tiny_skia::{
    BlendMode, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

pub use crate::font::FontEngine;
use crate::font::{bitmap_cell_scale, bitmap_glyph_5x7};
use crate::gpu::{GpuAdapterInfo, GpuEngine, GpuSurface, OrbitState};
use crate::layout::{
    ComputedNode, ComputedNodeKind, InheritedStyle, LayoutTree, expand_shadow_bounds,
    intersect_rect,
};

/// Transient UI interaction state fed into a [`Renderer`] for each frame.
#[derive(Debug, Clone)]
pub struct InteractionState {
    pub hovered_node: Option<usize>,
    pub focused_key: Option<String>,
    pub scroll_y: f32,
    pub elapsed_time: f32,
    pub mouse_pos: (f32, f32),
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    pub orbit_zoom: f32,
    pub per_node_orbit: HashMap<usize, OrbitState>,
    pub caret_pos: Option<usize>,
    pub selection_all: bool,
}

impl Default for InteractionState {
    fn default() -> Self {
        Self {
            hovered_node: None,
            focused_key: None,
            scroll_y: 0.0,
            elapsed_time: 0.0,
            mouse_pos: (0.0, 0.0),
            orbit_yaw: 0.0,
            orbit_pitch: 0.0,
            orbit_zoom: 1.0,
            per_node_orbit: HashMap::new(),
            caret_pos: None,
            selection_all: false,
        }
    }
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
        }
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
        let root_inherited = InheritedStyle::default();
        self.paint_node(
            tree,
            root,
            state,
            &root_inherited,
            1.0,
            [0.0, 0.0, logical_w, logical_h],
            None,
            Some(&mut viewports),
        );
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
        parent_inherited: &InheritedStyle,
        parent_opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
        mut gpu_out: Option<&mut Vec<GpuViewportLayer>>,
    ) {
        let Some(node) = tree.nodes.get(node_id) else {
            return;
        };
        if node.hidden {
            return;
        }

        let scroll_y = state.scroll_y;
        let shifted_subtree = [
            node.subtree_bounds[0],
            node.subtree_bounds[1] - scroll_y,
            node.subtree_bounds[2],
            node.subtree_bounds[3],
        ];
        if !rects_intersect(shifted_subtree, clip_logical) {
            return;
        }

        let x = node.x;
        let y = node.y - scroll_y;
        let w = node.width;
        let h = node.height;

        let is_hovered = Self::is_node_or_descendant_hovered(tree, node.id, state.hovered_node);
        let effective_style = match (&node.style.hover, is_hovered && !node.disabled) {
            (Some(hover), true) => node.style.merge(hover),
            _ => node.style.clone(),
        };
        let opacity = (parent_opacity * effective_style.opacity.unwrap_or(1.0)).clamp(0.0, 1.0);
        if opacity <= 0.001 {
            return;
        }

        match &node.kind {
            ComputedNodeKind::Text(_) => {
                if !node.text_lines.is_empty()
                    && w > 0.0
                    && h > 0.0
                    && rects_intersect([x, y, w, h], clip_logical)
                {
                    self.paint_text_lines(node, parent_inherited, y, opacity, clip_logical, mask);
                }
            }
            ComputedNodeKind::Element { tag } => {
                let effective_inherited = parent_inherited.apply(&effective_style);
                let is_focused = state.focused_key.as_deref() == Some(node.focus_key.as_str());
                let focus_pad = if is_focused && node.is_input() {
                    2.0
                } else {
                    0.0
                };
                let own_bounds = expand_shadow_bounds(&effective_style, x, y, w, h, focus_pad);
                if w > 0.0 && h > 0.0 && rects_intersect(own_bounds, clip_logical) {
                    self.paint_element_box(
                        &effective_style,
                        x,
                        y,
                        w,
                        h,
                        opacity,
                        mask,
                        is_focused,
                        node.is_input(),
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
                                clip_logical,
                                mask,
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
                                clip_logical,
                                mask,
                                state,
                            );
                        }
                    }

                    if tag == "input" || tag == "textarea" {
                        self.paint_input_contents(
                            node,
                            &effective_inherited,
                            y,
                            opacity,
                            clip_logical,
                            mask,
                            is_focused,
                            state,
                        );
                    }
                }

                let (child_clip, own_mask) = if node.is_clips_children() && w > 0.0 && h > 0.0 {
                    let next_clip = intersect_rect(clip_logical, [x, y, w, h]);
                    if next_clip[2] <= 0.0 || next_clip[3] <= 0.0 {
                        return;
                    }
                    let radius = effective_style.border_radius.unwrap_or(0.0).max(0.0);
                    let children_overflow = node.children.iter().any(|&cid| {
                        let b = tree.nodes[cid].subtree_bounds;
                        b[2] > 0.0
                            && b[3] > 0.0
                            && !rect_contains(next_clip, [b[0], b[1] - scroll_y, b[2], b[3]])
                    });
                    let m = if radius > 0.5 {
                        let mut m = Mask::new(self.width, self.height);
                        if let Some(ref mut m) = m
                            && let Some(path) = rounded_rect_path(x, y, w, h, radius)
                        {
                            m.fill_path(
                                &path,
                                FillRule::Winding,
                                true,
                                Transform::from_scale(self.scale_factor, self.scale_factor),
                            );
                            clip_mask_to_rect_in_place(m, next_clip, self.scale_factor);
                            if let Some(parent) = mask {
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
                            if let Some(parent) = mask {
                                intersect_mask_in_place(m, parent);
                            }
                        }
                        m
                    } else {
                        None
                    };
                    (next_clip, m)
                } else {
                    (clip_logical, None)
                };

                let child_mask = own_mask.as_ref().or(mask);
                for &child_id in &node.children {
                    self.paint_node(
                        tree,
                        child_id,
                        state,
                        &effective_inherited,
                        opacity,
                        child_clip,
                        child_mask,
                        gpu_out.as_deref_mut(),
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
        is_input: bool,
    ) {
        let radius = style.border_radius.unwrap_or(0.0).max(0.0);
        let transform = Transform::from_scale(self.scale_factor, self.scale_factor);

        // Box shadow (layered soft approximation)
        if let Some(shadow) = style.box_shadow {
            let layers = 4u32;
            let blur = shadow.blur.max(0.0);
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
                let layer_alpha =
                    opacity * (shadow.color.a as f32 / 255.0) * (1.0 / (layers as f32 * 0.85));
                if let Some(path) = rounded_rect_path(sx, sy, sw, sh, radius + expand * 0.5) {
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

        // Background fill
        if let Some(bg) = style.background_color
            && bg.a > 0
            && let Some(path) = rounded_rect_path(x, y, w, h, radius)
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

        // Border stroke (inset by half stroke width for border-box semantics)
        if let Some(bw) = style.border_width
            && bw > 0.0
        {
            let bc = style.border_color.unwrap_or(Color::rgb(203, 213, 225));
            if bc.a > 0 {
                let inset = bw * 0.5;
                if let Some(path) = rounded_rect_path(
                    x + inset,
                    y + inset,
                    (w - bw).max(0.5),
                    (h - bw).max(0.5),
                    (radius - inset).max(0.0),
                ) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(
                        bc.r,
                        bc.g,
                        bc.b,
                        ((bc.a as f32) * opacity).clamp(0.0, 255.0) as u8,
                    );
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: bw,
                        ..Default::default()
                    };
                    self.pixmap
                        .stroke_path(&path, &paint, &stroke, transform, mask);
                }
            }
        }

        // Focus ring for focused input/textarea
        if is_focused && is_input {
            let ring_w = 2.0;
            let inset = ring_w * 0.5;
            if let Some(path) =
                rounded_rect_path(x - inset, y - inset, w + ring_w, h + ring_w, radius + inset)
            {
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
        inherited: &InheritedStyle,
        y: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
    ) {
        let color = apply_opacity(inherited.color, opacity);
        let font_size = inherited.font_size;
        let weight = inherited.font_weight;
        let letter_spacing = inherited.letter_spacing;
        let line_height = if inherited.font_size == node.inherited.font_size
            && inherited.line_height == node.inherited.line_height
        {
            node.line_height
        } else {
            FontEngine::resolve_line_height(font_size, inherited.line_height)
        };
        let baseline_off = self.fonts.baseline_offset(font_size, weight, line_height);

        for (i, line) in node.text_lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let line_w = self
                .fonts
                .measure_line(line, font_size, weight, letter_spacing);
            let line_x = match inherited.text_align {
                TextAlign::Left => node.x,
                TextAlign::Center => node.x + ((node.width - line_w) * 0.5).max(0.0),
                TextAlign::Right => node.x + (node.width - line_w).max(0.0),
            };
            let baseline_y = y + i as f32 * line_height + baseline_off;

            self.draw_text_run(
                line,
                line_x,
                baseline_y,
                font_size,
                weight,
                letter_spacing,
                color,
                clip_logical,
                mask,
            );

            let deco_thickness = (font_size / 14.0).max(1.0);
            if inherited.underline {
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
            if inherited.line_through {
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
        inherited: &InheritedStyle,
        node_y: f32,
        opacity: f32,
        clip_logical: [f32; 4],
        mask: Option<&Mask>,
        is_focused: bool,
        state: &InteractionState,
    ) {
        let scroll_delta = node.y - node_y;
        let content_y = node.content_y - scroll_delta;
        let content_clip = intersect_rect(
            clip_logical,
            [
                node.content_x,
                content_y,
                node.content_width.max(0.0),
                node.content_height.max(0.0),
            ],
        );
        if content_clip[2] <= 0.0 || content_clip[3] <= 0.0 {
            return;
        }

        let font_size = inherited.font_size;
        let weight = inherited.font_weight;
        let letter_spacing = inherited.letter_spacing;
        let line_height = if inherited.font_size == node.inherited.font_size
            && inherited.line_height == node.inherited.line_height
        {
            node.line_height
        } else {
            FontEngine::resolve_line_height(font_size, inherited.line_height)
        };
        let is_textarea = node.tag() == Some("textarea");
        let is_password = node
            .input_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("password"));

        let value = node.input_value.as_deref().unwrap_or("");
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
            (masked, apply_opacity(inherited.color, opacity), false)
        } else if let Some(ph) = node.placeholder.as_deref() {
            (
                ph.to_string(),
                apply_opacity(Color::rgba(148, 163, 184, 220), opacity),
                true,
            )
        } else {
            (
                String::new(),
                apply_opacity(inherited.color, opacity),
                false,
            )
        };

        let baseline_off = self.fonts.baseline_offset(font_size, weight, line_height);
        let caret_h = (font_size * 1.15).max(12.0);
        let caret_color = apply_opacity(inherited.color, opacity);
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

        if is_textarea {
            let lines = self.fonts.wrap_preserved_lines(
                &display,
                font_size,
                weight,
                letter_spacing,
                node.content_width.max(1.0),
            );
            let (caret_line_idx, caret_col) = if is_focused && !is_placeholder {
                let mut found = (0usize, 0usize);
                for (i, (start, line_str)) in lines.iter().enumerate() {
                    if *start <= caret_idx {
                        found = (i, (caret_idx - *start).min(line_str.chars().count()));
                    }
                }
                found
            } else {
                (0usize, 0usize)
            };

            let caret_line_bottom = (caret_line_idx + 1) as f32 * line_height;
            let scroll_y_in = if is_focused && caret_line_bottom > node.content_height {
                caret_line_bottom - node.content_height
            } else {
                0.0
            };

            let show_selection = is_focused && state.selection_all && !value.is_empty();
            for (i, (_, line_str)) in lines.iter().enumerate() {
                let baseline_y = content_y - scroll_y_in + i as f32 * line_height + baseline_off;
                if line_str.is_empty() {
                    continue;
                }
                if show_selection {
                    let line_w =
                        self.fonts
                            .measure_line(line_str, font_size, weight, letter_spacing);
                    self.draw_solid_rect(
                        node.content_x,
                        baseline_y - font_size * 0.9,
                        line_w,
                        caret_h,
                        sel_color,
                        content_clip,
                        mask,
                    );
                }
                self.draw_text_run(
                    line_str,
                    node.content_x,
                    baseline_y,
                    font_size,
                    weight,
                    letter_spacing,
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
                    let byte_end = line_str
                        .char_indices()
                        .nth(caret_col)
                        .map(|(idx, _)| idx)
                        .unwrap_or(line_str.len());
                    self.fonts.measure_line(
                        &line_str[..byte_end],
                        font_size,
                        weight,
                        letter_spacing,
                    )
                } else {
                    0.0
                };
                let caret_x = (node.content_x + prefix_w)
                    .min(node.content_x + node.content_width - 1.5)
                    .max(node.content_x);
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
        let caret_offset_x = if is_focused && !is_placeholder && !display.is_empty() {
            let byte_end = display
                .char_indices()
                .nth(caret_idx)
                .map(|(idx, _)| idx)
                .unwrap_or(display.len());
            self.fonts
                .measure_line(&display[..byte_end], font_size, weight, letter_spacing)
        } else {
            0.0
        };

        let avail_w = (node.content_width - 2.0).max(0.0);
        let scroll_x_in = if is_focused && !is_placeholder && caret_offset_x > avail_w {
            caret_offset_x - avail_w
        } else {
            0.0
        };
        let draw_x = node.content_x - scroll_x_in;

        if is_focused && state.selection_all && !value.is_empty() {
            let sel_w = self
                .fonts
                .measure_line(&display, font_size, weight, letter_spacing);
            self.draw_solid_rect(
                draw_x,
                baseline_y - font_size * 0.9,
                sel_w,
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
                color,
                content_clip,
                mask,
            );
        }

        if is_focused {
            let caret_x = (draw_x + caret_offset_x)
                .min(node.content_x + node.content_width - 1.5)
                .max(node.content_x);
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
        let faux_bold = self.fonts.is_faux_bold(weight);
        let scaled_size = (font_size * s).max(1.0);
        let mut pen_x = start_x * s;
        let base_y_px = baseline_y * s;
        let ls_px = letter_spacing * s;
        let buf_w = self.width as i32;
        let buf_h = self.height as i32;
        let mask_data = mask.map(Mask::data);
        let pixels = self.pixmap.data_mut();

        let used_system_font =
            self.fonts
                .with_rasterized_glyphs(text, scaled_size, weight, |_ch, metrics, bitmap| {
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
                        );
                    }

                    pen_x += metrics.advance_width + ls_px;
                });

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
                                for dx in 0..px_cell {
                                    let px = gx + rx * px_cell + dx;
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
        let root_inherited = InheritedStyle::default();
        self.paint_node(
            tree,
            root,
            state,
            &root_inherited,
            1.0,
            [0.0, 0.0, logical_w, logical_h],
            None,
            None,
        );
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
        let row_off = row * gw;
        for col in 0..gw {
            let cov = bitmap[row_off + col];
            if cov == 0 {
                continue;
            }
            let px = gx + col as i32;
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
