use std::collections::HashSet;
use std::time::Instant;

use rusty_runtime::prelude::*;

const SHADER_WGSL: &str = r#"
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
    let b = 0.5 + 0.5 * sin((in.uv.x + in.uv.y) * 5.0 + u.time + u.u0);
    return vec4<f32>(r, g, b, 1.0);
}
"#;

/// Quantize slightly so subtle shading gradients still count as distinct colors.
fn distinct_quantized_colors(pixels: &[u8]) -> usize {
    let mut seen = HashSet::new();
    for px in pixels.as_chunks::<4>().0 {
        seen.insert((px[0] / 4, px[1] / 4, px[2] / 4));
    }
    seen.len()
}

/// Copy an axis-aligned region out of a tightly packed RGBA frame buffer.
fn crop_region(pixels: &[u8], frame_w: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..(y + h) {
        let start = ((row * frame_w + x) * 4) as usize;
        let end = start + (w * 4) as usize;
        out.extend_from_slice(&pixels[start..end]);
    }
    out
}

fn rgb_at(pixels: &[u8], frame_w: u32, x: u32, y: u32) -> (u8, u8, u8) {
    let idx = ((y * frame_w + x) * 4) as usize;
    (pixels[idx], pixels[idx + 1], pixels[idx + 2])
}

fn three_d_scene(background: &str, accent: &str, geometry: Geometry3D, spin: [f32; 3]) -> Scene3D {
    Scene3D {
        camera: Camera3D {
            fov_deg: 45.0,
            position: [0.0, 1.5, 5.5],
            target: [0.0, 0.0, 0.0],
        },
        background: parse_color(background).unwrap(),
        orbit_controls: true,
        nodes: vec![
            SceneObject::AmbientLight {
                color: Color::rgb(255, 255, 255),
                intensity: 0.45,
            },
            SceneObject::DirectionalLight {
                color: Color::rgb(255, 244, 214),
                intensity: 1.3,
                position: [3.0, 5.0, 4.0],
            },
            SceneObject::Mesh {
                geometry,
                material: Material3D::Standard {
                    color: parse_color(accent).unwrap(),
                    roughness: 0.35,
                    metalness: 0.25,
                    wireframe: false,
                },
                position: [0.0, 0.0, 0.0],
                rotation: [0.35, 0.5, 0.0],
                scale: [1.0, 1.0, 1.0],
                spin,
            },
        ],
    }
}

fn wgsl_program(phase: f32, offset: f32) -> WgslProgram {
    WgslProgram {
        wgsl: SHADER_WGSL.to_string(),
        vertex_entry: "vs_main".to_string(),
        fragment_entry: "fs_main".to_string(),
        uniforms: vec![("phase".to_string(), phase), ("offset".to_string(), offset)],
    }
}

/// Layout (frame 640x400):
///   row 1: 3D scene A (280x220) at (0,0), 3D scene B (260x220) at (280,0)
///   row 2: WGSL A (220x150) at (0,220), WGSL B (240x150) at (220,220)
const FRAME_W: u32 = 640;
const FRAME_H: u32 = 400;
const SCENE_A_RECT: (u32, u32, u32, u32) = (0, 0, 280, 220);
const SCENE_B_RECT: (u32, u32, u32, u32) = (280, 0, 260, 220);
const WGSL_A_RECT: (u32, u32, u32, u32) = (0, 220, 220, 150);
const WGSL_B_RECT: (u32, u32, u32, u32) = (220, 220, 240, 150);

fn multi_viewport_app() -> HeadlessApp {
    HeadlessApp::new(
        AppConfig {
            title: "Multi Viewport".to_string(),
            width: FRAME_W,
            height: FRAME_H,
            ..Default::default()
        },
        |_cx| {
            let row1 = el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Row),
                    width: Some(Dimension::Px(FRAME_W as f32)),
                    height: Some(Dimension::Px(220.0)),
                    ..NativeStyle::default()
                })
                .child(canvas_3d(
                    NativeStyle {
                        width: Some(Dimension::Px(280.0)),
                        height: Some(Dimension::Px(220.0)),
                        ..NativeStyle::default()
                    },
                    three_d_scene(
                        "#0b1120",
                        "#ef4444",
                        Geometry3D::Box {
                            width: 1.6,
                            height: 1.6,
                            depth: 1.6,
                        },
                        [0.4, 1.1, 0.0],
                    ),
                ))
                .child(canvas_3d(
                    NativeStyle {
                        width: Some(Dimension::Px(260.0)),
                        height: Some(Dimension::Px(220.0)),
                        ..NativeStyle::default()
                    },
                    three_d_scene(
                        "#052e16",
                        "#38bdf8",
                        Geometry3D::Sphere {
                            radius: 1.0,
                            width_segments: 24,
                            height_segments: 16,
                        },
                        [0.0, 0.7, 0.2],
                    ),
                ))
                .build();

            let row2 = el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Row),
                    width: Some(Dimension::Px(FRAME_W as f32)),
                    height: Some(Dimension::Px(180.0)),
                    ..NativeStyle::default()
                })
                .child(wgsl_canvas(
                    NativeStyle {
                        width: Some(Dimension::Px(220.0)),
                        height: Some(Dimension::Px(150.0)),
                        ..NativeStyle::default()
                    },
                    wgsl_program(0.0, 0.0),
                ))
                .child(wgsl_canvas(
                    NativeStyle {
                        width: Some(Dimension::Px(240.0)),
                        height: Some(Dimension::Px(150.0)),
                        ..NativeStyle::default()
                    },
                    wgsl_program(1.9, 0.9),
                ))
                .build();

            el("div")
                .style(NativeStyle {
                    display: Some(Display::Flex),
                    flex_direction: Some(FlexDirection::Column),
                    width: Some(Dimension::Px(FRAME_W as f32)),
                    height: Some(Dimension::Px(FRAME_H as f32)),
                    background_color: Some(Color::rgb(4, 4, 4)),
                    ..NativeStyle::default()
                })
                .child(row1)
                .child(row2)
                .build()
        },
    )
}

#[test]
fn multiple_gpu_viewports_render_isolated_and_animate() {
    let mut app = multi_viewport_app();
    let backend = app.gpu_backend_name();
    let info = app.gpu_adapter_info();
    println!(
        "multi-viewport GPU backend: {backend} ({} / {} / {})",
        info.name, info.backend, info.device_type
    );
    assert!(backend == "wgpu" || backend == "software-3d");

    // Hardware wgpu renders smooth shading; the deterministic CPU fallback is flat-shaded.
    let min_colors = if backend == "wgpu" { 8 } else { 2 };

    let frame0 = app.pixels().to_vec();
    let scene_a = crop_region(
        &frame0,
        FRAME_W,
        SCENE_A_RECT.0,
        SCENE_A_RECT.1,
        SCENE_A_RECT.2,
        SCENE_A_RECT.3,
    );
    let scene_b = crop_region(
        &frame0,
        FRAME_W,
        SCENE_B_RECT.0,
        SCENE_B_RECT.1,
        SCENE_B_RECT.2,
        SCENE_B_RECT.3,
    );
    let wgsl_a = crop_region(
        &frame0,
        FRAME_W,
        WGSL_A_RECT.0,
        WGSL_A_RECT.1,
        WGSL_A_RECT.2,
        WGSL_A_RECT.3,
    );
    let wgsl_b = crop_region(
        &frame0,
        FRAME_W,
        WGSL_B_RECT.0,
        WGSL_B_RECT.1,
        WGSL_B_RECT.2,
        WGSL_B_RECT.3,
    );

    for (name, region) in [
        ("3D scene A", &scene_a),
        ("3D scene B", &scene_b),
        ("WGSL A", &wgsl_a),
        ("WGSL B", &wgsl_b),
    ] {
        let colors = distinct_quantized_colors(region);
        println!("{name} distinct quantized colors: {colors}");
        assert!(
            colors >= min_colors,
            "expected rich pixels in {name}, got only {colors} distinct colors (min {min_colors})"
        );
    }

    // Each 3D viewport shows its own background, so cross-talk would overwrite these corners.
    let bg_a = rgb_at(&frame0, FRAME_W, SCENE_A_RECT.0 + 4, SCENE_A_RECT.1 + 4);
    let bg_b = rgb_at(&frame0, FRAME_W, SCENE_B_RECT.0 + 4, SCENE_B_RECT.1 + 4);
    assert_ne!(
        bg_a, bg_b,
        "3D viewports should have distinct background colors (no cross-talk)"
    );
    assert!(
        bg_a.2 > bg_a.1 && bg_a.2 > bg_a.0,
        "scene A should keep its blue-tinted background, got {bg_a:?}"
    );
    assert!(
        bg_b.1 > bg_b.0 && bg_b.1 > bg_b.2,
        "scene B should keep its green-tinted background, got {bg_b:?}"
    );

    // The two WGSL viewports use different uniforms, so their first pixels must differ.
    let px_wgsl_a = rgb_at(&frame0, FRAME_W, WGSL_A_RECT.0 + 2, WGSL_A_RECT.1 + 2);
    let px_wgsl_b = rgb_at(&frame0, FRAME_W, WGSL_B_RECT.0 + 2, WGSL_B_RECT.1 + 2);
    assert_ne!(
        px_wgsl_a, px_wgsl_b,
        "WGSL viewports with different uniforms must not render identical pixels"
    );

    // The uncovered strip below the viewports stays at the root background.
    let outside = rgb_at(&frame0, FRAME_W, 320, 390);
    assert_eq!(
        outside,
        (4, 4, 4),
        "viewports must not bleed outside their bounds"
    );

    // Advancing time must animate both 3D scenes and both WGSL canvases.
    app.advance_time(0.5);
    let frame1 = app.pixels().to_vec();
    let scene_a1 = crop_region(
        &frame1,
        FRAME_W,
        SCENE_A_RECT.0,
        SCENE_A_RECT.1,
        SCENE_A_RECT.2,
        SCENE_A_RECT.3,
    );
    let scene_b1 = crop_region(
        &frame1,
        FRAME_W,
        SCENE_B_RECT.0,
        SCENE_B_RECT.1,
        SCENE_B_RECT.2,
        SCENE_B_RECT.3,
    );
    let wgsl_a1 = crop_region(
        &frame1,
        FRAME_W,
        WGSL_A_RECT.0,
        WGSL_A_RECT.1,
        WGSL_A_RECT.2,
        WGSL_A_RECT.3,
    );
    let wgsl_b1 = crop_region(
        &frame1,
        FRAME_W,
        WGSL_B_RECT.0,
        WGSL_B_RECT.1,
        WGSL_B_RECT.2,
        WGSL_B_RECT.3,
    );

    assert_ne!(scene_a, scene_a1, "3D scene A should animate with time");
    assert_ne!(scene_b, scene_b1, "3D scene B should animate with time");
    assert_ne!(wgsl_a, wgsl_a1, "WGSL viewport A should animate with time");
    assert_ne!(wgsl_b, wgsl_b1, "WGSL viewport B should animate with time");
}

fn routed_gpu_app() -> HeadlessApp {
    HeadlessApp::new(
        AppConfig {
            title: "Routed GPU".to_string(),
            width: 480,
            height: 320,
            ..Default::default()
        },
        |cx| {
            routes(
                cx,
                vec![
                    route("/", |_cx| {
                        canvas_3d(
                            NativeStyle {
                                width: Some(Dimension::Px(480.0)),
                                height: Some(Dimension::Px(320.0)),
                                ..NativeStyle::default()
                            },
                            three_d_scene(
                                "#0b1120",
                                "#f59e0b",
                                Geometry3D::Torus {
                                    radius: 0.9,
                                    tube: 0.3,
                                    radial_segments: 16,
                                    tubular_segments: 32,
                                },
                                [0.9, 0.7, 0.2],
                            ),
                        )
                    }),
                    route("/shader", |_cx| {
                        wgsl_canvas(
                            NativeStyle {
                                width: Some(Dimension::Px(480.0)),
                                height: Some(Dimension::Px(320.0)),
                                ..NativeStyle::default()
                            },
                            wgsl_program(0.4, 0.3),
                        )
                    }),
                ],
            )
        },
    )
}

#[test]
fn route_switch_between_3d_scene_and_wgsl_shader() {
    let mut app = routed_gpu_app();
    let min_colors = if app.gpu_backend_name() == "wgpu" {
        8
    } else {
        2
    };
    assert_eq!(app.current_path(), "/");

    let scene_frame = app.pixels().to_vec();
    assert!(
        distinct_quantized_colors(&scene_frame) >= min_colors,
        "3D route should render rich scene pixels"
    );

    app.navigate("/shader");
    assert_eq!(app.current_path(), "/shader");
    let shader_frame = app.pixels().to_vec();
    let shader_min = if app.gpu_backend_name() == "wgpu" {
        8
    } else {
        2
    };
    assert!(
        distinct_quantized_colors(&shader_frame) >= shader_min,
        "WGSL route should render rich shader pixels"
    );
    assert_ne!(
        scene_frame, shader_frame,
        "navigating from 3D scene to shader must change rendered output"
    );

    app.navigate("/");
    assert_eq!(app.current_path(), "/");
    let scene_again = app.pixels().to_vec();
    assert_ne!(
        scene_again, shader_frame,
        "navigating back to 3D scene must replace the shader output"
    );
    assert!(
        distinct_quantized_colors(&scene_again) >= min_colors,
        "3D content should render again after navigating back"
    );
}

#[test]
#[ignore = "performance benchmark; run with --ignored --nocapture"]
fn benchmark_multi_viewport_frame_pacing() {
    const WARMUP_FRAMES: usize = 10;
    const MEASURED_FRAMES: usize = 120;

    let mut app = multi_viewport_app();
    println!(
        "benchmark GPU backend: {} ({})",
        app.gpu_backend_name(),
        app.gpu_adapter_info().name
    );

    for _ in 0..WARMUP_FRAMES {
        app.advance_time(1.0 / 60.0);
    }

    let mut samples_ms = Vec::with_capacity(MEASURED_FRAMES);
    for _ in 0..MEASURED_FRAMES {
        let start = Instant::now();
        app.advance_time(1.0 / 60.0);
        samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    let sorted = {
        let mut s = samples_ms.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        s
    };
    let avg = samples_ms.iter().sum::<f64>() / samples_ms.len() as f64;
    let p50 = sorted[sorted.len() / 2];
    let p95 = sorted[((sorted.len() as f64) * 0.95).ceil() as usize - 1];
    let max = sorted[sorted.len() - 1];

    println!(
        "multi-viewport headless frames={MEASURED_FRAMES} avg={avg:.3}ms p50={p50:.3}ms p95={p95:.3}ms max={max:.3}ms"
    );

    assert_eq!(samples_ms.len(), MEASURED_FRAMES);
    assert!(
        avg.is_finite() && avg > 0.0,
        "average frame time must be positive"
    );
    assert!(p50.is_finite() && p95.is_finite());
    assert!(app.pixels().len() == (FRAME_W * FRAME_H * 4) as usize);
}

#[test]
fn offscreen_multi_size_viewports_render_cleanly_across_frames() {
    let mut engine = GpuEngine::global().lock().unwrap();
    let red_scene = three_d_scene(
        "#450a0a",
        "#ef4444",
        Geometry3D::Box {
            width: 1.5,
            height: 1.5,
            depth: 1.5,
        },
        [0.0, 0.0, 0.0],
    );
    let blue_scene = three_d_scene(
        "#082f49",
        "#38bdf8",
        Geometry3D::Sphere {
            radius: 1.0,
            width_segments: 16,
            height_segments: 12,
        },
        [0.0, 0.0, 0.0],
    );
    let sizes = [(120u32, 80u32), (160, 96), (96, 128), (120, 80), (160, 96)];
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let scene = if i % 2 == 0 { &red_scene } else { &blue_scene };
        let frame = engine.render_scene_3d(scene, w, h, 0.0, (0.0, 0.0), OrbitState::default());
        assert_eq!(frame.len(), (w * h * 4) as usize);
        let corner = rgb_at(&frame, w, 2, 2);
        if i % 2 == 0 {
            assert!(
                corner.0 > corner.2,
                "size ({w}, {h}) red scene corner should stay red-tinted, got {corner:?}"
            );
        } else {
            assert!(
                corner.2 > corner.0,
                "size ({w}, {h}) blue scene corner should stay blue-tinted, got {corner:?}"
            );
        }
    }
}
