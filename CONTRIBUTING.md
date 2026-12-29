# Contributing to Rusty

Thank you for your interest in contributing to **Rusty**!

## Development Setup

1. Install a recent Rust toolchain (`rustup`).
2. Run the full workspace checks:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

3. Try porting the included example apps:

```bash
cargo run -p rusty-cli -- check examples/todo-dashboard
cargo run -p rusty-cli -- port examples/todo-dashboard -o /tmp/todo-native
cargo run -p rusty-cli -- check examples/gpu-studio
cargo run -p rusty-cli -- port examples/gpu-studio -o /tmp/gpu-native
```

## Workspace Structure

- `crates/rusty-style` — CSS, Tailwind CSS, and inline React style model & parser
- `crates/rusty-ir` — Typed Intermediate Representation, GPU IR, and diagnostics
- `crates/rusty-frontend` — `oxc_parser`-based React + TypeScript + WGSL frontend
- `crates/rusty-codegen` — Standalone native Rust crate generator
- `crates/rusty-runtime` — Cross-platform native UI + `wgpu` 3D/WGSL runtime
- `crates/rusty-cli` — `rusty` developer CLI (`check`, `port`, `build`, `run`, `init`)

## Pull Requests

- Keep PRs focused and include unit/integration tests for new React, TypeScript, CSS/Tailwind, or GPU/WGSL features.
- Ensure `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` pass cleanly.
