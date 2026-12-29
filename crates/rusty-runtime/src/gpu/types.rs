use rusty_style::Color;

/// Perspective camera configuration for [`Scene3D`].
#[derive(Debug, Clone, PartialEq)]
pub struct Camera3D {
    pub fov_deg: f32,
    pub position: [f32; 3],
    pub target: [f32; 3],
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            fov_deg: 45.0,
            position: [0.0, 1.5, 5.0],
            target: [0.0, 0.0, 0.0],
        }
    }
}

/// Procedural 3D mesh geometry descriptors.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry3D {
    Box {
        width: f32,
        height: f32,
        depth: f32,
    },
    Sphere {
        radius: f32,
        width_segments: u32,
        height_segments: u32,
    },
    Plane {
        width: f32,
        height: f32,
    },
    Torus {
        radius: f32,
        tube: f32,
        radial_segments: u32,
        tubular_segments: u32,
    },
    Cylinder {
        radius_top: f32,
        radius_bottom: f32,
        height: f32,
        radial_segments: u32,
    },
}

/// Surface material definition for a [`SceneObject::Mesh`].
#[derive(Debug, Clone, PartialEq)]
pub enum Material3D {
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

/// Node within a [`Scene3D`] scene graph.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneObject {
    AmbientLight {
        color: Color,
        intensity: f32,
    },
    DirectionalLight {
        color: Color,
        intensity: f32,
        position: [f32; 3],
    },
    PointLight {
        color: Color,
        intensity: f32,
        position: [f32; 3],
    },
    Mesh {
        geometry: Geometry3D,
        material: Material3D,
        position: [f32; 3],
        rotation: [f32; 3],
        scale: [f32; 3],
        spin: [f32; 3],
    },
    Group {
        position: [f32; 3],
        rotation: [f32; 3],
        scale: [f32; 3],
        children: Vec<SceneObject>,
    },
}

/// Declarative 3D scene rendered natively via `wgpu` (with CPU software fallback).
#[derive(Debug, Clone, PartialEq)]
pub struct Scene3D {
    pub camera: Camera3D,
    pub background: Color,
    pub orbit_controls: bool,
    pub nodes: Vec<SceneObject>,
}

impl Default for Scene3D {
    fn default() -> Self {
        Self {
            camera: Camera3D::default(),
            background: Color::rgb(15, 23, 42),
            orbit_controls: true,
            nodes: Vec::new(),
        }
    }
}

/// Custom WGSL fullscreen shader program rendered natively via `wgpu`.
#[derive(Debug, Clone, PartialEq)]
pub struct WgslProgram {
    pub wgsl: String,
    pub vertex_entry: String,
    pub fragment_entry: String,
    pub uniforms: Vec<(String, f32)>,
}

/// GPU-backed surface payload attached to a [`crate::vdom::VElement`].
#[derive(Debug, Clone, PartialEq)]
pub enum GpuSurface {
    Scene3D(Scene3D),
    Wgsl(WgslProgram),
}
