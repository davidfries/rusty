use std::f64::consts::FRAC_PI_2;

use rusty_runtime::gpu::three::*;
use rusty_runtime::gpu::webgl2::*;
use rusty_runtime::gpu::{Geometry3D, Material3D, SceneObject};
use rusty_runtime::js_web::{Float32Array, Uint8Array};
use serde_json::json;

#[test]
fn webgl2_full_pipeline_tracks_state_uniforms_textures_queries_and_draws() {
    let gl = WebGL2RenderingContext::new(800.0, 600.0);
    assert!(!gl.is_context_lost());
    assert_eq!(gl.get_error(), WebGL2RenderingContext::NO_ERROR);
    assert_eq!(gl.drawing_buffer_width, 800.0);
    assert_eq!(gl.drawing_buffer_height, 600.0);

    // Shader compilation & program linking
    let vs = gl.create_shader(WebGL2RenderingContext::VERTEX_SHADER);
    let fs = gl.create_shader(WebGL2RenderingContext::FRAGMENT_SHADER);
    gl.shader_source(vs, "void main() { gl_Position = vec4(0.0); }");
    gl.shader_source(
        fs,
        "out vec4 fragColor; void main() { fragColor = vec4(1.0); }",
    );
    gl.compile_shader(vs);
    gl.compile_shader(fs);
    assert_eq!(
        gl.get_shader_parameter(vs, WebGL2RenderingContext::COMPILE_STATUS),
        json!(true)
    );
    assert_eq!(
        gl.get_shader_parameter(fs, WebGL2RenderingContext::COMPILE_STATUS),
        json!(true)
    );

    let program = gl.create_program();
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    assert_eq!(
        gl.get_program_parameter(program, WebGL2RenderingContext::LINK_STATUS),
        json!(true)
    );
    gl.use_program(program);
    assert_eq!(gl.current_program(), Some(program));

    // Empty shader fails compile & linking empty program fails
    let bad_shader = gl.create_shader(gl_const::FRAGMENT_SHADER);
    gl.compile_shader(bad_shader);
    assert_eq!(
        gl.get_shader_parameter(bad_shader, gl_const::COMPILE_STATUS),
        json!(false)
    );
    assert!(!gl.get_shader_info_log(bad_shader).is_empty());

    // Buffers + VAO
    let vao = gl.create_vertex_array();
    gl.bind_vertex_array(vao);
    let vbo = gl.create_buffer();
    gl.bind_buffer(WebGL2RenderingContext::ARRAY_BUFFER, vbo);
    let verts = Float32Array::from_vec(vec![0.0, 0.5, -0.5, -0.5, 0.5, -0.5]);
    gl.buffer_data(
        WebGL2RenderingContext::ARRAY_BUFFER,
        &verts,
        WebGL2RenderingContext::STATIC_DRAW,
    );
    assert_eq!(gl.buffer_bytes(vbo).expect("buffer bytes").len(), 24);
    gl.enable_vertex_attrib_array(0.0);
    gl.vertex_attrib_pointer(0.0, 2.0, WebGL2RenderingContext::FLOAT, false, 0.0, 0.0);

    // Texture upload on unit 3
    let tex = gl.create_texture();
    gl.active_texture(WebGL2RenderingContext::TEXTURE3);
    assert_eq!(gl.active_texture_unit(), 3);
    gl.bind_texture(WebGL2RenderingContext::TEXTURE_2D, tex);
    assert_eq!(
        gl.bound_texture(WebGL2RenderingContext::TEXTURE_2D),
        Some(tex)
    );
    let pixels = Uint8Array::from_bytes(&[255, 0, 128, 255, 10, 20, 30, 255]);
    gl.tex_image_2d(
        WebGL2RenderingContext::TEXTURE_2D,
        0.0,
        WebGL2RenderingContext::RGBA8,
        2.0,
        1.0,
        0.0,
        WebGL2RenderingContext::RGBA,
        WebGL2RenderingContext::UNSIGNED_BYTE,
        pixels,
    );
    gl.tex_parameteri(
        WebGL2RenderingContext::TEXTURE_2D,
        WebGL2RenderingContext::TEXTURE_MIN_FILTER,
        WebGL2RenderingContext::LINEAR,
    );
    gl.generate_mipmap(WebGL2RenderingContext::TEXTURE_2D);
    let info = gl.texture_info(tex).expect("texture record");
    assert_eq!(info.width, 2);
    assert_eq!(info.height, 1);
    assert_eq!(info.data, vec![255, 0, 128, 255, 10, 20, 30, 255]);
    assert!(info.has_mipmaps);

    // Uniforms (float array + mat4)
    let u_weights = gl
        .get_uniform_location(program, "uWeights")
        .expect("uniform");
    let u_mvp = gl.get_uniform_location(program, "uMvp").expect("uniform");
    assert_eq!(
        gl.get_uniform_location(program, "uWeights"),
        Some(u_weights)
    );
    gl.uniform1fv(u_weights, vec![0.25, 0.5, 0.75]);
    let mat = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        1.0, 2.0, 3.0, 1.0,
    ];
    gl.uniform_matrix4fv(u_mvp, false, mat.as_slice());
    assert_eq!(
        gl.uniform_value(u_weights),
        Some(UniformValue::FloatVec(vec![0.25, 0.5, 0.75]))
    );
    assert_eq!(
        gl.uniform_value(u_mvp),
        Some(UniformValue::Matrix {
            size: 4,
            transpose: false,
            values: mat.to_vec(),
        })
    );

    // Query & draw call
    let query = gl.create_query();
    gl.begin_query(WebGL2RenderingContext::ANY_SAMPLES_PASSED, query);
    assert_eq!(
        gl.get_query_parameter(query, WebGL2RenderingContext::QUERY_RESULT_AVAILABLE),
        json!(false)
    );
    gl.viewport(0.0, 0.0, 800.0, 600.0);
    gl.clear_color(0.1, 0.2, 0.3, 1.0);
    gl.clear(
        (WebGL2RenderingContext::COLOR_BUFFER_BIT as u32
            | WebGL2RenderingContext::DEPTH_BUFFER_BIT as u32) as f64,
    );
    gl.draw_arrays(WebGL2RenderingContext::TRIANGLES, 0.0, 3.0);
    gl.end_query(WebGL2RenderingContext::ANY_SAMPLES_PASSED);
    assert_eq!(
        gl.get_query_parameter(query, WebGL2RenderingContext::QUERY_RESULT_AVAILABLE),
        json!(true)
    );
    assert_eq!(
        gl.get_query_parameter(query, WebGL2RenderingContext::QUERY_RESULT),
        json!(1)
    );
    assert_eq!(gl.draw_call_count(), 1);
    assert!(
        gl.get_extension("EXT_disjoint_timer_query_webgl2")
            .is_some()
    );
    assert_eq!(gl.get_parameter(gl_const::MAX_TEXTURE_SIZE), json!(8192));

    // Framebuffer completeness & read_pixels from attached texture
    let fbo = gl.create_framebuffer();
    gl.bind_framebuffer(gl_const::FRAMEBUFFER, fbo);
    assert_ne!(
        gl.check_framebuffer_status(gl_const::FRAMEBUFFER),
        gl_const::FRAMEBUFFER_COMPLETE
    );
    gl.framebuffer_texture_2d(
        gl_const::FRAMEBUFFER,
        gl_const::COLOR_ATTACHMENT0,
        gl_const::TEXTURE_2D,
        tex,
        0.0,
    );
    assert_eq!(
        gl.check_framebuffer_status(gl_const::FRAMEBUFFER),
        gl_const::FRAMEBUFFER_COMPLETE
    );
    let mut readback = [0u8; 4];
    gl.read_pixels(
        0.0,
        0.0,
        1.0,
        1.0,
        gl_const::RGBA,
        gl_const::UNSIGNED_BYTE,
        &mut readback,
    );
    assert_eq!(readback, [255, 0, 128, 255]);
}

#[test]
fn three_math_operations_match_expected_3d_geometry() {
    // Vector3 cross, dot, normalize, apply_matrix4
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let mut z = Vector3::default();
    z.cross_vectors(&x, &y);
    assert!((z.z - 1.0).abs() < 1e-6);
    assert!((x.dot(&y)).abs() < 1e-6);

    let mut v = Vector3::new(3.0, 4.0, 0.0);
    v.normalize();
    assert!((v.length() - 1.0).abs() < 1e-6);
    assert!((v.x - 0.6).abs() < 1e-6);

    let mut m_trans = Matrix4::identity();
    m_trans.make_translation(10.0, -2.0, 5.0);
    let mut p = Vector3::new(1.0, 2.0, 3.0);
    p.apply_matrix4(&m_trans);
    assert!((p.x - 11.0).abs() < 1e-5);
    assert!((p.y - 0.0).abs() < 1e-5);
    assert!((p.z - 8.0).abs() < 1e-5);

    // Matrix4 perspective, look_at, invert
    let mut proj = Matrix4::identity();
    proj.make_perspective(-1.0, 1.0, 1.0, -1.0, 1.0, 100.0);
    let mut inv_proj = proj;
    inv_proj.invert();
    let mut prod = Matrix4::identity();
    prod.multiply_matrices(&proj, &inv_proj);
    for r in 0..4 {
        for c in 0..4 {
            let expected = if r == c { 1.0 } else { 0.0 };
            assert!(
                (prod.elements[c * 4 + r] - expected).abs() < 1e-5,
                "element ({r},{c}) = {}",
                prod.elements[c * 4 + r]
            );
        }
    }

    let mut look = Matrix4::identity();
    look.look_at(
        &Vector3::new(0.0, 0.0, 5.0),
        &Vector3::new(0.0, 0.0, 0.0),
        &Vector3::new(0.0, 1.0, 0.0),
    );
    assert!((look.elements[10] - 1.0).abs() < 1e-5);

    // Quaternion slerp & euler roundtrip
    let mut q0 = Quaternion::identity();
    let mut q1 = Quaternion::identity();
    q1.set_from_euler(&Euler::new(0.0, FRAC_PI_2, 0.0));
    q0.slerp(&q1, 0.5);
    let mut mid_euler = Euler::default();
    mid_euler.set_from_quaternion(&q0);
    assert!((mid_euler.y - FRAC_PI_2 * 0.5).abs() < 1e-5);

    // Box3
    let mut bb = Box3::default();
    assert!(bb.is_empty());
    bb.set_from_points(&[Vector3::new(-1.0, -2.0, -3.0), Vector3::new(3.0, 2.0, 5.0)]);
    assert!(!bb.is_empty());
    assert_eq!(bb.get_center(), Vector3::new(1.0, 0.0, 1.0));
    assert_eq!(bb.get_size(), Vector3::new(4.0, 4.0, 8.0));
    assert!(bb.contains_point(&Vector3::new(0.0, 0.0, 0.0)));
    assert!(!bb.contains_point(&Vector3::new(10.0, 0.0, 0.0)));
}

#[test]
fn three_scene_graph_bridges_to_native_scene_3d_and_renderer() {
    let positions = Float32BufferAttribute::new(
        vec![
            -1.0, -1.0, 0.0, //
            1.0, -1.0, 0.0, //
            0.0, 1.0, 0.0,
        ],
        3.0,
    );
    assert_eq!(positions.count, 3.0);

    let mut geom = BufferGeometry::new();
    geom.set_attribute("position", positions);
    geom.compute_vertex_normals();
    let normals = geom.get_attribute("normal").expect("normals computed");
    assert!((normals.get_z(0.0) - 1.0).abs() < 1e-5);

    let tex = DataTexture::new(
        vec![255, 128, 0, 255],
        1.0,
        1.0,
        RGBA_FORMAT,
        UNSIGNED_BYTE_TYPE,
    );
    assert_eq!(tex.width, 1.0);
    assert_eq!(tex.format, RGBA_FORMAT);

    let mat = NodeMaterial::new(json!({
        "color": 0x3366ff,
        "roughness": 0.4,
        "metalness": 0.8,
        "side": DOUBLE_SIDE,
    }));
    assert_eq!(mat.material_type, "NodeMaterial");
    assert_eq!(mat.side, DOUBLE_SIDE);

    let mut custom_mesh = Mesh::new(geom, mat);
    custom_mesh.name = "custom_tri".to_string();
    custom_mesh.position.set(1.0, 2.0, 0.0);

    let box_mesh = Mesh::new(
        BoxGeometry::new(2.0, 1.0, 3.0),
        MeshBasicMaterial::new(json!({ "color": "#ff0000", "wireframe": true })),
    );

    let mut instanced = InstancedMesh::new(
        SphereGeometry::new(0.5, 8.0, 6.0),
        MeshStandardMaterial::new(json!({ "color": 0x00ff00 })),
        4.0,
    );
    let mut inst_mat = Matrix4::identity();
    inst_mat.make_translation(2.0, 0.0, -1.0);
    instanced.set_matrix_at(1.0, &inst_mat);
    assert_eq!(instanced.get_matrix_at(1.0), Some(inst_mat));

    let mut group = Group::new();
    group.add(custom_mesh);
    group.add(box_mesh);
    group.add(instanced);

    let mut scene = Scene::new();
    scene.background = Some(ThreeColor::from_hex(0x102030));
    scene.add(AmbientLight::new(0xffffff, 0.5));
    scene.add(DirectionalLight::new(0xffeecc, 1.5));
    scene.add(group);

    let mut camera = PerspectiveCamera::new(60.0, 16.0 / 9.0, 0.1, 100.0);
    camera.position.set(0.0, 2.0, 6.0);
    camera.look_at(&Vector3::new(0.0, 0.0, 0.0));

    let scene_3d = scene.to_scene_3d(&camera);
    assert_eq!(scene_3d.camera.fov_deg, 60.0);
    assert_eq!(scene_3d.camera.position, [0.0, 2.0, 6.0]);
    assert_eq!(scene_3d.background.r, 0x10);
    assert_eq!(scene_3d.background.g, 0x20);
    assert_eq!(scene_3d.background.b, 0x30);
    assert_eq!(scene_3d.nodes.len(), 3);

    match &scene_3d.nodes[0] {
        SceneObject::AmbientLight { intensity, .. } => assert!((intensity - 0.5).abs() < 1e-5),
        other => panic!("expected AmbientLight, got {other:?}"),
    }
    match &scene_3d.nodes[2] {
        SceneObject::Group { children, .. } => {
            assert_eq!(children.len(), 3);
            match &children[0] {
                SceneObject::Mesh {
                    geometry: Geometry3D::Box { width, height, .. },
                    material:
                        Material3D::Standard {
                            roughness,
                            metalness,
                            ..
                        },
                    position,
                    ..
                } => {
                    assert!((*width - 2.0).abs() < 1e-4);
                    assert!((*height - 2.0).abs() < 1e-4);
                    assert!((*roughness - 0.4).abs() < 1e-4);
                    assert!((*metalness - 0.8).abs() < 1e-4);
                    assert_eq!(*position, [1.0, 2.0, 0.0]);
                }
                other => panic!("expected custom Mesh, got {other:?}"),
            }
            match &children[1] {
                SceneObject::Mesh {
                    geometry:
                        Geometry3D::Box {
                            width,
                            height,
                            depth,
                        },
                    material: Material3D::Basic { wireframe, .. },
                    ..
                } => {
                    assert_eq!((*width, *height, *depth), (2.0, 1.0, 3.0));
                    assert!(*wireframe);
                }
                other => panic!("expected box Mesh, got {other:?}"),
            }
        }
        other => panic!("expected Group, got {other:?}"),
    }

    let mut renderer = WebGLRenderer::new(json!({ "width": 640.0, "height": 360.0 }));
    renderer.set_clear_color(0x112233, 1.0);
    renderer.render(&mut scene, &mut camera);
    assert_eq!(renderer.get_context().draw_call_count(), 3);
}
