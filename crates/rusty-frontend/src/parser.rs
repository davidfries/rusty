use oxc_allocator::Allocator;
use oxc_ast::ast::Program;
use oxc_parser::{Parser, ParserReturn};
use oxc_span::{SourceType, Span};
use rusty_ir::{Diagnostic, SourceSpan};

/// A `// @rusty-native: ...` directive comment extracted from source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDirective {
    pub line: usize,
    pub column: usize,
    pub text: String,
    pub snippet: String,
}

/// Source text wrapper with precomputed line start offsets for fast span-to-line/column conversion.
#[derive(Debug, Clone)]
pub struct SourceFile<'a> {
    pub path: &'a str,
    pub source: &'a str,
    line_starts: Vec<usize>,
    pub directives: Vec<NativeDirective>,
}

impl<'a> SourceFile<'a> {
    pub fn new(path: &'a str, source: &'a str) -> Self {
        let mut line_starts = vec![0];
        for (idx, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        let directives = extract_native_directives(source);
        Self {
            path,
            source,
            line_starts,
            directives,
        }
    }

    /// Convert a byte offset into a 1-based `(line, column)` pair.
    pub fn offset_to_line_col(&self, offset: u32) -> (usize, usize) {
        let target = (offset as usize).min(self.source.len());
        let line_idx = match self.line_starts.binary_search(&target) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let col = self.source[line_start..target].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Convert an Oxc `Span` into a 1-based `SourceSpan`.
    pub fn source_span(&self, span: Span) -> SourceSpan {
        let (line, column) = self.offset_to_line_col(span.start);
        let length = span.end.saturating_sub(span.start) as usize;
        SourceSpan {
            file: self.path.to_string(),
            line,
            column,
            length,
        }
    }

    /// Return the trimmed source line containing `span.start`.
    pub fn line_snippet(&self, span: Span) -> String {
        let (line, _) = self.offset_to_line_col(span.start);
        self.line_text(line).trim().to_string()
    }

    /// Return the raw text for a 1-based line number (without trailing `\r`/`\n`).
    pub fn line_text(&self, line: usize) -> &str {
        if line == 0 || line > self.line_starts.len() {
            return "";
        }
        let start = self.line_starts[line - 1];
        let end = self
            .line_starts
            .get(line)
            .copied()
            .unwrap_or(self.source.len());
        self.source[start..end].trim_end_matches(['\r', '\n'])
    }

    /// Slice the source text covered by `span`, clamping cleanly to char boundaries.
    pub fn slice_span(&self, span: Span) -> &str {
        let start = (span.start as usize).min(self.source.len());
        let end = (span.end as usize).min(self.source.len()).max(start);
        let start = floor_char_boundary(self.source, start);
        let end = ceil_char_boundary(self.source, end);
        &self.source[start..end]
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Extract all `// @rusty-native: ...` comments with 1-based line/column positions.
pub fn extract_native_directives(source: &str) -> Vec<NativeDirective> {
    let marker = "@rusty-native:";
    let mut directives = Vec::new();

    for (idx, raw_line) in source.lines().enumerate() {
        let Some(comment_pos) = raw_line.find("//") else {
            continue;
        };
        let comment = &raw_line[comment_pos + 2..];
        let Some(marker_pos) = comment.find(marker) else {
            continue;
        };
        let text = comment[marker_pos + marker.len()..].trim().to_string();
        let column = raw_line[..comment_pos].chars().count() + 1;
        directives.push(NativeDirective {
            line: idx + 1,
            column,
            text,
            snippet: raw_line.trim().to_string(),
        });
    }

    directives
}

/// Parse a JS/TS/JSX/TSX source file using Oxc, collecting parse errors as `RUSTY_PARSE` diagnostics.
pub fn parse_ast<'a>(
    allocator: &'a Allocator,
    source_file: &SourceFile<'a>,
) -> (Program<'a>, Vec<Diagnostic>) {
    let source_type = SourceType::from_path(source_file.path).unwrap_or_else(|_| {
        SourceType::default()
            .with_typescript(true)
            .with_jsx(true)
            .with_module(true)
    });
    let ParserReturn {
        program, errors, ..
    } = Parser::new(allocator, source_file.source, source_type).parse();

    let diagnostics = errors
        .into_iter()
        .map(|err| {
            let message = err.to_string();
            let mut diag = Diagnostic::error("RUSTY_PARSE", message);
            if let Some(label) = err.labels.as_ref().and_then(|labels| labels.first()) {
                let start = label.offset() as u32;
                let len = label.len() as u32;
                let span = Span::new(start, start.saturating_add(len));
                diag = diag
                    .with_span(source_file.source_span(span))
                    .with_snippet(source_file.line_snippet(span));
            }
            diag
        })
        .collect();

    (program, diagnostics)
}
