pub mod font;
pub mod gpu;
pub mod headless;
pub mod hooks;
pub mod http;
pub mod image_cache;
pub mod layout;
pub mod platform;
pub mod renderer;
pub mod router;
pub mod storage;
pub mod style_helpers;
pub mod svg;
pub mod timers;
pub mod vdom;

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
        Camera3D, Geometry3D, GpuAdapterInfo, GpuEngine, GpuSurface, Material3D, OrbitState,
        Scene3D, SceneObject, Vertex3D, WgslProgram, WgslUniforms,
    };
    pub use crate::headless::HeadlessApp;
    pub use crate::hooks::{Callback, Cx, EffectCleanup, RefHandle, StateSetter};
    pub use crate::http::{FetchOptions, FetchResponse, fetch, fetch_with, spawn_async};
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
    pub use crate::{AppConfig, launch_app};
    pub use rusty_style::{
        AlignItems, AlignSelf, BorderRadii, BorderStyle, BorderWidths, BoxShadow, Breakpoint,
        Color, CssCombinator, CssRule, CssSelectorPart, CssStylesheet, Cursor, Dimension, Display,
        Edges, FlexDirection, FlexWrap, FontFamily, FontWeight, GradientStop, GridTrack,
        JustifyContent, LinearGradient, NativeStyle, ObjectFit, Overflow, PointerEvents, Position,
        PseudoSelector, RadialGradient, TextAlign, TextTransform, Transform2D, Visibility,
        WhiteSpace, parse_color, parse_css, parse_tailwind_classes, resolve_element_style,
        resolve_element_style_with_id,
    };
    pub use std::collections::HashMap;
    pub use std::sync::Arc;
}
