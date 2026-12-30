use rusty_runtime::js_web::{ArrayBuffer, Float32Array, Uint8Array};
use rusty_runtime::webgpu::{
    GPUBufferUsage, GPUCanvasContext, GPUColorWrite, GPUMapMode, GPUShaderStage, GPUTextureUsage,
    js_gpu,
};
use serde_json::json;

#[test]
fn webgpu_constants_match_spec() {
    assert_eq!(GPUBufferUsage::MAP_READ, 0x0001 as f64);
    assert_eq!(GPUBufferUsage::MAP_WRITE, 0x0002 as f64);
    assert_eq!(GPUBufferUsage::COPY_SRC, 0x0004 as f64);
    assert_eq!(GPUBufferUsage::COPY_DST, 0x0008 as f64);
    assert_eq!(GPUBufferUsage::INDEX, 0x0010 as f64);
    assert_eq!(GPUBufferUsage::VERTEX, 0x0020 as f64);
    assert_eq!(GPUBufferUsage::UNIFORM, 0x0040 as f64);
    assert_eq!(GPUBufferUsage::STORAGE, 0x0080 as f64);
    assert_eq!(GPUBufferUsage::INDIRECT, 0x0100 as f64);
    assert_eq!(GPUBufferUsage::QUERY_RESOLVE, 0x0200 as f64);

    assert_eq!(GPUTextureUsage::COPY_SRC, 0x01 as f64);
    assert_eq!(GPUTextureUsage::COPY_DST, 0x02 as f64);
    assert_eq!(GPUTextureUsage::TEXTURE_BINDING, 0x04 as f64);
    assert_eq!(GPUTextureUsage::STORAGE_BINDING, 0x08 as f64);
    assert_eq!(GPUTextureUsage::RENDER_ATTACHMENT, 0x10 as f64);

    assert_eq!(GPUShaderStage::VERTEX, 0x1 as f64);
    assert_eq!(GPUShaderStage::FRAGMENT, 0x2 as f64);
    assert_eq!(GPUShaderStage::COMPUTE, 0x4 as f64);

    assert_eq!(GPUMapMode::READ, 0x0001 as f64);
    assert_eq!(GPUMapMode::WRITE, 0x0002 as f64);

    assert_eq!(GPUColorWrite::RED, 0x1 as f64);
    assert_eq!(GPUColorWrite::GREEN, 0x2 as f64);
    assert_eq!(GPUColorWrite::BLUE, 0x4 as f64);
    assert_eq!(GPUColorWrite::ALPHA, 0x8 as f64);
    assert_eq!(GPUColorWrite::ALL, 0xF as f64);
}

#[tokio::test]
async fn webgpu_buffer_write_copy_map_and_readback() {
    let gpu = js_gpu();
    assert_eq!(gpu.get_preferred_canvas_format(), "bgra8unorm");
    assert!(!gpu.wgsl_language_features().is_empty());

    let adapter = gpu
        .request_adapter(json!({ "powerPreference": "high-performance" }))
        .await
        .expect("adapter should be available (native or software fallback)");
    assert!(!adapter.name.is_empty());
    let adapter_info = adapter.request_adapter_info().await;
    assert!(adapter_info.is_object());

    let device = adapter
        .request_device(json!({ "label": "test-device" }))
        .await;
    assert_eq!(device.label, "test-device");
    assert_eq!(device.submitted_command_count(), 0);

    let wgsl = r#"
        @compute @workgroup_size(1)
        fn main() {}
    "#;
    let shader = device.create_shader_module(json!({ "label": "noop", "code": wgsl }));
    assert_eq!(shader.code, wgsl);
    let comp_info = shader.get_compilation_info().await;
    assert_eq!(comp_info["messages"].as_array().map(Vec::len), Some(0));

    let src = device.create_buffer(json!({
        "label": "src",
        "size": 16,
        "usage": GPUBufferUsage::COPY_SRC + GPUBufferUsage::COPY_DST,
    }));
    let dst = device.create_buffer(json!({
        "label": "dst",
        "size": 16,
        "usage": GPUBufferUsage::COPY_DST + GPUBufferUsage::MAP_READ,
    }));

    let input = Float32Array::from_vec(vec![1.5, -2.25, 3.0, 4.75]);
    device.queue.write_buffer(&src, 0.0, &input);

    let encoder = device.create_command_encoder(json!({ "label": "copy-enc" }));
    encoder.copy_buffer_to_buffer(&src, 0.0, &dst, 0.0, 16.0);
    let cmd = encoder.finish();
    assert_eq!(cmd.command_count(), 1);
    device.queue.submit(vec![cmd]);
    device.queue.on_submitted_work_done().await;
    assert_eq!(device.submitted_command_count(), 1);

    dst.map_async(GPUMapMode::READ).await;
    let mapped = dst.get_mapped_range();
    let expected: Vec<u8> = [1.5_f32, -2.25, 3.0, 4.75]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(mapped.to_vec(), expected);
    assert_eq!(dst.read_bytes(), expected);
    dst.unmap();

    // Verify write_buffer_slice and Uint8Array/ArrayBuffer conversions.
    let raw_buf = device.create_buffer(json!({
        "size": 8,
        "usage": GPUBufferUsage::COPY_DST + GPUBufferUsage::COPY_SRC,
    }));
    device
        .queue
        .write_buffer(&raw_buf, 0.0, Uint8Array::from_bytes(&[10, 20, 30, 40]));
    device.queue.write_buffer_slice(
        &raw_buf,
        4.0,
        ArrayBuffer::from_bytes(vec![99, 50, 60, 70]),
        1.0,
        3.0,
    );
    assert_eq!(raw_buf.read_bytes(), vec![10, 20, 30, 40, 50, 60, 70, 0]);

    // Verify clear_buffer clears the staging bytes.
    let clear_enc = device.create_command_encoder(json!({}));
    clear_enc.clear_buffer(&raw_buf, 0.0, 4.0);
    device.queue.submit(vec![clear_enc.finish()]);
    assert_eq!(raw_buf.read_bytes(), vec![0, 0, 0, 0, 50, 60, 70, 0]);
    assert_eq!(device.submitted_command_count(), 2);

    src.destroy();
    dst.destroy();
    raw_buf.destroy();
}

#[tokio::test]
async fn webgpu_render_compute_passes_and_canvas_context() {
    let adapter = js_gpu()
        .request_adapter(json!({}))
        .await
        .expect("adapter available");
    let device = adapter.request_device(json!({})).await;

    let canvas = GPUCanvasContext::new(640.0, 480.0);
    canvas.configure(json!({
        "format": "bgra8unorm",
        "usage": GPUTextureUsage::RENDER_ATTACHMENT + GPUTextureUsage::COPY_SRC,
        "alphaMode": "premultiplied",
    }));
    let surface_tex = canvas.get_current_texture();
    assert_eq!(surface_tex.width, 640.0);
    assert_eq!(surface_tex.height, 480.0);
    assert_eq!(surface_tex.format, "bgra8unorm");
    let view = surface_tex.create_view(json!({ "label": "frame-view" }));
    assert_eq!(view.format, "bgra8unorm");

    let bgl = device.create_bind_group_layout(json!({ "label": "bgl" }));
    let bg = device.create_bind_group(json!({ "label": "bg" }));
    let layout = device.create_pipeline_layout(json!({ "label": "layout" }));
    let render_pipeline = device
        .create_render_pipeline_async(json!({ "label": "render-pipe" }))
        .await;
    let compute_pipeline = device
        .create_compute_pipeline_async(json!({ "label": "compute-pipe" }))
        .await;
    let _ = (&bgl, &layout, render_pipeline.get_bind_group_layout(0.0));
    let _ = compute_pipeline.get_bind_group_layout(0.0);

    let vbuf = device.create_buffer(json!({
        "label": "verts",
        "size": 48,
        "usage": GPUBufferUsage::VERTEX + GPUBufferUsage::COPY_DST,
    }));
    let ibuf = device.create_buffer(json!({
        "label": "indices",
        "size": 16,
        "usage": GPUBufferUsage::INDEX + GPUBufferUsage::COPY_DST,
    }));
    let indirect = device.create_buffer(json!({
        "label": "indirect",
        "size": 16,
        "usage": GPUBufferUsage::INDIRECT + GPUBufferUsage::COPY_DST,
    }));

    let bundle_enc = device.create_render_bundle_encoder(json!({ "label": "bundle" }));
    bundle_enc.set_pipeline(&render_pipeline);
    bundle_enc.set_bind_group(0.0, &bg);
    bundle_enc.set_vertex_buffer(0.0, &vbuf);
    bundle_enc.set_index_buffer(&ibuf, "uint16");
    bundle_enc.draw(3.0, 1.0, 0.0, 0.0);
    bundle_enc.draw_indexed(3.0, 1.0, 0.0, 0.0, 0.0);
    let bundle = bundle_enc.finish();

    let query_set = device.create_query_set(json!({ "type": "timestamp", "count": 2 }));
    let _sampler = device.create_sampler(json!({ "magFilter": "linear" }));

    let encoder = device.create_command_encoder(json!({ "label": "frame" }));
    encoder.write_timestamp(&query_set, 0.0);

    let rpass = encoder.begin_render_pass(json!({ "label": "main-render" }));
    rpass.set_pipeline(&render_pipeline);
    rpass.set_bind_group(0.0, &bg);
    rpass.set_vertex_buffer(0.0, &vbuf);
    rpass.set_index_buffer(&ibuf, "uint32");
    rpass.set_viewport(0.0, 0.0, 640.0, 480.0, 0.0, 1.0);
    rpass.set_scissor_rect(0.0, 0.0, 640.0, 480.0);
    rpass.set_blend_constant(json!([1.0, 1.0, 1.0, 1.0]));
    rpass.set_stencil_reference(1.0);
    rpass.draw(3.0, 1.0, 0.0, 0.0);
    rpass.draw_indexed(3.0, 1.0, 0.0, 0.0, 0.0);
    rpass.draw_indirect(&indirect, 0.0);
    rpass.draw_indexed_indirect(&indirect, 0.0);
    rpass.execute_bundles(vec![bundle]);
    rpass.end();

    let cpass = encoder.begin_compute_pass(json!({ "label": "main-compute" }));
    cpass.set_pipeline(&compute_pipeline);
    cpass.set_bind_group(0.0, &bg);
    cpass.dispatch_workgroups(4.0, 2.0, 1.0);
    cpass.dispatch_workgroups_indirect(&indirect, 0.0);
    cpass.end();

    encoder.write_timestamp(&query_set, 1.0);
    let cmd = encoder.finish();
    assert_eq!(cmd.command_count(), 4);

    device.queue.submit(vec![cmd]);
    assert_eq!(device.submitted_command_count(), 1);

    device.push_error_scope("validation");
    let _invalid = device.create_shader_module(json!({ "code": "fn broken( { !!!" }));
    let info = _invalid.get_compilation_info().await;
    let scoped_err = device.pop_error_scope().await;
    if device.has_native_wgpu() {
        assert_eq!(
            info["messages"].as_array().map(Vec::len),
            Some(1),
            "expected validation error for invalid WGSL on native wgpu"
        );
        assert!(scoped_err.is_some());
    } else {
        assert!(info["messages"].is_array());
    }

    canvas.unconfigure();
    surface_tex.destroy();
    query_set.destroy();
    device.destroy();
}
