//! Pure-Rust JavaScript `RegExp` engine with zero external dependencies.
//!
//! Supports literals, `.`, character classes (`[abc]`, `[a-z]`, `[^...]`), shorthand classes
//! (`\d`, `\D`, `\w`, `\W`, `\s`, `\S`), anchors (`^`, `$`, `\b`, `\B`), common escapes,
//! greedy and lazy quantifiers (`*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`), capturing `(...)` and
//! non-capturing `(?:...)` groups, alternation (`|`), and the `g`, `i`, `m`, `s` flags.

/// Pure-Rust JavaScript regular expression engine mirroring `RegExp`.
#[derive(Debug, Clone, PartialEq)]
pub struct JsRegExp {
    pub source: String,
    pub flags: String,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    expr: Expr,
    group_count: usize,
}

impl std::fmt::Display for JsRegExp {
    /// JS `regexp.toString()` shape: `/source/flags`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "/{}/{}", self.source, self.flags)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Expr(Vec<Vec<Item>>);

#[derive(Debug, Clone, PartialEq)]
struct Item {
    atom: Atom,
    min: usize,
    max: Option<usize>,
    lazy: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Atom {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    AnchorStart,
    AnchorEnd,
    WordBoundary,
    NonWordBoundary,
    Group {
        index: Option<usize>,
        expr: Expr,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

impl JsRegExp {
    /// Compile a JavaScript regex pattern and flags string (e.g. `JsRegExp::new("\\s+", "g")`).
    pub fn new(pattern: impl Into<String>, flags: impl Into<String>) -> Self {
        let source = pattern.into();
        let flags = flags.into();
        let global = flags.contains('g');
        let ignore_case = flags.contains('i');
        let multiline = flags.contains('m');
        let dot_all = flags.contains('s');

        let chars: Vec<char> = source.chars().collect();
        let mut parser = Parser {
            chars: &chars,
            pos: 0,
            group_count: 0,
        };
        let expr = parser.parse_expr(false);
        let group_count = parser.group_count;

        Self {
            source,
            flags,
            global,
            ignore_case,
            multiline,
            dot_all,
            expr,
            group_count,
        }
    }

    /// Return `true` if the pattern matches anywhere in `input`.
    pub fn test(&self, input: &str) -> bool {
        let chars: Vec<char> = input.chars().collect();
        self.find_first(&chars, 0).is_some()
    }

    /// Execute the regex against `input`, returning `[full_match, group1, group2, ...]`.
    pub fn exec(&self, input: &str) -> Option<Vec<String>> {
        let chars: Vec<char> = input.chars().collect();
        let offsets = char_byte_offsets(input, chars.len());
        let caps = self.find_first(&chars, 0)?;
        Some(extract_captures(input, &offsets, &caps))
    }

    /// Mirror `input.match(regex)`: returns all full matches when `global`, else same as [`Self::exec`].
    pub fn match_str(&self, input: &str) -> Option<Vec<String>> {
        if !self.global {
            return self.exec(input);
        }
        let chars: Vec<char> = input.chars().collect();
        let offsets = char_byte_offsets(input, chars.len());
        let mut results = Vec::new();
        let mut search_pos = 0usize;

        while search_pos <= chars.len() {
            let Some(caps) = self.find_first(&chars, search_pos) else {
                break;
            };
            let Some((start, end)) = caps.first().copied().flatten() else {
                break;
            };
            results.push(input[offsets[start]..offsets[end]].to_string());
            if end == start {
                search_pos = start + 1;
            } else {
                search_pos = end;
            }
        }

        if results.is_empty() {
            None
        } else {
            Some(results)
        }
    }

    /// Mirror `input.replace(regex, replacement)` with `$&`, `$1`..`$9`, and `$$` expansion.
    /// Replaces all non-overlapping matches when `global` is set, otherwise only the first match.
    pub fn replace_str(&self, input: &str, replacement: &str) -> String {
        self.replace_impl(input, replacement, self.global)
    }

    /// Replace all non-overlapping matches regardless of the `global` flag.
    pub fn replace_all_str(&self, input: &str, replacement: &str) -> String {
        self.replace_impl(input, replacement, true)
    }

    /// Mirror `input.split(regex)`, splitting on every non-overlapping match.
    pub fn split_str(&self, input: &str) -> Vec<String> {
        let chars: Vec<char> = input.chars().collect();
        let offsets = char_byte_offsets(input, chars.len());
        let mut parts = Vec::new();
        let mut last = 0usize;
        let mut search_pos = 0usize;

        while search_pos <= chars.len() {
            let Some(caps) = self.find_first(&chars, search_pos) else {
                break;
            };
            let Some((start, end)) = caps.first().copied().flatten() else {
                break;
            };
            if start == end {
                if start == chars.len() {
                    break;
                }
                if start == last {
                    search_pos = start + 1;
                    continue;
                }
                parts.push(input[offsets[last]..offsets[start]].to_string());
                last = start;
                search_pos = start + 1;
            } else {
                parts.push(input[offsets[last]..offsets[start]].to_string());
                last = end;
                search_pos = end;
            }
        }

        parts.push(input[offsets[last]..offsets[chars.len()]].to_string());
        parts
    }

    /// Mirror `input.search(regex)`, returning the match character index or `-1.0`.
    pub fn search_str(&self, input: &str) -> f64 {
        let chars: Vec<char> = input.chars().collect();
        match self
            .find_first(&chars, 0)
            .and_then(|c| c.first().copied().flatten())
        {
            Some((start, _)) => start as f64,
            None => -1.0,
        }
    }

    fn replace_impl(&self, input: &str, replacement: &str, all: bool) -> String {
        let chars: Vec<char> = input.chars().collect();
        let offsets = char_byte_offsets(input, chars.len());
        let mut out = String::with_capacity(input.len());
        let mut last = 0usize;
        let mut search_pos = 0usize;

        while search_pos <= chars.len() {
            let Some(caps) = self.find_first(&chars, search_pos) else {
                break;
            };
            let Some((start, end)) = caps.first().copied().flatten() else {
                break;
            };
            out.push_str(&input[offsets[last]..offsets[start]]);
            let captured = extract_captures(input, &offsets, &caps);
            expand_replacement(replacement, &captured, &mut out);
            last = end;
            if !all {
                break;
            }
            if end == start {
                if start == chars.len() {
                    break;
                }
                out.push(chars[start]);
                last = start + 1;
                search_pos = start + 1;
            } else {
                search_pos = end;
            }
        }

        out.push_str(&input[offsets[last]..offsets[chars.len()]]);
        out
    }

    fn find_first(&self, chars: &[char], from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let matcher = Matcher { regex: self, chars };
        for start in from..=chars.len() {
            let mut caps = vec![None; self.group_count + 1];
            if let Some(end) = matcher.match_expr(&self.expr, start, &mut caps, &|p, _| Some(p)) {
                caps[0] = Some((start, end));
                return Some(caps);
            }
        }
        None
    }
}

fn char_byte_offsets(input: &str, char_len: usize) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(char_len + 1);
    for (idx, _) in input.char_indices() {
        offsets.push(idx);
    }
    offsets.push(input.len());
    offsets
}

fn extract_captures(
    input: &str,
    offsets: &[usize],
    caps: &[Option<(usize, usize)>],
) -> Vec<String> {
    caps.iter()
        .map(|slot| match *slot {
            Some((s, e)) => input[offsets[s]..offsets[e]].to_string(),
            None => String::new(),
        })
        .collect()
}

fn expand_replacement(template: &str, captures: &[String], out: &mut String) {
    let mut iter = template.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch == '$' {
            match iter.peek().copied() {
                Some('$') => {
                    iter.next();
                    out.push('$');
                }
                Some('&') => {
                    iter.next();
                    if let Some(full) = captures.first() {
                        out.push_str(full);
                    }
                }
                Some(d @ '1'..='9') => {
                    iter.next();
                    let idx = (d as u8 - b'0') as usize;
                    if let Some(group) = captures.get(idx) {
                        out.push_str(group);
                    } else {
                        out.push('$');
                        out.push(d);
                    }
                }
                _ => out.push('$'),
            }
        } else {
            out.push(ch);
        }
    }
}

// ---------------------------------------------------------------------------
// Backtracking Matcher
// ---------------------------------------------------------------------------

struct Matcher<'a> {
    regex: &'a JsRegExp,
    chars: &'a [char],
}

type Cont<'a> = dyn Fn(usize, &mut [Option<(usize, usize)>]) -> Option<usize> + 'a;

impl<'a> Matcher<'a> {
    fn match_expr(
        &self,
        expr: &Expr,
        pos: usize,
        caps: &mut [Option<(usize, usize)>],
        next: &Cont<'_>,
    ) -> Option<usize> {
        for branch in &expr.0 {
            let saved = caps.to_vec();
            if let Some(end) = self.match_seq(branch, pos, caps, next) {
                return Some(end);
            }
            caps.copy_from_slice(&saved);
        }
        None
    }

    fn match_seq(
        &self,
        items: &[Item],
        pos: usize,
        caps: &mut [Option<(usize, usize)>],
        next: &Cont<'_>,
    ) -> Option<usize> {
        let Some((first, rest)) = items.split_first() else {
            return next(pos, caps);
        };
        self.match_item(first, 0, pos, caps, &|p, c| {
            self.match_seq(rest, p, c, next)
        })
    }

    fn match_item(
        &self,
        item: &Item,
        count: usize,
        pos: usize,
        caps: &mut [Option<(usize, usize)>],
        next: &Cont<'_>,
    ) -> Option<usize> {
        if count < item.min {
            let saved = caps.to_vec();
            let res = self.match_atom(&item.atom, pos, caps, &|p, c| {
                self.match_item(item, count + 1, p, c, next)
            });
            if res.is_none() {
                caps.copy_from_slice(&saved);
            }
            return res;
        }

        let can_repeat = item.max.is_none_or(|m| count < m);

        if item.lazy {
            let saved = caps.to_vec();
            if let Some(end) = next(pos, caps) {
                return Some(end);
            }
            caps.copy_from_slice(&saved);
            if can_repeat {
                let saved2 = caps.to_vec();
                let res = self.match_atom(&item.atom, pos, caps, &|p, c| {
                    if p == pos {
                        return None;
                    }
                    self.match_item(item, count + 1, p, c, next)
                });
                if res.is_none() {
                    caps.copy_from_slice(&saved2);
                }
                return res;
            }
            None
        } else {
            if can_repeat {
                let saved = caps.to_vec();
                if let Some(end) = self.match_atom(&item.atom, pos, caps, &|p, c| {
                    if p == pos {
                        return None;
                    }
                    self.match_item(item, count + 1, p, c, next)
                }) {
                    return Some(end);
                }
                caps.copy_from_slice(&saved);
            }
            next(pos, caps)
        }
    }

    fn match_atom(
        &self,
        atom: &Atom,
        pos: usize,
        caps: &mut [Option<(usize, usize)>],
        next: &Cont<'_>,
    ) -> Option<usize> {
        match atom {
            Atom::Literal(expected) => {
                let ch = *self.chars.get(pos)?;
                if chars_eq(ch, *expected, self.regex.ignore_case) {
                    next(pos + 1, caps)
                } else {
                    None
                }
            }
            Atom::Any => {
                let ch = *self.chars.get(pos)?;
                if self.regex.dot_all || ch != '\n' {
                    next(pos + 1, caps)
                } else {
                    None
                }
            }
            Atom::Class { negated, items } => {
                let ch = *self.chars.get(pos)?;
                let matched = items
                    .iter()
                    .any(|it| match_class_item(it, ch, self.regex.ignore_case));
                if matched != *negated {
                    next(pos + 1, caps)
                } else {
                    None
                }
            }
            Atom::AnchorStart => {
                let at_start =
                    pos == 0 || (self.regex.multiline && self.chars.get(pos - 1) == Some(&'\n'));
                if at_start { next(pos, caps) } else { None }
            }
            Atom::AnchorEnd => {
                let at_end = pos == self.chars.len()
                    || (self.regex.multiline && self.chars.get(pos) == Some(&'\n'));
                if at_end { next(pos, caps) } else { None }
            }
            Atom::WordBoundary => {
                if self.is_word_boundary(pos) {
                    next(pos, caps)
                } else {
                    None
                }
            }
            Atom::NonWordBoundary => {
                if !self.is_word_boundary(pos) {
                    next(pos, caps)
                } else {
                    None
                }
            }
            Atom::Group { index, expr } => {
                if let Some(idx) = *index {
                    let prev_cap = caps.get(idx).copied().flatten();
                    self.match_expr(expr, pos, caps, &|p, c| {
                        if idx < c.len() {
                            c[idx] = Some((pos, p));
                        }
                        let inner = next(p, c);
                        if inner.is_none() && idx < c.len() {
                            c[idx] = prev_cap;
                        }
                        inner
                    })
                } else {
                    self.match_expr(expr, pos, caps, next)
                }
            }
        }
    }

    fn is_word_boundary(&self, pos: usize) -> bool {
        let before = pos
            .checked_sub(1)
            .and_then(|i| self.chars.get(i))
            .is_some_and(|c| is_word_char(*c));
        let after = self.chars.get(pos).is_some_and(|c| is_word_char(*c));
        before != after
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_space_char(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c' | '\x0b') || c.is_whitespace()
}

fn chars_eq(a: char, b: char, ignore_case: bool) -> bool {
    if a == b {
        return true;
    }
    if !ignore_case {
        return false;
    }
    a.to_lowercase().eq(b.to_lowercase())
}

fn match_class_item(item: &ClassItem, ch: char, ignore_case: bool) -> bool {
    match *item {
        ClassItem::Single(expected) => chars_eq(ch, expected, ignore_case),
        ClassItem::Range(lo, hi) => {
            if ch >= lo && ch <= hi {
                return true;
            }
            if !ignore_case {
                return false;
            }
            ch.to_lowercase().any(|c| c >= lo && c <= hi)
                || ch.to_uppercase().any(|c| c >= lo && c <= hi)
        }
        ClassItem::Digit => ch.is_ascii_digit(),
        ClassItem::NonDigit => !ch.is_ascii_digit(),
        ClassItem::Word => is_word_char(ch),
        ClassItem::NonWord => !is_word_char(ch),
        ClassItem::Space => is_space_char(ch),
        ClassItem::NonSpace => !is_space_char(ch),
    }
}

// ---------------------------------------------------------------------------
// Recursive-Descent Parser
// ---------------------------------------------------------------------------

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    group_count: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_expr(&mut self, in_group: bool) -> Expr {
        let mut branches = Vec::new();
        loop {
            branches.push(self.parse_branch(in_group));
            match self.peek() {
                Some('|') => {
                    self.next();
                }
                Some(')') if in_group => {
                    self.next();
                    break;
                }
                None => break,
                _ => break,
            }
        }
        Expr(branches)
    }

    fn parse_branch(&mut self, in_group: bool) -> Vec<Item> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || (in_group && ch == ')') {
                break;
            }
            let atom = self.parse_atom();
            let (min, max, lazy) = if is_quantifiable(&atom) {
                self.parse_quantifier()
            } else {
                (1, Some(1), false)
            };
            items.push(Item {
                atom,
                min,
                max,
                lazy,
            });
        }
        items
    }

    fn parse_atom(&mut self) -> Atom {
        let Some(ch) = self.next() else {
            return Atom::Literal('\0');
        };
        match ch {
            '.' => Atom::Any,
            '^' => Atom::AnchorStart,
            '$' => Atom::AnchorEnd,
            '\\' => self.parse_escape(),
            '[' => self.parse_class(),
            '(' => self.parse_group(),
            other => Atom::Literal(other),
        }
    }

    fn parse_escape(&mut self) -> Atom {
        let Some(ch) = self.next() else {
            return Atom::Literal('\\');
        };
        match ch {
            'n' => Atom::Literal('\n'),
            'r' => Atom::Literal('\r'),
            't' => Atom::Literal('\t'),
            'f' => Atom::Literal('\x0c'),
            'v' => Atom::Literal('\x0b'),
            '0' => Atom::Literal('\0'),
            'd' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Digit],
            },
            'D' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonDigit],
            },
            'w' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Word],
            },
            'W' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonWord],
            },
            's' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Space],
            },
            'S' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonSpace],
            },
            'b' => Atom::WordBoundary,
            'B' => Atom::NonWordBoundary,
            other => Atom::Literal(other),
        }
    }

    fn parse_class(&mut self) -> Atom {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;

        while let Some(ch) = self.peek() {
            if ch == ']' && !first {
                self.next();
                break;
            }
            first = false;
            let item = self.parse_class_atom();
            if let ClassItem::Single(lo) = item
                && self.peek() == Some('-')
                && self.chars.get(self.pos + 1).is_some_and(|&c| c != ']')
            {
                let dash_pos = self.pos;
                self.next(); // consume '-'
                let end_item = self.parse_class_atom();
                if let ClassItem::Single(hi) = end_item {
                    items.push(ClassItem::Range(lo, hi));
                } else {
                    self.pos = dash_pos;
                    items.push(ClassItem::Single(lo));
                }
            } else {
                items.push(item);
            }
        }

        Atom::Class { negated, items }
    }

    fn parse_class_atom(&mut self) -> ClassItem {
        let Some(ch) = self.next() else {
            return ClassItem::Single('\\');
        };
        if ch == '\\' {
            let Some(esc) = self.next() else {
                return ClassItem::Single('\\');
            };
            match esc {
                'n' => ClassItem::Single('\n'),
                'r' => ClassItem::Single('\r'),
                't' => ClassItem::Single('\t'),
                'f' => ClassItem::Single('\x0c'),
                'v' => ClassItem::Single('\x0b'),
                '0' => ClassItem::Single('\0'),
                'd' => ClassItem::Digit,
                'D' => ClassItem::NonDigit,
                'w' => ClassItem::Word,
                'W' => ClassItem::NonWord,
                's' => ClassItem::Space,
                'S' => ClassItem::NonSpace,
                other => ClassItem::Single(other),
            }
        } else {
            ClassItem::Single(ch)
        }
    }

    fn parse_group(&mut self) -> Atom {
        let index = if self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':') {
            self.pos += 2;
            None
        } else {
            self.group_count += 1;
            Some(self.group_count)
        };
        let expr = self.parse_expr(true);
        Atom::Group { index, expr }
    }

    fn parse_quantifier(&mut self) -> (usize, Option<usize>, bool) {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.next();
                (0, None)
            }
            Some('+') => {
                self.next();
                (1, None)
            }
            Some('?') => {
                self.next();
                (0, Some(1))
            }
            Some('{') => match self.try_parse_brace_quantifier() {
                Some(bounds) => bounds,
                None => return (1, Some(1), false),
            },
            _ => return (1, Some(1), false),
        };
        let lazy = if self.peek() == Some('?') {
            self.next();
            true
        } else {
            false
        };
        (min, max, lazy)
    }

    fn try_parse_brace_quantifier(&mut self) -> Option<(usize, Option<usize>)> {
        let saved = self.pos;
        if self.next() != Some('{') {
            return None;
        }
        let Some(min) = self.parse_usize() else {
            self.pos = saved;
            return None;
        };
        match self.peek() {
            Some('}') => {
                self.next();
                Some((min, Some(min)))
            }
            Some(',') => {
                self.next();
                if self.peek() == Some('}') {
                    self.next();
                    Some((min, None))
                } else {
                    let max = self.parse_usize();
                    if let Some(max_val) = max
                        && max_val >= min
                        && self.peek() == Some('}')
                    {
                        self.next();
                        Some((min, Some(max_val)))
                    } else {
                        self.pos = saved;
                        None
                    }
                }
            }
            _ => {
                self.pos = saved;
                None
            }
        }
    }

    fn parse_usize(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut val: usize = 0;
        while let Some(ch) = self.peek() {
            if let Some(d) = ch.to_digit(10) {
                val = val.checked_mul(10)?.checked_add(d as usize)?;
                self.next();
            } else {
                break;
            }
        }
        if self.pos == start { None } else { Some(val) }
    }
}

fn is_quantifiable(atom: &Atom) -> bool {
    !matches!(
        atom,
        Atom::AnchorStart | Atom::AnchorEnd | Atom::WordBoundary | Atom::NonWordBoundary
    )
}
