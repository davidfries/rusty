# tsrs Type-Provider Integration Spike (Wave 7)

Status: **working prototype** on branch `wave7/tsrs-spike`.

This spike adds `crates/rusty-tsrs` (library crate `rusty_tsrs` plus CLI binary `rusty-tsrs`) backed by
crates.io `tsrs_*` **7.1.1** crates — the Rust port of the TypeScript 7 type checker (`oxc-project/tsrs`,
Apache-2.0). It loads a real `tsconfig.json` project **in-process** (no Node process, no sockets, no
`tsgo` binary required), resolves `z.infer<typeof schema>` and cross-module named types to real
structural shapes, and maps them into Rusty's `rusty_ir::{TypeIR, TypeDef}`.

`rusty-frontend` is intentionally **not** rewired in this spike: default frontend lowering and codegen
are untouched, and `cargo test --workspace` / `cargo clippy --workspace --all-targets` run `rusty-tsrs`
against a small, self-contained offline fixture (no Studio checkout and no `npm install` required).

---

## 1. Proven results on Studio (real `zod` 3.24.2)

Studio's checkout at `/Users/dj/Programming/studio` did **not** have `node_modules` installed. For the
Studio runs below we temporarily symlinked `frontend/node_modules` to a `/tmp` directory containing
`npm install zod@3.24.2 react@19.1.1 react-dom@19.1.1 vite@6.4.1 @types/react@19.1.10
@types/react-dom@19.1.9 @types/node@22.18.0`, ran the optimized (`tsrs-opt`) `rusty-tsrs` binary, and
removed the symlink immediately afterwards. Studio's working tree remained clean.

Measured on the same machine (macOS arm64, 12 cores, `rustc 1.100.0`):

| Query | Measured result | Time |
| --- | --- | --- |
| Open Studio `frontend/tsconfig.json` (`tsrs-opt` profile, opt-level 3 deps) | `openMs` **~59–93 ms**, loads ~1,923 program source files (61 bundled `lib.*.d.ts` from tsrs's built-in VFS + `zod` + React types + Studio `src`) | process total ~0.07 s, ~315 MB peak RSS |
| Open same tsconfig in default `dev` profile (`opt-level = 0`) | `openMs` **~781 ms** | process total **1.95 s**, ~333 MB peak RSS |
| `types.ts` export `Point` (`export type Point = z.infer<typeof pointSchema>`) | `typeAlias`, declared type `{ x: number; y: number; }` with fields `x: number` (`optional: false`), `y: number` (`optional: false`) | milliseconds |
| `types.ts` export `Camera` (`z.infer<typeof cameraSchema>`) | `{ center: { x: number; y: number; }; scale: number; }` — `center` object `{x: number, y: number}`, `scale` `number` | milliseconds |
| `features/nowview/drawn.ts` line 70 `p.x` in `(p: Point) => ({ x: p.x + by.x, y: p.y + by.y })` (exact span) | `text: "number"`, `kind: "number"`, `flags: 64` (`TypeFlags::Number`), `exactSpanMatch: true`, `tsrsNodeKind: "PropertyAccessExpression"` | `queryMs` **~4.9 ms** |
| `features/check/paint.ts` line 57 `fill` in `paint.panel.fill` (exact span on token) | `text: "string"`, `kind: "string"`, `exactSpanMatch: true` | `queryMs` **~1.05 ms** |
| `symbol` on imported `Point` in `drawn.ts` | `isImportAlias: true` (`SymbolFlags::Alias`), `aliasedName: "Point"`, `kind: "typeAlias"`, `declarationFiles: ["/Users/dj/Programming/studio/frontend/src/lib/types.ts"]`, `declaredType.text: "{ x: number; y: number; }"` with `x`/`y` `number` | milliseconds |

Compare this with today's hand-rolled lowering in `lower_types.rs`, where `z.infer<...>` hits a hard-coded
fallback returning `TypeIR::JsonValue` (`serde_json::Value` in generated Rust). When `Point` is
`serde_json::Value`, every `p.x` and `p.y` in Rust fails with E0609, and arithmetic on them cascades into
E0308 / E0277.

### Worked `rusty-tsrs` CLI output (excerpt from Studio runs)

`Point` export (`exports --name Point --name Camera`):

```json
{
  "name": "Point",
  "flags": 524288,
  "kind": "typeAlias",
  "isImportAlias": false,
  "declaredType": {
    "text": "{ x: number; y: number; }",
    "kind": "object",
    "flags": 1048576,
    "properties": [
      { "name": "x", "optional": false, "ty": { "text": "number", "kind": "number", "flags": 64, "expanded": true } },
      { "name": "y", "optional": false, "ty": { "text": "number", "kind": "number", "flags": 64, "expanded": true } }
    ],
    "expanded": true
  }
}
```

`drawn.ts` `p.x` exact span (`type --find "p.x + by.x" --sub "p.x" --exact-span --limit 1`):

```json
{
  "byteOffset": 2806,
  "line": 70,
  "column": 33,
  "snippet": "t = (p: Point) => ({ x: p.x + by.x, y: p.y + by.y }),\\n    store = useSto",
  "result": {
    "ty": { "text": "number", "kind": "number", "flags": 64, "properties": [], "expanded": true },
    "exactSpanMatch": true,
    "tsrsNodeKind": "PropertyAccessExpression",
    "utf16Position": 2806
  }
}
```

---

## 2. tsrs integration options investigated

We read tsrs's docs (`docs/NODE_API.md`, `npm/sdk/METHODS.md`) and sources (`tsrs_api` `src/lib.rs`,
`session.rs`, `snapshots.rs`, `program.rs`, `methods.rs`, `paramfields.rs`, `batch.rs`, `checker.rs`,
`checker/handlers_types.rs`, `checker/handlers_symbols.rs`, `checker/setup.rs`, `tsrs_vfs`,
`tsrs_compiler`, `tsrs_ast`, `tsrs_api_codec`) and tested both the published **7.1.1** crates and Studio.

### Option A — Direct Rust dependency on `tsrs_api` in-process (`Session` + `Handler`) — **CHOSEN & IMPLEMENTED**

```rust
let fs: Arc<dyn tsrs_vfs::FS> = Arc::new(bundled::wrap_fs(osvfs::fs()));
let opts = SessionOptions::new(cwd_string, bundled::default_lib_path(), fs, /*binary_responses=*/ false);
let session: Arc<Session> = Session::new(opts);
// session implements tsrs_api::Handler:
let resp = session.handle_request("createSnapshot", br#"{"openProjects":["/abs/tsconfig.json"]}"#)?;
```

Why this is the cleanest option:

1. **In-process Rust calls, zero IPC / Node / MessagePack.** `Session::handle_request(&self, method,
   params: &[u8]) -> ApiResult<Response>` is a direct Rust method call. With `binary_responses = false`
   every query method returns `Response::Json(String)`. Panics inside a request are caught by tsrs and
   returned as `ApiError` (`Display` formats Go-compatible messages), which `rusty-tsrs` surfaces as
   `anyhow::Result`.
2. **Bundled TypeScript standard libraries included.** `tsrs_vfs::bundled::wrap_fs(osvfs::fs())` layers
   tsrs's embedded `bundled:///libs/lib.*.d.ts` files over the OS filesystem, and
   `bundled::default_lib_path()` points at that virtual directory. TypeScript standard library types
   (`Array`, `Record`, `Partial`, `Promise`, `Math.hypot`, etc.) resolve **without** an installed
   `typescript` npm package (unless `TSRS_LIB_PATH` env var overrides it).
3. **Project/tsconfig/module resolution handled by tsrs.** `tsrs_api::Session` wraps `tsrs_project`'s
   snapshot host, config parsing, `extends` chains, `paths` aliases, module resolution and project
   handle lifecycles — logic we would otherwise re-implement by hand with `tsrs_project`/`tsrs_tsoptions`.
4. **Escape hatch to native Rust AST and `Program` when needed.** `Session::snapshot_data(snapshot_id)`
   is `pub`; `SnapshotData::get_program(tsrs_project::Handle(project_handle))` is `pub` and returns
   `&'static tsrs_compiler::Program`; `Session::node_handle_from(node)` is `pub`. `rusty-tsrs` uses this
   to walk tsrs's own AST for exact `(start, end)` UTF-8 byte span matching and then pass request node
   handles to `getTypeAtLocation` / `getTypeFromTypeNode`.
5. **Session lifecycle:** keep one `Session` and one snapshot open for the whole `parse_project` call;
   call `session.close()` (and best-effort `"release"` of the snapshot) in `Drop`.

Important published-7.1.1 caveats found by reading the crate source (not visible from git `main` docs):

- `git` `main` of `tsrs` currently declares `version = "7.1.2"` and `rust-toolchain.toml` `channel = "1.101.0"`.
  Published crates.io **7.1.1** crates specify `rust-version = "1.100"` and **build cleanly on Rust
  1.100.0**. Always read the `7.1.1` sources (or the registry copy), not `main`, for wire shapes.
- `docs/NODE_API.md` on `main` mentions `Session::setup_checker` and `tsrs_api::program`; in published
  **7.1.1** `program` is `pub(crate)` and `setup_checker` is **not** exported (`lib.rs` exposes `program`
  as `pub(crate) mod program;`). You do **not** need them: `Session::handle_request` covers all checker
  queries, and `Session::snapshot_data(...).get_program(...)` is public for native `Program` access.
- `createSnapshot` response `projects` entries carry **both** `"id"` (a JSON string logical project ID)
  and `"handle"` (a numeric `project.Handle`). Checker methods' `"project"` parameter expects the
  **numeric `handle`**, not the string `id`. Passing the string fails parameter decoding.

### Option B — Depend only on lower-level crates (`tsrs_compiler` + `tsrs_checker` + `tsrs_parser`) without `tsrs_api`

Feasible in principle (`tsrs_compiler` and `tsrs_checker` are published at 7.1.1), but much more work:
you must construct `tsrs_project` config hosts, parse `tsconfig` via `tsrs_tsoptions`, manage `Program`
lifetimes, checker pools, `Context` arenas, `CheckerLifetime`, and binder symbol caches yourself. With
Option A we already get public access to `Program`, `tsrs_ast` nodes, and `tsrs_checker` flags where
needed, so dropping `tsrs_api` buys no compile-time savings (it *is* what pulls in `tsrs_compiler` and
`tsrs_checker`) and forces us to own fragile lifecycle internals. Not recommended.

### Option C — Spawn `tsrs --api` (or `tsrs` npm package with Node `tsrs/sync`) and speak IPC

`tsrs` builds a `tsrs` binary (`crates/tsrs_cli`, `[[bin]] name = "tsrs"`); `tsrs --api` serves the native
TypeScript 7 API over stdio/pipe using either MessagePack `[type, method, payload]` frames (sync protocol)
or JSON-RPC (`--async`), and `tsrs/sync` on Node can spawn it (`new API({ tsserverPath })`).

Pros: prebuilt binary distribution (no Rust type-checker compile weight inside `rusty`), crash isolation
between compiler and checker, multiple compilers.
Cons: requires shipping/spawning a separate `tsrs` binary (or Node >= 20.16 / 22.3+ running `tsrs/sync`);
sync MessagePack protocol supports re-entrant server→client filesystem callbacks, so a custom Rust
client must implement `tsrs_api_transport` plumbing (or link `tsrs_api_transport` anyway); cross-process
JSON/MessagePack marshaling per batch adds serialization and process supervision complexity; harder to
hand native `tsrs_ast` node handles back and forth without binary AST decoding (`tsrs_api_codec`).

Verdict: unnecessary here. In-process `tsrs_api` compiles in seconds and runs Studio open+queries in tens
of milliseconds at opt-level 3. If Rusty later wants binary size isolation, `rusty-tsrs` can run inside a
long-lived Rust sidecar worker speaking its own JSON/MessagePack batch protocol (see §5.3) — **still one
persistent process**, never one process per expression.

---

## 3. Cargo dependencies, versions, build weight, and profiles

### Dependency pins

`crates/rusty-tsrs/Cargo.toml` uses crates.io versions matching **tsrs 7.1.1**:

- `tsrs_api = "7.1.1"`, `tsrs_ast = "7.1.1"`, `tsrs_checker = "7.1.1"`, `tsrs_core = "7.1.1"`,
  `tsrs_project = "7.1.1"`, `tsrs_scanner = "7.1.1"`, `tsrs_vfs = "7.1.1"`.
- Workspace-shared `serde`, `serde_json`, `anyhow`, `clap` and `rusty-ir` (tiny, serde-only IR crate used
  for `TypeIR`/`TypeDef` conversion).
- `Cargo.lock` pins all `tsrs_*` crates to exactly `7.1.1`.

Weight measured via `cargo metadata` / `Cargo.lock` comparison against `main`:

- **31** `tsrs_*` crates in the graph (all exact `7.1.1`).
- Net Cargo.lock package entries: **+55 added / -10 deduplicated version entries**, with **23 non-tsrs**
  new package names (`rayon`, `rayon-core`, `crossbeam-*`, `regex`, `regex-automata`, `num-bigint`,
  `icu_normalizer`, `icu_collections`, `unicode-id-start`, `xxhash-rust`, `dragonbox_ecma`, etc.).
  Total `Cargo.lock` package count: **464**.
- `rusty-tsrs` is a workspace member (`crates/rusty-tsrs`), so it is built by `cargo test --workspace` and
  `cargo clippy --workspace`, but `rusty-frontend` does not depend on it, so frontend-only builds
  (`cargo build -p rusty-frontend`) do **not** compile `tsrs_*` at all.

### Build & binary measurements (macOS arm64, 12 cores, rustc 1.100.0)

| Build | Command | Wall time | Notes |
| --- | --- | --- | --- |
| Cold `dev` (`opt-level = 0`) tsrs dep graph (scratch crate) | `cargo build` on `tsrs_api = "=7.1.1"`, `tsrs_vfs`, `tsrs_checker`, `tsrs_ast` | **23.69 s** (download + compile) | debug binary ~92 MB |
| First `tsrs-opt` (`release` inherits, opt-level 3 deps, `lto = false`, `codegen-units = 16`) | `cargo build --profile tsrs-opt -p rusty-tsrs` | **45.37 s** | `target/tsrs-opt/rusty-tsrs` **~29 MB** |
| Default `dev` tests on `rusty-tsrs` fixture | `cargo test -p rusty-tsrs` | ~0.3–0.5 s test execution | 11 tests share one in-process snapshot |

### Profile guidance — do NOT run Studio-scale type checking at `opt-level = 0`

We added a dedicated profile to workspace `Cargo.toml` that does **not** change default `dev` or
`release` behavior:

```toml
[profile.tsrs-opt]
inherits = "release"
lto = false
codegen-units = 16
```

Use `cargo run --profile tsrs-opt -p rusty-tsrs -- ...` (or `--release`) whenever querying real
Studio-scale projects. Default `dev` (`opt-level = 0`) is fine for unit tests on small fixtures and for
isolated `createSnapshot` + a couple of small queries (1.95 s wall on Studio), but deeply recursive
conditional/mapped types (zod `infer`, utility types) run ~10x slower at `opt-level = 0`. For shipping
`rusty` with tsrs enabled, ship an optimized `rusty` binary (`cargo build --release`) or configure
Cargo profile package overrides for specific tsrs crates (Cargo does not support `tsrs_*` wildcards in
`[profile.*.package.*]`; either use `"*"` or list `tsrs_checker`, `tsrs_compiler`, `tsrs_binder`,
`tsrs_parser`, `tsrs_project`, `tsrs_api` explicitly).

---

## 4. Exact tsrs API contract & pitfalls (verified against 7.1.1)

Everything below was verified by reading `paramfields.rs` / `handlers_*.rs` and running live queries.

### Session & project lifecycle

| Step | Method | Params JSON | Response / notes |
| --- | --- | --- | --- |
| Open snapshot | `createSnapshot` | `{"openProjects": ["/abs/path/tsconfig.json"]}` (strings or `{"uri": ...}` `DocumentIdentifier`) | `{"snapshot": u64, "projects": [{"id": "...", "handle": 1, "configFileName": "...", "parsedCommandLine": {...}}], ...}` |
| Find project handle | (from response) | — | Use numeric `projects[i].handle` for `"project"` in all later requests |
| List program files | `getSourceFileNames` | `{"snapshot": sid, "project": handle}` | `["/abs/...", "bundled:///libs/lib.es5.d.ts", ...]` |
| File default project | `getDefaultProjectForFile` | `{"snapshot": sid, "file": "/abs/file.ts"}` | Useful for files outside `tsconfig` `include` (inferred projects) |
| Diagnostics (optional health check) | `getSemanticDiagnostics` | `{"snapshot": sid, "project": handle, "files": ["/abs/a.ts"]}` | Key is **`"files"`** (array), not `"file"` |
| Release & close | `release` then `session.close()` | `{"snapshot": sid}` | Also drops checker registries/handles |

### Position, span, and node-handle encoding (critical)

- **Position-based checker requests** (`getTypeAtPosition`, `getTypesAtPositions`, `getSymbolAtPosition`,
  `getSymbolsAtPositions`) take `"position"` / `"positions"` in **UTF-16 code units**, not UTF-8 bytes.
  Oxc `Span` offsets and Rusty string indices are **UTF-8 bytes**. tsrs's `SourceFile::get_position_map()`
  (`PositionMap::utf8_to_utf16`) converts exactly; `rusty-tsrs` uses it and exposes
  `TsrsProject::utf16_position`.
- **Native AST `Node::pos()` / `Node::end()`** are **UTF-8 byte offsets** (`TextPos::source_offset()`), with
  leading trivia included in `pos()`. Running `tsrs_scanner::skip_trivia(text, pos)` gives the token start,
  which matches oxc `span.start`. `rusty-tsrs` builds a per-file `HashMap<(start, end), P<Node>>` of
  trivia-trimmed exact spans in one pre-order pass (outermost node wins on ties; type-node index prefers
  `is_type_node_kind`). That maps oxc spans directly onto tsrs AST nodes without position heuristics.
- **Node handles:** symbol `declarations` / `valueDeclaration` strings look like
  `"<index>.<kind>.#<sourceFileID>.<path>"`, whereas `location` request params expect
  `"<index>.#<sourceFileID>"`. Passing the full response handle verbatim fails `parse_node_handle`
  (it expects `#` immediately after the first `.`). `rusty-tsrs` converts via
  `wire::to_request_node_handle`.

### Method parameter quirks (tsrs reproduces Go `proto.go` field names verbatim)

| Method | Required checker params (in addition to `snapshot`, numeric `project`) | Returns |
| --- | --- | --- |
| `getTypeAtPosition` | `file`, `position` (UTF-16) | `type_response` (`id`, `flags`, ...) |
| `getTypesAtPositions` | `file`, `positions: []` | array of `type_response` |
| `getTypeAtLocation` | `location` (request node handle) | `type_response` |
| `getTypeAtLocations` | `locations: [request node handle, ...]` | array of `type_response` (single checker setup!) |
| `getTypeFromTypeNode` | `location` (request node handle of a TypeNode) | `type_response` — resolves `z.infer<typeof pointSchema>` directly |
| `typeToString` | `type` (**u32 registry `id`** from `type_response`), optional `location` (`""` allowed), `flags` (`0` = tsrs defaults) | string |
| `getPropertiesOfType` | `type` | array of full symbol responses (`reference`, `name`, `flags`, `declarations`, ...) |
| `getTypeOfPropertyOfType` / `getPropertyOfType` | `type`, `name` | `type_response` / symbol response or `null` |
| `getTypesOfType` (union/intersection constituents) | **`objectId`** (`type_response.id`) | array of `type_response` |
| `getTypeArguments` (only when `ObjectFlags::Reference` bit `4` set!) | `type` | array of `type_response` (works for `Array<T>`, tuples, generic refs) |
| `isArrayType` | `type` | bool (`true` for `Array<T>` and `ReadonlyArray<T>`, false for tuples) |
| `isTupleType` | — | no separate method needed: `type_response["isTupleType"] == true` |
| `getIndexInfoOfType` | `type`, `kind` (`0` = String, `1` = Number) | `{ keyType, valueType, isReadonly }` or `null` |
| `getSignaturesOfType` | `type`, `kind` (`0` = Call, `1` = Construct) | array of signature responses (`id`, ...) |
| `getParametersOfSignature` | **`objectId`** (signature `id`) | array of symbol responses |
| `getReturnTypeOfSignature` | **`objectId`** (signature `id`) | `type_response` |
| `signatureToString` | **`signature`** (signature `id`), `flags` | string |
| `getTypeOfSymbol` / `getDeclaredTypeOfSymbol` | `symbol` (**`symbol_response["reference"]`**) | `type_response` |
| `isOptionalParameter` | `location` (ParameterDeclaration node handle, e.g. converted `declarations[0]`) | bool |
| `getSymbolAtPosition` / `getSymbolsAtPositions` | `file`, `position` / `positions` | symbol response / array (`null` if none) |
| `getAliasedSymbol` | `symbol` (`reference`) | symbol response of alias target (call only when `SymbolFlags::Alias` `1 << 21` is set) |
| `getSymbolOfSourceFile` | `file` | file symbol response (or `null`) |
| `getExportsOfModule` | `symbol` (file symbol's `reference`) | array of export symbol responses (alias-resolved module exports) |
| `batchRequests` | `requests: [{"method": ..., "params": {...}}, ...]` | `{"responses": [{"method", "result"?, "error"?}], "continuationToken"?}` |

Other details that bit us during probing:

- **`SymbolReference` vs `CompactSymbolReference`:** `type_response.symbol`, `type_response.aliasSymbol`,
  and `symbol_response.parent` are *compact* refs (`{"id": ..., "file": "<nodeId string>"}`) — passing them
  to `"symbol"` fails `SymbolReference::decode` (expects `file` to be a descriptor **object** and `kind`).
  Always pass `symbol_response["reference"]`, or call `getSymbolOfType` / `getAliasSymbolOfType`
  (`objectId` param) which return full symbol responses with `name` and `reference`.
- **Parameters do not carry `SymbolFlags::Optional`:** for `function f(label?: string)`, the parameter
  symbol's `flags` is `1` (`FunctionScopedVariable`), not `Optional` (`1 << 24`). Use
  `isOptionalParameter` on the parameter declaration node handle (or `undefined` in parameter type).
  Object *properties* like `label?` do carry `SymbolFlags::Optional` (`1 << 24`).
- **Optional property types include `undefined`:** `getTypeOfPropertyOfType` on `label?: string` returns
  `string | undefined` (`Union`). `rusty-tsrs` sets `optional = symbolOptional || ty.has_undefined()`.
- **Flow narrowing is built in:** `getTypeAtPosition`/`getTypeAtLocation` uses `get_type_at_location`, so
  types are flow-narrowed at the queried position (`x` in `maybe?.x` is `number | undefined`, inside
  `if (maybe)` `maybe` narrows to `Point`).
- **Union constituent order is internal:** TypeScript orders union constituents internally (for string
  literal unions often alphabetically, e.g. `Status` gave `"Busted" | "Close" | "Verified"`), **not**
  source order. Never assume `constituents` order equals AST union member order.

### Hard-won performance traps (and how `rusty-tsrs` avoids them)

1. **`NoTruncation` `typeToString` explodes on zod schema methods.** Passing `flags = 1` (`NoTruncation`)
   overrides tsrs's default flags and prints entire generic argument graphs — hundreds of KB per
   `ZodObject` method signature. We use `flags = 0` (tsrs default `AllowUniqueESSymbolType |
   UseAliasDefinedOutsideCurrentScope`), which also preserves alias names in `text`. `text` is a display
   string; **structural identity comes from `kind`/`properties`/`constituents`/`element`, never parsing `text`.**
2. **Do not deeply expand every export's value type on schema modules.** `types.ts` exports ~150 symbols,
   many of them zod schemas (`pointSchema`, etc.) whose `value_type` is a `ZodObject` with 60+ overloaded
   generic methods; expanding all of them 10 levels deep explodes combinatorially. Therefore:
   - `module_exports(file)` returns **shallow type roots** (`expanded: false`, with `text`, `kind`,
     `flags`, `aliasName`, `symbolName`, and internal `tsrs_type_id`) — fast and enough for enumerating
     exports and registering named types.
   - `module_export(file, name)` (used by CLI `exports --name ...`) expands **only that one export's**
     declared/value type structurally.
   - CLI `exports` without `--name` is shallow by default (`--expand-all` opts into full expansion).
3. **Hard per-tree budget + cycle guard (never emit giant or infinite trees).** Every `ResolvedType` tree
   is bounded by `ProjectOptions`:
   - `max_depth` (default `6`),
   - `max_nodes_per_type` (default **1,500** AST type nodes expanded in one returned tree — after budget
     exhaustion remaining nodes are emitted as shallow references with `expanded: false`),
   - `max_properties` (default `64`), `max_signatures` (default `4`),
   - a `visiting` set that cuts recursive back-edges (`TreeNode.children: TreeNode[]` terminates).
   We do **not** clone-memoize full deep `ResolvedType` subtrees (deep clone caching caused quadratic
   memory amplification in an earlier prototype pass). Only small strings/summaries are cached:
   `type_text_memo` (capped at 100k `typeToString` strings) and `summary_memo` (`TypeSummary`, no nested
   fields). `expanded == false` on a `ResolvedType` means "children intentionally not expanded here"
   (depth cutoff, node budget cutoff, or cycle back-reference); `to_type_ir` maps unnamed unexpanded
   objects to `TypeIR::Any` (never an empty fake struct).

---

## 5. JSON payload schema, `TypeIR` mapping, and recommended Rusty architecture

### 5.1 Payload schema (serde JSON or MessagePack-ready)

`rusty-tsrs` types derive `Serialize + Deserialize` and use camelCase field names. The wire payload
Rusty frontend consumes is exactly `ResolvedType` / `TypeSummary` / `NodeTypeMatch` / `SymbolInfo`:

`ResolvedType`:
- `text: string` — display `typeToString` output (may abbreviate deep generics with `...`; never parse it).
- `kind: string` — one of `"string"`, `"number"`, `"boolean"`, `"bigint"`, `"void"`, `"null"`,
  `"undefined"`, `"never"`, `"any"`, `"unknown"`, `"symbol"`, `"stringLiteral"`, `"numberLiteral"`,
  `"booleanLiteral"`, `"bigIntLiteral"`, `"object"`, `"array"`, `"tuple"`, `"union"`, `"intersection"`,
  `"function"`, `"typeParameter"`, `"index"`, `"indexedAccess"`, `"conditional"`, `"templateLiteral"`,
  `"stringMapping"`, `"substitution"`, `"other"`.
- `flags: u32` — raw `TypeFlags` bitmask.
- `aliasName?: string` — `aliasSymbol` name if tsrs reports one (often `Some` for `LabelSize`, `None` for
  mapped-type instantiations like `z.infer` — never rely on `aliasName` alone for named `z.infer` types).
- `symbolName?: string` — `symbol` name (`"Array"` for arrays, interface/class name, `""` for anonymous).
- `declarationFile?: string` — non-bundled declaration file path when known.
- `literal?: JSON value` — string/number/boolean literal value.
- `properties: [{ name: string, optional: bool, ty: ResolvedType }]` — present on objects/interfaces;
  empty on unions/primitives (we deliberately never attach `String.prototype` methods to string unions).
- `element?: ResolvedType` — array element type.
- `elements: [ResolvedType]` — tuple element types.
- `constituents: [ResolvedType]` — union/intersection member types.
- `signatures: [{ text: string, parameters: [{ name, optional, ty }], returnType: ResolvedType }]`.
- `indexValueType?: ResolvedType` — string index signature value type (`Record<string, T>`).
- `expanded: bool` — `false` when this node was cut off by depth/budget/cycle (do not treat empty
  `properties` as an empty struct when `expanded` is `false`).

`NodeTypeMatch` (span query result):
- `ty: ResolvedType`
- `exactSpanMatch: bool` — whether an exact tsrs AST node span matched the requested byte span
- `tsrsNodeKind?: string` — e.g. `"PropertyAccessExpression"`, `"TypeReference"`, `"ArrowFunction"`
- `utf16Position: number` — converted position

`TypeSummary` (high-volume batched summary — **no property/signature expansion**):
- `{ text: string, flags: number, kind: TypeKind, aliasName?: string, symbolName?: string }`

`SymbolInfo`:
- `{ name, flags, kind: "typeAlias"|"interface"|"class"|"enum"|... , isImportAlias, aliasedName?,
  fullyQualifiedName?, declarationFiles: [...], declaredType?: ResolvedType, valueType?: ResolvedType }`

### 5.2 Mapping to `TypeIR` / `TypeDef` (implemented in `rusty-tsrs/src/model.rs`)

| tsrs `ResolvedType` | `TypeIR` | `TypeDef` (for `type Name = ...` / `interface Name ...`) |
| --- | --- | --- |
| `string`, `stringLiteral`, `templateLiteral` | `TypeIR::String` | `Alias(String)` (or `Enum` below) |
| `number`, `numberLiteral`, `bigint`, `bigIntLiteral` | `TypeIR::Number` | `Alias(Number)` |
| `boolean`, `booleanLiteral` (checked before `Union` — `boolean` is internally a union!) | `TypeIR::Bool` | `Alias(Bool)` |
| `void` | `TypeIR::Void` | `Alias(Void)` |
| `null`, `undefined` | `TypeIR::Null` | `Alias(Null)` |
| `any`, `unknown`, `never`, `symbol` | `TypeIR::Any` | `Alias(Any)` |
| `array` (`element`) | `TypeIR::Array(elem.to_type_ir())` | `Alias(Array(...))` |
| `tuple` (`elements`) | `TypeIR::Tuple(elems)` | `Alias(Tuple(...))` |
| `union` | Partition nullish (`null`/`undefined`): `T \| null \| undefined` → `Option(T)` (no double `Option<Option<_>>`); non-nullish all string literals → `String`; all number literals → `Number`; all lower to the same non-`Any` `TypeIR` → that type; heterogeneous → `Any` | string-literal union: `Enum` if all variants are PascalCase identifiers (mirrors `lower_type_alias` `is_pascal_case_ident`), else `Alias(String)`; otherwise `Alias(target)` computed without self-`Named` recursion |
| `intersection` | Merged `InlineStruct` of `properties` (fetched via `getPropertiesOfType` on intersections so `Point & { k: number }` keeps all fields) | `Struct` when properties exist, else `Alias` |
| `object` (named in `named_type_ids` or non-utility `aliasName`/`symbolName`) | `TypeIR::Named(name)` — prevents `InlineStruct` vs `Struct` split (`Point` references all map to one Rust `Point` struct) | `Struct { name, fields: Vec<FieldDef>, exported }` (fields use `rust_name = sanitize_rust_ident(to_snake_case(name))`, `optional = p.optional || ty is Option`) |
| `object` anonymous (`properties` non-empty, `expanded: true`) | `TypeIR::InlineStruct(fields)` (Rusty codegen emits deduplicated `Inline…Hxxxx` structs via `inline_struct_name`) | — |
| `object` with `indexValueType` and no named properties | `TypeIR::Map(String, value)` | `Alias(Map(String, ...))` (never self-referential `Alias(PointMap, Named("PointMap"))` — guarded) |
| `object` unexpanded (`expanded: false`, no fields) | `TypeIR::Named(name)` if known named type, else `TypeIR::Any` | `Alias(...)` (never an empty fake struct) |
| `function` (or callable-only object) | First call signature → `TypeIR::Callback { params, ret }` (optional params wrapped in `Option`) | `Alias(Callback)` |
| `typeParameter` / `index` / `conditional` / `indexedAccess` etc. | `TypeIR::Any` for unconstrained erasure; indexed/conditional types often already evaluated by tsrs into concrete types — only unevaluated forms fall through | `Alias(Any)` |

**Canonical named-type registry (`index_named_types_in_files` / `named_type_ids`):**
`type Point = z.infer<typeof pointSchema>` resolves to an anonymous mapped-object instantiation whose
`aliasName` is `None` — so pure structural lowering alone would produce `InlineStruct` for `Point`
references while `type Point` emits `Struct "Point"`, risking E0308 mismatches between `Point` and
`InlineXYHxxxx`. `rusty-tsrs` solves this with two pieces working together:

1. `index_named_types_in_files(abs_files)` (or automatic registration inside `module_export` /
   `symbol_at_byte_offset` for type symbols) records `declared_type.tsrs_type_id -> "Point"` in a
   per-snapshot table. We verified in tsrs 7.1.1 that references to `Point` (`let p: Point`, tuple
   element `[Point, number]`) and `Point`'s `getDeclaredTypeOfSymbol` share the **same registry `type_id`**.
2. `project.to_type_ir(&ty)` and `project.to_type_def(name, &ty, exported)` map any nested `Object` whose
   `type_id` is registered to `TypeIR::Named("Point")` (cycle-safe via an `active` set).

**Still apply Rusty's small runtime-shim override list** on top of this mapping when wiring into
`rusty-frontend`: tsrs resolves `Date` → standard TS `Date` interface (`symbolName: "Date"`, in
`is_user_named_reference` blocklist today, so `InlineStruct` of Date methods — we must map `Date` to
`TypeIR::Named("JsDate")`, `RegExp`/`Set`/`Map` DOM/three/runtime classes to their existing Rusty shims:
`JsDate`, `JsSet`, `Float32Array`, `DomEvent`/`KeyboardEvent`, `ReactNode`, `ZodSchema`, etc.). Keep a small
explicit `runtime_type_override(symbol_name, decl_file)` helper in `rusty-frontend` before delegating to
tsrs's structural result — listed in `lower_types.rs:819-899` and `lower_types.rs:1157-1170` today.

### 5.3 Recommended placement: in-process Rust library (with optional persistent worker later)

**Recommendation for `rusty-frontend`: link `rusty-tsrs` directly in-process (Rust library API), behind a
Cargo feature, sharing one `TsrsProject` per project parse.**

Why in-process beats CLI-per-query or spawning `tsrs --api`:

- **Zero process or serialization overhead per query.** In-process calls pass `&[u8]` JSON into
  `Session::handle_request` and decode in memory. Batching (`getTypesAtPositions` / `getTypeAtLocations` /
  `batchRequests`) runs inside one process and one checker setup.
- **Full access to both JSON and native tsrs AST handles** (needed for exact span matching, node handles
  and `getTypeFromTypeNode`). An external `tsrs --api` subprocess hides native pointers and forces
  handle encoding through the codec.
- **Lifecycle & caching trivial:** `TsrsProject` holds one snapshot and shared `Mutex` caches for the
  entire lowering run, then `Drop` releases cleanly.

When a persistent out-of-process daemon still makes sense (e.g. so `rusty` CLI binary stays small and
ships `rusty-tsrs` as a sidecar): run **one** `rusty-tsrs` worker per `parse_project` invocation (or
long-lived daemon keyed by `(tsconfig_path, project_root)`), speaking length-delimited JSON (or
`rmp-serde` MessagePack) frames on stdin/stdout with `openProject`, `batchSpans`, `moduleExports`, and
`close` ops — never spawn per expression and never run a separate Node `tsrs` process per query. Because
`ResolvedType` already derives serde `Serialize`/`Deserialize`, the JSON schema in §5.1 is already the
wire schema for that mode (`rmp-serde` can encode the identical structs without changing field names).

`rusty-tsrs` CLI subcommands/modes (all print JSON to stdout; `--tsconfig` goes before the subcommand):

```bash
# Build once with optimized dependencies (recommended for Studio-scale projects):
cargo build --profile tsrs-opt -p rusty-tsrs
BIN=target/tsrs-opt/rusty-tsrs
TS=/Users/dj/Programming/studio/frontend/tsconfig.json

# 1. Named exports from a module (each fully expanded):
$BIN --tsconfig "$TS" exports --file /abs/.../src/lib/types.ts --name Point --name Camera

# 2. List all exports shallowly (fast):
$BIN --tsconfig "$TS" exports --file /abs/.../src/lib/types.ts

# 3. Type at a byte offset / line+col / substring needle (point query via getTypeAtPosition):
$BIN --tsconfig "$TS" type --file /abs/.../src/lib/types.ts --line 315 --col 18

# 4. Exact span query via tsrs AST node matching (getTypeAtLocation):
$BIN --tsconfig "$TS" type --file /abs/.../src/features/nowview/drawn.ts \
    --find "p.x + by.x" --sub "p.x" --exact-span --limit 1

# 5. Type-node span query (getTypeFromTypeNode — e.g. z.infer<...>, T[], Partial<T>):
$BIN --tsconfig "$TS" type --file /abs/.../src/lib/types.ts \
    --find "z.infer<typeof pointSchema>" --exact-span --type-node

# 6. Symbol / import alias resolution across modules:
$BIN --tsconfig "$TS" symbol --file /abs/.../src/features/nowview/drawn.ts \
    --find "Point" --skip 0 --limit 1

# 7. Batch span summaries (recommended for bulk per-file lowering lookups; TypeSummary output):
$BIN --tsconfig "$TS" batch --input batch_in.json
# batch_in.json: {"queries":[{"file":"/abs/file.ts","spans":[[2806,2809]],"summary":true}]}
# Or pipe JSON on stdin without --input. `summary: false` uses batched `types_at_spans` (NodeTypeMatch output).
```

Library methods (in `rusty_tsrs::TsrsProject`) map 1:1 to these modes; see `crates/rusty-tsrs/src/lib.rs`
rustdoc for the complete list (`type_at_span`, `types_at_spans`, `type_from_type_node_at_span`,
`type_node_types_at_spans`, `type_summaries_at_spans`, `type_summaries_at_byte_offsets`,
`types_at_byte_offsets`, `symbol_at_byte_offset`, `symbols_at_byte_offsets`, `module_export`,
`module_exports`, `index_named_types_in_files`, `to_type_ir`, `to_type_def`).

### 5.4 Batching and caching strategy inside Rusty

Avoid one query per expression:

1. **One `TsrsProject` per `parse_project` call.** Open snapshot once (`openMs` ~60 ms at opt-level 3).
   Never create one `Session` per file or per expression.
2. **Pre-pass: named `TypeDef` collection (`index_named_types_in_files` + per-declaration types).**
   - Call `project.index_named_types_in_files(&abs_source_paths)` first (uses shallow `module_exports`,
     fast) to populate the `named_type_ids` canonical table.
   - For each oxc `TSTypeAliasDeclaration` / `TSInterfaceDeclaration` / `TSEnumDeclaration` with local
     name `name`, query `type_from_type_node_at_span(abs_file, decl.type_annotation.span().start, decl.type_annotation.span().end)`
     (or `module_export` when exported) and convert via `project.to_type_def(name, &ty, exported)`.
     Emit those `TypeDef`s into `ModuleIR.types` / `AppIR.types` and populate `global_structs`
     (`HashMap<String, Vec<FieldDef>>`) for `TypeDef::Struct` so existing `known_structs` consumers
     continue to work. This replaces the two-pass `collect_struct_defs` string-matching in
     `lib.rs:244-252` and `lib.rs:510+` for tsrs-covered files.
3. **Per-file batched expression span summaries before lowering each `Program`.**
   - Walk the oxc `Program` once to collect byte spans of interest (binding initializers, parameter
     annotations/identifiers, function/arrow bodies and `return` expressions, member expressions,
     call expressions, JSX attribute expressions). Key them by `(span.start, span.end)`.
   - Call `project.type_summaries_at_spans(abs_file, &spans)` (uses exact node handles via
     `getTypeAtLocations` in chunks of 2,048 + `getTypesAtPositions` for fallbacks, with `TypeSummary`
     memoized by `type_id`). For primitive summaries (`kind` `string`/`number`/`boolean`/etc.) convert
     immediately to `TypeIR` (`String`/`Number`/`Bool`/`Void`/`Null`) with zero extra calls.
   - Only for non-primitive spans (`object`, `array`, `tuple`, `function`, non-primitive `union`)
     actually queried during lowering, fetch full structural `ResolvedType` on demand and cache
     `TypeIR` per `(file, span.start, span.end)` in a per-file `HashMap` on a new `FileTypeContext`.
4. **Pass `FileTypeContext` into lowering, because `ExprIR` drops spans.**
   `ExprIR` variants do not carry `Span`, so a post-pass over `ExprIR` cannot find original byte spans.
   Instead, pass `Option<Arc<FileTypeContext>>` (keyed by span start/end) through:
   - `lower_program_with_context` / `ModuleImportContext` (`lower_component.rs:36`, `lower_component.rs:143`)
   - `ExprLowerer` (`lower_expr.rs:23` — already holds `source_file` and sees every oxc `Expression` with
     `GetSpan::span()` in `lower_expr` at `lower_expr.rs:594`).
   This avoids adding fields to dozens of `ExprIR` variants across `rusty-codegen`.

### 5.5 What to delete/replace vs keep/demote to fallback

| Location | Today | With tsrs |
| --- | --- | --- |
| `lower_types.rs:833-845` (`lower_ts_type` `z.infer`/`z.input`/`z.output`/`ReturnType`/`Parameters`/`ConstructorParameters`/`InstanceType` arm returning `TypeIR::JsonValue`) | Hard-coded `TypeIR::JsonValue` for `Point`, `Camera`, `Pattern`, `ReturnType<...>` | **Delete as a primary rule.** Query `type_from_type_node_at_span` on the `TSTypeReference` span and map via `project.to_type_ir`. Fallback to `JsonValue` only if tsrs unavailable or returns `Any` (`Any` on a `z.infer` annotation means missing `zod` types — legacy `JsonValue` is no worse than today's output). Keep `z.Zod*` **schema value** mappings (`ZodSchema`, `ZodError`) because `pointSchema` the *const* is still represented in Rust by Rusty's Zod runtime shim — distinguish schema value vs `z.infer` output type! |
| `lower_types.rs:647-694` `lower_type_alias` + `lib.rs:510+` `collect_struct_defs` + `lower_interface_with_extends` (`lower_types.rs:571-616`) | Syntactic only: `{...}` literal aliases become structs; `z.infer`/mapped/intersection/`keyof` aliases become `Alias(JsonValue)` or `Any`; `extends` merging only matches single-level `known_structs` by string name (ignores generic bases, cross-module chains, `Omit`/`Partial`) | **Replace for tsrs-resolved declarations** with `TypeDef` from tsrs (`to_type_def`), falling back to existing syntactic lowering per declaration when tsrs returns `Any`/errors. `lower_type_alias` remains as the fallback and for non-tsrs unit tests. |
| `lower_types.rs:697-763` `lower_signatures` and `lower_ts_type` object/tuple/array branches | Only lowers explicit inline `TSSignature` lists; mapped types (`Partial`, `Pick`, `Record`) produce empty/naive structs; tuples collapse to `Array` when homogeneous (`lower_types.rs:801` turns `[number, number]` into `Array`) | **Use tsrs `properties` / `elements` / `element` from `ResolvedType`** for type annotations and interface bodies — handles mapped types, optional flags, inherited fields, and real tuples without collapsing homogeneous tuples to `Array` (unless Rusty codegen requires it — verify before dropping that specific collapse). Keep `lower_signatures`/`lower_ts_type` as fallback. |
| `lower_types.rs:1077-1216` `infer_type_from_expr`, `lower_types.rs:1220-1339` `infer_stmts_return_type` + `collect_return_types`, `lower_component.rs:3345` `infer_hook_state_type`, `lower_component.rs:3569` `infer_arrow_return_type` | Heuristic over already-lowered `ExprIR`/`StmtIR`: `Member` falls through to `Any` unless `length`/`current`/`coerce` (`lower_types.rs:1108-1121`); method calls only know `Zod`/`filter`/`find`/`trim`... (`lower_types.rs:1141-1150`); heterogeneous unions become `Any` | **Demote to fallback.** Query tsrs at the oxc AST span of `declarator.init` (`lower_component.rs:1456`, `3044`, `3172`, etc.), hook initializer (`useState` lines `1783`, `1902`, `1949`, `2604`, `2653`, `2706`, `2795`), return expressions, and arrow/function nodes (`type_at_span` on `ArrowFunction` returns its call signature whose `returnType` is the exact return type, including union returns that `infer_stmts_return_type` collapses to `Any`!). Use heuristic result only when tsrs is unavailable or returns `Any`/unexpanded anonymous cutoff. |
| `lower_component.rs` un-annotated param/hook state (`param_ty` at `lower_component.rs:3421`, `binding_pattern_type` fallbacks) | `Any` unless explicit annotation present | Use tsrs `type_at_span` on the parameter binding identifier span (`getTypeAtLocation` gives contextual/inferred param type!) and on `useState` call node (`type_at_span` on `CallExpression` gives the tuple return type from tsrs — first tuple `elements[0]` is the exact state type including generics!). |
| `crates/rusty-codegen/src/emit_expr.rs:12382` `infer_expr_type(expr: &ExprIR, ctx, scope)` and its ~30 call sites (lines `1757`, `2032`, `2139`, `2589`, `3109`, `3325`, etc.) | Codegen re-infers Rusty types from `ExprIR` shapes, `scope` bindings, and `ctx` `TypeDef` tables because `ExprIR` carries `ty: Option<TypeIR>` only on some nodes and member types must be looked up in `ctx.struct_fields` | **Keep `emit_expr.rs::infer_expr_type` as the codegen-time consumer, but feed it accurate input types.** Once `Point` is `TypeDef::Struct { x: Number, y: Number }` and bindings/members carry accurate `TypeIR` (`TypeIR::Named("Point")` and `Number`), `emit_expr.rs::infer_expr_type`'s `struct_fields` lookup (`ctx.resolve_alias`) resolves `p.x` to `Number` correctly instead of returning `None`/`Any`. Do **not** delete codegen's type lookup layer — tsrs replaces *frontend* TS type inference, not Rust type checking of generated Rust expressions. Consider letting `ExprIR` carry pre-resolved `ty` hints on member/call nodes (optional later enhancement) to reduce `infer_expr_type` misses. |
| TS/TSX syntax lowering (`oxc_parser`, `parser.rs`), JSX/components/hooks (`lower_jsx.rs`, component detection, hooks recognition), CSS modules/shader/asset imports, `rusty-codegen` emit, `rusty-runtime` Zod/React/DOM shims | — | **Keep.** tsrs is a type oracle only; we do not use tsrs emit (`transpileModule`/`emit`) and do not replace JSX/hook lowering. |
| `erase_type_params` / `collect_ts_type_params` (`lower_types.rs:23`, `14`) | Erases generic params to `TypeIR::JsonValue` in declarations, walks `StmtIR`/`ExprIR` | Keep as safety net; note `erase_type_params` currently maps generic params to `TypeIR::JsonValue` (`lower_types.rs:28`), which itself causes `Value` field-access failures in generic containers — mapping tsrs `typeParameter` to `TypeIR::Any` (or monomorphizing concrete instantiations) is an improvement to evaluate. |

---

## 6. `rusty-frontend` integration design (concrete wiring plan)

### Cargo & feature gating

- Add optional dependency in `crates/rusty-frontend/Cargo.toml`:
  ```toml
  [dependencies]
  rusty-tsrs = { path = "../rusty-tsrs", optional = true }

  [features]
  default = []
  tsrs = ["dep:rusty-tsrs"]
  ```
  Enable `tsrs` in `rusty-cli` by default (or via `rusty port --tsrs / --no-tsrs` and `RUSTY_TSRS=1` env var).
  Keeping `default = []` during initial rollout lets existing default builds/tests compile without
  linking 31 tsrs crates, while CI can run `cargo test --workspace --features rusty-frontend/tsrs` too.
  (In this spike `rusty-tsrs` is already a workspace member and passes both default `--workspace` tests
  and `clippy --workspace`.)

### `tsconfig.json` discovery and path normalization

- Studio layout: `project_dir` passed to `rusty` can be either `/path/to/studio` (then source rel paths in
  `SourceFile.path` look like `frontend/src/...` — see `lib.rs:76` and `scanner.rs:161`
  `strip_prefix(root)`) or `/path/to/studio/frontend` (rel paths `src/...`).
- Resolve `tsconfig` in order:
  1. Explicit CLI flag (`--tsconfig`, plumbed through `CheckOptions`/`PortOptions`/`CargoOptions` in
     `crates/rusty-cli/src/commands.rs` into a new `parse_project_with_options`).
  2. `project_dir/tsconfig.json`.
  3. `project_dir/frontend/tsconfig.json` (Studio monorepo root case — set `cwd` to the `tsconfig`'s
     directory and map `rel_path` to `abs_path` via the `abs_path` already present in
     `scanned.source_files: Vec<(String, PathBuf)>`, not by joining `SourceFile.path` blindly).
- Pass **absolute** file paths to `rusty-tsrs` (it normalizes them via lexical normalization without
  symlink canonicalization, avoiding `/var` vs `/private/var` mismatches on macOS).

### Batching per project and per file during lowering

1. `parse_project_with_options`:
   - Build `tsrs: Option<TsrsProject>` once via `TsrsProject::open(ProjectOptions::for_tsconfig(...))` —
     `Err` triggers immediate whole-project fallback to legacy inference.
   - `tsrs.index_named_types_in_files(...)` over project `.ts`/`.tsx` source files (skipping `node_modules`
     and `.d.ts` files, which `module_exports` handles cheaply or which are runtime shims).
   - Build `TypeDef`s from tsrs for each parsed oxc declaration (merge with existing `global_structs`).
   - For each file in `lower_program_with_context`: build `FileTypeContext` with batched
     `type_summaries_at_spans` for the spans collected from that oxc `Program` (plus lazy structural
     `types_at_spans` for non-primitive lookups during lowering).
   - Caching: `TsrsProject` memoizes `TypeSummary` and `typeToString` per snapshot `type_id` (bounded).
     `FileTypeContext` caches `(span.start, span.end) -> Option<TypeIR>` so repeated lowering passes
     (components lowered in multiple contexts) never re-query tsrs.

### Fallback rules when tsrs / `tsconfig` / `node_modules` are unavailable or wrong

Layered fallback (outermost → per-file → per-node) so enabling tsrs can **never make output worse** than
today's baseline:

1. **tsconfig missing / `TsrsProject::open` fails** (bad tsconfig JSON, unsupported `paths` config causing
   tsrs `module_resolution_error`, panic caught by tsrs): log one warning and run `parse_project`
   legacy lowering unchanged.
2. **File not part of tsrs `Program`** (`project.is_file_in_project(abs_file) == false`, e.g. excluded by
   `tsconfig.json` `"include"` or outside project root): either call tsrs `getDefaultProjectForFile` /
   `openFiles` for an inferred project, or simply fall back for that file to legacy inference.
3. **`node_modules` dependencies missing (`zod` not installed)**:
   - tsrs still loads std libs from `bundled:///libs/...`, but `import { z } from "zod"` fails resolution,
     `z` is `any`, and `z.infer<typeof pointSchema>` resolves to `any` (`flags` = `TypeFlags::Any` = `1`,
     `type_response.intrinsicName == "error"`).
   - Therefore **never overwrite a legacy non-`Any`/`JsonValue` fallback with tsrs `Any`/`Unknown` on a
     declaration**. Per node:
     - If `ty.kind` is `Any` (or `Unknown` when legacy inferred concrete type) → use legacy
       `lower_ts_type` / `infer_type_from_expr` result.
     - Specifically for `z.infer`/`z.input`/`z.output` type aliases: if tsrs gives `Any` (`!expanded`
       or `flags & TypeFlags::Any`), keep legacy `JsonValue` (identical to today's behavior) or a stub
       schema type rather than emitting an empty struct.
   - Optional future improvement: provide a custom `tsrs_vfs::FS` wrapper (passed in `SessionOptions.fs`)
     that overlays minimal `.d.ts` shims for known packages (`zod`, `react`) when `node_modules/<pkg>`
     is absent, so `z.infer` still resolves offline without `npm install`.
4. **Per-query errors:** every `rusty-tsrs` query returns `anyhow::Result`. Any `Err` on a node logs at
   most a rate-limited diagnostic and falls back to legacy lowering for that node. Never `unwrap` on tsrs
   responses inside `rusty-frontend`.

---

## 7. Risks, limitations, and rollout plan

1. **`node_modules` availability is the #1 external dependency for zod/React types.**
   Without `zod`'s `.d.ts` files, `z.infer` is `any` to a real TypeScript checker too — tsrs faithfully
   reports `any`. Studio checkout currently has no `node_modules` (`pnpm install` in `frontend/` needed
   for full fidelity; `packageManager` is `pnpm@11.19.0` and `pnpm` is not currently installed on PATH on
   this machine, though `npm` in Node 22 works for non-workspace local install). Until `node_modules`
   exists (or FS overlay shims are provided), expect `z.infer` nodes to fall back to `JsonValue` and only
   pure-TS interfaces/annotations in Studio to improve.
2. **Exact span match rate is high but not guaranteed 100%.**
   oxc and tsrs AST node boundaries differ on parentheses, `as`/`satisfies` chains, chain expressions
   (`ChainExpression` wrapping in oxc), optional chaining wrappers, and tuple/arrow parenthesization.
   `NodeTypeMatch.exactSpanMatch` reports whether the exact node was found; when `false`,
   `type_at_span` falls back to `getTypeAtPosition(start_byte)`, which for a non-exact `p.x` span start
   touches `p` (yielding `Point` instead of `number` — still accurate for `p`, just not `p.x`).
   Mitigation in Rusty: use batched `types_at_spans` (reports `exactSpanMatch` per span — only spend extra
   queries when `exactSpanMatch == false`, e.g. retry at `property.span.start` for `StaticMemberExpression`
   or pass inner non-parenthesized spans). Consumers must check `exactSpanMatch` before assuming a
   fallback-position type describes the whole expression.
3. **Generic parameters and monomorphization.**
   Rusty's `TypeDef` and `TypeIR` have no generic parameter representation on user structs; tsrs
   `typeParameter` maps to `TypeIR::Any` (and instantiated generic aliases like `Box<Point>` resolve
   structurally via tsrs so their concrete fields are still resolved!). Generic functions (`identity<T>`)
   get `Any` param types unless instantiated at a call site — `getResolvedSignature` on a call span
   gives the *instantiated* signature (`getReturnTypeOfSignature` on it gives concrete `Point` for
   `identity(p)`), which is a better query than `type_at_span` on the generic callee symbol.
4. **`Option` (`T | undefined` / `T | null`) vs Rust arithmetic/coercions.**
   tsrs correctly types `p?.x` and `maybe` (before narrowing) as `T | undefined` → `TypeIR::Option(T)`.
   Rusty's arithmetic lowering and slice 6 coercion layer already deal with `Option`, but replacing
   legacy `Number` with `Option(Number)` in positions where TS control flow narrowed `p` non-null
   (if a non-narrowed query is accidentally used) would introduce spurious `Option` handling. Because
   tsrs uses flow-narrowed `getTypeAtLocation`, types at use sites are already narrowed where TS narrows
   them. Still, roll out in phases (below) and let legacy fallback win whenever tsrs returns `Option`
   where legacy produced a clean `Number` *inside an arithmetic operator* (or handle unwrapping in
   `emit_expr.rs` consistently).
5. **DOM / React / three.js standard types vs Rusty runtime shims.**
   tsrs resolves DOM and React types accurately to TS interfaces (`HTMLElement`, `KeyboardEvent`,
   `React.MouseEvent`, `Date`, `Map`, `Set`, `ZodType`), whereas Rusty codegen expects specific runtime
   shim `Named` types (`DomEvent`, `KeyboardEvent`, `JsDate`, `JsSet`, `ReactNode`, `ZodSchema`) or
   `JsonValue` for `any` blobs. Apply a small, explicit runtime-type override table in `rusty-frontend`
   (keyed by symbol name / declaration file in `bundled:///libs/` or `node_modules/react`/`zod`) **before**
   structural `TypeIR` mapping, so standard library methods don't turn into giant `InlineStruct`s of
   methods. Similarly, cap `max_properties` and avoid expanding `properties` of primitive/builtin DOM
   globals in hot paths (use `TypeSummary` first: if `symbolName` is a known DOM/runtime builtin or
   `declarationFile` starts with `bundled://` or `node_modules/`, prefer mapping via the override table
   or `JsonValue`/`Any` instead of expanding its 60 prototype methods!).
6. **Snapshot lifetime and caching correctness.**
   `type_id` and `SymbolReference` handles are valid only for the owning snapshot (and type registry per
   project/API checker). `TsrsProject` never calls `updateSnapshot`, so its caches are valid for the
   lifetime of `TsrsProject` and cleared on `Drop`. If incremental rebuilds (`updateSnapshot`) are added
   later, **all** memo caches (`type_text_memo`, `summary_memo`, `symbol_memo`, `module_exports_memo`,
   `named_type_ids`, `span_index`) must be cleared on snapshot change.
7. **Thread-safety model.**
   `TsrsProject` implements `Send + Sync` and serializes tsrs session requests via `request_lock: Mutex<()>`
   (tsrs's API checker lease is exclusive per request anyway, and checker arenas are request-scoped).
   Tests intentionally share one `&'static TsrsProject` across parallel test threads to exercise this.
8. **Version pinning.**
   `Cargo.toml` uses `"7.1.1"` (caret: `>=7.1.1, <8.0.0`), with `Cargo.lock` pinning exact `7.1.1`. All
   `tsrs_*` crates and wire param names must move in lockstep when upgrading (e.g. `"=7.1.1"` across all
   `tsrs_*` entries or updating them together after re-checking `paramfields.rs` and `setup.rs` handle
   formats). Do not mix git `main` `tsrs` (7.1.2-dev, Rust 1.101) with crates.io `7.1.1`.

### Recommended rollout phases

- **Phase 1 (highest value, lowest churn):** Use tsrs for `TypeDef` generation (`type` aliases,
  interfaces, `z.infer` shapes) and `global_structs` in `parse_project`, with per-declaration fallback
  whenever tsrs yields `Any`. Keep `let`/`useState`/member expression inference unchanged initially.
  This alone turns `Point`/`Camera`/`Pattern` into real Rust structs/enums so `ctx.struct_fields` lookups
  in `emit_expr.rs` succeed.
- **Phase 2:** Replace `binding_pattern_type` / un-annotated `let` and `useState` inference using tsrs
  (with `Option` preservation and legacy fallback on `Any`), plus parameter and return types via tsrs.
- **Phase 3:** Use per-span expression types (`type_summaries_at_spans` → lazy `types_at_spans`) for
  member/call type hints and update `emit_expr.rs` `Scope` bindings with tsrs-inferred binding types.
- Require `node_modules` (or a committed/offline shim set) in Studio CI and measure rustc E0609 / E0308 /
  E0277 counts on Studio after each phase.

---

## 8. Validation summary (this branch)

All run from `/Users/dj/Programming/rusty-w7-tsrs` on `wave7/tsrs-spike` with `rustc 1.100.0`:

- `cargo test --workspace` → **passed** (`TEST_EXIT=0`; ~46 s first full build/run with tsrs added, ~17 s
  incremental re-run after the import cleanup). Includes all 11 `rusty-tsrs` tests (2 unit + 9 offline
  integration tests against `crates/rusty-tsrs/tests/fixtures/zod-project`, run in parallel against one
  shared `&'static TsrsProject`).
- `cargo clippy --workspace --all-targets -- -D warnings` → **passed** (10.2 s incremental).
  Note: `main` had two pre-existing unused imports in `crates/rusty-codegen/src/emit_expr.rs`
  (`is_non_serializable_type_name` and `type_contains_callback` from the slice 5/6 merges) that failed
  `clippy -D warnings`; those two unused import names were removed (zero behavior change, and covered
  by the passing `cargo test --workspace` run).
- `cargo test -p rusty-tsrs` → **passed** (11/11 tests in ~0.25–0.5 s).
- `cargo build --profile tsrs-opt -p rusty-tsrs` → **built cleanly in 45.37 s** from scratch (tsrs deps
  optimized at opt-level 3, `lto = false`, `codegen-units = 16`).
- Studio CLI runs (`exports --name Point --name Camera`, `type --exact-span` on `drawn.ts` `p.x` and
  `paint.ts` `paint.panel.fill`, `symbol` on imported `Point`) produced the resolved types and timings in
  §1. Studio's temporary `node_modules` symlink was removed after testing; `git status` in Studio is clean.

