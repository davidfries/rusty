//! Raw WebGPU browser API runtime (`navigator.gpu`) backed by native `wgpu`.
//!
//! Automatically attempts to acquire a native `wgpu` adapter and device, and falls back
//! cleanly to a stateful virtual/software backend in headless or CI environments (or when
//! `RUSTY_GPU_BACKEND=software`).
//!
//! All API objects are `Debug + Clone` and use interior mutability (`Arc<Mutex<...>>`) so
//! methods take `&self`, matching JavaScript reference semantics for AOT-ported apps.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::gpu::renderer::configured_backends;
use crate::js_web::{ArrayBuffer, Float32Array, Uint8Array};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn f64_to_usize(val: f64) -> usize {
    if val.is_finite() && val > 0.0 {
        val.floor() as usize
    } else {
        0
    }
}

fn f64_to_u32(val: f64) -> u32 {
    if val.is_finite() && val > 0.0 {
        val.floor().min(u32::MAX as f64) as u32
    } else {
        0
    }
}

fn f64_to_u64(val: f64) -> u64 {
    if val.is_finite() && val > 0.0 {
        val.floor().min(u64::MAX as f64) as u64
    } else {
        0
    }
}

fn desc_str(desc: &Value, key: &str, default: &str) -> String {
    desc.get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn desc_f64(desc: &Value, key: &str, default: f64) -> f64 {
    desc.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn desc_bool(desc: &Value, key: &str, default: bool) -> bool {
    desc.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn desc_label(desc: &Value) -> String {
    desc_str(desc, "label", "")
}

fn parse_extent3d(value: &Value) -> (u32, u32, u32) {
    if let Some(arr) = value.as_array() {
        let w = arr
            .first()
            .and_then(Value::as_f64)
            .map(f64_to_u32)
            .unwrap_or(1)
            .max(1);
        let h = arr
            .get(1)
            .and_then(Value::as_f64)
            .map(f64_to_u32)
            .unwrap_or(1)
            .max(1);
        let d = arr
            .get(2)
            .and_then(Value::as_f64)
            .map(f64_to_u32)
            .unwrap_or(1)
            .max(1);
        (w, h, d)
    } else if value.is_object() {
        let w = f64_to_u32(desc_f64(value, "width", 1.0)).max(1);
        let h = f64_to_u32(desc_f64(value, "height", 1.0)).max(1);
        let d = f64_to_u32(desc_f64(value, "depthOrArrayLayers", 1.0)).max(1);
        (w, h, d)
    } else {
        (1, 1, 1)
    }
}

fn js_buffer_usage_to_wgpu(bits: u32) -> Option<wgpu::BufferUsages> {
    let mut out = wgpu::BufferUsages::empty();
    if bits & (GPUBufferUsage::MAP_READ as u32) != 0 {
        out |= wgpu::BufferUsages::MAP_READ;
    }
    if bits & (GPUBufferUsage::MAP_WRITE as u32) != 0 {
        out |= wgpu::BufferUsages::MAP_WRITE;
    }
    if bits & (GPUBufferUsage::COPY_SRC as u32) != 0 {
        out |= wgpu::BufferUsages::COPY_SRC;
    }
    if bits & (GPUBufferUsage::COPY_DST as u32) != 0 {
        out |= wgpu::BufferUsages::COPY_DST;
    }
    if bits & (GPUBufferUsage::INDEX as u32) != 0 {
        out |= wgpu::BufferUsages::INDEX;
    }
    if bits & (GPUBufferUsage::VERTEX as u32) != 0 {
        out |= wgpu::BufferUsages::VERTEX;
    }
    if bits & (GPUBufferUsage::UNIFORM as u32) != 0 {
        out |= wgpu::BufferUsages::UNIFORM;
    }
    if bits & (GPUBufferUsage::STORAGE as u32) != 0 {
        out |= wgpu::BufferUsages::STORAGE;
    }
    if bits & (GPUBufferUsage::INDIRECT as u32) != 0 {
        out |= wgpu::BufferUsages::INDIRECT;
    }
    if bits & (GPUBufferUsage::QUERY_RESOLVE as u32) != 0 {
        out |= wgpu::BufferUsages::QUERY_RESOLVE;
    }
    if out.is_empty() {
        return None;
    }
    // WebGPU restricts MAP_READ to only pair with COPY_DST, and MAP_WRITE with COPY_SRC.
    if out.contains(wgpu::BufferUsages::MAP_READ)
        && out != wgpu::BufferUsages::MAP_READ
        && out != (wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST)
    {
        return None;
    }
    if out.contains(wgpu::BufferUsages::MAP_WRITE)
        && out != wgpu::BufferUsages::MAP_WRITE
        && out != (wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC)
    {
        return None;
    }
    Some(out)
}

fn js_texture_usage_to_wgpu(bits: u32) -> wgpu::TextureUsages {
    let mut out = wgpu::TextureUsages::empty();
    if bits & (GPUTextureUsage::COPY_SRC as u32) != 0 {
        out |= wgpu::TextureUsages::COPY_SRC;
    }
    if bits & (GPUTextureUsage::COPY_DST as u32) != 0 {
        out |= wgpu::TextureUsages::COPY_DST;
    }
    if bits & (GPUTextureUsage::TEXTURE_BINDING as u32) != 0 {
        out |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    if bits & (GPUTextureUsage::STORAGE_BINDING as u32) != 0 {
        out |= wgpu::TextureUsages::STORAGE_BINDING;
    }
    if bits & (GPUTextureUsage::RENDER_ATTACHMENT as u32) != 0 {
        out |= wgpu::TextureUsages::RENDER_ATTACHMENT;
    }
    out
}

fn parse_texture_format(name: &str) -> Option<wgpu::TextureFormat> {
    match name {
        "r8unorm" => Some(wgpu::TextureFormat::R8Unorm),
        "r8snorm" => Some(wgpu::TextureFormat::R8Snorm),
        "r8uint" => Some(wgpu::TextureFormat::R8Uint),
        "r8sint" => Some(wgpu::TextureFormat::R8Sint),
        "r16uint" => Some(wgpu::TextureFormat::R16Uint),
        "r16sint" => Some(wgpu::TextureFormat::R16Sint),
        "r16float" => Some(wgpu::TextureFormat::R16Float),
        "rg8unorm" => Some(wgpu::TextureFormat::Rg8Unorm),
        "rg8snorm" => Some(wgpu::TextureFormat::Rg8Snorm),
        "rg8uint" => Some(wgpu::TextureFormat::Rg8Uint),
        "rg8sint" => Some(wgpu::TextureFormat::Rg8Sint),
        "r32float" => Some(wgpu::TextureFormat::R32Float),
        "r32uint" => Some(wgpu::TextureFormat::R32Uint),
        "r32sint" => Some(wgpu::TextureFormat::R32Sint),
        "rg16float" => Some(wgpu::TextureFormat::Rg16Float),
        "rgba8unorm" => Some(wgpu::TextureFormat::Rgba8Unorm),
        "rgba8unorm-srgb" => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        "rgba8snorm" => Some(wgpu::TextureFormat::Rgba8Snorm),
        "rgba8uint" => Some(wgpu::TextureFormat::Rgba8Uint),
        "rgba8sint" => Some(wgpu::TextureFormat::Rgba8Sint),
        "bgra8unorm" => Some(wgpu::TextureFormat::Bgra8Unorm),
        "bgra8unorm-srgb" => Some(wgpu::TextureFormat::Bgra8UnormSrgb),
        "rg32float" => Some(wgpu::TextureFormat::Rg32Float),
        "rgba16float" => Some(wgpu::TextureFormat::Rgba16Float),
        "rgba32float" => Some(wgpu::TextureFormat::Rgba32Float),
        "rgba32uint" => Some(wgpu::TextureFormat::Rgba32Uint),
        "rgba32sint" => Some(wgpu::TextureFormat::Rgba32Sint),
        "depth16unorm" => Some(wgpu::TextureFormat::Depth16Unorm),
        "depth24plus" => Some(wgpu::TextureFormat::Depth24Plus),
        "depth24plus-stencil8" => Some(wgpu::TextureFormat::Depth24PlusStencil8),
        "depth32float" => Some(wgpu::TextureFormat::Depth32Float),
        _ => None,
    }
}

fn parse_texture_dimension(name: &str) -> wgpu::TextureDimension {
    match name {
        "1d" => wgpu::TextureDimension::D1,
        "3d" => wgpu::TextureDimension::D3,
        _ => wgpu::TextureDimension::D2,
    }
}

fn parse_address_mode(name: &str) -> wgpu::AddressMode {
    match name {
        "repeat" => wgpu::AddressMode::Repeat,
        "mirror-repeat" => wgpu::AddressMode::MirrorRepeat,
        _ => wgpu::AddressMode::ClampToEdge,
    }
}

fn parse_filter_mode(name: &str) -> wgpu::FilterMode {
    match name {
        "linear" => wgpu::FilterMode::Linear,
        _ => wgpu::FilterMode::Nearest,
    }
}

fn parse_compare_function(name: &str) -> Option<wgpu::CompareFunction> {
    match name {
        "never" => Some(wgpu::CompareFunction::Never),
        "less" => Some(wgpu::CompareFunction::Less),
        "equal" => Some(wgpu::CompareFunction::Equal),
        "less-equal" => Some(wgpu::CompareFunction::LessEqual),
        "greater" => Some(wgpu::CompareFunction::Greater),
        "not-equal" => Some(wgpu::CompareFunction::NotEqual),
        "greater-equal" => Some(wgpu::CompareFunction::GreaterEqual),
        "always" => Some(wgpu::CompareFunction::Always),
        _ => None,
    }
}

fn limits_to_json(limits: &wgpu::Limits) -> Value {
    json!({
        "maxTextureDimension1D": limits.max_texture_dimension_1d,
        "maxTextureDimension2D": limits.max_texture_dimension_2d,
        "maxTextureDimension3D": limits.max_texture_dimension_3d,
        "maxTextureArrayLayers": limits.max_texture_array_layers,
        "maxBindGroups": limits.max_bind_groups,
        "maxDynamicUniformBuffersPerPipelineLayout": limits.max_dynamic_uniform_buffers_per_pipeline_layout,
        "maxDynamicStorageBuffersPerPipelineLayout": limits.max_dynamic_storage_buffers_per_pipeline_layout,
        "maxSampledTexturesPerShaderStage": limits.max_sampled_textures_per_shader_stage,
        "maxSamplersPerShaderStage": limits.max_samplers_per_shader_stage,
        "maxStorageBuffersPerShaderStage": limits.max_storage_buffers_per_shader_stage,
        "maxStorageTexturesPerShaderStage": limits.max_storage_textures_per_shader_stage,
        "maxUniformBuffersPerShaderStage": limits.max_uniform_buffers_per_shader_stage,
        "maxUniformBufferBindingSize": limits.max_uniform_buffer_binding_size,
        "maxStorageBufferBindingSize": limits.max_storage_buffer_binding_size,
        "maxBufferSize": limits.max_buffer_size,
        "maxVertexBuffers": limits.max_vertex_buffers,
        "maxVertexAttributes": limits.max_vertex_attributes,
        "maxVertexBufferArrayStride": limits.max_vertex_buffer_array_stride,
        "minUniformBufferOffsetAlignment": limits.min_uniform_buffer_offset_alignment,
        "minStorageBufferOffsetAlignment": limits.min_storage_buffer_offset_alignment,
    })
}

fn default_software_limits() -> Value {
    limits_to_json(&wgpu::Limits::downlevel_defaults())
}

fn with_validation_scope<T>(
    device: &wgpu::Device,
    f: impl FnOnce() -> T,
) -> (T, Option<wgpu::Error>) {
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = f();
    let err = pollster::block_on(device.pop_error_scope());
    (result, err)
}

// ---------------------------------------------------------------------------
// WebGPU Constants & Flags (f64 matching JS number ergonomics)
// ---------------------------------------------------------------------------

/// WebGPU `GPUBufferUsage` bitmask constants (`f64`).
pub struct GPUBufferUsage;

impl GPUBufferUsage {
    pub const MAP_READ: f64 = 1.0; // 0x0001
    pub const MAP_WRITE: f64 = 2.0; // 0x0002
    pub const COPY_SRC: f64 = 4.0; // 0x0004
    pub const COPY_DST: f64 = 8.0; // 0x0008
    pub const INDEX: f64 = 16.0; // 0x0010
    pub const VERTEX: f64 = 32.0; // 0x0020
    pub const UNIFORM: f64 = 64.0; // 0x0040
    pub const STORAGE: f64 = 128.0; // 0x0080
    pub const INDIRECT: f64 = 256.0; // 0x0100
    pub const QUERY_RESOLVE: f64 = 512.0; // 0x0200
}

/// WebGPU `GPUTextureUsage` bitmask constants (`f64`).
pub struct GPUTextureUsage;

impl GPUTextureUsage {
    pub const COPY_SRC: f64 = 1.0; // 0x01
    pub const COPY_DST: f64 = 2.0; // 0x02
    pub const TEXTURE_BINDING: f64 = 4.0; // 0x04
    pub const STORAGE_BINDING: f64 = 8.0; // 0x08
    pub const RENDER_ATTACHMENT: f64 = 16.0; // 0x10
}

/// WebGPU `GPUShaderStage` bitmask constants (`f64`).
pub struct GPUShaderStage;

impl GPUShaderStage {
    pub const VERTEX: f64 = 1.0; // 0x1
    pub const FRAGMENT: f64 = 2.0; // 0x2
    pub const COMPUTE: f64 = 4.0; // 0x4
}

/// WebGPU `GPUMapMode` bitmask constants (`f64`).
pub struct GPUMapMode;

impl GPUMapMode {
    pub const READ: f64 = 1.0; // 0x0001
    pub const WRITE: f64 = 2.0; // 0x0002
}

/// WebGPU `GPUColorWrite` bitmask constants (`f64`).
pub struct GPUColorWrite;

impl GPUColorWrite {
    pub const RED: f64 = 1.0; // 0x1
    pub const GREEN: f64 = 2.0; // 0x2
    pub const BLUE: f64 = 4.0; // 0x4
    pub const ALPHA: f64 = 8.0; // 0x8
    pub const ALL: f64 = 15.0; // 0xF
}

// ---------------------------------------------------------------------------
// WebGpuBytes conversion trait
// ---------------------------------------------------------------------------

/// Converts Rust and JS-polyfill buffers/arrays into raw bytes for WebGPU uploads.
///
/// Numeric JS arrays (`Vec<f64>`, `&[f64]`, `Float32Array`, and numeric `serde_json::Value`
/// arrays) are encoded as little-endian `f32` bytes to match WGSL and WebGPU `Float32Array`.
/// `Uint8Array` values are clamped to `0..=255` and encoded as raw `u8` bytes.
pub trait WebGpuBytes {
    fn to_webgpu_bytes(&self) -> Vec<u8>;
}

impl WebGpuBytes for Vec<u8> {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.clone()
    }
}

impl WebGpuBytes for &[u8] {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl WebGpuBytes for Vec<f32> {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        bytemuck::cast_slice(self.as_slice()).to_vec()
    }
}

impl WebGpuBytes for &[f32] {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        bytemuck::cast_slice(self).to_vec()
    }
}

impl WebGpuBytes for Vec<f64> {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.as_slice().to_webgpu_bytes()
    }
}

impl WebGpuBytes for &[f64] {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len() * 4);
        for &v in *self {
            out.extend_from_slice(&(v as f32).to_le_bytes());
        }
        out
    }
}

impl WebGpuBytes for Float32Array {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.as_slice().to_webgpu_bytes()
    }
}

impl WebGpuBytes for &Float32Array {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.as_slice().to_webgpu_bytes()
    }
}

impl WebGpuBytes for Uint8Array {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.as_ref()
            .iter()
            .map(|&v| v.clamp(0.0, 255.0) as u8)
            .collect()
    }
}

impl WebGpuBytes for &Uint8Array {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.as_ref()
            .iter()
            .map(|&v| v.clamp(0.0, 255.0) as u8)
            .collect()
    }
}

impl WebGpuBytes for ArrayBuffer {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl WebGpuBytes for &ArrayBuffer {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl WebGpuBytes for Value {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        match self {
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len() * 4);
                for item in items {
                    let n = item.as_f64().unwrap_or(0.0);
                    out.extend_from_slice(&(n as f32).to_le_bytes());
                }
                out
            }
            Value::Number(n) => (n.as_f64().unwrap_or(0.0) as f32).to_le_bytes().to_vec(),
            Value::String(s) => s.as_bytes().to_vec(),
            _ => Vec::new(),
        }
    }
}

impl WebGpuBytes for &Value {
    fn to_webgpu_bytes(&self) -> Vec<u8> {
        (*self).to_webgpu_bytes()
    }
}

// ---------------------------------------------------------------------------
// Entry point: GPU (`navigator.gpu`)
// ---------------------------------------------------------------------------

/// Entry point mirroring the browser `GPU` (`navigator.gpu`) interface.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Default)]
pub struct GPU {
    _private: (),
}

impl GPU {
    pub fn new() -> Self {
        Self { _private: () }
    }

    pub async fn request_adapter(&self, options: Value) -> Option<GPUAdapter> {
        let backends = configured_backends();
        if backends.is_empty() {
            return Some(GPUAdapter::software_fallback());
        }

        let power_preference = match desc_str(&options, "powerPreference", "").as_str() {
            "high-performance" => wgpu::PowerPreference::HighPerformance,
            "low-power" => wgpu::PowerPreference::LowPower,
            _ => wgpu::PowerPreference::default(),
        };
        let force_fallback_adapter = desc_bool(&options, "forceFallbackAdapter", false);

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });

        let mut adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                compatible_surface: None,
                force_fallback_adapter,
            })
            .await;

        if adapter.is_none() && !force_fallback_adapter {
            adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: None,
                    force_fallback_adapter: true,
                })
                .await;
        }

        match adapter {
            Some(native) => Some(GPUAdapter::from_native(native)),
            None => Some(GPUAdapter::software_fallback()),
        }
    }

    pub fn get_preferred_canvas_format(&self) -> String {
        "bgra8unorm".to_string()
    }

    pub fn wgsl_language_features(&self) -> Vec<String> {
        vec![
            "readonly_and_readwrite_storage_textures".to_string(),
            "packed_4x8_integer_dot_product".to_string(),
            "pointer_composite_access".to_string(),
        ]
    }
}

/// Returns a [`GPU`] handle mirroring `navigator.gpu`.
pub fn js_gpu() -> GPU {
    GPU::new()
}

// ---------------------------------------------------------------------------
// GPUAdapter
// ---------------------------------------------------------------------------

/// WebGPU `GPUAdapter` backed by a live `wgpu::Adapter` or a software fallback.
#[derive(Debug, Clone)]
pub struct GPUAdapter {
    pub name: String,
    pub features: Vec<String>,
    pub limits: Value,
    pub is_fallback_adapter: bool,
    native: Option<Arc<wgpu::Adapter>>,
    info: Value,
}

impl GPUAdapter {
    fn from_native(adapter: wgpu::Adapter) -> Self {
        let adapter_info = adapter.get_info();
        let is_fallback_adapter = adapter_info.device_type == wgpu::DeviceType::Cpu;
        let architecture = format!("{:?}", adapter_info.backend).to_ascii_lowercase();
        let description = format!("{} ({:?})", adapter_info.name, adapter_info.device_type);
        let features = native_feature_names(adapter.features());
        let limits = limits_to_json(&adapter.limits());
        let info = json!({
            "vendor": if adapter_info.vendor != 0 {
                format!("0x{:04x}", adapter_info.vendor)
            } else {
                String::new()
            },
            "architecture": architecture,
            "device": if adapter_info.device != 0 {
                format!("0x{:04x}", adapter_info.device)
            } else {
                String::new()
            },
            "description": description,
            "name": adapter_info.name,
            "backend": format!("{:?}", adapter_info.backend).to_ascii_lowercase(),
            "deviceType": format!("{:?}", adapter_info.device_type),
        });

        Self {
            name: adapter_info.name,
            features,
            limits,
            is_fallback_adapter,
            native: Some(Arc::new(adapter)),
            info,
        }
    }

    fn software_fallback() -> Self {
        let name = "Rusty Software WebGPU Adapter".to_string();
        let info = json!({
            "vendor": "rusty",
            "architecture": "software",
            "device": "virtual-gpu",
            "description": name,
            "name": name,
            "backend": "software",
            "deviceType": "Cpu",
        });
        Self {
            name,
            features: Vec::new(),
            limits: default_software_limits(),
            is_fallback_adapter: true,
            native: None,
            info,
        }
    }

    pub async fn request_device(&self, descriptor: Value) -> GPUDevice {
        let label = desc_label(&descriptor);
        if let Some(adapter) = &self.native {
            let device_desc = wgpu::DeviceDescriptor {
                label: if label.is_empty() {
                    Some("rusty-webgpu-device")
                } else {
                    Some(&label)
                },
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::default(),
            };
            if let Ok((device, queue)) = adapter.request_device(&device_desc, None).await {
                let limits = limits_to_json(&device.limits());
                let features = native_feature_names(device.features());
                return GPUDevice::from_native(label, features, limits, device, queue);
            }
        }
        GPUDevice::software(label, self.features.clone(), self.limits.clone())
    }

    pub async fn request_adapter_info(&self) -> Value {
        self.info.clone()
    }
}

fn native_feature_names(features: wgpu::Features) -> Vec<String> {
    let mut names = Vec::new();
    let table = [
        (wgpu::Features::DEPTH_CLIP_CONTROL, "depth-clip-control"),
        (
            wgpu::Features::DEPTH32FLOAT_STENCIL8,
            "depth32float-stencil8",
        ),
        (wgpu::Features::TIMESTAMP_QUERY, "timestamp-query"),
        (
            wgpu::Features::TEXTURE_COMPRESSION_BC,
            "texture-compression-bc",
        ),
        (
            wgpu::Features::TEXTURE_COMPRESSION_ETC2,
            "texture-compression-etc2",
        ),
        (
            wgpu::Features::TEXTURE_COMPRESSION_ASTC,
            "texture-compression-astc",
        ),
        (
            wgpu::Features::INDIRECT_FIRST_INSTANCE,
            "indirect-first-instance",
        ),
        (wgpu::Features::SHADER_F16, "shader-f16"),
        (
            wgpu::Features::RG11B10UFLOAT_RENDERABLE,
            "rg11b10ufloat-renderable",
        ),
        (wgpu::Features::BGRA8UNORM_STORAGE, "bgra8unorm-storage"),
        (wgpu::Features::FLOAT32_FILTERABLE, "float32-filterable"),
    ];
    for (flag, name) in table {
        if features.contains(flag) {
            names.push(name.to_string());
        }
    }
    names
}

// ---------------------------------------------------------------------------
// GPUDevice & GPUQueue
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct GPUDeviceState {
    destroyed: bool,
    error_scopes: Vec<(String, Vec<Value>)>,
    submitted_command_count: usize,
    native_device: Option<Arc<wgpu::Device>>,
    native_queue: Option<Arc<wgpu::Queue>>,
}

/// WebGPU `GPUDevice` holding either a live `wgpu::Device`/`wgpu::Queue` pair or stateful fallback.
#[derive(Debug, Clone)]
pub struct GPUDevice {
    pub queue: GPUQueue,
    pub label: String,
    pub features: Vec<String>,
    pub limits: Value,
    inner: Arc<Mutex<GPUDeviceState>>,
}

impl GPUDevice {
    fn from_native(
        label: String,
        features: Vec<String>,
        limits: Value,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let inner = Arc::new(Mutex::new(GPUDeviceState {
            destroyed: false,
            error_scopes: Vec::new(),
            submitted_command_count: 0,
            native_device: None,
            native_queue: Some(Arc::new(queue)),
        }));

        let err_inner = Arc::clone(&inner);
        device.on_uncaptured_error(Box::new(move |err| {
            let filter = match &err {
                wgpu::Error::Validation { .. } => "validation",
                wgpu::Error::OutOfMemory { .. } => "out-of-memory",
                wgpu::Error::Internal { .. } => "internal",
            };
            let entry = json!({
                "type": filter,
                "message": err.to_string(),
            });
            if let Ok(mut state) = err_inner.lock() {
                for (scope_filter, errors) in state.error_scopes.iter_mut().rev() {
                    if scope_filter == filter {
                        errors.push(entry);
                        break;
                    }
                }
            }
        }));

        if let Ok(mut state) = inner.lock() {
            state.native_device = Some(Arc::new(device));
        }

        Self {
            queue: GPUQueue {
                device: Arc::clone(&inner),
            },
            label,
            features,
            limits,
            inner,
        }
    }

    fn software(label: String, features: Vec<String>, limits: Value) -> Self {
        let inner = Arc::new(Mutex::new(GPUDeviceState {
            destroyed: false,
            error_scopes: Vec::new(),
            submitted_command_count: 0,
            native_device: None,
            native_queue: None,
        }));
        Self {
            queue: GPUQueue {
                device: Arc::clone(&inner),
            },
            label,
            features,
            limits,
            inner,
        }
    }

    fn native_device(&self) -> Option<Arc<wgpu::Device>> {
        self.inner
            .lock()
            .expect("GPUDevice mutex poisoned")
            .native_device
            .clone()
    }

    fn record_error(&self, filter: &str, message: impl Into<String>) {
        let entry = json!({
            "type": filter,
            "message": message.into(),
        });
        let mut state = self.inner.lock().expect("GPUDevice mutex poisoned");
        for (scope_filter, errors) in state.error_scopes.iter_mut().rev() {
            if scope_filter == filter {
                errors.push(entry);
                break;
            }
        }
    }

    pub fn create_shader_module(&self, descriptor: Value) -> GPUShaderModule {
        let code = desc_str(&descriptor, "code", "");
        let label = desc_label(&descriptor);
        let mut messages = Vec::new();
        let mut native = None;

        if code.trim().is_empty() {
            messages.push(json!({
                "type": "error",
                "message": "WGSL shader source code is empty",
                "lineNum": 0,
                "linePos": 0,
                "offset": 0,
                "length": 0,
            }));
            self.record_error("validation", "WGSL shader source code is empty");
        } else if let Some(dev) = self.native_device() {
            let shader_label = if label.is_empty() {
                None
            } else {
                Some(label.as_str())
            };
            let (module, err) = with_validation_scope(&dev, || {
                dev.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: shader_label,
                    source: wgpu::ShaderSource::Wgsl(Cow::Owned(code.clone())),
                })
            });
            if let Some(err) = err {
                let msg = err.to_string();
                messages.push(json!({
                    "type": "error",
                    "message": msg,
                    "lineNum": 0,
                    "linePos": 0,
                    "offset": 0,
                    "length": 0,
                }));
                self.record_error("validation", msg);
            } else {
                native = Some(Arc::new(module));
            }
        }

        GPUShaderModule {
            code,
            label,
            inner: Arc::new(Mutex::new(GPUShaderModuleState { native, messages })),
        }
    }

    pub fn create_buffer(&self, descriptor: Value) -> GPUBuffer {
        let size_f64 = desc_f64(&descriptor, "size", 0.0).max(0.0);
        let size_usize = f64_to_usize(size_f64);
        let size_u64 = f64_to_u64(size_f64);
        let usage_f64 = desc_f64(&descriptor, "usage", 0.0).max(0.0);
        let usage_u32 = f64_to_u32(usage_f64);
        let label = desc_label(&descriptor);
        let mapped_at_creation = desc_bool(&descriptor, "mappedAtCreation", false);

        let mut native = None;
        if let (Some(dev), Some(wgpu_usage)) =
            (self.native_device(), js_buffer_usage_to_wgpu(usage_u32))
            && size_u64 <= dev.limits().max_buffer_size
        {
            let buf_label = if label.is_empty() {
                None
            } else {
                Some(label.as_str())
            };
            let (buf, err) = with_validation_scope(&dev, || {
                dev.create_buffer(&wgpu::BufferDescriptor {
                    label: buf_label,
                    size: size_u64,
                    usage: wgpu_usage,
                    mapped_at_creation: false,
                })
            });
            if err.is_none() {
                native = Some(Arc::new(buf));
            }
        }

        GPUBuffer {
            size: size_u64 as f64,
            usage: usage_f64,
            label,
            inner: Arc::new(Mutex::new(GPUBufferState {
                bytes: vec![0u8; size_usize],
                mapped: mapped_at_creation,
                map_mode: if mapped_at_creation {
                    GPUMapMode::WRITE
                } else {
                    0.0
                },
                destroyed: false,
                native,
                usage_bits: usage_u32,
            })),
        }
    }

    pub fn create_texture(&self, descriptor: Value) -> GPUTexture {
        let size_val = descriptor.get("size").unwrap_or(&Value::Null);
        let (width, height, depth) = parse_extent3d(size_val);
        let format = desc_str(&descriptor, "format", "rgba8unorm");
        let usage_f64 = desc_f64(&descriptor, "usage", 0.0).max(0.0);
        let usage_u32 = f64_to_u32(usage_f64);
        let mip_level_count = f64_to_u32(desc_f64(&descriptor, "mipLevelCount", 1.0)).max(1);
        let sample_count = f64_to_u32(desc_f64(&descriptor, "sampleCount", 1.0)).max(1);
        let dimension = desc_str(&descriptor, "dimension", "2d");
        let label = desc_label(&descriptor);

        let mut native = None;
        if let (Some(dev), Some(wgpu_format)) =
            (self.native_device(), parse_texture_format(&format))
        {
            let wgpu_usage = js_texture_usage_to_wgpu(usage_u32);
            if !wgpu_usage.is_empty() {
                let tex_label = if label.is_empty() {
                    None
                } else {
                    Some(label.as_str())
                };
                let (tex, err) = with_validation_scope(&dev, || {
                    dev.create_texture(&wgpu::TextureDescriptor {
                        label: tex_label,
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: depth,
                        },
                        mip_level_count,
                        sample_count,
                        dimension: parse_texture_dimension(&dimension),
                        format: wgpu_format,
                        usage: wgpu_usage,
                        view_formats: &[],
                    })
                });
                if err.is_none() {
                    native = Some(Arc::new(tex));
                }
            }
        }

        GPUTexture {
            width: width as f64,
            height: height as f64,
            depth_or_array_layers: depth as f64,
            format,
            usage: usage_f64,
            mip_level_count: mip_level_count as f64,
            sample_count: sample_count as f64,
            dimension,
            label,
            inner: Arc::new(Mutex::new(GPUTextureState {
                destroyed: false,
                native,
            })),
        }
    }

    pub fn create_sampler(&self, descriptor: Value) -> GPUSampler {
        let label = desc_label(&descriptor);
        let mut native = None;

        if let Some(dev) = self.native_device() {
            let samp_label = if label.is_empty() {
                None
            } else {
                Some(label.as_str())
            };
            let address_mode_u = parse_address_mode(&desc_str(&descriptor, "addressModeU", ""));
            let address_mode_v = parse_address_mode(&desc_str(&descriptor, "addressModeV", ""));
            let address_mode_w = parse_address_mode(&desc_str(&descriptor, "addressModeW", ""));
            let mag_filter = parse_filter_mode(&desc_str(&descriptor, "magFilter", ""));
            let min_filter = parse_filter_mode(&desc_str(&descriptor, "minFilter", ""));
            let mipmap_filter = parse_filter_mode(&desc_str(&descriptor, "mipmapFilter", ""));
            let lod_min_clamp = desc_f64(&descriptor, "lodMinClamp", 0.0) as f32;
            let lod_max_clamp = desc_f64(&descriptor, "lodMaxClamp", 32.0) as f32;
            let compare = parse_compare_function(&desc_str(&descriptor, "compare", ""));
            let anisotropy_clamp =
                f64_to_u32(desc_f64(&descriptor, "maxAnisotropy", 1.0)).clamp(1, 16) as u16;

            let (sampler, err) = with_validation_scope(&dev, || {
                dev.create_sampler(&wgpu::SamplerDescriptor {
                    label: samp_label,
                    address_mode_u,
                    address_mode_v,
                    address_mode_w,
                    mag_filter,
                    min_filter,
                    mipmap_filter,
                    lod_min_clamp,
                    lod_max_clamp,
                    compare,
                    anisotropy_clamp,
                    border_color: None,
                })
            });
            if err.is_none() {
                native = Some(Arc::new(sampler));
            }
        }

        GPUSampler {
            label,
            descriptor,
            inner: Arc::new(Mutex::new(GPUSamplerState { native })),
        }
    }

    pub fn create_bind_group_layout(&self, descriptor: Value) -> GPUBindGroupLayout {
        GPUBindGroupLayout {
            label: desc_label(&descriptor),
            descriptor,
        }
    }

    pub fn create_bind_group(&self, descriptor: Value) -> GPUBindGroup {
        GPUBindGroup {
            label: desc_label(&descriptor),
            descriptor,
        }
    }

    pub fn create_pipeline_layout(&self, descriptor: Value) -> GPUPipelineLayout {
        GPUPipelineLayout {
            label: desc_label(&descriptor),
            descriptor,
        }
    }

    pub fn create_render_pipeline(&self, descriptor: Value) -> GPURenderPipeline {
        GPURenderPipeline {
            label: desc_label(&descriptor),
            descriptor,
        }
    }

    pub async fn create_render_pipeline_async(&self, descriptor: Value) -> GPURenderPipeline {
        self.create_render_pipeline(descriptor)
    }

    pub fn create_compute_pipeline(&self, descriptor: Value) -> GPUComputePipeline {
        GPUComputePipeline {
            label: desc_label(&descriptor),
            descriptor,
        }
    }

    pub async fn create_compute_pipeline_async(&self, descriptor: Value) -> GPUComputePipeline {
        self.create_compute_pipeline(descriptor)
    }

    pub fn create_command_encoder(&self, descriptor: Value) -> GPUCommandEncoder {
        let label = desc_label(&descriptor);
        let native = self.native_device().map(|dev| {
            dev.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: if label.is_empty() {
                    None
                } else {
                    Some(label.as_str())
                },
            })
        });
        GPUCommandEncoder {
            label,
            inner: Arc::new(Mutex::new(GPUCommandEncoderState {
                commands: Vec::new(),
                native,
                device: Arc::clone(&self.inner),
            })),
        }
    }

    pub fn create_render_bundle_encoder(&self, descriptor: Value) -> GPURenderBundleEncoder {
        GPURenderBundleEncoder {
            label: desc_label(&descriptor),
            inner: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn create_query_set(&self, descriptor: Value) -> GPUQuerySet {
        let label = desc_label(&descriptor);
        let query_type = desc_str(&descriptor, "type", "occlusion");
        let count = f64_to_u32(desc_f64(&descriptor, "count", 0.0)) as f64;
        GPUQuerySet {
            label,
            query_type,
            count,
            inner: Arc::new(Mutex::new(GPUQuerySetState { destroyed: false })),
        }
    }

    pub fn push_error_scope(&self, filter: impl Into<String>) {
        let mut state = self.inner.lock().expect("GPUDevice mutex poisoned");
        state.error_scopes.push((filter.into(), Vec::new()));
    }

    pub async fn pop_error_scope(&self) -> Option<Value> {
        let mut state = self.inner.lock().expect("GPUDevice mutex poisoned");
        state
            .error_scopes
            .pop()
            .and_then(|(_, mut errors)| errors.drain(..).next())
    }

    pub fn destroy(&self) {
        let mut state = self.inner.lock().expect("GPUDevice mutex poisoned");
        state.destroyed = true;
    }

    pub fn has_native_wgpu(&self) -> bool {
        self.inner
            .lock()
            .expect("GPUDevice mutex poisoned")
            .native_device
            .is_some()
    }

    pub fn submitted_command_count(&self) -> usize {
        self.inner
            .lock()
            .expect("GPUDevice mutex poisoned")
            .submitted_command_count
    }
}

/// WebGPU `GPUQueue` supporting staging writes, native `wgpu::Queue` uploads, and command submission.
#[derive(Debug, Clone)]
pub struct GPUQueue {
    device: Arc<Mutex<GPUDeviceState>>,
}

impl GPUQueue {
    pub fn write_buffer<T: WebGpuBytes>(&self, buffer: &GPUBuffer, buffer_offset: f64, data: T) {
        let bytes = data.to_webgpu_bytes();
        self.write_buffer_bytes(buffer, f64_to_usize(buffer_offset), &bytes);
    }

    pub fn write_buffer_slice<T: WebGpuBytes>(
        &self,
        buffer: &GPUBuffer,
        buffer_offset: f64,
        data: T,
        data_offset: f64,
        size: f64,
    ) {
        let bytes = data.to_webgpu_bytes();
        let start = f64_to_usize(data_offset).min(bytes.len());
        let end = start.saturating_add(f64_to_usize(size)).min(bytes.len());
        self.write_buffer_bytes(buffer, f64_to_usize(buffer_offset), &bytes[start..end]);
    }

    fn write_buffer_bytes(&self, buffer: &GPUBuffer, offset: usize, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let native_info = {
            let mut state = buffer.inner.lock().expect("GPUBuffer mutex poisoned");
            if state.destroyed || offset >= state.bytes.len() {
                return;
            }
            let copy_len = bytes.len().min(state.bytes.len() - offset);
            state.bytes[offset..offset + copy_len].copy_from_slice(&bytes[..copy_len]);
            let can_write_native = state.usage_bits & (GPUBufferUsage::COPY_DST as u32) != 0
                && offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                && copy_len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize);
            if can_write_native {
                state.native.clone().map(|buf| (buf, copy_len))
            } else {
                None
            }
        };

        if let Some((native_buf, copy_len)) = native_info {
            let native_queue = self
                .device
                .lock()
                .expect("GPUDevice mutex poisoned")
                .native_queue
                .clone();
            if let Some(queue) = native_queue {
                queue.write_buffer(&native_buf, offset as u64, &bytes[..copy_len]);
            }
        }
    }

    pub fn write_texture<T: WebGpuBytes>(
        &self,
        _destination: Value,
        _data: T,
        _data_layout: Value,
        _size: Value,
    ) {
        // Stateful no-op for headless/virtual textures; full destination binding is handled
        // when native textures are paired with copy commands.
    }

    pub fn copy_external_image_to_texture(
        &self,
        _source: Value,
        _destination: Value,
        _copy_size: Value,
    ) {
        // Stateful no-op mirroring WebGPU's external image copy entrypoint.
    }

    pub fn submit(&self, command_buffers: Vec<GPUCommandBuffer>) {
        let mut native_cmds = Vec::new();
        for cmd in &command_buffers {
            if let Some(native) = cmd
                .native
                .lock()
                .expect("GPUCommandBuffer mutex poisoned")
                .take()
            {
                native_cmds.push(native);
            }
        }

        let native_queue = {
            let mut state = self.device.lock().expect("GPUDevice mutex poisoned");
            state.submitted_command_count += command_buffers.len();
            state.native_queue.clone()
        };

        if !native_cmds.is_empty()
            && let Some(queue) = native_queue
        {
            queue.submit(native_cmds);
        }
    }

    pub async fn on_submitted_work_done(&self) {
        let native_device = self
            .device
            .lock()
            .expect("GPUDevice mutex poisoned")
            .native_device
            .clone();
        if let Some(dev) = native_device {
            dev.poll(wgpu::Maintain::Wait);
        }
    }
}

// ---------------------------------------------------------------------------
// Resources: Buffer, Texture, TextureView, Sampler, ShaderModule, QuerySet
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct GPUBufferState {
    bytes: Vec<u8>,
    mapped: bool,
    map_mode: f64,
    destroyed: bool,
    native: Option<Arc<wgpu::Buffer>>,
    usage_bits: u32,
}

/// WebGPU `GPUBuffer` with CPU staging bytes and optional native `wgpu::Buffer`.
#[derive(Debug, Clone)]
pub struct GPUBuffer {
    pub size: f64,
    pub usage: f64,
    pub label: String,
    inner: Arc<Mutex<GPUBufferState>>,
}

impl GPUBuffer {
    pub async fn map_async(&self, mode: f64) {
        let mut state = self.inner.lock().expect("GPUBuffer mutex poisoned");
        if !state.destroyed {
            state.mapped = true;
            state.map_mode = mode;
        }
    }

    pub fn get_mapped_range(&self) -> ArrayBuffer {
        let state = self.inner.lock().expect("GPUBuffer mutex poisoned");
        ArrayBuffer::from_bytes(state.bytes.clone())
    }

    pub fn unmap(&self) {
        let mut state = self.inner.lock().expect("GPUBuffer mutex poisoned");
        state.mapped = false;
        state.map_mode = 0.0;
    }

    pub fn destroy(&self) {
        let mut state = self.inner.lock().expect("GPUBuffer mutex poisoned");
        state.destroyed = true;
        state.mapped = false;
        if let Some(native) = state.native.take() {
            native.destroy();
        }
    }

    pub fn read_bytes(&self) -> Vec<u8> {
        self.inner
            .lock()
            .expect("GPUBuffer mutex poisoned")
            .bytes
            .clone()
    }
}

#[derive(Debug)]
struct GPUTextureState {
    destroyed: bool,
    native: Option<Arc<wgpu::Texture>>,
}

/// WebGPU `GPUTexture` with optional native `wgpu::Texture`.
#[derive(Debug, Clone)]
pub struct GPUTexture {
    pub width: f64,
    pub height: f64,
    pub depth_or_array_layers: f64,
    pub format: String,
    pub usage: f64,
    pub mip_level_count: f64,
    pub sample_count: f64,
    pub dimension: String,
    pub label: String,
    inner: Arc<Mutex<GPUTextureState>>,
}

impl GPUTexture {
    pub fn create_view(&self, descriptor: Value) -> GPUTextureView {
        let label = desc_label(&descriptor);
        let format = desc_str(&descriptor, "format", &self.format);
        let dimension = desc_str(&descriptor, "dimension", &self.dimension);
        let base_mip_level = f64_to_u32(desc_f64(&descriptor, "baseMipLevel", 0.0));
        let mip_level_count = descriptor
            .get("mipLevelCount")
            .and_then(Value::as_f64)
            .map(f64_to_u32);
        let base_array_layer = f64_to_u32(desc_f64(&descriptor, "baseArrayLayer", 0.0));
        let array_layer_count = descriptor
            .get("arrayLayerCount")
            .and_then(Value::as_f64)
            .map(f64_to_u32);
        let aspect = desc_str(&descriptor, "aspect", "all");

        let native = self
            .inner
            .lock()
            .expect("GPUTexture mutex poisoned")
            .native
            .clone()
            .map(|tex| {
                let view_label = if label.is_empty() {
                    None
                } else {
                    Some(label.as_str())
                };
                let wgpu_aspect = match aspect.as_str() {
                    "depth-only" => wgpu::TextureAspect::DepthOnly,
                    "stencil-only" => wgpu::TextureAspect::StencilOnly,
                    _ => wgpu::TextureAspect::All,
                };
                let view = tex.create_view(&wgpu::TextureViewDescriptor {
                    label: view_label,
                    format: parse_texture_format(&format),
                    dimension: None,
                    aspect: wgpu_aspect,
                    base_mip_level,
                    mip_level_count,
                    base_array_layer,
                    array_layer_count,
                    usage: None,
                });
                Arc::new(view)
            });

        GPUTextureView {
            label,
            format,
            dimension,
            base_mip_level: base_mip_level as f64,
            mip_level_count: mip_level_count
                .map(|c| c as f64)
                .unwrap_or(self.mip_level_count),
            base_array_layer: base_array_layer as f64,
            array_layer_count: array_layer_count
                .map(|c| c as f64)
                .unwrap_or(self.depth_or_array_layers),
            aspect,
            inner: Arc::new(Mutex::new(GPUTextureViewState { native })),
        }
    }

    pub fn destroy(&self) {
        let mut state = self.inner.lock().expect("GPUTexture mutex poisoned");
        state.destroyed = true;
        if let Some(native) = state.native.take() {
            native.destroy();
        }
    }
}

#[derive(Debug)]
struct GPUTextureViewState {
    #[allow(dead_code)]
    native: Option<Arc<wgpu::TextureView>>,
}

/// WebGPU `GPUTextureView`.
#[derive(Debug, Clone)]
pub struct GPUTextureView {
    pub label: String,
    pub format: String,
    pub dimension: String,
    pub base_mip_level: f64,
    pub mip_level_count: f64,
    pub base_array_layer: f64,
    pub array_layer_count: f64,
    pub aspect: String,
    #[allow(dead_code)]
    inner: Arc<Mutex<GPUTextureViewState>>,
}

#[derive(Debug)]
struct GPUSamplerState {
    #[allow(dead_code)]
    native: Option<Arc<wgpu::Sampler>>,
}

/// WebGPU `GPUSampler`.
#[derive(Debug, Clone)]
pub struct GPUSampler {
    pub label: String,
    pub descriptor: Value,
    #[allow(dead_code)]
    inner: Arc<Mutex<GPUSamplerState>>,
}

#[derive(Debug)]
struct GPUShaderModuleState {
    #[allow(dead_code)]
    native: Option<Arc<wgpu::ShaderModule>>,
    messages: Vec<Value>,
}

/// WebGPU `GPUShaderModule` storing WGSL source code and compilation diagnostics.
#[derive(Debug, Clone)]
pub struct GPUShaderModule {
    pub code: String,
    pub label: String,
    inner: Arc<Mutex<GPUShaderModuleState>>,
}

impl GPUShaderModule {
    pub async fn get_compilation_info(&self) -> Value {
        let messages = self
            .inner
            .lock()
            .expect("GPUShaderModule mutex poisoned")
            .messages
            .clone();
        json!({ "messages": messages })
    }
}

#[derive(Debug)]
struct GPUQuerySetState {
    destroyed: bool,
}

/// WebGPU `GPUQuerySet`.
#[derive(Debug, Clone)]
pub struct GPUQuerySet {
    pub label: String,
    pub query_type: String,
    pub count: f64,
    inner: Arc<Mutex<GPUQuerySetState>>,
}

impl GPUQuerySet {
    pub fn destroy(&self) {
        self.inner
            .lock()
            .expect("GPUQuerySet mutex poisoned")
            .destroyed = true;
    }
}

// ---------------------------------------------------------------------------
// Bind groups & Pipelines
// ---------------------------------------------------------------------------

/// WebGPU `GPUBindGroupLayout`.
#[derive(Debug, Clone)]
pub struct GPUBindGroupLayout {
    pub label: String,
    pub descriptor: Value,
}

/// WebGPU `GPUBindGroup`.
#[derive(Debug, Clone)]
pub struct GPUBindGroup {
    pub label: String,
    pub descriptor: Value,
}

/// WebGPU `GPUPipelineLayout`.
#[derive(Debug, Clone)]
pub struct GPUPipelineLayout {
    pub label: String,
    pub descriptor: Value,
}

/// WebGPU `GPURenderPipeline`.
#[derive(Debug, Clone)]
pub struct GPURenderPipeline {
    pub label: String,
    pub descriptor: Value,
}

impl GPURenderPipeline {
    pub fn get_bind_group_layout(&self, index: f64) -> GPUBindGroupLayout {
        GPUBindGroupLayout {
            label: format!("{}[bindGroupLayout:{}]", self.label, f64_to_u32(index)),
            descriptor: json!({ "index": index }),
        }
    }
}

/// WebGPU `GPUComputePipeline`.
#[derive(Debug, Clone)]
pub struct GPUComputePipeline {
    pub label: String,
    pub descriptor: Value,
}

impl GPUComputePipeline {
    pub fn get_bind_group_layout(&self, index: f64) -> GPUBindGroupLayout {
        GPUBindGroupLayout {
            label: format!("{}[bindGroupLayout:{}]", self.label, f64_to_u32(index)),
            descriptor: json!({ "index": index }),
        }
    }
}

// ---------------------------------------------------------------------------
// Render bundles & Command recording
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum RenderCommand {
    SetPipeline(String),
    SetBindGroup(u32, String),
    SetVertexBuffer(u32, String),
    SetIndexBuffer(String, String),
    SetViewport(f64, f64, f64, f64, f64, f64),
    SetScissorRect(u32, u32, u32, u32),
    SetBlendConstant(Value),
    SetStencilReference(u32),
    Draw(u32, u32, u32, u32),
    DrawIndexed(u32, u32, u32, i32, u32),
    DrawIndirect(String, u64),
    DrawIndexedIndirect(String, u64),
    ExecuteBundles(usize),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum ComputeCommand {
    SetPipeline(String),
    SetBindGroup(u32, String),
    DispatchWorkgroups(u32, u32, u32),
    DispatchWorkgroupsIndirect(String, u64),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum EncodedCommand {
    RenderPass {
        label: String,
        commands: Vec<RenderCommand>,
    },
    ComputePass {
        label: String,
        commands: Vec<ComputeCommand>,
    },
    CopyBufferToBuffer {
        src_offset: u64,
        dst_offset: u64,
        size: u64,
    },
    CopyBufferToTexture,
    CopyTextureToBuffer,
    CopyTextureToTexture,
    ClearBuffer {
        offset: u64,
        size: u64,
    },
    ResolveQuerySet {
        first_query: u32,
        query_count: u32,
        destination_offset: u64,
    },
    WriteTimestamp {
        query_index: u32,
    },
}

/// WebGPU `GPURenderBundle`.
#[derive(Debug, Clone)]
pub struct GPURenderBundle {
    pub label: String,
    commands: Arc<Vec<RenderCommand>>,
}

/// WebGPU `GPURenderBundleEncoder`.
#[derive(Debug, Clone)]
pub struct GPURenderBundleEncoder {
    pub label: String,
    inner: Arc<Mutex<Vec<RenderCommand>>>,
}

impl GPURenderBundleEncoder {
    pub fn set_pipeline(&self, pipeline: &GPURenderPipeline) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::SetPipeline(pipeline.label.clone()));
    }

    pub fn set_bind_group(&self, index: f64, bind_group: &GPUBindGroup) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::SetBindGroup(
                f64_to_u32(index),
                bind_group.label.clone(),
            ));
    }

    pub fn set_vertex_buffer(&self, slot: f64, buffer: &GPUBuffer) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::SetVertexBuffer(
                f64_to_u32(slot),
                buffer.label.clone(),
            ));
    }

    pub fn set_index_buffer(&self, buffer: &GPUBuffer, format: impl Into<String>) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::SetIndexBuffer(
                buffer.label.clone(),
                format.into(),
            ));
    }

    pub fn draw(
        &self,
        vertex_count: f64,
        instance_count: f64,
        first_vertex: f64,
        first_instance: f64,
    ) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::Draw(
                f64_to_u32(vertex_count),
                f64_to_u32(instance_count),
                f64_to_u32(first_vertex),
                f64_to_u32(first_instance),
            ));
    }

    pub fn draw_indexed(
        &self,
        index_count: f64,
        instance_count: f64,
        first_index: f64,
        base_vertex: f64,
        first_instance: f64,
    ) {
        self.inner
            .lock()
            .expect("GPURenderBundleEncoder mutex poisoned")
            .push(RenderCommand::DrawIndexed(
                f64_to_u32(index_count),
                f64_to_u32(instance_count),
                f64_to_u32(first_index),
                base_vertex as i32,
                f64_to_u32(first_instance),
            ));
    }

    pub fn finish(&self) -> GPURenderBundle {
        let commands = std::mem::take(
            &mut *self
                .inner
                .lock()
                .expect("GPURenderBundleEncoder mutex poisoned"),
        );
        GPURenderBundle {
            label: self.label.clone(),
            commands: Arc::new(commands),
        }
    }
}

struct GPUCommandEncoderState {
    commands: Vec<EncodedCommand>,
    native: Option<wgpu::CommandEncoder>,
    device: Arc<Mutex<GPUDeviceState>>,
}

impl std::fmt::Debug for GPUCommandEncoderState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GPUCommandEncoderState")
            .field("command_count", &self.commands.len())
            .field("has_native", &self.native.is_some())
            .finish()
    }
}

/// WebGPU `GPUCommandEncoder`.
#[derive(Debug, Clone)]
pub struct GPUCommandEncoder {
    pub label: String,
    inner: Arc<Mutex<GPUCommandEncoderState>>,
}

impl GPUCommandEncoder {
    pub fn begin_render_pass(&self, descriptor: Value) -> GPURenderPassEncoder {
        GPURenderPassEncoder {
            label: desc_label(&descriptor),
            encoder: Arc::clone(&self.inner),
            commands: Arc::new(Mutex::new(Vec::new())),
            ended: Arc::new(Mutex::new(false)),
        }
    }

    pub fn begin_compute_pass(&self, descriptor: Value) -> GPUComputePassEncoder {
        GPUComputePassEncoder {
            label: desc_label(&descriptor),
            encoder: Arc::clone(&self.inner),
            commands: Arc::new(Mutex::new(Vec::new())),
            ended: Arc::new(Mutex::new(false)),
        }
    }

    pub fn copy_buffer_to_buffer(
        &self,
        src: &GPUBuffer,
        src_offset: f64,
        dst: &GPUBuffer,
        dst_offset: f64,
        size: f64,
    ) {
        let s_off = f64_to_usize(src_offset);
        let d_off = f64_to_usize(dst_offset);
        let len = f64_to_usize(size);

        // Perform actual CPU-side copy between staging buffers, avoiding deadlock on self-copy.
        let native_pair = if Arc::ptr_eq(&src.inner, &dst.inner) {
            let mut buf = src.inner.lock().expect("GPUBuffer mutex poisoned");
            if !buf.destroyed && s_off <= buf.bytes.len() && d_off <= buf.bytes.len() {
                let copy_len = len
                    .min(buf.bytes.len() - s_off)
                    .min(buf.bytes.len() - d_off);
                buf.bytes.copy_within(s_off..s_off + copy_len, d_off);
            }
            None
        } else {
            let (copied, src_native, src_ok) = {
                let src_state = src.inner.lock().expect("GPUBuffer mutex poisoned");
                if src_state.destroyed || s_off >= src_state.bytes.len() {
                    (Vec::new(), None, false)
                } else {
                    let copy_len = len.min(src_state.bytes.len() - s_off);
                    let slice = src_state.bytes[s_off..s_off + copy_len].to_vec();
                    let ok = src_state.usage_bits & (GPUBufferUsage::COPY_SRC as u32) != 0
                        && s_off.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                        && copy_len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                        && s_off + copy_len <= src_state.bytes.len();
                    (slice, src_state.native.clone(), ok)
                }
            };

            let (dst_native, dst_ok) = {
                let mut dst_state = dst.inner.lock().expect("GPUBuffer mutex poisoned");
                if dst_state.destroyed || d_off >= dst_state.bytes.len() || copied.is_empty() {
                    (None, false)
                } else {
                    let copy_len = copied.len().min(dst_state.bytes.len() - d_off);
                    dst_state.bytes[d_off..d_off + copy_len].copy_from_slice(&copied[..copy_len]);
                    let ok = dst_state.usage_bits & (GPUBufferUsage::COPY_DST as u32) != 0
                        && d_off.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                        && copy_len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                        && copy_len == len;
                    (dst_state.native.clone(), ok)
                }
            };

            if src_ok && dst_ok {
                src_native.zip(dst_native)
            } else {
                None
            }
        };

        let mut enc_state = self.inner.lock().expect("GPUCommandEncoder mutex poisoned");
        enc_state.commands.push(EncodedCommand::CopyBufferToBuffer {
            src_offset: s_off as u64,
            dst_offset: d_off as u64,
            size: len as u64,
        });
        if let (Some(native_enc), Some((src_buf, dst_buf))) =
            (enc_state.native.as_mut(), native_pair)
        {
            native_enc.copy_buffer_to_buffer(
                &src_buf,
                s_off as u64,
                &dst_buf,
                d_off as u64,
                len as u64,
            );
        }
    }

    pub fn copy_buffer_to_texture(&self, _source: Value, _destination: Value, _copy_size: Value) {
        self.inner
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::CopyBufferToTexture);
    }

    pub fn copy_texture_to_buffer(&self, _source: Value, _destination: Value, _copy_size: Value) {
        self.inner
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::CopyTextureToBuffer);
    }

    pub fn copy_texture_to_texture(&self, _source: Value, _destination: Value, _copy_size: Value) {
        self.inner
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::CopyTextureToTexture);
    }

    pub fn clear_buffer(&self, buffer: &GPUBuffer, offset: f64, size: f64) {
        let off = f64_to_usize(offset);
        let native_info = {
            let mut state = buffer.inner.lock().expect("GPUBuffer mutex poisoned");
            if !state.destroyed && off < state.bytes.len() {
                let clear_len = if size > 0.0 && size.is_finite() {
                    f64_to_usize(size).min(state.bytes.len() - off)
                } else {
                    state.bytes.len() - off
                };
                state.bytes[off..off + clear_len].fill(0);
                let ok = off.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
                    && clear_len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize);
                if ok {
                    state.native.clone().map(|b| (b, clear_len))
                } else {
                    None
                }
            } else {
                None
            }
        };

        let mut enc_state = self.inner.lock().expect("GPUCommandEncoder mutex poisoned");
        let recorded_size = native_info.as_ref().map(|(_, n)| *n as u64).unwrap_or(0);
        enc_state.commands.push(EncodedCommand::ClearBuffer {
            offset: off as u64,
            size: recorded_size,
        });
        if let (Some(native_enc), Some((buf, clear_len))) = (enc_state.native.as_mut(), native_info)
        {
            native_enc.clear_buffer(&buf, off as u64, Some(clear_len as u64));
        }
    }

    pub fn resolve_query_set(
        &self,
        _query_set: &GPUQuerySet,
        first_query: f64,
        query_count: f64,
        _destination: &GPUBuffer,
        destination_offset: f64,
    ) {
        self.inner
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::ResolveQuerySet {
                first_query: f64_to_u32(first_query),
                query_count: f64_to_u32(query_count),
                destination_offset: f64_to_u64(destination_offset),
            });
    }

    pub fn write_timestamp(&self, _query_set: &GPUQuerySet, query_index: f64) {
        self.inner
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::WriteTimestamp {
                query_index: f64_to_u32(query_index),
            });
    }

    pub fn finish(&self) -> GPUCommandBuffer {
        let mut enc_state = self.inner.lock().expect("GPUCommandEncoder mutex poisoned");
        let commands = std::mem::take(&mut enc_state.commands);
        let native_cmd = enc_state.native.take().and_then(|enc| {
            let native_device = enc_state
                .device
                .lock()
                .expect("GPUDevice mutex poisoned")
                .native_device
                .clone();
            if let Some(dev) = native_device {
                let (cmd, err) = with_validation_scope(&dev, || enc.finish());
                if err.is_none() { Some(cmd) } else { None }
            } else {
                None
            }
        });

        GPUCommandBuffer {
            label: self.label.clone(),
            commands: Arc::new(commands),
            native: Arc::new(Mutex::new(native_cmd)),
        }
    }
}

/// WebGPU `GPUCommandBuffer`.
#[derive(Debug, Clone)]
pub struct GPUCommandBuffer {
    pub label: String,
    commands: Arc<Vec<EncodedCommand>>,
    native: Arc<Mutex<Option<wgpu::CommandBuffer>>>,
}

impl GPUCommandBuffer {
    pub fn command_count(&self) -> usize {
        self.commands.len()
    }
}

// ---------------------------------------------------------------------------
// Pass encoders
// ---------------------------------------------------------------------------

/// WebGPU `GPURenderPassEncoder`.
#[derive(Debug, Clone)]
pub struct GPURenderPassEncoder {
    pub label: String,
    encoder: Arc<Mutex<GPUCommandEncoderState>>,
    commands: Arc<Mutex<Vec<RenderCommand>>>,
    ended: Arc<Mutex<bool>>,
}

impl GPURenderPassEncoder {
    pub fn set_pipeline(&self, pipeline: &GPURenderPipeline) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetPipeline(pipeline.label.clone()));
    }

    pub fn set_bind_group(&self, index: f64, bind_group: &GPUBindGroup) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetBindGroup(
                f64_to_u32(index),
                bind_group.label.clone(),
            ));
    }

    pub fn set_vertex_buffer(&self, slot: f64, buffer: &GPUBuffer) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetVertexBuffer(
                f64_to_u32(slot),
                buffer.label.clone(),
            ));
    }

    pub fn set_index_buffer(&self, buffer: &GPUBuffer, format: impl Into<String>) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetIndexBuffer(
                buffer.label.clone(),
                format.into(),
            ));
    }

    pub fn set_viewport(
        &self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        min_depth: f64,
        max_depth: f64,
    ) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetViewport(
                x, y, width, height, min_depth, max_depth,
            ));
    }

    pub fn set_scissor_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetScissorRect(
                f64_to_u32(x),
                f64_to_u32(y),
                f64_to_u32(width),
                f64_to_u32(height),
            ));
    }

    pub fn set_blend_constant(&self, color: Value) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetBlendConstant(color));
    }

    pub fn set_stencil_reference(&self, reference: f64) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::SetStencilReference(f64_to_u32(reference)));
    }

    pub fn draw(
        &self,
        vertex_count: f64,
        instance_count: f64,
        first_vertex: f64,
        first_instance: f64,
    ) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::Draw(
                f64_to_u32(vertex_count),
                f64_to_u32(instance_count),
                f64_to_u32(first_vertex),
                f64_to_u32(first_instance),
            ));
    }

    pub fn draw_indexed(
        &self,
        index_count: f64,
        instance_count: f64,
        first_index: f64,
        base_vertex: f64,
        first_instance: f64,
    ) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::DrawIndexed(
                f64_to_u32(index_count),
                f64_to_u32(instance_count),
                f64_to_u32(first_index),
                base_vertex as i32,
                f64_to_u32(first_instance),
            ));
    }

    pub fn draw_indirect(&self, indirect_buffer: &GPUBuffer, indirect_offset: f64) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::DrawIndirect(
                indirect_buffer.label.clone(),
                f64_to_u64(indirect_offset),
            ));
    }

    pub fn draw_indexed_indirect(&self, indirect_buffer: &GPUBuffer, indirect_offset: f64) {
        self.commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned")
            .push(RenderCommand::DrawIndexedIndirect(
                indirect_buffer.label.clone(),
                f64_to_u64(indirect_offset),
            ));
    }

    pub fn execute_bundles(&self, bundles: Vec<GPURenderBundle>) {
        let mut cmds = self
            .commands
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned");
        cmds.push(RenderCommand::ExecuteBundles(bundles.len()));
        for bundle in bundles {
            cmds.extend(bundle.commands.iter().cloned());
        }
    }

    pub fn end(&self) {
        let mut ended = self
            .ended
            .lock()
            .expect("GPURenderPassEncoder mutex poisoned");
        if *ended {
            return;
        }
        *ended = true;
        let commands = std::mem::take(
            &mut *self
                .commands
                .lock()
                .expect("GPURenderPassEncoder mutex poisoned"),
        );
        self.encoder
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::RenderPass {
                label: self.label.clone(),
                commands,
            });
    }
}

/// WebGPU `GPUComputePassEncoder`.
#[derive(Debug, Clone)]
pub struct GPUComputePassEncoder {
    pub label: String,
    encoder: Arc<Mutex<GPUCommandEncoderState>>,
    commands: Arc<Mutex<Vec<ComputeCommand>>>,
    ended: Arc<Mutex<bool>>,
}

impl GPUComputePassEncoder {
    pub fn set_pipeline(&self, pipeline: &GPUComputePipeline) {
        self.commands
            .lock()
            .expect("GPUComputePassEncoder mutex poisoned")
            .push(ComputeCommand::SetPipeline(pipeline.label.clone()));
    }

    pub fn set_bind_group(&self, index: f64, bind_group: &GPUBindGroup) {
        self.commands
            .lock()
            .expect("GPUComputePassEncoder mutex poisoned")
            .push(ComputeCommand::SetBindGroup(
                f64_to_u32(index),
                bind_group.label.clone(),
            ));
    }

    pub fn dispatch_workgroups(&self, x: f64, y: f64, z: f64) {
        self.commands
            .lock()
            .expect("GPUComputePassEncoder mutex poisoned")
            .push(ComputeCommand::DispatchWorkgroups(
                f64_to_u32(x),
                f64_to_u32(y),
                f64_to_u32(z),
            ));
    }

    pub fn dispatch_workgroups_indirect(&self, indirect_buffer: &GPUBuffer, indirect_offset: f64) {
        self.commands
            .lock()
            .expect("GPUComputePassEncoder mutex poisoned")
            .push(ComputeCommand::DispatchWorkgroupsIndirect(
                indirect_buffer.label.clone(),
                f64_to_u64(indirect_offset),
            ));
    }

    pub fn end(&self) {
        let mut ended = self
            .ended
            .lock()
            .expect("GPUComputePassEncoder mutex poisoned");
        if *ended {
            return;
        }
        *ended = true;
        let commands = std::mem::take(
            &mut *self
                .commands
                .lock()
                .expect("GPUComputePassEncoder mutex poisoned"),
        );
        self.encoder
            .lock()
            .expect("GPUCommandEncoder mutex poisoned")
            .commands
            .push(EncodedCommand::ComputePass {
                label: self.label.clone(),
                commands,
            });
    }
}

// ---------------------------------------------------------------------------
// GPUCanvasContext
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct GPUCanvasContextState {
    width: f64,
    height: f64,
    configured: bool,
    format: String,
    usage: f64,
    alpha_mode: String,
    config: Value,
}

/// WebGPU `GPUCanvasContext` returned by `canvas.getContext("webgpu")`.
#[derive(Debug, Clone)]
pub struct GPUCanvasContext {
    inner: Arc<Mutex<GPUCanvasContextState>>,
}

impl GPUCanvasContext {
    pub fn new(width: f64, height: f64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(GPUCanvasContextState {
                width: width.max(1.0),
                height: height.max(1.0),
                configured: false,
                format: "bgra8unorm".to_string(),
                usage: GPUTextureUsage::RENDER_ATTACHMENT,
                alpha_mode: "opaque".to_string(),
                config: Value::Null,
            })),
        }
    }

    pub fn configure(&self, config: Value) {
        let mut state = self.inner.lock().expect("GPUCanvasContext mutex poisoned");
        state.configured = true;
        state.format = desc_str(&config, "format", "bgra8unorm");
        state.usage = desc_f64(&config, "usage", GPUTextureUsage::RENDER_ATTACHMENT);
        state.alpha_mode = desc_str(&config, "alphaMode", "opaque");
        state.config = config;
    }

    pub fn unconfigure(&self) {
        let mut state = self.inner.lock().expect("GPUCanvasContext mutex poisoned");
        state.configured = false;
        state.config = Value::Null;
    }

    pub fn get_current_texture(&self) -> GPUTexture {
        let state = self.inner.lock().expect("GPUCanvasContext mutex poisoned");
        GPUTexture {
            width: state.width,
            height: state.height,
            depth_or_array_layers: 1.0,
            format: state.format.clone(),
            usage: state.usage,
            mip_level_count: 1.0,
            sample_count: 1.0,
            dimension: "2d".to_string(),
            label: "canvas-current-texture".to_string(),
            inner: Arc::new(Mutex::new(GPUTextureState {
                destroyed: false,
                native: None,
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn software_fallback_device_supports_staging_copy_and_scopes() {
        let adapter = GPUAdapter::software_fallback();
        assert!(adapter.is_fallback_adapter);
        let info = adapter.request_adapter_info().await;
        assert_eq!(info["backend"], "software");

        let device = adapter.request_device(json!({ "label": "sw-dev" })).await;
        assert!(!device.has_native_wgpu());
        assert_eq!(device.label, "sw-dev");

        device.push_error_scope("validation");
        let shader = device.create_shader_module(json!({ "code": "   " }));
        let info = shader.get_compilation_info().await;
        assert_eq!(info["messages"].as_array().map(Vec::len), Some(1));
        let err = device.pop_error_scope().await;
        assert!(err.is_some());

        let src = device.create_buffer(json!({
            "size": 16,
            "usage": GPUBufferUsage::COPY_SRC + GPUBufferUsage::COPY_DST,
        }));
        let dst = device.create_buffer(json!({
            "size": 16,
            "usage": GPUBufferUsage::COPY_DST + GPUBufferUsage::MAP_READ,
        }));
        device
            .queue
            .write_buffer(&src, 0.0, vec![1.0_f32, 2.0, 3.0, 4.0]);

        let enc = device.create_command_encoder(json!({}));
        enc.copy_buffer_to_buffer(&src, 0.0, &dst, 0.0, 16.0);
        // Also test self-copy doesn't deadlock.
        enc.copy_buffer_to_buffer(&src, 0.0, &src, 8.0, 8.0);
        device.queue.submit(vec![enc.finish()]);
        assert_eq!(device.submitted_command_count(), 1);

        dst.map_async(GPUMapMode::READ).await;
        assert_eq!(dst.get_mapped_range().to_vec(), dst.read_bytes());
        let expected: Vec<u8> = [1.0_f32, 2.0, 3.0, 4.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(dst.read_bytes(), expected);

        let src_bytes = src.read_bytes();
        assert_eq!(&src_bytes[8..16], &expected[0..8]);
    }
}
