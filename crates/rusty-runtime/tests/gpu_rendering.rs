use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use rusty_runtime::prelude::*;

fn distinct_quantized_colors(pixels: &[u8]) -> usize {
    let mut seen = HashSet::new();
    for px in pixels.as_chunks::<4>().0 {
        // Quantize slightly so subtle shading gradients still count as distinct colors.
        seen.insert((px[0] / 4, px[1] / 4, px[2] / 4));
    }
    seen.len()
}

#[test]
fn scene_3d_renders_rich_frame_and_animates() {
    let root = |_cx: &mut Cx| {
        let scene = Scene3D {
            camera: Camera3D {
                fov_deg: 45.0,
                position: [0.0, 2.0, 6.5],
                target: [0.0, 0.0, 0.0],
            },
            background: parse_color("#0b1120").unwrap(),
            orbit_controls: true,
            nodes: vec![
                SceneObject::AmbientLight {
                    color: Color::rgb(255, 255, 255),
                    intensity: 0.35,
                },
                SceneObject::DirectionalLight {
                    color: Color::rgb(255, 244, 214),
                    intensity: 1.25,
                    position: [4.0, 6.0, 5.0],
                },
                SceneObject::PointLight {
                    color: Color::rgb(56, 189, 248),
                    intensity: 1.0,
                    position: [-3.5, 2.0, 3.0],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Box {
                        width: 1.4,
                        height: 1.4,
                        depth: 1.4,
                    },
                    material: Material3D::Standard {
                        color: parse_color("#ef4444").unwrap(),
                        roughness: 0.35,
                        metalness: 0.2,
                        wireframe: false,
                    },
                    position: [-2.1, 0.0, 0.0],
                    rotation: [0.3, 0.4, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.4, 1.1, 0.0],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Sphere {
                        radius: 0.9,
                        width_segments: 24,
                        height_segments: 16,
                    },
                    material: Material3D::Standard {
                        color: parse_color("#22c55e").unwrap(),
                        roughness: 0.25,
                        metalness: 0.35,
                        wireframe: false,
                    },
                    position: [0.0, 0.2, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.5, 0.0],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Torus {
                        radius: 0.8,
                        tube: 0.28,
                        radial_segments: 16,
                        tubular_segments: 32,
                    },
                    material: Material3D::Standard {
                        color: parse_color("#3b82f6").unwrap(),
                        roughness: 0.2,
                        metalness: 0.7,
                        wireframe: false,
                    },
                    position: [2.1, 0.0, 0.0],
                    rotation: [0.5, 0.2, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.9, 0.7, 0.2],
                },
                SceneObject::Mesh {
                    geometry: Geometry3D::Plane {
                        width: 10.0,
                        height: 6.0,
                    },
                    material: Material3D::Standard {
                        color: parse_color("#1e293b").unwrap(),
                        roughness: 0.8,
                        metalness: 0.05,
                        wireframe: false,
                    },
                    position: [0.0, -1.6, -1.0],
                    rotation: [-1.25, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.0, 0.0],
                },
            ],
        };

        canvas_3d(
            NativeStyle {
                width: Some(Dimension::Px(480.0)),
                height: Some(Dimension::Px(320.0)),
                border_radius: Some(12.0),
                border_width: Some(2.0),
                border_color: Some(Color::rgb(51, 65, 85)),
                ..NativeStyle::default()
            },
            scene,
        )
    };

    let mut app = HeadlessApp::new(
        AppConfig {
            title: "3D Test".to_string(),
            width: 480,
            height: 320,
            ..Default::default()
        },
        root,
    );

    let backend = app.gpu_backend_name();
    let info = app.gpu_adapter_info();
    println!(
        "3D test GPU backend: {backend} ({} / {} / {})",
        info.name, info.backend, info.device_type
    );
    assert!(backend == "wgpu" || backend == "software-3d");
    assert!(!info.backend.is_empty());

    let frame0 = app.pixels().to_vec();
    let colors = distinct_quantized_colors(&frame0);
    println!("3D frame0 distinct quantized colors: {colors}");
    assert!(
        colors >= 24,
        "expected rich multi-colored 3D scene pixels, got only {colors} colors"
    );

    app.advance_time(0.5);
    let frame1 = app.pixels();
    assert_ne!(
        frame0.as_slice(),
        frame1,
        "advancing time should animate spinning 3D meshes"
    );
}

const CUSTOM_SHADER_WGSL: &str = r#"
struct Uniforms {
    time: f32,
    width: f32,
    height: f32,
    mouse_x: f32,
    mouse_y: f32,
    u0: f32,
    u1: f32,
    u2: f32,
    u3: f32,
    u4: f32,
    u5: f32,
    u6: f32,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let p = positions[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = p * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let r = 0.5 + 0.5 * sin(in.uv.x * 6.2831 + u.time * 2.5 + u.u0);
    let g = 0.5 + 0.5 * cos(in.uv.y * 6.2831 - u.time * 1.7 + u.u1);
    let b = 0.5 + 0.5 * sin((in.uv.x + in.uv.y) * 5.0 + u.time);
    return vec4<f32>(r, g, b, 1.0);
}
"#;

#[test]
fn wgsl_program_compiles_renders_and_updates_on_time_and_uniforms() {
    {
        let engine = GpuEngine::global().lock().unwrap();
        assert!(
            engine.validate_wgsl(CUSTOM_SHADER_WGSL).is_ok(),
            "custom WGSL shader should validate cleanly"
        );
        assert!(
            engine.validate_wgsl("this is not valid wgsl @@@").is_err(),
            "invalid WGSL must return Err instead of panicking"
        );
    }

    let phase = Arc::new(Mutex::new(0.0f32));
    let phase_root = Arc::clone(&phase);
    let frame_ticks = Arc::new(Mutex::new(Vec::<(f32, f32)>::new()));
    let ticks_root = Arc::clone(&frame_ticks);

    let mut app = HeadlessApp::new(
        AppConfig {
            title: "WGSL Test".to_string(),
            width: 320,
            height: 240,
            ..Default::default()
        },
        move |cx| {
            let ticks = Arc::clone(&ticks_root);
            cx.use_frame(move |dt, elapsed| {
                ticks.lock().unwrap().push((dt, elapsed));
            });
            let u0 = *phase_root.lock().unwrap();
            let program = WgslProgram {
                wgsl: CUSTOM_SHADER_WGSL.to_string(),
                vertex_entry: "vs_main".to_string(),
                fragment_entry: "fs_main".to_string(),
                uniforms: vec![("phase".to_string(), u0), ("offset".to_string(), 0.7)],
            };
            wgsl_canvas(
                NativeStyle {
                    width: Some(Dimension::Px(320.0)),
                    height: Some(Dimension::Px(240.0)),
                    ..NativeStyle::default()
                },
                program,
            )
        },
    );

    println!("WGSL test GPU backend: {}", app.gpu_backend_name());
    let frame0 = app.pixels().to_vec();
    let colors = distinct_quantized_colors(&frame0);
    println!("WGSL frame0 distinct quantized colors: {colors}");
    assert!(
        colors >= 32,
        "expected rich WGSL shader gradient, got only {colors} colors"
    );

    // Advance time -> frame callback runs and pixels update.
    app.advance_time(0.4);
    let frame1 = app.pixels().to_vec();
    assert_ne!(
        frame0, frame1,
        "WGSL shader pixels should update after advance_time"
    );
    let recorded = frame_ticks.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    assert!((recorded[0].0 - 0.4).abs() < 1e-4);
    assert!((recorded[0].1 - 0.4).abs() < 1e-4);

    // Change uniform u0 at the same elapsed time -> pixels update.
    *phase.lock().unwrap() = 2.1;
    app.render();
    let frame2 = app.pixels().to_vec();
    assert_ne!(
        frame1, frame2,
        "WGSL shader pixels should update when uniforms change"
    );
}

#[test]
fn invalid_wgsl_never_panics_and_mesh_shader_fallback_works() {
    let mut app = HeadlessApp::new(
        AppConfig {
            width: 160,
            height: 120,
            ..Default::default()
        },
        |_cx| {
            let bad = WgslProgram {
                wgsl: "fn broken( { !!!".to_string(),
                vertex_entry: "vs_main".to_string(),
                fragment_entry: "fs_main".to_string(),
                uniforms: Vec::new(),
            };
            let scene = Scene3D {
                nodes: vec![SceneObject::Mesh {
                    geometry: Geometry3D::Cylinder {
                        radius_top: 0.5,
                        radius_bottom: 0.9,
                        height: 1.6,
                        radial_segments: 16,
                    },
                    material: Material3D::Shader {
                        wgsl: "invalid mesh wgsl !!!".to_string(),
                        uniforms: Vec::new(),
                    },
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.2, 0.3, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    spin: [0.0, 0.5, 0.0],
                }],
                ..Scene3D::default()
            };
            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Row),
                    width: Some(Dimension::Px(160.0)),
                    height: Some(Dimension::Px(120.0)),
                    ..NativeStyle::default()
                })
                .child(wgsl_canvas(
                    NativeStyle {
                        width: Some(Dimension::Px(80.0)),
                        height: Some(Dimension::Px(120.0)),
                        ..NativeStyle::default()
                    },
                    bad,
                ))
                .child(canvas_3d(
                    NativeStyle {
                        width: Some(Dimension::Px(80.0)),
                        height: Some(Dimension::Px(120.0)),
                        ..NativeStyle::default()
                    },
                    scene,
                ))
                .build()
        },
    );
    assert!(distinct_quantized_colors(app.pixels()) >= 4);
    app.advance_time(0.1);
}

const DOUBLE_PLUS_ONE_COMPUTE_WGSL: &str = r#"
@group(0) @binding(0)
var<storage, read_write> data: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let idx = id.x;
    if (idx < arrayLength(&data)) {
        data[idx] = data[idx] * 2.0 + 1.0;
    }
}
"#;

#[test]
fn wgsl_compute_shader_executes_natively_on_gpu() {
    let engine = GpuEngine::global().lock().unwrap();
    let info = engine.gpu_adapter_info();
    println!(
        "GPU adapter: name={:?} backend={} device_type={} hw_accel={}",
        info.name, info.backend, info.device_type, info.hardware_accelerated
    );
    assert!(!info.name.is_empty());
    assert!(!info.backend.is_empty());
    assert!(!info.device_type.is_empty());

    let input: Vec<f32> = (0..128).map(|i| i as f32 * 0.5).collect();
    let res = engine.run_wgsl_compute(DOUBLE_PLUS_ONE_COMPUTE_WGSL, "main", &input);
    if engine.backend_name() == "wgpu" {
        let output = res.expect("WGSL compute shader should succeed on active wgpu adapter");
        assert_eq!(output.len(), input.len());
        for (inp, out) in input.iter().zip(output.iter()) {
            let expected = inp * 2.0 + 1.0;
            assert!(
                (out - expected).abs() < 1e-4,
                "expected {expected} for input {inp}, got {out}"
            );
        }
        let output2 = engine
            .run_wgsl_compute(
                DOUBLE_PLUS_ONE_COMPUTE_WGSL,
                "main",
                &[10.0, -3.0, 0.25, 42.0],
            )
            .expect("repeated WGSL compute dispatch should succeed");
        assert_eq!(output2, vec![21.0, -5.0, 1.5, 85.0]);
        assert!(
            engine
                .run_wgsl_compute("invalid compute wgsl !!!", "main", &input)
                .is_err()
        );
    } else {
        assert!(res.is_err());
    }
}

#[test]
fn example_aurora_wgsl_validates_and_renders() {
    let aurora_wgsl = include_str!("../../../examples/gpu-studio/src/shaders/aurora.wgsl");
    {
        let engine = GpuEngine::global().lock().unwrap();
        assert!(
            engine.validate_wgsl(aurora_wgsl).is_ok(),
            "examples/gpu-studio aurora.wgsl must validate cleanly"
        );
    }

    let mut app = HeadlessApp::new(
        AppConfig {
            title: "Aurora Example".to_string(),
            width: 320,
            height: 200,
            ..Default::default()
        },
        move |_cx| {
            wgsl_canvas(
                NativeStyle {
                    width: Some(Dimension::Px(320.0)),
                    height: Some(Dimension::Px(200.0)),
                    ..NativeStyle::default()
                },
                WgslProgram {
                    wgsl: aurora_wgsl.to_string(),
                    vertex_entry: "vs_main".to_string(),
                    fragment_entry: "fs_main".to_string(),
                    uniforms: vec![
                        ("speed".to_string(), 1.0),
                        ("frequency".to_string(), 4.0),
                        ("glow".to_string(), 1.15),
                    ],
                },
            )
        },
    );

    let frame0 = app.pixels().to_vec();
    let colors = distinct_quantized_colors(&frame0);
    assert!(
        colors >= 32,
        "expected rich aurora shader output, got only {colors} colors"
    );
    app.advance_time(0.5);
    assert_ne!(frame0.as_slice(), app.pixels());
}

#[test]
fn ui_layer_punches_gpu_cutout_without_cpu_readback() {
    use rusty_runtime::hooks::HookStore;
    use rusty_runtime::layout::compute_layout;
    use rusty_runtime::renderer::{InteractionState, Renderer, SkiaSoftwareRenderer};

    let store = HookStore::new(CssStylesheet::default());
    let vnode = store.render_and_flush(&|_cx| {
        el("div")
            .style(NativeStyle {
                display: Some(Display::Flex),
                flex_direction: Some(FlexDirection::Column),
                width: Some(Dimension::Px(400.0)),
                height: Some(Dimension::Px(300.0)),
                padding: Edges::all(Dimension::Px(20.0)),
                background_color: Some(Color::rgb(15, 23, 42)),
                ..NativeStyle::default()
            })
            .child(canvas_3d(
                NativeStyle {
                    width: Some(Dimension::Px(200.0)),
                    height: Some(Dimension::Px(120.0)),
                    border_width: Some(2.0),
                    border_color: Some(Color::rgb(51, 65, 85)),
                    border_radius: Some(8.0),
                    ..NativeStyle::default()
                },
                Scene3D::default(),
            ))
            .build()
    });

    let mut renderer = SkiaSoftwareRenderer::new(400, 300);
    let tree = compute_layout(&vnode, 400.0, 300.0, renderer.font_engine());
    let viewports = renderer.render_ui_layer(&tree, &InteractionState::default());

    assert_eq!(viewports.len(), 1);
    let vp = &viewports[0];
    assert_eq!(vp.gpu_w, 196); // 200 - 2*2 border
    assert_eq!(vp.gpu_h, 116); // 120 - 2*2 border
    assert_eq!(vp.dst_rect_px, [22.0, 22.0, 196.0, 116.0]);

    let pixels = renderer.pixels();
    // Outer chrome pixel (5, 5) must remain opaque.
    let chrome_idx = (5 * 400 + 5) * 4;
    assert_eq!(pixels[chrome_idx + 3], 255);
    // Center of GPU viewport cutout (120, 80) must be fully transparent so GPU composites underneath.
    let center_idx = (80 * 400 + 120) * 4;
    assert_eq!(pixels[center_idx + 3], 0);
}

#[test]
fn advance_time_runs_frame_callbacks_without_marking_dirty_unless_state_changes() {
    use rusty_runtime::hooks::{HookStore, StateSetter};

    let store = HookStore::new(CssStylesheet::default());
    let _ = store.render_and_flush(&|_cx| empty());
    store.take_dirty();

    // (a) No use_frame callbacks -> advancing time leaves the store clean and advances clock.
    store.advance_time(0.016);
    assert!(!store.is_dirty());
    assert!((store.elapsed_time() - 0.016).abs() < 1e-5);

    // (b) A frame callback runs every tick and observes elapsed time without dirtying the store.
    let seen = Arc::new(Mutex::new(Vec::<(f32, f32)>::new()));
    let seen_clone = Arc::clone(&seen);
    let _ = store.render_and_flush(&move |cx| {
        let s = Arc::clone(&seen_clone);
        cx.use_frame(move |dt, elapsed| {
            s.lock().unwrap().push((dt, elapsed));
        });
        empty()
    });
    store.take_dirty();

    store.advance_time(0.016);
    assert!(
        !store.is_dirty(),
        "frame callbacks alone must not dirty the store"
    );
    store.advance_time(0.034);
    assert!(
        !store.is_dirty(),
        "frame callbacks alone must not dirty the store"
    );
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!((seen[0].0 - 0.016).abs() < 1e-5);
        assert!((seen[0].1 - 0.032).abs() < 1e-5);
        assert!((seen[1].0 - 0.034).abs() < 1e-5);
        assert!((seen[1].1 - 0.066).abs() < 1e-5);
    }

    // (c) A frame callback that calls a state setter marks the store dirty.
    let setter_slot = Arc::new(Mutex::new(None::<StateSetter<i32>>));
    let setter_slot_clone = Arc::clone(&setter_slot);
    let _ = store.render_and_flush(&move |cx| {
        let (_count, set_count) = cx.use_state(|| 0i32);
        *setter_slot_clone.lock().unwrap() = Some(set_count.clone());
        cx.use_frame(move |_dt, _elapsed| {
            set_count.update(|n| n + 1);
        });
        empty()
    });
    store.take_dirty();

    store.advance_time(0.016);
    assert!(
        store.is_dirty(),
        "state setter called from a frame callback must dirty the store"
    );
    assert_eq!(setter_slot.lock().unwrap().as_ref().unwrap().get(), 1);
}

#[test]
fn double_sided_plane_is_lit_from_behind() {
    let scene = Scene3D {
        camera: Camera3D {
            fov_deg: 45.0,
            position: [0.0, 0.0, -5.0],
            target: [0.0, 0.0, 0.0],
        },
        background: Color::rgb(0, 0, 0),
        orbit_controls: false,
        nodes: vec![
            SceneObject::AmbientLight {
                color: Color::rgb(255, 255, 255),
                intensity: 0.0,
            },
            SceneObject::DirectionalLight {
                color: Color::rgb(255, 255, 255),
                intensity: 1.0,
                position: [0.0, 0.0, -5.0],
            },
            SceneObject::Mesh {
                geometry: Geometry3D::Plane {
                    width: 4.0,
                    height: 4.0,
                },
                material: Material3D::Standard {
                    color: Color::rgb(220, 60, 60),
                    roughness: 0.7,
                    metalness: 0.0,
                    wireframe: false,
                },
                position: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                spin: [0.0, 0.0, 0.0],
            },
        ],
    };

    let mut engine = GpuEngine::global().lock().unwrap();
    let frame = engine.render_scene_3d(&scene, 64, 64, 0.0, (0.0, 0.0), OrbitState::default());
    let center_idx = (32 * 64 + 32) * 4;
    let center = &frame[center_idx..center_idx + 4];
    assert!(
        center[0] > 120,
        "double-sided plane viewed from behind should be lit, got {center:?}"
    );
}

#[test]
fn transparent_wgsl_program_preserves_alpha() {
    let wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[idx], 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.8, 0.2, 0.4, 0.5);
}
"#;
    let program = WgslProgram {
        wgsl: wgsl.to_string(),
        vertex_entry: "vs_main".to_string(),
        fragment_entry: "fs_main".to_string(),
        uniforms: Vec::new(),
    };
    let mut engine = GpuEngine::global().lock().unwrap();
    if engine.backend_name() != "wgpu" {
        return;
    }
    let frame = engine.render_wgsl_program(&program, 64, 64, 0.0, (0.0, 0.0));
    let center_idx = (32 * 64 + 32) * 4;
    let a = frame[center_idx + 3];
    assert!(
        a < 255 && a > 100,
        "expected transparent WGSL shader alpha near 128, got {a}"
    );
    assert!(
        (frame[center_idx] as i32 - 204).abs() <= 2,
        "expected straight red channel near 204, got {}",
        frame[center_idx]
    );
}
