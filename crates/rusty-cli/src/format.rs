use std::fmt::Write as _;
use std::io::IsTerminal;
use std::path::Path;

use rusty_ir::{Diagnostic, PortabilityReport, Severity};

/// ANSI color helper that emits escape sequences only when enabled.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    enabled: bool,
}

impl Palette {
    /// Detect color support from stdout TTY status and `NO_COLOR`.
    pub fn auto_enabled() -> bool {
        std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
    }

    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.wrap("1", text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.wrap("2", text)
    }

    pub fn red_bold(&self, text: &str) -> String {
        self.wrap("1;31", text)
    }

    pub fn yellow_bold(&self, text: &str) -> String {
        self.wrap("1;33", text)
    }

    pub fn green_bold(&self, text: &str) -> String {
        self.wrap("1;32", text)
    }

    pub fn cyan_bold(&self, text: &str) -> String {
        self.wrap("1;36", text)
    }

    pub fn cyan(&self, text: &str) -> String {
        self.wrap("36", text)
    }

    fn score(&self, value: f32) -> String {
        let label = format!("{value:.1}%");
        if value >= 90.0 {
            self.green_bold(&label)
        } else if value >= 70.0 {
            self.yellow_bold(&label)
        } else {
            self.red_bold(&label)
        }
    }
}

/// Format a structured portability report with optional ANSI colorization.
pub fn format_portability_report(report: &PortabilityReport, color: bool) -> String {
    let p = Palette::new(color);
    let mut out = String::new();

    let _ = writeln!(
        out,
        "{} {}  ({})",
        p.cyan_bold("Portability Report:"),
        p.bold(&report.app_name),
        p.score(report.portability_score)
    );
    let _ = writeln!(
        out,
        "  {}: {} | {}: {} | {}: {} | {}: {} | {}: {}",
        p.dim("Files"),
        report.total_files,
        p.dim("Components"),
        report.total_components,
        p.dim("Hooks"),
        report.total_hooks,
        p.dim("Routes"),
        report.total_routes,
        p.dim("Escape hatches"),
        report.escape_hatches
    );

    let errors = if report.error_count > 0 {
        p.red_bold(&format!("{} error(s)", report.error_count))
    } else {
        format!("{} error(s)", report.error_count)
    };
    let warnings = if report.warning_count > 0 {
        p.yellow_bold(&format!("{} warning(s)", report.warning_count))
    } else {
        format!("{} warning(s)", report.warning_count)
    };
    let info = format!("{} info", report.info_count);
    let _ = writeln!(
        out,
        "  {}: {errors}, {warnings}, {info}",
        p.dim("Diagnostics")
    );

    if report.diagnostics.is_empty() {
        let _ = write!(out, "\n{}", p.green_bold("No diagnostics."));
        return out;
    }

    for diag in &report.diagnostics {
        out.push('\n');
        write_diagnostic(&mut out, diag, p);
    }

    out
}

fn write_diagnostic(out: &mut String, diag: &Diagnostic, p: Palette) {
    let header = match diag.severity {
        Severity::Error => p.red_bold(&format!("error[{}]", diag.code)),
        Severity::Warning => p.yellow_bold(&format!("warning[{}]", diag.code)),
        Severity::Info => p.cyan_bold(&format!("info[{}]", diag.code)),
    };
    let _ = write!(out, "{header}: {}", p.bold(&diag.message));

    if let Some(span) = &diag.span {
        let loc = format!("{}:{}:{}", span.file, span.line, span.column);
        let _ = write!(out, "\n  {} {}", p.cyan("-->"), loc);
    }

    if let Some(snippet) = &diag.snippet {
        for line in snippet.lines() {
            let _ = write!(out, "\n   {} {line}", p.cyan("|"));
        }
    }

    if let Some(suggestion) = &diag.suggestion {
        let _ = write!(
            out,
            "\n   {} {}: {suggestion}",
            p.cyan("="),
            p.green_bold("help")
        );
    }
}

/// Format the summary printed after `rusty port`.
pub fn format_port_summary(
    report: &PortabilityReport,
    file_count: usize,
    output_dir: &Path,
    dump_ir: Option<&Path>,
    color: bool,
) -> String {
    format_port_summary_inner(report, file_count, output_dir, dump_ir, color, true)
}

/// Format the summary printed after `rusty port`, optionally including the `Next steps` footer.
pub fn format_port_summary_inner(
    report: &PortabilityReport,
    file_count: usize,
    output_dir: &Path,
    dump_ir: Option<&Path>,
    color: bool,
    show_next_steps: bool,
) -> String {
    let p = Palette::new(color);
    let mut out = String::new();
    let output_display = display_path(output_dir);

    let _ = writeln!(
        out,
        "{} {} -> {}",
        p.green_bold("Ported"),
        p.bold(&report.app_name),
        p.cyan(&output_display)
    );
    let _ = writeln!(out, "  Generated files: {file_count}");
    let _ = writeln!(
        out,
        "  Portability score: {}",
        p.score(report.portability_score)
    );
    let _ = writeln!(
        out,
        "  Errors: {} | Warnings: {} | Escape hatches: {}",
        report.error_count, report.warning_count, report.escape_hatches
    );

    if let Some(ir_path) = dump_ir {
        let _ = writeln!(out, "  IR dump: {}", ir_path.display());
    }

    if show_next_steps {
        let cd_target = shell_quote(&output_display);
        let _ = write!(
            out,
            "\n{}\n  {}",
            p.bold("Next steps:"),
            p.cyan(&format!("cd {cd_target} && cargo run"))
        );
    }
    out
}

/// Format the summary printed after `rusty init`.
pub fn format_init_summary(dir: &Path, name: &str, files: &[&str], color: bool) -> String {
    let p = Palette::new(color);
    let mut out = String::new();
    let dir_display = display_path(dir);
    let dir_arg = shell_quote(&dir_display);
    let out_arg = shell_quote(&format!("{dir_display}-native"));

    let _ = writeln!(
        out,
        "{} {} in {}",
        p.green_bold("Initialized"),
        p.bold(name),
        p.cyan(&dir_display)
    );
    for file in files {
        let _ = writeln!(out, "  created {file}");
    }
    let _ = write!(
        out,
        "\n{}\n  {}\n  {}",
        p.bold("Next steps:"),
        p.cyan(&format!("rusty check {dir_arg}")),
        p.cyan(&format!("rusty port {dir_arg} -o {out_arg}"))
    );
    out
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

fn shell_quote(s: &str) -> String {
    if s.is_empty()
        || s.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    ';' | '&'
                        | '|'
                        | '*'
                        | '?'
                        | '<'
                        | '>'
                        | '#'
                        | '!'
                        | '['
                        | ']'
                        | '('
                        | ')'
                        | '{'
                        | '}'
                        | '$'
                        | '`'
                        | '\\'
                        | '~'
                        | '\''
                        | '"'
                )
        })
    {
        format!("'{}'", s.replace('\'', "'\\''"))
    } else {
        s.to_string()
    }
}
