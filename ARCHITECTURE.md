# Rusty Architecture

Rusty compiles React + TypeScript web applications ahead of time into standalone Rust crates backed by a pure-Rust UI runtime. The compiler pipeline is strictly layered so that frontend analysis, typed IR, code generation, and runtime backends can evolve independently.

```text
rusty-frontend ──► rusty-ir ──► rusty-codegen ──► generated crate ──► rusty-runtime
       │               ▲                                                     │
       └───────────────┴────────────────── rusty-style ◄─────────────────────┘
```

All workspace crates use Rust edition `2024` (see [Cargo.toml](Cargo.toml)).

---

## 1. Frontend Parsing & AST Lowering (`rusty-frontend` → `rusty-ir`)

Entrypoints live in [crates/rusty-frontend/src/lib.rs](crates/rusty-frontend/src/lib.rs) (`parse_project`, `parse_source_file`).

### Project Scanning (`scanner.rs`)
- Reads project metadata (`name` and humanized window `title`) from `package.json`, falling back to the directory name.
- Walks `src/` (or the project root if `src/` is absent) using `walkdir`, ignoring `node_modules`, `dist`, `build`, `.git`, and `target`.
- Collects and deterministically sorts `.css` files and `.tsx`/`.ts`/`.jsx`/`.js` source modules.
- Parses every CSS file with `rusty_style::parse_css`, merges all rules into a single `CssStylesheet`, and turns CSS warnings into `RUSTY_CSS` diagnostics.
- Detects the entry file from standard candidates (`src/main.tsx`, `src/index.tsx`, `src/App.tsx`, etc.).

### AST Parsing & Directive Extraction (`parser.rs`)
- Parses each source file with `oxc_parser` 0.56 using `SourceType::from_path(...)` (defaulting to TypeScript + JSX + ESM).
- Converts byte offsets to 1-based `(line, column)` `SourceSpan` values using precomputed line-start indices.
- Maps Oxc parser errors to `Diagnostic::error("RUSTY_PARSE", ...)`.
- Extracts `// @rusty-native: ...` directive comments with line/column locations and snippets.

### Two-Pass Indexing & Lowering (`lower_types.rs`, `lower_expr.rs`, `lower_jsx.rs`, `lower_component.rs`)
1. **Cross-file struct indexing:** Before lowering components, `parse_project` parses all source files once to collect `interface` and object `type` alias field definitions into `global_structs`. This lets component props resolve cleanly even when the props interface is imported from another file (e.g., `src/types.ts`).
2. **Module lowering:** For each module:
   - Pass 1 collects local `TypeDef` entries (`Struct`, `Enum`, `Alias`) and detects the rendered root component from entry calls such as `createRoot(...).render(<App />)`.
   - Pass 2 lowers module-level constants and React function components (`function Foo`, exported/default function declarations, PascalCase arrow components, and `React.FC<Props>` declarations).
   - Hooks are lowered into `HookIR`: `UseState`, `UseEffect` (automatically tagged `is_async` when the body contains `await` or `fetch`), `UseMemo`, `UseCallback`, `UseRef`, `UseNavigate`, `UseParams`, and `UseLocation`.
   - Expressions and statements lower into `ExprIR` / `StmtIR`, including `fetch(...)` → `ExprIR::Fetch`, `rustyNative("...")` → `ExprIR::NativeRust`, `e.preventDefault()` → `StmtIR::PreventDefault`, and browser-only member chains (`window.localStorage`, `window.sessionStorage`, `localStorage`, `sessionStorage`, `document`, `navigator`) → `ExprIR::Unsupported` + `RUSTY_BROWSER_API` warning.
   - JSX lowers into `ViewNodeIR`: intrinsic `Element` nodes (with styles resolved at compile time whenever `className` is static), `Text`, `ExprText`, `ComponentCall`, `Conditional`, `List` (`.map()` with optional index and key), `Fragment`, `Router` (`BrowserRouter`/`HashRouter`/`MemoryRouter`), `Routes` / `RouteNode`, `Link` / `NavLink`, `EscapeHatch`, and `Empty`.
   - `@rusty-native:` directives inside a component span attach to `ComponentIR.native_directives`; directives outside components emit module-level `RUSTY_ESCAPE_HATCH` info diagnostics.
3. **Root selection:** Picks the entry file's rendered root, falling back to any other file's rendered root, the default export of `App.tsx`, a component named `App`, or the first discovered component.

### Intermediate Representation (`rusty-ir`)
- `AppIR` ([crates/rusty-ir/src/lib.rs](crates/rusty-ir/src/lib.rs)) is a single serde-serializable value holding project metadata, `types`, `constants`, `components`, `routes`, merged `stylesheet`, and `diagnostics`.
- `types_ir.rs` provides `TypeIR`, `FieldDef`, `TypeDef`, plus `to_snake_case`, `to_pascal_case`, and `sanitize_rust_ident` (escaping Rust keywords with a trailing `_`).
- `diagnostics.rs` defines `Severity`, `SourceSpan`, `Diagnostic`, and `PortabilityReport` (`score = clamp(100.0 - 10.0 * errors - 2.0 * warnings, 0.0, 100.0)`).

---

## 2. Unified Style Engine (`rusty-style`)

`rusty-style` normalizes CSS rules, Tailwind utilities, HTML defaults, and React inline style objects into a single platform-independent struct: `NativeStyle` ([crates/rusty-style/src/types.rs](crates/rusty-style/src/types.rs)).

### `NativeStyle` Fields
- **Layout:** `display`, `flex_direction`, `flex_wrap`, `justify_content`, `align_items`, `align_self`, `flex_grow`, `flex_shrink`, `flex_basis`, `gap`, `row_gap`, `column_gap`, `grid_columns`, `position`, `inset`.
- **Box model:** `width`, `height`, `min_width`, `max_width`, `min_height`, `max_height`, `padding`, `margin`, `overflow_x`, `overflow_y`.
- **Visual:** `background_color`, `color`, `border_width`, `border_color`, `border_radius`, `opacity`, `box_shadow`, `cursor`.
- **Typography:** `font_size`, `font_weight`, `line_height`, `text_align`, `letter_spacing`, `text_decoration_line_through`, `text_decoration_underline`.
- **Interactive state:** `hover: Option<Box<NativeStyle>>`.

Every field is optional so `NativeStyle::merge(&other)` overlays only `Some(...)` properties from `other` onto `self`, merging `Edges` per side and recursively merging nested `hover` styles.

### Resolution Cascade (`resolve_element_style`)
For each element in [crates/rusty-style/src/lib.rs](crates/rusty-style/src/lib.rs), styles merge in lowest-to-highest precedence order:

1. **Tag defaults** — `default_tag_style(tag)` ([defaults.rs](crates/rusty-style/src/defaults.rs)) gives sensible native defaults for HTML tags (`body`, block containers, `h1`–`h6`, `p`, `span`, `a`, `button`, `input`, `textarea`, `label`).
2. **Stylesheet tag rules** — `stylesheet.tags[tag]` (case-insensitive).
3. **Class tokens (left to right)** — For each whitespace-delimited token:
   - Uses `stylesheet.classes[token]` (custom CSS, including `#id` rules) if present;
   - Otherwise tries `parse_tailwind_class(token)` ([tailwind.rs](crates/rusty-style/src/tailwind.rs));
   - Only emits an unknown-class warning if neither matches.
4. **Inline style entries** — `parse_inline_style(entries)` ([inline.rs](crates/rusty-style/src/inline.rs)) converts camelCase React keys to kebab-case, appends `px` to numeric values on non-unitless properties, and delegates to `apply_css_property`.
5. **`:hover` overlay (at render time)** — Both CSS (`selector:hover`) and Tailwind (`hover:<utility>`) populate `NativeStyle.hover`. During painting, `SkiaSoftwareRenderer::paint_node` checks whether the node (or any descendant) is hovered and merges `node.style.hover` over `node.style` for non-disabled elements.

### Static vs. Dynamic Resolution
- Elements with static `className` and static inline styles resolve completely during frontend lowering and emit compact `NativeStyle` struct literals.
- Elements with dynamic `className` (e.g., ternaries) fall back to emitting `cx.style_classes(tag, expr)` at runtime, which calls the same `resolve_element_style` against `AppConfig.stylesheet`.
- Simple numeric dynamic inline style properties (`opacity`, `borderRadius`, `fontSize`, `width`, `height`, `gap`, etc.) map directly via `emit_style::dynamic_style_field` to a runtime `.merge_style(NativeStyle { ... })` call; unsupported dynamic entries are emitted as comments.

---

## 3. Code Generation & Rust Ownership Strategy (`rusty-codegen`)

Entrypoint: `generate_project(app: &AppIR, opts: &CodegenOptions)` in [crates/rusty-codegen/src/lib.rs](crates/rusty-codegen/src/lib.rs).

### Standalone Ejectable Crate Layout
Generated projects are ordinary Cargo packages with no hidden compiler plugin or runtime magic:

```text
<out_dir>/
├── Cargo.toml                  # depends on rusty-runtime (path or version), serde, serde_json, anyhow
├── PORTING_REPORT.md           # portability score, counts, routes, escape hatches, diagnostics
└── src/
    ├── lib.rs                  # build_app_config() and root_view(cx: &mut Cx) -> VNode
    ├── main.rs                 # calls rusty_runtime::launch_app(...)
    ├── types.rs                # lowered structs/enums/aliases, synthesized *Props structs, constant fns
    ├── styles.rs               # app_stylesheet() deserializing serialized CssStylesheet JSON
    └── components/
        ├── mod.rs              # pub mod / pub use re-exports
        └── <component_name>.rs # one fn <name>(cx: &mut Cx[, props: Props]) -> VNode per component
```

Module-level constants are emitted as functions (`pub fn foo() -> T`) rather than `const` items because `String`, `Vec`, and `HashMap` are not `const`-constructible.

### Ownership & Closure Lowering (`emit_expr.rs`, `emit_component.rs`, `emit_view.rs`)
JavaScript closures freely capture and reuse outer references across renders, event handlers, routes, and async tasks. Rusty bridges this to Rust's move/borrow rules using static free-variable analysis:

- **Scope tracking:** `Scope` records each binding's Rust identifier, `VarKind` (`State`, `Setter`, `Ref`, `Memo`, `CallbackVar`, `Handler`, `Navigate`, `Params`, `Location`, `Prop`, `Local`, `LambdaParam`), inferred `TypeIR`, and whether it is a `FetchResponse`.
- **Copy detection:** `Scope::is_copy_binding` treats `Number` (`f64`), `Bool`, `Void`, and `Null` (excluding fetch responses) as `Copy`. All other bindings (`String`, `Vec`, structs, `StateSetter`, `RefHandle`, `Callback`, `NavigateFn`) are assumed non-`Copy` and cheaply cloneable (`Arc`-backed handles for runtime hooks).
- **Clone-before-move preambles:** `collect_free_vars_{expr,stmts,view}` computes a deterministic, sorted list of referenced outer bindings, and `clone_preamble` emits `let x = x.clone();` immediately before each `move` closure (event handlers, `useMemo`, `useCallback`, `useEffect`, and `route(...)` closures). This prevents one closure from moving a variable needed by a sibling closure or the surrounding view.
- **Owned expressions:** `emit_expr_owned` clones bare non-`Copy` identifiers when passing values into state initializers, props, or hook dependencies.

### Async `useEffect` & Handlers → Tokio
- Effects containing `await` or `fetch` (`is_async = true`) emit an outer clone preamble before `move ||`, and a **second** clone preamble inside `move ||` right before `spawn_async(async move { ... })`. That keeps the effect closure `Fn`-compatible (not downgraded to `FnOnce`) without moving captured handles into the spawned future.
- Async handlers follow the same double-clone pattern inside `Callback::new(...)` so the callback remains callable multiple times (`Fn + Send + Sync + 'static`).
- `spawn_async` runs on a lazily initialized multi-threaded Tokio runtime inside `rusty-runtime::http`, and `StateSetter::set` / `update` are `Send + Sync + 'static` so background tasks can mutate UI state directly and trigger a UI wakeup.

### Props & Callbacks
- Component props become a typed Rust struct (`*Props`, either reused from `app.types` or synthesized in `src/types.rs`).
- Function-typed props lower to `Callback<Arg>` (`Arc<dyn Fn(Arg) + Send + Sync + 'static>`). Any struct transitively containing a `Callback` omits `Serialize`/`Deserialize` and `PartialEq`/`Default` derives, deriving only `Clone`.
- Root components that require callback props fall back to `escape_hatch(...)` instead of calling `Props::default()`.
- Named event handlers bound to zero-arg DOM events (`onClick`, `onSubmit`) are detected with `collect_zero_arg_event_handlers` so their event parameter lowers to `_: ()`.

---

## 4. Pure-Rust Native Runtime (`rusty-runtime`)

### Hook Slot Tree (`hooks.rs`, `router.rs`)
- `HookStore` holds `Arc<Mutex<HashMap<String, Vec<HookSlot>>>>`, keyed by hierarchical component scope path (e.g., `root/App/TodoItem`, `root/App/TodoItem:1` for repeated siblings).
- Each component executes inside `cx.component("Name", |cx| { ... })`, which pushes a `ScopeFrame`, resets `hook_index = 0`, tracks visited paths for unmount detection, and pops on return.
- Slots store typed values behind `Box<dyn Any + Send + Sync>`:
  - `use_state`: `Arc<Mutex<T>>` shared with a cloneable `StateSetter<T>` that sets `dirty: AtomicBool` and invokes the platform `WakeupFn`.
  - `use_ref`: `Arc<Mutex<T>>` via `RefHandle<T>`; mutations never mark the tree dirty.
  - `use_memo`: caches `(deps, value)` and recomputes only when `prev_deps != &deps`.
  - `use_effect`: queues effects during render when deps change; `flush_effects` runs cleanups for unmounted scopes first, then runs previous cleanup and invokes new pending effects.
  - `use_callback`: wraps the closure in `Callback<Arg>`.
  - `use_navigate`, `use_params`, `use_location`: read from `RouterState` (stored inside `HookStore`) and the active route's `Params` (scoped via `cx.with_params`).
- `routes(cx, entries)` evaluates `match_route` in declaration order (exact static segments, `:param` extraction, `*` / trailing `/*` wildcards) and invokes only the first matching route closure.

### Layout & Text Measurement (`layout.rs`, `font.rs`)
- `compute_layout(root, viewport_w, viewport_h, font_engine)` lowers `VNode` into a `taffy` 0.7 tree, converting `NativeStyle` to `taffy::Style`:
  - `Display::Flex`, `Display::Grid` (with `grid_columns`), `Display::Block`, `Display::None`, and `Display::Inline` (mapped to `Flex`), inferring `Grid`/`Flex` automatically when grid/flex properties are set without an explicit `display`.
  - Propagates inheritable typography and cursor properties (`color`, `font_size`, `font_weight`, `line_height`, `text_align`, `letter_spacing`, `underline`, `line_through`, `cursor`) via `InheritedStyle`.
- Runs `taffy.compute_layout_with_measure(...)` with two custom measure kinds:
  - `MeasureKind::Text`: wraps words via `FontEngine::measure_wrapped` against Taffy's known/available width constraints.
  - `MeasureKind::Input`: sizes single-line `<input>` (1 line) and `<textarea>` (3 lines), enforcing a minimum default width of `160.0` logical px.
- `FontEngine` loads regular and bold system sans-serif fonts once via `fontdb` + `fontdue` (`OnceLock`). When no system font is available (e.g., minimal Linux containers), it transparently falls back to a built-in 5×7 ASCII bitmap font so layout measurement and rendering stay deterministic in CI.
- Flattens the laid-out result into `LayoutTree` with absolute coordinates, event closures, focus keys, and clip-aware `hit_test(x, y, scroll_y)`, `find_interactive_ancestor`, `find_enclosing_form`, and `should_submit_form`.

### GPU Engine (`gpu/mod.rs`, `gpu/mesh.rs`, `gpu/renderer.rs`, `gpu/types.rs`)
- Powered by `wgpu` 24 (`naga` WGSL compiler), `glam` 0.29, `bytemuck`, and `pollster`.
- Initializes `wgpu::Instance` with `Backends::all()` (overridable via `RUSTY_GPU_BACKEND=vulkan|metal|dx12|gl|all`), prioritizing `PowerPreference::HighPerformance` (discrete NVIDIA/AMD/Intel Arc & Apple Silicon GPUs) → `LowPower` (integrated Intel/AMD GPUs) → fallback adapter → deterministic CPU `software-3d` fallback for headless CI.
- **3D Scene Pipeline (`Scene3D`)**: Built-in `SCENE3D_WGSL` shader with `Depth32Float` depth buffer, procedural outward-facing meshes (`Box`, `Sphere`, `Plane`, `Torus`, `Cylinder`), `Group` transform hierarchies, ambient + directional + point lighting, Blinn-Phong + Fresnel rim shading, `spin * elapsed_time` animation, and interactive mouse `OrbitControls`.
- **Custom WGSL Graphics & Compute**: Compiles arbitrary user WGSL (`@vertex`/`@fragment`) with a 64-byte aligned `@group(0) @binding(0)` uniform buffer (`time`, `width`, `height`, `mouse_x`, `mouse_y`, `u0..u6`) inside `wgpu` validation error scopes (preventing invalid shaders from panicking), and exposes `GpuEngine::run_wgsl_compute` for `@compute` storage-buffer dispatches natively across Metal, Vulkan, and DX12.
- Renders offscreen `Rgba8Unorm` GPU textures and composites them into `SkiaSoftwareRenderer` respecting `taffy` layout bounds, border-radius masks, clip rects, and opacity alongside native React UI controls.

### Rendering Backend (`renderer.rs`)
```rust
pub trait Renderer {
    fn resize(&mut self, width: u32, height: u32);
    fn set_scale_factor(&mut self, _scale: f32) {}
    fn render_frame(&mut self, tree: &LayoutTree, state: &InteractionState);
    fn pixels(&self) -> &[u8];
}
```
- The default backend is `SkiaSoftwareRenderer`, built purely in Rust on `tiny-skia` 0.11 and `fontdue` 0.9.
- Paints layered box shadows, anti-aliased rounded fills, inset border-box strokes, focus rings, input/textarea text and placeholders, wrapped text lines (system glyph rasterization or bitmap fallback), text decorations, hierarchical opacity, `:hover` style overrides, and rounded clipping masks for `overflow: hidden | scroll`.
- Exposes raw premultiplied RGBA bytes (`pixels()` / `pixels_rgba()`) for headless verification and GPU texture upload (`render_ui_layer()` with anti-aliased cutouts), plus packed `0x00RRGGBB` conversion (`pixels_xrgb_u32()`) for `softbuffer` fallback.

### Platform Backend (`platform.rs`) & Headless Harness (`headless.rs`)
```rust
pub trait Platform {
    fn run(self) -> Result<()>;
}
```
- `DesktopPlatform` implements `Platform` using `winit` 0.30 with native hardware-accelerated `wgpu::Surface` presentation (`GpuWindowPresenter`, rendering 3D scenes & WGSL viewports directly in VRAM and compositing the cached 2D UI layer in a single swapchain pass without CPU readback), automatically falling back to `softbuffer` 0.4 when no GPU surface is available. Multiple GPU viewports share one batched command submission per frame, and `use_frame` animation is paced off the frame clock/vsync cadence; see [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md).
- Connects `HookStore::set_wakeup` to an `EventLoopProxy<UserEvent>` sending `UserEvent::Redraw`, so Tokio background tasks safely wake the UI event loop from any thread.
- Handles resize, HiDPI scale factor changes, pointer hover/cursor updates, clicks, form submission, keyboard input for `<input>`/`<textarea>` (controlled and uncontrolled), and vertical scroll clamping.
- `HeadlessApp` bypasses `Platform` completely and drives `HookStore` + `compute_layout` + `SkiaSoftwareRenderer` directly for display-free automated testing.

---

## 5. Cross-Platform & Mobile Roadmap

Because `rusty-style`, `rusty-ir`, `rusty-frontend`, and `rusty-codegen` contain zero windowing, GPU, or OS-specific code, scaling to GPU acceleration and mobile targets only requires adding new implementations of the two runtime traits:

| Layer | Current Backend | Future Backend Option | Crates Changed |
| --- | --- | --- | --- |
| **`Renderer`** | `SkiaSoftwareRenderer` + `wgpu` 24 GPU viewport engine (`Metal`, `Vulkan`, `DX12`, `GL`) | Full-surface `wgpu` / Vello 2D+3D unified GPU renderer | `rusty-runtime` only |
| **`Platform`** | `DesktopPlatform` (`winit` + native `wgpu::Surface`, `softbuffer` fallback) | iOS (`UIKit` / `CAMetalLayer` via `winit` mobile or native host view) and Android (`NativeActivity` / `GameActivity` / `SurfaceView`), plus touch/IME/lifecycle events | `rusty-runtime` only |
| **Native services** | `tokio` + `reqwest`, `unsupported_browser_api` | Trait-backed storage, notifications, and permissions mapped behind `@rusty-native` escape hatches | `rusty-runtime` (and optional codegen bindings) |
| **CLI (`rusty-cli`)** | `check`, `port`, `build`, `run`, `init` | Watch mode / incremental hot-reload dev server | `rusty-cli` only |

No changes to `AppIR`, `rusty-frontend`, `rusty-style`, or generated component code are required to swap the rendering pipeline from CPU `tiny-skia` to GPU `wgpu`/Vello or to target iOS and Android alongside desktop.
