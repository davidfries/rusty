use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, Once, OnceLock};

use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat3, Mat4, Vec3, Vec4};
use rusty_style::Color;

use crate::gpu::mesh::{Vertex3D, build_mesh, wireframe_indices};
use crate::gpu::types::{Camera3D, Geometry3D, Material3D, Scene3D, SceneObject, WgslProgram};

const MAX_LIGHTS: usize = 4;

/// Diagnostic metadata describing the active GPU adapter (or software fallback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub hardware_accelerated: bool,
}

impl GpuAdapterInfo {
    fn from_wgpu(info: wgpu::AdapterInfo) -> Self {
        let backend = match info.backend {
            wgpu::Backend::Metal => "metal",
            wgpu::Backend::Vulkan => "vulkan",
            wgpu::Backend::Dx12 => "dx12",
            wgpu::Backend::Gl => "gl",
            wgpu::Backend::BrowserWebGpu => "webgpu",
            wgpu::Backend::Empty => "empty",
        }
        .to_string();
        let hardware_accelerated = matches!(
            info.device_type,
            wgpu::DeviceType::DiscreteGpu
                | wgpu::DeviceType::IntegratedGpu
                | wgpu::DeviceType::VirtualGpu
        );
        Self {
            name: info.name,
            backend,
            device_type: format!("{:?}", info.device_type),
            hardware_accelerated,
        }
    }

    fn software_fallback() -> Self {
        Self {
            name: "Software 3D Fallback".to_string(),
            backend: "software-3d".to_string(),
            device_type: "Cpu".to_string(),
            hardware_accelerated: false,
        }
    }
}

pub(crate) fn configured_backends() -> wgpu::Backends {
    let raw = std::env::var("RUSTY_GPU_BACKEND").unwrap_or_default();
    match raw.trim().to_ascii_lowercase().as_str() {
        "vulkan" | "vk" => wgpu::Backends::VULKAN,
        "metal" | "mtl" => wgpu::Backends::METAL,
        "dx12" | "d3d12" => wgpu::Backends::DX12,
        "gl" | "gles" | "opengl" => wgpu::Backends::GL,
        "software" | "cpu" | "none" => wgpu::Backends::empty(),
        "all" | "" => wgpu::Backends::all(),
        other => {
            static WARN_ONCE: Once = Once::new();
            WARN_ONCE.call_once(|| {
                eprintln!(
                    "[rusty-gpu] unknown RUSTY_GPU_BACKEND value {other:?}; falling back to all backends"
                );
            });
            wgpu::Backends::all()
        }
    }
}

fn strip_wgsl_comments(wgsl: &str) -> String {
    let mut out = String::with_capacity(wgsl.len());
    let mut chars = wgsl.chars().peekable();
    let mut block_depth = 0usize;

    while let Some(c) = chars.next() {
        if block_depth > 0 {
            if c == '/' && chars.peek() == Some(&'*') {
                chars.next();
                block_depth += 1;
            } else if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                block_depth -= 1;
                if block_depth == 0 {
                    out.push(' ');
                }
            } else if c == '\n' {
                out.push('\n');
            }
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for next in chars.by_ref() {
                if next == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            block_depth = 1;
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_workgroup_size_x(wgsl: &str) -> u32 {
    let stripped = strip_wgsl_comments(wgsl);
    let Some(start) = stripped.find("@workgroup_size(") else {
        return 64;
    };
    let rest = &stripped[start + "@workgroup_size(".len()..];
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u32>().ok().filter(|&n| n > 0).unwrap_or(64)
}

/// Camera orbit offset applied when [`Scene3D::orbit_controls`] is enabled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitState {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for OrbitState {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
        }
    }
}

/// Standard 64-byte uniform buffer bound at `@group(0) @binding(0)` for custom WGSL shaders.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct WgslUniforms {
    pub time: f32,
    pub width: f32,
    pub height: f32,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub u0: f32,
    pub u1: f32,
    pub u2: f32,
    pub u3: f32,
    pub u4: f32,
    pub u5: f32,
    pub u6: f32,
    pub _pad: [f32; 4],
}

impl WgslUniforms {
    pub fn from_program(
        program: &WgslProgram,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
    ) -> Self {
        Self::from_slice(&program.uniforms, width, height, elapsed_time, mouse_pos)
    }

    pub fn from_slice(
        uniforms: &[(String, f32)],
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
    ) -> Self {
        let u = |i: usize| uniforms.get(i).map(|(_, v)| *v).unwrap_or(0.0);
        Self {
            time: elapsed_time,
            width: width as f32,
            height: height as f32,
            mouse_x: mouse_pos.0,
            mouse_y: mouse_pos.1,
            u0: u(0),
            u1: u(1),
            u2: u(2),
            u3: u(3),
            u4: u(4),
            u5: u(5),
            u6: u(6),
            _pad: [0.0; 4],
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct SceneUniforms {
    view_proj: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    normal_matrix: [[f32; 4]; 4],
    base_color: [f32; 4],
    material: [f32; 4], // x: roughness, y: metalness, z: is_basic, w: time
    camera_pos: [f32; 4],
    ambient_color: [f32; 4],
    dir_light_dirs: [[f32; 4]; MAX_LIGHTS],
    dir_light_colors: [[f32; 4]; MAX_LIGHTS],
    point_light_pos: [[f32; 4]; MAX_LIGHTS],
    point_light_colors: [[f32; 4]; MAX_LIGHTS],
}

const SCENE3D_WGSL: &str = r#"
struct SceneUniforms {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    normal_matrix: mat4x4<f32>,
    base_color: vec4<f32>,
    material: vec4<f32>,
    camera_pos: vec4<f32>,
    ambient_color: vec4<f32>,
    dir_light_dirs: array<vec4<f32>, 4>,
    dir_light_colors: array<vec4<f32>, 4>,
    point_light_pos: array<vec4<f32>, 4>,
    point_light_colors: array<vec4<f32>, 4>,
};

@group(0) @binding(0)
var<uniform> u: SceneUniforms;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    let world = u.model * vec4<f32>(in.position, 1.0);
    out.clip_pos = u.view_proj * world;
    out.world_pos = world.xyz;
    let n = (u.normal_matrix * vec4<f32>(in.normal, 0.0)).xyz;
    out.world_normal = normalize(select(vec3<f32>(0.0, 1.0, 0.0), n, length(n) > 1e-5));
    out.uv = in.uv;
    return out;
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    if (u.material.z > 0.5) {
        return u.base_color;
    }

    let albedo = u.base_color.rgb;
    let roughness = clamp(u.material.x, 0.04, 1.0);
    let metalness = clamp(u.material.y, 0.0, 1.0);
    let shininess = mix(128.0, 4.0, roughness * roughness);
    let f0 = mix(vec3<f32>(0.04), albedo, metalness);
    let diffuse_base = albedo * (1.0 - metalness);

    let raw_n = normalize(in.world_normal);
    let n = select(-raw_n, raw_n, is_front);
    let v = normalize(u.camera_pos.xyz - in.world_pos);
    let ndotv = max(dot(n, v), 0.0);

    var lit = albedo * u.ambient_color.rgb * mix(1.0, 0.45, metalness);

    for (var i = 0u; i < 4u; i = i + 1u) {
        let dir_entry = u.dir_light_dirs[i];
        if (dir_entry.w > 0.5) {
            let l = normalize(dir_entry.xyz);
            let h = normalize(l + v);
            let ndotl = max(dot(n, l), 0.0);
            let ndoth = max(dot(n, h), 0.0);
            let spec_pow = pow(ndoth, shininess);
            let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(v, h), 0.0), 5.0);
            let spec_scale = mix(0.65, 0.08, roughness);
            let radiance = u.dir_light_colors[i].rgb;
            lit += (diffuse_base * ndotl + fresnel * spec_pow * spec_scale * ndotl) * radiance;
        }
    }

    for (var i = 0u; i < 4u; i = i + 1u) {
        let pos_entry = u.point_light_pos[i];
        if (pos_entry.w > 0.5) {
            let to_light = pos_entry.xyz - in.world_pos;
            let dist = length(to_light);
            let l = to_light / max(dist, 0.001);
            let h = normalize(l + v);
            let atten = 1.0 / (1.0 + 0.09 * dist + 0.032 * dist * dist);
            let ndotl = max(dot(n, l), 0.0);
            let ndoth = max(dot(n, h), 0.0);
            let spec_pow = pow(ndoth, shininess);
            let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(v, h), 0.0), 5.0);
            let spec_scale = mix(0.65, 0.08, roughness);
            let radiance = u.point_light_colors[i].rgb * atten;
            lit += (diffuse_base * ndotl + fresnel * spec_pow * spec_scale * ndotl) * radiance;
        }
    }

    // Subtle Fresnel rim highlight for crisp PBR-like silhouettes.
    let rim = pow(1.0 - ndotv, 3.5) * mix(0.16, 0.42, metalness) * (1.0 - roughness * 0.5);
    lit += mix(vec3<f32>(0.85, 0.92, 1.0), albedo, metalness) * rim;

    let final_rgb = clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(final_rgb, u.base_color.a);
}
"#;

struct FlattenedLights {
    ambient: Vec3,
    dir_lights: [(Vec3, Vec3); MAX_LIGHTS], // (dir_to_light, color * intensity)
    dir_count: usize,
    point_lights: [(Vec3, Vec3); MAX_LIGHTS], // (world_pos, color * intensity)
    point_count: usize,
}

impl FlattenedLights {
    fn new() -> Self {
        Self {
            ambient: Vec3::ZERO,
            dir_lights: [(Vec3::ZERO, Vec3::ZERO); MAX_LIGHTS],
            dir_count: 0,
            point_lights: [(Vec3::ZERO, Vec3::ZERO); MAX_LIGHTS],
            point_count: 0,
        }
    }

    fn dir_lights(&self) -> &[(Vec3, Vec3)] {
        &self.dir_lights[..self.dir_count]
    }

    fn point_lights(&self) -> &[(Vec3, Vec3)] {
        &self.point_lights[..self.point_count]
    }

    fn is_unlit(&self) -> bool {
        self.ambient.length_squared() < 1e-6 && self.dir_count == 0 && self.point_count == 0
    }

    fn push_dir_light(&mut self, dir: Vec3, color: Vec3) {
        if self.dir_count < MAX_LIGHTS {
            self.dir_lights[self.dir_count] = (dir, color);
            self.dir_count += 1;
        }
    }

    fn push_point_light(&mut self, pos: Vec3, color: Vec3) {
        if self.point_count < MAX_LIGHTS {
            self.point_lights[self.point_count] = (pos, color);
            self.point_count += 1;
        }
    }
}

#[derive(Clone)]
enum FlatMaterial {
    Standard {
        color: Color,
        roughness: f32,
        metalness: f32,
        wireframe: bool,
    },
    Basic {
        color: Color,
        wireframe: bool,
    },
    Shader {
        wgsl: String,
        uniforms: Vec<(String, f32)>,
    },
}

struct FlatMesh {
    geometry: Geometry3D,
    material: FlatMaterial,
    model: Mat4,
    normal_matrix: Mat4,
}

fn color_to_rgb_vec3(color: Color) -> Vec3 {
    Vec3::new(
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0,
    )
}

fn color_to_rgba_array(color: Color) -> [f32; 4] {
    [
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0,
        color.a as f32 / 255.0,
    ]
}

fn flatten_scene(
    nodes: &[SceneObject],
    parent_model: Mat4,
    elapsed_time: f32,
    lights: &mut FlattenedLights,
    meshes: &mut Vec<FlatMesh>,
) {
    for node in nodes {
        match node {
            SceneObject::AmbientLight { color, intensity } => {
                lights.ambient += color_to_rgb_vec3(*color) * (*intensity).max(0.0);
            }
            SceneObject::DirectionalLight {
                color,
                intensity,
                position,
            } => {
                let world_pos = parent_model.transform_point3(Vec3::from(*position));
                let dir = if world_pos.length_squared() > 1e-6 {
                    world_pos.normalize()
                } else {
                    Vec3::new(0.4, 0.8, 0.5).normalize()
                };
                lights.push_dir_light(dir, color_to_rgb_vec3(*color) * (*intensity).max(0.0));
            }
            SceneObject::PointLight {
                color,
                intensity,
                position,
            } => {
                let world_pos = parent_model.transform_point3(Vec3::from(*position));
                lights
                    .push_point_light(world_pos, color_to_rgb_vec3(*color) * (*intensity).max(0.0));
            }
            SceneObject::Mesh {
                geometry,
                material,
                position,
                rotation,
                scale,
                spin,
            } => {
                let local = Mat4::from_translation(Vec3::from(*position))
                    * Mat4::from_euler(
                        EulerRot::XYZ,
                        rotation[0] + spin[0] * elapsed_time,
                        rotation[1] + spin[1] * elapsed_time,
                        rotation[2] + spin[2] * elapsed_time,
                    )
                    * Mat4::from_scale(Vec3::from(*scale));
                let model = parent_model * local;
                let normal_matrix = if model.determinant().abs() > 1e-8 {
                    Mat4::from_mat3(Mat3::from_mat4(model).inverse().transpose())
                } else {
                    Mat4::IDENTITY
                };
                let flat_material = match material {
                    Material3D::Standard {
                        color,
                        roughness,
                        metalness,
                        wireframe,
                    } => FlatMaterial::Standard {
                        color: *color,
                        roughness: *roughness,
                        metalness: *metalness,
                        wireframe: *wireframe,
                    },
                    Material3D::Basic { color, wireframe } => FlatMaterial::Basic {
                        color: *color,
                        wireframe: *wireframe,
                    },
                    Material3D::Shader { wgsl, uniforms } => FlatMaterial::Shader {
                        wgsl: wgsl.clone(),
                        uniforms: uniforms.clone(),
                    },
                };
                meshes.push(FlatMesh {
                    geometry: geometry.clone(),
                    material: flat_material,
                    model,
                    normal_matrix,
                });
            }
            SceneObject::Group {
                position,
                rotation,
                scale,
                children,
            } => {
                let local = Mat4::from_translation(Vec3::from(*position))
                    * Mat4::from_euler(EulerRot::XYZ, rotation[0], rotation[1], rotation[2])
                    * Mat4::from_scale(Vec3::from(*scale));
                flatten_scene(children, parent_model * local, elapsed_time, lights, meshes);
            }
        }
    }
}

fn compute_camera_matrices(
    camera: &Camera3D,
    orbit: OrbitState,
    orbit_controls: bool,
    aspect: f32,
) -> (Vec3, Mat4) {
    let target = Vec3::from(camera.target);
    let base_pos = Vec3::from(camera.position);
    let eye = if orbit_controls {
        let offset = base_pos - target;
        let base_dist = offset.length().max(0.1);
        let base_pitch = (offset.y / base_dist).clamp(-1.0, 1.0).asin();
        let base_yaw = offset.x.atan2(offset.z);
        let yaw = base_yaw + orbit.yaw;
        let pitch = (base_pitch + orbit.pitch).clamp(-1.45, 1.45);
        let dist = (base_dist * orbit.zoom.clamp(0.2, 5.0)).max(0.1);
        target
            + Vec3::new(
                pitch.cos() * yaw.sin(),
                pitch.sin(),
                pitch.cos() * yaw.cos(),
            ) * dist
    } else {
        base_pos
    };

    let view = Mat4::look_at_rh(eye, target, Vec3::Y);
    let proj = Mat4::perspective_rh(
        camera.fov_deg.clamp(5.0, 150.0).to_radians(),
        aspect.max(0.01),
        0.1,
        1000.0,
    );
    (eye, proj * view)
}

fn hash_str(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

fn hash_pipeline_key(wgsl: &str, vertex_entry: &str, fragment_entry: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    wgsl.hash(&mut hasher);
    vertex_entry.hash(&mut hasher);
    fragment_entry.hash(&mut hasher);
    hasher.finish()
}

fn hash_geometry(geometry: &Geometry3D, wireframe: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    wireframe.hash(&mut hasher);
    match geometry {
        Geometry3D::Box {
            width,
            height,
            depth,
        } => {
            0u8.hash(&mut hasher);
            width.to_bits().hash(&mut hasher);
            height.to_bits().hash(&mut hasher);
            depth.to_bits().hash(&mut hasher);
        }
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => {
            1u8.hash(&mut hasher);
            radius.to_bits().hash(&mut hasher);
            width_segments.hash(&mut hasher);
            height_segments.hash(&mut hasher);
        }
        Geometry3D::Plane { width, height } => {
            2u8.hash(&mut hasher);
            width.to_bits().hash(&mut hasher);
            height.to_bits().hash(&mut hasher);
        }
        Geometry3D::Torus {
            radius,
            tube,
            radial_segments,
            tubular_segments,
        } => {
            3u8.hash(&mut hasher);
            radius.to_bits().hash(&mut hasher);
            tube.to_bits().hash(&mut hasher);
            radial_segments.hash(&mut hasher);
            tubular_segments.hash(&mut hasher);
        }
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => {
            4u8.hash(&mut hasher);
            radius_top.to_bits().hash(&mut hasher);
            radius_bottom.to_bits().hash(&mut hasher);
            height.to_bits().hash(&mut hasher);
            radial_segments.hash(&mut hasher);
        }
    }
    hasher.finish()
}

const ERROR_PATTERN_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(pos[idx], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let stripe = (u32(pos.x + pos.y) / 12u) % 2u == 0u;
    let col = select(vec3<f32>(0.118, 0.078, 0.137), vec3<f32>(0.706, 0.137, 0.294), stripe);
    return vec4<f32>(col, 1.0);
}
"#;

const MAX_CACHED_MESHES: usize = 256;
const MAX_CACHED_PIPELINES: usize = 128;
const MAX_COMPUTE_PIPELINES: usize = 64;
const MAX_OFFSCREEN_TARGETS: usize = 8;

/// Evict the oldest entries strictly older than `current_frame` down to `target_len`.
/// Entries touched during `current_frame` are never evicted so earlier draws/targets
/// in the same frame stay valid.
fn evict_lru_before_frame<K: Eq + Hash + Clone, V>(
    map: &mut HashMap<K, V>,
    max_entries: usize,
    target_len: usize,
    current_frame: u64,
    last_used: impl Fn(&V) -> u64,
) {
    if map.len() < max_entries {
        return;
    }
    let to_remove = map.len().saturating_sub(target_len);
    if to_remove == 0 {
        return;
    }
    let keys_to_remove: Vec<K> = {
        let mut candidates: Vec<(u64, &K)> = map
            .iter()
            .filter_map(|(k, v)| {
                let used = last_used(v);
                (used < current_frame).then_some((used, k))
            })
            .collect();
        candidates.sort_unstable_by_key(|(used, _)| *used);
        candidates
            .into_iter()
            .take(to_remove)
            .map(|(_, k)| k.clone())
            .collect()
    };
    for key in keys_to_remove {
        map.remove(&key);
    }
}

struct CachedMeshBuffers {
    vertex_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    index_count: u32,
    last_used_frame: u64,
}

struct CachedWgslPipeline {
    result: Result<wgpu::RenderPipeline, String>,
    last_used_frame: u64,
}

struct CachedMeshShaderPipeline {
    pipeline: Option<wgpu::RenderPipeline>,
    last_used_frame: u64,
}

struct CachedComputePipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    last_used: u64,
}

#[derive(Default)]
struct ComputePipelineCache {
    entries: HashMap<(u64, String), CachedComputePipeline>,
    use_counter: u64,
}

struct CachedOffscreenTargets {
    targets: OffscreenTargets,
    last_used_frame: u64,
}

struct OffscreenTargets {
    width: u32,
    height: u32,
    aligned_bytes_per_row: u32,
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    staging_buf: wgpu::Buffer,
}

impl OffscreenTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let unaligned_bpr = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let aligned_bytes_per_row = unaligned_bpr.div_ceil(align) * align;

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rusty-gpu-color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rusty-gpu-depth"),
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

        let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-gpu-staging"),
            size: aligned_bytes_per_row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            width: w,
            height: h,
            aligned_bytes_per_row,
            color_tex,
            color_view,
            depth_view,
            staging_buf,
        }
    }
}

#[derive(Clone, Copy)]
enum PipelineKind {
    Solid,
    DoubleSided,
    Wireframe,
    CustomShader(u64),
}

struct PreparedDraw {
    mesh_key: u64,
    pipeline: PipelineKind,
    uniform_offset: u32,
    custom_uniforms: Option<WgslUniforms>,
    custom_offset: Option<u32>,
}

pub(crate) struct WgpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: GpuAdapterInfo,
    scene_bgl: wgpu::BindGroupLayout,
    scene_solid_pipeline: wgpu::RenderPipeline,
    scene_double_sided_pipeline: wgpu::RenderPipeline,
    scene_wireframe_pipeline: wgpu::RenderPipeline,
    scene_uniform_stride: u64,
    scene_uniform_buf: wgpu::Buffer,
    scene_uniform_capacity: usize,
    scene_uniform_bump: usize,
    scene_bind_group: wgpu::BindGroup,
    wgsl_bgl: wgpu::BindGroupLayout,
    wgsl_pipeline_layout: wgpu::PipelineLayout,
    wgsl_uniform_stride: u64,
    wgsl_uniform_capacity: usize,
    wgsl_uniform_bump: usize,
    wgsl_uniform_buf: wgpu::Buffer,
    wgsl_bind_group: wgpu::BindGroup,
    wgsl_pipelines: HashMap<u64, CachedWgslPipeline>,
    mesh_shader_pipelines: HashMap<u64, CachedMeshShaderPipeline>,
    compute_pipelines: Mutex<ComputePipelineCache>,
    mesh_buffers: HashMap<u64, CachedMeshBuffers>,
    error_pipeline: wgpu::RenderPipeline,
    offscreen_targets: HashMap<(u32, u32), CachedOffscreenTargets>,
    frame_counter: u64,
    scratch_meshes: Vec<FlatMesh>,
    scratch_prepared: Vec<PreparedDraw>,
    scratch_uniform_bytes: Vec<u8>,
    scratch_wgsl_uniform_bytes: Vec<u8>,
}

impl WgpuContext {
    pub(crate) fn init_with_instance_and_surface(
        instance: &wgpu::Instance,
        compatible_surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<(Self, wgpu::Adapter), String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface,
                force_fallback_adapter: false,
            }))
        })
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface,
                force_fallback_adapter: true,
            }))
        })
        .ok_or_else(|| "no compatible wgpu adapter found".to_string())?;

        let adapter_info = GpuAdapterInfo::from_wgpu(adapter.get_info());

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("rusty-runtime-gpu"),
                required_features: wgpu::Features::empty(),
                required_limits:
                    wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .map_err(|err| format!("request_device failed for {}: {err}", adapter_info.name))?;

        let scene_uniform_size = std::mem::size_of::<SceneUniforms>() as u64;
        let min_align = device.limits().min_uniform_buffer_offset_alignment.max(1) as u64;
        let scene_uniform_stride = scene_uniform_size.div_ceil(min_align) * min_align;

        let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rusty-scene-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(scene_uniform_size),
                },
                count: None,
            }],
        });

        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rusty-scene-layout"),
            bind_group_layouts: &[&scene_bgl],
            push_constant_ranges: &[],
        });

        let scene_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rusty-scene3d-wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SCENE3D_WGSL)),
        });

        let scene_solid_pipeline = create_scene_pipeline(
            &device,
            &scene_layout,
            &scene_shader,
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
            "rusty-scene-solid",
        );
        let scene_double_sided_pipeline = create_scene_pipeline(
            &device,
            &scene_layout,
            &scene_shader,
            wgpu::PrimitiveTopology::TriangleList,
            None,
            "rusty-scene-double-sided",
        );
        let scene_wireframe_pipeline = create_scene_pipeline(
            &device,
            &scene_layout,
            &scene_shader,
            wgpu::PrimitiveTopology::LineList,
            None,
            "rusty-scene-wireframe",
        );

        let initial_cap = 16usize;
        let scene_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-scene-uniforms"),
            size: scene_uniform_stride * initial_cap as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-scene-bg"),
            layout: &scene_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &scene_uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(scene_uniform_size),
                }),
            }],
        });

        let wgsl_uniform_size = std::mem::size_of::<WgslUniforms>() as u64;
        let wgsl_uniform_stride = wgsl_uniform_size.div_ceil(min_align) * min_align;

        let wgsl_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rusty-wgsl-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(wgsl_uniform_size),
                },
                count: None,
            }],
        });
        let wgsl_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rusty-wgsl-layout"),
            bind_group_layouts: &[&wgsl_bgl],
            push_constant_ranges: &[],
        });
        let wgsl_uniform_capacity = initial_cap;
        let wgsl_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-wgsl-uniforms"),
            size: wgsl_uniform_stride * wgsl_uniform_capacity as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let wgsl_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-wgsl-bg"),
            layout: &wgsl_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &wgsl_uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(wgsl_uniform_size),
                }),
            }],
        });

        let error_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rusty-error-pattern-wgsl"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(ERROR_PATTERN_WGSL)),
        });
        let error_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rusty-error-layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });
        let error_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rusty-error-pipeline"),
            layout: Some(&error_layout),
            vertex: wgpu::VertexState {
                module: &error_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &error_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Ok((
            Self {
                device,
                queue,
                adapter_info,
                scene_bgl,
                scene_solid_pipeline,
                scene_double_sided_pipeline,
                scene_wireframe_pipeline,
                scene_uniform_stride,
                scene_uniform_buf,
                scene_uniform_capacity: initial_cap,
                scene_uniform_bump: 0,
                scene_bind_group,
                wgsl_bgl,
                wgsl_pipeline_layout,
                wgsl_uniform_stride,
                wgsl_uniform_capacity,
                wgsl_uniform_bump: 0,
                wgsl_uniform_buf,
                wgsl_bind_group,
                wgsl_pipelines: HashMap::new(),
                mesh_shader_pipelines: HashMap::new(),
                compute_pipelines: Mutex::new(ComputePipelineCache::default()),
                mesh_buffers: HashMap::new(),
                error_pipeline,
                offscreen_targets: HashMap::new(),
                frame_counter: 0,
                scratch_meshes: Vec::new(),
                scratch_prepared: Vec::new(),
                scratch_uniform_bytes: Vec::new(),
                scratch_wgsl_uniform_bytes: Vec::new(),
            },
            adapter,
        ))
    }

    fn try_init() -> Option<Self> {
        let backends = configured_backends();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        match Self::init_with_instance_and_surface(&instance, None) {
            Ok((ctx, _)) => Some(ctx),
            Err(err) => {
                if std::env::var_os("RUSTY_GPU_DEBUG").is_some() {
                    eprintln!("[rusty-gpu] headless wgpu init failed: {err}");
                }
                None
            }
        }
    }

    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub(crate) fn adapter_info(&self) -> &GpuAdapterInfo {
        &self.adapter_info
    }

    fn get_or_create_mesh_buffers(
        &mut self,
        geometry: &Geometry3D,
        wireframe: bool,
    ) -> Option<u64> {
        let key = hash_geometry(geometry, wireframe);
        if let Some(entry) = self.mesh_buffers.get_mut(&key) {
            entry.last_used_frame = self.frame_counter;
            return Some(key);
        }
        let (verts, tri_indices) = build_mesh(geometry);
        let indices = if wireframe {
            wireframe_indices(&tri_indices)
        } else {
            tri_indices
        };
        if indices.is_empty() {
            return None;
        }
        evict_lru_before_frame(
            &mut self.mesh_buffers,
            MAX_CACHED_MESHES,
            (MAX_CACHED_MESHES * 3 / 4).max(1),
            self.frame_counter,
            |entry| entry.last_used_frame,
        );
        let vertex_buf = wgpu::util::DeviceExt::create_buffer_init(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("rusty-mesh-vb"),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX,
            },
        );
        let index_buf = wgpu::util::DeviceExt::create_buffer_init(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("rusty-mesh-ib"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            },
        );
        self.mesh_buffers.insert(
            key,
            CachedMeshBuffers {
                vertex_buf,
                index_buf,
                index_count: indices.len() as u32,
                last_used_frame: self.frame_counter,
            },
        );
        Some(key)
    }

    fn ensure_offscreen_targets(&mut self, width: u32, height: u32) -> (u32, u32) {
        let key = (width.max(1), height.max(1));
        if let Some(entry) = self.offscreen_targets.get_mut(&key) {
            entry.last_used_frame = self.frame_counter;
            return key;
        }
        evict_lru_before_frame(
            &mut self.offscreen_targets,
            MAX_OFFSCREEN_TARGETS,
            MAX_OFFSCREEN_TARGETS.saturating_sub(1).max(1),
            self.frame_counter,
            |entry| entry.last_used_frame,
        );
        self.offscreen_targets.insert(
            key,
            CachedOffscreenTargets {
                targets: OffscreenTargets::new(&self.device, key.0, key.1),
                last_used_frame: self.frame_counter,
            },
        );
        key
    }

    /// Advance the frame counter and reset per-frame uniform bump allocators. Must be
    /// called once before recording any GPU viewports into a frame's command encoder.
    pub(crate) fn begin_frame(&mut self) {
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.scene_uniform_bump = 0;
        self.wgsl_uniform_bump = 0;
    }

    fn ensure_scene_uniform_capacity(&mut self, slot_count: usize) {
        if slot_count <= self.scene_uniform_capacity {
            return;
        }
        let new_cap = slot_count.next_power_of_two().max(16);
        let scene_uniform_size = std::mem::size_of::<SceneUniforms>() as u64;
        self.scene_uniform_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-scene-uniforms"),
            size: self.scene_uniform_stride * new_cap as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.scene_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-scene-bg"),
            layout: &self.scene_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.scene_uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(scene_uniform_size),
                }),
            }],
        });
        self.scene_uniform_capacity = new_cap;
    }

    /// Reserve `count` contiguous scene uniform slots and return the first slot index.
    fn alloc_scene_uniform_slots(&mut self, count: usize) -> usize {
        let start = self.scene_uniform_bump;
        self.scene_uniform_bump += count;
        self.ensure_scene_uniform_capacity(self.scene_uniform_bump);
        start
    }

    fn ensure_wgsl_uniform_capacity(&mut self, slot_count: usize) {
        if slot_count <= self.wgsl_uniform_capacity {
            return;
        }
        let new_cap = slot_count.next_power_of_two().max(16);
        let wgsl_uniform_size = std::mem::size_of::<WgslUniforms>() as u64;
        self.wgsl_uniform_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-wgsl-uniforms"),
            size: self.wgsl_uniform_stride * new_cap as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.wgsl_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-wgsl-bg"),
            layout: &self.wgsl_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.wgsl_uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(wgsl_uniform_size),
                }),
            }],
        });
        self.wgsl_uniform_capacity = new_cap;
    }

    /// Reserve `count` contiguous WGSL uniform slots and return the first slot index.
    fn alloc_wgsl_uniform_slots(&mut self, count: usize) -> usize {
        let start = self.wgsl_uniform_bump;
        self.wgsl_uniform_bump += count;
        self.ensure_wgsl_uniform_capacity(self.wgsl_uniform_bump);
        start
    }

    fn validate_wgsl(&self, wgsl: &str) -> Result<(), String> {
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("rusty-validate-wgsl"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
            });
        match pollster::block_on(self.device.pop_error_scope()) {
            Some(err) => Err(err.to_string()),
            None => Ok(()),
        }
    }

    fn run_wgsl_compute(
        &self,
        wgsl: &str,
        entry_point: &str,
        input: &[f32],
    ) -> Result<Vec<f32>, String> {
        if input.is_empty() {
            self.validate_wgsl(wgsl)?;
            return Ok(Vec::new());
        }
        let entry = if entry_point.is_empty() {
            "main"
        } else {
            entry_point
        };

        let cache_key = (hash_str(wgsl), entry.to_string());
        let cached = {
            let mut cache = self
                .compute_pipelines
                .lock()
                .expect("compute pipeline cache mutex poisoned");
            cache.use_counter = cache.use_counter.wrapping_add(1);
            let stamp = cache.use_counter;
            cache.entries.get_mut(&cache_key).map(|entry| {
                entry.last_used = stamp;
                (entry.pipeline.clone(), entry.bind_group_layout.clone())
            })
        };

        let (pipeline, bgl) = if let Some(pair) = cached {
            pair
        } else {
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("rusty-compute-wgsl"),
                    source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
                });
            if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
                return Err(err.to_string());
            }

            let bgl = self
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("rusty-compute-bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });
            let layout = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("rusty-compute-layout"),
                    bind_group_layouts: &[&bgl],
                    push_constant_ranges: &[],
                });

            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let pipeline = self
                .device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("rusty-compute-pipeline"),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    cache: None,
                });
            if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
                return Err(err.to_string());
            }

            let mut cache = self
                .compute_pipelines
                .lock()
                .expect("compute pipeline cache mutex poisoned");
            let stamp = cache.use_counter;
            if !cache.entries.contains_key(&cache_key) {
                evict_lru_before_frame(
                    &mut cache.entries,
                    MAX_COMPUTE_PIPELINES,
                    (MAX_COMPUTE_PIPELINES * 3 / 4).max(1),
                    stamp,
                    |e| e.last_used,
                );
                cache.entries.insert(
                    cache_key,
                    CachedComputePipeline {
                        pipeline: pipeline.clone(),
                        bind_group_layout: bgl.clone(),
                        last_used: stamp,
                    },
                );
            }
            (pipeline, bgl)
        };

        let byte_size = std::mem::size_of_val(input) as u64;
        let storage_buf = wgpu::util::DeviceExt::create_buffer_init(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("rusty-compute-storage"),
                contents: bytemuck::cast_slice(input),
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            },
        );
        let staging_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rusty-compute-staging"),
            size: byte_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rusty-compute-bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: storage_buf.as_entire_binding(),
            }],
        });

        let wg_x = parse_workgroup_size_x(wgsl);
        let dispatch_x = (input.len() as u32).div_ceil(wg_x).max(1);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rusty-compute-encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rusty-compute-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(dispatch_x, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&storage_buf, 0, &staging_buf, 0, byte_size);
        self.queue.submit(Some(encoder.finish()));

        let slice = staging_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        match rx.recv() {
            Ok(Ok(())) => {
                let data = slice.get_mapped_range();
                let output = bytemuck::cast_slice::<u8, f32>(&data).to_vec();
                drop(data);
                staging_buf.unmap();
                Ok(output)
            }
            Ok(Err(err)) => Err(format!("failed to map compute readback buffer: {err}")),
            Err(err) => Err(format!("compute readback channel closed: {err}")),
        }
    }

    fn get_or_compile_wgsl_pipeline(&mut self, program: &WgslProgram) -> Result<u64, String> {
        let vs_entry = if program.vertex_entry.is_empty() {
            "vs_main"
        } else {
            program.vertex_entry.as_str()
        };
        let fs_entry = if program.fragment_entry.is_empty() {
            "fs_main"
        } else {
            program.fragment_entry.as_str()
        };
        let key = hash_pipeline_key(&program.wgsl, vs_entry, fs_entry);
        if let Some(cached) = self.wgsl_pipelines.get_mut(&key) {
            cached.last_used_frame = self.frame_counter;
            return match &cached.result {
                Ok(_) => Ok(key),
                Err(e) => Err(e.clone()),
            };
        }

        evict_lru_before_frame(
            &mut self.wgsl_pipelines,
            MAX_CACHED_PIPELINES,
            (MAX_CACHED_PIPELINES * 3 / 4).max(1),
            self.frame_counter,
            |entry| entry.last_used_frame,
        );

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("rusty-custom-wgsl"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(&program.wgsl)),
            });
        if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
            let msg = err.to_string();
            self.wgsl_pipelines.insert(
                key,
                CachedWgslPipeline {
                    result: Err(msg.clone()),
                    last_used_frame: self.frame_counter,
                },
            );
            return Err(msg);
        }

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rusty-custom-wgsl-pipeline"),
                layout: Some(&self.wgsl_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs_entry),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs_entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        // Fullscreen WGSL passes write straight RGBA onto a freshly cleared
                        // transparent target so alpha compositing happens once in the presenter.
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
            let msg = err.to_string();
            self.wgsl_pipelines.insert(
                key,
                CachedWgslPipeline {
                    result: Err(msg.clone()),
                    last_used_frame: self.frame_counter,
                },
            );
            return Err(msg);
        }

        self.wgsl_pipelines.insert(
            key,
            CachedWgslPipeline {
                result: Ok(pipeline),
                last_used_frame: self.frame_counter,
            },
        );
        Ok(key)
    }

    fn get_or_compile_mesh_shader_pipeline(&mut self, wgsl: &str) -> Option<u64> {
        let key = hash_pipeline_key(wgsl, "mesh_vs_main", "mesh_fs_main");
        if let Some(cached) = self.mesh_shader_pipelines.get_mut(&key) {
            cached.last_used_frame = self.frame_counter;
            return cached.pipeline.as_ref().map(|_| key);
        }

        evict_lru_before_frame(
            &mut self.mesh_shader_pipelines,
            MAX_CACHED_PIPELINES,
            (MAX_CACHED_PIPELINES * 3 / 4).max(1),
            self.frame_counter,
            |entry| entry.last_used_frame,
        );

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("rusty-mesh-custom-wgsl"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
            });
        if pollster::block_on(self.device.pop_error_scope()).is_some() {
            self.mesh_shader_pipelines.insert(
                key,
                CachedMeshShaderPipeline {
                    pipeline: None,
                    last_used_frame: self.frame_counter,
                },
            );
            return None;
        }

        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rusty-mesh-custom-pipeline"),
                layout: Some(&self.wgsl_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    buffers: &[vertex3d_layout()],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Back),
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        if pollster::block_on(self.device.pop_error_scope()).is_some() {
            self.mesh_shader_pipelines.insert(
                key,
                CachedMeshShaderPipeline {
                    pipeline: None,
                    last_used_frame: self.frame_counter,
                },
            );
            return None;
        }

        self.mesh_shader_pipelines.insert(
            key,
            CachedMeshShaderPipeline {
                pipeline: Some(pipeline),
                last_used_frame: self.frame_counter,
            },
        );
        Some(key)
    }

    fn readback_targets(&self, key: (u32, u32)) -> Vec<u8> {
        let targets = &self
            .offscreen_targets
            .get(&key)
            .expect("targets must exist")
            .targets;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rusty-gpu-readback-encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &targets.color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &targets.staging_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(targets.aligned_bytes_per_row),
                    rows_per_image: Some(targets.height),
                },
            },
            wgpu::Extent3d {
                width: targets.width,
                height: targets.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = targets.staging_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        let mapped = rx.recv().ok().and_then(Result::ok).is_some();

        let tight_bpr = (targets.width * 4) as usize;
        let aligned_bpr = targets.aligned_bytes_per_row as usize;
        let mut out = vec![0u8; tight_bpr * targets.height as usize];
        if mapped {
            let data = slice.get_mapped_range();
            for row in 0..targets.height as usize {
                let src_start = row * aligned_bpr;
                let dst_start = row * tight_bpr;
                out[dst_start..dst_start + tight_bpr]
                    .copy_from_slice(&data[src_start..src_start + tight_bpr]);
            }
            drop(data);
            targets.staging_buf.unmap();
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_scene_3d_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        scene: &Scene3D,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
        orbit: OrbitState,
    ) {
        let w = width.max(1);
        let h = height.max(1);
        let mut lights = FlattenedLights::new();
        let mut meshes = std::mem::take(&mut self.scratch_meshes);
        meshes.clear();
        flatten_scene(
            &scene.nodes,
            Mat4::IDENTITY,
            elapsed_time,
            &mut lights,
            &mut meshes,
        );

        // Provide a soft fill only when a scene specifies no lights at all.
        if lights.is_unlit() {
            lights.ambient = Vec3::splat(0.25);
            lights.push_dir_light(Vec3::new(0.4, 0.8, 0.6).normalize(), Vec3::splat(0.9));
        }

        let (camera_pos, view_proj) = compute_camera_matrices(
            &scene.camera,
            orbit,
            scene.orbit_controls,
            w as f32 / h as f32,
        );

        let mut prepared = std::mem::take(&mut self.scratch_prepared);
        prepared.clear();
        let stride = self.scene_uniform_stride as usize;
        let mut uniform_bytes = std::mem::take(&mut self.scratch_uniform_bytes);
        uniform_bytes.clear();

        let mut dir_light_dirs = [[0.0f32; 4]; MAX_LIGHTS];
        let mut dir_light_colors = [[0.0f32; 4]; MAX_LIGHTS];
        for (i, (dir, col)) in lights.dir_lights().iter().enumerate() {
            dir_light_dirs[i] = [dir.x, dir.y, dir.z, 1.0];
            dir_light_colors[i] = [col.x, col.y, col.z, 1.0];
        }
        let mut point_light_pos = [[0.0f32; 4]; MAX_LIGHTS];
        let mut point_light_colors = [[0.0f32; 4]; MAX_LIGHTS];
        for (i, (pos, col)) in lights.point_lights().iter().enumerate() {
            point_light_pos[i] = [pos.x, pos.y, pos.z, 1.0];
            point_light_colors[i] = [col.x, col.y, col.z, 1.0];
        }

        for mesh in meshes.iter() {
            let is_plane = matches!(mesh.geometry, Geometry3D::Plane { .. });
            let (base_color, roughness, metalness, is_basic, wireframe, pipeline, custom_uniforms) =
                match &mesh.material {
                    FlatMaterial::Standard {
                        color,
                        roughness,
                        metalness,
                        wireframe,
                    } => (
                        color_to_rgba_array(*color),
                        *roughness,
                        *metalness,
                        0.0,
                        *wireframe,
                        if *wireframe {
                            PipelineKind::Wireframe
                        } else if is_plane {
                            PipelineKind::DoubleSided
                        } else {
                            PipelineKind::Solid
                        },
                        None,
                    ),
                    FlatMaterial::Basic { color, wireframe } => (
                        color_to_rgba_array(*color),
                        1.0,
                        0.0,
                        1.0,
                        *wireframe,
                        if *wireframe {
                            PipelineKind::Wireframe
                        } else if is_plane {
                            PipelineKind::DoubleSided
                        } else {
                            PipelineKind::Solid
                        },
                        None,
                    ),
                    FlatMaterial::Shader { wgsl, uniforms } => {
                        if let Some(key) = self.get_or_compile_mesh_shader_pipeline(wgsl) {
                            (
                                [1.0, 1.0, 1.0, 1.0],
                                0.5,
                                0.0,
                                0.0,
                                false,
                                PipelineKind::CustomShader(key),
                                Some(WgslUniforms::from_slice(
                                    uniforms,
                                    w,
                                    h,
                                    elapsed_time,
                                    mouse_pos,
                                )),
                            )
                        } else {
                            // Graceful fallback if custom mesh WGSL fails validation.
                            (
                                [0.65, 0.35, 0.85, 1.0],
                                0.45,
                                0.2,
                                0.0,
                                false,
                                if is_plane {
                                    PipelineKind::DoubleSided
                                } else {
                                    PipelineKind::Solid
                                },
                                None,
                            )
                        }
                    }
                };

            let Some(mesh_key) = self.get_or_create_mesh_buffers(&mesh.geometry, wireframe) else {
                continue;
            };

            let u = SceneUniforms {
                view_proj: view_proj.to_cols_array_2d(),
                model: mesh.model.to_cols_array_2d(),
                normal_matrix: mesh.normal_matrix.to_cols_array_2d(),
                base_color,
                material: [roughness, metalness, is_basic, elapsed_time],
                camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
                ambient_color: [lights.ambient.x, lights.ambient.y, lights.ambient.z, 1.0],
                dir_light_dirs,
                dir_light_colors,
                point_light_pos,
                point_light_colors,
            };
            let prepared_index = prepared.len();
            let needed = (prepared_index + 1) * stride;
            if uniform_bytes.len() < needed {
                uniform_bytes.resize(needed, 0);
            }
            let off = prepared_index * stride;
            let bytes = bytemuck::bytes_of(&u);
            uniform_bytes[off..off + bytes.len()].copy_from_slice(bytes);

            prepared.push(PreparedDraw {
                mesh_key,
                pipeline,
                uniform_offset: 0,
                custom_uniforms,
                custom_offset: None,
            });
        }

        if !prepared.is_empty() {
            let base_slot = self.alloc_scene_uniform_slots(prepared.len());
            let base_byte = base_slot as u64 * self.scene_uniform_stride;
            self.queue.write_buffer(
                &self.scene_uniform_buf,
                base_byte,
                &uniform_bytes[..prepared.len() * stride],
            );
            for (i, draw) in prepared.iter_mut().enumerate() {
                draw.uniform_offset = ((base_slot + i) as u64 * self.scene_uniform_stride) as u32;
            }
        }

        // Custom mesh shader uniforms share the WGSL dynamic-offset uniform pool.
        let custom_count = prepared
            .iter()
            .filter(|d| d.custom_uniforms.is_some())
            .count();
        if custom_count > 0 {
            let base_slot = self.alloc_wgsl_uniform_slots(custom_count);
            let wgsl_stride = self.wgsl_uniform_stride as usize;
            let mut wgsl_bytes = std::mem::take(&mut self.scratch_wgsl_uniform_bytes);
            let total_bytes = custom_count * wgsl_stride;
            if wgsl_bytes.len() < total_bytes {
                wgsl_bytes.resize(total_bytes, 0);
            }
            let mut idx = 0usize;
            for draw in prepared.iter_mut() {
                if let Some(cu) = draw.custom_uniforms {
                    let local_off = idx * wgsl_stride;
                    let bytes = bytemuck::bytes_of(&cu);
                    wgsl_bytes[local_off..local_off + bytes.len()].copy_from_slice(bytes);
                    draw.custom_offset =
                        Some(((base_slot + idx) as u64 * self.wgsl_uniform_stride) as u32);
                    idx += 1;
                }
            }
            self.queue.write_buffer(
                &self.wgsl_uniform_buf,
                base_slot as u64 * self.wgsl_uniform_stride,
                &wgsl_bytes[..total_bytes],
            );
            self.scratch_wgsl_uniform_bytes = wgsl_bytes;
        }

        let bg = scene.background;
        let clear = wgpu::Color {
            r: bg.r as f64 / 255.0,
            g: bg.g as f64 / 255.0,
            b: bg.b as f64 / 255.0,
            a: bg.a as f64 / 255.0,
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rusty-scene3d-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            for draw in prepared.iter() {
                let Some(mesh_buf) = self.mesh_buffers.get(&draw.mesh_key) else {
                    continue;
                };
                match draw.pipeline {
                    PipelineKind::Solid => {
                        pass.set_pipeline(&self.scene_solid_pipeline);
                        pass.set_bind_group(0, &self.scene_bind_group, &[draw.uniform_offset]);
                    }
                    PipelineKind::DoubleSided => {
                        pass.set_pipeline(&self.scene_double_sided_pipeline);
                        pass.set_bind_group(0, &self.scene_bind_group, &[draw.uniform_offset]);
                    }
                    PipelineKind::Wireframe => {
                        pass.set_pipeline(&self.scene_wireframe_pipeline);
                        pass.set_bind_group(0, &self.scene_bind_group, &[draw.uniform_offset]);
                    }
                    PipelineKind::CustomShader(key) => {
                        let pipe = self
                            .mesh_shader_pipelines
                            .get(&key)
                            .and_then(|c| c.pipeline.as_ref());
                        if let (Some(pipe), Some(off)) = (pipe, draw.custom_offset) {
                            pass.set_pipeline(pipe);
                            pass.set_bind_group(0, &self.wgsl_bind_group, &[off]);
                        } else {
                            continue;
                        }
                    }
                }
                pass.set_vertex_buffer(0, mesh_buf.vertex_buf.slice(..));
                pass.set_index_buffer(mesh_buf.index_buf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh_buf.index_count, 0, 0..1);
            }
        }

        self.scratch_meshes = meshes;
        self.scratch_prepared = prepared;
        self.scratch_uniform_bytes = uniform_bytes;
    }

    fn render_scene_3d(
        &mut self,
        scene: &Scene3D,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
        orbit: OrbitState,
    ) -> Vec<u8> {
        self.begin_frame();
        let key = self.ensure_offscreen_targets(width, height);
        // Remove entry temporarily so we can borrow `&mut self` while referencing its views.
        let entry = self
            .offscreen_targets
            .remove(&key)
            .expect("targets just initialized");
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rusty-scene3d-encoder"),
            });
        self.record_scene_3d_to_view(
            &mut encoder,
            &entry.targets.color_view,
            &entry.targets.depth_view,
            scene,
            key.0,
            key.1,
            elapsed_time,
            mouse_pos,
            orbit,
        );
        self.queue.submit(Some(encoder.finish()));
        self.offscreen_targets.insert(key, entry);
        self.readback_targets(key)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_wgsl_program_to_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        program: &WgslProgram,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
    ) {
        let w = width.max(1);
        let h = height.max(1);
        let compiled_key = self.get_or_compile_wgsl_pipeline(program).ok();
        let mut bind_offset = None;
        if compiled_key.is_some() {
            let slot = self.alloc_wgsl_uniform_slots(1);
            let off = (slot as u64 * self.wgsl_uniform_stride) as u32;
            let uniforms = WgslUniforms::from_program(program, w, h, elapsed_time, mouse_pos);
            self.queue.write_buffer(
                &self.wgsl_uniform_buf,
                off as u64,
                bytemuck::bytes_of(&uniforms),
            );
            bind_offset = Some(off);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rusty-wgsl-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            match (
                compiled_key
                    .and_then(|k| self.wgsl_pipelines.get(&k))
                    .map(|c| &c.result),
                bind_offset,
            ) {
                (Some(Ok(pipeline)), Some(off)) => {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.wgsl_bind_group, &[off]);
                    pass.draw(0..3, 0..1);
                }
                _ => {
                    pass.set_pipeline(&self.error_pipeline);
                    pass.draw(0..3, 0..1);
                }
            }
        }
    }

    fn render_wgsl_program(
        &mut self,
        program: &WgslProgram,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
    ) -> Vec<u8> {
        self.begin_frame();
        let w = width.max(1);
        let h = height.max(1);
        if self.get_or_compile_wgsl_pipeline(program).is_err() {
            return render_error_pattern(w, h);
        }
        let key = self.ensure_offscreen_targets(w, h);
        let entry = self
            .offscreen_targets
            .remove(&key)
            .expect("targets just initialized");
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rusty-wgsl-encoder"),
            });
        self.record_wgsl_program_to_view(
            &mut encoder,
            &entry.targets.color_view,
            program,
            key.0,
            key.1,
            elapsed_time,
            mouse_pos,
        );
        self.queue.submit(Some(encoder.finish()));
        self.offscreen_targets.insert(key, entry);
        self.readback_targets(key)
    }
}

fn vertex3d_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex3D>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
        ],
    }
}

fn create_scene_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    topology: wgpu::PrimitiveTopology,
    cull_mode: Option<wgpu::Face>,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[vertex3d_layout()],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology,
            cull_mode,
            front_face: wgpu::FrontFace::Ccw,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less,
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

enum GpuBackend {
    Wgpu(Box<WgpuContext>),
    SoftwareFallback,
}

/// Shared native GPU engine backed by `wgpu` (Metal / Vulkan / DX12) with a deterministic
/// CPU 3D fallback for GPU-less headless environments.
pub struct GpuEngine {
    backend: GpuBackend,
}

impl Default for GpuEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuEngine {
    pub fn new() -> Self {
        let backend = match WgpuContext::try_init() {
            Some(ctx) => GpuBackend::Wgpu(Box::new(ctx)),
            None => GpuBackend::SoftwareFallback,
        };
        Self { backend }
    }

    /// Process-wide lazily initialized [`GpuEngine`] reusing the GPU device and pipelines.
    pub fn global() -> &'static Mutex<GpuEngine> {
        static ENGINE: OnceLock<Mutex<GpuEngine>> = OnceLock::new();
        ENGINE.get_or_init(|| Mutex::new(GpuEngine::new()))
    }

    /// `"wgpu"` when backed by a real GPU/WGPU adapter, else `"software-3d"`.
    pub fn backend_name(&self) -> &'static str {
        match &self.backend {
            GpuBackend::Wgpu(_) => "wgpu",
            GpuBackend::SoftwareFallback => "software-3d",
        }
    }

    /// Detailed metadata for the selected GPU adapter (or software fallback).
    pub fn gpu_adapter_info(&self) -> GpuAdapterInfo {
        match &self.backend {
            GpuBackend::Wgpu(ctx) => ctx.adapter_info.clone(),
            GpuBackend::SoftwareFallback => GpuAdapterInfo::software_fallback(),
        }
    }

    /// Run a native WGSL `@compute` shader reading/writing `data: array<f32>` at `@group(0) @binding(0)`.
    pub fn run_wgsl_compute(
        &self,
        wgsl: &str,
        entry_point: &str,
        input: &[f32],
    ) -> Result<Vec<f32>, String> {
        match &self.backend {
            GpuBackend::Wgpu(ctx) => ctx.run_wgsl_compute(wgsl, entry_point, input),
            GpuBackend::SoftwareFallback => Err(
                "WGSL compute requires a wgpu adapter (no GPU or fallback adapter available)"
                    .to_string(),
            ),
        }
    }

    /// Validate WGSL shader source without crashing the process.
    pub fn validate_wgsl(&self, wgsl: &str) -> Result<(), String> {
        match &self.backend {
            GpuBackend::Wgpu(ctx) => ctx.validate_wgsl(wgsl),
            GpuBackend::SoftwareFallback => {
                if wgsl.trim().is_empty() {
                    Err("WGSL source is empty".to_string())
                } else if !wgsl.contains("fn ") {
                    Err("WGSL source missing function entry point".to_string())
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Render a [`Scene3D`] to tightly packed straight RGBA8 pixels (`width * height * 4`).
    pub fn render_scene_3d(
        &mut self,
        scene: &Scene3D,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
        orbit: OrbitState,
    ) -> Vec<u8> {
        match &mut self.backend {
            GpuBackend::Wgpu(ctx) => {
                ctx.render_scene_3d(scene, width, height, elapsed_time, mouse_pos, orbit)
            }
            GpuBackend::SoftwareFallback => {
                render_scene_3d_software(scene, width, height, elapsed_time, orbit)
            }
        }
    }

    /// Render a fullscreen [`WgslProgram`] to tightly packed straight RGBA8 pixels.
    pub fn render_wgsl_program(
        &mut self,
        program: &WgslProgram,
        width: u32,
        height: u32,
        elapsed_time: f32,
        mouse_pos: (f32, f32),
    ) -> Vec<u8> {
        match &mut self.backend {
            GpuBackend::Wgpu(ctx) => {
                ctx.render_wgsl_program(program, width, height, elapsed_time, mouse_pos)
            }
            GpuBackend::SoftwareFallback => {
                render_wgsl_software(program, width, height, elapsed_time, mouse_pos)
            }
        }
    }
}

fn render_error_pattern(width: u32, height: u32) -> Vec<u8> {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let stripe = ((x + y) / 12) % 2 == 0;
            let idx = (y * w + x) * 4;
            if stripe {
                pixels[idx] = 180;
                pixels[idx + 1] = 35;
                pixels[idx + 2] = 75;
                pixels[idx + 3] = 255;
            } else {
                pixels[idx] = 30;
                pixels[idx + 1] = 20;
                pixels[idx + 2] = 35;
                pixels[idx + 3] = 255;
            }
        }
    }
    pixels
}

/// CPU fallback plasma/gradient shader used only when no `wgpu` adapter is available.
fn render_wgsl_software(
    program: &WgslProgram,
    width: u32,
    height: u32,
    elapsed_time: f32,
    mouse_pos: (f32, f32),
) -> Vec<u8> {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let u0 = program.uniforms.first().map(|(_, v)| *v).unwrap_or(1.0);
    let u1 = program.uniforms.get(1).map(|(_, v)| *v).unwrap_or(0.5);
    let mut pixels = vec![0u8; w * h * 4];
    let mx = mouse_pos.0 / w.max(1) as f32;
    let my = mouse_pos.1 / h.max(1) as f32;

    for y in 0..h {
        let fy = y as f32 / h as f32;
        for x in 0..w {
            let fx = x as f32 / w as f32;
            let wave = ((fx * 8.0 + elapsed_time * 1.7 + u0).sin()
                + (fy * 8.0 - elapsed_time * 1.3 + u1).cos()
                + (((fx - mx).powi(2) + (fy - my).powi(2)).sqrt() * 14.0 - elapsed_time * 2.0)
                    .sin())
                / 3.0;
            let t = wave * 0.5 + 0.5;
            let idx = (y * w + x) * 4;
            pixels[idx] = (t * 235.0 + 20.0).clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = ((1.0 - t) * 180.0 + fx * 60.0).clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = (fy * 190.0 + (1.0 - t) * 65.0).clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    pixels
}

/// CPU z-buffered 3D fallback rasterizer used only when no `wgpu` adapter is available.
fn render_scene_3d_software(
    scene: &Scene3D,
    width: u32,
    height: u32,
    elapsed_time: f32,
    orbit: OrbitState,
) -> Vec<u8> {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let bg = scene.background;
    let mut pixels = vec![0u8; w * h * 4];
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = [bg.r, bg.g, bg.b, bg.a];
    }
    let mut zbuf = vec![f32::INFINITY; w * h];

    let mut lights = FlattenedLights::new();
    let mut meshes = Vec::new();
    flatten_scene(
        &scene.nodes,
        Mat4::IDENTITY,
        elapsed_time,
        &mut lights,
        &mut meshes,
    );
    if lights.is_unlit() {
        lights.ambient = Vec3::splat(0.25);
        lights.push_dir_light(Vec3::new(0.4, 0.8, 0.6).normalize(), Vec3::splat(0.9));
    }

    let (camera_pos, view_proj) = compute_camera_matrices(
        &scene.camera,
        orbit,
        scene.orbit_controls,
        w as f32 / h as f32,
    );

    for mesh in meshes {
        let (verts, tri_indices) = build_mesh(&mesh.geometry);
        let (base_color, is_basic, wireframe) = match &mesh.material {
            FlatMaterial::Standard {
                color, wireframe, ..
            } => (color_to_rgb_vec3(*color), false, *wireframe),
            FlatMaterial::Basic { color, wireframe } => {
                (color_to_rgb_vec3(*color), true, *wireframe)
            }
            FlatMaterial::Shader { .. } => (Vec3::new(0.65, 0.35, 0.85), false, false),
        };
        let is_plane = matches!(mesh.geometry, Geometry3D::Plane { .. });

        let transformed: Vec<(Vec3, Vec3, Vec4)> = verts
            .iter()
            .map(|v| {
                let wp = mesh.model.transform_point3(Vec3::from(v.position));
                let wn_raw = (mesh.normal_matrix
                    * Vec4::new(v.normal[0], v.normal[1], v.normal[2], 0.0))
                .truncate();
                let wn = if wn_raw.length_squared() > 1e-6 {
                    wn_raw.normalize()
                } else {
                    Vec3::Y
                };
                let clip = view_proj * Vec4::new(wp.x, wp.y, wp.z, 1.0);
                (wp, wn, clip)
            })
            .collect();

        if wireframe {
            let line_indices = wireframe_indices(&tri_indices);
            let col = [
                (base_color.x * 255.0).clamp(0.0, 255.0) as u8,
                (base_color.y * 255.0).clamp(0.0, 255.0) as u8,
                (base_color.z * 255.0).clamp(0.0, 255.0) as u8,
                255,
            ];
            for seg in line_indices.as_chunks::<2>().0 {
                let c0 = transformed[seg[0] as usize].2;
                let c1 = transformed[seg[1] as usize].2;
                if c0.w <= 0.05 || c1.w <= 0.05 {
                    continue;
                }
                let p0 = clip_to_screen(c0, w as f32, h as f32);
                let p1 = clip_to_screen(c1, w as f32, h as f32);
                draw_line_zbuf(&mut pixels, &mut zbuf, w, h, p0, p1, col);
            }
            continue;
        }

        for tri in tri_indices.as_chunks::<3>().0 {
            let v0 = transformed[tri[0] as usize];
            let v1 = transformed[tri[1] as usize];
            let v2 = transformed[tri[2] as usize];
            if v0.2.w <= 0.05 || v1.2.w <= 0.05 || v2.2.w <= 0.05 {
                continue;
            }
            let s0 = clip_to_screen(v0.2, w as f32, h as f32);
            let s1 = clip_to_screen(v1.2, w as f32, h as f32);
            let s2 = clip_to_screen(v2.2, w as f32, h as f32);

            let area = edge_fn(s0, s1, s2);
            if area.abs() < 1e-4 {
                continue;
            }
            if !is_plane && area < 0.0 {
                // With flipped screen Y, CCW front faces yield positive area under edge_fn.
                continue;
            }

            let min_x = s0.x.min(s1.x).min(s2.x).floor().max(0.0) as usize;
            let max_x = s0.x.max(s1.x).max(s2.x).ceil().min(w as f32 - 1.0) as usize;
            let min_y = s0.y.min(s1.y).min(s2.y).floor().max(0.0) as usize;
            let max_y = s0.y.max(s1.y).max(s2.y).ceil().min(h as f32 - 1.0) as usize;

            let shade = if is_basic {
                base_color
            } else {
                let mut n = (v0.1 + v1.1 + v2.1).normalize_or_zero();
                let wp = (v0.0 + v1.0 + v2.0) / 3.0;
                let view_dir = (camera_pos - wp).normalize_or_zero();
                if is_plane && n.dot(view_dir) < 0.0 {
                    n = -n;
                }
                let mut lit = base_color * lights.ambient;
                for (l_dir, l_col) in lights.dir_lights() {
                    let ndotl = n.dot(*l_dir).max(0.0);
                    let hvec = (*l_dir + view_dir).normalize_or_zero();
                    let spec = n.dot(hvec).max(0.0).powf(32.0) * 0.35;
                    lit += (base_color * ndotl + Vec3::splat(spec * ndotl)) * *l_col;
                }
                for (l_pos, l_col) in lights.point_lights() {
                    let to_l = *l_pos - wp;
                    let dist = to_l.length().max(0.001);
                    let l_dir = to_l / dist;
                    let atten = 1.0 / (1.0 + 0.09 * dist + 0.032 * dist * dist);
                    let ndotl = n.dot(l_dir).max(0.0);
                    lit += base_color * ndotl * *l_col * atten;
                }
                lit.clamp(Vec3::ZERO, Vec3::ONE)
            };

            let rgba = [
                (shade.x * 255.0).clamp(0.0, 255.0) as u8,
                (shade.y * 255.0).clamp(0.0, 255.0) as u8,
                (shade.z * 255.0).clamp(0.0, 255.0) as u8,
                255,
            ];

            let inv_area = 1.0 / area;
            for py in min_y..=max_y {
                for px in min_x..=max_x {
                    let p = Vec3::new(px as f32 + 0.5, py as f32 + 0.5, 0.0);
                    let w0 = edge_fn(s1, s2, p) * inv_area;
                    let w1 = edge_fn(s2, s0, p) * inv_area;
                    let w2 = edge_fn(s0, s1, p) * inv_area;
                    if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                        let depth = w0 * s0.z + w1 * s1.z + w2 * s2.z;
                        let idx = py * w + px;
                        if (0.0..=1.0).contains(&depth) && depth < zbuf[idx] {
                            zbuf[idx] = depth;
                            let pidx = idx * 4;
                            pixels[pidx..pidx + 4].copy_from_slice(&rgba);
                        }
                    }
                }
            }
        }
    }

    pixels
}

fn clip_to_screen(clip: Vec4, w: f32, h: f32) -> Vec3 {
    let ndc = clip.truncate() / clip.w;
    Vec3::new(
        (ndc.x * 0.5 + 0.5) * w,
        (1.0 - (ndc.y * 0.5 + 0.5)) * h,
        ndc.z,
    )
}

fn edge_fn(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

fn draw_line_zbuf(
    pixels: &mut [u8],
    zbuf: &mut [f32],
    w: usize,
    h: usize,
    p0: Vec3,
    p1: Vec3,
    color: [u8; 4],
) {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = (p0.x + dx * t).round() as i32;
        let py = (p0.y + dy * t).round() as i32;
        let z = p0.z + (p1.z - p0.z) * t;
        if px >= 0 && px < w as i32 && py >= 0 && py < h as i32 && (0.0..=1.0).contains(&z) {
            let idx = py as usize * w + px as usize;
            if z <= zbuf[idx] {
                zbuf[idx] = z;
                let pidx = idx * 4;
                pixels[pidx..pidx + 4].copy_from_slice(&color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const TEST_WIDTH: u32 = 64;
    const TEST_HEIGHT: u32 = 64;

    const SOLID_WGSL: &str = r#"
struct Uniforms {
    time: f32,
    width: f32,
    height: f32,
    mouse_x: f32,
    mouse_y: f32,
    u0: f32,
    u1: f32,
    u2: f32,
    u3: f32,
    u4: f32,
    u5: f32,
    u6: f32,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[idx], 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(u.u0, u.u1, 0.25, 1.0);
}
"#;

    struct TestTarget {
        color_tex: wgpu::Texture,
        color_view: wgpu::TextureView,
        depth_view: wgpu::TextureView,
        readback: wgpu::Buffer,
        aligned_bytes_per_row: u32,
    }

    impl TestTarget {
        fn new(ctx: &WgpuContext, label: &str) -> Self {
            let color_tex = ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: TEST_WIDTH,
                    height: TEST_HEIGHT,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let depth_tex = ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rusty-test-depth"),
                size: wgpu::Extent3d {
                    width: TEST_WIDTH,
                    height: TEST_HEIGHT,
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

            let bytes_per_row = TEST_WIDTH * 4;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let aligned_bytes_per_row = bytes_per_row.div_ceil(align) * align;

            let readback = ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rusty-test-readback"),
                size: aligned_bytes_per_row as u64 * TEST_HEIGHT as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            Self {
                color_tex,
                color_view,
                depth_view,
                readback,
                aligned_bytes_per_row,
            }
        }

        fn copy_from_color(&self, encoder: &mut wgpu::CommandEncoder) {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.color_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(self.aligned_bytes_per_row),
                        rows_per_image: Some(TEST_HEIGHT),
                    },
                },
                wgpu::Extent3d {
                    width: TEST_WIDTH,
                    height: TEST_HEIGHT,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn scene_with(background: Color, geometry: Geometry3D, color: Color) -> Scene3D {
        Scene3D {
            camera: Camera3D {
                fov_deg: 45.0,
                position: [0.0, 0.0, 5.0],
                target: [0.0, 0.0, 0.0],
            },
            background,
            orbit_controls: false,
            nodes: vec![SceneObject::Mesh {
                geometry,
                material: Material3D::Basic {
                    color,
                    wireframe: false,
                },
                position: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                spin: [0.0, 0.0, 0.0],
            }],
        }
    }

    fn solid_program(u0: f32, u1: f32) -> WgslProgram {
        WgslProgram {
            wgsl: SOLID_WGSL.to_string(),
            vertex_entry: "vs_main".to_string(),
            fragment_entry: "fs_main".to_string(),
            uniforms: vec![("u0".to_string(), u0), ("u1".to_string(), u1)],
        }
    }

    fn readback(ctx: &WgpuContext, target: &TestTarget) -> Vec<u8> {
        let slice = target.readback.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        ctx.device.poll(wgpu::Maintain::Wait);
        assert!(
            matches!(rx.recv(), Ok(Ok(()))),
            "failed to map test readback buffer"
        );
        let data = slice.get_mapped_range();
        let tight_bpr = (TEST_WIDTH * 4) as usize;
        let aligned_bpr = target.aligned_bytes_per_row as usize;
        let mut out = vec![0u8; tight_bpr * TEST_HEIGHT as usize];
        for row in 0..TEST_HEIGHT as usize {
            let src = row * aligned_bpr;
            let dst = row * tight_bpr;
            out[dst..dst + tight_bpr].copy_from_slice(&data[src..src + tight_bpr]);
        }
        drop(data);
        target.readback.unmap();
        out
    }

    fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 4] {
        let idx = ((y * TEST_WIDTH + x) * 4) as usize;
        [frame[idx], frame[idx + 1], frame[idx + 2], frame[idx + 3]]
    }

    fn assert_color_close(actual: [u8; 4], expected: [u8; 4], context: &str) {
        for (a, e) in actual.iter().zip(expected.iter()) {
            let diff = (*a as i32 - *e as i32).abs();
            assert!(
                diff <= 2,
                "{context}: expected {expected:?}, got {actual:?}"
            );
        }
    }

    #[test]
    fn batched_single_encoder_viewports_do_not_crosstalk() {
        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };

        let scene_a = TestTarget::new(&ctx, "scene-a");
        let scene_b = TestTarget::new(&ctx, "scene-b");
        let wgsl_a = TestTarget::new(&ctx, "wgsl-a");
        let wgsl_b = TestTarget::new(&ctx, "wgsl-b");

        let scene_a_desc = scene_with(
            Color::rgb(10, 20, 30),
            Geometry3D::Box {
                width: 1.5,
                height: 1.5,
                depth: 1.5,
            },
            Color::rgb(220, 40, 40),
        );
        let scene_b_desc = scene_with(
            Color::rgb(70, 50, 90),
            Geometry3D::Plane {
                width: 2.5,
                height: 2.5,
            },
            Color::rgb(40, 220, 60),
        );

        let program_a = solid_program(0.2, 0.6);
        let program_b = solid_program(0.8, 0.1);

        ctx.begin_frame();
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rusty-batched-test-encoder"),
            });

        ctx.record_scene_3d_to_view(
            &mut encoder,
            &scene_a.color_view,
            &scene_a.depth_view,
            &scene_a_desc,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
            OrbitState::default(),
        );
        ctx.record_scene_3d_to_view(
            &mut encoder,
            &scene_b.color_view,
            &scene_b.depth_view,
            &scene_b_desc,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
            OrbitState::default(),
        );
        ctx.record_wgsl_program_to_view(
            &mut encoder,
            &wgsl_a.color_view,
            &program_a,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
        );
        ctx.record_wgsl_program_to_view(
            &mut encoder,
            &wgsl_b.color_view,
            &program_b,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
        );

        // Copy every view into its own readback buffer inside the same submission.
        scene_a.copy_from_color(&mut encoder);
        scene_b.copy_from_color(&mut encoder);
        wgsl_a.copy_from_color(&mut encoder);
        wgsl_b.copy_from_color(&mut encoder);

        ctx.queue.submit(Some(encoder.finish()));

        let pixels_a = readback(&ctx, &scene_a);
        let pixels_b = readback(&ctx, &scene_b);
        let pixels_wgsl_a = readback(&ctx, &wgsl_a);
        let pixels_wgsl_b = readback(&ctx, &wgsl_b);

        assert_color_close(
            pixel(&pixels_a, 0, 0),
            [10, 20, 30, 255],
            "scene A background",
        );
        assert_color_close(
            pixel(&pixels_b, 0, 0),
            [70, 50, 90, 255],
            "scene B background",
        );
        assert_color_close(
            pixel(&pixels_a, TEST_WIDTH / 2, TEST_HEIGHT / 2),
            [220, 40, 40, 255],
            "scene A mesh",
        );
        assert_color_close(
            pixel(&pixels_b, TEST_WIDTH / 2, TEST_HEIGHT / 2),
            [40, 220, 60, 255],
            "scene B mesh",
        );

        let to_u8 = |v: f32| (v * 255.0).round() as u8;
        let expected_wgsl_a = [to_u8(0.2), to_u8(0.6), to_u8(0.25), 255];
        let expected_wgsl_b = [to_u8(0.8), to_u8(0.1), to_u8(0.25), 255];
        for y in 0..TEST_HEIGHT {
            for x in 0..TEST_WIDTH {
                assert_color_close(pixel(&pixels_wgsl_a, x, y), expected_wgsl_a, "wgsl A pixel");
                assert_color_close(pixel(&pixels_wgsl_b, x, y), expected_wgsl_b, "wgsl B pixel");
            }
        }
    }

    #[test]
    fn parse_workgroup_size_x_ignores_comments() {
        let with_line_comment = r#"
// @workgroup_size(1)
@compute @workgroup_size(32)
fn main() {}
"#;
        assert_eq!(parse_workgroup_size_x(with_line_comment), 32);

        let with_block_comment = r#"
/* @workgroup_size(2) */
@compute @workgroup_size(128, 1, 1)
fn main() {}
"#;
        assert_eq!(parse_workgroup_size_x(with_block_comment), 128);

        let with_nested_block_comment = r#"
/* outer /* @workgroup_size(4) */ @workgroup_size(8) */
@compute @workgroup_size( 16 )
fn main() {}
"#;
        assert_eq!(parse_workgroup_size_x(with_nested_block_comment), 16);

        let only_comment = "/* @workgroup_size(1) */\n// @workgroup_size(2)\nfn main() {}";
        assert_eq!(parse_workgroup_size_x(only_comment), 64);
    }

    #[test]
    fn evict_lru_before_frame_protects_current_frame_and_evicts_oldest() {
        let mut map = HashMap::from([(1u32, 1u64), (2, 3), (3, 2), (4, 4)]);
        // All entries from frame 4 stay protected.
        evict_lru_before_frame(&mut map, 4, 2, 4, |&f| f);
        assert_eq!(map.len(), 2);
        assert!(map.contains_key(&2));
        assert!(map.contains_key(&4));
        assert!(!map.contains_key(&1));
        assert!(!map.contains_key(&3));

        // When every entry was touched in the current frame, nothing is evicted.
        let mut current_only = HashMap::from([(10u32, 5u64), (11, 5), (12, 5)]);
        evict_lru_before_frame(&mut current_only, 3, 1, 5, |&f| f);
        assert_eq!(current_only.len(), 3);
    }

    #[test]
    fn mesh_cache_preserves_current_frame_entries_past_cap() {
        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };

        ctx.begin_frame();
        let total_same_frame = MAX_CACHED_MESHES + 10;
        let mut keys = Vec::with_capacity(total_same_frame);
        for i in 0..total_same_frame {
            let geom = Geometry3D::Box {
                width: 1.0 + i as f32 * 0.01,
                height: 1.0,
                depth: 1.0,
            };
            let key = ctx
                .get_or_create_mesh_buffers(&geom, false)
                .expect("box mesh buffers should be created");
            keys.push(key);
        }

        assert_eq!(ctx.mesh_buffers.len(), total_same_frame);
        for key in &keys {
            assert!(
                ctx.mesh_buffers.contains_key(key),
                "mesh {key} from the current frame must not be evicted mid-frame"
            );
        }

        // Next frame should evict older-frame entries down toward the cap target.
        ctx.begin_frame();
        let new_geom = Geometry3D::Box {
            width: 99.0,
            height: 1.0,
            depth: 1.0,
        };
        let new_key = ctx
            .get_or_create_mesh_buffers(&new_geom, false)
            .expect("new mesh buffers should be created");
        assert!(ctx.mesh_buffers.contains_key(&new_key));
        assert!(
            ctx.mesh_buffers.len() < total_same_frame,
            "previous-frame mesh entries should be evicted once a new frame starts"
        );
    }

    #[test]
    fn compute_pipeline_cache_reuses_compiled_pipeline() {
        let Some(ctx) = WgpuContext::try_init() else {
            return;
        };
        let shader = r#"
// @workgroup_size(1)
@group(0) @binding(0)
var<storage, read_write> data: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let idx = id.x;
    if (idx < arrayLength(&data)) {
        data[idx] = data[idx] * 3.0 - 2.0;
    }
}
"#;
        let input_a: Vec<f32> = (0..130).map(|i| i as f32).collect();
        let out_a = ctx
            .run_wgsl_compute(shader, "main", &input_a)
            .expect("first compute dispatch should succeed");
        for (inp, out) in input_a.iter().zip(out_a.iter()) {
            assert!((out - (inp * 3.0 - 2.0)).abs() < 1e-4);
        }
        let first_stamp = {
            let cache = ctx.compute_pipelines.lock().unwrap();
            assert_eq!(cache.entries.len(), 1);
            cache.entries.values().next().unwrap().last_used
        };

        let input_b: Vec<f32> = (0..64).map(|i| -0.5 * i as f32).collect();
        let out_b = ctx
            .run_wgsl_compute(shader, "main", &input_b)
            .expect("second compute dispatch should hit cache and succeed");
        for (inp, out) in input_b.iter().zip(out_b.iter()) {
            assert!((out - (inp * 3.0 - 2.0)).abs() < 1e-4);
        }
        let second_stamp = {
            let cache = ctx.compute_pipelines.lock().unwrap();
            assert_eq!(cache.entries.len(), 1);
            cache.entries.values().next().unwrap().last_used
        };
        assert!(second_stamp > first_stamp);
    }

    #[test]
    fn offscreen_target_pool_reuses_differently_sized_targets() {
        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };
        let scene = scene_with(
            Color::rgb(12, 24, 36),
            Geometry3D::Box {
                width: 1.0,
                height: 1.0,
                depth: 1.0,
            },
            Color::rgb(200, 80, 60),
        );

        let _ = ctx.render_scene_3d(&scene, 64, 48, 0.0, (0.0, 0.0), OrbitState::default());
        let first_frame_64x48 = ctx.offscreen_targets[&(64, 48)].last_used_frame;
        assert_eq!(ctx.offscreen_targets.len(), 1);

        let _ = ctx.render_scene_3d(&scene, 96, 32, 0.0, (0.0, 0.0), OrbitState::default());
        assert_eq!(ctx.offscreen_targets.len(), 2);
        assert!(ctx.offscreen_targets.contains_key(&(64, 48)));
        assert!(ctx.offscreen_targets.contains_key(&(96, 32)));

        let _ = ctx.render_scene_3d(&scene, 64, 48, 0.0, (0.0, 0.0), OrbitState::default());
        assert_eq!(ctx.offscreen_targets.len(), 2);
        assert!(ctx.offscreen_targets[&(64, 48)].last_used_frame > first_frame_64x48);
    }

    #[test]
    fn double_sided_plane_lit_from_behind() {
        let scene = Scene3D {
            camera: Camera3D {
                fov_deg: 45.0,
                position: [0.0, 0.0, -5.0],
                target: [0.0, 0.0, 0.0],
            },
            background: Color::rgb(0, 0, 0),
            orbit_controls: false,
            nodes: vec![
                SceneObject::AmbientLight {
                    color: Color::rgb(255, 255, 255),
                    intensity: 0.0,
                },
                SceneObject::DirectionalLight {
                    color: Color::rgb(255, 255, 255),
                    intensity: 1.0,
                    position: [0.0, 0.0, -5.0],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Plane {
                        width: 4.0,
                        height: 4.0,
                    },
                    material: Material3D::Standard {
                        color: Color::rgb(220, 60, 60),
                        roughness: 0.7,
                        metalness: 0.0,
                        wireframe: false,
                    },
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.0, 0.0],
                },
            ],
        };

        let sw =
            render_scene_3d_software(&scene, TEST_WIDTH, TEST_HEIGHT, 0.0, OrbitState::default());
        let sw_center = pixel(&sw, TEST_WIDTH / 2, TEST_HEIGHT / 2);
        assert!(
            sw_center[0] > 120,
            "software fallback back-facing plane should be lit, got {sw_center:?}"
        );

        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };
        let gpu = ctx.render_scene_3d(
            &scene,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
            OrbitState::default(),
        );
        let gpu_center = pixel(&gpu, TEST_WIDTH / 2, TEST_HEIGHT / 2);
        assert!(
            gpu_center[0] > 120,
            "wgpu back-facing plane should be lit, got {gpu_center:?}"
        );
    }

    #[test]
    fn transparent_wgsl_program_preserves_alpha() {
        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };
        let wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[idx], 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.8, 0.2, 0.4, 0.5);
}
"#;
        let program = WgslProgram {
            wgsl: wgsl.to_string(),
            vertex_entry: "vs_main".to_string(),
            fragment_entry: "fs_main".to_string(),
            uniforms: Vec::new(),
        };
        let frame = ctx.render_wgsl_program(&program, TEST_WIDTH, TEST_HEIGHT, 0.0, (0.0, 0.0));
        let center = pixel(&frame, TEST_WIDTH / 2, TEST_HEIGHT / 2);
        assert_color_close(center, [204, 51, 102, 128], "transparent wgsl pixel");
    }

    #[test]
    fn batched_custom_shader_mesh_uniforms_stay_isolated() {
        let Some(mut ctx) = WgpuContext::try_init() else {
            return;
        };
        let mesh_wgsl = r#"
struct WgslUniforms {
    time: f32,
    width: f32,
    height: f32,
    mouse_x: f32,
    mouse_y: f32,
    u0: f32,
    u1: f32,
    u2: f32,
    u3: f32,
    u4: f32,
    u5: f32,
    u6: f32,
};

@group(0) @binding(0)
var<uniform> u: WgslUniforms;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexIn) -> @builtin(position) vec4<f32> {
    return vec4<f32>(in.position.x * 0.5 + u.u2, in.position.y * 0.5, 0.5, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(u.u0, u.u1, 0.1, 1.0);
}
"#;
        let scene = Scene3D {
            background: Color::rgb(0, 0, 0),
            orbit_controls: false,
            nodes: vec![
                SceneObject::Mesh {
                    geometry: Geometry3D::Plane {
                        width: 1.6,
                        height: 2.0,
                    },
                    material: Material3D::Shader {
                        wgsl: mesh_wgsl.to_string(),
                        uniforms: vec![
                            ("r".to_string(), 0.9),
                            ("g".to_string(), 0.1),
                            ("x".to_string(), -0.5),
                        ],
                    },
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.0, 0.0],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Plane {
                        width: 1.6,
                        height: 2.0,
                    },
                    material: Material3D::Shader {
                        wgsl: mesh_wgsl.to_string(),
                        uniforms: vec![
                            ("r".to_string(), 0.1),
                            ("g".to_string(), 0.9),
                            ("x".to_string(), 0.5),
                        ],
                    },
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.0, 0.0],
                },
            ],
            ..Scene3D::default()
        };
        let frame = ctx.render_scene_3d(
            &scene,
            TEST_WIDTH,
            TEST_HEIGHT,
            0.0,
            (0.0, 0.0),
            OrbitState::default(),
        );
        assert_color_close(
            pixel(&frame, TEST_WIDTH / 4, TEST_HEIGHT / 2),
            [230, 26, 26, 255],
            "left custom-shader mesh",
        );
        assert_color_close(
            pixel(&frame, (TEST_WIDTH * 3) / 4, TEST_HEIGHT / 2),
            [26, 230, 26, 255],
            "right custom-shader mesh",
        );
    }
}
