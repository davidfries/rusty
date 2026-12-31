# Rusty Compiler — Session Handoff (Wave 7 / Wave 8 + tsrs Pivot)

Date: 2026-12-30
Repository: `/Users/dj/Programming/rusty` (branch `main`)
Workspace: `/Users/dj/Programming/rusty` (Rust edition 2024, toolchain `rustc 1.100.0`, Apple Silicon macOS)

---

## 1. TL;DR — where things stand

- **All Wave 7 and Wave 8 swarm work is merged into `main` and pushed to `origin`.**
- Default `parse_project` behavior on `main` uses the **legacy frontend type inference + all Wave 7/8 codegen and runtime fixes** because `tsrs` is now **opt-in (`RUSTY_TSRS=1`)**.
- With default settings (`RUSTY_TSRS` unset / opt-out), Studio full-crate `cargo check` produces **2,461 errors** (down from **~42,879** on the Wave 6 baseline — a **~94% reduction**), and `rusty port` completes in **~42 s** with 0 port errors (1,055 generated files).
- `tsrs` (Rust port of the TypeScript 7 type checker, crates `tsrs_*` **7.1.1**, Apache-2.0) is proven to work in-process and resolve real Zod `z.infer` types (`Point` → `{ x: number; y: number }`) in milliseconds. However, wiring `tsrs` into `parse_project` and enabling it by default **regressed Studio name resolution / typecheck times**. It is now disabled by default and left in the tree as tested, self-contained infrastructure with opt-in wiring (`RUSTY_TSRS=1`).
- All temporary git worktrees and their branches have been removed and deleted; all worktree `target/` caches were deleted. Build caches in the main checkout and `/tmp` were cleaned at the end of the session.

---

## 2. Recent commits on `main` (all pushed to `origin/main`)

Key commits (newest relevant first):

| Commit | What |
|---|---|
| `RUSTY_TSRS` default flip + this file | Default `tsrs` to opt-in (`RUSTY_TSRS=1` enables) so default Studio port matches the 2,461-error baseline; add `handoff.md`. |
| `1281411` | Wire `tsrs` Phase 1/2 into `parse_project` + fix `Map`/`Set` shim infinite recursion + switch pre-batching to summary API. |
| `5f8ca94` / `bb67c84` | Wave 8 slice 4: mechanical `emit_expr.rs` errors (E0608, E0618, E0615, E0069, E0728, arg count). |
| `f8df06c` / `dac57d8` | Wave 8 slice 5: runtime method/trait gaps (`JsValueExt` catch/then/finally, DOM append, `JsPromiseStub`, streams, etc.). |
| `521604d` / `85bce23` | Wave 8 slice 3: `emit_modules.rs` inline-struct imports, parameter-default symbol registration, ambiguous-type proximity. |
| `4a44bb4` / `07be6e5` | Wave 8 slice 6: `crates/rusty-tsrs/src/bridge.rs`, `bridge-types` CLI subcommand, `scripts/probe_studio.py`. |
| `891f52a` / `2a99ffa` | Wave 8 slice 2: `crates/rusty-frontend/src/tsrs_expr.rs` (`TsrsExprContext`). |
| `1db1d37` | Wave 8 slice 1: `crates/rusty-frontend/src/tsrs_types.rs` (`TsrsTypeIndex`). |
| `2be2ee3` / `b2b631f` | Wave 7 `tsrs` spike (`crates/rusty-tsrs`, `docs/TSRS_INTEGRATION.md`, `[profile.tsrs-opt]`). |
| `2ae1b8d` / `ea98210` | Wave 7 slice 2: Value property access, `Object.*` helpers, `RefHandle` assignments, HashMap `.size`, etc. |
| `3dd25fe` / `7f528d2` | Wave 7 slice 4: Value/HashMap iteration, spread, `.delete`/`.has`, await skipping on non-futures. |
| `6c24024` / `7e88bed` | Wave 7 slice 6: centralized `coerce_emitted_to_expected`, conditional/nullish unification, `JsSet` Vec-backed, numeric bounds. |
| `c2f4cba` / `096bf5d` | Wave 7 slice 5: transitive derive/serde trait capability analyzer, runtime derives, `JsSet` serde. |
| `1546fef` | Wave 7 slice 1: runtime `JsValueExt`, `JsMapExt`, `JsArrayExt`, `RefHandle::as_mut`/`RefMut`. |
| `ee0ddec` | Wave 4–6 base before Wave 7. |

---

## 3. Measured Studio error numbers (full-crate `cargo check`, no shard stubs)

**Methodology note:** earlier Wave 6 per-shard probe numbers (e.g. E0308 14,684, total 35,993, or phantom `Layer.clone` failures) used shard stubs and are not directly comparable to full-crate `cargo check`. Full-crate `cargo check --message-format=json` on Studio (`port /Users/dj/Programming/studio`) gives the clean baseline below.

Reference Studio source: `/Users/dj/Programming/studio` (entry `frontend/src/app/App.tsx`, tsconfig `frontend/tsconfig.json`).
Note: Studio's checkout **does not have `node_modules` installed** by default. Without `node_modules`, `z.infer` resolves to `any` in `tsrs` (and `tsrs` handles that via fallback).

### Controlled comparison on `main` @ `1281411` (same binary, same runtime/codegen, shared Cargo target dir)

| Configuration | Port time | Full-crate `cargo check` | Total errors |
|---|---:|---|---:|
| `RUSTY_TSRS=0` (legacy inference + Wave 8 fixes — same as new default) | **42 s** | Completed cleanly within timeout | **2,461** |
| `RUSTY_TSRS_TYPES=0` (`tsrs` Phase 2 expr inference only) | 60 s | Did **not** complete: `rustc` killed with SIGKILL (`-9`) at ~243 s without emitting diagnostic rows; `probe_studio.py` reported `exit=-9` and 0 rows. **Do not interpret 0 rows as 0 errors.** | Incomplete |
| Both `tsrs` phases on (former default) | 100 s | Timed out at 540 s with 876 early name-resolution errors emitted (819 E0425 + 3 E0422), typecheck never finished | Incomplete |

Baseline (`RUSTY_TSRS=0`) error breakdown (2,461 total):
- `E0308` 876 (mismatched types)
- `E0425` 624 (cannot find value/function/type in scope)
- `E0599` 320 (no method found)
- `E0609` 258 (no field found)
- `E0277` 122 (trait bound not satisfied)
- `E0608` 97 (cannot index into typed struct values — variables inferred `Value` while Rust binding is struct)
- `E0061` 36, `E0057` 18, `E0369` 16, `E0271` 15, `E0560` 13
- `E0618` 8, `E0070` 7, `E0615` 7, `E0267` 6, `E0282` 6, `E0593` 6, `E0610` 6
- `E0728` 4, `E0422` 3, `E0605` 3, `E0069` 2, and ~11 singleton codes.

Saved baseline rows (if still present in `/private/tmp`):
- `/private/tmp/probe-w8-base.json` (rows `[[module, code, message, file, line], ...]`)
- `/private/tmp/studio-probe-wave7-merged.json` (Wave 7 merged baseline: 3,100 errors)

---

## 4. `tsrs` infrastructure — what exists and how it works

### Crate & dependencies
- `crates/rusty-tsrs` (lib `rusty_tsrs`, binary `rusty-tsrs`).
- Uses crates.io `tsrs_* = "7.1.1"` (do **not** bump to git `main`, which is 7.1.2-dev targeting Rust 1.101 and has private internals).
- Links in-process via `tsrs_api::Session` + `Session::handle_request` (`binary_responses = false`) and `tsrs_vfs::bundled::wrap_fs(osvfs::fs())` (bundled TypeScript `lib.*.d.ts` built in — no `typescript` npm install needed for standard libs). `zod` / React types **do** require `node_modules` for module resolution.
- Public `TsrsProject` API (in `crates/rusty-tsrs/src/lib.rs`):
  - `open(ProjectOptions)` / `open_tsconfig` / `for_tsconfig`
  - `type_from_type_node_at_span`, `type_at_span`, **`type_at_span_with_budget(file, s, e, max_nodes, max_depth)`** (added during handoff — per-call depth budget via `DescribeContext::with_budget_and_depth`)
  - `types_at_spans` / `types_at_byte_offsets` (**full structural expansion — slow on large Zod/member spans**)
  - **`type_summaries_at_spans`** (**fast** — use this for bulk pre-batching)
  - `module_export`, `module_exports`, `symbol_at_byte_offset`, `index_named_types_in_files`, `to_type_ir`, `to_type_def`, `semantic_diagnostics`
- `crates/rusty-tsrs/src/bridge.rs` (`rusty_tsrs::bridge` re-exports):
  - `find_tsconfig`, `collect_decl_type_spans`, `named_decl_type`, `query_batch` (`FileTypeMap`), `normalize_named_type_ir`, `collect_decls_from_source`.
  - Note: `bridge::query_batch` uses full `types_at_spans` (500-span chunks) — it inherits full-expansion cost; prefer `type_summaries_at_spans` for high-volume queries.

### Measured `tsrs` performance (critical knowledge)
On Studio files with optimized build (`tsrs-opt` profile, or default `--release` — both `opt-level 3` deps):
- Project open (`frontend/tsconfig.json`, ~1,923 program files): **~70–90 ms**, ~315 MB RSS.
- `type_summaries_at_spans` (batch summary only — `TypeSummary { text, flags, kind, alias_name, symbol_name }`):
  - 225 spans: **1.3 ms**
  - 1,249 spans: **14.6 ms**
  - 5,495 spans: **27.6 ms**
  - 6,952 spans: **49.6 ms**
- `types_at_spans` (full `ResolvedType` expansion, default `max_depth=6, max_nodes=1500`):
  - `drawn.ts` (225 spans): **49 ms**
  - `paint.ts` (1,249 spans): **~8.7 s**
  - `banner-paint.ts` (5,495 spans): **~47 s**
  - So **never** use full `types_at_spans` in a file pre-batch loop; use `type_summaries_at_spans` + bounded lazy lookups (`type_at_span_with_budget`).
- `TsrsExprContext` current behavior (in `tsrs_expr.rs`):
  - `flush_pending` calls `query_summaries` (`type_summaries_at_spans` in 2,000-span chunks), caching only confident summary conversions (primitives, simple `T[]` arrays, simple `T | undefined` → `Option`, user `alias_name` via `is_user_named_reference`).
  - Lazy `expr_type_ir` cache misses do `type_at_span_with_budget(..., 80, 3)` capped by `lazy_budget` per file (default **120**, env `RUSTY_TSRS_LAZY_LIMIT`). Note: on pure Zod schema files (`lib/types.ts`) a single lazy `type_at_span` can still cost ~60 ms.
  - `TsrsExprContext::new` primes project-wide named-type registry once per snapshot (~660 ms first file).

### `tsrs` env flags on `main` (after default flip)
- `RUSTY_TSRS=1` — opt in to `tsrs` (Phase 1 + Phase 2) in `parse_project`.
- Default (unset, or `RUSTY_TSRS=0`) — **legacy lowering only** (no tsrs session opened, byte-for-byte previous behavior). This is the current recommended default.
- Secondary flags read when `RUSTY_TSRS=1`: `RUSTY_TSRS_TYPES=0` disables Phase 1 `TypeDef` replacement only; `RUSTY_TSRS_EXPR=0` disables Phase 2 expr context when Phase 1 didn't open a project.

### Why `tsrs` Phase 1 (`TypeDef` replacement) regressed Studio
When enabled (`RUSTY_TSRS=1` with Phase 1 on), `TsrsTypeIndex` replaced ~1,500 legacy `TypeDef`s with tsrs-derived `TypeDef`s:
1. Fields reference unmapped TS stdlib type names that codegen turns into bare Rust types that don't exist or aren't imported: `MapIterator` (56 errors), `SetIterator` (56), `Timeout` (51), `RegExpExecArray` (21), lowercase `any` (9), `RTCConfiguration` (4), etc.
2. Fields/params reference cross-module `Named("Point")`, `Named("Grid")`, `Named("Rect")` (46 `Point` errors alone) in modules that don't have a `use crate::modules::...::Point` import. `emit_modules.rs` only imports type names known to its module import tables from `module.types`/`ctx.type_paths`, and tsrs fields introduced references not present in those tables.
3. Replacing `Alias` vs `Struct` shapes altered struct recursion / `boxed_fields` expectations and slowed rustc typechecking past 540 s.

**Fix requirements before enabling Phase 1 by default:**
- Filter/sanitize every `TypeDef` field `TypeIR::Named` produced by tsrs against: (a) runtime-shim allowlist mapped in `type_ir_to_rust_impl`, (b) known project types in `ctx.type_paths`/module types with correct module imports registered, or (c) inline it structurally / fall back to legacy `TypeDef` for that type. Never emit bare `MapIterator`/`SetIterator`/`Timeout`/`RegExpExecArray`/`any` named types — map or reject to legacy.
- Keep module `mod_types` and global `types` consistent, and make sure cross-module `Named` types have imports in `emit_modules.rs` (or use fully qualified paths in field types — codegen `type_ir_to_rust_in_ctx` handles some via `ctx.type_paths`, but only when `type_paths` is populated for every referenced `Named`).
- Keep budgets small enough that rustc typechecking stays fast; test with the full-crate probe script until `cargo check` finishes cleanly (<120 s) and beats 2,461 errors before changing default.

### Bugs fixed in `tsrs_types.rs` / `rusty-tsrs` during this session (do not regress!)
1. **Infinite shim self-loop stack overflow** (`PlateImageMap = Pick<MapLibre.Map, ...>`):
   - `any_node` previously cloned the whole `ResolvedType` and `clear_structural_payload` cleared `symbol_name` **but not `alias_name`**, leaving an `Any` node still named `"Map"`. `shim_action` didn't check `kind`, matched `alias_name` again, and emitted another child recursively forever (overflowed even a 256 MB stack).
   - Fix: `shim_action` returns `None` for `Any`/`Unknown`/`Never`; `clear_structural_payload` clears `alias_name` too; `any_node` constructs a fresh `ResolvedType::shallow("any", TypeKind::Any, 1, 0)` (made `ResolvedType::shallow` `pub`).
   - `rewrite_for_shim` `ShimAction::Named` must call `clear_structural_payload` **before** setting `kind`/`text`/`alias_name` (cleared `JsDate` otherwise).
2. Phase 1 `TsrsTypeIndex::try_open` uses `max_depth: 4, max_nodes_per_type: 800, max_properties: 64` — earlier 200-node budget starved `Date`/`Set` expansion before later fields like `Map` were reached, turning them into shallow cutoff nodes missing `symbol_name` (caused `lookup: Map` → `Any` test failure).
3. `TsrsExprContext` `TsrsTypeContext` are single-threaded (`RefCell` caches, `!Sync`). `parse_project` runs single-threaded and constructs one `TsrsExprContext` per file via `FileImports`.

---

## 5. How to reproduce / measure Studio

```bash
cd /Users/dj/Programming/rusty

# 1. Tests & clippy (all clean on main)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# 2. Build release CLI (release uses opt-level 3 for tsrs deps too)
cargo build --release -p rusty-cli

# Default port (tsrs opt-in OFF):
./target/release/rusty port /Users/dj/Programming/studio -o /tmp/studio-port-default
cd /tmp/studio-port-default && cargo check --message-format=json --quiet -j 4

# Using the repo's probe helper (deduplicates rows, writes [module, code, msg, file, line] JSON):
python3 scripts/probe_studio.py \
  --crate /tmp/studio-port-default \
  --target-dir /tmp/w8-shared-target \
  --out /tmp/probe-default.json \
  --timeout 300

# Opt-in tsrs port (for further integration work):
# zod + react types live in /tmp/studio-deps/node_modules (installed during the spike:
# zod@3.24.2 react@19.1.1 react-dom@19.1.1 vite@6.4.1 @types/react @types/react-dom @types/node)
# If that dir is gone, recreate with:
#   mkdir -p /tmp/studio-deps && cd /tmp/studio-deps && npm init -y && \
#   npm install zod@3.24.2 react@19.1.1 react-dom@19.1.1 vite@6.4.1 @types/react@19.1.10 @types/react-dom@19.1.9 @types/node@22.18.0
ln -s /tmp/studio-deps/node_modules /Users/dj/Programming/studio/frontend/node_modules
RUSTY_TSRS=1 ./target/release/rusty port /Users/dj/Programming/studio -o /tmp/studio-port-tsrs
unlink /Users/dj/Programming/studio/frontend/node_modules   # ALWAYS remove symlink afterwards!
git -C /Users/dj/Programming/studio status --short          # verify clean
```

**Important guardrails for future agents:**
- Never leave symlinks, `node_modules`, or edits inside `/Users/dj/Programming/studio`.
- Never write unbounded full-expansion `types_at_spans` outputs to JSON files or `json.load` multi-GB files. Always wrap external runs in `/opt/homebrew/bin/timeout` and cap `-j 4` (`CARGO_BUILD_JOBS=4`) on parallel builds.
- To run small tsrs tests on Studio-scale tsconfig in a standalone test harness, use `cargo build --profile tsrs-opt -p rusty-tsrs` (or `--release`). Default `opt-level 0` checker runs on huge files are slow.

---

## 6. Remaining non-tsrs Studio error work (baseline 2,461 errors)

These were isolated by Wave 8 agents and are independent of `tsrs` (highest-value targets next):

1. **E0425 (624)** — remaining patterns from Agent 3's analysis:
   - **Object-rest destructuring dropped in lowering:** `rusty_ir` has no `RestElement` node (`{ ...props }` / `{ a, ...others }`) — `props` (24 baseline), `others` (11). Needs IR support or synthesis in `lower_expr.rs`/`lower_component.rs` + `emit_expr.rs`. Also `rest` identifier can mis-resolve to `const_rest()`.
   - **Param-position destructuring with defaults lost:** `ParamIR` has no pattern field; `HailSection({ compact = false } = {})` lowers to `pub fn hail_section(cx)` with bare `compact` referenced inside (`enabled`, `full`, `clock`, `settings` similarly). Fix in `lower_component.rs`/`lower_expr.rs` param lowering by emitting a `ParamIR` for the object param + destructuring `StmtIR`s into body (like `desugar_binding_pattern` already does for locals).
   - **Bare React hook calls:** `use_ref` (14), `use_state` (11), `use_effect` (4) emitted as bare functions instead of `cx.use_ref(...)` / `cx.use_state(...)` (runtime `hooks.rs` has `cx.use_ref`/`cx.use_state`).
   - **Unmapped externals:** `idb-keyval` `set`/`get`/`del`, JSON default-import `catalog` (11).
   - **Builtin namespace case:** `Math` -> `math`, `Float32Array` -> `float32_array`, `devicePixelRatio`, `console`, `createImageBitmap` falling through to `var_ident` ident fallback in `emit_expr.rs`.
   - Fold/reduce index param dropped (`i`, 8), event param leakage across split closures (`e`, 16), function-declaration hoisting (`stop`, 7).
   - Caution from Agent 3: local arrow named `field` mis-routed to `shader_gallery::weather::field` (scope resolution in `emit_expr.rs`) — some sites compile while calling the wrong function.

2. **E0308 (876)** — callback tuple-vs-unwrapped arity (`Callback<Tile>` vs `Callback<Tile, Value>`), `Option` wrap mismatches, un-awaited async helper calls in api.rs, inline struct field mismatches (`InlineFramesFpsHfa8a` sibling structs), `Value` vs typed store values.

3. **E0599 (320)** — domain methods on `Value`-typed Zustand stores/handles (`.get`, `.json`, `.commit`, `.set_enabled`, `.dispose`), multi-arity variadic JS methods on runtime DOM types (`append(a, b)` → Rust `append` takes 1 arg → E0061 wall; emit chained calls or tuple helpers), `then(ok, err)` two-callback form on `JsPromiseStub`/`Value`.

4. **E0608 (97) & E0609 (258)** — `infer_expr_type` / binding types disagreeing with actual Rust binding type (binding typed `Value` while variable is a struct or vice versa). Much of this shrinks naturally once local/param binding types are accurate.

---

## 7. Cleanup status

Done at session end:
- All temporary git worktrees (`rusty-w7-*`, `rusty-w8-s*`) removed; merged branches deleted. `git worktree list` shows only `/Users/dj/Programming/rusty`.
- Leftover `wave7/slice3` branch (from the cancelled, obsolete hand-rolled `z.infer` inference slice) — check `git branch --list 'wave7/*'` and `git branch -D wave7/slice3` if still present.
- All worktree `target/` caches deleted.
- Main repo `/Users/dj/Programming/rusty/target` and `/tmp` Cargo target caches cleaned (see `df -h` — disk had ~177 GB free before final cleanup).

To manually reclaim more disk later if needed:
```bash
cd /Users/dj/Programming/rusty && cargo clean
rm -rf /tmp/w8-shared-target /tmp/studio-w8-base /tmp/studio-w8-tsrs /tmp/studio-w8-expr-only
rm -rf /tmp/studio-rusty-* /tmp/studio-tsrs-* /tmp/studio_tsrs_outputs /tmp/tsrs-bench /tmp/tsrs-proj /tmp/tsrs-stub-proj
```
Keep `/tmp/studio-deps` (small npm `node_modules` with `zod` + react types) if continuing `tsrs` work; it can be deleted too if not needed and recreated with the `npm install` command above.
