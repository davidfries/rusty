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
    assert_eq!(
        report.warning_count, 0,
        "expected 0 warnings for todo-dashboard"
    );
    assert!((report.portability_score - 100.0).abs() < f32::EPSILON);
    assert!(report.escape_hatches >= 1, "expected >= 1 escape hatch");
}

fn create_warning_fixture(label: &str) -> TempDir {
    let dir = TempDir::new(label);
    fs::create_dir_all(dir.path().join("src")).expect("create src dir");
    fs::write(
        dir.path().join("package.json"),
        r#"{ "name": "warn-fixture", "version": "0.1.0" }"#,
    )
    .expect("write package.json");
    fs::write(
        dir.path().join("src/App.tsx"),
        r#"
import React from "react";
export default function App() {
  const title = document.title;
  return <div className="p-4">{title}</div>;
}
"#,
    )
    .expect("write App.tsx");
    dir
}

#[test]
fn check_strict_exits_nonzero_on_warnings() {
    let fixture = create_warning_fixture("strict-cli");
    let output = rusty_bin()
        .args(["check"])
        .arg(fixture.path())
        .arg("--strict")
        .output()
        .expect("run rusty check --strict");

    assert!(
        !output.status.success(),
        "expected non-zero exit with --strict"
    );

    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("Portability Report:"));
    assert!(stdout.contains("warn-fixture"));
    assert!(stdout.contains("Components: 1"));
    assert!(stdout.contains("warning["));
}

#[test]
fn check_command_handler_reports_strict_failure() {
    let fixture = create_warning_fixture("strict-handler");
    let outcome = run_check(&CheckOptions {
        input: fixture.path().to_path_buf(),
        json: false,
        strict: true,
    })
    .expect("run_check");

    assert_eq!(outcome.report.total_components, 1);
    assert_eq!(outcome.report.error_count, 0);
    assert!(outcome.report.warning_count >= 1);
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
        "index.html",
        "vite.config.ts",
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

#[test]
fn port_modern_react_ts_tailwind_kitchen_sink_has_zero_warnings() {
    let app_dir = TempDir::new("kitchen-sink-src");
    let out_dir = TempDir::new("kitchen-sink-out");
    fs::create_dir_all(app_dir.path().join("src")).expect("create src");
    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "kitchen-sink", "version": "0.1.0" }"#,
    )
    .expect("write package.json");
    fs::write(
        app_dir.path().join("src/App.css"),
        r#"
:root { --accent: #38bdf8; }
#banner { background-image: linear-gradient(135deg, var(--accent), #6366f1); border-bottom: 2px solid #0ea5e9; }
@media (min-width: 768px) { .grid-area { grid-template-columns: 200px 1fr; } }
"#,
    )
    .expect("write App.css");
    fs::write(
        app_dir.path().join("src/App.tsx"),
        r#"
import React, { createContext, Fragment, memo, useContext, useId, useReducer, useState } from "react";
import { BrowserRouter, NavLink, Outlet, Route, Routes, useSearchParams } from "react-router-dom";

enum Status { Open = "Open", Done = "Done" }
interface Base { id: number; }
interface Item extends Base { title: string; status: Status; }
const ThemeCtx = createContext<string>("dark");

function step(state: number, action: string): number {
  switch (action) {
    case "inc": return state + 1;
    default: return state;
  }
}

const Panel = memo(({ title, children }: { title: string; children?: React.ReactNode }) => {
  const theme = useContext(ThemeCtx);
  if (title === "") return <div>Empty</div>;
  return <div className={clsx("p-4 rounded-t-xl border-b border-slate-700", theme === "dark" && "text-white")}>{children}</div>;
});

function Home() {
  const [count, dispatch] = useReducer(step, 0);
  const [ok, setOk] = useState(false);
  const id = useId();
  const [sp] = useSearchParams();
  const tab = sp.get("tab") ?? "all";
  const items: Item[] = [{ id: 1, title: "Polish", status: Status.Done }];
  return (
    <Fragment>
      <div id="banner" className="p-4 bg-gradient-to-r from-sky-500 to-indigo-600 md:grid md:grid-cols-2">
        <button className="px-3 py-1 active:scale-95 focus:ring-2" onClick={() => dispatch("inc")}>{tab}: {count}</button>
        <input id={id} type="checkbox" checked={ok} onChange={(e) => setOk(e.target.checked)} />
      </div>
      <Panel title="List">
        {items.map((it, idx) => <div key={it.id}>{idx}: {it.title}</div>)}
      </Panel>
    </Fragment>
  );
}

function Shell() {
  return <div><NavLink to="/">Home</NavLink><Outlet /></div>;
}

export default function App() {
  return (
    <ThemeCtx.Provider value="dark">
      <BrowserRouter>
        <Routes>
          <Route path="/" element={<Shell />}>
            <Route index element={<Home />} />
          </Route>
        </Routes>
      </BrowserRouter>
    </ThemeCtx.Provider>
  );
}
"#,
    )
    .expect("write App.tsx");

    let check = rusty_bin()
        .args(["check"])
        .arg(app_dir.path())
        .args(["--json", "--strict"])
        .output()
        .expect("run check");
    assert!(
        check.status.success(),
        "strict check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let report: PortabilityReport = serde_json::from_slice(&check.stdout).expect("parse json");
    assert_eq!(report.error_count, 0);
    assert_eq!(report.warning_count, 0);
    assert!((report.portability_score - 100.0).abs() < f32::EPSILON);

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .output()
        .expect("run port");
    assert!(
        port.status.success(),
        "port failed: {}",
        String::from_utf8_lossy(&port.stderr)
    );
    for rel in [
        "src/helpers.rs",
        "src/contexts.rs",
        "src/types.rs",
        "src/styles.rs",
    ] {
        assert!(out_dir.path().join(rel).is_file(), "missing {rel}");
    }
}

#[test]
fn port_round2_css_modules_json_assets_custom_hooks_and_svg_has_zero_warnings() {
    let app_dir = TempDir::new("round2-src");
    let out_dir = TempDir::new("round2-out");
    fs::create_dir_all(app_dir.path().join("src/assets")).expect("create src/assets");
    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "round2-demo", "version": "0.1.0" }"#,
    )
    .expect("write package.json");
    fs::write(
        app_dir.path().join("src/config.json"),
        r#"{ "title": "Rusty Studio" }"#,
    )
    .expect("write config.json");
    // Minimal 1x1 PNG bytes
    let png_bytes: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xFC,
        0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9, 0x8C, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    fs::write(app_dir.path().join("src/assets/logo.png"), png_bytes).expect("write logo.png");
    fs::write(
        app_dir.path().join("src/Card.module.css"),
        r#"
.panel { background-image: radial-gradient(circle, #1e293b, #0f172a); box-shadow: 0 4px 12px rgba(0,0,0,0.4), inset 0 1px 0 rgba(255,255,255,0.1); }
.panel > .title { color: #38bdf8; }
"#,
    )
    .expect("write Card.module.css");
    fs::write(
        app_dir.path().join("src/App.tsx"),
        r#"
import React, { useDeferredValue, useState, useTransition } from "react";
import styles from "./Card.module.css";
import config from "./config.json";
import logo from "./assets/logo.png";

function useCounter(initial: number): number {
  const [n] = useState(initial);
  return n;
}

function Modal({ header, open }: { header: React.ReactNode; open: boolean }) {
  return <dialog open={open}><div className={styles.panel}>{header}</div></dialog>;
}

export default function App() {
  const count = useCounter(5);
  const [q, setQ] = useState("hi");
  const dq = useDeferredValue(q);
  const [pending, startTransition] = useTransition();
  const attrs = { id: "go-btn", disabled: false };
  return (
    <div className="group p-4 space-y-2" onScroll={() => console.log("scroll")}>
      <img src={logo} className="w-8 h-8 object-cover" />
      <svg viewBox="0 0 24 24" className="w-5 h-5"><path d="M5 12h14" stroke="currentColor" /></svg>
      <span className="overline group-hover:text-sky-400">{config.title}: {count} ({dq})</span>
      <button {...attrs} className={clsx("px-3 py-1", { "opacity-50": pending })} onDoubleClick={() => startTransition(() => setQ("done"))}>Go</button>
      <progress value="50" max="100" />
      <details><summary>More</summary><p>Details body</p></details>
      <Modal header={<h2>Header</h2>} open={false} />
    </div>
  );
}
"#,
    )
    .expect("write App.tsx");

    let check = rusty_bin()
        .args(["check"])
        .arg(app_dir.path())
        .args(["--json", "--strict"])
        .output()
        .expect("run check");
    assert!(
        check.status.success(),
        "strict check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let report: PortabilityReport = serde_json::from_slice(&check.stdout).expect("parse json");
    assert_eq!(report.error_count, 0);
    assert_eq!(report.warning_count, 0);
    assert!((report.portability_score - 100.0).abs() < f32::EPSILON);

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .output()
        .expect("run port");
    assert!(
        port.status.success(),
        "port failed: {}",
        String::from_utf8_lossy(&port.stderr)
    );
    assert!(out_dir.path().join("assets/logo.png").is_file());
    assert!(out_dir.path().join("src/helpers.rs").is_file());
}
