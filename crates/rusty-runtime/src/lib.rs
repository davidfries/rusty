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
pub mod tsl;
pub mod vdom;
pub mod webgpu;
pub mod zod;
pub mod zustand;

use anyhow::Result;
use rusty_style::CssStylesheet;

pub use crate::http::Response;
pub use crate::js_web::{
    DomEvent, ErrorInfo, IUniform, JsCss, JsWebAssembly, Promise, ThreeDataUtils, WebSocket,
    Window, js_as_f64, js_as_string, js_css, js_index_value, js_is_finite, js_iter, js_prop,
    js_val_len, js_web_assembly,
};
pub use crate::js_web::{
    js_object_entries, js_object_from_entries, js_object_keys, js_object_values, js_slice_value,
};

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
        WebGLUniformLocation, WebGLVertexArrayObject, WebGPURenderer, WgslProgram, WgslUniforms,
        gl_const, three_const,
    };
    pub use crate::headless::HeadlessApp;
    pub use crate::hooks::{Callback, Cx, EffectCleanup, RefAsMut, RefHandle, RefMut, StateSetter};
    pub use crate::http::{FetchOptions, FetchResponse, Response, fetch, fetch_with, spawn_async};
    pub use crate::js_web::{
        AbortController, AbortSignal, AnalyserNode, ArrayBuffer, AudioBuffer, AudioContext,
        AudioDestinationNode, AudioParam, AudioProcessingEvent, Blob, CSSStyleDeclaration,
        CanvasGradient, CanvasRenderingContext2D, ChangeEvent, DOMRect, DOMTokenList, DataView,
        DomEvent,
        ErrorInfo, File, Float32Array, FontFace, FontFaceSet, GainNode, HTMLAudioElement,
        HTMLCanvasElement, HTMLElement, HTMLImageElement, HTMLInputElement, IUniform, ImageData,
        IntlDateTimeFormat, IntlNumberFormat, JsArrayExt, JsCrypto, JsCss, JsDate, JsDocument,
        JsEventTarget, JsImportMeta, JsIntl, JsLocation, JsMapExt, JsMapIterExt, JsNavigator,
        JsPerformance, JsPromiseStub, JsRegExp, JsSet, JsUrl, JsValueExt, JsValueKeys,
        JsValueValues, JsWebAssembly, JsWindow, JsWorker, KeyboardEvent, MediaDevices,
        MediaQueryList, MediaStream, MediaStreamAudioSourceNode, MediaStreamTrack, Path2D, Promise,
        ResizeObserver, ScriptProcessorNode, TextDecoder, TextEncoder, TextMetrics, ThreeDataUtils,
        ThreeNamespace, URLSearchParams, Uint8Array, WebSocket, Window, add_event_listener,
        cancel_animation_frame, create_image_bitmap, create_portal, js_array_filled, js_array_len,
        js_as_f64,
        js_as_string, js_atob, js_btoa, js_char_code_at, js_crypto, js_css, js_decode_uri,
        js_decode_uri_component, js_delete_json_key, js_document, js_encode_uri,
        js_encode_uri_component, js_get_computed_style, js_import_meta, js_index_value, js_intl,
        js_is_finite, js_iter, js_lazy, js_location, js_navigator, js_number_to_radix,
        js_performance, js_promise_all, js_promise_all_settled, js_promise_race, js_prop,
        js_queue_microtask, js_require, js_three, js_url, js_val_len, js_value_truthy,
        js_web_assembly, js_window, match_media, remove_event_listener, request_animation_frame,
        use_sync_external_store, use_sync_external_store_3,
    };
    pub use crate::js_web::{
        js_object_entries, js_object_from_entries, js_object_keys, js_object_omit,
        js_object_values, js_slice_value,
    };
    pub use crate::storage::{idb_clear, idb_del, idb_get, idb_keys, idb_set};
    pub use crate::router::{
        Location, NavigateFn, Params, SearchParams, match_route, match_route_prefix,
    };
    pub use crate::style_helpers::{
        JsError, apply_dynamic_style, clsx, clsx_map, join_classes, js_typeof, merge_dynamic_style,
        style_from_classes, style_from_classes_with_id, unsupported_browser_api,
    };
    pub use crate::timers::{clear_timer, math_random, now_ms, set_interval, set_timeout};
    pub use crate::tsl::{
        ShaderNodeObject, Texture3DNode, TextureNode, TslNode, UniformNode, abs, attribute, break_,
        ceil, clamp, color_space_to_working, continue_, cos, exp, float, floor, fn_, if_, int, log,
        loop_, max, min, mix, node_object, pow, select, sin, smoothstep, sqrt, step, texture,
        texture3_d, tsl_bool, tsl_position_local, tsl_texture, tsl_texture_1, tsl_texture_2,
        tsl_texture_3, tsl_texture3d, tsl_texture3d_1, tsl_texture3d_2, tsl_texture3d_3, tsl_vec2,
        tsl_vec2_1, tsl_vec2_2, tsl_vec3, tsl_vec3_1, tsl_vec3_2, tsl_vec3_3, tsl_vec4, tsl_vec4_1,
        tsl_vec4_2, tsl_vec4_3, tsl_vec4_4, uint, uniform, vec2, vec3, vec4,
        working_to_color_space,
    };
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
    pub use crate::zod::{
        Zod, ZodArray, ZodBoolean, ZodCoerce, ZodEnum, ZodError, ZodIssue, ZodIssueCode, ZodNumber,
        ZodObject, ZodRawShape, ZodSafeParseResult, ZodSchema, ZodString, ZodType, ZodTypeAny,
        js_zod,
    };
    pub use crate::zustand::{
        ZustandGet, ZustandSet, ZustandStore, create, use_shallow, zustand_create_0,
        zustand_create_1, zustand_create_2,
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
