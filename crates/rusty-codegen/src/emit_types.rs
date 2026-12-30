use std::collections::{BTreeMap, HashSet};

use rusty_ir::{
    AppIR, ClassDefIR, ComponentIR, ExprIR, FieldDef, LocalBindingIR, SpreadItem, TypeDef, TypeIR,
    sanitize_rust_ident, to_pascal_case,
};

use crate::emit_expr::{
    BindingInfo, CodegenCtx, ComponentSig, Scope, VarKind, emit_args_with_sig, emit_expr,
    emit_expr_owned, emit_new, emit_stmts, find_reassigned_locals,
};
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

/// Compute a deterministic, collision-free Rust struct name for an inline TypeScript object type.
pub fn inline_struct_name(fields: &[FieldDef]) -> String {
    let mut name = String::from("Inline");
    for f in fields.iter().take(3) {
        name.push_str(&to_pascal_case(&f.name));
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for f in fields {
        for b in f.name.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        let ty_str = type_ir_to_rust(&f.ty);
        for b in ty_str.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= if f.optional { 1 } else { 0 };
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{name}H{:04x}", (hash & 0xffff) as u16)
}

/// Collect all inline object structs occurring anywhere in `app` (deduplicated by canonical name).
pub fn collect_inline_structs(app: &AppIR) -> BTreeMap<String, Vec<FieldDef>> {
    let mut out = BTreeMap::new();
    fn visit_type(ty: &TypeIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
        match ty {
            TypeIR::Array(inner) | TypeIR::Option(inner) => visit_type(inner, out),
            TypeIR::Tuple(elems) => {
                for e in elems {
                    visit_type(e, out);
                }
            }
            TypeIR::Map(k, v) => {
                visit_type(k, out);
                visit_type(v, out);
            }
            TypeIR::Callback { params, ret } => {
                for p in params {
                    visit_type(p, out);
                }
                visit_type(ret, out);
            }
            TypeIR::InlineStruct(fields) => {
                for f in fields {
                    visit_type(&f.ty, out);
                }
                let name = inline_struct_name(fields);
                out.entry(name).or_insert_with(|| fields.clone());
            }
            _ => {}
        }
    }
    fn visit_stmt(stmt: &rusty_ir::StmtIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
        match stmt {
            rusty_ir::StmtIR::Let { ty: Some(t), .. } => {
                visit_type(t, out);
            }
            rusty_ir::StmtIR::If {
                consequent,
                alternate,
                ..
            } => {
                for s in consequent {
                    visit_stmt(s, out);
                }
                if let Some(alt) = alternate {
                    for s in alt {
                        visit_stmt(s, out);
                    }
                }
            }
            rusty_ir::StmtIR::While { body, .. } | rusty_ir::StmtIR::ForOf { body, .. } => {
                for s in body {
                    visit_stmt(s, out);
                }
            }
            rusty_ir::StmtIR::For { init, body, .. } => {
                if let Some(i) = init {
                    visit_stmt(i, out);
                }
                for s in body {
                    visit_stmt(s, out);
                }
            }
            rusty_ir::StmtIR::Switch { cases, .. } => {
                for c in cases {
                    for s in &c.body {
                        visit_stmt(s, out);
                    }
                }
            }
            rusty_ir::StmtIR::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                for s in try_body {
                    visit_stmt(s, out);
                }
                for s in catch_body {
                    visit_stmt(s, out);
                }
                for s in finally_body {
                    visit_stmt(s, out);
                }
            }
            _ => {}
        }
    }

    for td in &app.types {
        match td {
            TypeDef::Struct { fields, .. } => {
                for f in fields {
                    visit_type(&f.ty, &mut out);
                }
            }
            TypeDef::Alias { target, .. } => visit_type(target, &mut out),
            TypeDef::Enum { .. } => {}
        }
    }
    for c in &app.constants {
        if let Some(t) = &c.ty {
            visit_type(t, &mut out);
        }
    }
    for h in &app.helpers {
        for p in &h.params {
            if let Some(t) = &p.ty {
                visit_type(t, &mut out);
            }
        }
        if let Some(rt) = &h.return_type {
            visit_type(rt, &mut out);
        }
        for s in &h.body {
            visit_stmt(s, &mut out);
        }
    }
    for cls in &app.classes {
        for f in &cls.fields {
            visit_type(&f.ty, &mut out);
        }
        for p in &cls.constructor_params {
            if let Some(t) = &p.ty {
                visit_type(t, &mut out);
            }
        }
        for m in &cls.methods {
            for p in &m.params {
                if let Some(t) = &p.ty {
                    visit_type(t, &mut out);
                }
            }
            if let Some(rt) = &m.return_type {
                visit_type(rt, &mut out);
            }
            for s in &m.body {
                visit_stmt(s, &mut out);
            }
        }
    }
    for comp in &app.components {
        for p in &comp.props {
            visit_type(&p.ty, &mut out);
        }
        for l in &comp.locals {
            if let Some(t) = &l.ty {
                visit_type(t, &mut out);
            }
        }
        for h in &comp.handlers {
            for p in &h.params {
                if let Some(t) = &p.ty {
                    visit_type(t, &mut out);
                }
            }
            if let Some(rt) = &h.return_type {
                visit_type(rt, &mut out);
            }
        }
    }
    for m in &app.modules {
        collect_inline_structs_from_module(m, &mut out);
    }
    out
}

/// Collect inline object structs occurring within a single [`rusty_ir::ModuleIR`].
pub(crate) fn collect_inline_structs_from_module(
    module: &rusty_ir::ModuleIR,
    out: &mut BTreeMap<String, Vec<FieldDef>>,
) {
    fn visit_type(ty: &TypeIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
        match ty {
            TypeIR::Array(inner) | TypeIR::Option(inner) => visit_type(inner, out),
            TypeIR::Tuple(elems) => {
                for e in elems {
                    visit_type(e, out);
                }
            }
            TypeIR::Map(k, v) => {
                visit_type(k, out);
                visit_type(v, out);
            }
            TypeIR::Callback { params, ret } => {
                for p in params {
                    visit_type(p, out);
                }
                visit_type(ret, out);
            }
            TypeIR::InlineStruct(fields) => {
                for f in fields {
                    visit_type(&f.ty, out);
                }
                let name = inline_struct_name(fields);
                out.entry(name).or_insert_with(|| fields.clone());
            }
            _ => {}
        }
    }
    fn visit_stmt(stmt: &rusty_ir::StmtIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
        match stmt {
            rusty_ir::StmtIR::Let { ty: Some(t), .. } => {
                visit_type(t, out);
            }
            rusty_ir::StmtIR::If {
                consequent,
                alternate,
                ..
            } => {
                for s in consequent {
                    visit_stmt(s, out);
                }
                if let Some(alt) = alternate {
                    for s in alt {
                        visit_stmt(s, out);
                    }
                }
            }
            rusty_ir::StmtIR::While { body, .. } | rusty_ir::StmtIR::ForOf { body, .. } => {
                for s in body {
                    visit_stmt(s, out);
                }
            }
            rusty_ir::StmtIR::For { init, body, .. } => {
                if let Some(i) = init {
                    visit_stmt(i, out);
                }
                for s in body {
                    visit_stmt(s, out);
                }
            }
            rusty_ir::StmtIR::Switch { cases, .. } => {
                for c in cases {
                    for s in &c.body {
                        visit_stmt(s, out);
                    }
                }
            }
            rusty_ir::StmtIR::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                for s in try_body {
                    visit_stmt(s, out);
                }
                for s in catch_body {
                    visit_stmt(s, out);
                }
                for s in finally_body {
                    visit_stmt(s, out);
                }
            }
            _ => {}
        }
    }

    for td in &module.types {
        match td {
            TypeDef::Struct { fields, .. } => {
                for f in fields {
                    visit_type(&f.ty, out);
                }
            }
            TypeDef::Alias { target, .. } => visit_type(target, out),
            TypeDef::Enum { .. } => {}
        }
    }
    for c in &module.constants {
        if let Some(t) = &c.ty {
            visit_type(t, out);
        }
    }
    for h in &module.helpers {
        for p in &h.params {
            if let Some(t) = &p.ty {
                visit_type(t, out);
            }
        }
        if let Some(rt) = &h.return_type {
            visit_type(rt, out);
        }
        for s in &h.body {
            visit_stmt(s, out);
        }
    }
    for cls in &module.classes {
        for f in &cls.fields {
            visit_type(&f.ty, out);
        }
        for p in &cls.constructor_params {
            if let Some(t) = &p.ty {
                visit_type(t, out);
            }
        }
        for m in &cls.methods {
            for p in &m.params {
                if let Some(t) = &p.ty {
                    visit_type(t, out);
                }
            }
            if let Some(rt) = &m.return_type {
                visit_type(rt, out);
            }
            for s in &m.body {
                visit_stmt(s, out);
            }
        }
    }
    for comp in &module.components {
        for p in &comp.props {
            visit_type(&p.ty, out);
        }
        for l in &comp.locals {
            if let Some(t) = &l.ty {
                visit_type(t, out);
            }
        }
        for h in &comp.handlers {
            for p in &h.params {
                if let Some(t) = &p.ty {
                    visit_type(t, out);
                }
            }
            if let Some(rt) = &h.return_type {
                visit_type(rt, out);
            }
        }
    }
}

/// Convert a [`TypeIR`] into its Rust type syntax.
pub fn type_ir_to_rust(ty: &TypeIR) -> String {
    match ty {
        TypeIR::String => "String".to_string(),
        TypeIR::Number => "f64".to_string(),
        TypeIR::Bool => "bool".to_string(),
        TypeIR::Void | TypeIR::Null => "()".to_string(),
        TypeIR::Array(inner) => format!("Vec<{}>", type_ir_to_rust(inner)),
        TypeIR::Tuple(items) => {
            if items.is_empty() {
                "()".to_string()
            } else if items.len() == 1 {
                format!("({},)", type_ir_to_rust(&items[0]))
            } else {
                format!(
                    "({})",
                    items
                        .iter()
                        .map(type_ir_to_rust)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeIR::Option(inner) => format!("Option<{}>", type_ir_to_rust(inner)),
        TypeIR::Map(k, v) => format!("HashMap<{}, {}>", type_ir_to_rust(k), type_ir_to_rust(v)),
        TypeIR::InlineStruct(fields) => inline_struct_name(fields),
        TypeIR::Named(name) => {
            let is_three = name.starts_with("THREE.");
            let stripped = name
                .strip_prefix("React.")
                .or_else(|| name.strip_prefix("THREE."))
                .unwrap_or(name.as_str());
            if !is_three && is_dom_event_type_name(stripped) {
                if stripped == "KeyboardEvent" {
                    "KeyboardEvent".to_string()
                } else {
                    "()".to_string()
                }
            } else {
                match stripped {
                    "ReactNode" | "JSX.Element" | "ReactElement" => "VNode".to_string(),
                    "CSSProperties" => "NativeStyle".to_string(),
                    "JsError" | "Error" | "TypeError" | "RangeError" | "ReferenceError"
                    | "SyntaxError" | "URIError" | "EvalError" | "DOMException" => {
                        "JsError".to_string()
                    }
                    "Date" => "JsDate".to_string(),
                    "RegExp" => "JsRegExp".to_string(),
                    "Float32Array" | "Float64Array" => "Float32Array".to_string(),
                    "Uint8Array" | "Int8Array" | "Uint8ClampedArray" | "Uint16Array"
                    | "Int16Array" | "Uint32Array" | "Int32Array" => "Uint8Array".to_string(),
                    "ArrayBuffer" => "ArrayBuffer".to_string(),
                    "DataView" => "DataView".to_string(),
                    "Blob" => "Blob".to_string(),
                    "File" => "File".to_string(),
                    "TextDecoder" => "TextDecoder".to_string(),
                    "TextEncoder" => "TextEncoder".to_string(),
                    "URLSearchParams" => "URLSearchParams".to_string(),
                    "URL" => "JsUrl".to_string(),
                    "Path2D" => "Path2D".to_string(),
                    "AbortController" => "AbortController".to_string(),
                    "AbortSignal" => "AbortSignal".to_string(),
                    "Worker" | "JsWorker" => "JsWorker".to_string(),
                    "Image" | "HTMLImageElement" => "HTMLImageElement".to_string(),
                    "HTMLElement" | "Element" | "Node" => "HTMLElement".to_string(),
                    "HTMLCanvasElement" => "HTMLCanvasElement".to_string(),
                    "HTMLAudioElement" => "HTMLAudioElement".to_string(),
                    "HTMLInputElement" => "HTMLInputElement".to_string(),
                    "Document" | "JsDocument" => "JsDocument".to_string(),
                    "DOMRect" => "DOMRect".to_string(),
                    "CSSStyleDeclaration" => "CSSStyleDeclaration".to_string(),
                    "FontFace" => "FontFace".to_string(),
                    "FontFaceSet" => "FontFaceSet".to_string(),
                    "EventTarget" | "JsEventTarget" => "JsEventTarget".to_string(),
                    "Intl.DateTimeFormat" | "IntlDateTimeFormat" => {
                        "IntlDateTimeFormat".to_string()
                    }
                    "Intl.NumberFormat" | "IntlNumberFormat" => "IntlNumberFormat".to_string(),
                    "CanvasRenderingContext2D" => "CanvasRenderingContext2D".to_string(),
                    "ResizeObserver" => "ResizeObserver".to_string(),
                    "AudioContext" => "AudioContext".to_string(),
                    "AudioBuffer" => "AudioBuffer".to_string(),
                    "MediaStream" => "MediaStream".to_string(),
                    "MediaStreamAudioSourceNode" => "MediaStreamAudioSourceNode".to_string(),
                    "AnalyserNode" => "AnalyserNode".to_string(),
                    "ScriptProcessorNode" => "ScriptProcessorNode".to_string(),
                    "GainNode" => "GainNode".to_string(),
                    // WebGL2
                    "WebGL2RenderingContext" | "WebGLRenderingContext" => {
                        "WebGL2RenderingContext".to_string()
                    }
                    "WebGLBuffer"
                    | "WebGLFramebuffer"
                    | "WebGLProgram"
                    | "WebGLQuery"
                    | "WebGLRenderbuffer"
                    | "WebGLSampler"
                    | "WebGLShader"
                    | "WebGLSync"
                    | "WebGLTexture"
                    | "WebGLTransformFeedback"
                    | "WebGLUniformLocation"
                    | "WebGLVertexArrayObject" => stripped.to_string(),
                    // WebGPU
                    "GPU"
                    | "GPUAdapter"
                    | "GPUBindGroup"
                    | "GPUBindGroupLayout"
                    | "GPUBuffer"
                    | "GPUBufferUsage"
                    | "GPUCanvasContext"
                    | "GPUColorWrite"
                    | "GPUCommandBuffer"
                    | "GPUCommandEncoder"
                    | "GPUComputePassEncoder"
                    | "GPUComputePipeline"
                    | "GPUDevice"
                    | "GPUMapMode"
                    | "GPUPipelineLayout"
                    | "GPUQuerySet"
                    | "GPUQueue"
                    | "GPURenderBundle"
                    | "GPURenderBundleEncoder"
                    | "GPURenderPassEncoder"
                    | "GPURenderPipeline"
                    | "GPUSampler"
                    | "GPUShaderModule"
                    | "GPUShaderStage"
                    | "GPUTexture"
                    | "GPUTextureUsage"
                    | "GPUTextureView" => stripped.to_string(),
                    // Three.js
                    "Color" if is_three => "ThreeColor".to_string(),
                    "ThreeColor" => "ThreeColor".to_string(),
                    "Vector2" | "Vector3" | "Vector4" | "Euler" | "Quaternion" | "Matrix3"
                    | "Matrix4" | "Box3" | "Sphere" | "Ray" | "Plane" | "Frustum" | "Raycaster"
                    | "Clock" | "ThreeMathUtils" | "WebGLRenderTarget" | "InstancedMesh"
                    | "Scene" | "Camera" | "PerspectiveCamera" | "OrthographicCamera"
                    | "WebGLRenderer" => stripped.to_string(),
                    "BufferAttribute"
                    | "Float32BufferAttribute"
                    | "Uint16BufferAttribute"
                    | "Uint32BufferAttribute"
                    | "InstancedBufferAttribute" => "BufferAttribute".to_string(),
                    "BufferGeometry"
                    | "BoxGeometry"
                    | "SphereGeometry"
                    | "PlaneGeometry"
                    | "CylinderGeometry"
                    | "TorusGeometry"
                    | "CircleGeometry"
                    | "RingGeometry"
                    | "ConeGeometry"
                    | "IcosahedronGeometry"
                    | "InstancedBufferGeometry" => "BufferGeometry".to_string(),
                    "Texture" | "DataTexture" | "Data3DTexture" | "DataArrayTexture"
                    | "CanvasTexture" | "CubeTexture" | "DepthTexture" => "Texture".to_string(),
                    "Material"
                    | "MeshBasicMaterial"
                    | "MeshStandardMaterial"
                    | "MeshPhysicalMaterial"
                    | "MeshLambertMaterial"
                    | "MeshPhongMaterial"
                    | "ShaderMaterial"
                    | "RawShaderMaterial"
                    | "NodeMaterial"
                    | "MeshBasicNodeMaterial"
                    | "MeshStandardNodeMaterial"
                    | "MeshPhysicalNodeMaterial"
                    | "PointsMaterial"
                    | "LineBasicMaterial"
                    | "SpriteMaterial" => "Material".to_string(),
                    "Object3D" | "Group" | "Mesh" | "Points" | "Line" | "LineSegments"
                    | "Sprite" | "AmbientLight" | "DirectionalLight" | "PointLight"
                    | "HemisphereLight" | "SpotLight" => "Object3D".to_string(),
                    other if other.starts_with("JsSet<") => other.to_string(),
                    _ => type_ident(stripped),
                }
            }
        }
        TypeIR::Callback { params, ret } => {
            if !matches!(ret.as_ref(), TypeIR::Void | TypeIR::Null | TypeIR::Any) {
                let p_list = params
                    .iter()
                    .map(type_ir_to_rust)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Box<dyn FnMut({p_list}) -> {}>", type_ir_to_rust(ret))
            } else if params.is_empty() {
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
        TypeIR::Tuple(items) => items
            .iter()
            .any(|t| type_contains_callback(t, callback_types)),
        TypeIR::InlineStruct(fields) => fields
            .iter()
            .any(|f| type_contains_callback(&f.ty, callback_types)),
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
    collect_callback_types_from_defs(&app.types)
}

/// Compute the set of named types within `types` that transitively contain a `Callback`.
pub(crate) fn collect_callback_types_from_defs(types: &[TypeDef]) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for td in types {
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

/// Emit a single [`TypeDef`] (`struct`, `enum`, or `type` alias).
pub(crate) fn emit_type_def(
    td: &TypeDef,
    ctx: &CodegenCtx,
    props_with_children: &HashSet<String>,
) -> (String, String) {
    match td {
        TypeDef::Struct { name, fields, .. } => {
            let rust_type_name = type_ident(name);
            let has_children = props_with_children.contains(&rust_type_name)
                && !fields.iter().any(|f| f.name == "children");
            let has_cb =
                ctx.callback_types.contains(name) || props_with_children.contains(&rust_type_name);
            let code = emit_struct_def(&rust_type_name, fields, has_cb, has_children);
            (rust_type_name, code)
        }
        TypeDef::Enum { name, variants, .. } => {
            let rust_type_name = type_ident(name);
            let code = emit_enum_def(&rust_type_name, variants);
            (rust_type_name, code)
        }
        TypeDef::Alias { name, target, .. } => {
            let rust_type_name = type_ident(name);
            let code = format!("pub type {rust_type_name} = {};", type_ir_to_rust(target));
            (rust_type_name, code)
        }
    }
}

/// Emit a synthesized component props struct for `comp`.
pub(crate) fn emit_props_struct(
    comp: &ComponentIR,
    sig: &ComponentSig,
    ctx: &CodegenCtx,
) -> Option<(String, String)> {
    if comp.props.is_empty() && !comp.has_children {
        return None;
    }
    let props_name = sig.props_struct_name.clone()?;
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
    Some((
        props_name.clone(),
        emit_props_struct_def(&props_name, &fields, has_cb, comp.has_children),
    ))
}

/// Emit a module-level constant as a helper function (`pub fn const_<name>() -> T`).
pub(crate) fn emit_const_fn(binding: &LocalBindingIR, ctx: &CodegenCtx) -> String {
    let fn_name = const_fn_name(&binding.name);
    let inferred_ty = binding
        .ty
        .clone()
        .or_else(|| infer_const_type(&binding.init, ctx))
        .or_else(|| crate::emit_expr::infer_expr_type(&binding.init, ctx, &Scope::new()))
        .unwrap_or(TypeIR::JsonValue);
    let ret_ty = type_ir_to_rust(&inferred_ty);
    let mut scope = Scope::new();
    scope.expected_type = Some(inferred_ty);
    let body = emit_expr(&binding.init, ctx, &scope);
    format!("pub fn {fn_name}() -> {ret_ty} {{\n    {body}\n}}")
}

/// Emit a minimal `src/types.rs` for module mode containing only shared content-hashed `Inline*` structs.
pub(crate) fn emit_inline_structs_only(
    inline_structs: &BTreeMap<String, Vec<FieldDef>>,
    callback_types: &HashSet<String>,
) -> String {
    if inline_structs.is_empty() {
        return "// Shared inline structs (none required for this project).\n".to_string();
    }
    let mut sections = Vec::new();
    let needs_serde = inline_structs.values().any(|fields| {
        fields
            .iter()
            .any(|f| !type_contains_callback(&f.ty, callback_types))
    });
    let mut imports = vec!["use rusty_runtime::prelude::*;".to_string()];
    if needs_serde {
        imports.push("use serde::{Deserialize, Serialize};".to_string());
    }
    sections.push(imports.join("\n"));
    for (name, fields) in inline_structs {
        let has_cb = fields
            .iter()
            .any(|f| type_contains_callback(&f.ty, callback_types));
        sections.push(emit_struct_def(name, fields, has_cb, false));
    }
    format!("{}\n", sections.join("\n\n"))
}

/// Emit a single hoisted `Inline*` struct definition (used for module-private inline structs).
pub(crate) fn emit_inline_struct_def(
    name: &str,
    fields: &[FieldDef],
    callback_types: &HashSet<String>,
) -> String {
    let has_cb = fields
        .iter()
        .any(|f| type_contains_callback(&f.ty, callback_types));
    emit_struct_def(name, fields, has_cb, false)
}

/// Return `true` if `ty` can be referenced directly from `src/types.rs` without importing any
/// generated module (primitives, collections, runtime builtins, and other `Inline*` structs).
pub(crate) fn is_portable_inline_type(ty: &TypeIR) -> bool {
    match ty {
        TypeIR::Array(inner) | TypeIR::Option(inner) => is_portable_inline_type(inner),
        TypeIR::Tuple(elems) => elems.iter().all(is_portable_inline_type),
        TypeIR::Map(k, v) => is_portable_inline_type(k) && is_portable_inline_type(v),
        TypeIR::Callback { params, ret } => {
            params.iter().all(is_portable_inline_type) && is_portable_inline_type(ret)
        }
        TypeIR::InlineStruct(fields) => fields.iter().all(|f| is_portable_inline_type(&f.ty)),
        TypeIR::Named(name) => {
            let is_three = name.starts_with("THREE.");
            let stripped = name
                .strip_prefix("React.")
                .or_else(|| name.strip_prefix("THREE."))
                .unwrap_or(name.as_str());
            if !is_three && is_dom_event_type_name(stripped) {
                return true;
            }
            if stripped.starts_with("JsSet<") {
                return true;
            }
            is_builtin_runtime_type_name(stripped)
        }
        TypeIR::String
        | TypeIR::Number
        | TypeIR::Bool
        | TypeIR::Void
        | TypeIR::Null
        | TypeIR::JsonValue
        | TypeIR::Any => true,
    }
}

fn is_builtin_runtime_type_name(stripped: &str) -> bool {
    matches!(
        stripped,
        "ReactNode"
            | "JSX.Element"
            | "ReactElement"
            | "CSSProperties"
            | "JsError"
            | "Error"
            | "TypeError"
            | "RangeError"
            | "ReferenceError"
            | "SyntaxError"
            | "URIError"
            | "EvalError"
            | "DOMException"
            | "Date"
            | "RegExp"
            | "Float32Array"
            | "Float64Array"
            | "Uint8Array"
            | "Int8Array"
            | "Uint8ClampedArray"
            | "Uint16Array"
            | "Int16Array"
            | "Uint32Array"
            | "Int32Array"
            | "ArrayBuffer"
            | "DataView"
            | "Blob"
            | "File"
            | "TextDecoder"
            | "TextEncoder"
            | "URLSearchParams"
            | "URL"
            | "Path2D"
            | "AbortController"
            | "AbortSignal"
            | "Worker"
            | "JsWorker"
            | "Image"
            | "HTMLImageElement"
            | "HTMLElement"
            | "Element"
            | "Node"
            | "HTMLCanvasElement"
            | "HTMLAudioElement"
            | "HTMLInputElement"
            | "Document"
            | "JsDocument"
            | "DOMRect"
            | "CSSStyleDeclaration"
            | "FontFace"
            | "FontFaceSet"
            | "EventTarget"
            | "JsEventTarget"
            | "Intl.DateTimeFormat"
            | "IntlDateTimeFormat"
            | "Intl.NumberFormat"
            | "IntlNumberFormat"
            | "CanvasRenderingContext2D"
            | "ResizeObserver"
            | "AudioContext"
            | "AudioBuffer"
            | "MediaStream"
            | "MediaStreamAudioSourceNode"
            | "AnalyserNode"
            | "ScriptProcessorNode"
            | "GainNode"
            | "WebGL2RenderingContext"
            | "WebGLRenderingContext"
            | "WebGLBuffer"
            | "WebGLFramebuffer"
            | "WebGLProgram"
            | "WebGLQuery"
            | "WebGLRenderbuffer"
            | "WebGLSampler"
            | "WebGLShader"
            | "WebGLSync"
            | "WebGLTexture"
            | "WebGLTransformFeedback"
            | "WebGLUniformLocation"
            | "WebGLVertexArrayObject"
            | "GPU"
            | "GPUAdapter"
            | "GPUBindGroup"
            | "GPUBindGroupLayout"
            | "GPUBuffer"
            | "GPUBufferUsage"
            | "GPUCanvasContext"
            | "GPUColorWrite"
            | "GPUCommandBuffer"
            | "GPUCommandEncoder"
            | "GPUComputePassEncoder"
            | "GPUComputePipeline"
            | "GPUDevice"
            | "GPUMapMode"
            | "GPUPipelineLayout"
            | "GPUQuerySet"
            | "GPUQueue"
            | "GPURenderBundle"
            | "GPURenderBundleEncoder"
            | "GPURenderPassEncoder"
            | "GPURenderPipeline"
            | "GPUSampler"
            | "GPUShaderModule"
            | "GPUShaderStage"
            | "GPUTexture"
            | "GPUTextureUsage"
            | "GPUTextureView"
            | "ThreeColor"
            | "Vector2"
            | "Vector3"
            | "Vector4"
            | "Euler"
            | "Quaternion"
            | "Matrix3"
            | "Matrix4"
            | "Box3"
            | "Sphere"
            | "Ray"
            | "Plane"
            | "Frustum"
            | "Raycaster"
            | "Clock"
            | "ThreeMathUtils"
            | "WebGLRenderTarget"
            | "InstancedMesh"
            | "Scene"
            | "Camera"
            | "PerspectiveCamera"
            | "OrthographicCamera"
            | "WebGLRenderer"
            | "BufferAttribute"
            | "Float32BufferAttribute"
            | "Uint16BufferAttribute"
            | "Uint32BufferAttribute"
            | "InstancedBufferAttribute"
            | "BufferGeometry"
            | "BoxGeometry"
            | "SphereGeometry"
            | "PlaneGeometry"
            | "CylinderGeometry"
            | "TorusGeometry"
            | "CircleGeometry"
            | "RingGeometry"
            | "ConeGeometry"
            | "IcosahedronGeometry"
            | "InstancedBufferGeometry"
            | "Texture"
            | "DataTexture"
            | "Data3DTexture"
            | "DataArrayTexture"
            | "CanvasTexture"
            | "CubeTexture"
            | "DepthTexture"
            | "Material"
            | "MeshBasicMaterial"
            | "MeshStandardMaterial"
            | "MeshPhysicalMaterial"
            | "MeshLambertMaterial"
            | "MeshPhongMaterial"
            | "ShaderMaterial"
            | "RawShaderMaterial"
            | "NodeMaterial"
            | "MeshBasicNodeMaterial"
            | "MeshStandardNodeMaterial"
            | "MeshPhysicalNodeMaterial"
            | "PointsMaterial"
            | "LineBasicMaterial"
            | "SpriteMaterial"
            | "Object3D"
            | "Group"
            | "Mesh"
            | "Points"
            | "Line"
            | "LineSegments"
            | "Sprite"
            | "AmbientLight"
            | "DirectionalLight"
            | "PointLight"
            | "HemisphereLight"
            | "SpotLight"
    )
}

/// Emit `src/types.rs` containing all IR types, synthesized component props structs, and constants.
pub fn emit_types_rs(app: &AppIR, ctx: &CodegenCtx) -> String {
    let mut sections: Vec<String> = Vec::new();
    let mut emitted_names: HashSet<String> = HashSet::new();

    let inline_structs = collect_inline_structs(app);
    let mut needs_serde = !inline_structs.is_empty();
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
        let (rust_type_name, code) = emit_type_def(td, ctx, &props_with_children);
        emitted_names.insert(rust_type_name);
        sections.push(code);
    }

    // Emit hoisted structs for inline TypeScript object types (`{ a: T, b: U }`).
    for (name, fields) in &inline_structs {
        if emitted_names.insert(name.clone()) {
            let has_cb = fields
                .iter()
                .any(|f| type_contains_callback(&f.ty, &ctx.callback_types));
            sections.push(emit_struct_def(name, fields, has_cb, false));
        }
    }

    // Synthesize props structs for components whose props struct wasn't already declared in app.types.
    for comp in &app.components {
        let Some(sig) = ctx.component_sigs.get(&comp.name) else {
            continue;
        };
        let Some(props_name) = &sig.props_struct_name else {
            continue;
        };
        if emitted_names.contains(props_name) {
            continue;
        }
        if let Some((name, code)) = emit_props_struct(comp, sig, ctx) {
            emitted_names.insert(name);
            sections.push(code);
        }
    }

    // Emit module-level constants as helper functions because String/Vec aren't const-constructible.
    for binding in &app.constants {
        sections.push(emit_const_fn(binding, ctx));
    }

    for class in &app.classes {
        sections.push(emit_class_def(class, ctx));
    }

    format!("{}\n", sections.join("\n\n"))
}

fn is_known_runtime_base_class(name: &str) -> bool {
    let stripped = name.strip_prefix("THREE.").unwrap_or(name);
    matches!(
        stripped,
        "EventTarget"
            | "Error"
            | "TypeError"
            | "RangeError"
            | "ReferenceError"
            | "SyntaxError"
            | "URIError"
            | "EvalError"
            | "DOMException"
            | "Object3D"
            | "Group"
            | "Mesh"
            | "Points"
            | "Line"
            | "LineSegments"
            | "Sprite"
            | "Scene"
            | "InstancedMesh"
            | "BufferGeometry"
            | "BoxGeometry"
            | "SphereGeometry"
            | "PlaneGeometry"
            | "CylinderGeometry"
            | "TorusGeometry"
            | "CircleGeometry"
            | "RingGeometry"
            | "ConeGeometry"
            | "IcosahedronGeometry"
            | "InstancedBufferGeometry"
            | "Texture"
            | "DataTexture"
            | "Data3DTexture"
            | "DataArrayTexture"
            | "CanvasTexture"
            | "CubeTexture"
            | "DepthTexture"
            | "Material"
            | "MeshBasicMaterial"
            | "MeshStandardMaterial"
            | "MeshPhysicalMaterial"
            | "MeshLambertMaterial"
            | "MeshPhongMaterial"
            | "ShaderMaterial"
            | "RawShaderMaterial"
            | "NodeMaterial"
            | "MeshBasicNodeMaterial"
            | "MeshStandardNodeMaterial"
            | "MeshPhysicalNodeMaterial"
            | "PointsMaterial"
            | "LineBasicMaterial"
            | "SpriteMaterial"
            | "Camera"
            | "PerspectiveCamera"
            | "OrthographicCamera"
            | "WebGLRenderer"
    )
}

pub(crate) fn emit_class_def(cls: &ClassDefIR, ctx: &CodegenCtx) -> String {
    let class_name = type_ident(&cls.name);
    let inner_name = format!("{class_name}Inner");
    let mut out = Vec::new();

    let mut inner_lines = vec![
        "#[derive(Clone)]".to_string(),
        format!("pub(crate) struct {inner_name} {{"),
    ];
    if let Some(parent_name) = &cls.super_class {
        let parent_rust = if ctx.class_names.contains(parent_name)
            || ctx.class_names.contains(&type_ident(parent_name))
        {
            ctx.rust_type_path(parent_name)
        } else {
            type_ir_to_rust(&TypeIR::Named(parent_name.clone()))
        };
        inner_lines.push(format!("    pub(crate) base: {parent_rust},"));
    }
    for f in &cls.fields {
        let fname = if f.rust_name.is_empty() {
            var_ident(&f.name)
        } else {
            sanitize_rust_ident(&f.rust_name)
        };
        inner_lines.push(format!(
            "    pub(crate) {fname}: {},",
            type_ir_to_rust(&f.ty)
        ));
    }
    inner_lines.push("}".to_string());
    out.push(inner_lines.join("\n"));

    out.push(format!(
        "#[derive(Clone)]\npub struct {class_name} {{\n    pub(crate) inner: Arc<std::sync::Mutex<{inner_name}>>,\n}}"
    ));

    let mut impl_lines = vec![format!("impl {class_name} {{")];

    // Constructor `pub fn new(...) -> Self`
    let mut ctor_scope = Scope::new();
    ctor_scope.in_class = Some(cls.name.clone());
    let ctor_params = cls
        .constructor_params
        .iter()
        .map(|p| {
            let rp = var_ident(&p.name);
            let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
            ctor_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rp.clone(),
                    kind: VarKind::Local,
                    ty: Some(ty.clone()),
                    is_fetch_response: false,
                },
            );
            format!("{rp}: {}", type_ir_to_rust(ty))
        })
        .collect::<Vec<_>>()
        .join(", ");

    let mut init_fields = Vec::new();
    if let Some(parent_name) = &cls.super_class {
        let super_args = cls.constructor_body.iter().find_map(|s| {
            if let rusty_ir::StmtIR::Expr(ExprIR::SuperCall(args)) = s {
                Some(args.as_slice())
            } else {
                None
            }
        });
        let base_init = if ctx.class_names.contains(parent_name)
            || ctx.class_names.contains(&type_ident(parent_name))
        {
            let parent_params = ctx
                .class_ctor_params
                .get(parent_name)
                .or_else(|| ctx.class_ctor_params.get(&type_ident(parent_name)))
                .map(Vec::as_slice);
            let args_slice = super_args.unwrap_or(&[]);
            let emitted = emit_args_with_sig(args_slice, parent_params, ctx, &ctor_scope);
            format!("{}::new({emitted})", ctx.rust_type_path(parent_name))
        } else if is_known_runtime_base_class(parent_name) {
            let args_slice = super_args.unwrap_or(&[]);
            emit_new(
                &ExprIR::Ident(parent_name.clone()),
                args_slice,
                ctx,
                &ctor_scope,
            )
        } else {
            "Default::default()".to_string()
        };
        init_fields.push(format!("            base: {base_init},"));
    }

    for f in &cls.fields {
        let fname = if f.rust_name.is_empty() {
            var_ident(&f.name)
        } else {
            sanitize_rust_ident(&f.rust_name)
        };
        let init_code = if let Some(init_expr) = &f.initial {
            let fscope = ctor_scope.with_expected_type(Some(f.ty.clone()));
            emit_expr_owned(init_expr, ctx, &fscope)
        } else {
            let assigned_in_ctor = cls.constructor_body.iter().find_map(|s| {
                if let rusty_ir::StmtIR::Assign {
                    target: ExprIR::Member { object, property },
                    value,
                    ..
                } = s
                    && matches!(object.as_ref(), ExprIR::Ident(id) if id == "this")
                    && property == &f.name
                {
                    Some(value)
                } else {
                    None
                }
            });
            if let Some(val) = assigned_in_ctor {
                let fscope = ctor_scope.with_expected_type(Some(f.ty.clone()));
                emit_expr_owned(val, ctx, &fscope)
            } else {
                "Default::default()".to_string()
            }
        };
        init_fields.push(format!("            {fname}: {init_code},"));
    }

    let ctor_extra_stmts: Vec<_> = cls
        .constructor_body
        .iter()
        .filter(|s| {
            !matches!(s, rusty_ir::StmtIR::Expr(ExprIR::SuperCall(_)))
                && !matches!(
                    s,
                    rusty_ir::StmtIR::Assign {
                        target: ExprIR::Member { object, property },
                        ..
                    } if matches!(object.as_ref(), ExprIR::Ident(id) if id == "this")
                        && cls.fields.iter().any(|f| f.name == *property && f.initial.is_none())
                )
        })
        .cloned()
        .collect();

    impl_lines.push(format!("    pub fn new({ctor_params}) -> Self {{"));
    impl_lines.push(format!(
        "        let this = Self {{\n            inner: Arc::new(std::sync::Mutex::new({inner_name} {{\n{}\n            }})),\n        }};",
        init_fields.join("\n")
    ));
    if !ctor_extra_stmts.is_empty() {
        let mutables = find_reassigned_locals(&ctor_extra_stmts);
        let extra = emit_stmts(&ctor_extra_stmts, ctx, &mut ctor_scope, &mutables, 2);
        impl_lines.push(extra.replace("self.inner", "this.inner"));
    }
    impl_lines.push("        this".to_string());
    impl_lines.push("    }".to_string());

    let mut seen_methods: HashSet<String> = HashSet::new();
    for m in &cls.methods {
        let mname = var_ident(&m.name);
        seen_methods.insert(m.name.clone());
        seen_methods.insert(mname.clone());
        let mut mscope = Scope::new();
        mscope.in_class = Some(cls.name.clone());
        mscope.in_async = m.is_async;
        mscope.return_type = m.return_type.clone();
        let params_str = m
            .params
            .iter()
            .map(|p| {
                let rp = var_ident(&p.name);
                let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
                mscope.insert(
                    p.name.clone(),
                    BindingInfo {
                        rust_name: rp.clone(),
                        kind: VarKind::Local,
                        ty: Some(ty.clone()),
                        is_fetch_response: false,
                    },
                );
                format!("{rp}: {}", type_ir_to_rust(ty))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sig_params = if params_str.is_empty() {
            "&self".to_string()
        } else {
            format!("&self, {params_str}")
        };
        let ret_ty = m
            .return_type
            .as_ref()
            .filter(|t| !matches!(t, TypeIR::Void))
            .map(|t| format!(" -> {}", type_ir_to_rust(t)))
            .unwrap_or_default();
        let async_kw = if m.is_async { "async " } else { "" };
        let mutables = find_reassigned_locals(&m.body);
        let body = emit_stmts(&m.body, ctx, &mut mscope, &mutables, 2);
        impl_lines.push(format!(
            "    pub {async_kw}fn {mname}({sig_params}){ret_ty} {{\n{body}\n    }}"
        ));
    }

    // Forward un-overridden methods from ancestor classes along `super_class` chain.
    if cls.super_class.is_some() {
        let mut visited_classes: HashSet<String> = HashSet::new();
        visited_classes.insert(cls.name.clone());
        visited_classes.insert(type_ident(&cls.name));
        let mut cur_parent = cls.super_class.clone();
        let mut depth = 0usize;
        while let Some(parent_name) = cur_parent {
            if depth >= 16 || !visited_classes.insert(parent_name.clone()) {
                break;
            }
            depth += 1;
            let Some(parent_def) = ctx
                .class_defs
                .get(&parent_name)
                .or_else(|| ctx.class_defs.get(&type_ident(&parent_name)))
            else {
                break;
            };
            for m in &parent_def.methods {
                let mname = var_ident(&m.name);
                if seen_methods.contains(&m.name) || seen_methods.contains(&mname) {
                    continue;
                }
                seen_methods.insert(m.name.clone());
                seen_methods.insert(mname.clone());
                let params_str = m
                    .params
                    .iter()
                    .map(|p| {
                        let rp = var_ident(&p.name);
                        let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
                        format!("{rp}: {}", type_ir_to_rust(ty))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let call_args = m
                    .params
                    .iter()
                    .map(|p| var_ident(&p.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sig_params = if params_str.is_empty() {
                    "&self".to_string()
                } else {
                    format!("&self, {params_str}")
                };
                let ret_ty = m
                    .return_type
                    .as_ref()
                    .filter(|t| !matches!(t, TypeIR::Void))
                    .map(|t| format!(" -> {}", type_ir_to_rust(t)))
                    .unwrap_or_default();
                let async_kw = if m.is_async { "async " } else { "" };
                let await_suffix = if m.is_async { ".await" } else { "" };
                impl_lines.push(format!(
                    "    pub {async_kw}fn {mname}({sig_params}){ret_ty} {{\n        let __base = self.inner.lock().unwrap().base.clone();\n        __base.{mname}({call_args}){await_suffix}\n    }}"
                ));
            }
            cur_parent = parent_def.super_class.clone();
        }
    }

    impl_lines.push("}".to_string());
    out.push(impl_lines.join("\n"));
    out.join("\n\n")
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
        ExprIR::RegExpLit { .. } => Some(TypeIR::Named("JsRegExp".to_string())),
        ExprIR::New { callee, .. } => match callee.as_ref() {
            ExprIR::Ident(name) => match name.as_str() {
                "Set" => Some(TypeIR::Named("JsSet<String>".to_string())),
                "Date" => Some(TypeIR::Named("JsDate".to_string())),
                "RegExp" => Some(TypeIR::Named("JsRegExp".to_string())),
                "Float32Array" | "Float64Array" => Some(TypeIR::Named("Float32Array".to_string())),
                "Uint8Array" => Some(TypeIR::Named("Uint8Array".to_string())),
                "TextDecoder" => Some(TypeIR::Named("TextDecoder".to_string())),
                "TextEncoder" => Some(TypeIR::Named("TextEncoder".to_string())),
                "URLSearchParams" => Some(TypeIR::Named("URLSearchParams".to_string())),
                "URL" => Some(TypeIR::Named("JsUrl".to_string())),
                "Path2D" => Some(TypeIR::Named("Path2D".to_string())),
                "AbortController" => Some(TypeIR::Named("AbortController".to_string())),
                "Worker" => Some(TypeIR::Named("JsWorker".to_string())),
                "Image" | "HTMLImageElement" => Some(TypeIR::Named("HTMLImageElement".to_string())),
                "EventTarget" => Some(TypeIR::Named("JsEventTarget".to_string())),
                other => Some(TypeIR::Named(other.to_string())),
            },
            ExprIR::Member { object, property } => {
                if matches!(object.as_ref(), ExprIR::Ident(n) if n == "THREE") {
                    Some(TypeIR::Named(format!("THREE.{property}")))
                } else if matches!(object.as_ref(), ExprIR::Ident(n) if n == "Intl") {
                    Some(TypeIR::Named(format!("Intl.{property}")))
                } else {
                    Some(TypeIR::Named(property.clone()))
                }
            }
            _ => None,
        },
        ExprIR::Ident(name) => ctx.constants.get(name).and_then(|(_, ty)| ty.clone()),
        _ => None,
    }
}
