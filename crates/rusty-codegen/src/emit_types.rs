use std::collections::HashSet;

use rusty_ir::{
    AppIR, ExprIR, FieldDef, SpreadItem, TypeDef, TypeIR, sanitize_rust_ident, to_pascal_case,
};

use crate::emit_expr::{CodegenCtx, Scope, emit_expr};
use crate::util::{const_fn_name, escape_rust_string, type_ident, var_ident};

/// Return `true` if a TS type name refers to a React/DOM event type.
pub(crate) fn is_dom_event_type_name(name: &str) -> bool {
    let stripped = name.strip_prefix("React.").unwrap_or(name);
    matches!(
        stripped,
        "FormEvent"
            | "ChangeEvent"
            | "MouseEvent"
            | "KeyboardEvent"
            | "SyntheticEvent"
            | "FocusEvent"
            | "InputEvent"
            | "PointerEvent"
            | "UIEvent"
            | "Event"
    )
}

/// Convert a [`TypeIR`] into its Rust type syntax.
pub fn type_ir_to_rust(ty: &TypeIR) -> String {
    match ty {
        TypeIR::String => "String".to_string(),
        TypeIR::Number => "f64".to_string(),
        TypeIR::Bool => "bool".to_string(),
        TypeIR::Void | TypeIR::Null => "()".to_string(),
        TypeIR::Array(inner) => format!("Vec<{}>", type_ir_to_rust(inner)),
        TypeIR::Option(inner) => format!("Option<{}>", type_ir_to_rust(inner)),
        TypeIR::Map(k, v) => format!("HashMap<{}, {}>", type_ir_to_rust(k), type_ir_to_rust(v)),
        TypeIR::Named(name) => {
            let stripped = name.strip_prefix("React.").unwrap_or(name.as_str());
            if is_dom_event_type_name(stripped) {
                "()".to_string()
            } else {
                match stripped {
                    "ReactNode" | "JSX.Element" => "VNode".to_string(),
                    "CSSProperties" => "NativeStyle".to_string(),
                    "JsError" => "JsError".to_string(),
                    _ => type_ident(stripped),
                }
            }
        }
        TypeIR::Callback { params, .. } => {
            if params.is_empty() {
                "Callback<()>".to_string()
            } else if params.len() == 1 {
                format!("Callback<{}>", type_ir_to_rust(&params[0]))
            } else {
                let tuple = params
                    .iter()
                    .map(type_ir_to_rust)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Callback<({tuple})>")
            }
        }
        TypeIR::JsonValue | TypeIR::Any => "serde_json::Value".to_string(),
    }
}

/// Convert a struct field or prop type to Rust, wrapping `optional` fields in `Option<T>`.
pub fn field_type_to_rust(ty: &TypeIR, optional: bool) -> String {
    if optional {
        match ty {
            TypeIR::Option(_) => type_ir_to_rust(ty),
            _ => format!("Option<{}>", type_ir_to_rust(ty)),
        }
    } else {
        type_ir_to_rust(ty)
    }
}

/// Return `true` if `ty` directly or indirectly contains a `Callback` or non-serializable `VNode` type.
pub fn type_contains_callback(ty: &TypeIR, callback_types: &HashSet<String>) -> bool {
    match ty {
        TypeIR::Callback { .. } => true,
        TypeIR::Array(inner) | TypeIR::Option(inner) => {
            type_contains_callback(inner, callback_types)
        }
        TypeIR::Map(k, v) => {
            type_contains_callback(k, callback_types) || type_contains_callback(v, callback_types)
        }
        TypeIR::Named(name) => {
            callback_types.contains(name)
                || matches!(
                    name.strip_prefix("React.").unwrap_or(name.as_str()),
                    "ReactNode" | "JSX.Element"
                )
        }
        TypeIR::String
        | TypeIR::Number
        | TypeIR::Bool
        | TypeIR::Void
        | TypeIR::Null
        | TypeIR::JsonValue
        | TypeIR::Any => false,
    }
}

/// Compute the set of named types that contain a `Callback` (transitively).
pub fn collect_callback_types(app: &AppIR) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for td in &app.types {
            match td {
                TypeDef::Struct { name, fields, .. } => {
                    if !set.contains(name)
                        && fields.iter().any(|f| type_contains_callback(&f.ty, &set))
                    {
                        set.insert(name.clone());
                        changed = true;
                    }
                }
                TypeDef::Alias { name, target, .. } => {
                    if !set.contains(name) && type_contains_callback(target, &set) {
                        set.insert(name.clone());
                        changed = true;
                    }
                }
                TypeDef::Enum { .. } => {}
            }
        }
    }
    set
}

/// Emit `src/types.rs` containing all IR types, synthesized component props structs, and constants.
pub fn emit_types_rs(app: &AppIR, ctx: &CodegenCtx) -> String {
    let mut sections: Vec<String> = Vec::new();
    let mut emitted_names: HashSet<String> = HashSet::new();

    let mut needs_serde = false;
    for td in &app.types {
        match td {
            TypeDef::Struct { name, .. } => {
                if !ctx.callback_types.contains(name) {
                    needs_serde = true;
                }
            }
            TypeDef::Enum { .. } => {
                needs_serde = true;
            }
            TypeDef::Alias { .. } => {}
        }
    }

    let mut imports = vec!["use rusty_runtime::prelude::*;".to_string()];
    if needs_serde {
        imports.push("use serde::{Deserialize, Serialize};".to_string());
    }
    sections.push(imports.join("\n"));

    let props_with_children: HashSet<String> = app
        .components
        .iter()
        .filter(|c| c.has_children)
        .filter_map(|c| ctx.component_sigs.get(&c.name)?.props_struct_name.clone())
        .collect();

    for td in &app.types {
        match td {
            TypeDef::Struct { name, fields, .. } => {
                let rust_type_name = type_ident(name);
                emitted_names.insert(rust_type_name.clone());
                let has_children = props_with_children.contains(&rust_type_name)
                    && !fields.iter().any(|f| f.name == "children");
                let has_cb = ctx.callback_types.contains(name)
                    || props_with_children.contains(&rust_type_name);
                sections.push(emit_struct_def(
                    &rust_type_name,
                    fields,
                    has_cb,
                    has_children,
                ));
            }
            TypeDef::Enum { name, variants, .. } => {
                let rust_type_name = type_ident(name);
                emitted_names.insert(rust_type_name.clone());
                sections.push(emit_enum_def(&rust_type_name, variants));
            }
            TypeDef::Alias { name, target, .. } => {
                let rust_type_name = type_ident(name);
                emitted_names.insert(rust_type_name.clone());
                sections.push(format!(
                    "pub type {rust_type_name} = {};",
                    type_ir_to_rust(target)
                ));
            }
        }
    }

    // Synthesize props structs for components whose props struct wasn't already declared in app.types.
    for comp in &app.components {
        if comp.props.is_empty() && !comp.has_children {
            continue;
        }
        let Some(sig) = ctx.component_sigs.get(&comp.name) else {
            continue;
        };
        let Some(props_name) = &sig.props_struct_name else {
            continue;
        };
        if emitted_names.contains(props_name) {
            continue;
        }
        emitted_names.insert(props_name.clone());

        let fields: Vec<FieldDef> = comp
            .props
            .iter()
            .map(|p| FieldDef {
                name: p.name.clone(),
                rust_name: if p.rust_name.is_empty() {
                    var_ident(&p.name)
                } else {
                    sanitize_rust_ident(&p.rust_name)
                },
                ty: p.ty.clone(),
                optional: p.optional,
            })
            .collect();
        let has_cb = fields
            .iter()
            .any(|f| type_contains_callback(&f.ty, &ctx.callback_types));
        // Synthesized component props structs are internal Rust call structs, not JSON payloads.
        sections.push(emit_props_struct_def(
            props_name,
            &fields,
            has_cb,
            comp.has_children,
        ));
    }

    // Emit module-level constants as helper functions because String/Vec aren't const-constructible.
    for binding in &app.constants {
        let fn_name = const_fn_name(&binding.name);
        let inferred_ty = binding
            .ty
            .clone()
            .or_else(|| infer_const_type(&binding.init, ctx))
            .unwrap_or(TypeIR::JsonValue);
        let ret_ty = type_ir_to_rust(&inferred_ty);
        let mut scope = Scope::new();
        scope.expected_type = Some(inferred_ty.clone());
        let body = emit_expr(&binding.init, ctx, &scope);
        sections.push(format!("pub fn {fn_name}() -> {ret_ty} {{\n    {body}\n}}"));
    }

    format!("{}\n", sections.join("\n\n"))
}

fn emit_struct_def(
    name: &str,
    fields: &[FieldDef],
    has_callback: bool,
    has_children: bool,
) -> String {
    let mut lines = Vec::new();
    if has_callback {
        lines.push("#[derive(Clone)]".to_string());
    } else {
        lines.push(
            "#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]".to_string(),
        );
    }
    lines.push(format!("pub struct {name} {{"));
    for field in fields {
        let rust_name = if field.rust_name.is_empty() {
            var_ident(&field.name)
        } else {
            sanitize_rust_ident(&field.rust_name)
        };
        if !has_callback {
            let mut attrs = Vec::new();
            if rust_name != field.name {
                attrs.push(format!("rename = \"{}\"", escape_rust_string(&field.name)));
            }
            if field.optional {
                attrs.push("default".to_string());
            }
            if !attrs.is_empty() {
                lines.push(format!("    #[serde({})]", attrs.join(", ")));
            }
        }
        let field_ty = if field.name == "children"
            && matches!(
                &field.ty,
                TypeIR::Named(n)
                    if matches!(
                        n.strip_prefix("React.").unwrap_or(n.as_str()),
                        "ReactNode" | "JSX.Element" | "ReactElement"
                    )
            ) {
            "Vec<VNode>".to_string()
        } else {
            field_type_to_rust(&field.ty, field.optional)
        };
        lines.push(format!("    pub {rust_name}: {field_ty},"));
    }
    if has_children {
        lines.push("    pub children: Vec<VNode>,".to_string());
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_props_struct_def(
    name: &str,
    fields: &[FieldDef],
    has_callback: bool,
    has_children: bool,
) -> String {
    let mut lines = Vec::new();
    if has_callback {
        lines.push("#[derive(Clone)]".to_string());
    } else if has_children {
        lines.push("#[derive(Clone, Default)]".to_string());
    } else {
        lines.push("#[derive(Debug, Clone, PartialEq, Default)]".to_string());
    }
    lines.push(format!("pub struct {name} {{"));
    for field in fields {
        let rust_name = if field.rust_name.is_empty() {
            var_ident(&field.name)
        } else {
            sanitize_rust_ident(&field.rust_name)
        };
        let field_ty = if field.name == "children"
            && matches!(
                &field.ty,
                TypeIR::Named(n)
                    if matches!(
                        n.strip_prefix("React.").unwrap_or(n.as_str()),
                        "ReactNode" | "JSX.Element" | "ReactElement"
                    )
            ) {
            "Vec<VNode>".to_string()
        } else {
            field_type_to_rust(&field.ty, field.optional)
        };
        lines.push(format!("    pub {rust_name}: {field_ty},"));
    }
    if has_children {
        lines.push("    pub children: Vec<VNode>,".to_string());
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_enum_def(name: &str, variants: &[String]) -> String {
    let mut lines = Vec::new();
    if variants.is_empty() {
        lines.push("#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]".to_string());
        lines.push(format!("pub enum {name} {{}}"));
        return lines.join("\n");
    }

    lines.push(
        "#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]".to_string(),
    );
    lines.push(format!("pub enum {name} {{"));
    for (idx, variant) in variants.iter().enumerate() {
        let rust_variant = sanitize_rust_ident(&to_pascal_case(variant));
        if idx == 0 {
            lines.push("    #[default]".to_string());
        }
        if rust_variant != *variant {
            lines.push(format!(
                "    #[serde(rename = \"{}\")]",
                escape_rust_string(variant)
            ));
        }
        lines.push(format!("    {rust_variant},"));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn infer_const_type(expr: &ExprIR, ctx: &CodegenCtx) -> Option<TypeIR> {
    match expr {
        ExprIR::StringLit(_) | ExprIR::Template(_) => Some(TypeIR::String),
        ExprIR::NumberLit(_) => Some(TypeIR::Number),
        ExprIR::BoolLit(_) => Some(TypeIR::Bool),
        ExprIR::ObjectLit {
            type_hint: Some(name),
            ..
        } => Some(TypeIR::Named(name.clone())),
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(inner) => {
                        if let Some(ty) = infer_const_type(inner, ctx) {
                            return Some(TypeIR::Array(Box::new(ty)));
                        }
                    }
                    SpreadItem::Spread(inner) => {
                        if let Some(ty) = infer_const_type(inner, ctx) {
                            return Some(ty);
                        }
                    }
                }
            }
            Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
        }
        ExprIR::Ident(name) => ctx.constants.get(name).and_then(|(_, ty)| ty.clone()),
        _ => None,
    }
}
