pub mod mesh;
pub(crate) mod presenter;
pub mod renderer;
pub mod three;
pub mod types;
pub mod webgl2;

pub use mesh::{
    Vertex3D, build_box, build_cylinder, build_mesh, build_plane, build_sphere, build_torus,
};
pub(crate) use presenter::GpuWindowPresenter;
pub use renderer::{GpuAdapterInfo, GpuEngine, OrbitState, WgslUniforms};
pub use three::{
    AmbientLight, Box3, BoxGeometry, BufferAttribute, BufferGeometry, Camera, CanvasTexture,
    CircleGeometry, Clock, ConeGeometry, CubeTexture, CylinderGeometry, Data3DTexture,
    DataArrayTexture, DataTexture, DepthTexture, DirectionalLight, Euler, Float32BufferAttribute,
    Frustum, Group, HemisphereLight, IcosahedronGeometry, InstancedBufferAttribute,
    InstancedBufferGeometry, InstancedMesh, Intersection, LightData, Line, LineBasicMaterial,
    LineSegments, Material, Matrix3, Matrix4, Mesh, MeshBasicMaterial, MeshBasicNodeMaterial,
    MeshLambertMaterial, MeshPhongMaterial, MeshPhysicalMaterial, MeshPhysicalNodeMaterial,
    MeshStandardMaterial, MeshStandardNodeMaterial, NodeMaterial, Object3D, OrthographicCamera,
    PerspectiveCamera, Plane, PlaneGeometry, PointLight, Points, PointsMaterial, Quaternion,
    RawShaderMaterial, Ray, Raycaster, RingGeometry, Scene, ShaderMaterial, Sphere, SphereGeometry,
    SpotLight, Sprite, SpriteMaterial, Texture, ThreeColor, ThreeMathUtils, TorusGeometry,
    Uint16BufferAttribute, Uint32BufferAttribute, Vector2, Vector3, Vector4, WebGLRenderTarget,
    WebGLRenderer, WebGPURenderer, three_const,
};
pub use types::{Camera3D, Geometry3D, GpuSurface, Material3D, Scene3D, SceneObject, WgslProgram};
pub use webgl2::{
    BufferRecord, FboAttachment, FramebufferRecord, GlByteData, GlFloatData, ProgramRecord,
    QueryRecord, RenderbufferRecord, ShaderRecord, TextureRecord, UniformValue, VaoRecord,
    VertexAttribState, WebGL2RenderingContext, WebGL2State, WebGLBuffer, WebGLFramebuffer,
    WebGLProgram, WebGLQuery, WebGLRenderbuffer, WebGLSampler, WebGLShader, WebGLSync,
    WebGLTexture, WebGLTransformFeedback, WebGLUniformLocation, WebGLVertexArrayObject, gl_const,
};
