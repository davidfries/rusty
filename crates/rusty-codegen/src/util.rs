use rusty_ir::{sanitize_rust_ident, to_pascal_case, to_snake_case};

/// Convert an arbitrary project name into a valid kebab-case Cargo crate name.
pub fn sanitize_crate_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;

    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }

    if out.is_empty() {
        return "rusty-app".to_string();
    }

    if out.starts_with(|ch: char| ch.is_ascii_digit()) {
        out.insert_str(0, "app-");
    }

    out
}

/// Convert a kebab-case Cargo crate name into its Rust module/crate identifier.
pub fn crate_ident(crate_name: &str) -> String {
    sanitize_rust_ident(&crate_name.replace('-', "_"))
}

/// Convert a JS/TS variable, field, or function name into a safe Rust `snake_case` identifier.
pub fn var_ident(name: &str) -> String {
    let snake = to_snake_case(name);
    if snake.is_empty() {
        return "_".to_string();
    }
    sanitize_rust_ident(&snake)
}

/// Convert a component name into its generated module/function `snake_case` name.
pub fn component_fn_name(name: &str) -> String {
    var_ident(name)
}

/// Convert a component name into its generated props struct `PascalCase` name.
pub fn default_props_struct_name(component_name: &str) -> String {
    format!("{}Props", to_pascal_case(component_name))
}

/// Convert a module-level constant name into its helper function name.
pub fn const_fn_name(name: &str) -> String {
    format!("const_{}", var_ident(name))
}

/// Sanitize a Rust type name while preserving PascalCase casing and escaping std prelude collisions.
pub fn type_ident(name: &str) -> String {
    let s = sanitize_rust_ident(name);
    match s.as_str() {
        "Box" | "Option" | "Result" | "Vec" | "String" | "Copy" | "Clone" | "Send" | "Sync"
        | "Default" | "Debug" | "Drop" | "Fn" | "FnMut" | "FnOnce" | "From" | "Into"
        | "Iterator" | "PartialEq" | "Eq" | "PartialOrd" | "Ord" | "Sized" | "Unpin" | "AsRef"
        | "AsMut" | "ToOwned" | "ToString" | "TryFrom" | "TryInto" | "Future" => {
            format!("{s}_")
        }
        _ => s,
    }
}

/// Escape text so it can be placed inside a standard Rust double-quoted string literal.
pub fn escape_rust_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_ascii_control() => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Escape text for placement inside a Rust `format!(...)` literal (also escaping `{` and `}`).
pub fn escape_format_literal(s: &str) -> String {
    escape_rust_string(s).replace('{', "{{").replace('}', "}}")
}

/// Format text as a Rust raw string literal (`r#"..."#`), choosing enough `#` delimiters.
pub fn rust_raw_string(s: &str) -> String {
    let mut hashes = 1usize;
    loop {
        let closing = format!("\"{}", "#".repeat(hashes));
        if !s.contains(&closing) {
            let fence = "#".repeat(hashes);
            return format!("r{fence}\"{s}\"{fence}");
        }
        hashes += 1;
    }
}

/// Format an `f64` as a readable, valid Rust `_f64` literal.
pub fn format_f64(n: f64) -> String {
    if n.is_nan() {
        return "f64::NAN".to_string();
    }
    if n.is_infinite() {
        return if n.is_sign_negative() {
            "f64::NEG_INFINITY".to_string()
        } else {
            "f64::INFINITY".to_string()
        };
    }
    let normalized = if n == 0.0 { 0.0 } else { n };
    let s = format!("{normalized}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        format!("{s}_f64")
    } else {
        format!("{s}.0_f64")
    }
}

/// Format an `f32` as a readable, valid Rust `_f32` literal.
pub fn format_f32(n: f32) -> String {
    if n.is_nan() {
        return "f32::NAN".to_string();
    }
    if n.is_infinite() {
        return if n.is_sign_negative() {
            "f32::NEG_INFINITY".to_string()
        } else {
            "f32::INFINITY".to_string()
        };
    }
    let normalized = if n == 0.0 { 0.0 } else { n };
    let s = format!("{normalized}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        format!("{s}_f32")
    } else {
        format!("{s}.0_f32")
    }
}

/// Return indentation spaces (4 spaces per level).
pub fn indent(level: usize) -> String {
    "    ".repeat(level)
}

/// Prefix every non-empty line in `block` with `level` levels of indentation.
pub fn indent_block(block: &str, level: usize) -> String {
    let pad = indent(level);
    block
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
