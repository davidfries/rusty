use std::borrow::Cow;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use rusty_style::Color;
use winit::window::Window;

use crate::gpu::renderer::{GpuAdapterInfo, WgpuContext, configured_backends};
use crate::gpu::types::GpuSurface;
use crate::layout::LayoutTree;
use crate::renderer::{GpuViewportLayer, InteractionState};

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct CompositeUniforms {
    rect_ndc: [f32; 4], // x0, y_top, x1, y_bot
    flags: [f32; 4],    // x: is_srgb_target, y: is_premultiplied
}

const COMPOSITE_WGSL: &str = r#"
struct CompositeUniforms {
    rect_ndc: vec4<f32>,
    flags: vec4<f32>,
};

@group(0) @binding(0)
var tex: texture_2d<f32>;

@group(0) @binding(1)
var tex_sampler: sampler;

@group(0) @binding(2)
var<uniform> u: CompositeUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(u.rect_ndc.x, u.rect_ndc.y),
        vec2<f32>(u.rect_ndc.z, u.rect_ndc.y),
        vec2<f32>(u.rect_ndc.x, u.rect_ndc.w),
        vec2<f32>(u.rect_ndc.z, u.rect_ndc.w),
    );
    var uvs = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(corners[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(rgb.r),
        srgb_to_linear_channel(rgb.g),
        srgb_to_linear_channel(rgb.b),
    );
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sampled = textureSample(tex, tex_sampler, in.uv);
    if (u.flags.x > 0.5) {
        if (u.flags.y > 0.5) {
            let a = sampled.a;
            if (a <= 0.0001) {
                return vec4<f32>(0.0, 0.0, 0.0, 0.0);
            }
            let unpremul = clamp(sampled.rgb / a, vec3<f32>(0.0), vec3<f32>(1.0));
            let lin = srgb_to_linear(unpremul);
            return vec4<f32>(lin * a, a);
        }
        return vec4<f32>(srgb_to_linear(sampled.rgb), sampled.a);
    }
    return sampled;
}
"#;

struct ViewportGpuTarget {
    width: u32,
    height: u32,
    _color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    quad_uniform_buf: wgpu::Buffer,
    composite_bg: wgpu::BindGroup,
}

impl ViewportGpuTarget {
    fn new(
        device: &wgpu::Device,
        composite_bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> Self {
        let w = width.max(1);
        let h = height.max(1);

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rusty-vp-color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rusty-vp-depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let quad_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-vp-quad-u"),
            size: std::mem::size_of::<CompositeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let composite_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-vp-composite-bg"),
            layout: composite_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: quad_uniform_buf.as_entire_binding(),
                },
            ],
        });

        Self {
            width: w,
            height: h,
            _color_tex: color_tex,
            color_view,
            _depth_tex: depth_tex,
            depth_view,
            quad_uniform_buf,
            composite_bg,
        }
    }
}

/// Native GPU-accelerated window presenter backed by `wgpu::Surface`.
///
/// Renders 3D scenes and custom WGSL viewports directly on the GPU without any
/// CPU readback (`map_async` / `Maintain::Wait`), and composites the cached 2D
/// `tiny-skia` UI texture on top in a single hardware-accelerated swapchain pass.
pub(crate) struct GpuWindowPresenter {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    ctx: WgpuContext,
    is_srgb_target: bool,
    composite_bgl: wgpu::BindGroupLayout,
    composite_viewport_pipeline: wgpu::RenderPipeline,
    composite_ui_pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    ui_texture: wgpu::Texture,
    ui_uniform_buf: wgpu::Buffer,
    ui_bind_group: wgpu::BindGroup,
    ui_size: (u32, u32),
    viewport_targets: Vec<ViewportGpuTarget>,
}

impl GpuWindowPresenter {
    pub(crate) fn new(window: Arc<Window>, width: u32, height: u32) -> Result<Self, String> {
        let backends = configured_backends();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .map_err(|err| format!("create_surface failed: {err}"))?;

        let (ctx, adapter) =
            WgpuContext::init_with_instance_and_surface(&instance, Some(&surface))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "surface reported no supported texture formats".to_string())?;
        let is_srgb_target = format.is_srgb();

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::AutoVsync) {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::Fifo
        };
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(ctx.device(), &config);

        let device = ctx.device();
        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rusty-composite-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                            CompositeUniforms,
                        >()
                            as u64),
                    },
                    count: None,
                },
            ],
        });

        let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rusty-composite-layout"),
            bind_group_layouts: &[&composite_bgl],
            push_constant_ranges: &[],
        });

        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rusty-composite-wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(COMPOSITE_WGSL)),
        });

        let composite_viewport_pipeline = create_composite_pipeline(
            device,
            &composite_layout,
            &composite_shader,
            format,
            wgpu::BlendState::ALPHA_BLENDING,
            "rusty-composite-viewport",
        );
        let composite_ui_pipeline = create_composite_pipeline(
            device,
            &composite_layout,
            &composite_shader,
            format,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            "rusty-composite-ui",
        );

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rusty-composite-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let ui_uniforms = CompositeUniforms {
            rect_ndc: [-1.0, 1.0, 1.0, -1.0],
            flags: [if is_srgb_target { 1.0 } else { 0.0 }, 1.0, 0.0, 0.0],
        };
        let ui_uniform_buf = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("rusty-ui-quad-u"),
                contents: bytemuck::bytes_of(&ui_uniforms),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            },
        );

        let init_w = width.max(1);
        let init_h = height.max(1);
        let (ui_texture, ui_bind_group) = create_ui_texture_and_bg(
            device,
            &composite_bgl,
            &sampler,
            &ui_uniform_buf,
            init_w,
            init_h,
        );

        Ok(Self {
            surface,
            config,
            ctx,
            is_srgb_target,
            composite_bgl,
            composite_viewport_pipeline,
            composite_ui_pipeline,
            sampler,
            ui_texture,
            ui_uniform_buf,
            ui_bind_group,
            ui_size: (init_w, init_h),
            viewport_targets: Vec::new(),
        })
    }

    pub(crate) fn adapter_info(&self) -> &GpuAdapterInfo {
        self.ctx.adapter_info()
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        let max_dim = self.ctx.device().limits().max_texture_dimension_2d.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        if w != self.config.width || h != self.config.height {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(self.ctx.device(), &self.config);
        }
    }

    fn upload_ui_texture(&mut self, rgba: &[u8], width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.ui_size != (w, h) {
            let (tex, bg) = create_ui_texture_and_bg(
                self.ctx.device(),
                &self.composite_bgl,
                &self.sampler,
                &self.ui_uniform_buf,
                w,
                h,
            );
            self.ui_texture = tex;
            self.ui_bind_group = bg;
            self.ui_size = (w, h);
        }
        let expected_len = (w as usize) * (h as usize) * 4;
        if rgba.len() < expected_len {
            return;
        }
        self.ctx.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.ui_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba[..expected_len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_frame(
        &mut self,
        clear_color: Color,
        ui_rgba: Option<&[u8]>,
        ui_w: u32,
        ui_h: u32,
        scale_factor: f32,
        viewports: &[GpuViewportLayer],
        tree: &LayoutTree,
        state: &InteractionState,
    ) -> Result<(), wgpu::SurfaceError> {
        if let Some(bytes) = ui_rgba {
            self.upload_ui_texture(bytes, ui_w, ui_h);
        }

        let max_dim = self
            .ctx
            .device()
            .limits()
            .max_texture_dimension_2d
            .min(4096);
        self.viewport_targets.truncate(viewports.len());
        for (idx, vp) in viewports.iter().enumerate() {
            let gpu_w = vp.gpu_w.clamp(1, max_dim);
            let gpu_h = vp.gpu_h.clamp(1, max_dim);
            let needs_alloc = self
                .viewport_targets
                .get(idx)
                .is_none_or(|t| t.width != gpu_w || t.height != gpu_h);
            if needs_alloc {
                let target = ViewportGpuTarget::new(
                    self.ctx.device(),
                    &self.composite_bgl,
                    &self.sampler,
                    gpu_w,
                    gpu_h,
                );
                if idx < self.viewport_targets.len() {
                    self.viewport_targets[idx] = target;
                } else {
                    self.viewport_targets.push(target);
                }
            }
        }

        // Acquire the swapchain texture before recording this frame's single command encoder.
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(self.ctx.device(), &self.config);
                self.surface.get_current_texture()?
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(err) => return Err(err),
        };
        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let clear = wgpu::Color {
            r: channel_to_clear(clear_color.r, self.is_srgb_target),
            g: channel_to_clear(clear_color.g, self.is_srgb_target),
            b: channel_to_clear(clear_color.b, self.is_srgb_target),
            a: clear_color.a.max(1) as f64 / 255.0,
        };

        let mut encoder =
            self.ctx
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("rusty-present-encoder"),
                });

        // Reset per-frame uniform bump allocators so every viewport gets unique slots.
        self.ctx.begin_frame();

        let win_w = self.config.width.max(1) as f32;
        let win_h = self.config.height.max(1) as f32;
        let srgb_flag = if self.is_srgb_target { 1.0 } else { 0.0 };
        let mut rendered = vec![false; viewports.len()];

        // Step 1: Record each 3D scene / WGSL viewport into its GPU-resident texture.
        for (idx, vp) in viewports.iter().enumerate() {
            let gpu_w = vp.gpu_w.clamp(1, max_dim);
            let gpu_h = vp.gpu_h.clamp(1, max_dim);
            let Some(surface_kind) = tree
                .nodes
                .get(vp.node_id)
                .and_then(|node| node.gpu_surface.as_ref())
            else {
                continue;
            };
            let orbit = state.orbit_for(vp.node_id);

            let local_mouse = (
                (state.mouse_pos.0 - vp.origin_logical.0) * scale_factor,
                (state.mouse_pos.1 - vp.origin_logical.1) * scale_factor,
            );
            match surface_kind {
                GpuSurface::Scene3D(scene) => {
                    let target = &self.viewport_targets[idx];
                    self.ctx.record_scene_3d_to_view(
                        &mut encoder,
                        &target.color_view,
                        &target.depth_view,
                        scene,
                        gpu_w,
                        gpu_h,
                        state.elapsed_time,
                        local_mouse,
                        orbit,
                    );
                }
                GpuSurface::Wgsl(program) => {
                    let target = &self.viewport_targets[idx];
                    self.ctx.record_wgsl_program_to_view(
                        &mut encoder,
                        &target.color_view,
                        program,
                        gpu_w,
                        gpu_h,
                        state.elapsed_time,
                        local_mouse,
                    );
                }
            }
            rendered[idx] = true;

            let [rx, ry, rw, rh] = vp.dst_rect_px;
            let x0 = (rx / win_w) * 2.0 - 1.0;
            let x1 = ((rx + rw) / win_w) * 2.0 - 1.0;
            let y_top = 1.0 - (ry / win_h) * 2.0;
            let y_bot = 1.0 - ((ry + rh) / win_h) * 2.0;
            let quad_u = CompositeUniforms {
                rect_ndc: [x0, y_top, x1, y_bot],
                flags: [srgb_flag, 0.0, 0.0, 0.0],
            };
            let target = &self.viewport_targets[idx];
            self.ctx
                .queue()
                .write_buffer(&target.quad_uniform_buf, 0, bytemuck::bytes_of(&quad_u));
        }

        // Step 2: Composite GPU viewports + cached 2D UI layer into the swapchain texture.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rusty-present-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            // Draw GPU viewports first (underneath the UI cutout layer so borders, rounded corners,
            // and later DOM overlays composite cleanly with exact anti-aliased alpha).
            for (idx, (vp, target)) in viewports
                .iter()
                .zip(self.viewport_targets.iter())
                .enumerate()
            {
                if !rendered[idx] {
                    continue;
                }
                let cx = vp.clip_rect_px[0].min(self.config.width);
                let cy = vp.clip_rect_px[1].min(self.config.height);
                let cw = vp.clip_rect_px[2].min(self.config.width.saturating_sub(cx));
                let ch = vp.clip_rect_px[3].min(self.config.height.saturating_sub(cy));
                if cw == 0 || ch == 0 {
                    continue;
                }
                pass.set_scissor_rect(cx, cy, cw, ch);
                pass.set_pipeline(&self.composite_viewport_pipeline);
                pass.set_bind_group(0, &target.composite_bg, &[]);
                pass.draw(0..4, 0..1);
            }

            // Draw the 2D UI layer across the full window with premultiplied alpha blending.
            pass.set_scissor_rect(0, 0, self.config.width, self.config.height);
            pass.set_pipeline(&self.composite_ui_pipeline);
            pass.set_bind_group(0, &self.ui_bind_group, &[]);
            pass.draw(0..4, 0..1);
        }

        self.ctx.queue().submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}

fn channel_to_clear(c: u8, is_srgb_target: bool) -> f64 {
    let v = c as f64 / 255.0;
    if !is_srgb_target {
        v
    } else if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn create_ui_texture_and_bg(
    device: &wgpu::Device,
    composite_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    ui_uniform_buf: &wgpu::Buffer,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rusty-ui-layer"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rusty-ui-composite-bg"),
        layout: composite_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: ui_uniform_buf.as_entire_binding(),
            },
        ],
    });
    (tex, bg)
}

fn create_composite_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}
