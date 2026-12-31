//! Mapping Rusty/oxc UTF-8 byte spans onto tsrs's AST nodes and UTF-16 positions.

use std::collections::HashMap;

use tsrs_ast::{Node, SourceFile, is_type_node_kind};
use tsrs_core::P;

/// Lazily built per-source-file index of exact AST spans (in UTF-8 bytes).
///
/// oxc `Span` offsets and tsrs `Node` offsets are both UTF-8 byte offsets into the original source text.
/// tsrs `Node::pos()` includes leading trivia (whitespace/comments), whereas oxc `span.start` starts at
/// the first token, so keys normalize `pos` through `skip_trivia`.
pub(crate) struct FileSpanIndex {
    exact_spans: HashMap<(u32, u32), P<Node>>,
    type_spans: HashMap<(u32, u32), P<Node>>,
}

impl FileSpanIndex {
    pub(crate) fn build(file: P<SourceFile>) -> Self {
        let text = file.text();
        let mut exact_spans = HashMap::new();
        let mut type_spans = HashMap::new();
        collect_spans(file.as_node(), text, &mut exact_spans, &mut type_spans);
        Self {
            exact_spans,
            type_spans,
        }
    }

    pub(crate) fn get(&self, start_byte: u32, end_byte: u32) -> Option<P<Node>> {
        self.exact_spans.get(&(start_byte, end_byte)).copied()
    }

    pub(crate) fn get_type_node(&self, start_byte: u32, end_byte: u32) -> Option<P<Node>> {
        self.type_spans
            .get(&(start_byte, end_byte))
            .copied()
            .or_else(|| self.get(start_byte, end_byte))
    }
}

fn collect_spans(
    node: P<Node>,
    text: &str,
    map: &mut HashMap<(u32, u32), P<Node>>,
    type_map: &mut HashMap<(u32, u32), P<Node>>,
) {
    if let (Some(p), Some(e)) = (node.pos().source_offset(), node.end().source_offset())
        && p <= e
        && e as usize <= text.len()
    {
        let start = tsrs_scanner::skip_trivia(text, p);
        if start <= e {
            // Pre-order traversal: keep the outermost node for an identical span.
            map.entry((start, e)).or_insert(node);
            if is_type_node_kind(node.kind()) {
                type_map.entry((start, e)).or_insert(node);
            }
        }
    }
    node.for_each_child_static(&mut |child| {
        collect_spans(child, text, map, type_map);
        false
    });
}

/// Pick the node to use for a span query, or `None` when no exact span match exists.
pub(crate) fn node_for_span(
    index: &FileSpanIndex,
    start_byte: u32,
    end_byte: u32,
    prefer_type_node: bool,
) -> Option<P<Node>> {
    if prefer_type_node {
        index.get_type_node(start_byte, end_byte)
    } else {
        index.get(start_byte, end_byte)
    }
}

/// Convert a UTF-8 byte offset to a UTF-16 code-unit offset using tsrs's own `PositionMap`.
pub(crate) fn byte_to_utf16(file: P<SourceFile>, byte_offset: u32) -> u32 {
    file.get_position_map().utf8_to_utf16(byte_offset)
}

/// Fallback UTF-8 byte -> UTF-16 position conversion for source text not owned by tsrs.
pub fn byte_to_utf16_in_text(text: &str, byte_offset: u32) -> u32 {
    let mut target = byte_offset.min(text.len() as u32) as usize;
    while target > 0 && !text.is_char_boundary(target) {
        target -= 1;
    }
    text[..target].chars().map(|c| c.len_utf16() as u32).sum()
}

/// Convert 1-based `(line, column)` (column counted in Unicode scalar values / chars) to a UTF-8 byte offset.
pub fn line_col_to_byte(text: &str, line: u32, column: u32) -> Option<u32> {
    if line == 0 || column == 0 {
        return None;
    }
    let mut current_line = 1u32;
    let mut line_start = 0usize;
    if line != 1 {
        for (idx, ch) in text.char_indices() {
            if ch == '\n' {
                current_line += 1;
                line_start = idx + 1;
                if current_line == line {
                    break;
                }
            }
        }
        if current_line != line {
            return None;
        }
    }
    let rest = &text[line_start..];
    let line_end_rel = rest.find('\n').unwrap_or(rest.len());
    let line_slice = &rest[..line_end_rel];
    let byte_in_line: usize = line_slice
        .char_indices()
        .nth((column - 1) as usize)
        .map_or(line_slice.len(), |(b, _)| b);
    Some((line_start + byte_in_line) as u32)
}

/// Convert a UTF-8 byte offset to 1-based `(line, column)` (column in Unicode scalar values).
pub fn byte_to_line_col(text: &str, byte_offset: u32) -> (u32, u32) {
    let mut target = byte_offset.min(text.len() as u32) as usize;
    while target > 0 && !text.is_char_boundary(target) {
        target -= 1;
    }
    let prefix = &text[..target];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() as u32 + 1;
    let last_line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let col = prefix[last_line_start..].chars().count() as u32 + 1;
    (line, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_and_line_col_with_non_bmp_chars() {
        let text = "const a = \"🌦️\"; let p: Point = { x: 1, y: 2 }; p.x";
        let p_px = text.rfind("p.x").unwrap();
        // Byte offset of `x` in `p.x`
        let x_byte = (p_px + 2) as u32;
        // Prefix has `🌦️` (4 UTF-8 bytes, 2 UTF-16 units) -> byte offset and UTF-16 differ by 2.
        let utf16 = byte_to_utf16_in_text(text, x_byte);
        let expected: u32 = text[..x_byte as usize]
            .chars()
            .map(|c| c.len_utf16() as u32)
            .sum();
        assert_eq!(utf16, expected);
        assert!(utf16 < x_byte);
        let (line, col) = byte_to_line_col(text, x_byte);
        assert_eq!(line, 1);
        assert_eq!(line_col_to_byte(text, line, col), Some(x_byte));
    }
}
