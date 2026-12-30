use serde::{Deserialize, Serialize};

/// TypeScript type lowered into a Rust-oriented intermediate representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeIR {
    String,
    Number,
    Bool,
    Void,
    Null,
    Array(Box<TypeIR>),
    Tuple(Vec<TypeIR>),
    Option(Box<TypeIR>),
    Map(Box<TypeIR>, Box<TypeIR>),
    InlineStruct(Vec<FieldDef>),
    Named(String),
    Callback {
        params: Vec<TypeIR>,
        ret: Box<TypeIR>,
    },
    JsonValue,
    Any,
}

/// Struct field definition mapped from a TypeScript interface/object type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDef {
    pub name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
}

/// Named type declaration lowered from TypeScript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeDef {
    Struct {
        name: String,
        fields: Vec<FieldDef>,
        exported: bool,
    },
    Enum {
        name: String,
        variants: Vec<String>,
        exported: bool,
    },
    Alias {
        name: String,
        target: TypeIR,
        exported: bool,
    },
}

/// Convert a camelCase, PascalCase, kebab-case, or spaced identifier into `snake_case`.
pub fn to_snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut prev_is_upper = false;
    let mut prev_is_lower_or_digit = false;

    while let Some(ch) = chars.next() {
        if !ch.is_alphanumeric() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_is_upper = false;
            prev_is_lower_or_digit = false;
        } else if ch.is_uppercase() {
            let next_is_lower = chars.peek().is_some_and(|n| n.is_lowercase());
            if !out.is_empty()
                && !out.ends_with('_')
                && (prev_is_lower_or_digit || (prev_is_upper && next_is_lower))
            {
                out.push('_');
            }
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_is_upper = true;
            prev_is_lower_or_digit = false;
        } else {
            out.push(ch);
            prev_is_upper = false;
            prev_is_lower_or_digit = true;
        }
    }

    while out.ends_with('_') {
        out.pop();
    }

    out
}

/// Convert a snake_case, kebab-case, camelCase, or spaced identifier into `PascalCase`.
pub fn to_pascal_case(s: &str) -> String {
    let snake = to_snake_case(s);
    let mut out = String::with_capacity(snake.len());

    for segment in snake.split('_').filter(|seg| !seg.is_empty()) {
        let mut chars = segment.chars();
        if let Some(first) = chars.next() {
            for upper in first.to_uppercase() {
                out.push(upper);
            }
            out.push_str(chars.as_str());
        }
    }

    out
}

/// Ensure a string is a valid, non-keyword Rust identifier by escaping keywords with a trailing `_`.
pub fn sanitize_rust_ident(s: &str) -> String {
    if s.is_empty() {
        return "_".to_string();
    }

    let mut sanitized: String = s
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();

    if sanitized.starts_with(|ch: char| ch.is_ascii_digit()) {
        sanitized.insert(0, '_');
    }

    if is_rust_keyword(&sanitized) {
        sanitized.push('_');
    }

    sanitized
}

fn is_rust_keyword(ident: &str) -> bool {
    matches!(
        ident,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "gen"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
    )
}
