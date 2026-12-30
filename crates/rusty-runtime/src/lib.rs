pub mod font;
pub mod gpu;
pub mod headless;
pub mod hooks;
pub mod http;
pub mod image_cache;
pub mod js_web;
pub mod layout;
pub mod platform;
pub mod renderer;
pub mod router;
pub mod storage;
pub mod style_helpers;
pub mod svg;
pub mod timers;
pub mod vdom;
pub mod webgpu;

use anyhow::Result;
use rusty_style::CssStylesheet;

use crate::hooks::Cx;
use crate::platform::{DesktopPlatform, Platform};
use crate::vdom::VNode;

/// Top-level configuration passed to [`launch_app`] and [`headless::HeadlessApp::new`].
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub stylesheet: CssStylesheet,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            title: "Rusty App".to_string(),
            width: 1100,
            height: 760,
            stylesheet: CssStylesheet::default(),
        }
    }
}

/// Launch a native desktop window running the provided root component function.
pub fn launch_app<F>(config: AppConfig, root: F) -> Result<()>
where
    F: Fn(&mut Cx) -> VNode + Send + Sync + 'static,
{
    let platform = DesktopPlatform::new(config, root)?;
    platform.run()
}

pub mod prelude {
    pub use crate::gpu::{
        AmbientLight, Box3, BoxGeometry, BufferAttribute, BufferGeometry, Camera, Camera3D,
        CanvasTexture, CircleGeometry, Clock, ConeGeometry, CubeTexture, CylinderGeometry,
        Data3DTexture, DataArrayTexture, DataTexture, DepthTexture, DirectionalLight, Euler,
        Float32BufferAttribute, Frustum, Geometry3D, GpuAdapterInfo, GpuEngine, GpuSurface, Group,
        HemisphereLight, IcosahedronGeometry, InstancedBufferAttribute, InstancedBufferGeometry,
        InstancedMesh, Line, LineBasicMaterial, LineSegments, Material, Material3D, Matrix3,
        Matrix4, Mesh, MeshBasicMaterial, MeshBasicNodeMaterial, MeshLambertMaterial,
        MeshPhongMaterial, MeshPhysicalMaterial, MeshPhysicalNodeMaterial, MeshStandardMaterial,
        MeshStandardNodeMaterial, NodeMaterial, Object3D, OrbitState, OrthographicCamera,
        PerspectiveCamera, Plane, PlaneGeometry, PointLight, Points, PointsMaterial, Quaternion,
        RawShaderMaterial, Ray, Raycaster, RingGeometry, Scene, Scene3D, SceneObject,
        ShaderMaterial, Sphere, SphereGeometry, SpotLight, Sprite, SpriteMaterial, Texture,
        ThreeColor, ThreeMathUtils, TorusGeometry, Uint16BufferAttribute, Uint32BufferAttribute,
        Vector2, Vector3, Vector4, Vertex3D, WebGL2RenderingContext, WebGLBuffer, WebGLFramebuffer,
        WebGLProgram, WebGLQuery, WebGLRenderTarget, WebGLRenderbuffer, WebGLRenderer,
        WebGLSampler, WebGLShader, WebGLSync, WebGLTexture, WebGLTransformFeedback,
        WebGLUniformLocation, WebGLVertexArrayObject, WgslProgram, WgslUniforms, gl_const,
        three_const,
    };
    pub use crate::headless::HeadlessApp;
    pub use crate::hooks::{Callback, Cx, EffectCleanup, RefHandle, StateSetter};
    pub use crate::http::{FetchOptions, FetchResponse, fetch, fetch_with, spawn_async};
    pub use crate::js_web::{
        AbortController, AbortSignal, AnalyserNode, ArrayBuffer, AudioBuffer, AudioContext,
        AudioDestinationNode, AudioParam, AudioProcessingEvent, Blob, CSSStyleDeclaration,
        CanvasGradient, CanvasRenderingContext2D, ChangeEvent, DOMRect, DataView, File,
        Float32Array, FontFace, FontFaceSet, GainNode, HTMLAudioElement, HTMLCanvasElement,
        HTMLElement, HTMLImageElement, HTMLInputElement, ImageData, IntlDateTimeFormat,
        IntlNumberFormat, JsCrypto, JsDate, JsDocument, JsEventTarget, JsImportMeta, JsIntl,
        JsNavigator, JsPromiseStub, JsRegExp, JsSet, JsUrl, JsWindow, JsWorker, KeyboardEvent,
        MediaDevices, MediaStream, MediaStreamAudioSourceNode, MediaStreamTrack, Path2D,
        ResizeObserver, ScriptProcessorNode, TextDecoder, TextEncoder, TextMetrics,
        URLSearchParams, Uint8Array, cancel_animation_frame, js_array_filled, js_array_len,
        js_char_code_at, js_crypto, js_delete_json_key, js_document, js_import_meta, js_intl,
        js_navigator, js_number_to_radix, js_url, js_value_truthy, js_window,
        request_animation_frame,
    };
    pub use crate::router::{
        Location, NavigateFn, Params, SearchParams, match_route, match_route_prefix,
    };
    pub use crate::style_helpers::{
        JsError, apply_dynamic_style, clsx, clsx_map, join_classes, js_typeof, merge_dynamic_style,
        style_from_classes, style_from_classes_with_id, unsupported_browser_api,
    };
    pub use crate::timers::{clear_timer, math_random, now_ms, set_interval, set_timeout};
    pub use crate::vdom::{
        ElementBuilder, RouteEntry, VNode, canvas_3d, el, empty, escape_hatch, fragment,
        index_route, link, nav_link, navigate, outlet, route, route_with_children, router, routes,
        text, wgsl_canvas,
    };
    pub use crate::webgpu::{
        GPU, GPUAdapter, GPUBindGroup, GPUBindGroupLayout, GPUBuffer, GPUBufferUsage,
        GPUCanvasContext, GPUColorWrite, GPUCommandBuffer, GPUCommandEncoder,
        GPUComputePassEncoder, GPUComputePipeline, GPUDevice, GPUMapMode, GPUPipelineLayout,
        GPUQuerySet, GPUQueue, GPURenderBundle, GPURenderBundleEncoder, GPURenderPassEncoder,
        GPURenderPipeline, GPUSampler, GPUShaderModule, GPUShaderStage, GPUTexture,
        GPUTextureUsage, GPUTextureView, js_gpu,
    };
    pub use crate::{AppConfig, launch_app};
    pub use rusty_style::{
        AlignItems, AlignSelf, BorderRadii, BorderStyle, BorderWidths, BoxShadow, Breakpoint,
        Color, CssCombinator, CssRule, CssSelectorPart, CssStylesheet, Cursor, Dimension, Display,
        Edges, FlexDirection, FlexWrap, FontFamily, FontVariantNumeric, FontWeight, GradientStop,
        GridTrack, JustifyContent, LinearGradient, NativeStyle, ObjectFit, Overflow, PointerEvents,
        Position, PseudoSelector, RadialGradient, TextAlign, TextTransform, TouchAction,
        Transform2D, Visibility, WhiteSpace, parse_color, parse_css, parse_tailwind_classes,
        resolve_element_style, resolve_element_style_with_id,
    };
    pub use std::collections::HashMap;
    pub use std::sync::Arc;
}
