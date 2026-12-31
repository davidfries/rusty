mod emit_component;
mod emit_expr;
mod emit_modules;
mod emit_style;
mod emit_types;
mod emit_view;
mod report;
mod util;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusty_ir::{AppIR, ShaderAssetIR};

pub use emit_style::{emit_style_expr, emit_styles_rs};

use emit_component::{emit_component_file, emit_components_mod, emit_contexts_rs, emit_helpers_rs};
use emit_expr::CodegenCtx;
use emit_modules::generate_module_files;
use emit_style::{emit_styles_json, emit_styles_rs_from_asset};
use emit_types::emit_types_rs;
use report::emit_porting_report;
use util::{
    component_fn_name, crate_ident, escape_rust_string, rust_raw_string, sanitize_crate_name,
    type_ident,
};

/// Options controlling standalone native Rust project generation.
#[derive(Debug, Clone)]
pub struct CodegenOptions {
    pub runtime_path: Option<PathBuf>,
    pub runtime_version: Option<String>,
    pub window_width: u32,
    pub window_height: u32,
}

impl Default for CodegenOptions {
    fn default() -> Self {
        Self {
            runtime_path: None,
            runtime_version: None,
            window_width: 1100,
            window_height: 760,
        }
    }
}

/// A single generated source or configuration file inside a ported Rust project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedFile {
    pub relative_path: String,
    pub content: String,
}

/// Complete set of generated files for a standalone native Rust application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedProject {
    pub files: Vec<GeneratedFile>,
    pub binary_files: Vec<(String, Vec<u8>)>,
}

impl GeneratedProject {
    /// Write all generated files under `out_dir`, creating parent directories as needed,
    /// skipping unchanged files to preserve mtimes, and pruning stale component `.rs` files.
    pub fn write_to_dir(&self, out_dir: &Path) -> anyhow::Result<()> {
        for file in &self.files {
            let dest = out_dir.join(&file.relative_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating directory {}", parent.display()))?;
            }
            let should_write = match fs::read(&dest) {
                Ok(existing) => existing != file.content.as_bytes(),
                Err(_) => true,
            };
            if should_write {
                fs::write(&dest, &file.content)
                    .with_context(|| format!("writing {}", dest.display()))?;
            }
        }

        for (rel_path, bytes) in &self.binary_files {
            let dest = out_dir.join(rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating directory {}", parent.display()))?;
            }
            let should_write = match fs::read(&dest) {
                Ok(existing) => existing != *bytes,
                Err(_) => true,
            };
            if should_write {
                fs::write(&dest, bytes).with_context(|| format!("writing {}", dest.display()))?;
            }
        }

        let components_dir = out_dir.join("src/components");
        if components_dir.is_dir() {
            let keep: HashSet<&str> = self
                .files
                .iter()
                .filter_map(|f| {
                    let path = Path::new(&f.relative_path);
                    if path.parent() == Some(Path::new("src/components")) {
                        path.file_name()?.to_str()
                    } else {
                        None
                    }
                })
                .collect();
            for entry in fs::read_dir(&components_dir)
                .with_context(|| format!("reading directory {}", components_dir.display()))?
            {
                let entry = entry
                    .with_context(|| format!("reading entry in {}", components_dir.display()))?;
                let path = entry.path();
                if path.is_file()
                    && path.extension().and_then(|e| e.to_str()) == Some("rs")
                    && path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|name| !keep.contains(name))
                {
                    fs::remove_file(&path)
                        .with_context(|| format!("removing stale file {}", path.display()))?;
                }
            }
            if keep.is_empty()
                && fs::read_dir(&components_dir)
                    .with_context(|| format!("reading directory {}", components_dir.display()))?
                    .next()
                    .is_none()
            {
                fs::remove_dir(&components_dir).with_context(|| {
                    format!("removing empty directory {}", components_dir.display())
                })?;
            }
        }

        let modules_dir = out_dir.join("src/modules");
        if modules_dir.is_dir() {
            let keep_modules: HashSet<PathBuf> = self
                .files
                .iter()
                .filter_map(|f| {
                    let path = Path::new(&f.relative_path);
                    path.strip_prefix("src/modules").ok().map(Path::to_path_buf)
                })
                .collect();
            prune_dir_rs(&modules_dir, Path::new(""), &keep_modules)?;
            if keep_modules.is_empty()
                && fs::read_dir(&modules_dir)
                    .with_context(|| format!("reading directory {}", modules_dir.display()))?
                    .next()
                    .is_none()
            {
                fs::remove_dir(&modules_dir).with_context(|| {
                    format!("removing empty directory {}", modules_dir.display())
                })?;
            }
        }

        let keep_src: HashSet<&str> = self
            .files
            .iter()
            .filter_map(|f| {
                let path = Path::new(&f.relative_path);
                if path.parent() == Some(Path::new("src")) {
                    path.file_name()?.to_str()
                } else {
                    None
                }
            })
            .collect();
        for optional_src in ["shaders.rs", "helpers.rs", "contexts.rs"] {
            if !keep_src.contains(optional_src) {
                let stale = out_dir.join("src").join(optional_src);
                if stale.is_file() {
                    fs::remove_file(&stale)
                        .with_context(|| format!("removing stale file {}", stale.display()))?;
                }
            }
        }

        let has_stylesheet_json = self
            .files
            .iter()
            .any(|f| Path::new(&f.relative_path) == Path::new("assets/stylesheet.json"));
        if !has_stylesheet_json {
            let stale_sheet = out_dir.join("assets/stylesheet.json");
            if stale_sheet.is_file() {
                fs::remove_file(&stale_sheet)
                    .with_context(|| format!("removing stale file {}", stale_sheet.display()))?;
            }
        }
        Ok(())
    }
}

fn prune_dir_rs(dir: &Path, rel_dir: &Path, keep: &HashSet<PathBuf>) -> anyhow::Result<()> {
    for entry in
        fs::read_dir(dir).with_context(|| format!("reading directory {}", dir.display()))?
    {
        let entry = entry.with_context(|| format!("reading entry in {}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name();
        let rel_path = rel_dir.join(&name);
        if path.is_dir() {
            prune_dir_rs(&path, &rel_path, keep)?;
            if fs::read_dir(&path)
                .with_context(|| format!("reading directory {}", path.display()))?
                .next()
                .is_none()
            {
                fs::remove_dir(&path)
                    .with_context(|| format!("removing empty directory {}", path.display()))?;
            }
        } else if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("rs")
            && !keep.contains(&rel_path)
        {
            fs::remove_file(&path)
                .with_context(|| format!("removing stale file {}", path.display()))?;
        }
    }
    Ok(())
}

/// Generate a standalone native Rust crate targeting `rusty-runtime` from an [`AppIR`].
pub fn generate_project(app: &AppIR, opts: &CodegenOptions) -> anyhow::Result<GeneratedProject> {
    let crate_name = sanitize_crate_name(&app.name);
    let crate_id = crate_ident(&crate_name);

    let styles_json = emit_styles_json(&app.stylesheet)?;
    let has_styles_asset = styles_json.is_some();

    let mut files = vec![GeneratedFile {
        relative_path: "Cargo.toml".to_string(),
        content: emit_cargo_toml(&crate_name, opts),
    }];

    if let Some(json) = styles_json {
        files.push(GeneratedFile {
            relative_path: "assets/stylesheet.json".to_string(),
            content: json,
        });
    }
    files.push(GeneratedFile {
        relative_path: "src/styles.rs".to_string(),
        content: emit_styles_rs_from_asset(has_styles_asset),
    });

    if !app.shaders.is_empty() {
        files.push(GeneratedFile {
            relative_path: "src/shaders.rs".to_string(),
            content: emit_shaders_rs(&app.shaders),
        });
    }

    if app.modules.is_empty() {
        let ctx = CodegenCtx::from_app(app);
        files.push(GeneratedFile {
            relative_path: "src/types.rs".to_string(),
            content: emit_types_rs(app, &ctx),
        });
        files.push(GeneratedFile {
            relative_path: "src/components/mod.rs".to_string(),
            content: emit_components_mod(app),
        });
        if !app.helpers.is_empty() {
            files.push(GeneratedFile {
                relative_path: "src/helpers.rs".to_string(),
                content: emit_helpers_rs(app, &ctx),
            });
        }
        if !app.contexts.is_empty() {
            files.push(GeneratedFile {
                relative_path: "src/contexts.rs".to_string(),
                content: emit_contexts_rs(app, &ctx),
            });
        }
        for comp in &app.components {
            let fn_name = component_fn_name(&comp.name);
            files.push(GeneratedFile {
                relative_path: format!("src/components/{fn_name}.rs"),
                content: emit_component_file(comp, &ctx),
            });
        }
        files.push(GeneratedFile {
            relative_path: "src/lib.rs".to_string(),
            content: emit_lib_rs(app, &ctx, opts),
        });
    } else {
        let root_call = generate_module_files(app, &mut files);
        files.push(GeneratedFile {
            relative_path: "src/lib.rs".to_string(),
            content: emit_lib_rs_module_mode(app, &root_call, opts),
        });
    }

    files.push(GeneratedFile {
        relative_path: "src/main.rs".to_string(),
        content: emit_main_rs(&crate_id),
    });
    files.push(GeneratedFile {
        relative_path: "PORTING_REPORT.md".to_string(),
        content: emit_porting_report(app),
    });

    let mut binary_files = Vec::with_capacity(app.assets.len());
    for asset in &app.assets {
        let bytes = fs::read(&asset.source_path)
            .with_context(|| format!("reading asset {}", asset.source_path))?;
        binary_files.push((asset.relative_dest.clone(), bytes));
    }

    Ok(GeneratedProject {
        files,
        binary_files,
    })
}

fn emit_cargo_toml(crate_name: &str, opts: &CodegenOptions) -> String {
    let runtime_dep = if let Some(path) = &opts.runtime_path {
        let escaped = escape_rust_string(&path.to_string_lossy());
        format!("rusty-runtime = {{ path = \"{escaped}\" }}")
    } else {
        let version = opts.runtime_version.as_deref().unwrap_or("0.1.0");
        format!("rusty-runtime = \"{}\"", escape_rust_string(version))
    };

    format!(
        "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{runtime_dep}\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\nanyhow = \"1\"\n"
    )
}

fn emit_lib_rs(app: &AppIR, ctx: &CodegenCtx, opts: &CodegenOptions) -> String {
    let title = escape_rust_string(&app.title);
    let root_call = match ctx.component_sigs.get(&app.root_component) {
        Some(sig) => match &sig.props_struct_name {
            None if sig.has_props_alias => {
                format!(
                    "crate::components::{}(cx, serde_json::Value::Null)",
                    sig.fn_name
                )
            }
            None => format!("crate::components::{}(cx)", sig.fn_name),
            Some(props_name) => {
                let has_cb = ctx.callback_types.contains(props_name)
                    || sig
                        .props
                        .iter()
                        .any(|p| matches!(p.ty, rusty_ir::TypeIR::Callback { .. }));
                if has_cb {
                    "escape_hatch(\"RootComponent\", \"Root component requires callback props\")"
                        .to_string()
                } else {
                    format!(
                        "crate::components::{}(cx, {props_name}::default())",
                        sig.fn_name
                    )
                }
            }
        },
        None => "empty()".to_string(),
    };

    let shaders_mod = if app.shaders.is_empty() {
        ""
    } else {
        "pub mod shaders;\n"
    };
    let helpers_mod = if app.helpers.is_empty() {
        ""
    } else {
        "pub mod helpers;\n"
    };
    let contexts_mod = if app.contexts.is_empty() {
        ""
    } else {
        "pub mod contexts;\n"
    };

    format!(
        "#![allow(dead_code, unused_imports, unused_mut, unused_parens, unused_variables)]\n\npub mod components;\n{contexts_mod}{helpers_mod}{shaders_mod}pub mod styles;\npub mod types;\n\nuse rusty_runtime::prelude::*;\n\npub fn build_app_config() -> AppConfig {{\n    AppConfig {{\n        title: \"{title}\".to_string(),\n        width: {},\n        height: {},\n        stylesheet: styles::app_stylesheet(),\n    }}\n}}\n\npub fn root_view(cx: &mut Cx) -> VNode {{\n    {root_call}\n}}\n",
        opts.window_width, opts.window_height
    )
}

fn emit_lib_rs_module_mode(app: &AppIR, root_call: &str, opts: &CodegenOptions) -> String {
    let title = escape_rust_string(&app.title);
    let shaders_mod = if app.shaders.is_empty() {
        ""
    } else {
        "pub mod shaders;\n"
    };
    format!(
        "#![allow(dead_code, unused_imports, unused_mut, unused_parens, unused_variables)]\n\npub mod modules;\n{shaders_mod}pub mod styles;\npub mod types;\n\nuse rusty_runtime::prelude::*;\n\npub fn build_app_config() -> AppConfig {{\n    AppConfig {{\n        title: \"{title}\".to_string(),\n        width: {},\n        height: {},\n        stylesheet: styles::app_stylesheet(),\n    }}\n}}\n\npub fn root_view(cx: &mut Cx) -> VNode {{\n    {root_call}\n}}\n",
        opts.window_width, opts.window_height
    )
}

fn emit_shaders_rs(shaders: &[ShaderAssetIR]) -> String {
    let mut out = String::new();
    for shader in shaders {
        let const_name = type_ident(&shader.const_name);
        let raw = rust_raw_string(&shader.wgsl);
        let name = shader.name.replace(['\r', '\n'], " ");
        let source = shader.source_file.replace(['\r', '\n'], " ");
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!(
            "/// Bundled WGSL shader `{name}` from `{source}`.\npub const {const_name}: &str = {raw};\n"
        ));
    }
    out
}

fn emit_main_rs(crate_id: &str) -> String {
    format!(
        "fn main() -> anyhow::Result<()> {{\n    rusty_runtime::launch_app({crate_id}::build_app_config(), {crate_id}::root_view)\n}}\n"
    )
}
