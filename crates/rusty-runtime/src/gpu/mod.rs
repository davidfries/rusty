pub mod mesh;
pub(crate) mod presenter;
pub mod renderer;
pub mod types;

pub use mesh::{
    Vertex3D, build_box, build_cylinder, build_mesh, build_plane, build_sphere, build_torus,
};
pub(crate) use presenter::GpuWindowPresenter;
pub use renderer::{GpuAdapterInfo, GpuEngine, OrbitState, WgslUniforms};
pub use types::{Camera3D, Geometry3D, GpuSurface, Material3D, Scene3D, SceneObject, WgslProgram};
