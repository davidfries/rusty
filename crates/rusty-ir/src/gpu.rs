use crate::expr::ExprIR;
use rusty_style::{Color, NativeStyle};
use serde::{Deserialize, Serialize};

/// Bundled `.wgsl` shader source discovered in the React project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderAssetIR {
    pub name: String,
    pub const_name: String,
    pub source_file: String,
    pub wgsl: String,
}

/// 3D vector expression tuple `[x, y, z]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vec3IR {
    pub x: ExprIR,
    pub y: ExprIR,
    pub z: ExprIR,
}

/// Perspective camera configuration for a `<Canvas>` 3D scene.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CameraIR {
    pub fov: Option<ExprIR>,
    pub position: Option<Vec3IR>,
    pub target: Option<Vec3IR>,
}

/// Procedural 3D mesh geometry lowered from Three.js / React Three Fiber primitives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeometryIR {
    Box { args: Vec<ExprIR> },
    Sphere { args: Vec<ExprIR> },
    Plane { args: Vec<ExprIR> },
    Torus { args: Vec<ExprIR> },
    Cylinder { args: Vec<ExprIR> },
}

/// 3D surface material lowered from Three.js / R3F materials.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum MaterialIR {
    Standard {
        color: Option<ExprIR>,
        roughness: Option<ExprIR>,
        metalness: Option<ExprIR>,
        wireframe: Option<ExprIR>,
    },
    Basic {
        color: Option<ExprIR>,
        wireframe: Option<ExprIR>,
    },
    Shader {
        wgsl: ExprIR,
        uniforms: Vec<(String, ExprIR)>,
    },
}

/// Declarative 3D scene graph node inside `<Canvas>` (React Three Fiber / Three.js).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum SceneNodeIR {
    AmbientLight {
        color: Option<ExprIR>,
        intensity: Option<ExprIR>,
    },
    DirectionalLight {
        color: Option<ExprIR>,
        intensity: Option<ExprIR>,
        position: Option<Vec3IR>,
    },
    PointLight {
        color: Option<ExprIR>,
        intensity: Option<ExprIR>,
        position: Option<Vec3IR>,
    },
    Mesh {
        geometry: GeometryIR,
        material: MaterialIR,
        position: Option<Vec3IR>,
        rotation: Option<Vec3IR>,
        scale: Option<Vec3IR>,
        spin: Option<Vec3IR>,
    },
    Group {
        position: Option<Vec3IR>,
        rotation: Option<Vec3IR>,
        scale: Option<Vec3IR>,
        children: Vec<SceneNodeIR>,
    },
}

/// GPU-accelerated 3D `<Canvas>` scene node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Canvas3DNode {
    pub style: NativeStyle,
    pub dynamic_class: Option<ExprIR>,
    #[serde(default)]
    pub dynamic_style: Vec<(String, ExprIR)>,
    pub camera: CameraIR,
    pub background: Option<Color>,
    pub orbit_controls: bool,
    pub children: Vec<SceneNodeIR>,
}

/// GPU-accelerated custom WGSL shader viewport (`<WgslCanvas>` / WebGPU `<canvas>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WgslCanvasNode {
    pub style: NativeStyle,
    pub dynamic_class: Option<ExprIR>,
    #[serde(default)]
    pub dynamic_style: Vec<(String, ExprIR)>,
    pub wgsl: ExprIR,
    pub vertex_entry: String,
    pub fragment_entry: String,
    pub uniforms: Vec<(String, ExprIR)>,
}
