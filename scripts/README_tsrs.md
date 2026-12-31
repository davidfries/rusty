# tsrs tooling quick reference (`rusty-tsrs` + Studio probe)

Everything here runs fully offline against a `tsconfig.json` project — no Node process, no network,
no `node_modules`. For repo-internal details of the tsrs integration see
[`docs/TSRS_INTEGRATION.md`](../docs/TSRS_INTEGRATION.md).

## Safety rules (learned from Wave 7 spikes — follow them)

- **Never** run stress benchmarks or write multi-GB JSON. Keep any generated file < 10 MB.
- Wrap external binary runs in a timeout (`timeout 60 ...` via Homebrew coreutils on macOS, or the
  built-in watchdogs in `probe_studio.py` / `tests/bridge_tests.rs`).
- For real Studio-scale queries always use the optimized profile:
  `cargo build --profile tsrs-opt -p rusty-tsrs` → `target/tsrs-opt/rusty-tsrs`. Never run large
  batches at `opt-level 0` (dev profile takes ~10× longer to open Studio's program).
- Do not leave symlinks, files, or `node_modules` inside `/Users/dj/Programming/studio`; finish with
  `git -C /Users/dj/Programming/studio status --short` empty. Tests use the bundled offline fixture
  `crates/rusty-tsrs/tests/fixtures/zod-project` (tsconfig `paths` → local zod stub).

## `rusty-tsrs` CLI

Global flags before the subcommand: `--tsconfig <path>` (required), `--cwd <dir>`,
`--max-depth <n>`. Subcommands:

| Subcommand | Purpose |
| --- | --- |
| `type` | Resolved type at `--byte` / `--line --col` / `--find [--sub] [--skip] [--limit]`, optionally over `--span s:e` (`--exact-span`) or as a TS type node (`--type-node`, e.g. `z.infer<...>`). |
| `symbol` | Symbol/import-alias resolution at positions/same selectors as `type`. |
| `exports` | Module exports (`--file f.ts`, repeatable `--name N`, optional `--expand-all`). |
| `batch` | Batch span/position queries from JSON stdin or `--input`. |
| `bridge-types` | Compact single-line JSON bridge summary for frontend pipelines (below). |

### `bridge-types`

```sh
cargo run -p rusty-tsrs --profile tsrs-opt -- \
  --tsconfig crates/rusty-tsrs/tests/fixtures/zod-project/tsconfig.json \
  bridge-types \
  --files src/lib/types.ts,src/features/check/paint.ts \
  --spans-file spans.json          # optional; JSON array of [start,end] UTF-8 byte pairs
```

Output (compact JSON): per file —
- `declarations`: every top-level `type X = ...` / `interface X {}` (incl. exported forms) with
  `(name, exported, span, resolvedVia, typeIr, def)`. Alias annotation spans resolve via
  `getTypeFromTypeNode` (`resolvedVia: "typeNode"`); interfaces fall back to module-export symbol
  lookup (`resolvedVia: "moduleExport"`) — the uniform path for interfaces since their identifier
  span has no type node.
- `spanMap`: batched expression-span types via `bridge::query_batch` (chunks of 500 spans; entries
  dropped when not an exact AST match or lowered to `Any`/`JsonValue` so callers can fall back).

Bounds: > 20,000 spans in `--spans-file` → clear error; declaration rows capped at 1024/file and
printed span-map entries at 2000/file (both flagged `truncated`); refuses spans files > 16 MB.

### Rust API (`rusty_tsrs::bridge`)

- `find_tsconfig(project_dir) -> Option<PathBuf>` — root → `frontend/` → bounded depth-3 walk
  (skips `node_modules`/`target`/`.git`), preferring configs covering the most `.ts`/`.tsx` sources.
- `collect_decl_type_spans(&oxc Program) -> Vec<(String, bool, u32, u32)>` — declaration name,
  exported flag, byte span (annotation span for aliases; identifier span for interfaces — use
  `named_decl_type` for those).
- `named_decl_type(project, file, name, exported) -> Result<Option<(TypeIR, TypeDef)>>`.
- `query_batch(project, file, spans) -> Result<FileTypeMap>` with `FileTypeMap::get(start, end)`.
- `normalize_named_type_ir(name, &TypeIR) -> TypeIR` — folds spelling variants to the canonical
  `Named(<PascalCase name>)` used by `to_type_def`.

## `scripts/probe_studio.py`

Read-only cargo-check prober for any crate directory:

```sh
python3 scripts/probe_studio.py \
  --crate /Users/dj/Programming/studio/crates/rusty-codegen \
  --out /tmp/probe_rows.json \
  --timeout 240 \
  --target-dir /tmp/rusty-probe-target    # optional; keeps the crate tree untouched
```

- Runs `cargo check --message-format=json --quiet` with `cwd=<crate>` in its own process group;
  on timeout kills the whole group (`os.killpg`, SIGKILL) and still returns the rows collected so
  far (warning on stderr, `truncated=true` line printed).
- Parses compiler-message JSON rows only (`level == "error"`); malformed/non-JSON lines are
  skipped gracefully. Deduplicates by `(code, message, file, line)`; derives module labels from
  `src/modules/...` paths when present.
- Writes `[[module, code, message, file, line], ...]` atomically to `--out` and prints counts per
  error code (`E0308`, `E0425`, `E0599`, …). Exit 0 = ran (possibly partial), 2 = bad args.

Parser self-test without invoking cargo:

```sh
python3 - <<'EOF'
import json, sys
sys.path.insert(0, "scripts")
from probe_studio import extract_error_rows, dedupe_rows, parse_line
line = json.dumps({
    "reason": "compiler-message",
    "$message": {"message": {
        "level": "error",
        "code": {"code": "E0308"},
        "message": "mismatched types",
        "rendered": "error[E0308]: mismatched types\n  --> crates/x/src/modules/mod.rs:3:5\n   |\n",
    }}})
rows, was_json = parse_line(line, "/crate")
assert was_json and rows == [["src/modules/mod.rs", "E0308", "mismatched types",
                             "crates/x/src/modules/mod.rs", 3]], rows
assert parse_line("not json", "/crate") == ([], False)
print("parser ok")
EOF
```
