use std::collections::HashMap;

use oxc_ast::ast::{
    BindingPatternKind, PropertyKey, TSEnumDeclaration, TSInterfaceDeclaration, TSLiteral,
    TSSignature, TSType, TSTypeAliasDeclaration, TSTypeName,
};
use rusty_ir::{ExprIR, FieldDef, TypeDef, TypeIR, sanitize_rust_ident, to_snake_case};

/// Lower a TypeScript `interface` declaration into a `TypeDef::Struct`.
pub fn lower_interface(decl: &TSInterfaceDeclaration<'_>, exported: bool) -> TypeDef {
    let empty = HashMap::new();
    lower_interface_with_extends(decl, exported, &empty)
}

/// Lower a TypeScript `interface` declaration, inheriting fields from `extends` bases when known.
pub fn lower_interface_with_extends(
    decl: &TSInterfaceDeclaration<'_>,
    exported: bool,
    known_structs: &HashMap<String, Vec<FieldDef>>,
) -> TypeDef {
    let own_fields = lower_signatures(&decl.body.body);
    let Some(extends) = decl.extends.as_deref().filter(|e| !e.is_empty()) else {
        return TypeDef::Struct {
            name: decl.id.name.to_string(),
            fields: own_fields,
            exported,
        };
    };

    let own_names: std::collections::HashSet<&str> =
        own_fields.iter().map(|f| f.name.as_str()).collect();
    let mut fields = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for heritage in extends {
        let Some(base_name) = heritage_expr_name(&heritage.expression) else {
            continue;
        };
        if let Some(parent_fields) = known_structs.get(&base_name) {
            for pf in parent_fields {
                if !own_names.contains(pf.name.as_str()) && seen.insert(pf.name.clone()) {
                    fields.push(pf.clone());
                }
            }
        }
    }
    fields.extend(own_fields);

    TypeDef::Struct {
        name: decl.id.name.to_string(),
        fields,
        exported,
    }
}

fn heritage_expr_name(expr: &oxc_ast::ast::Expression<'_>) -> Option<String> {
    match expr {
        oxc_ast::ast::Expression::Identifier(id) => Some(id.name.to_string()),
        oxc_ast::ast::Expression::StaticMemberExpression(m) => {
            let base = heritage_expr_name(&m.object)?;
            Some(format!("{base}.{}", m.property.name))
        }
        _ => None,
    }
}

/// Lower a TypeScript `enum` declaration into a `TypeDef::Enum`.
pub fn lower_enum(decl: &TSEnumDeclaration<'_>, exported: bool) -> TypeDef {
    let variants = decl
        .members
        .iter()
        .map(|member| match &member.id {
            oxc_ast::ast::TSEnumMemberName::Identifier(id) => id.name.to_string(),
            oxc_ast::ast::TSEnumMemberName::String(s) => s.value.to_string(),
        })
        .collect();
    TypeDef::Enum {
        name: decl.id.name.to_string(),
        variants,
        exported,
    }
}

/// Lower a TypeScript `type` alias declaration into `Struct`, `Enum`, or `Alias`.
pub fn lower_type_alias(decl: &TSTypeAliasDeclaration<'_>, exported: bool) -> TypeDef {
    let name = decl.id.name.to_string();

    match &decl.type_annotation {
        TSType::TSTypeLiteral(lit) => TypeDef::Struct {
            name,
            fields: lower_signatures(&lit.members),
            exported,
        },
        TSType::TSUnionType(union) => {
            if let Some(string_literals) = extract_string_literals(&union.types) {
                if !string_literals.is_empty()
                    && string_literals.iter().all(|v| is_pascal_case_ident(v))
                {
                    TypeDef::Enum {
                        name,
                        variants: string_literals,
                        exported,
                    }
                } else {
                    TypeDef::Alias {
                        name,
                        target: TypeIR::String,
                        exported,
                    }
                }
            } else {
                TypeDef::Alias {
                    name,
                    target: lower_ts_type(&decl.type_annotation),
                    exported,
                }
            }
        }
        other => TypeDef::Alias {
            name,
            target: lower_ts_type(other),
            exported,
        },
    }
}

/// Lower an inline list of TypeScript property/method signatures into struct fields.
pub fn lower_signatures(signatures: &[TSSignature<'_>]) -> Vec<FieldDef> {
    let mut fields = Vec::new();
    for sig in signatures {
        match sig {
            TSSignature::TSPropertySignature(prop) => {
                let Some(name) = property_key_name(&prop.key) else {
                    continue;
                };
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));
                let ty = prop
                    .type_annotation
                    .as_ref()
                    .map(|ann| lower_ts_type(&ann.type_annotation))
                    .unwrap_or(TypeIR::Any);
                fields.push(FieldDef {
                    name,
                    rust_name,
                    ty,
                    optional: prop.optional,
                });
            }
            TSSignature::TSMethodSignature(method) => {
                let Some(name) = property_key_name(&method.key) else {
                    continue;
                };
                let rust_name = sanitize_rust_ident(&to_snake_case(&name));
                let params = method
                    .params
                    .items
                    .iter()
                    .map(|param| {
                        let base = param
                            .pattern
                            .type_annotation
                            .as_ref()
                            .map(|ann| lower_ts_type(&ann.type_annotation))
                            .unwrap_or(TypeIR::Any);
                        if param.pattern.optional && !matches!(base, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(base))
                        } else {
                            base
                        }
                    })
                    .collect();
                let ret = method
                    .return_type
                    .as_ref()
                    .map(|ann| lower_ts_type(&ann.type_annotation))
                    .unwrap_or(TypeIR::Void);
                fields.push(FieldDef {
                    name,
                    rust_name,
                    ty: TypeIR::Callback {
                        params,
                        ret: Box::new(ret),
                    },
                    optional: method.optional,
                });
            }
            _ => {}
        }
    }
    fields
}

/// Lower a TypeScript `TSType` node into `TypeIR`.
pub fn lower_ts_type(ty: &TSType<'_>) -> TypeIR {
    match ty {
        TSType::TSStringKeyword(_) => TypeIR::String,
        TSType::TSNumberKeyword(_) | TSType::TSBigIntKeyword(_) => TypeIR::Number,
        TSType::TSBooleanKeyword(_) => TypeIR::Bool,
        TSType::TSVoidKeyword(_) => TypeIR::Void,
        TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) => TypeIR::Null,
        TSType::TSAnyKeyword(_) | TSType::TSUnknownKeyword(_) | TSType::TSNeverKeyword(_) => {
            TypeIR::Any
        }
        TSType::TSObjectKeyword(_) => TypeIR::JsonValue,
        TSType::TSParenthesizedType(inner) => lower_ts_type(&inner.type_annotation),
        TSType::TSArrayType(arr) => TypeIR::Array(Box::new(lower_ts_type(&arr.element_type))),
        TSType::TSTupleType(tuple) => {
            let elem_types: Vec<TypeIR> = tuple
                .element_types
                .iter()
                .map(|el| match el {
                    oxc_ast::ast::TSTupleElement::TSOptionalType(opt) => {
                        TypeIR::Option(Box::new(lower_ts_type(&opt.type_annotation)))
                    }
                    oxc_ast::ast::TSTupleElement::TSRestType(rest) => {
                        lower_ts_type(&rest.type_annotation)
                    }
                    oxc_ast::ast::TSTupleElement::TSNamedTupleMember(named) => {
                        match &named.element_type {
                            oxc_ast::ast::TSTupleElement::TSOptionalType(opt) => {
                                TypeIR::Option(Box::new(lower_ts_type(&opt.type_annotation)))
                            }
                            other => other.as_ts_type().map(lower_ts_type).unwrap_or(TypeIR::Any),
                        }
                    }
                    other => other.as_ts_type().map(lower_ts_type).unwrap_or(TypeIR::Any),
                })
                .collect();
            if !elem_types.is_empty() && elem_types.iter().all(|t| t == &elem_types[0]) {
                TypeIR::Array(Box::new(elem_types[0].clone()))
            } else if !elem_types.is_empty() {
                TypeIR::Tuple(elem_types)
            } else {
                TypeIR::Array(Box::new(TypeIR::Any))
            }
        }
        TSType::TSTypeLiteral(lit) => TypeIR::InlineStruct(lower_signatures(&lit.members)),
        TSType::TSTypePredicate(_) => TypeIR::Bool,
        TSType::TSTypeReference(type_ref) => {
            let name = ts_type_name(&type_ref.type_name);
            let args: Vec<&TSType<'_>> = type_ref
                .type_parameters
                .as_ref()
                .map(|p| p.params.iter().collect())
                .unwrap_or_default();

            match (name.as_str(), args.as_slice()) {
                ("Array" | "ReadonlyArray" | "Set", [elem]) => {
                    TypeIR::Array(Box::new(lower_ts_type(elem)))
                }
                ("Record" | "Map", [key, val]) => {
                    TypeIR::Map(Box::new(lower_ts_type(key)), Box::new(lower_ts_type(val)))
                }
                ("Partial" | "Required" | "Readonly" | "NonNullable" | "Promise", [inner]) => {
                    lower_ts_type(inner)
                }
                ("Pick" | "Omit", [inner, ..]) => lower_ts_type(inner),
                (
                    "ReactNode" | "React.ReactNode" | "JSX.Element" | "ReactElement"
                    | "React.ReactElement",
                    [],
                ) => TypeIR::Named("ReactNode".to_string()),
                _ => TypeIR::Named(name),
            }
        }
        TSType::TSUnionType(union) => lower_union_type(&union.types),
        TSType::TSFunctionType(func) => {
            let params = func
                .params
                .items
                .iter()
                .map(|p| {
                    let base = p
                        .pattern
                        .type_annotation
                        .as_ref()
                        .map(|ann| lower_ts_type(&ann.type_annotation))
                        .unwrap_or(TypeIR::Any);
                    if p.pattern.optional && !matches!(base, TypeIR::Option(_)) {
                        TypeIR::Option(Box::new(base))
                    } else {
                        base
                    }
                })
                .collect();
            let ret = lower_ts_type(&func.return_type.type_annotation);
            TypeIR::Callback {
                params,
                ret: Box::new(ret),
            }
        }
        TSType::TSLiteralType(lit) => match &lit.literal {
            TSLiteral::StringLiteral(_) | TSLiteral::TemplateLiteral(_) => TypeIR::String,
            TSLiteral::NumericLiteral(_) | TSLiteral::BigIntLiteral(_) => TypeIR::Number,
            TSLiteral::BooleanLiteral(_) => TypeIR::Bool,
            TSLiteral::UnaryExpression(_) => TypeIR::Number,
        },
        TSType::TSTypeOperatorType(op) => lower_ts_type(&op.type_annotation),
        _ => TypeIR::Any,
    }
}

fn lower_union_type(members: &[TSType<'_>]) -> TypeIR {
    let mut has_nullish = false;
    let mut non_nullish = Vec::new();

    for member in members {
        match member {
            TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) => {
                has_nullish = true;
            }
            _ => non_nullish.push(member),
        }
    }

    if non_nullish.is_empty() {
        return TypeIR::Null;
    }

    if non_nullish.len() == 1 {
        let inner = lower_ts_type(non_nullish[0]);
        return if has_nullish {
            TypeIR::Option(Box::new(inner))
        } else {
            inner
        };
    }

    if extract_string_literals(non_nullish.iter().copied()).is_some() {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::String))
        } else {
            TypeIR::String
        };
    }

    let lowered: Vec<TypeIR> = non_nullish.iter().map(|m| lower_ts_type(m)).collect();
    if lowered.iter().all(|t| *t == TypeIR::Number) {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::Number))
        } else {
            TypeIR::Number
        };
    }
    if lowered.iter().all(|t| *t == TypeIR::Bool) {
        return if has_nullish {
            TypeIR::Option(Box::new(TypeIR::Bool))
        } else {
            TypeIR::Bool
        };
    }

    TypeIR::Any
}

fn extract_string_literals<'t, 'a, I>(types: I) -> Option<Vec<String>>
where
    I: IntoIterator<Item = &'t TSType<'a>>,
    'a: 't,
{
    let mut out = Vec::new();
    for ty in types {
        match ty {
            TSType::TSLiteralType(lit) => match &lit.literal {
                TSLiteral::StringLiteral(s) => out.push(s.value.to_string()),
                _ => return None,
            },
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

fn is_pascal_case_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Convert a `TSTypeName` (including qualified names like `React.FormEvent`) to a string.
pub fn ts_type_name(name: &TSTypeName<'_>) -> String {
    match name {
        TSTypeName::IdentifierReference(id) => id.name.to_string(),
        TSTypeName::QualifiedName(q) => format!("{}.{}", ts_type_name(&q.left), q.right.name),
    }
}

/// Extract a static property key name from an object/interface property key.
pub fn property_key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::StringLiteral(s) => Some(s.value.to_string()),
        PropertyKey::NumericLiteral(n) => Some(n.value.to_string()),
        _ => None,
    }
}

/// Infer a `TypeIR` from a binding pattern's optional type annotation.
pub fn binding_pattern_type(pattern: &oxc_ast::ast::BindingPattern<'_>) -> Option<TypeIR> {
    pattern
        .type_annotation
        .as_ref()
        .map(|ann| lower_ts_type(&ann.type_annotation))
}

/// Extract the simple identifier name if `pattern` is a `BindingIdentifier`.
pub fn binding_ident_name(pattern: &oxc_ast::ast::BindingPattern<'_>) -> Option<String> {
    match &pattern.kind {
        BindingPatternKind::BindingIdentifier(id) => Some(id.name.to_string()),
        BindingPatternKind::AssignmentPattern(assign) => binding_ident_name(&assign.left),
        _ => None,
    }
}

/// Best-effort type inference from a lowered initializer expression and known bindings.
pub fn infer_type_from_expr(expr: &ExprIR, type_env: &HashMap<String, TypeIR>) -> TypeIR {
    match expr {
        ExprIR::StringLit(_) | ExprIR::Template(_) => TypeIR::String,
        ExprIR::NumberLit(_) => TypeIR::Number,
        ExprIR::BoolLit(_) => TypeIR::Bool,
        ExprIR::NullLit => TypeIR::Null,
        ExprIR::Ident(name) => type_env.get(name).cloned().unwrap_or(TypeIR::Any),
        ExprIR::ArrayLit(items) => {
            if let Some(first) = items.first() {
                let elem_ty = match first {
                    rusty_ir::SpreadItem::Item(e) => infer_type_from_expr(e, type_env),
                    rusty_ir::SpreadItem::Spread(e) => match infer_type_from_expr(e, type_env) {
                        TypeIR::Array(inner) => *inner,
                        other => other,
                    },
                };
                TypeIR::Array(Box::new(elem_ty))
            } else {
                TypeIR::Array(Box::new(TypeIR::Any))
            }
        }
        ExprIR::ObjectLit {
            type_hint: Some(name),
            ..
        } => TypeIR::Named(name.clone()),
        ExprIR::Member { object, property } => {
            if property == "length" {
                return TypeIR::Number;
            }
            if property == "current" {
                return infer_type_from_expr(object, type_env);
            }
            TypeIR::Any
        }
        ExprIR::MethodCall {
            receiver, method, ..
        } => match method.as_str() {
            "filter" | "slice" => infer_type_from_expr(receiver, type_env),
            "find" => match infer_type_from_expr(receiver, type_env) {
                TypeIR::Array(inner) => TypeIR::Option(inner),
                _ => TypeIR::Any,
            },
            "trim" | "toUpperCase" | "toLowerCase" | "join" | "toISOString" => TypeIR::String,
            "includes" | "some" | "every" | "has" => TypeIR::Bool,
            _ => TypeIR::Any,
        },
        ExprIR::Index { object, .. } => match infer_type_from_expr(object, type_env) {
            TypeIR::Array(inner) => *inner,
            TypeIR::Map(_, val) => *val,
            _ => TypeIR::Any,
        },
        ExprIR::New { callee, .. } => match callee.as_ref() {
            ExprIR::Ident(name) => match name.as_str() {
                "Float32Array" => TypeIR::Named("Float32Array".to_string()),
                "Uint8Array" => TypeIR::Named("Uint8Array".to_string()),
                "ArrayBuffer" => TypeIR::Named("ArrayBuffer".to_string()),
                "DataView" => TypeIR::Named("DataView".to_string()),
                "Blob" => TypeIR::Named("Blob".to_string()),
                "File" => TypeIR::Named("File".to_string()),
                "Date" => TypeIR::Named("JsDate".to_string()),
                "Set" => TypeIR::Named("JsSet<String>".to_string()),
                "Array" => TypeIR::Array(Box::new(TypeIR::Number)),
                other => TypeIR::Named(other.to_string()),
            },
            _ => TypeIR::Any,
        },
        ExprIR::Binary { op, left, right } => match op {
            rusty_ir::BinaryOp::Eq
            | rusty_ir::BinaryOp::Ne
            | rusty_ir::BinaryOp::Lt
            | rusty_ir::BinaryOp::Le
            | rusty_ir::BinaryOp::Gt
            | rusty_ir::BinaryOp::Ge => TypeIR::Bool,
            rusty_ir::BinaryOp::Sub
            | rusty_ir::BinaryOp::Mul
            | rusty_ir::BinaryOp::Div
            | rusty_ir::BinaryOp::Mod
            | rusty_ir::BinaryOp::Pow
            | rusty_ir::BinaryOp::BitAnd
            | rusty_ir::BinaryOp::BitOr
            | rusty_ir::BinaryOp::BitXor
            | rusty_ir::BinaryOp::Shl
            | rusty_ir::BinaryOp::Shr
            | rusty_ir::BinaryOp::UShr => TypeIR::Number,
            rusty_ir::BinaryOp::Add => infer_type_from_expr(left, type_env),
            rusty_ir::BinaryOp::NullishCoalesce => {
                let r = infer_type_from_expr(right, type_env);
                if r != TypeIR::Any {
                    r
                } else {
                    match infer_type_from_expr(left, type_env) {
                        TypeIR::Option(inner) => *inner,
                        other => other,
                    }
                }
            }
            _ => TypeIR::Any,
        },
        ExprIR::Unary { op, .. } => match op {
            rusty_ir::UnaryOp::Not => TypeIR::Bool,
            rusty_ir::UnaryOp::Neg | rusty_ir::UnaryOp::Plus | rusty_ir::UnaryOp::BitNot => {
                TypeIR::Number
            }
            rusty_ir::UnaryOp::TypeOf => TypeIR::String,
        },
        ExprIR::EventTargetValue | ExprIR::EventKey => TypeIR::String,
        ExprIR::EventTargetChecked => TypeIR::Bool,
        ExprIR::Conditional { consequent, .. } => infer_type_from_expr(consequent, type_env),
        _ => TypeIR::Any,
    }
}
