# GPU Performance & Frame Pacing

Rusty's native runtime renders React UI, 3D `Scene3D` viewports, and custom WGSL
(`WgslCanvas`) viewports into a single window. This document explains how a frame
is produced, why the old fixed-timer animation loop could drop frames, and how to
regression-test and profile frame pacing locally or in CI.

## GPU frame pipeline

The desktop path (`DesktopPlatform`) uses `GpuWindowPresenter` on a
`wgpu::Surface` (or `softbuffer` when no GPU surface is available). Each frame:

1. **One present pass per frame.** The 2D UI layer and every GPU viewport are
   composited in a single command encoder and submitted once (`queue().submit`),
   then presented via the swapchain (`PresentMode::AutoVsync`/`Fifo`).
2. **Cached 2D UI layer.** The RGBA UI layer is uploaded to a texture only when
   UI state/layout actually changed; animation frames that only redraw GPU
   viewports reuse the cached UI texture instead of re-uploading pixels.
3. **Direct-to-VRAM viewport rendering.** Each `canvas_3d` / `wgsl_canvas`
   viewport renders directly into its own GPU-resident texture target,
   respecting layout bounds, clipping, border radius, and opacity. Viewport
   textures are reallocated only when their size changes; no per-frame CPU
   readback is required.
4. **Multi-viewport batching.** Multiple viewports in one app frame share the
   same device, queue, and single submission. Viewport targets are indexed by
   viewport order and reused across frames so adding several 3D/WGSL canvases
   does not multiply submission or readback overhead.
5. **Vsync-paced animation loop.** On the native `wgpu` backend, an animated
   app keeps `ControlFlow::Poll` and requests the next redraw after each
   presented frame. The `Fifo`/`AutoVsync` present mode blocks at the display
   refresh rate, so the loop naturally produces one frame per vblank at 60 Hz,
   120 Hz, or whatever the display reports. The softbuffer fallback, which does
   not block on vsync, uses a drift-free 60 Hz deadline instead. When nothing is
   animated, the loop sleeps with `ControlFlow::Wait` and only redraws on input
   or state changes; occluded or minimized windows suspend animation and reset
   the frame clock on resume.

The headless test harness (`HeadlessApp`) exercises the same `GpuEngine` render
paths (3D scenes and WGSL programs) through an offscreen render + CPU pixel
readback, so multi-viewport regressions can be caught without a display server.

## Why the old fixed 16ms timer dropped frames

Previously `DesktopPlatform::about_to_wait` used a fixed `16ms` interval and
scheduled the next tick with `Instant::now() + 16ms` after each tick. That has
two problems:

- It is not aligned to the display's real refresh interval (e.g. 16.67ms at
  60Hz, or 8.33ms at 120Hz), so ticks drift against vsync and occasionally miss
  a vblank, producing visible micro-stutters or halved effective frame rate.
- Time spent running hooks, layout, and presentation pushes each scheduled tick
  later; there is no back-pressure from presentation, so the loop can fall
  behind and then bunch up frames when the event loop catches up.

Driving animation from present cadence (and only waking when an animation is
actually active) keeps 3D scenes, WGSL shaders, and `use_frame` animation smooth
and avoids re-rendering static UI.

`use_frame` callbacks alone no longer mark the hook store dirty. As in React,
frame callbacks mutate refs or other non-reactive data; only callbacks that call
a state setter (or `mark_dirty`) trigger a component-tree and layout rebuild.

## Running the multi-viewport tests

Regression test (runs by default):

```bash
cargo test -p rusty-runtime --test gpu_multi_viewport
```

It covers four simultaneous viewports (two distinct 3D scenes + two WGSL
canvases), checks per-region pixel richness, isolation (no cross-talk), and
time-based animation, plus route switching between a 3D page and a WGSL page.

Benchmark (ignored by default; prints average and p50/p95 CPU frame times over
~120 frames):

```bash
cargo test --release -p rusty-runtime --test gpu_multi_viewport -- --ignored --nocapture
```

`--release` is recommended for representative numbers; debug builds include
layout and shader-compile overhead but the in-memory readback path is still
useful for relative comparisons.

## Environment variables

| Variable | Values | Effect |
| --- | --- | --- |
| `RUSTY_GPU_BACKEND` | `metal`, `vulkan`, `dx12`, `gl`, `all`, `software` | Force a specific `wgpu` backend. `all` (the default) prefers a high-performance adapter. `software` selects the deterministic CPU `software-3d` fallback (no GPU adapter required; useful for CI containers). |
| `RUSTY_GPU_DEBUG` | any value (e.g. `1`) | Emit GPU adapter/device diagnostics to stderr during initialization. |

Note: on macOS only Metal is available; on Linux use `vulkan` or `gl`; on
Windows `dx12` or `vulkan`.

## Troubleshooting frame drops

- **Window occluded or minimized:** vsync/swapchain presentation may block or
  the OS may throttle redraws. Check whether frames resume when the window is
  visible and focused.
- **Software fallback in use:** if `RUSTY_GPU_BACKEND=software` is set, or no
  GPU adapter is found, rendering happens on the CPU and will be much slower for
  large viewports or complex shaders. Check adapter info (`RUSTY_GPU_DEBUG=1`
  or the benchmark header).
- **Huge physical canvas sizes:** HiDPI/Retina scale factors multiply CSS pixel
  sizes (e.g. 2x DPR turns a 1920x1080 canvas into 3840x2160 pixels per
  viewport, capped at 4096 pixels per side). Prefer smaller canvases or hide
  off-screen views if fragment cost is high.
- **`use_frame` callbacks updating reactive state every frame:** callbacks that
  only mutate refs no longer dirty the hook store, but a callback that calls a
  state setter every frame re-runs the component tree, layout, and UI painting
  every frame. Keep per-frame state updates minimal and prefer shader uniforms /
  GPU animation for visual motion where possible.
- **Too many simultaneous viewports:** each viewport owns a GPU texture target.
  Reduce off-screen canvases or pause rendering for hidden routes/viewports.
- **Driver/validation overhead:** create shader pipelines once and avoid
  changing WGSL source strings every frame; uniform-only updates are cheap.
