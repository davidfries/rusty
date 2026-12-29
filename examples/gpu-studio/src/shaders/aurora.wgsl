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
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = p * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn aurora_band(p: vec2<f32>, t: f32, freq: f32, offset_y: f32, phase: f32, sharpness: f32) -> f32 {
    let wave_a = sin(p.x * freq + t * 0.9 + phase) * 0.16;
    let wave_b = sin(p.x * freq * 1.9 - t * 1.35 + phase * 1.7) * 0.07;
    let wave_c = cos(p.x * freq * 0.65 + t * 0.5 - phase * 0.8) * 0.09;
    let center = offset_y + wave_a + wave_b + wave_c;
    let dist = abs(p.y - center);
    let curtain = exp(-dist * sharpness);
    let shimmer = 0.72 + 0.28 * sin(p.x * freq * 3.2 - t * 2.1 + p.y * 4.5 + phase);
    let vertical_fade = smoothstep(-0.95, 0.15, p.y - center + 0.35);
    return curtain * shimmer * (0.45 + 0.55 * vertical_fade);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let res_w = max(u.width, 1.0);
    let res_h = max(u.height, 1.0);
    let aspect = res_w / res_h;

    let speed = select(u.u0, 1.0, u.u0 == 0.0);
    let freq = select(u.u1, 4.0, u.u1 == 0.0);
    let glow = select(u.u2, 1.15, u.u2 == 0.0);
    let t = u.time * speed;

    let has_mouse = (u.mouse_x > 0.0) || (u.mouse_y > 0.0);
    let mouse_shift_x = select(0.0, (u.mouse_x / res_w - 0.5) * 0.65, has_mouse);
    let mouse_shift_y = select(0.0, (0.5 - u.mouse_y / res_h) * 0.28, has_mouse);

    let centered = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let p = vec2<f32>(centered.x * aspect + mouse_shift_x, centered.y + mouse_shift_y);

    let sky_t = clamp(in.uv.y, 0.0, 1.0);
    let sky_bottom = vec3<f32>(0.010, 0.018, 0.055);
    let sky_top = vec3<f32>(0.025, 0.048, 0.125);
    var color = mix(sky_bottom, sky_top, sky_t);

    let plasma_a = sin(p.x * freq * 0.55 + t * 0.6);
    let plasma_b = cos(p.y * freq * 0.45 - t * 0.45);
    let plasma = 0.5 + 0.5 * sin(plasma_a * 2.2 + plasma_b * 2.0 + t * 0.5);
    color = color + vec3<f32>(0.025, 0.045, 0.13) * plasma * glow * 0.5;

    let band_cyan = aurora_band(p, t, freq, -0.05, 0.0, 4.6);
    let band_emerald = aurora_band(p, t * 1.15, freq * 0.85, 0.18, 2.1, 5.4);
    let band_violet = aurora_band(p, t * 0.82, freq * 1.12, -0.22, 4.2, 4.2);

    let col_cyan = vec3<f32>(0.08, 0.78, 0.98);
    let col_emerald = vec3<f32>(0.10, 0.92, 0.55);
    let col_violet = vec3<f32>(0.62, 0.22, 0.96);

    let ribbon_color =
        col_cyan * band_cyan * 0.95 +
        col_emerald * band_emerald * 0.78 +
        col_violet * band_violet * 0.85;
    color = color + ribbon_color * glow;

    let horizon = exp(-abs(centered.y + 0.82) * 3.8);
    color = color + vec3<f32>(0.05, 0.18, 0.30) * horizon * (0.5 + 0.5 * glow);

    let vig_dist = length(centered * vec2<f32>(0.78, 0.92));
    let vignette = clamp(1.0 - vig_dist * 0.34, 0.38, 1.0);
    color = color * vignette;
    color = color / (color + vec3<f32>(0.85, 0.85, 0.85));

    return vec4<f32>(clamp(color, vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0)), 1.0);
}
