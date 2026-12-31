//! Stateful pure-Rust WebGL2 runtime (`WebGL2RenderingContext`) for AOT-ported apps.
//!
//! Uses interior mutability (`Arc<Mutex<WebGL2State>>`) so methods take `&self`, matching
//! JavaScript reference semantics without requiring `&mut gl`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::js_web::{ArrayBuffer, Float32Array, Uint8Array};

// ---------------------------------------------------------------------------
// GL Constants (f64, matching JS number type)
// ---------------------------------------------------------------------------

macro_rules! define_gl_consts {
    ($($name:ident = $val:expr;)*) => {
        /// Top-level WebGL2 constants namespace (`f64`).
        pub mod gl_const {
            $(pub const $name: f64 = $val as f64;)*
        }

        impl WebGL2RenderingContext {
            $(pub const $name: f64 = $val as f64;)*
        }
    };
}

define_gl_consts! {
    // Texture units
    TEXTURE0 = 0x84C0;
    TEXTURE1 = 0x84C1;
    TEXTURE2 = 0x84C2;
    TEXTURE3 = 0x84C3;
    TEXTURE4 = 0x84C4;
    TEXTURE5 = 0x84C5;
    TEXTURE6 = 0x84C6;
    TEXTURE7 = 0x84C7;
    TEXTURE8 = 0x84C8;
    TEXTURE9 = 0x84C9;
    TEXTURE10 = 0x84CA;
    TEXTURE11 = 0x84CB;
    TEXTURE12 = 0x84CC;
    TEXTURE13 = 0x84CD;
    TEXTURE14 = 0x84CE;
    TEXTURE15 = 0x84CF;
    TEXTURE16 = 0x84D0;
    TEXTURE17 = 0x84D1;
    TEXTURE18 = 0x84D2;
    TEXTURE19 = 0x84D3;
    TEXTURE20 = 0x84D4;
    TEXTURE21 = 0x84D5;
    TEXTURE22 = 0x84D6;
    TEXTURE23 = 0x84D7;
    TEXTURE24 = 0x84D8;
    TEXTURE25 = 0x84D9;
    TEXTURE26 = 0x84DA;
    TEXTURE27 = 0x84DB;
    TEXTURE28 = 0x84DC;
    TEXTURE29 = 0x84DD;
    TEXTURE30 = 0x84DE;
    TEXTURE31 = 0x84DF;

    // Texture targets
    TEXTURE_2D = 0x0DE1;
    TEXTURE_3D = 0x806F;
    TEXTURE_2D_ARRAY = 0x8C1A;
    TEXTURE_CUBE_MAP = 0x8513;

    // Buffer targets & usage
    ARRAY_BUFFER = 0x8892;
    ELEMENT_ARRAY_BUFFER = 0x8893;
    UNIFORM_BUFFER = 0x8A11;
    PIXEL_PACK_BUFFER = 0x88EB;
    PIXEL_UNPACK_BUFFER = 0x88EC;
    STATIC_DRAW = 0x88E4;
    DYNAMIC_DRAW = 0x88E8;
    STREAM_DRAW = 0x88E0;
    STREAM_READ = 0x88EB;
    STREAM_COPY = 0x88E2;
    STATIC_COPY = 0x88E6;
    DYNAMIC_COPY = 0x88EA;
    PACK_ALIGNMENT = 0x0D05;
    UNPACK_ROW_LENGTH = 0x0CF2;
    UNPACK_SKIP_ROWS = 0x0CF3;
    UNPACK_SKIP_PIXELS = 0x0CF4;

    // Data types
    BYTE = 0x1400;
    UNSIGNED_BYTE = 0x1401;
    SHORT = 0x1402;
    UNSIGNED_SHORT = 0x1403;
    INT = 0x1404;
    UNSIGNED_INT = 0x1405;
    FLOAT = 0x1406;
    HALF_FLOAT = 0x140B;

    // Pixel formats & internal formats
    RGBA = 0x1908;
    RGB = 0x1907;
    RED = 0x1903;
    RG = 0x8227;
    RGBA8 = 0x8058;
    RGBA16F = 0x881A;
    RGBA32F = 0x8814;
    R8 = 0x8229;
    R16F = 0x822D;
    R32F = 0x822E;
    RG8 = 0x822B;
    RG16F = 0x822F;
    RG32F = 0x8230;
    DEPTH_COMPONENT = 0x1902;
    DEPTH_COMPONENT24 = 0x81A6;
    DEPTH_COMPONENT32F = 0x8CAC;

    // Primitive topologies
    POINTS = 0x0000;
    LINES = 0x0001;
    LINE_LOOP = 0x0002;
    LINE_STRIP = 0x0003;
    TRIANGLES = 0x0004;
    TRIANGLE_STRIP = 0x0005;
    TRIANGLE_FAN = 0x0006;

    // Shaders & programs
    VERTEX_SHADER = 0x8B31;
    FRAGMENT_SHADER = 0x8B30;
    COMPILE_STATUS = 0x8B81;
    LINK_STATUS = 0x8B82;

    // Clear bits
    COLOR_BUFFER_BIT = 0x4000;
    DEPTH_BUFFER_BIT = 0x0100;
    STENCIL_BUFFER_BIT = 0x0400;

    // Capabilities
    BLEND = 0x0BE2;
    DEPTH_TEST = 0x0B71;
    CULL_FACE = 0x0B44;
    SCISSOR_TEST = 0x0C11;

    // Blending & depth functions
    SRC_ALPHA = 0x0302;
    ONE_MINUS_SRC_ALPHA = 0x0303;
    ONE = 0x0001;
    ZERO = 0x0000;
    FUNC_ADD = 0x8006;
    LEQUAL = 0x0203;
    LESS = 0x0201;
    ALWAYS = 0x0207;

    // Texture sampling parameters
    LINEAR = 0x2601;
    NEAREST = 0x2600;
    LINEAR_MIPMAP_LINEAR = 0x2703;
    CLAMP_TO_EDGE = 0x812F;
    REPEAT = 0x2901;
    MIRRORED_REPEAT = 0x8370;
    TEXTURE_MIN_FILTER = 0x2801;
    TEXTURE_MAG_FILTER = 0x2800;
    TEXTURE_WRAP_S = 0x2802;
    TEXTURE_WRAP_T = 0x2803;
    TEXTURE_WRAP_R = 0x8072;

    // Pixel store parameters
    UNPACK_ALIGNMENT = 0x0CF5;
    UNPACK_FLIP_Y_WEBGL = 0x9240;

    // Framebuffers & renderbuffers
    FRAMEBUFFER = 0x8D40;
    READ_FRAMEBUFFER = 0x8CA8;
    DRAW_FRAMEBUFFER = 0x8CA9;
    RENDERBUFFER = 0x8D41;
    COLOR_ATTACHMENT0 = 0x8CE0;
    COLOR_ATTACHMENT1 = 0x8CE1;
    DEPTH_ATTACHMENT = 0x8D00;
    FRAMEBUFFER_COMPLETE = 0x8CD5;

    // Queries & sync
    QUERY_RESULT = 0x8866;
    QUERY_RESULT_AVAILABLE = 0x8867;
    ANY_SAMPLES_PASSED = 0x8C2F;
    TIME_ELAPSED_EXT = 0x88BF;
    ALREADY_SIGNALED = 0x911A;
    SYNC_GPU_COMMANDS_COMPLETE = 0x9117;
    CONDITION_SATISFIED = 0x92BB;
    TIMEOUT_EXPIRED = 0x9112;
    WAIT_FAILED = 0x92DC;

    // Errors & limits
    NO_ERROR = 0x0000;
    MAX_TEXTURE_SIZE = 0x0D33;
    MAX_3D_TEXTURE_SIZE = 0x8073;
    MAX_TEXTURE_IMAGE_UNITS = 0x8872;

    // Face culling & winding
    BACK = 0x0405;
    FRONT = 0x0404;
    CCW = 0x0901;
    CW = 0x0900;
}

// ---------------------------------------------------------------------------
// Typed Resource Handles
// ---------------------------------------------------------------------------

macro_rules! define_handle {
    ($($name:ident),* $(,)?) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
            pub struct $name(pub u64);

            impl $name {
                pub fn id(self) -> u64 {
                    self.0
                }
            }
        )*
    };
}

define_handle!(
    WebGLBuffer,
    WebGLTexture,
    WebGLProgram,
    WebGLShader,
    WebGLFramebuffer,
    WebGLRenderbuffer,
    WebGLVertexArrayObject,
    WebGLUniformLocation,
    WebGLQuery,
    WebGLSampler,
    WebGLSync,
    WebGLTransformFeedback,
);

// ---------------------------------------------------------------------------
// Flexible Data Upload Traits
// ---------------------------------------------------------------------------

/// Flexible floating-point/numeric slice input accepted by WebGL2 uniform setters.
pub trait GlFloatData {
    fn to_gl_f64_vec(&self) -> Vec<f64>;
}

impl GlFloatData for Vec<f64> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.clone()
    }
}

impl GlFloatData for &Vec<f64> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        (*self).clone()
    }
}

impl GlFloatData for &[f64] {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.to_vec()
    }
}

impl GlFloatData for Vec<f32> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for &Vec<f32> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for &[f32] {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for Vec<i32> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for &Vec<i32> {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for &[i32] {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.iter().map(|&v| v as f64).collect()
    }
}

impl GlFloatData for Float32Array {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.0.clone()
    }
}

impl GlFloatData for &Float32Array {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.0.clone()
    }
}

impl GlFloatData for Uint8Array {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.0.clone()
    }
}

impl GlFloatData for &Uint8Array {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        self.0.clone()
    }
}

impl GlFloatData for ArrayBuffer {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        let bytes = self.to_vec();
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&chunk| f32::from_le_bytes(chunk) as f64)
            .collect()
    }
}

impl GlFloatData for &ArrayBuffer {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        (*self).to_gl_f64_vec()
    }
}

impl GlFloatData for Value {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        match self {
            Value::Array(arr) => arr.iter().filter_map(|v| v.as_f64()).collect(),
            Value::Number(n) => n.as_f64().into_iter().collect(),
            _ => Vec::new(),
        }
    }
}

impl GlFloatData for &Value {
    fn to_gl_f64_vec(&self) -> Vec<f64> {
        (*self).to_gl_f64_vec()
    }
}

/// Flexible byte payload input accepted by WebGL2 buffer and texture uploads.
pub trait GlByteData {
    fn to_gl_bytes(&self) -> Vec<u8>;
}

impl GlByteData for Vec<u8> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        self.clone()
    }
}

impl GlByteData for &Vec<u8> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        (*self).clone()
    }
}

impl GlByteData for &[u8] {
    fn to_gl_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl GlByteData for Vec<f64> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f64_slice_to_f32_bytes(self)
    }
}

impl GlByteData for &Vec<f64> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f64_slice_to_f32_bytes(self)
    }
}

impl GlByteData for &[f64] {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f64_slice_to_f32_bytes(self)
    }
}

impl GlByteData for Vec<f32> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f32_slice_to_bytes(self)
    }
}

impl GlByteData for &Vec<f32> {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f32_slice_to_bytes(self)
    }
}

impl GlByteData for &[f32] {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f32_slice_to_bytes(self)
    }
}

impl GlByteData for Float32Array {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f64_slice_to_f32_bytes(&self.0)
    }
}

impl GlByteData for &Float32Array {
    fn to_gl_bytes(&self) -> Vec<u8> {
        f64_slice_to_f32_bytes(&self.0)
    }
}

impl GlByteData for Uint8Array {
    fn to_gl_bytes(&self) -> Vec<u8> {
        self.0
            .iter()
            .map(|&v| v.clamp(0.0, 255.0).round() as u8)
            .collect()
    }
}

impl GlByteData for &Uint8Array {
    fn to_gl_bytes(&self) -> Vec<u8> {
        (*self).to_gl_bytes()
    }
}

impl GlByteData for ArrayBuffer {
    fn to_gl_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl GlByteData for &ArrayBuffer {
    fn to_gl_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl GlByteData for Value {
    fn to_gl_bytes(&self) -> Vec<u8> {
        match self {
            Value::Array(arr) => {
                let vals: Vec<f64> = arr.iter().filter_map(|v| v.as_f64()).collect();
                f64_slice_to_f32_bytes(&vals)
            }
            _ => Vec::new(),
        }
    }
}

impl GlByteData for &Value {
    fn to_gl_bytes(&self) -> Vec<u8> {
        (*self).to_gl_bytes()
    }
}

fn f64_slice_to_f32_bytes(vals: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 4);
    for &v in vals {
        out.extend_from_slice(&(v as f32).to_le_bytes());
    }
    out
}

fn f32_slice_to_bytes(vals: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 4);
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// Internal State Records
// ---------------------------------------------------------------------------

/// Stored uniform value for inspection and debugging.
#[derive(Debug, Clone, PartialEq)]
pub enum UniformValue {
    Float([f64; 4], usize),
    Int([i64; 4], usize),
    Uint(u64),
    FloatVec(Vec<f64>),
    IntVec(Vec<i64>),
    Matrix {
        size: usize,
        transpose: bool,
        values: Vec<f64>,
    },
}

/// Tracked shader object state.
#[derive(Debug, Clone)]
pub struct ShaderRecord {
    pub kind: u32,
    pub source: String,
    pub compiled: bool,
    pub info_log: String,
}

/// Tracked program object state.
#[derive(Debug, Clone, Default)]
pub struct ProgramRecord {
    pub attached_shaders: Vec<u64>,
    pub linked: bool,
    pub info_log: String,
    pub uniform_locations: HashMap<String, u64>,
    pub attrib_locations: HashMap<String, i64>,
    pub uniform_block_indices: HashMap<String, u64>,
    pub uniform_block_bindings: HashMap<u64, u64>,
}

/// Tracked GPU buffer object state.
#[derive(Debug, Clone, Default)]
pub struct BufferRecord {
    pub usage: u32,
    pub data: Vec<u8>,
}

/// Tracked GPU texture object state.
#[derive(Debug, Clone, Default)]
pub struct TextureRecord {
    pub target: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub levels: u32,
    pub internal_format: u32,
    pub format: u32,
    pub data_type: u32,
    pub data: Vec<u8>,
    pub params_i: HashMap<u32, i64>,
    pub params_f: HashMap<u32, f64>,
    pub has_mipmaps: bool,
}

/// Vertex attribute binding recorded on a VAO.
#[derive(Debug, Clone, Default)]
pub struct VertexAttribState {
    pub enabled: bool,
    pub size: i64,
    pub data_type: u32,
    pub normalized: bool,
    pub stride: i64,
    pub offset: i64,
    pub integer: bool,
    pub divisor: u32,
    pub buffer: Option<u64>,
}

/// Tracked vertex array object state.
#[derive(Debug, Clone, Default)]
pub struct VaoRecord {
    pub attribs: HashMap<u32, VertexAttribState>,
    pub element_array_buffer: Option<u64>,
}

/// Tracked framebuffer attachment.
#[derive(Debug, Clone)]
pub enum FboAttachment {
    Texture {
        texture: u64,
        level: i64,
        layer: Option<i64>,
    },
    Renderbuffer(u64),
}

/// Tracked framebuffer object state.
#[derive(Debug, Clone, Default)]
pub struct FramebufferRecord {
    pub attachments: HashMap<u32, FboAttachment>,
    pub draw_buffers: Vec<u32>,
}

/// Tracked renderbuffer object state.
#[derive(Debug, Clone, Default)]
pub struct RenderbufferRecord {
    pub internal_format: u32,
    pub width: u32,
    pub height: u32,
}

/// Tracked query object state.
#[derive(Debug, Clone, Default)]
pub struct QueryRecord {
    pub target: Option<u32>,
    pub active: bool,
    pub result_available: bool,
    pub result: u64,
}

/// Full interior-mutable state behind [`WebGL2RenderingContext`].
#[derive(Debug, Clone)]
pub struct WebGL2State {
    next_id: u64,
    pub active_texture_unit: usize,
    pub bound_textures: HashMap<(usize, u32), u64>,
    pub bound_buffers: HashMap<u32, u64>,
    pub bound_buffer_bases: HashMap<(u32, u32), u64>,
    pub current_program: Option<u64>,
    pub bound_vao: Option<u64>,
    pub bound_framebuffer: Option<u64>,
    pub bound_read_framebuffer: Option<u64>,
    pub bound_renderbuffer: Option<u64>,
    pub buffers: HashMap<u64, BufferRecord>,
    pub textures: HashMap<u64, TextureRecord>,
    pub shaders: HashMap<u64, ShaderRecord>,
    pub programs: HashMap<u64, ProgramRecord>,
    pub uniform_values: HashMap<u64, UniformValue>,
    pub uniform_location_meta: HashMap<u64, (u64, String)>,
    pub vaos: HashMap<u64, VaoRecord>,
    pub framebuffers: HashMap<u64, FramebufferRecord>,
    pub renderbuffers: HashMap<u64, RenderbufferRecord>,
    pub queries: HashMap<u64, QueryRecord>,
    pub samplers: Vec<u64>,
    pub syncs: Vec<u64>,
    pub pixel_store: HashMap<u32, i64>,
    pub capabilities: HashMap<u32, bool>,
    pub viewport: [i64; 4],
    pub scissor: [i64; 4],
    pub clear_color: [f64; 4],
    pub clear_depth: f64,
    pub blend_func: [u32; 4],
    pub blend_equation: u32,
    pub depth_func: u32,
    pub depth_mask: bool,
    pub color_mask: [bool; 4],
    pub cull_face: u32,
    pub front_face: u32,
    pub draw_call_count: usize,
    pub last_error: u32,
    pub drawing_buffer_width: f64,
    pub drawing_buffer_height: f64,
    default_vao: VaoRecord,
}

impl Default for WebGL2State {
    fn default() -> Self {
        Self::new(300.0, 150.0)
    }
}

impl WebGL2State {
    fn new(width: f64, height: f64) -> Self {
        let w = width.max(0.0);
        let h = height.max(0.0);
        Self {
            next_id: 1,
            active_texture_unit: 0,
            bound_textures: HashMap::new(),
            bound_buffers: HashMap::new(),
            bound_buffer_bases: HashMap::new(),
            current_program: None,
            bound_vao: None,
            bound_framebuffer: None,
            bound_read_framebuffer: None,
            bound_renderbuffer: None,
            buffers: HashMap::new(),
            textures: HashMap::new(),
            shaders: HashMap::new(),
            programs: HashMap::new(),
            uniform_values: HashMap::new(),
            uniform_location_meta: HashMap::new(),
            vaos: HashMap::new(),
            framebuffers: HashMap::new(),
            renderbuffers: HashMap::new(),
            queries: HashMap::new(),
            samplers: Vec::new(),
            syncs: Vec::new(),
            pixel_store: HashMap::new(),
            capabilities: HashMap::new(),
            viewport: [0, 0, w as i64, h as i64],
            scissor: [0, 0, w as i64, h as i64],
            clear_color: [0.0, 0.0, 0.0, 0.0],
            clear_depth: 1.0,
            blend_func: [
                gl_const::ONE as u32,
                gl_const::ZERO as u32,
                gl_const::ONE as u32,
                gl_const::ZERO as u32,
            ],
            blend_equation: gl_const::FUNC_ADD as u32,
            depth_func: gl_const::LESS as u32,
            depth_mask: true,
            color_mask: [true, true, true, true],
            cull_face: gl_const::BACK as u32,
            front_face: gl_const::CCW as u32,
            draw_call_count: 0,
            last_error: gl_const::NO_ERROR as u32,
            drawing_buffer_width: w,
            drawing_buffer_height: h,
            default_vao: VaoRecord::default(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn active_vao_mut(&mut self) -> &mut VaoRecord {
        if let Some(id) = self.bound_vao
            && self.vaos.contains_key(&id)
        {
            return self.vaos.get_mut(&id).expect("checked key exists");
        }
        &mut self.default_vao
    }

    fn fbo_id_for_target(&self, target: u32) -> Option<u64> {
        if target == gl_const::READ_FRAMEBUFFER as u32 {
            self.bound_read_framebuffer
        } else {
            self.bound_framebuffer
        }
    }
}

// ---------------------------------------------------------------------------
// WebGL2RenderingContext
// ---------------------------------------------------------------------------

/// Stateful pure-Rust `WebGL2RenderingContext`.
#[derive(Debug, Clone)]
pub struct WebGL2RenderingContext {
    state: Arc<Mutex<WebGL2State>>,
    pub drawing_buffer_width: f64,
    pub drawing_buffer_height: f64,
}

impl Default for WebGL2RenderingContext {
    fn default() -> Self {
        Self::new(300.0, 150.0)
    }
}

impl PartialEq for WebGL2RenderingContext {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}

impl WebGL2RenderingContext {
    pub fn new(width: f64, height: f64) -> Self {
        let w = width.max(0.0);
        let h = height.max(0.0);
        Self {
            state: Arc::new(Mutex::new(WebGL2State::new(w, h))),
            drawing_buffer_width: w,
            drawing_buffer_height: h,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, WebGL2State> {
        self.state.lock().expect("WebGL2 state mutex poisoned")
    }

    pub fn set_drawing_buffer_size(&mut self, width: f64, height: f64) {
        let w = width.max(0.0);
        let h = height.max(0.0);
        self.drawing_buffer_width = w;
        self.drawing_buffer_height = h;
        let mut st = self.lock();
        st.drawing_buffer_width = w;
        st.drawing_buffer_height = h;
    }

    // --- Buffers ---

    pub fn create_buffer(&self) -> WebGLBuffer {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.buffers.insert(id, BufferRecord::default());
        WebGLBuffer(id)
    }

    pub fn delete_buffer(&self, buffer: impl Into<Option<WebGLBuffer>>) {
        let Some(buf) = buffer.into() else { return };
        let mut st = self.lock();
        st.buffers.remove(&buf.0);
        st.bound_buffers.retain(|_, v| *v != buf.0);
        st.bound_buffer_bases.retain(|_, v| *v != buf.0);
    }

    pub fn bind_buffer(&self, target: f64, buffer: impl Into<Option<WebGLBuffer>>) {
        let target_u = target as u32;
        let mut st = self.lock();
        match buffer.into() {
            Some(buf) if buf.0 != 0 => {
                st.bound_buffers.insert(target_u, buf.0);
                if target_u == Self::ELEMENT_ARRAY_BUFFER as u32 {
                    st.active_vao_mut().element_array_buffer = Some(buf.0);
                }
            }
            _ => {
                st.bound_buffers.remove(&target_u);
                if target_u == Self::ELEMENT_ARRAY_BUFFER as u32 {
                    st.active_vao_mut().element_array_buffer = None;
                }
            }
        }
    }

    pub fn bind_buffer_base(
        &self,
        target: f64,
        index: f64,
        buffer: impl Into<Option<WebGLBuffer>>,
    ) {
        let key = (target as u32, index.max(0.0) as u32);
        let mut st = self.lock();
        match buffer.into() {
            Some(buf) if buf.0 != 0 => {
                st.bound_buffer_bases.insert(key, buf.0);
                st.bound_buffers.insert(target as u32, buf.0);
            }
            _ => {
                st.bound_buffer_bases.remove(&key);
            }
        }
    }

    pub fn buffer_data(&self, target: f64, src_data: impl GlByteData, usage: f64) {
        let bytes = src_data.to_gl_bytes();
        let target_u = target as u32;
        let mut st = self.lock();
        let Some(&buf_id) = st.bound_buffers.get(&target_u) else {
            return;
        };
        if let Some(rec) = st.buffers.get_mut(&buf_id) {
            rec.usage = usage as u32;
            rec.data = bytes;
        }
    }

    pub fn buffer_sub_data(&self, target: f64, dst_byte_offset: f64, src_data: impl GlByteData) {
        let bytes = src_data.to_gl_bytes();
        let off = dst_byte_offset.max(0.0) as usize;
        let target_u = target as u32;
        let mut st = self.lock();
        let Some(&buf_id) = st.bound_buffers.get(&target_u) else {
            return;
        };
        if let Some(rec) = st.buffers.get_mut(&buf_id) {
            let end = off.saturating_add(bytes.len());
            if end > rec.data.len() {
                rec.data.resize(end, 0);
            }
            rec.data[off..end].copy_from_slice(&bytes);
        }
    }

    // --- Shaders & Programs ---

    pub fn create_shader(&self, kind: f64) -> WebGLShader {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.shaders.insert(
            id,
            ShaderRecord {
                kind: kind as u32,
                source: String::new(),
                compiled: false,
                info_log: String::new(),
            },
        );
        WebGLShader(id)
    }

    pub fn delete_shader(&self, shader: impl Into<Option<WebGLShader>>) {
        let Some(sh) = shader.into() else { return };
        self.lock().shaders.remove(&sh.0);
    }

    pub fn shader_source(&self, shader: WebGLShader, source: impl AsRef<str>) {
        if let Some(rec) = self.lock().shaders.get_mut(&shader.0) {
            rec.source = source.as_ref().to_string();
        }
    }

    pub fn compile_shader(&self, shader: WebGLShader) {
        if let Some(rec) = self.lock().shaders.get_mut(&shader.0) {
            if rec.source.trim().is_empty() {
                rec.compiled = false;
                rec.info_log = "Shader source is empty".to_string();
            } else {
                rec.compiled = true;
                rec.info_log.clear();
            }
        }
    }

    pub fn get_shader_parameter(&self, shader: WebGLShader, pname: f64) -> Value {
        let st = self.lock();
        let Some(rec) = st.shaders.get(&shader.0) else {
            return Value::Null;
        };
        if pname == Self::COMPILE_STATUS {
            Value::Bool(rec.compiled)
        } else {
            Value::from(rec.kind)
        }
    }

    pub fn get_shader_info_log(&self, shader: WebGLShader) -> String {
        self.lock()
            .shaders
            .get(&shader.0)
            .map(|s| s.info_log.clone())
            .unwrap_or_default()
    }

    pub fn create_program(&self) -> WebGLProgram {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.programs.insert(id, ProgramRecord::default());
        WebGLProgram(id)
    }

    pub fn delete_program(&self, program: impl Into<Option<WebGLProgram>>) {
        let Some(prog) = program.into() else { return };
        let mut st = self.lock();
        st.programs.remove(&prog.0);
        if st.current_program == Some(prog.0) {
            st.current_program = None;
        }
    }

    pub fn attach_shader(&self, program: WebGLProgram, shader: impl Into<Option<WebGLShader>>) {
        let Some(sh) = shader.into() else { return };
        if let Some(rec) = self.lock().programs.get_mut(&program.0)
            && !rec.attached_shaders.contains(&sh.0)
        {
            rec.attached_shaders.push(sh.0);
        }
    }

    pub fn link_program(&self, program: WebGLProgram) {
        let mut st = self.lock();
        let Some(attached) = st
            .programs
            .get(&program.0)
            .map(|p| p.attached_shaders.clone())
        else {
            return;
        };
        let (linked, log) = if attached.is_empty() {
            (false, "No shaders attached to program".to_string())
        } else if attached
            .iter()
            .all(|sh_id| st.shaders.get(sh_id).is_some_and(|s| s.compiled))
        {
            (true, String::new())
        } else {
            (
                false,
                "One or more attached shaders failed to compile".to_string(),
            )
        };
        if let Some(rec) = st.programs.get_mut(&program.0) {
            rec.linked = linked;
            rec.info_log = log;
        }
    }

    pub fn get_program_parameter(&self, program: WebGLProgram, pname: f64) -> Value {
        let st = self.lock();
        let Some(rec) = st.programs.get(&program.0) else {
            return Value::Null;
        };
        if pname == Self::LINK_STATUS {
            Value::Bool(rec.linked)
        } else {
            Value::Null
        }
    }

    pub fn get_program_info_log(&self, program: WebGLProgram) -> String {
        self.lock()
            .programs
            .get(&program.0)
            .map(|p| p.info_log.clone())
            .unwrap_or_default()
    }

    pub fn use_program(&self, program: impl Into<Option<WebGLProgram>>) {
        let mut st = self.lock();
        st.current_program = program.into().filter(|p| p.0 != 0).map(|p| p.0);
    }

    pub fn get_uniform_location(
        &self,
        program: impl Into<Option<WebGLProgram>>,
        name: impl AsRef<str>,
    ) -> Option<WebGLUniformLocation> {
        let prog = program.into()?;
        let name_str = name.as_ref().to_string();
        let mut st = self.lock();
        if !st.programs.contains_key(&prog.0) {
            return None;
        }
        if let Some(&existing) = st
            .programs
            .get(&prog.0)
            .and_then(|p| p.uniform_locations.get(&name_str))
        {
            return Some(WebGLUniformLocation(existing));
        }
        let loc_id = st.alloc_id();
        st.uniform_location_meta
            .insert(loc_id, (prog.0, name_str.clone()));
        st.programs
            .get_mut(&prog.0)
            .expect("checked key exists")
            .uniform_locations
            .insert(name_str, loc_id);
        Some(WebGLUniformLocation(loc_id))
    }

    pub fn get_attrib_location(
        &self,
        program: impl Into<Option<WebGLProgram>>,
        name: impl AsRef<str>,
    ) -> f64 {
        let Some(prog) = program.into() else {
            return -1.0;
        };
        let key = name.as_ref().to_string();
        let mut st = self.lock();
        let Some(rec) = st.programs.get_mut(&prog.0) else {
            return -1.0;
        };
        if let Some(&idx) = rec.attrib_locations.get(&key) {
            return idx as f64;
        }
        let next = rec.attrib_locations.len() as i64;
        rec.attrib_locations.insert(key, next);
        next as f64
    }

    pub fn get_uniform_block_index(
        &self,
        program: impl Into<Option<WebGLProgram>>,
        name: impl AsRef<str>,
    ) -> f64 {
        let Some(prog) = program.into() else {
            return u32::MAX as f64;
        };
        let key = name.as_ref().to_string();
        let mut st = self.lock();
        let Some(rec) = st.programs.get_mut(&prog.0) else {
            return u32::MAX as f64;
        };
        if let Some(&idx) = rec.uniform_block_indices.get(&key) {
            return idx as f64;
        }
        let next = rec.uniform_block_indices.len() as u64;
        rec.uniform_block_indices.insert(key, next);
        next as f64
    }

    pub fn uniform_block_binding(
        &self,
        program: impl Into<Option<WebGLProgram>>,
        uniform_block_index: f64,
        uniform_block_binding: f64,
    ) {
        let Some(prog) = program.into() else { return };
        if let Some(rec) = self.lock().programs.get_mut(&prog.0) {
            rec.uniform_block_bindings.insert(
                uniform_block_index.max(0.0) as u64,
                uniform_block_binding.max(0.0) as u64,
            );
        }
    }

    // --- Uniform Setters ---

    fn set_uniform(&self, location: impl Into<Option<WebGLUniformLocation>>, val: UniformValue) {
        let Some(loc) = location.into() else { return };
        if loc.0 == 0 {
            return;
        }
        self.lock().uniform_values.insert(loc.0, val);
    }

    pub fn uniform1f(&self, location: impl Into<Option<WebGLUniformLocation>>, x: f64) {
        self.set_uniform(location, UniformValue::Float([x, 0.0, 0.0, 0.0], 1));
    }

    pub fn uniform2f(&self, location: impl Into<Option<WebGLUniformLocation>>, x: f64, y: f64) {
        self.set_uniform(location, UniformValue::Float([x, y, 0.0, 0.0], 2));
    }

    pub fn uniform3f(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        x: f64,
        y: f64,
        z: f64,
    ) {
        self.set_uniform(location, UniformValue::Float([x, y, z, 0.0], 3));
    }

    pub fn uniform4f(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
    ) {
        self.set_uniform(location, UniformValue::Float([x, y, z, w], 4));
    }

    pub fn uniform1i(&self, location: impl Into<Option<WebGLUniformLocation>>, x: f64) {
        self.set_uniform(location, UniformValue::Int([x as i64, 0, 0, 0], 1));
    }

    pub fn uniform2i(&self, location: impl Into<Option<WebGLUniformLocation>>, x: f64, y: f64) {
        self.set_uniform(location, UniformValue::Int([x as i64, y as i64, 0, 0], 2));
    }

    pub fn uniform3i(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        x: f64,
        y: f64,
        z: f64,
    ) {
        self.set_uniform(
            location,
            UniformValue::Int([x as i64, y as i64, z as i64, 0], 3),
        );
    }

    pub fn uniform4i(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
    ) {
        self.set_uniform(
            location,
            UniformValue::Int([x as i64, y as i64, z as i64, w as i64], 4),
        );
    }

    pub fn uniform1ui(&self, location: impl Into<Option<WebGLUniformLocation>>, x: f64) {
        self.set_uniform(location, UniformValue::Uint(x.max(0.0) as u64));
    }

    pub fn uniform1fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        data: impl GlFloatData,
    ) {
        self.set_uniform(location, UniformValue::FloatVec(data.to_gl_f64_vec()));
    }

    pub fn uniform2fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        data: impl GlFloatData,
    ) {
        self.set_uniform(location, UniformValue::FloatVec(data.to_gl_f64_vec()));
    }

    pub fn uniform3fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        data: impl GlFloatData,
    ) {
        self.set_uniform(location, UniformValue::FloatVec(data.to_gl_f64_vec()));
    }

    pub fn uniform4fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        data: impl GlFloatData,
    ) {
        self.set_uniform(location, UniformValue::FloatVec(data.to_gl_f64_vec()));
    }

    pub fn uniform1iv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        data: impl GlFloatData,
    ) {
        let vals = data.to_gl_f64_vec().into_iter().map(|v| v as i64).collect();
        self.set_uniform(location, UniformValue::IntVec(vals));
    }

    pub fn uniform_matrix2fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        transpose: bool,
        value: impl GlFloatData,
    ) {
        self.set_uniform(
            location,
            UniformValue::Matrix {
                size: 2,
                transpose,
                values: value.to_gl_f64_vec(),
            },
        );
    }

    pub fn uniform_matrix3fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        transpose: bool,
        value: impl GlFloatData,
    ) {
        self.set_uniform(
            location,
            UniformValue::Matrix {
                size: 3,
                transpose,
                values: value.to_gl_f64_vec(),
            },
        );
    }

    pub fn uniform_matrix4fv(
        &self,
        location: impl Into<Option<WebGLUniformLocation>>,
        transpose: bool,
        value: impl GlFloatData,
    ) {
        self.set_uniform(
            location,
            UniformValue::Matrix {
                size: 4,
                transpose,
                values: value.to_gl_f64_vec(),
            },
        );
    }

    // --- Textures ---

    pub fn active_texture(&self, texture: f64) {
        let unit = (texture - Self::TEXTURE0).round().clamp(0.0, 31.0) as usize;
        self.lock().active_texture_unit = unit;
    }

    pub fn create_texture(&self) -> WebGLTexture {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.textures.insert(id, TextureRecord::default());
        WebGLTexture(id)
    }

    pub fn delete_texture(&self, texture: impl Into<Option<WebGLTexture>>) {
        let Some(tex) = texture.into() else { return };
        let mut st = self.lock();
        st.textures.remove(&tex.0);
        st.bound_textures.retain(|_, v| *v != tex.0);
    }

    pub fn bind_texture(&self, target: f64, texture: impl Into<Option<WebGLTexture>>) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        match texture.into() {
            Some(tex) if tex.0 != 0 => {
                st.bound_textures.insert(key, tex.0);
                if let Some(rec) = st.textures.get_mut(&tex.0) {
                    rec.target = target_u;
                }
            }
            _ => {
                st.bound_textures.remove(&key);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tex_image_2d(
        &self,
        target: f64,
        level: f64,
        internalformat: f64,
        width: f64,
        height: f64,
        _border: f64,
        format: f64,
        r#type: f64,
        pixels: impl GlByteData,
    ) {
        let bytes = pixels.to_gl_bytes();
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            rec.target = target_u;
            rec.width = width.max(0.0) as u32;
            rec.height = height.max(0.0) as u32;
            rec.depth = 1;
            rec.levels = rec.levels.max(level.max(0.0) as u32 + 1);
            rec.internal_format = internalformat as u32;
            rec.format = format as u32;
            rec.data_type = r#type as u32;
            rec.data = bytes;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tex_sub_image_2d(
        &self,
        target: f64,
        _level: f64,
        xoffset: f64,
        yoffset: f64,
        width: f64,
        height: f64,
        format: f64,
        r#type: f64,
        pixels: impl GlByteData,
    ) {
        let bytes = pixels.to_gl_bytes();
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            let bpp = bytes_per_pixel(format as u32, r#type as u32);
            let dst_stride = (rec.width as usize).saturating_mul(bpp);
            let src_stride = (width.max(0.0) as usize).saturating_mul(bpp);
            if dst_stride > 0 && src_stride > 0 && !bytes.is_empty() {
                let expected = dst_stride.saturating_mul(rec.height as usize);
                if rec.data.len() < expected {
                    rec.data.resize(expected, 0);
                }
                let x0 = (xoffset.max(0.0) as usize).saturating_mul(bpp);
                let y0 = yoffset.max(0.0) as usize;
                let rows = height.max(0.0) as usize;
                for row in 0..rows {
                    let src_start = row * src_stride;
                    let dst_start = (y0 + row) * dst_stride + x0;
                    if src_start + src_stride <= bytes.len()
                        && dst_start + src_stride <= rec.data.len()
                    {
                        rec.data[dst_start..dst_start + src_stride]
                            .copy_from_slice(&bytes[src_start..src_start + src_stride]);
                    }
                }
            } else {
                rec.data = bytes;
            }
        }
    }

    pub fn tex_storage_2d(
        &self,
        target: f64,
        levels: f64,
        internalformat: f64,
        width: f64,
        height: f64,
    ) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            rec.target = target_u;
            rec.levels = levels.max(1.0) as u32;
            rec.internal_format = internalformat as u32;
            rec.width = width.max(0.0) as u32;
            rec.height = height.max(0.0) as u32;
            rec.depth = 1;
        }
    }

    pub fn tex_storage_3d(
        &self,
        target: f64,
        levels: f64,
        internalformat: f64,
        width: f64,
        height: f64,
        depth: f64,
    ) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            rec.target = target_u;
            rec.levels = levels.max(1.0) as u32;
            rec.internal_format = internalformat as u32;
            rec.width = width.max(0.0) as u32;
            rec.height = height.max(0.0) as u32;
            rec.depth = depth.max(0.0) as u32;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tex_image_3d(
        &self,
        target: f64,
        level: f64,
        internalformat: f64,
        width: f64,
        height: f64,
        depth: f64,
        _border: f64,
        format: f64,
        r#type: f64,
        pixels: impl GlByteData,
    ) {
        let bytes = pixels.to_gl_bytes();
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            rec.target = target_u;
            rec.width = width.max(0.0) as u32;
            rec.height = height.max(0.0) as u32;
            rec.depth = depth.max(0.0) as u32;
            rec.levels = rec.levels.max(level.max(0.0) as u32 + 1);
            rec.internal_format = internalformat as u32;
            rec.format = format as u32;
            rec.data_type = r#type as u32;
            rec.data = bytes;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tex_sub_image_3d(
        &self,
        target: f64,
        _level: f64,
        xoffset: f64,
        yoffset: f64,
        zoffset: f64,
        width: f64,
        height: f64,
        depth: f64,
        format: f64,
        r#type: f64,
        pixels: impl GlByteData,
    ) {
        let bytes = pixels.to_gl_bytes();
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        let Some(&tex_id) = st.bound_textures.get(&key) else {
            return;
        };
        if let Some(rec) = st.textures.get_mut(&tex_id) {
            let bpp = bytes_per_pixel(format as u32, r#type as u32);
            let dst_row = (rec.width as usize).saturating_mul(bpp);
            let dst_slice = dst_row.saturating_mul(rec.height as usize);
            let src_row = (width.max(0.0) as usize).saturating_mul(bpp);
            let src_slice = src_row.saturating_mul(height.max(0.0) as usize);
            if dst_slice > 0 && src_slice > 0 && !bytes.is_empty() {
                let expected = dst_slice.saturating_mul(rec.depth as usize);
                if rec.data.len() < expected {
                    rec.data.resize(expected, 0);
                }
                let x0 = (xoffset.max(0.0) as usize).saturating_mul(bpp);
                let y0 = yoffset.max(0.0) as usize;
                let z0 = zoffset.max(0.0) as usize;
                let h = height.max(0.0) as usize;
                let d = depth.max(0.0) as usize;
                for z in 0..d {
                    for y in 0..h {
                        let src_start = z * src_slice + y * src_row;
                        let dst_start = (z0 + z) * dst_slice + (y0 + y) * dst_row + x0;
                        if src_start + src_row <= bytes.len()
                            && dst_start + src_row <= rec.data.len()
                        {
                            rec.data[dst_start..dst_start + src_row]
                                .copy_from_slice(&bytes[src_start..src_start + src_row]);
                        }
                    }
                }
            } else {
                rec.data = bytes;
            }
        }
    }

    pub fn tex_parameteri(&self, target: f64, pname: f64, param: f64) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        if let Some(&tex_id) = st.bound_textures.get(&key)
            && let Some(rec) = st.textures.get_mut(&tex_id)
        {
            rec.params_i.insert(pname as u32, param as i64);
        }
    }

    pub fn tex_parameterf(&self, target: f64, pname: f64, param: f64) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        if let Some(&tex_id) = st.bound_textures.get(&key)
            && let Some(rec) = st.textures.get_mut(&tex_id)
        {
            rec.params_f.insert(pname as u32, param);
        }
    }

    pub fn generate_mipmap(&self, target: f64) {
        let target_u = target as u32;
        let mut st = self.lock();
        let key = (st.active_texture_unit, target_u);
        if let Some(&tex_id) = st.bound_textures.get(&key)
            && let Some(rec) = st.textures.get_mut(&tex_id)
        {
            rec.has_mipmaps = true;
        }
    }

    pub fn pixel_storei(&self, pname: f64, param: f64) {
        self.lock().pixel_store.insert(pname as u32, param as i64);
    }

    // --- Vertex Array Objects & Attributes ---

    pub fn create_vertex_array(&self) -> WebGLVertexArrayObject {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.vaos.insert(id, VaoRecord::default());
        WebGLVertexArrayObject(id)
    }

    pub fn bind_vertex_array(&self, array: impl Into<Option<WebGLVertexArrayObject>>) {
        let mut st = self.lock();
        st.bound_vao = array.into().filter(|v| v.0 != 0).map(|v| v.0);
    }

    pub fn delete_vertex_array(&self, array: impl Into<Option<WebGLVertexArrayObject>>) {
        let Some(vao) = array.into() else { return };
        let mut st = self.lock();
        st.vaos.remove(&vao.0);
        if st.bound_vao == Some(vao.0) {
            st.bound_vao = None;
        }
    }

    pub fn enable_vertex_attrib_array(&self, index: f64) {
        let idx = index.max(0.0) as u32;
        self.lock()
            .active_vao_mut()
            .attribs
            .entry(idx)
            .or_default()
            .enabled = true;
    }

    pub fn disable_vertex_attrib_array(&self, index: f64) {
        let idx = index.max(0.0) as u32;
        self.lock()
            .active_vao_mut()
            .attribs
            .entry(idx)
            .or_default()
            .enabled = false;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn vertex_attrib_pointer(
        &self,
        index: f64,
        size: f64,
        r#type: f64,
        normalized: bool,
        stride: f64,
        offset: f64,
    ) {
        let idx = index.max(0.0) as u32;
        let mut st = self.lock();
        let bound_buf = st.bound_buffers.get(&(Self::ARRAY_BUFFER as u32)).copied();
        let entry = st.active_vao_mut().attribs.entry(idx).or_default();
        entry.size = size as i64;
        entry.data_type = r#type as u32;
        entry.normalized = normalized;
        entry.stride = stride as i64;
        entry.offset = offset as i64;
        entry.integer = false;
        entry.buffer = bound_buf;
    }

    pub fn vertex_attrib_i_pointer(
        &self,
        index: f64,
        size: f64,
        r#type: f64,
        stride: f64,
        offset: f64,
    ) {
        let idx = index.max(0.0) as u32;
        let mut st = self.lock();
        let bound_buf = st.bound_buffers.get(&(Self::ARRAY_BUFFER as u32)).copied();
        let entry = st.active_vao_mut().attribs.entry(idx).or_default();
        entry.size = size as i64;
        entry.data_type = r#type as u32;
        entry.normalized = false;
        entry.stride = stride as i64;
        entry.offset = offset as i64;
        entry.integer = true;
        entry.buffer = bound_buf;
    }

    pub fn vertex_attrib_divisor(&self, index: f64, divisor: f64) {
        let idx = index.max(0.0) as u32;
        self.lock()
            .active_vao_mut()
            .attribs
            .entry(idx)
            .or_default()
            .divisor = divisor.max(0.0) as u32;
    }

    // --- Framebuffers & Renderbuffers ---

    pub fn create_framebuffer(&self) -> WebGLFramebuffer {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.framebuffers.insert(id, FramebufferRecord::default());
        WebGLFramebuffer(id)
    }

    pub fn bind_framebuffer(&self, target: f64, framebuffer: impl Into<Option<WebGLFramebuffer>>) {
        let target_u = target as u32;
        let id = framebuffer.into().filter(|f| f.0 != 0).map(|f| f.0);
        let mut st = self.lock();
        if target_u == Self::READ_FRAMEBUFFER as u32 {
            st.bound_read_framebuffer = id;
        } else if target_u == Self::DRAW_FRAMEBUFFER as u32 {
            st.bound_framebuffer = id;
        } else {
            st.bound_framebuffer = id;
            st.bound_read_framebuffer = id;
        }
    }

    pub fn delete_framebuffer(&self, framebuffer: impl Into<Option<WebGLFramebuffer>>) {
        let Some(fb) = framebuffer.into() else { return };
        let mut st = self.lock();
        st.framebuffers.remove(&fb.0);
        if st.bound_framebuffer == Some(fb.0) {
            st.bound_framebuffer = None;
        }
        if st.bound_read_framebuffer == Some(fb.0) {
            st.bound_read_framebuffer = None;
        }
    }

    pub fn framebuffer_texture_2d(
        &self,
        target: f64,
        attachment: f64,
        _textarget: f64,
        texture: impl Into<Option<WebGLTexture>>,
        level: f64,
    ) {
        let mut st = self.lock();
        let Some(fbo_id) = st.fbo_id_for_target(target as u32) else {
            return;
        };
        if let Some(fbo) = st.framebuffers.get_mut(&fbo_id) {
            match texture.into().filter(|t| t.0 != 0) {
                Some(tex) => {
                    fbo.attachments.insert(
                        attachment as u32,
                        FboAttachment::Texture {
                            texture: tex.0,
                            level: level as i64,
                            layer: None,
                        },
                    );
                }
                None => {
                    fbo.attachments.remove(&(attachment as u32));
                }
            }
        }
    }

    pub fn framebuffer_texture_layer(
        &self,
        target: f64,
        attachment: f64,
        texture: impl Into<Option<WebGLTexture>>,
        level: f64,
        layer: f64,
    ) {
        let mut st = self.lock();
        let Some(fbo_id) = st.fbo_id_for_target(target as u32) else {
            return;
        };
        if let Some(fbo) = st.framebuffers.get_mut(&fbo_id) {
            match texture.into().filter(|t| t.0 != 0) {
                Some(tex) => {
                    fbo.attachments.insert(
                        attachment as u32,
                        FboAttachment::Texture {
                            texture: tex.0,
                            level: level as i64,
                            layer: Some(layer as i64),
                        },
                    );
                }
                None => {
                    fbo.attachments.remove(&(attachment as u32));
                }
            }
        }
    }

    pub fn framebuffer_renderbuffer(
        &self,
        target: f64,
        attachment: f64,
        _renderbuffertarget: f64,
        renderbuffer: impl Into<Option<WebGLRenderbuffer>>,
    ) {
        let mut st = self.lock();
        let Some(fbo_id) = st.fbo_id_for_target(target as u32) else {
            return;
        };
        if let Some(fbo) = st.framebuffers.get_mut(&fbo_id) {
            match renderbuffer.into().filter(|r| r.0 != 0) {
                Some(rb) => {
                    fbo.attachments
                        .insert(attachment as u32, FboAttachment::Renderbuffer(rb.0));
                }
                None => {
                    fbo.attachments.remove(&(attachment as u32));
                }
            }
        }
    }

    pub fn check_framebuffer_status(&self, target: f64) -> f64 {
        let st = self.lock();
        let Some(fbo_id) = st.fbo_id_for_target(target as u32) else {
            return Self::FRAMEBUFFER_COMPLETE;
        };
        match st.framebuffers.get(&fbo_id) {
            Some(fbo) if !fbo.attachments.is_empty() => Self::FRAMEBUFFER_COMPLETE,
            _ => 0x8CD7 as f64, // FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT
        }
    }

    pub fn draw_buffers(&self, buffers: impl GlFloatData) {
        let list: Vec<u32> = buffers
            .to_gl_f64_vec()
            .into_iter()
            .map(|v| v as u32)
            .collect();
        let mut st = self.lock();
        if let Some(fbo_id) = st.bound_framebuffer
            && let Some(fbo) = st.framebuffers.get_mut(&fbo_id)
        {
            fbo.draw_buffers = list;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_framebuffer(
        &self,
        _src_x0: f64,
        _src_y0: f64,
        _src_x1: f64,
        _src_y1: f64,
        _dst_x0: f64,
        _dst_y0: f64,
        _dst_x1: f64,
        _dst_y1: f64,
        _mask: f64,
        _filter: f64,
    ) {
        // Tracked as a valid no-op on the headless WebGL2 state machine.
    }

    pub fn create_renderbuffer(&self) -> WebGLRenderbuffer {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.renderbuffers.insert(id, RenderbufferRecord::default());
        WebGLRenderbuffer(id)
    }

    pub fn bind_renderbuffer(
        &self,
        _target: f64,
        renderbuffer: impl Into<Option<WebGLRenderbuffer>>,
    ) {
        self.lock().bound_renderbuffer = renderbuffer.into().filter(|r| r.0 != 0).map(|r| r.0);
    }

    pub fn renderbuffer_storage(&self, _target: f64, internalformat: f64, width: f64, height: f64) {
        let mut st = self.lock();
        let Some(id) = st.bound_renderbuffer else {
            return;
        };
        if let Some(rb) = st.renderbuffers.get_mut(&id) {
            rb.internal_format = internalformat as u32;
            rb.width = width.max(0.0) as u32;
            rb.height = height.max(0.0) as u32;
        }
    }

    pub fn delete_renderbuffer(&self, renderbuffer: impl Into<Option<WebGLRenderbuffer>>) {
        let Some(rb) = renderbuffer.into() else {
            return;
        };
        let mut st = self.lock();
        st.renderbuffers.remove(&rb.0);
        if st.bound_renderbuffer == Some(rb.0) {
            st.bound_renderbuffer = None;
        }
    }

    // --- Queries, Samplers & Sync ---

    pub fn create_query(&self) -> WebGLQuery {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.queries.insert(id, QueryRecord::default());
        WebGLQuery(id)
    }

    pub fn delete_query(&self, query: impl Into<Option<WebGLQuery>>) {
        let Some(q) = query.into() else { return };
        self.lock().queries.remove(&q.0);
    }

    pub fn begin_query(&self, target: f64, query: impl Into<Option<WebGLQuery>>) {
        let Some(q) = query.into() else { return };
        if let Some(rec) = self.lock().queries.get_mut(&q.0) {
            rec.target = Some(target as u32);
            rec.active = true;
            rec.result_available = false;
            rec.result = 0;
        }
    }

    pub fn end_query(&self, target: f64) {
        let target_u = target as u32;
        let mut st = self.lock();
        for rec in st.queries.values_mut() {
            if rec.active && rec.target == Some(target_u) {
                rec.active = false;
                rec.result_available = true;
                rec.result = 1;
            }
        }
    }

    pub fn get_query_parameter(&self, query: WebGLQuery, pname: f64) -> Value {
        let st = self.lock();
        let Some(rec) = st.queries.get(&query.0) else {
            return Value::Null;
        };
        if pname == Self::QUERY_RESULT_AVAILABLE {
            Value::Bool(rec.result_available)
        } else if pname == Self::QUERY_RESULT {
            Value::from(rec.result)
        } else {
            Value::Null
        }
    }

    pub fn create_sampler(&self) -> WebGLSampler {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.samplers.push(id);
        WebGLSampler(id)
    }

    pub fn delete_sampler(&self, sampler: impl Into<Option<WebGLSampler>>) {
        let Some(s) = sampler.into() else { return };
        self.lock().samplers.retain(|&id| id != s.0);
    }

    pub fn fence_sync(&self, _condition: f64, _flags: f64) -> WebGLSync {
        let mut st = self.lock();
        let id = st.alloc_id();
        st.syncs.push(id);
        WebGLSync(id)
    }

    pub fn delete_sync(&self, sync: impl Into<Option<WebGLSync>>) {
        let Some(s) = sync.into() else { return };
        self.lock().syncs.retain(|&id| id != s.0);
    }

    pub fn client_wait_sync(
        &self,
        _sync: impl Into<Option<WebGLSync>>,
        _flags: f64,
        _timeout: f64,
    ) -> f64 {
        Self::ALREADY_SIGNALED
    }

    // --- Rasterizer / State / Draw Calls ---

    pub fn viewport(&self, x: f64, y: f64, width: f64, height: f64) {
        self.lock().viewport = [x as i64, y as i64, width as i64, height as i64];
    }

    pub fn scissor(&self, x: f64, y: f64, width: f64, height: f64) {
        self.lock().scissor = [x as i64, y as i64, width as i64, height as i64];
    }

    pub fn clear_color(&self, r: f64, g: f64, b: f64, a: f64) {
        self.lock().clear_color = [r, g, b, a];
    }

    pub fn clear_depth(&self, depth: f64) {
        self.lock().clear_depth = depth;
    }

    pub fn clear(&self, _mask: f64) {
        // State clear tracked cleanly; actual rasterization occurs via Rusty's wgpu engine.
    }

    pub fn enable(&self, cap: f64) {
        self.lock().capabilities.insert(cap as u32, true);
    }

    pub fn disable(&self, cap: f64) {
        self.lock().capabilities.insert(cap as u32, false);
    }

    pub fn blend_func(&self, sfactor: f64, dfactor: f64) {
        let s = sfactor as u32;
        let d = dfactor as u32;
        self.lock().blend_func = [s, d, s, d];
    }

    pub fn blend_func_separate(&self, src_rgb: f64, dst_rgb: f64, src_alpha: f64, dst_alpha: f64) {
        self.lock().blend_func = [
            src_rgb as u32,
            dst_rgb as u32,
            src_alpha as u32,
            dst_alpha as u32,
        ];
    }

    pub fn blend_equation(&self, mode: f64) {
        self.lock().blend_equation = mode as u32;
    }

    pub fn depth_func(&self, func: f64) {
        self.lock().depth_func = func as u32;
    }

    pub fn depth_mask(&self, flag: bool) {
        self.lock().depth_mask = flag;
    }

    pub fn color_mask(&self, r: bool, g: bool, b: bool, a: bool) {
        self.lock().color_mask = [r, g, b, a];
    }

    pub fn cull_face(&self, mode: f64) {
        self.lock().cull_face = mode as u32;
    }

    pub fn front_face(&self, mode: f64) {
        self.lock().front_face = mode as u32;
    }

    pub fn draw_arrays(&self, _mode: f64, _first: f64, _count: f64) {
        self.lock().draw_call_count += 1;
    }

    pub fn draw_elements(&self, _mode: f64, _count: f64, _data_type: f64, _offset: f64) {
        self.lock().draw_call_count += 1;
    }

    pub fn draw_arrays_instanced(
        &self,
        _mode: f64,
        _first: f64,
        _count: f64,
        _instance_count: f64,
    ) {
        self.lock().draw_call_count += 1;
    }

    pub fn draw_elements_instanced(
        &self,
        _mode: f64,
        _count: f64,
        _data_type: f64,
        _offset: f64,
        _instance_count: f64,
    ) {
        self.lock().draw_call_count += 1;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn read_pixels(
        &self,
        _x: f64,
        _y: f64,
        _width: f64,
        _height: f64,
        _format: f64,
        _data_type: f64,
        dst: &mut [u8],
    ) {
        let st = self.lock();
        if let Some(fbo_id) = st.bound_read_framebuffer
            && let Some(fbo) = st.framebuffers.get(&fbo_id)
            && let Some(FboAttachment::Texture { texture, .. }) =
                fbo.attachments.get(&(Self::COLOR_ATTACHMENT0 as u32))
            && let Some(tex) = st.textures.get(texture)
        {
            let copy_len = dst.len().min(tex.data.len());
            dst[..copy_len].copy_from_slice(&tex.data[..copy_len]);
            if copy_len < dst.len() {
                dst[copy_len..].fill(0);
            }
            return;
        }
        dst.fill(0);
    }

    pub fn finish(&self) {}

    pub fn flush(&self) {}

    pub fn get_error(&self) -> f64 {
        let mut st = self.lock();
        let err = st.last_error;
        st.last_error = Self::NO_ERROR as u32;
        err as f64
    }

    pub fn get_extension(&self, name: impl AsRef<str>) -> Option<Value> {
        let ext = name.as_ref();
        match ext {
            "EXT_disjoint_timer_query_webgl2" => Some(json!({
                "name": ext,
                "TIME_ELAPSED_EXT": Self::TIME_ELAPSED_EXT,
                "TIMESTAMP_EXT": 0x8E28,
                "GPU_DISJOINT_EXT": 0x8FBB,
            })),
            "EXT_color_buffer_float"
            | "EXT_color_buffer_half_float"
            | "OES_texture_float_linear"
            | "OES_texture_half_float_linear"
            | "WEBGL_color_buffer_float"
            | "WEBGL_debug_renderer_info"
            | "WEBGL_lose_context" => Some(json!({ "name": ext })),
            _ => None,
        }
    }

    pub fn get_parameter(&self, pname: f64) -> Value {
        if pname == Self::MAX_TEXTURE_SIZE {
            Value::from(8192)
        } else if pname == Self::MAX_3D_TEXTURE_SIZE {
            Value::from(2048)
        } else if pname == Self::MAX_TEXTURE_IMAGE_UNITS {
            Value::from(16)
        } else {
            Value::Null
        }
    }

    /// JS `gl.getBufferSubData(target, offset, data)`: headless stub — GPU
    /// buffer read-back is unavailable, so `data` is left as-is.
    pub fn get_buffer_sub_data(&self, _target: f64, _offset: f64, _data: Float32Array) {}

    pub fn is_context_lost(&self) -> bool {
        false
    }

    // --- Inspection Helpers ---

    pub fn draw_call_count(&self) -> usize {
        self.lock().draw_call_count
    }

    pub fn reset_draw_call_count(&self) {
        self.lock().draw_call_count = 0;
    }

    pub fn active_texture_unit(&self) -> usize {
        self.lock().active_texture_unit
    }

    pub fn bound_texture(&self, target: f64) -> Option<WebGLTexture> {
        let st = self.lock();
        st.bound_textures
            .get(&(st.active_texture_unit, target as u32))
            .copied()
            .map(WebGLTexture)
    }

    pub fn bound_buffer(&self, target: f64) -> Option<WebGLBuffer> {
        self.lock()
            .bound_buffers
            .get(&(target as u32))
            .copied()
            .map(WebGLBuffer)
    }

    pub fn current_program(&self) -> Option<WebGLProgram> {
        self.lock().current_program.map(WebGLProgram)
    }

    pub fn uniform_value(&self, location: WebGLUniformLocation) -> Option<UniformValue> {
        self.lock().uniform_values.get(&location.0).cloned()
    }

    pub fn texture_info(&self, texture: WebGLTexture) -> Option<TextureRecord> {
        self.lock().textures.get(&texture.0).cloned()
    }

    pub fn buffer_bytes(&self, buffer: WebGLBuffer) -> Option<Vec<u8>> {
        self.lock().buffers.get(&buffer.0).map(|b| b.data.clone())
    }
}

fn bytes_per_pixel(format: u32, data_type: u32) -> usize {
    let channels = match format {
        x if x == gl_const::RED as u32 => 1,
        x if x == gl_const::RG as u32 => 2,
        x if x == gl_const::RGB as u32 => 3,
        x if x == gl_const::DEPTH_COMPONENT as u32 => 1,
        _ => 4,
    };
    let elem = match data_type {
        x if x == gl_const::FLOAT as u32
            || x == gl_const::INT as u32
            || x == gl_const::UNSIGNED_INT as u32 =>
        {
            4
        }
        x if x == gl_const::HALF_FLOAT as u32
            || x == gl_const::SHORT as u32
            || x == gl_const::UNSIGNED_SHORT as u32 =>
        {
            2
        }
        _ => 1,
    };
    channels * elem
}
