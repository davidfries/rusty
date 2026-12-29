use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use rusty_cli::commands::{CheckOptions, run_check};
use rusty_cli::format::{
    format_port_summary, format_port_summary_inner, format_portability_report,
};
use rusty_ir::{AppIR, Diagnostic, PortabilityReport, Severity, SourceSpan};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rusty-cli-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rusty_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rusty"))
}

fn todo_dashboard_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/todo-dashboard")
}

#[test]
fn check_todo_dashboard_json_matches_expected_metrics() {
    let output = rusty_bin()
        .args(["check"])
        .arg(todo_dashboard_dir())
        .arg("--json")
        .output()
        .expect("run rusty check --json");

    assert!(
        output.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let report: PortabilityReport =
        serde_json::from_str(&stdout).expect("valid PortabilityReport JSON");

    assert_eq!(report.total_components, 7);
    assert_eq!(report.total_routes, 4);
    assert_eq!(report.error_count, 0);
    assert!(report.warning_count >= 1, "expected >= 1 warning");
    assert!(report.escape_hatches >= 1, "expected >= 1 escape hatch");
}

#[test]
fn check_todo_dashboard_strict_exits_nonzero_on_warnings() {
    let output = rusty_bin()
        .args(["check"])
        .arg(todo_dashboard_dir())
        .arg("--strict")
        .output()
        .expect("run rusty check --strict");

    assert!(
        !output.status.success(),
        "expected non-zero exit with --strict"
    );

    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("Portability Report:"));
    assert!(stdout.contains("todo-dashboard"));
    assert!(stdout.contains("Components: 7"));
    assert!(stdout.contains("Routes: 4"));
    assert!(stdout.contains("warning["));
}

#[test]
fn check_command_handler_reports_strict_failure() {
    let outcome = run_check(&CheckOptions {
        input: todo_dashboard_dir(),
        json: false,
        strict: true,
    })
    .expect("run_check");

    assert_eq!(outcome.report.total_components, 7);
    assert_eq!(outcome.report.total_routes, 4);
    assert_eq!(outcome.report.error_count, 0);
    assert!(outcome.failed);
}

#[test]
fn init_check_and_port_roundtrip_generates_expected_files() {
    let app_dir = TempDir::new("starter-app");
    let out_dir = TempDir::new("starter-out");
    let ir_path = out_dir.path().join("meta/app-ir.json");

    let init_output = rusty_bin()
        .arg("init")
        .arg(app_dir.path())
        .args(["--name", "Starter Demo"])
        .output()
        .expect("run rusty init");
    assert!(
        init_output.status.success(),
        "rusty init failed: {}",
        String::from_utf8_lossy(&init_output.stderr)
    );

    for rel in [
        "package.json",
        "tsconfig.json",
        "src/main.tsx",
        "src/App.tsx",
        "src/App.css",
    ] {
        assert!(
            app_dir.path().join(rel).is_file(),
            "missing scaffolded file {rel}"
        );
    }

    let check_output = rusty_bin()
        .arg("check")
        .arg(app_dir.path())
        .args(["--json", "--strict"])
        .output()
        .expect("run rusty check on starter app");
    assert!(
        check_output.status.success(),
        "rusty check --strict failed: stdout={} stderr={}",
        String::from_utf8_lossy(&check_output.stdout),
        String::from_utf8_lossy(&check_output.stderr)
    );
    let check_report: PortabilityReport =
        serde_json::from_slice(&check_output.stdout).expect("valid starter report JSON");
    assert_eq!(check_report.app_name, "starter-demo");
    assert_eq!(check_report.error_count, 0);
    assert_eq!(check_report.warning_count, 0);
    assert_eq!(check_report.total_routes, 2);

    let port_output = rusty_bin()
        .arg("port")
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .args(["--width", "1280", "--height", "800", "--dump-ir"])
        .arg(&ir_path)
        .output()
        .expect("run rusty port");
    assert!(
        port_output.status.success(),
        "rusty port failed: {}",
        String::from_utf8_lossy(&port_output.stderr)
    );

    for rel in [
        "Cargo.toml",
        "src/main.rs",
        "src/lib.rs",
        "src/types.rs",
        "src/styles.rs",
        "src/components/mod.rs",
        "PORTING_REPORT.md",
    ] {
        assert!(
            out_dir.path().join(rel).is_file(),
            "missing generated file {rel}"
        );
    }

    let cargo_toml =
        fs::read_to_string(out_dir.path().join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        cargo_toml.contains("rusty-runtime = { path ="),
        "expected workspace rusty-runtime path in Cargo.toml, got:\n{cargo_toml}"
    );

    let lib_rs = fs::read_to_string(out_dir.path().join("src/lib.rs")).expect("read src/lib.rs");
    assert!(lib_rs.contains("width: 1280"));
    assert!(lib_rs.contains("height: 800"));

    let ir_json = fs::read_to_string(&ir_path).expect("read dumped IR");
    let app_ir: AppIR = serde_json::from_str(&ir_json).expect("valid AppIR JSON");
    assert_eq!(app_ir.name, "starter-demo");

    let port_stdout = String::from_utf8(port_output.stdout).expect("utf-8 stdout");
    assert!(port_stdout.contains("cargo run"));
}

#[test]
fn init_refuses_to_overwrite_existing_files() {
    let app_dir = TempDir::new("no-overwrite");
    fs::write(app_dir.path().join("package.json"), "{}").expect("seed package.json");

    let output = rusty_bin()
        .arg("init")
        .arg(app_dir.path())
        .output()
        .expect("run rusty init");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("refusing to overwrite"));
}

#[test]
fn format_portability_report_handles_plain_and_color_modes() {
    let report = PortabilityReport {
        app_name: "demo".to_string(),
        total_files: 2,
        total_components: 1,
        total_routes: 1,
        total_hooks: 1,
        escape_hatches: 0,
        error_count: 1,
        warning_count: 1,
        info_count: 0,
        portability_score: 88.0,
        diagnostics: vec![
            Diagnostic {
                code: "E001".to_string(),
                severity: Severity::Error,
                message: "Unsupported syntax".to_string(),
                span: Some(SourceSpan {
                    file: "src/App.tsx".to_string(),
                    line: 12,
                    column: 5,
                    length: 4,
                }),
                snippet: Some("line1\nline2".to_string()),
                suggestion: Some("Use a function component".to_string()),
            },
            Diagnostic::warning("W002", "Minor fallback"),
        ],
    };

    let plain = format_portability_report(&report, false);
    assert!(!plain.contains("\x1b["));
    assert!(plain.contains("error[E001]: Unsupported syntax"));
    assert!(plain.contains("--> src/App.tsx:12:5"));
    assert!(plain.contains("   | line1\n   | line2"));
    assert!(plain.contains("= help: Use a function component"));
    assert!(plain.contains("warning[W002]: Minor fallback"));

    let colored = format_portability_report(&report, true);
    assert!(colored.contains("\x1b["));
    assert!(colored.contains("error[E001]"));
}

#[test]
fn port_summary_quotes_shell_metacharacters_and_can_omit_next_steps() {
    let report = PortabilityReport {
        app_name: "demo".to_string(),
        total_files: 1,
        total_components: 1,
        total_routes: 0,
        total_hooks: 0,
        escape_hatches: 0,
        error_count: 0,
        warning_count: 0,
        info_count: 0,
        portability_score: 100.0,
        diagnostics: vec![],
    };

    for nasty in [
        "/tmp/a;b",
        "/tmp/a&b",
        "/tmp/a|b",
        "/tmp/a*b",
        "/tmp/a?b",
        "/tmp/a<b>c",
        "/tmp/a#b",
        "/tmp/a!b",
        "/tmp/a[0]",
        "/tmp/a{1}",
        "/tmp/~dir",
        "/tmp/a b's",
    ] {
        let out = format_port_summary(&report, 3, Path::new(nasty), None, false);
        let expected_quoted = format!("'{}'", nasty.replace('\'', "'\\''"));
        assert!(
            out.contains(&format!("cd {expected_quoted} && cargo run")),
            "expected quoted path {expected_quoted} in:\n{out}"
        );
    }

    let plain = format_port_summary(&report, 3, Path::new("/tmp/safe-dir"), None, false);
    assert!(plain.contains("cd /tmp/safe-dir && cargo run"));

    let no_footer =
        format_port_summary_inner(&report, 3, Path::new("/tmp/safe-dir"), None, false, false);
    assert!(!no_footer.contains("Next steps:"));
    assert!(!no_footer.contains("cargo run"));
}
