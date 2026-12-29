use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use rusty_codegen::{CodegenOptions, generate_project};
use rusty_frontend::parse_project;
use rusty_ir::PortabilityReport;

use crate::format::{
    Palette, format_init_summary, format_port_summary_inner, format_portability_report,
};
use crate::scaffold::scaffold_project;

/// Options for `rusty check`.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub input: PathBuf,
    pub json: bool,
    pub strict: bool,
}

/// Outcome returned by [`run_check`].
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub report: PortabilityReport,
    pub failed: bool,
}

/// Options for `rusty port`.
#[derive(Debug, Clone)]
pub struct PortOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub runtime_path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub dump_ir: Option<PathBuf>,
}

/// Outcome returned by [`run_port`].
#[derive(Debug, Clone)]
pub struct PortOutcome {
    pub report: PortabilityReport,
    pub generated_files: Vec<String>,
    pub runtime_path: Option<PathBuf>,
}

/// Options shared by `rusty build` and `rusty run`.
#[derive(Debug, Clone)]
pub struct CargoOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub release: bool,
    pub offline: bool,
    pub runtime_path: Option<PathBuf>,
}

/// Options for `rusty init`.
#[derive(Debug, Clone)]
pub struct InitOptions {
    pub dir: PathBuf,
    pub name: Option<String>,
}

/// Resolve `--runtime-path` or auto-detect the workspace `crates/rusty-runtime` crate.
pub fn resolve_runtime_path(explicit: Option<&Path>) -> Result<Option<PathBuf>> {
    if let Some(path) = explicit {
        let canonical = fs::canonicalize(path)
            .with_context(|| format!("resolving --runtime-path {}", path.display()))?;
        return Ok(Some(canonical));
    }

    let candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|crates_dir| crates_dir.join("rusty-runtime"));

    if let Some(path) = candidate.filter(|p| p.is_dir()) {
        return Ok(Some(fs::canonicalize(&path).unwrap_or(path)));
    }

    Ok(None)
}

/// Parse a project and compute its [`PortabilityReport`] without writing output.
pub fn run_check(opts: &CheckOptions) -> Result<CheckOutcome> {
    let app = parse_project(&opts.input)
        .with_context(|| format!("parsing project at {}", opts.input.display()))?;
    let report = app.portability_report();
    let failed = app.has_errors() || (opts.strict && report.warning_count > 0);
    Ok(CheckOutcome { report, failed })
}

/// Execute `rusty check` and print either JSON or a formatted report to stdout.
pub fn exec_check(opts: &CheckOptions) -> Result<bool> {
    let outcome = run_check(opts)?;
    if opts.json {
        let json = serde_json::to_string_pretty(&outcome.report)
            .context("serializing portability report as JSON")?;
        println!("{json}");
    } else {
        println!(
            "{}",
            format_portability_report(&outcome.report, Palette::auto_enabled())
        );
    }
    Ok(outcome.failed)
}

/// Parse a project, generate native Rust sources, write them to `opts.output`, and optionally dump IR.
pub fn run_port(opts: &PortOptions) -> Result<PortOutcome> {
    let app = parse_project(&opts.input)
        .with_context(|| format!("parsing project at {}", opts.input.display()))?;
    let runtime_path = resolve_runtime_path(opts.runtime_path.as_deref())?;

    let codegen_opts = CodegenOptions {
        runtime_path: runtime_path.clone(),
        runtime_version: None,
        window_width: opts.width,
        window_height: opts.height,
    };

    let project = generate_project(&app, &codegen_opts)
        .with_context(|| format!("generating Rust project for {}", app.name))?;
    project
        .write_to_dir(&opts.output)
        .with_context(|| format!("writing generated project to {}", opts.output.display()))?;

    if let Some(ir_path) = &opts.dump_ir {
        if let Some(parent) = ir_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating directory {}", parent.display()))?;
        }
        let ir_json = serde_json::to_string_pretty(&app).context("serializing AppIR as JSON")?;
        fs::write(ir_path, ir_json)
            .with_context(|| format!("writing IR dump to {}", ir_path.display()))?;
    }

    let report = app.portability_report();
    let generated_files = project.files.into_iter().map(|f| f.relative_path).collect();

    Ok(PortOutcome {
        report,
        generated_files,
        runtime_path,
    })
}

/// Execute `rusty port` and print a summary to stdout.
pub fn exec_port(opts: &PortOptions) -> Result<()> {
    exec_port_with_footer(opts, true)
}

fn exec_port_with_footer(opts: &PortOptions, show_next_steps: bool) -> Result<()> {
    let outcome = run_port(opts)?;
    println!(
        "{}",
        format_port_summary_inner(
            &outcome.report,
            outcome.generated_files.len(),
            &opts.output,
            opts.dump_ir.as_deref(),
            Palette::auto_enabled(),
            show_next_steps,
        )
    );
    Ok(())
}

/// Port the project to `opts.output` and invoke `cargo build` or `cargo run`.
pub fn exec_cargo(subcommand: &str, opts: &CargoOptions) -> Result<()> {
    let defaults = CodegenOptions::default();
    let port_opts = PortOptions {
        input: opts.input.clone(),
        output: opts.output.clone(),
        runtime_path: opts.runtime_path.clone(),
        width: defaults.window_width,
        height: defaults.window_height,
        dump_ir: None,
    };
    exec_port_with_footer(&port_opts, false)?;

    let cargo_bin = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo_bin);
    cmd.arg(subcommand).current_dir(&opts.output);

    if opts.release {
        cmd.arg("--release");
    }
    if opts.offline {
        cmd.arg("--offline");
    }

    cmd.stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    let status = cmd
        .status()
        .with_context(|| format!("invoking cargo {subcommand} in {}", opts.output.display()))?;
    if !status.success() {
        bail!(
            "cargo {subcommand} in {} exited with {status}",
            opts.output.display()
        );
    }

    Ok(())
}

/// Execute `rusty init` and print a summary to stdout.
pub fn exec_init(opts: &InitOptions) -> Result<()> {
    let result = scaffold_project(&opts.dir, opts.name.as_deref())?;
    println!(
        "{}",
        format_init_summary(
            &opts.dir,
            &result.name,
            &result.files,
            Palette::auto_enabled()
        )
    );
    Ok(())
}
