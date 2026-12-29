use serde::{Deserialize, Serialize};
use std::fmt;

/// Severity level for compiler and portability diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Error => f.write_str("error"),
            Self::Warning => f.write_str("warning"),
            Self::Info => f.write_str("info"),
        }
    }
}

/// Location of a diagnostic within a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub length: usize,
}

/// Structured diagnostic emitted during frontend analysis, IR lowering, or codegen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub span: Option<SourceSpan>,
    pub snippet: Option<String>,
    pub suggestion: Option<String>,
}

impl Diagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Error,
            message: message.into(),
            span: None,
            snippet: None,
            suggestion: None,
        }
    }

    pub fn warning(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Warning,
            message: message.into(),
            span: None,
            snippet: None,
            suggestion: None,
        }
    }

    pub fn info(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Info,
            message: message.into(),
            span: None,
            snippet: None,
            suggestion: None,
        }
    }

    pub fn with_span(mut self, span: SourceSpan) -> Self {
        self.span = Some(span);
        self
    }

    pub fn with_snippet(mut self, snippet: impl Into<String>) -> Self {
        self.snippet = Some(snippet.into());
        self
    }

    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]: {}", self.severity, self.code, self.message)?;
        if let Some(span) = &self.span {
            write!(f, "\n  --> {}:{}:{}", span.file, span.line, span.column)?;
        }
        if let Some(snippet) = &self.snippet {
            write!(f, "\n   | {}", snippet)?;
        }
        if let Some(suggestion) = &self.suggestion {
            write!(f, "\n   = help: {}", suggestion)?;
        }
        Ok(())
    }
}

/// Summary of how cleanly a React/TypeScript app ports to native Rust.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortabilityReport {
    pub app_name: String,
    pub total_files: usize,
    pub total_components: usize,
    pub total_routes: usize,
    pub total_hooks: usize,
    pub escape_hatches: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub portability_score: f32,
    pub diagnostics: Vec<Diagnostic>,
}

impl PortabilityReport {
    const ERROR_PENALTY: f32 = 10.0;
    const WARNING_PENALTY: f32 = 2.0;

    /// Build a portability report from an [`AppIR`](crate::AppIR).
    ///
    /// `portability_score` starts at `100.0`, subtracts `10.0` per error and
    /// `2.0` per warning, and is clamped to `0.0..=100.0`.
    pub fn from_app(app: &crate::AppIR) -> Self {
        let mut error_count = 0usize;
        let mut warning_count = 0usize;
        let mut info_count = 0usize;

        for diag in &app.diagnostics {
            match diag.severity {
                Severity::Error => error_count += 1,
                Severity::Warning => warning_count += 1,
                Severity::Info => info_count += 1,
            }
        }

        let penalty = (error_count as f32 * Self::ERROR_PENALTY)
            + (warning_count as f32 * Self::WARNING_PENALTY);
        let portability_score = (100.0 - penalty).clamp(0.0, 100.0);

        Self {
            app_name: app.name.clone(),
            total_files: app.source_files.len(),
            total_components: app.components.len(),
            total_routes: app.routes.len(),
            total_hooks: app.count_hooks(),
            escape_hatches: app.count_escape_hatches(),
            error_count,
            warning_count,
            info_count,
            portability_score,
            diagnostics: app.diagnostics.clone(),
        }
    }
}

impl fmt::Display for PortabilityReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Portability Report: {} ({:.1}%)",
            self.app_name, self.portability_score
        )?;
        writeln!(
            f,
            "  Files: {} | Components: {} | Routes: {} | Hooks: {} | Escape hatches: {}",
            self.total_files,
            self.total_components,
            self.total_routes,
            self.total_hooks,
            self.escape_hatches
        )?;
        write!(
            f,
            "  Diagnostics: {} error(s), {} warning(s), {} info",
            self.error_count, self.warning_count, self.info_count
        )?;
        for diag in &self.diagnostics {
            write!(f, "\n\n{}", diag)?;
        }
        Ok(())
    }
}
