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
        "assets/stylesheet.json",
        "src/modules/mod.rs",
        "src/modules/app.rs",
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
        "src/modules/mod.rs",
        "src/modules/app.rs",
        "src/types.rs",
        "src/styles.rs",
        "assets/stylesheet.json",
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
    assert!(out_dir.path().join("assets/stylesheet.json").is_file());
    assert!(out_dir.path().join("src/modules/app.rs").is_file());
}

#[test]
fn end_to_end_parity_classes_polyfills_try_returns_dedup_and_browser_warnings() {
    let app_dir = TempDir::new("parity-app");
    let out_dir = TempDir::new("parity-out");
    fs::create_dir_all(app_dir.path().join("src")).expect("create src");
    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "parity-app", "version": "0.1.0" }"#,
    )
    .expect("write package.json");

    fs::write(
        app_dir.path().join("src/dsp.ts"),
        r#"
export function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

export function mixHash(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13;
    return (state >>> 0) / 4294967296;
  };
}

export function makePairs(): [number, string][] {
  return [[1, "one"], [2, "two"]];
}

export function buildMap(items: { key: string; val: number }[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(out)) {
    out[k] = v + 1;
  }
  return out;
}

export function switchGuard(kind: number, targets: { a: number; b: number }): number {
  switch (kind) {
    case targets.a:
      return 1;
    case targets.b:
      return 2;
    default:
      return 0;
  }
}
"#,
    )
    .expect("write dsp.ts");

    fs::write(
        app_dir.path().join("src/capture.ts"),
        r#"
export function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

export interface SampleResult {
  pcm: Float32Array;
  sampleRate: number;
}

export class AudioRecorder {
  private ctx: AudioContext | null = null;
  private running = false;

  async start(): Promise<number> {
    const AudioCtx = window.AudioContext;
    this.ctx = new AudioCtx();
    this.running = true;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      this.ctx.createMediaStreamSource(stream);
      return this.ctx.sampleRate;
    } catch (err) {
      await this.stop();
      throw err;
    }
  }

  async stop(): Promise<{ pcm: Float32Array; sampleRate: number }> {
    this.running = false;
    if (this.ctx) {
      await this.ctx.close();
    }
    return { pcm: new Float32Array(4), sampleRate: 16000 };
  }
}

export class ChildRecorder extends AudioRecorder {}

export function loadCount(key: string): number {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return 0;
    return Number(raw);
  } catch {
    return -1;
  } finally {
    console.log("done");
  }
}
"#,
    )
    .expect("write capture.ts");

    fs::write(
        app_dir.path().join("src/App.tsx"),
        r##"
import React, { useEffect, useRef, useState } from "react";
import { AudioRecorder } from "./capture";

export default function App() {
  const [items] = useState<string[]>(["alpha", "beta"]);
  const recRef = useRef<AudioRecorder | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    let raf: number | null = null;
    const stopRaf = () => {
      if (raf !== null) {
        cancelAnimationFrame(raf);
        raf = null;
      }
    };
    const canvas = canvasRef.current;
    if (canvas) {
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.fillStyle = "#000";
        ctx.fillRect(0, 0, 10, 10);
      }
    }
    const tick = () => {
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      stopRaf();
      recRef.current?.stop();
    };
  }, []);

  return (
    <div>
      {items.map((item, idx) => {
        const label = `${idx}:${item}`;
        return <span key={item}>{label}</span>;
      })}
      {(() => {
        const note = "iife";
        return <p>{note}</p>;
      })()}
    </div>
  );
}
"##,
    )
    .expect("write App.tsx");

    let check = rusty_bin()
        .args(["check"])
        .arg(app_dir.path())
        .args(["--json"])
        .output()
        .expect("run rusty check");
    assert!(check.status.success());
    let report: PortabilityReport = serde_json::from_slice(&check.stdout).expect("parse json");
    assert_eq!(report.error_count, 0);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_BROWSER_API"),
        "expected RUSTY_BROWSER_API warnings"
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_CLASS_EXTENDS"),
        "named class extends should no longer emit RUSTY_CLASS_EXTENDS warning"
    );

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .output()
        .expect("run rusty port");
    assert!(
        port.status.success(),
        "port failed: {}",
        String::from_utf8_lossy(&port.stderr)
    );

    let dsp_rs =
        fs::read_to_string(out_dir.path().join("src/modules/dsp.rs")).expect("read dsp.rs");
    let capture_rs =
        fs::read_to_string(out_dir.path().join("src/modules/capture.rs")).expect("read capture.rs");
    let app_rs =
        fs::read_to_string(out_dir.path().join("src/modules/app.rs")).expect("read app.rs");

    assert_eq!(
        dsp_rs.matches("pub fn clamp(").count(),
        1,
        "expected clamp helper in dsp.rs"
    );
    assert_eq!(
        capture_rs.matches("pub fn clamp(").count(),
        1,
        "expected separate clamp helper in capture.rs without colliding"
    );
    assert!(capture_rs.contains("pub struct AudioRecorder {"));
    assert!(capture_rs.contains("Arc<std::sync::Mutex<AudioRecorderInner>>"));
    assert!(capture_rs.contains("pub async fn start(&self) -> f64"));
    assert!(capture_rs.contains("let __v = self.inner.lock().unwrap().ctx.clone(); __v"));
    assert!(capture_rs.contains("pub(crate) base: AudioRecorder,"));
    assert!(capture_rs.contains("pub struct ChildRecorder {"));

    assert!(capture_rs.contains("let __try_res: anyhow::Result<f64>"));
    assert!(capture_rs.contains("Ok(__ret) => return __ret"));
    assert!(capture_rs.contains("println!(\"{}\", \"done\".to_string());"));
    assert!(dsp_rs.contains("pub fn mix_hash(seed: f64) -> Box<dyn FnMut() -> f64>"));
    assert!(dsp_rs.contains("RefHandle::new("));
    assert!(dsp_rs.contains("let mut out: HashMap<String, f64> = HashMap::new();"));
    assert!(dsp_rs.contains("__sw if __sw == targets.a"));

    assert!(app_rs.contains("let raf: RefHandle<Option<f64>> = RefHandle::new(None);"));
    assert!(app_rs.contains("let label = format!(\"{}:{}\", idx, item);"));
    assert!(app_rs.contains("let note = \"iife\".to_string();"));
    assert!(app_rs.contains("let rec_ref = rec_ref.clone();"));
}

#[test]
fn studio_scale_modules_styles_js_web_webgl2_webgpu_three_compiles() {
    let app_dir = TempDir::new("studio-scale-src");
    let out_dir = TempDir::new("studio-scale-out");
    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let runtime_path = workspace_root.join("crates/rusty-runtime");

    fs::create_dir_all(app_dir.path().join("src/features")).expect("create src/features");
    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "studio-scale", "version": "0.1.0" }"#,
    )
    .expect("write package.json");

    fs::write(
        app_dir.path().join("src/styles.css"),
        r#"
:root { --accent: #38bdf8; }
.panel {
  background: color-mix(in srgb, var(--accent) 40%, #0f172a);
  width: min(320px, 100%);
  padding: clamp(8px, 2vw, 16px);
  margin: calc(4px + 4px);
  backdrop-filter: blur(8px);
  border-radius: 50%;
  font-variant-numeric: tabular-nums;
  touch-action: none;
}
"#,
    )
    .expect("write styles.css");

    fs::write(
        app_dir.path().join("src/features/panelA.tsx"),
        r#"
import React from "react";

const RAD = Math.PI / 180;
const KEY = "panel-a";
const STORAGE_KEY = "studio.panelA";

interface Row { label: string; value: number; }
interface Toggle { enabled: boolean; }
interface NumberField { min: number; max: number; }
interface Scratch { temp: number; }
interface Cache { entries: Record<string, string>; }

class BaseNode {
  geometryId: number = 0;
  bump(): number {
    return ++this.geometryId;
  }
}

export class PanelNode extends BaseNode {
  scale: number;
  constructor(scale: number) {
    super();
    this.scale = scale;
  }
}

export function PanelA() {
  const row: Row = { label: KEY, value: RAD };
  const toggle: Toggle = { enabled: true };
  const field: NumberField = { min: 0, max: 10 };
  const scratch: Scratch = { temp: 1 };
  const cache: Cache = { entries: { a: STORAGE_KEY } };
  delete cache.entries["a"];
  const node = new PanelNode(2);
  const nextId = node.bump();
  let i = 0;
  const before = i++;
  const envMode = import.meta.env.MODE;
  return (
    <div
      className="panel"
      onPointerDown={() => console.log("down")}
      onWheel={() => console.log("wheel")}
      onContextMenu={() => console.log("ctx")}
    >
      {row.label}:{row.value}:{toggle.enabled}:{field.max}:{scratch.temp}:{nextId}:{before}:{i}:{envMode}
    </div>
  );
}
"#,
    )
    .expect("write panelA.tsx");

    fs::write(
        app_dir.path().join("src/features/panelB.tsx"),
        r##"
import React from "react";

const RAD = 180 / Math.PI;
const KEY = "panel-b";
const STORAGE_KEY = "studio.panelB";

interface Row { id: string; count: number; }
interface Toggle { active: boolean; }
interface NumberField { step: number; }
interface Scratch { tag: string; }
interface Cache { count: number; }

function sumAll(a: number, b: number): number {
  return a + b;
}

export function runWebAndGraphics(): number {
  const ws = /\s+/g;
  const digits = /^\d{10}$/;
  const hex = /^#[0-9a-f]{6}$/i;
  const _m = ws.test("a b") && digits.test("1234567890") && hex.test("#38bdf8");

  const vals: number[] = [1, 2, 3];
  const extra: number[] = [4, 5];
  vals.push(...extra);
  const mx = Math.max(...vals);
  const pair: number[] = [10, 20];
  const _s = sumAll(...pair);

  const decoder = new TextDecoder();
  const _txt = decoder.decode(new Uint8Array(4));
  const params = new URLSearchParams("a=1");
  const _a = params.get("a");
  const _path = new Path2D();
  const _ac = new AbortController();
  const _fmt = new Intl.DateTimeFormat("en-US");
  const _worker = new Worker("worker.js");
  const _img = new Image();
  const canvas = document.createElement("canvas");
  const _body = document.body;
  const _vis = document.visibilityState;
  const _fs = document.fullscreenElement;
  const _fonts = document.fonts;
  const _raf = requestAnimationFrame(() => {});

  const gl = canvas.getContext("webgl2");
  if (gl) {
    gl.activeTexture(gl.TEXTURE0);
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.uniform1fv(null, [1.0, 2.0]);
    const _q = gl.createQuery();
  }

  const _gpuCtx = canvas.getContext("webgpu");
  const _usage = GPUBufferUsage.VERTEX;

  const _v = new THREE.Vector3(1, 2, 3);
  const geo = new THREE.BoxGeometry(1, 1, 1);
  const mat = new THREE.NodeMaterial({});
  const _mesh = new THREE.Mesh(geo, mat);
  const _group = new THREE.Group();
  const _dtex = new THREE.DataTexture(new Uint8Array(4), 1, 1, THREE.RGBAFormat, THREE.UnsignedByteType);
  const _attr = new THREE.Float32BufferAttribute([0, 1, 0], 3);

  return mx;
}

export async function probeWebGpu(): Promise<boolean> {
  const adapter = await navigator.gpu?.requestAdapter({});
  return adapter !== null;
}

export function PanelB() {
  const row: Row = { id: KEY, count: RAD };
  const toggle: Toggle = { active: true };
  const field: NumberField = { step: 0.5 };
  const scratch: Scratch = { tag: STORAGE_KEY };
  const cache: Cache = { count: 1 };
  const score = runWebAndGraphics();
  return <div>{row.id}:{row.count}:{toggle.active}:{field.step}:{scratch.tag}:{cache.count}:{score}</div>;
}
"##,
    )
    .expect("write panelB.tsx");

    fs::write(
        app_dir.path().join("src/features/index.ts"),
        r#"
export { PanelA } from "./panelA";
export { PanelB } from "./panelB";
"#,
    )
    .expect("write features/index.ts");

    fs::write(
        app_dir.path().join("src/App.tsx"),
        r#"
import React from "react";
import { PanelA, PanelB } from "./features";

export default function App() {
  return (
    <div className="panel">
      <PanelA />
      <PanelB />
    </div>
  );
}
"#,
    )
    .expect("write App.tsx");

    let check = rusty_bin()
        .args(["check"])
        .arg(app_dir.path())
        .args(["--json"])
        .output()
        .expect("run rusty check");
    assert!(
        check.status.success(),
        "rusty check failed: stderr={}",
        String::from_utf8_lossy(&check.stderr)
    );
    let report: PortabilityReport = serde_json::from_slice(&check.stdout).expect("parse report");
    assert_eq!(
        report.error_count, 0,
        "diagnostics: {:?}",
        report.diagnostics
    );
    for forbidden in [
        "RUSTY_CSS",
        "RUSTY_STYLE",
        "RUSTY_CLASS_EXTENDS",
        "RUSTY_UNSUPPORTED_EVENT",
    ] {
        assert!(
            !report
                .diagnostics
                .iter()
                .any(|d| d.code.starts_with(forbidden)),
            "unexpected diagnostic prefix {forbidden}: {:?}",
            report.diagnostics
        );
    }

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .arg("--runtime-path")
        .arg(&runtime_path)
        .output()
        .expect("run rusty port");
    assert!(
        port.status.success(),
        "rusty port failed: stderr={}",
        String::from_utf8_lossy(&port.stderr)
    );

    let styles_rs =
        fs::read_to_string(out_dir.path().join("src/styles.rs")).expect("read styles.rs");
    assert!(
        styles_rs.lines().count() < 20,
        "expected tiny styles.rs, got {} lines:\n{styles_rs}",
        styles_rs.lines().count()
    );
    assert!(styles_rs.contains("include_str!(\"../assets/stylesheet.json\")"));

    let sheet_json = fs::read_to_string(out_dir.path().join("assets/stylesheet.json"))
        .expect("read assets/stylesheet.json");
    assert!(
        !sheet_json.contains(":null"),
        "assets/stylesheet.json should have zero :null fields"
    );

    let panel_a_rs = out_dir.path().join("src/modules/features/panel_a.rs");
    let panel_b_rs = out_dir.path().join("src/modules/features/panel_b.rs");
    assert!(panel_a_rs.is_file(), "missing panel_a.rs");
    assert!(panel_b_rs.is_file(), "missing panel_b.rs");

    // Verify no generated .rs file contains unimplemented! or unsupported_browser_api.
    fn check_rs_clean(dir: &Path) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                check_rs_clean(&path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let text = fs::read_to_string(&path).expect("read rs");
                assert!(
                    !text.contains("unimplemented!"),
                    "found unimplemented! in {}:\n{text}",
                    path.display()
                );
                assert!(
                    !text.contains("unsupported_browser_api"),
                    "found unsupported_browser_api in {}:\n{text}",
                    path.display()
                );
            }
        }
    }
    check_rs_clean(&out_dir.path().join("src"));

    // Actually compile the generated crate offline to prove end-to-end Rust validity!
    let target_dir = workspace_root.join("target");
    let cargo_check = Command::new("cargo")
        .args(["check", "--offline", "--manifest-path"])
        .arg(out_dir.path().join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .output()
        .expect("run cargo check on generated crate");
    assert!(
        cargo_check.status.success(),
        "generated crate failed cargo check:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&cargo_check.stdout),
        String::from_utf8_lossy(&cargo_check.stderr)
    );
}

#[test]
fn zod_schemas_and_js_globals_port_and_compile() {
    let app_dir = TempDir::new("zod_app");
    let out_dir = TempDir::new("zod_out");
    fs::create_dir_all(app_dir.path().join("src")).expect("mkdir src");

    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "zod-demo" }"#,
    )
    .expect("write package.json");

    fs::write(
        app_dir.path().join("src/schema.ts"),
        r#"
import { z } from "zod";

export const UserSchema = z.object({
  name: z.string().trim().min(1).max(60),
  age: z.coerce.number().int().min(0).default(18),
  role: z.enum(["admin", "user"]).default("user"),
  tags: z.array(z.string()).max(10).optional(),
  kind: z.union([z.literal("a"), z.literal("b")]).default("a"),
});

export type User = z.infer<typeof UserSchema>;

export function validateUser(input: unknown): User {
  const res = UserSchema.safeParse(input);
  if (res.success) {
    return res.data;
  }
  return UserSchema.parse(input);
}

export function checkSchema<T>(schema: z.ZodType<T>, raw: unknown): T {
  const ts = Date.parse("2026-01-01T00:00:00Z");
  const ok = Number.isInteger(ts);
  const _w = globalThis;
  const _shape: Record<string, z.ZodTypeAny> = UserSchema.shape;
  return ok ? schema.parse(raw) : schema.parse(raw);
}
"#,
    )
    .expect("write schema.ts");

    fs::write(
        app_dir.path().join("src/App.tsx"),
        r#"
import React from "react";
import { validateUser } from "./schema";

export default function App() {
  const _u = validateUser({ name: "  Ada  " });
  return <div>ok</div>;
}
"#,
    )
    .expect("write App.tsx");

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let runtime_path = workspace_root.join("crates/rusty-runtime");

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .arg("--runtime-path")
        .arg(&runtime_path)
        .output()
        .expect("run rusty port");
    assert!(
        port.status.success(),
        "port failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&port.stdout),
        String::from_utf8_lossy(&port.stderr)
    );

    let schema_rs =
        fs::read_to_string(out_dir.path().join("src/modules/schema.rs")).expect("read schema.rs");
    assert!(
        schema_rs.contains("pub fn const_user_schema() -> ZodSchema"),
        "expected ZodSchema return type:\n{schema_rs}"
    );
    assert!(
        schema_rs.contains("js_zod().object(HashMap::from(["),
        "expected live HashMap shape in z.object:\n{schema_rs}"
    );
    assert!(
        schema_rs.contains("js_zod().string().trim().min((1.0_f64) as f64).max((60.0_f64) as f64)"),
        "expected ZodSchema .trim().min().max() chain:\n{schema_rs}"
    );
    assert!(
        schema_rs.contains("pub type User = serde_json::Value;"),
        "expected z.infer to map to serde_json::Value:\n{schema_rs}"
    );
    assert!(
        schema_rs.contains(
            "pub fn check_schema(schema: ZodSchema, raw: serde_json::Value) -> serde_json::Value"
        ),
        "expected z.ZodType<T> -> ZodSchema and erased <T>:\n{schema_rs}"
    );

    let target_dir = workspace_root.join("target");
    let cargo_check = Command::new("cargo")
        .args(["check", "--offline", "--manifest-path"])
        .arg(out_dir.path().join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .output()
        .expect("run cargo check on generated zod crate");
    assert!(
        cargo_check.status.success(),
        "generated zod crate failed cargo check:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&cargo_check.stdout),
        String::from_utf8_lossy(&cargo_check.stderr)
    );
}

#[test]
fn browser_globals_math_promise_and_generic_class_ctor_this_compile() {
    let app_dir = TempDir::new("globals_app");
    let out_dir = TempDir::new("globals_out");
    fs::create_dir_all(app_dir.path().join("src")).expect("mkdir src");

    fs::write(
        app_dir.path().join("package.json"),
        r#"{ "name": "globals-demo" }"#,
    )
    .expect("write package.json");

    fs::write(
        app_dir.path().join("src/engine.ts"),
        r#"
export class BudgetCache<T> {
  private items: T[] = [];
  private observer = new ResizeObserver(() => this.refresh());
  private ready = false;

  constructor(initial: T) {
    this.items = [initial];
    this.ready = true;
  }

  refresh(): void {
    const _t = performance.now();
    this.ready = _t >= 0;
  }

  add(item: T): number {
    const copy = structuredClone(item);
    this.items.push(copy);
    return this.items.length;
  }
}

export async function runGlobals(): Promise<number> {
  const t0 = performance.now();
  performance.mark("step");
  const q = encodeURIComponent(location.search);
  const back = decodeURIComponent(q);
  const b64 = btoa(back);
  const _plain = atob(b64);
  queueMicrotask(() => {});
  const _style = getComputedStyle(document.createElement("div"));

  const m = Math.imul(7, 6) + Math.fround(1.5) + Math.log1p(1) + Math.expm1(0) + Math.atanh(0) + Math.SQRT1_2;
  const results = await Promise.all([Promise.resolve(1), Promise.resolve(2)]);
  const _settled = await Promise.allSettled([1, 2]);
  const _first = await Promise.race([3, 4]);
  return t0 + m + results.length;
}
"#,
    )
    .expect("write engine.ts");

    fs::write(
        app_dir.path().join("src/App.tsx"),
        r#"
import React from "react";
import { BudgetCache } from "./engine";

export default function App() {
  const _cache = new BudgetCache("seed");
  return <div>ok</div>;
}
"#,
    )
    .expect("write App.tsx");

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let runtime_path = workspace_root.join("crates/rusty-runtime");

    let port = rusty_bin()
        .args(["port"])
        .arg(app_dir.path())
        .arg("-o")
        .arg(out_dir.path())
        .arg("--runtime-path")
        .arg(&runtime_path)
        .output()
        .expect("run rusty port");
    assert!(
        port.status.success(),
        "port failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&port.stdout),
        String::from_utf8_lossy(&port.stderr)
    );

    let engine_rs =
        fs::read_to_string(out_dir.path().join("src/modules/engine.rs")).expect("read engine.rs");
    assert!(
        !engine_rs.contains("self.clone()"),
        "constructor must not emit self.clone():\n{engine_rs}"
    );
    assert!(
        engine_rs.contains("js_performance().now()"),
        "expected performance.now():\n{engine_rs}"
    );
    assert!(
        engine_rs.contains("js_encode_uri_component("),
        "expected encodeURIComponent:\n{engine_rs}"
    );
    assert!(
        engine_rs.contains("js_promise_all("),
        "expected Promise.all:\n{engine_rs}"
    );

    let target_dir = workspace_root.join("target");
    let cargo_check = Command::new("cargo")
        .args(["check", "--offline", "--manifest-path"])
        .arg(out_dir.path().join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .output()
        .expect("run cargo check on generated globals crate");
    assert!(
        cargo_check.status.success(),
        "generated globals crate failed cargo check:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&cargo_check.stdout),
        String::from_utf8_lossy(&cargo_check.stderr)
    );
}
