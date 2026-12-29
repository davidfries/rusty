pub mod font;
pub mod gpu;
pub mod headless;
pub mod hooks;
pub mod http;
pub mod layout;
pub mod platform;
pub mod renderer;
pub mod router;
pub mod style_helpers;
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
    pub use crate::router::{Location, NavigateFn, Params};
    pub use crate::style_helpers::{style_from_classes, unsupported_browser_api};
    pub use crate::vdom::{
        ElementBuilder, RouteEntry, VNode, canvas_3d, el, empty, escape_hatch, fragment, link,
        route, router, routes, text, wgsl_canvas,
    };
    pub use crate::{AppConfig, launch_app};
    pub use rusty_style::{
        AlignItems, AlignSelf, BoxShadow, Color, CssStylesheet, Cursor, Dimension, Display, Edges,
        FlexDirection, FlexWrap, FontWeight, JustifyContent, NativeStyle, Overflow, Position,
        TextAlign, parse_color, parse_css, parse_tailwind_classes, resolve_element_style,
    };
    pub use std::collections::HashMap;
    pub use std::sync::Arc;
}
