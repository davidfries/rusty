# Rusty

**Rusty** is an ahead-of-time (AOT) framework that ports React + TypeScript web apps into cross-platform native Rust applications — no WebView, no embedded JavaScript runtime.

It parses TSX/TS/JSX/JS, CSS, and `.wgsl` shaders with [`oxc_parser`](https://oxc.rs), lowers components, hooks, styles, routes, Three.js / React Three Fiber 3D scenes, and WGSL shaders into a typed Rust-oriented intermediate representation (`AppIR`), generates a standalone Rust crate, and executes it on a pure-Rust native runtime (`wgpu` + `taffy` + `tiny-skia` + `fontdue`/`fontdb` + `winit` + `softbuffer` + `tokio`/`reqwest`).

## Quickstart

Try Rusty on the bundled [`examples/todo-dashboard`](examples/todo-dashboard/src/App.tsx) and GPU-accelerated [`examples/gpu-studio`](examples/gpu-studio/src/App.tsx) apps:

```bash
# Analyze a React + TypeScript project and print its portability report
cargo run -p rusty-cli -- check examples/todo-dashboard
cargo run -p rusty-cli -- check examples/gpu-studio

# Port a project into a standalone native Rust crate (including PORTING_REPORT.md)
cargo run -p rusty-cli -- port examples/gpu-studio -o /tmp/gpu-studio-rs

# Port and compile into a native binary
cargo run -p rusty-cli -- build examples/gpu-studio -o /tmp/gpu-studio-rs

# Port, compile, and launch the native desktop window
cargo run -p rusty-cli -- run examples/gpu-studio -o /tmp/gpu-studio-rs

# Scaffold a new Rusty-ready React + TypeScript starter project
cargo run -p rusty-cli -- init my-app
```

You can also drive the parse-and-generate pipeline programmatically:

```rust
use std::path::Path;
use rusty_codegen::{CodegenOptions, generate_project};
use rusty_frontend::parse_project;

let app_ir = parse_project(Path::new("examples/todo-dashboard"))?;
println!("{}", app_ir.portability_report());

let project = generate_project(&app_ir, &CodegenOptions::default())?;
project.write_to_dir(Path::new("out/todo-dashboard-rs"))?;
```

## Architecture Overview

```text
React / TSX / TS / CSS / WGSL
         │
         ▼
  rusty-frontend (oxc_parser 0.56 + walkdir)
         │  scans project, parses CSS/WGSL & ASTs, lowers UI + R3F/Three.js + WGSL
         ▼
     rusty-ir (AppIR, ComponentIR, HookIR, ViewNodeIR, GPU Scene/Shader IR)
         │
         ▼
   rusty-codegen (emit_types, emit_style, emit_view, emit_component, shaders, report)
         │
         ▼
Standalone Rust Crate (Cargo.toml, src/*.rs, src/shaders.rs, PORTING_REPORT.md)
         │  depends on
         ▼
   rusty-runtime
   ├─ Hooks & Router (HookStore, Cx, use_frame, RouterState)
   ├─ Layout (taffy 0.7 Flexbox/Grid + fontdue/fontdb text measurement)
   ├─ GPU Engine (wgpu 24: Metal, Vulkan, DX12, OpenGL/GLES + WGSL graphics/compute + 3D PBR + OrbitControls)
   ├─ 2D UI & Compositing (Renderer trait → SkiaSoftwareRenderer via tiny-skia 0.11)
   ├─ Windowing (Platform trait → DesktopPlatform via winit 0.30 + native wgpu::Surface, softbuffer fallback)
   └─ Async & HTTP (tokio 1 multi-thread runtime + reqwest 0.12 rustls)
```

For a deeper technical walkthrough of each stage, see [ARCHITECTURE.md](ARCHITECTURE.md).

## Workspace Crates

| Crate | Purpose |
| --- | --- |
| [`rusty-style`](crates/rusty-style/src/lib.rs) | Unified `NativeStyle` / `CssStylesheet` types, HTML tag defaults (`default_tag_style`), CSS parser (`parse_css`), Tailwind utility parser (`parse_tailwind_class` / `parse_tailwind_classes`), inline React style parser (`parse_inline_style`), color parser, and cascade resolver (`resolve_element_style`). |
| [`rusty-ir`](crates/rusty-ir/src/lib.rs) | Serde-serializable typed IR (`AppIR`, `ComponentIR`, `HookIR`, `ViewNodeIR`, `ElementNode`, `ExprIR`, `StmtIR`, `TypeDef`, `TypeIR`, `RouteIR`), structured `Diagnostic` / `PortabilityReport`, and Rust identifier helpers (`to_snake_case`, `to_pascal_case`, `sanitize_rust_ident`). |
| [`rusty-frontend`](crates/rusty-frontend/src/lib.rs) | Project scanner (`package.json`, `.css`, `.tsx`/`.ts`/`.jsx`/`.js`), `oxc_parser` 0.56 AST parsing, cross-file struct indexing, expression/statement/JSX/component lowering, `@rusty-native:` directive extraction, and browser API diagnostics. |
| [`rusty-codegen`](crates/rusty-codegen/src/lib.rs) | Emits an ejectable standalone Cargo project (`Cargo.toml`, `src/types.rs`, `src/styles.rs`, `src/components/mod.rs`, `src/components/<name>.rs`, `src/lib.rs`, `src/main.rs`, `PORTING_REPORT.md`) targeting `rusty-runtime`. |
| [`rusty-runtime`](crates/rusty-runtime/src/lib.rs) | Pure-Rust native runtime: hook slot store (`Cx`), history router, virtual UI tree (`VNode` / `ElementBuilder`), `FontEngine` (system font loading + 5×7 ASCII bitmap fallback), Taffy layout + hit-testing, `SkiaSoftwareRenderer`, `DesktopPlatform`, `HeadlessApp`, and async `fetch`/`spawn_async`. |
| [`rusty-cli`](crates/rusty-cli/src/main.rs) | `rusty` CLI binary implementing `check`, `port`, `build`, `run`, and `init` with ANSI diagnostics and JSON output. |

## Supported Features

| Area | Supported | Notes / Current Boundaries |
| --- | --- | --- |
| **Components** | Function components (`function App()`, exported/default exports, PascalCase arrow components, `React.FC<Props>`), typed props, optional props with defaults, callback props (`Callback<T>`), cross-file props interface lookup | Class components are not lowered; root component is inferred from entry render call, `App.tsx` default export, `App`, or first component. |
| **Hooks** | `useState`, `useEffect` (sync & async with deps), `useMemo`, `useCallback`, `useRef`, `useNavigate`, `useParams`, `useLocation` | `useEffect` cleanup return callbacks in generated async effects are noted as comments rather than returned as `EffectCleanup`. |
| **JSX & Events** | Intrinsic HTML elements, fragments, conditionals (`? :`, `&&`), `.map()` lists with `key`, nested components, `onClick`, `onChange`, `onInput`, `onSubmit`, `onKeyDown` | `el.key` and list `key_expr` are captured in IR; `FormEvent.preventDefault()` lowers to `StmtIR::PreventDefault`. |
| **TypeScript Types & Classes** | `interface` → `struct`, `type` aliases, string-union/enum definitions → `enum`, inline object types (`{ a: T }`) → hoisted structs, tuples (`[A, B]`), `export class` & `class Child extends Base` (with `super(...)`, inherited field access, method forwarding, and `instanceof`) → interior-mutable `Arc<Mutex<Inner>>` structs with methods/async methods, per-module Rust `mod` tree (`src/modules/...`) matching the TS module graph, primitives (`string`, `number` → `f64`, `boolean`), arrays (`Vec<T>`), `Option<T>`, maps (`HashMap<K, V>`), callbacks (`Callback<T>` / `Box<dyn FnMut>`), `any`/`JsonValue` → `serde_json::Value` | Serde derives (`Serialize`, `Deserialize`) and `#[serde(rename = ...)]` / `#[serde(default)]` are generated automatically for data structs and enums without callbacks. Only dynamic/un-nameable `extends` expressions emit a `RUSTY_CLASS_EXTENDS` warning. |
| **JS, Web & 3D/GPU Runtime** | Pure-Rust `RegExp` literals & methods, expression-position `++`/`--`/assignment, `delete`, `import.meta`, arbitrary spread arguments, `Float32Array`, `Uint8Array`, `ArrayBuffer`, `DataView`, `Blob`, `File`, `Date` (`JsDate`), `Set` (`JsSet`), `TextDecoder`/`TextEncoder`, `URLSearchParams`, `Path2D`, `AbortController`/`AbortSignal`, `Intl.DateTimeFormat`/`NumberFormat`, `Worker`, `Image`, `document.*`, `crypto.randomUUID`, `URL`, `localStorage`, `Math.*`, `JSON.*`, raw WebGL2 (`WebGL2RenderingContext`), raw WebGPU (`navigator.gpu`, `GPUDevice`, `GPUCanvasContext` backed by `wgpu`), and imperative Three.js (`Vector3`, `Matrix4`, `Quaternion`, `BufferGeometry`, `Float32BufferAttribute`, `DataTexture`, `NodeMaterial`, `Mesh`, `Group`, `Scene`, `PerspectiveCamera`, `WebGLRenderer`) | Browser-only hardware/DOM APIs (`document.*`, `window.addEventListener`, `AudioContext`, `navigator.mediaDevices`, `HTMLCanvasElement.getContext`, `ResizeObserver`, `requestAnimationFrame`) still emit `RUSTY_BROWSER_API` portability warnings while compiling cleanly via typed runtime bridges. |
| **Styling** | Tag defaults (`body`, `h1`–`h6`, `p`, `span`, `a`, `button`, `input`, `textarea`, `label`, block containers), compact data-driven `assets/stylesheet.json` loaded via `include_str!`, cross-file & inline `var(--custom-prop)`, `color-mix(...)`, `oklch`/`oklab`, `min()`/`max()`/`clamp()`/`calc()`, `border-radius: 50%`, `backdrop-filter`, `font-variant-numeric`, `touch-action`, Tailwind utilities (layout, flex/grid, spacing, sizing, colors, borders, radius, shadows, opacity, typography, overflow, cursor, `hover:`, `focus:`, `sm:`/`md:`/`lg:`), React inline `style={{ ... }}`, dynamic `className` and dynamic inline styles | Unrecognized classes/CSS rules emit warnings instead of hard errors. Stylesheets serialize without null/default field bloat so large projects compile quickly. |
| **Routing** | `BrowserRouter`, `HashRouter`, `MemoryRouter`, `Routes`, `Route` (exact paths, `:param` segments, `*` / trailing `/*` wildcards), `Link` / `NavLink`, programmatic `navigate.push` / `replace` / `back` | History lives in `RouterState` inside `HookStore`, tracking `pathname`, `search`, and `hash`. |
| **Async & HTTP** | `fetch(url)` and `fetch(url, { method, body })`, `async`/`await`, `try`/`catch`, `response.json()` / `response.text()`, `spawn_async` on a lazily initialized multi-threaded Tokio runtime | Uses `reqwest` with `rustls-tls`. Async `useEffect` and async handlers are wrapped in `spawn_async(async move { ... })`. |
| **3D / Three.js / R3F** | `<Canvas>` (`camera`, `background`, `<color attach="background">`), `<OrbitControls>`, `<ambientLight>`, `<directionalLight>`, `<pointLight>`, `<group>`, `<mesh>`, `boxGeometry`, `sphereGeometry`, `planeGeometry`, `torusGeometry`, `cylinderGeometry`, `meshStandardMaterial`, `meshBasicMaterial`, `shaderMaterial`, `useFrame` | Lowered to `rusty_runtime::gpu::Scene3D` and rendered on native `wgpu` with depth testing, Blinn-Phong + Fresnel shading, reactive React state colors/transforms, and mouse orbit/zoom controls. |
| **WGSL & WebGPU** | `.wgsl` / `.wgsl?raw` file imports, `<WgslCanvas>`, `<WebGPUCanvas>`, `<canvas data-wgsl={...}>`, reactive `uniforms={{ ... }}`, `navigator.gpu` detection, WGSL `@compute` pipelines (`GpuEngine::run_wgsl_compute`) | Shaders compile directly via `wgpu`/`naga` across Metal, Vulkan, DX12, and GLES with automatic CPU fallback in GPU-less CI containers. |

## Hardware GPU Backends

`rusty-runtime` uses [`wgpu`](https://wgpu.rs/) with `Backends::all()` and `PowerPreference::HighPerformance` (preferring discrete GPUs before integrated GPUs and software fallback):

| Platform / Vendor | Native GPU Backend | Acceleration |
| --- | --- | --- |
| **macOS / Apple Silicon** | Metal | Hardware graphics + WGSL compute |
| **Linux (NVIDIA, AMD, Intel Arc/Iris/UHD)** | Vulkan (OpenGL/GLES fallback) | Hardware graphics + WGSL compute |
| **Windows (NVIDIA, AMD, Intel)** | DirectX 12 & Vulkan | Hardware graphics + WGSL compute |
| **Headless / GPU-less CI** | Built-in `software-3d` fallback | Deterministic CPU 3D & shader fallback |

Override the backend at runtime via `RUSTY_GPU_BACKEND=vulkan|metal|dx12|gl|all` (or `software` for the CPU fallback). See [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md) for the native `wgpu` presenter pipeline, multi-viewport batching, vsync-paced animation, and frame-drop troubleshooting.

> **Note on CUDA:** CUDA is NVIDIA's proprietary compute-only API rather than a cross-vendor graphics API. On NVIDIA GPUs (Linux & Windows), Rusty accelerates both 3D rendering and general-purpose WGSL `@compute` shaders natively via **Vulkan** and **DirectX 12**. Projects requiring direct CUDA FFI/kernels can integrate them via `// @rusty-native` escape hatches.

## Diagnostics & Escape Hatches

Every parse, style, browser-API, and native-override signal is emitted as a structured `Diagnostic` (`code`, `severity`, `message`, optional `SourceSpan`, `snippet`, and `suggestion`):

| Code | Severity | Meaning |
| --- | --- | --- |
| `RUSTY_PARSE` | `error` | Syntax error reported by `oxc_parser`. |
| `RUSTY_CSS` | `warning` | Unsupported CSS property or value encountered in a `.css` file. |
| `RUSTY_STYLE` | `warning` | Unknown class token (neither in stylesheet nor Tailwind) or unsupported inline style entry. |
| `RUSTY_BROWSER_API` | `warning` | Browser-only global/call detected (`document`, `sessionStorage`, `navigator.mediaDevices`, `window.addEventListener`, `window.AudioContext`, `URL.createObjectURL`, `HTMLCanvasElement.getContext`, `ResizeObserver`, `requestAnimationFrame`, etc.). Lowers either to `ExprIR::Unsupported` or a typed runtime bridge stub with a suggestion to replace via `// @rusty-native`. (`localStorage` is natively backed by `rusty_runtime::storage`.) |
| `RUSTY_CLASS_EXTENDS` | `warning` | Emitted only when a class `extends` a dynamic, non-nameable expression (named `class Child extends Base` lowers to composition with `super(...)`, field inheritance, and method forwarding). |
| `RUSTY_GPU_SCENE` | `info` | `<Canvas>` (Three.js/R3F) or `<WgslCanvas>` lowered to Rusty's native `wgpu` pipeline. |
| `RUSTY_WGPU_PORTED` | `info` | WebGPU `navigator.gpu` reference recognized as natively supported via `wgpu`. |
| `RUSTY_ESCAPE_HATCH` | `info` | `// @rusty-native: ...` directive comment found in source (attached to its enclosing component or reported at module scope). |

### Escape Hatches

1. **Directive comments (`// @rusty-native: ...`)**: Mark sections that need manual native replacement. The frontend attaches them to `ComponentIR.native_directives`, emits a `RUSTY_ESCAPE_HATCH` diagnostic, counts them in the portability report, and codegen preserves them as inline comments in the generated component file.
2. **Inline Rust expressions (`rustyNative("...")`)**: Calling `rustyNative` with a string literal in TypeScript lowers directly to `ExprIR::NativeRust(...)` so custom Rust code can be embedded in an expression position.
3. **Runtime fallback helpers**: `rusty_runtime::vdom::escape_hatch` wraps fallback subtrees with a `data-escape-hatch` attribute, and `rusty_runtime::style_helpers::unsupported_browser_api` provides a non-panicking `None` placeholder for browser-only APIs.

### `PORTING_REPORT.md`

`generate_project` writes a `PORTING_REPORT.md` file alongside the generated crate summarizing:

- App metadata (`name`, `entry_file`, `root_component`) and **portability score** (`100.0 - 10.0 * errors - 2.0 * warnings`, clamped to `0.0..=100.0`).
- Counts of source files, components, routes, hooks, types, constants, CSS class/tag rules, escape hatches, and diagnostics by severity.
- Per-component breakdown (source file, props, hooks, handlers, escape hatches), discovered routes, CSS warnings, escape hatches/directives, and formatted diagnostics.

## Testing & Headless Verification

`rusty_runtime::headless::HeadlessApp` runs the full runtime without a display server, window, or GPU — suitable for unit tests and CI:

- Executes the component tree and flushes effects, re-rendering until cascading state updates settle (up to 16 passes).
- Runs full Taffy layout with real font (or built-in 5×7 bitmap fallback) text measurement.
- Renders into an in-memory premultiplied RGBA pixel buffer via `SkiaSoftwareRenderer`.
- Exposes interaction and inspection helpers: `render()`, `text_content()`, `layout_node_count()`, `pixels()`, `current_path()`, `navigate(path)`, `click_text(needle)`, `set_input_value(placeholder_hint, value)`, and `submit_form()`.

Run the workspace test suite with:

```bash
cargo test
```

Multi-viewport GPU regression and frame-pacing benchmark tests are in
`crates/rusty-runtime/tests/gpu_multi_viewport.rs`; see
[`docs/PERFORMANCE.md`](docs/PERFORMANCE.md) for benchmark commands and GPU
performance guidance.

## Example Projects

1. **[`examples/todo-dashboard`](examples/todo-dashboard/src/App.tsx)** — React + TypeScript + Tailwind + React Router app exercising custom CSS (`App.css` with `:hover`), Tailwind utilities, inline styles, `useState`/`useEffect`/`useMemo`/`useRef`, async `fetch`, forms, dynamic route parameters (`/todo/:id`), `window.localStorage` diagnostics, and `// @rusty-native` escape hatches.
2. **[`examples/gpu-studio`](examples/gpu-studio/src/App.tsx)** — GPU-accelerated React + TypeScript + Three.js / `@react-three/fiber` + custom `.wgsl` shader studio featuring an interactive 3D PBR scene (`<Canvas>`, `<OrbitControls>`, torus/box/sphere/plane meshes, lights, reactive React state controls) and a live WGSL aurora shader lab (`src/shaders/aurora.wgsl`) with reactive uniform presets.
