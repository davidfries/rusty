//! Serializable types returned by `rusty-tsrs` queries and their conversion to `rusty_ir::TypeIR`.
//!
//! Two levels of representation are provided:
//! - `ResolvedType` / `SymbolInfo`: a faithful, JSON/MessagePack-friendly structural snapshot of what
//!   the TypeScript 7 checker resolved (primitives, literal values, aliases, object fields, arrays,
//!   tuples, unions/intersections, call signatures, index signatures). Structural fields are exact;
//!   `text` is a human-readable `typeToString` display string that uses TypeScript's default truncation.
//! - `TypeIR` / `TypeDef` conversion: maps `ResolvedType` into Rusty's existing codegen IR.

use std::collections::HashSet;

use rusty_ir::{FieldDef, TypeDef, TypeIR, sanitize_rust_ident, to_snake_case};
use serde::{Deserialize, Serialize};
use tsrs_ast::SymbolFlags;
use tsrs_checker::TypeFlags;

/// `typeToString` / `signatureToString` format flags: `0` selects tsrs's own defaults
/// (`AllowUniqueESSymbolType | UseAliasDefinedOutsideCurrentScope`), which preserve alias names such as
/// `Point` while keeping standard display truncation on deeply nested generic types.
///
/// Avoid `NoTruncation` here: formatting unexpanded `ZodObject<...>` method signatures with
/// `NoTruncation` can produce strings hundreds of kilobytes long per node. Rusty consumes the lossless
/// structural fields (`properties`, `constituents`, `signatures`) for type identity, and `text` is the
/// human-readable display string.
pub(crate) fn default_type_format_flags() -> i32 {
    0
}

/// Coarse classification of a resolved TypeScript type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TypeKind {
    String,
    Number,
    Boolean,
    BigInt,
    Void,
    Null,
    Undefined,
    Never,
    Any,
    Unknown,
    Symbol,
    StringLiteral,
    NumberLiteral,
    BooleanLiteral,
    BigIntLiteral,
    Object,
    Array,
    Tuple,
    Union,
    Intersection,
    Function,
    TypeParameter,
    Index,
    IndexedAccess,
    Conditional,
    TemplateLiteral,
    StringMapping,
    Substitution,
    Other,
}

impl TypeKind {
    /// Classify from `TypeFlags` alone (before object refinement such as array/callable checks).
    pub fn from_type_flags(flags: u32) -> Self {
        let f = TypeFlags::from_bits_retain(flags);
        if f.contains(TypeFlags::StringLiteral) {
            Self::StringLiteral
        } else if f.contains(TypeFlags::NumberLiteral) {
            Self::NumberLiteral
        } else if f.contains(TypeFlags::BigIntLiteral) {
            Self::BigIntLiteral
        } else if f.contains(TypeFlags::BooleanLiteral) {
            Self::BooleanLiteral
        } else if f.contains(TypeFlags::Any) {
            Self::Any
        } else if f.contains(TypeFlags::Unknown) {
            Self::Unknown
        } else if f.contains(TypeFlags::Void) {
            Self::Void
        } else if f.contains(TypeFlags::Undefined) {
            Self::Undefined
        } else if f.contains(TypeFlags::Null) {
            Self::Null
        } else if f.contains(TypeFlags::Never) {
            Self::Never
        } else if f.contains(TypeFlags::String) {
            Self::String
        } else if f.contains(TypeFlags::Number) {
            Self::Number
        } else if f.contains(TypeFlags::BigInt) {
            Self::BigInt
        } else if f.intersects(TypeFlags::ESSymbol | TypeFlags::UniqueESSymbol) {
            Self::Symbol
        } else if f.contains(TypeFlags::Boolean) {
            // `boolean` internally carries Union flags over `true | false`; classify Boolean first.
            Self::Boolean
        } else if f.contains(TypeFlags::Union) {
            Self::Union
        } else if f.contains(TypeFlags::Intersection) {
            Self::Intersection
        } else if f.contains(TypeFlags::Object) {
            Self::Object
        } else if f.contains(TypeFlags::TypeParameter) {
            Self::TypeParameter
        } else if f.contains(TypeFlags::Index) {
            Self::Index
        } else if f.contains(TypeFlags::IndexedAccess) {
            Self::IndexedAccess
        } else if f.contains(TypeFlags::Conditional) {
            Self::Conditional
        } else if f.contains(TypeFlags::TemplateLiteral) {
            Self::TemplateLiteral
        } else if f.contains(TypeFlags::StringMapping) {
            Self::StringMapping
        } else if f.contains(TypeFlags::Substitution) {
            Self::Substitution
        } else {
            Self::Other
        }
    }
}

/// Semantic kind of a symbol (computed from `SymbolFlags` of the resolved, alias-followed symbol).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKind {
    TypeAlias,
    Interface,
    Class,
    Enum,
    EnumMember,
    TypeParameter,
    Variable,
    Property,
    Function,
    Method,
    Module,
    Other,
}

impl SymbolKind {
    pub fn from_symbol_flags(flags: u32) -> Self {
        let f = SymbolFlags::from_bits_retain(flags);
        if f.contains(SymbolFlags::TypeAlias) {
            Self::TypeAlias
        } else if f.contains(SymbolFlags::Interface) {
            Self::Interface
        } else if f.contains(SymbolFlags::Class) {
            Self::Class
        } else if f.contains(SymbolFlags::EnumMember) {
            Self::EnumMember
        } else if f.intersects(SymbolFlags::Enum) {
            Self::Enum
        } else if f.contains(SymbolFlags::TypeParameter) {
            Self::TypeParameter
        } else if f.contains(SymbolFlags::Method) {
            Self::Method
        } else if f.contains(SymbolFlags::Function) {
            Self::Function
        } else if f.contains(SymbolFlags::Property) {
            Self::Property
        } else if f.contains(SymbolFlags::Variable) {
            Self::Variable
        } else if f.intersects(SymbolFlags::Module) {
            Self::Module
        } else {
            Self::Other
        }
    }

    pub fn is_type_symbol(self) -> bool {
        matches!(
            self,
            Self::TypeAlias | Self::Interface | Self::Class | Self::Enum | Self::TypeParameter
        )
    }

    pub fn is_value_symbol(self) -> bool {
        matches!(
            self,
            Self::Class
                | Self::Enum
                | Self::EnumMember
                | Self::Variable
                | Self::Property
                | Self::Function
                | Self::Method
        )
    }
}

/// A resolved object property or method field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedProperty {
    pub name: String,
    pub optional: bool,
    pub ty: ResolvedType,
}

/// A parameter of a call signature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedParameter {
    pub name: String,
    pub optional: bool,
    pub ty: ResolvedType,
}

/// A call signature of a function type or callable interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSignature {
    pub text: String,
    pub parameters: Vec<ResolvedParameter>,
    pub return_type: Box<ResolvedType>,
}

/// Full structural type information resolved by tsrs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedType {
    /// Human-readable `typeToString` output using tsrs default formatting (may abbreviate deeply
    /// nested generic arguments with `...`; structural fields below are never abbreviated).
    pub text: String,
    pub kind: TypeKind,
    /// Raw TypeScript `TypeFlags` bitmask from `tsrs`.
    pub flags: u32,
    /// Name of the type alias attached to this type, when tsrs reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias_name: Option<String>,
    /// Name of the object's symbol (e.g. interface/class name), empty for anonymous types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_name: Option<String>,
    /// File where the alias or named symbol is declared (non-bundled preferred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration_file: Option<String>,
    /// Literal value for string/number/boolean literal types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub literal: Option<serde_json::Value>,
    /// Data/method members for object types (never populated with `String.prototype` methods on string unions).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<ResolvedProperty>,
    /// Element type for arrays (`Array<T>`, `ReadonlyArray<T>`, `T[]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<Box<ResolvedType>>,
    /// Element types for tuples (`[A, B]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ResolvedType>,
    /// Constituent types for unions and intersections.
    /// Order follows the TypeScript checker's internal constituent order (often canonical/sorted),
    /// not source-text declaration order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constituents: Vec<ResolvedType>,
    /// Call signatures (capped by query options to keep payloads bounded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<ResolvedSignature>,
    /// Generic type arguments for type references (including `Array<T>` and tuples).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_arguments: Vec<ResolvedType>,
    /// Value type of a string/number index signature (e.g. `Record<string, T>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_value_type: Option<Box<ResolvedType>>,
    /// False when this node is a cycle-breaking back-reference or hit `max_depth` (so `properties` is intentionally empty).
    pub expanded: bool,
    /// Ephemeral tsrs in-snapshot type handle, used for memoization and cross-type deduplication.
    /// Never serialized: handles are only valid inside the owning `TsrsProject` session snapshot.
    #[serde(skip)]
    pub(crate) tsrs_type_id: Option<u32>,
}

impl ResolvedType {
    /// Minimal placeholder for a cycle back-edge or depth cutoff.
    pub(crate) fn shallow(
        resp_text: String,
        kind: TypeKind,
        flags: u32,
        tsrs_type_id: u32,
    ) -> Self {
        Self {
            text: resp_text,
            kind,
            flags,
            alias_name: None,
            symbol_name: None,
            declaration_file: None,
            literal: None,
            properties: Vec::new(),
            element: None,
            elements: Vec::new(),
            constituents: Vec::new(),
            signatures: Vec::new(),
            type_arguments: Vec::new(),
            index_value_type: None,
            expanded: false,
            tsrs_type_id: Some(tsrs_type_id),
        }
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self.kind, TypeKind::Null | TypeKind::Undefined)
    }

    /// True if `undefined` appears directly or as a union constituent.
    pub fn has_undefined(&self) -> bool {
        self.kind == TypeKind::Undefined
            || self
                .constituents
                .iter()
                .any(|c| c.kind == TypeKind::Undefined)
    }

    pub fn property(&self, name: &str) -> Option<&ResolvedProperty> {
        self.properties.iter().find(|p| p.name == name)
    }

    /// If this is a string-literal type or union of string literals, return all string values.
    pub fn string_literal_values(&self) -> Option<Vec<String>> {
        match self.kind {
            TypeKind::StringLiteral => self
                .literal
                .as_ref()
                .and_then(|v| v.as_str())
                .map(|s| vec![s.to_string()]),
            TypeKind::Union if !self.constituents.is_empty() => {
                let mut values = Vec::with_capacity(self.constituents.len());
                for c in &self.constituents {
                    if c.kind != TypeKind::StringLiteral {
                        return None;
                    }
                    values.push(c.literal.as_ref()?.as_str()?.to_string());
                }
                Some(values)
            }
            _ => None,
        }
    }

    /// Convert to Rusty's `TypeIR` using only information embedded in this tree.
    pub fn to_type_ir(&self) -> TypeIR {
        self.to_type_ir_resolving(&|_| None, &mut HashSet::new())
    }

    /// Convert to Rusty's `TypeIR`, preferring a canonical named Rust type when `resolve_named`
    /// maps a node's `tsrs_type_id` to a registered named type in the project.
    pub(crate) fn to_type_ir_resolving(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        // Guard cycles on non-structural recursion (InlineStruct fields / callback params).
        if let Some(id) = self.tsrs_type_id {
            if !active.insert(id) {
                if let Some(name) = resolve_named(id) {
                    return TypeIR::Named(name);
                }
                return self.alias_or_symbol_ir().unwrap_or(TypeIR::Any);
            }
            let result = self.to_type_ir_inner(resolve_named, active);
            active.remove(&id);
            return result;
        }
        self.to_type_ir_inner(resolve_named, active)
    }

    fn to_type_ir_inner(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        match self.kind {
            TypeKind::String | TypeKind::StringLiteral | TypeKind::TemplateLiteral => {
                return TypeIR::String;
            }
            TypeKind::Number
            | TypeKind::NumberLiteral
            | TypeKind::BigInt
            | TypeKind::BigIntLiteral => {
                return TypeIR::Number;
            }
            TypeKind::Boolean | TypeKind::BooleanLiteral => return TypeIR::Bool,
            TypeKind::Void => return TypeIR::Void,
            TypeKind::Null | TypeKind::Undefined => return TypeIR::Null,
            TypeKind::Never | TypeKind::Any | TypeKind::Unknown | TypeKind::Symbol => {
                return TypeIR::Any;
            }
            _ => {}
        }

        if self.kind == TypeKind::Object
            && let Some(name) = self.canonical_named_type(resolve_named)
        {
            return TypeIR::Named(name);
        }

        match self.kind {
            TypeKind::Array => {
                let elem = self
                    .element
                    .as_deref()
                    .map(|e| e.to_type_ir_resolving(resolve_named, active))
                    .unwrap_or(TypeIR::Any);
                TypeIR::Array(Box::new(elem))
            }
            TypeKind::Tuple => TypeIR::Tuple(
                self.elements
                    .iter()
                    .map(|e| e.to_type_ir_resolving(resolve_named, active))
                    .collect(),
            ),
            TypeKind::Union => self.union_to_type_ir(resolve_named, active),
            TypeKind::Intersection => self.intersection_to_type_ir(resolve_named, active),
            TypeKind::Function => self.function_signature_ir(resolve_named, active),
            TypeKind::Object => {
                if !self.expanded && self.properties.is_empty() {
                    return self.alias_or_symbol_ir().unwrap_or(TypeIR::Any);
                }
                if self.properties.is_empty() {
                    if let Some(idx_val) = &self.index_value_type {
                        return TypeIR::Map(
                            Box::new(TypeIR::String),
                            Box::new(idx_val.to_type_ir_resolving(resolve_named, active)),
                        );
                    }
                    if !self.signatures.is_empty() {
                        return self.to_type_ir_inner_function_only(resolve_named, active);
                    }
                }
                TypeIR::InlineStruct(self.to_field_defs(resolve_named, active))
            }
            TypeKind::TypeParameter => TypeIR::Any,
            _ => TypeIR::Any,
        }
    }

    fn to_type_ir_inner_function_only(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        let temp = Self {
            kind: TypeKind::Function,
            ..self.clone()
        };
        temp.to_type_ir_inner(resolve_named, active)
    }

    fn canonical_named_type(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
    ) -> Option<String> {
        if let Some(id) = self.tsrs_type_id
            && let Some(name) = resolve_named(id)
        {
            return Some(name);
        }
        if let Some(alias) = &self.alias_name
            && is_user_named_reference(alias)
        {
            return Some(alias.clone());
        }
        if let Some(sym) = &self.symbol_name
            && is_user_named_reference(sym)
        {
            return Some(sym.clone());
        }
        None
    }

    fn alias_or_symbol_ir(&self) -> Option<TypeIR> {
        if let Some(alias) = &self.alias_name
            && is_user_named_reference(alias)
        {
            return Some(TypeIR::Named(alias.clone()));
        }
        if let Some(sym) = &self.symbol_name
            && is_user_named_reference(sym)
        {
            return Some(TypeIR::Named(sym.clone()));
        }
        None
    }

    fn to_field_defs(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> Vec<FieldDef> {
        self.properties
            .iter()
            .map(|p| {
                let ty = p.ty.to_type_ir_resolving(resolve_named, active);
                let optional = p.optional || matches!(ty, TypeIR::Option(_));
                FieldDef {
                    rust_name: sanitize_rust_ident(&to_snake_case(&p.name)),
                    name: p.name.clone(),
                    ty,
                    optional,
                }
            })
            .collect()
    }

    fn union_to_type_ir(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        if self.constituents.is_empty() {
            return TypeIR::Any;
        }
        let has_nullish = self.constituents.iter().any(ResolvedType::is_nullish);
        let non_nullish: Vec<&ResolvedType> = self
            .constituents
            .iter()
            .filter(|c| !c.is_nullish())
            .collect();
        if non_nullish.is_empty() {
            return TypeIR::Null;
        }

        let base = if non_nullish.len() == 1 {
            non_nullish[0].to_type_ir_resolving(resolve_named, active)
        } else if non_nullish
            .iter()
            .all(|c| c.kind == TypeKind::StringLiteral)
        {
            TypeIR::String
        } else if non_nullish
            .iter()
            .all(|c| matches!(c.kind, TypeKind::NumberLiteral))
        {
            TypeIR::Number
        } else {
            let lowered: Vec<TypeIR> = non_nullish
                .iter()
                .map(|c| c.to_type_ir_resolving(resolve_named, active))
                .collect();
            let first = &lowered[0];
            if !matches!(first, TypeIR::Any) && lowered.iter().all(|t| t == first) {
                first.clone()
            } else {
                TypeIR::Any
            }
        };
        if has_nullish { wrap_option(base) } else { base }
    }

    fn intersection_to_type_ir(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        if !self.properties.is_empty() {
            return TypeIR::InlineStruct(self.to_field_defs(resolve_named, active));
        }
        let parts: Vec<TypeIR> = self
            .constituents
            .iter()
            .map(|c| c.to_type_ir_resolving(resolve_named, active))
            .collect();
        if parts.iter().all(|p| matches!(p, TypeIR::InlineStruct(_))) {
            let mut merged: Vec<FieldDef> = Vec::new();
            for part in parts {
                if let TypeIR::InlineStruct(fields) = part {
                    for f in fields {
                        if !merged.iter().any(|m| m.name == f.name) {
                            merged.push(f);
                        }
                    }
                }
            }
            return TypeIR::InlineStruct(merged);
        }
        if let Some(concrete) = parts.iter().find(|p| !matches!(p, TypeIR::Any)) {
            return concrete.clone();
        }
        TypeIR::Any
    }

    /// Lower this resolved type into a named `TypeDef` declaration (`Point` -> `Struct`, etc.).
    pub fn to_type_def(&self, name: &str, exported: bool) -> TypeDef {
        self.to_type_def_resolving(name, exported, &|_| None, &mut HashSet::new())
    }

    pub(crate) fn to_type_def_resolving(
        &self,
        name: &str,
        exported: bool,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeDef {
        match self.kind {
            TypeKind::Object | TypeKind::Function if !self.properties.is_empty() => {
                TypeDef::Struct {
                    name: name.to_string(),
                    fields: self.to_field_defs(resolve_named, active),
                    exported,
                }
            }
            TypeKind::Object if self.index_value_type.is_some() => {
                let val = self
                    .index_value_type
                    .as_deref()
                    .map(|v| v.to_type_ir_resolving(resolve_named, active))
                    .unwrap_or(TypeIR::Any);
                TypeDef::Alias {
                    name: name.to_string(),
                    target: TypeIR::Map(Box::new(TypeIR::String), Box::new(val)),
                    exported,
                }
            }
            TypeKind::Union => {
                if let Some(values) = self.string_literal_values()
                    && !values.is_empty()
                    && values.iter().all(|v| is_pascal_case_ident(v))
                {
                    return TypeDef::Enum {
                        name: name.to_string(),
                        variants: values,
                        exported,
                    };
                }
                TypeDef::Alias {
                    name: name.to_string(),
                    target: self.body_type_ir_without_self_alias(resolve_named, active),
                    exported,
                }
            }
            _ => TypeDef::Alias {
                name: name.to_string(),
                target: self.body_type_ir_without_self_alias(resolve_named, active),
                exported,
            },
        }
    }

    /// Compute this type's underlying body `TypeIR` for a `TypeDef::Alias` target, ignoring any
    /// `Named(self_name)` mapping for `self` itself so `type PointMap = Record<string, Point>` becomes
    /// `Alias(PointMap, Map(String, ...))` rather than a self-referential `Named("PointMap")`.
    fn body_type_ir_without_self_alias(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        match self.kind {
            TypeKind::Object if !self.expanded && self.properties.is_empty() => {
                self.alias_or_symbol_ir().unwrap_or(TypeIR::Any)
            }
            TypeKind::Object => TypeIR::InlineStruct(self.to_field_defs(resolve_named, active)),
            TypeKind::Intersection => self.intersection_to_type_ir(resolve_named, active),
            TypeKind::Union => self.union_to_type_ir(resolve_named, active),
            TypeKind::Function => self.function_signature_ir(resolve_named, active),
            TypeKind::Array => {
                let elem = self
                    .element
                    .as_deref()
                    .map(|e| e.to_type_ir_resolving(resolve_named, active))
                    .unwrap_or(TypeIR::Any);
                TypeIR::Array(Box::new(elem))
            }
            TypeKind::Tuple => TypeIR::Tuple(
                self.elements
                    .iter()
                    .map(|e| e.to_type_ir_resolving(resolve_named, active))
                    .collect(),
            ),
            _ => self.to_type_ir_inner(&|_| None, active),
        }
    }

    fn function_signature_ir(
        &self,
        resolve_named: &dyn Fn(u32) -> Option<String>,
        active: &mut HashSet<u32>,
    ) -> TypeIR {
        self.signatures
            .first()
            .map(|sig| {
                let params = sig
                    .parameters
                    .iter()
                    .map(|p| {
                        let base = p.ty.to_type_ir_resolving(resolve_named, active);
                        if p.optional { wrap_option(base) } else { base }
                    })
                    .collect();
                let ret = sig.return_type.to_type_ir_resolving(resolve_named, active);
                TypeIR::Callback {
                    params,
                    ret: Box::new(ret),
                }
            })
            .unwrap_or(TypeIR::Any)
    }
}

fn wrap_option(ty: TypeIR) -> TypeIR {
    match ty {
        TypeIR::Option(_) => ty,
        other => TypeIR::Option(Box::new(other)),
    }
}

fn is_pascal_case_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_ts_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// Names that tsrs may report as `aliasSymbol` / `symbol` which are generic helpers or standard-library
/// containers rather than standalone named structs/enums in Rusty's emitted module set.
pub fn is_user_named_reference(name: &str) -> bool {
    if !is_ts_identifier(name) || name.starts_with("__") {
        return false;
    }
    !matches!(
        name,
        "Array"
            | "ReadonlyArray"
            | "Set"
            | "ReadonlySet"
            | "Map"
            | "ReadonlyMap"
            | "WeakMap"
            | "WeakSet"
            | "Record"
            | "Promise"
            | "Partial"
            | "Required"
            | "Readonly"
            | "Pick"
            | "Omit"
            | "Exclude"
            | "Extract"
            | "NonNullable"
            | "ReturnType"
            | "Parameters"
            | "ConstructorParameters"
            | "InstanceType"
            | "Awaited"
            | "Capitalize"
            | "Uncapitalize"
            | "Uppercase"
            | "Lowercase"
            | "String"
            | "Number"
            | "Boolean"
            | "Object"
            | "Function"
            | "RegExp"
            | "Symbol"
            | "Error"
            | "Date"
            | "infer"
            | "input"
            | "output"
            | "TypeOf"
            | "ZodType"
            | "ZodTypeAny"
            | "ZodSchema"
            | "ZodObject"
            | "ZodString"
            | "ZodNumber"
            | "ZodBoolean"
            | "ZodArray"
            | "ZodEnum"
            | "ZodNativeEnum"
            | "ZodLiteral"
            | "ZodUnion"
            | "ZodDiscriminatedUnion"
            | "ZodIntersection"
            | "ZodTuple"
            | "ZodRecord"
            | "ZodMap"
            | "ZodSet"
            | "ZodOptional"
            | "ZodNullable"
            | "ZodDefault"
            | "ZodCatch"
            | "ZodEffects"
            | "ZodPipeline"
            | "ZodBranded"
            | "ZodLazy"
            | "ZodPromise"
            | "ZodFunction"
            | "baseObjectOutputType"
            | "objectOutputType"
            | "baseObjectInputType"
            | "objectInputType"
            | "addQuestionMarks"
            | "makePartial"
            | "ReactNode"
            | "ReactElement"
            | "JSX"
    )
}

/// Symbol lookup result, following import aliases across modules to the target declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolInfo {
    /// Name of the symbol as written at the queried position (or export name).
    pub name: String,
    /// `SymbolFlags` of the target (alias-resolved) symbol.
    pub flags: u32,
    pub kind: SymbolKind,
    pub is_import_alias: bool,
    /// Name of the target symbol after `getAliasedSymbol` (e.g. `AliasedPoint` -> `Point`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliased_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fully_qualified_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declaration_files: Vec<String>,
    /// Declared type for type symbols (`getDeclaredTypeOfSymbol`), resolved structurally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_type: Option<ResolvedType>,
    /// Value type for value symbols (`getTypeOfSymbol`), resolved structurally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<ResolvedType>,
}

/// Cheap type summary (no recursive property expansion) for high-volume span queries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeSummary {
    pub text: String,
    pub flags: u32,
    pub kind: TypeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_name: Option<String>,
}

impl TypeSummary {
    pub fn is_primitive_like(&self) -> bool {
        matches!(
            self.kind,
            TypeKind::String
                | TypeKind::Number
                | TypeKind::Boolean
                | TypeKind::Void
                | TypeKind::Null
                | TypeKind::Undefined
                | TypeKind::Any
                | TypeKind::Unknown
        )
    }
}

/// Result of querying a byte span in a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeTypeMatch {
    pub ty: ResolvedType,
    /// True when an exact tsrs AST node span matched `(byte_start, byte_end)`.
    pub exact_span_match: bool,
    /// tsrs AST `Kind` of the node used (`None` when position fallback was used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tsrs_node_kind: Option<String>,
    /// UTF-16 position used by position-based requests.
    pub utf16_position: u32,
}
