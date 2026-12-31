use std::collections::{BTreeMap, HashMap, HashSet};

use rusty_ir::{
    AppIR, ArrowBody, AttrValue, ClassDefIR, ComponentIR, ExprIR, FieldDef, GeometryIR, HelperFnIR,
    HookIR, LocalBindingIR, MaterialIR, OptionalChainOp, ParamIR, RouteNode, SceneNodeIR,
    SpreadItem, StmtIR, TemplatePart, TypeDef, TypeIR, Vec3IR, ViewNodeIR, sanitize_rust_ident,
    to_pascal_case,
};

use crate::emit_expr::{
    BindingInfo, CodegenCtx, ComponentSig, Scope, VarKind, emit_args_with_sig, emit_expr,
    emit_expr_owned, emit_new, emit_stmts, expr_references_this, find_reassigned_locals,
};
use crate::util::{const_fn_name, escape_rust_string, type_ident, var_ident};

/// Which standard traits a generated struct field or type supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TraitSupport {
    pub clone: bool,
    pub debug: bool,
    pub partial_eq: bool,
    pub default: bool,
    pub serialize: bool,
    pub deserialize: bool,
}

impl TraitSupport {
    const ALL: Self = Self {
        clone: true,
        debug: true,
        partial_eq: true,
        default: true,
        serialize: true,
        deserialize: true,
    };
    /// Types that are `Clone` and `Debug` only (classes, non-serializable handles).
    const CLONE_DEBUG: Self = Self {
        clone: true,
        debug: true,
        partial_eq: false,
        default: false,
        serialize: false,
        deserialize: false,
    };
    /// Types that are `Clone`, `Debug`, `Default` only.
    const CLONE_DEBUG_DEFAULT: Self = Self {
        clone: true,
        debug: true,
        partial_eq: false,
        default: true,
        serialize: false,
        deserialize: false,
    };
    /// Types that are `Clone`, `Debug`, `PartialEq`, `Default` (no serde).
    const DATA_NO_SERDE: Self = Self {
        clone: true,
        debug: true,
        partial_eq: true,
        default: true,
        serialize: false,
        deserialize: false,
    };

    fn and(&mut self, other: Self) {
        self.clone &= other.clone;
        self.debug &= other.debug;
        self.partial_eq &= other.partial_eq;
        self.default &= other.default;
        self.serialize &= other.serialize;
        self.deserialize &= other.deserialize;
    }
}

fn field_def_caps(
    ty: &TypeIR,
    optional: bool,
    name: &str,
    ctx: Option<&CodegenCtx>,
    callback_types: &HashSet<String>,
    visiting: &mut Vec<String>,
) -> TraitSupport {
    let mut caps = if name == "children" && is_react_node_type(ty) {
        // Rendered as `Vec<VNode>` by the struct emitters.
        TraitSupport {
            clone: true,
            debug: true,
            partial_eq: false,
            default: true,
            serialize: false,
            deserialize: false,
        }
    } else {
        type_trait_support(ty, ctx, callback_types, visiting)
    };
    if optional || matches!(ty, TypeIR::Option(_)) {
        caps.default = true;
    }
    caps
}

fn is_react_node_type(ty: &TypeIR) -> bool {
    match ty {
        TypeIR::Option(inner) => is_react_node_type(inner),
        TypeIR::Named(n) => matches!(
            n.strip_prefix("React.").unwrap_or(n.as_str()),
            "ReactNode" | "JSX.Element" | "ReactElement"
        ),
        _ => false,
    }
}

fn resolve_type_alias<'a>(ty: &'a TypeIR, ctx: Option<&'a CodegenCtx>) -> &'a TypeIR {
    let Some(c) = ctx else { return ty };
    let mut cur = ty;
    for _ in 0..16 {
        if let TypeIR::Named(name) = cur
            && let Some(target) = c
                .type_aliases
                .get(name)
                .or_else(|| c.type_aliases.get(&type_ident(name)))
        {
            cur = target;
            continue;
        }
        break;
    }
    cur
}

fn map_key_eq_hash(ty: &TypeIR, ctx: Option<&CodegenCtx>) -> bool {
    match resolve_type_alias(ty, ctx) {
        TypeIR::String | TypeIR::Bool | TypeIR::Number | TypeIR::JsonValue | TypeIR::Any => true,
        TypeIR::Named(n) => {
            let stripped = n
                .strip_prefix("React.")
                .or_else(|| n.strip_prefix("THREE."))
                .unwrap_or(n.as_str());
            if let Some(c) = ctx {
                c.enum_names.contains(n.as_str())
                    || c.enum_names.contains(stripped)
                    || c.enum_names.contains(&type_ident(stripped))
            } else {
                false
            }
        }
        _ => false,
    }
}

fn inner_type_ir_from_name(inner: &str) -> TypeIR {
    let t = inner.trim();
    if t.contains('<') || t.contains(',') || t.contains(' ') {
        return TypeIR::JsonValue;
    }
    match t {
        "String" | "string" | "str" => TypeIR::String,
        "f64" | "f32" | "number" | "Number" => TypeIR::Number,
        "bool" | "boolean" => TypeIR::Bool,
        "serde_json::Value" | "Value" | "JsonValue" | "Any" | "any" => TypeIR::JsonValue,
        other => TypeIR::Named(other.to_string()),
    }
}

/// Compute the set of standard traits supported by `ty` when used as a struct field type.
pub(crate) fn type_trait_support(
    ty: &TypeIR,
    ctx: Option<&CodegenCtx>,
    callback_types: &HashSet<String>,
    visiting: &mut Vec<String>,
) -> TraitSupport {
    let resolved = resolve_type_alias(ty, ctx);
    match resolved {
        TypeIR::String
        | TypeIR::Number
        | TypeIR::Bool
        | TypeIR::Void
        | TypeIR::Null
        | TypeIR::JsonValue
        | TypeIR::Any => TraitSupport::ALL,
        TypeIR::Array(inner) => {
            let mut c = type_trait_support(inner, ctx, callback_types, visiting);
            c.default = true;
            c
        }
        TypeIR::Option(inner) => {
            let mut c = type_trait_support(inner, ctx, callback_types, visiting);
            c.default = true;
            c
        }
        TypeIR::Tuple(items) => {
            let mut out = TraitSupport::ALL;
            for item in items {
                let c = type_trait_support(item, ctx, callback_types, visiting);
                out.and(c);
            }
            if items.len() > 12 {
                out.default = false;
            }
            if items.len() > 16 {
                out.serialize = false;
                out.deserialize = false;
            }
            out
        }
        TypeIR::Map(k, v) => {
            let kc = type_trait_support(k, ctx, callback_types, visiting);
            let vc = type_trait_support(v, ctx, callback_types, visiting);
            let mut out = TraitSupport::ALL;
            out.and(kc);
            out.and(vc);
            out.default = true;
            out.partial_eq &= map_key_eq_hash(k, ctx);
            out
        }
        TypeIR::Callback { ret, .. } => {
            let default = match ret.as_ref() {
                TypeIR::Void | TypeIR::Null | TypeIR::Any => true,
                other => type_trait_support(other, ctx, callback_types, visiting).default,
            };
            TraitSupport {
                clone: true,
                debug: true,
                partial_eq: true,
                default,
                serialize: false,
                deserialize: false,
            }
        }
        TypeIR::InlineStruct(fields) => {
            let key = format!("inline:{}", inline_struct_name(fields));
            if visiting.contains(&key) {
                return TraitSupport::ALL;
            }
            visiting.push(key);
            let mut field_caps = Vec::with_capacity(fields.len());
            for f in fields {
                field_caps.push(field_def_caps(
                    &f.ty,
                    f.optional,
                    &f.name,
                    ctx,
                    callback_types,
                    visiting,
                ));
            }
            visiting.pop();
            combine_struct_fields_caps(&field_caps)
        }
        TypeIR::Named(name) => {
            type_trait_support_named(name, ctx, callback_types, visiting)
        }
    }
}

fn type_trait_support_named(
    name: &str,
    ctx: Option<&CodegenCtx>,
    callback_types: &HashSet<String>,
    visiting: &mut Vec<String>,
) -> TraitSupport {
    let is_three = name.starts_with("THREE.");
    let stripped = name
        .strip_prefix("React.")
        .or_else(|| name.strip_prefix("THREE."))
        .unwrap_or(name);

    if !is_three && is_dom_event_type_name(stripped) {
        return match stripped {
            "KeyboardEvent" => TraitSupport::ALL,
            "PointerEvent" | "MouseEvent" | "TouchEvent" | "WheelEvent" | "FocusEvent"
            | "SyntheticEvent" => {
                // DomEvent
                TraitSupport {
                    serialize: false,
                    deserialize: false,
                    ..TraitSupport::DATA_NO_SERDE
                }
            }
            _ => TraitSupport::ALL, // mapped to `()`
        };
    }

    let builtin_rust = type_ir_to_rust_impl(&TypeIR::Named(name.to_string()), ctx);
    if let Some(caps) = builtin_rust_trait_support(&builtin_rust) {
        return caps;
    }
    if let Some(inner) = builtin_rust
        .strip_prefix("JsSet<")
        .and_then(|s| s.strip_suffix('>'))
    {
        let inner_ty = inner_type_ir_from_name(inner);
        let inner_caps = type_trait_support(&inner_ty, ctx, callback_types, visiting);
        return TraitSupport {
            clone: inner_caps.clone,
            debug: inner_caps.debug,
            partial_eq: inner_caps.partial_eq,
            default: true,
            serialize: inner_caps.serialize,
            deserialize: inner_caps.deserialize,
        };
    }
    if let Some(inner) = builtin_rust
        .strip_prefix("RefHandle<")
        .and_then(|s| s.strip_suffix('>'))
    {
        let inner_ty = inner_type_ir_from_name(inner);
        let inner_default = type_trait_support(&inner_ty, ctx, callback_types, visiting).default;
        return TraitSupport {
            clone: true,
            debug: true,
            partial_eq: true,
            default: inner_default,
            serialize: false,
            deserialize: false,
        };
    }
    if stripped == "JsSet" {
        return TraitSupport::ALL; // JsSet<serde_json::Value>
    }

    if let Some(c) = ctx {
        if c.enum_names.contains(name)
            || c.enum_names.contains(stripped)
            || c.enum_names.contains(&type_ident(stripped))
        {
            return TraitSupport::ALL;
        }
        if c.class_names.contains(name)
            || c.class_names.contains(stripped)
            || c.class_names.contains(&type_ident(stripped))
        {
            return TraitSupport {
                clone: true,
                debug: false,
                partial_eq: false,
                default: false,
                serialize: false,
                deserialize: false,
            };
        }

        let lookup_keys = [
            name.to_string(),
            stripped.to_string(),
            type_ident(stripped),
            type_ident(name),
        ];
        for key in lookup_keys {
            if let Some(fields) = c.struct_fields.get(&key) {
                let vkey = format!("struct:{key}");
                if visiting.contains(&vkey) {
                    return TraitSupport::ALL;
                }
                visiting.push(vkey);
                let field_caps: Vec<TraitSupport> = fields
                    .iter()
                    .map(|f| {
                        field_def_caps(
                            &f.ty,
                            f.optional,
                            &f.js_name,
                            Some(c),
                            callback_types,
                            visiting,
                        )
                    })
                    .collect();
                visiting.pop();
                return combine_struct_fields_caps(&field_caps);
            }
        }
    }

    if is_non_serializable_type_name(stripped) {
        return TraitSupport::CLONE_DEBUG;
    }
    if callback_types.contains(name)
        || callback_types.contains(stripped)
        || callback_types.contains(&type_ident(stripped))
    {
        return TraitSupport {
            clone: true,
            debug: true,
            default: false,
            partial_eq: false,
            serialize: false,
            deserialize: false,
        };
    }

    // Unknown named types: most generated structs implement Clone and Debug; stay conservative
    // on Default/PartialEq/serde so we never emit a failing derive on the parent struct.
    TraitSupport {
        clone: true,
        debug: true,
        default: false,
        partial_eq: false,
        serialize: false,
        deserialize: false,
    }
}

/// Exact trait support for built-in runtime Rust type names emitted by `type_ir_to_rust`.
fn builtin_rust_trait_support(rust_ty: &str) -> Option<TraitSupport> {
    let c = match rust_ty {
        "String" | "serde_json::Value" | "()" | "Vec<serde_json::Value>"
        | "HashMap<String, serde_json::Value>" | "IUniform" | "Promise" | "JsPromiseStub"
        | "KeyboardEvent" | "JsError" | "JsDate" | "Float32Array" | "Uint8Array" | "Blob"
        | "File" | "ErrorInfo" | "MediaQueryList" | "URLSearchParams" | "JsUrl" | "AbortSignal"
        | "NativeStyle" | "WebGLBuffer" | "WebGLFramebuffer" | "WebGLProgram" | "WebGLQuery"
        | "WebGLRenderbuffer" | "WebGLSampler" | "WebGLShader" | "WebGLSync" | "WebGLTexture"
        | "WebGLTransformFeedback" | "WebGLUniformLocation" | "WebGLVertexArrayObject"
        | "ZodError" | "TslNode" | "UniformNode" | "TextureNode" | "Texture3DNode"
        | "ShaderNodeObject" => TraitSupport::ALL,

        "DomEvent" | "JsWorker" | "HTMLImageElement" | "JsEventTarget" | "ZodIssueCode" => {
            TraitSupport {
                serialize: false,
                deserialize: false,
                ..TraitSupport::DATA_NO_SERDE
            }
        }

        "ArrayBuffer" | "DataView" | "TextDecoder" | "TextEncoder" | "HTMLCanvasElement"
        | "HTMLElement" | "HTMLAudioElement" | "HTMLInputElement" | "Response" | "Window"
        | "Path2D" | "AbortController" | "WebSocket" | "ResizeObserver" | "CanvasRenderingContext2D"
        | "AudioContext" | "AudioBuffer" | "AnalyserNode" | "GainNode" | "MediaStream"
        | "MediaStreamAudioSourceNode" | "MediaStreamTrack" | "FontFace" | "FontFaceSet"
        | "JsDocument" | "CSSStyleDeclaration" | "ZustandStore" | "Zod" | "ZodCoerce"
        | "JsCss" | "JsWebAssembly" | "ThreeDataUtils" | "ThreeNamespace" | "GPU" => {
            TraitSupport::CLONE_DEBUG_DEFAULT
        }

        "Vector2" | "Vector3" | "Vector4" | "Euler" | "Quaternion" | "Matrix3" | "Matrix4"
        | "Box3" | "Sphere" | "Ray" | "Plane" | "Frustum" | "Raycaster" | "ThreeColor"
        | "Clock" | "BufferGeometry" | "Texture" | "Material" | "Object3D" | "Scene"
        | "WebGLRenderTarget" | "Camera" | "WebGL2RenderingContext" | "DOMRect" => {
            TraitSupport::DATA_NO_SERDE
        }

        "PerspectiveCamera" | "OrthographicCamera" | "BufferAttribute" | "JsRegExp" => {
            TraitSupport {
                default: false,
                ..TraitSupport::DATA_NO_SERDE
            }
        }

        "WebGLRenderer" => TraitSupport {
            partial_eq: false,
            serialize: false,
            deserialize: false,
            ..TraitSupport::DATA_NO_SERDE
        },

        "ZodSchema" => TraitSupport {
            partial_eq: false,
            serialize: true,
            deserialize: true,
            default: true,
            clone: true,
            debug: true,
        },

        "ZodIssue" | "ZodSafeParseResult" => TraitSupport {
            default: false,
            ..TraitSupport::ALL
        },

        "VNode" => TraitSupport {
            clone: true,
            debug: true,
            partial_eq: false,
            default: true,
            serialize: false,
            deserialize: false,
        },

        "IntlDateTimeFormat" | "IntlNumberFormat" | "ZustandSet" | "ZustandGet"
        | "GPUAdapter" | "GPUDevice" | "GPUQueue" | "GPUBuffer" | "GPUTexture"
        | "GPUTextureView" | "GPUSampler" | "GPUShaderModule" | "GPUQuerySet"
        | "GPUBindGroupLayout" | "GPUBindGroup" | "GPUPipelineLayout" | "GPURenderPipeline"
        | "GPUComputePipeline" | "GPURenderBundle" | "GPURenderBundleEncoder"
        | "GPUCommandEncoder" | "GPUCommandBuffer" | "GPURenderPassEncoder"
        | "GPUComputePassEncoder" | "GPUCanvasContext" => TraitSupport::CLONE_DEBUG,

        "GPUBufferUsage" | "GPUTextureUsage" | "GPUShaderStage" | "GPUMapMode"
        | "GPUColorWrite" | "GpuEngine" => TraitSupport {
            clone: false,
            debug: false,
            partial_eq: false,
            default: false,
            serialize: false,
            deserialize: false,
        },

        "HashMap<String, ZodSchema>" => TraitSupport {
            partial_eq: false,
            serialize: false,
            deserialize: false,
            ..TraitSupport::CLONE_DEBUG_DEFAULT
        },

        _ => return None,
    };
    Some(c)
}

/// Combine per-field raw trait support into the capabilities of a generated struct that
/// selectively derives traits and uses `#[serde(skip)]` on non-serde fields that implement `Default`.
pub(crate) fn combine_struct_fields_caps(field_caps: &[TraitSupport]) -> TraitSupport {
    let mut out = TraitSupport::ALL;
    let mut can_serde = true;
    for c in field_caps {
        out.and(*c);
        if !(c.serialize && c.deserialize) && !c.default {
            can_serde = false;
        }
    }
    out.serialize = can_serde;
    out.deserialize = can_serde;
    out
}

/// Return `true` if `ty` can be serialized to JSON (`serde::Serialize`).
pub(crate) fn type_supports_serialize(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    if matches!(resolve_type_alias(ty, Some(ctx)), TypeIR::Void) {
        return false;
    }
    type_trait_support(ty, Some(ctx), &ctx.callback_types, &mut Vec::new()).serialize
}

/// Return `true` if `ty` supports `serde::Deserialize` and `Default` (for `from_value().unwrap_or_default()`).
pub(crate) fn type_supports_deserialize_default(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    if matches!(resolve_type_alias(ty, Some(ctx)), TypeIR::Void) {
        return false;
    }
    let caps = type_trait_support(ty, Some(ctx), &ctx.callback_types, &mut Vec::new());
    caps.deserialize && caps.default
}

/// Return `true` if a struct with these fields derives `Default` (consistent with `emit_struct_def`).
pub(crate) fn struct_fields_support_default(
    fields: &[crate::emit_expr::StructFieldInfo],
    ctx: &CodegenCtx,
) -> bool {
    fields.iter().all(|f| {
        field_def_caps(
            &f.ty,
            f.optional,
            &f.js_name,
            Some(ctx),
            &ctx.callback_types,
            &mut Vec::new(),
        )
        .default
    })
}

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
            | "DragEvent"
            | "WheelEvent"
            | "TouchEvent"
            | "MessageEvent"
            | "ErrorEvent"
            | "CloseEvent"
            | "CustomEvent"
            | "AnimationEvent"
            | "TransitionEvent"
            | "ClipboardEvent"
            | "SubmitEvent"
            | "CompositionEvent"
            | "ProgressEvent"
            | "StorageEvent"
            | "HashChangeEvent"
            | "PopStateEvent"
            | "PromiseRejectionEvent"
            | "MediaQueryListEvent"
            | "BeforeUnloadEvent"
            | "PageTransitionEvent"
    )
}

/// Compute `(struct_name, rust_field_name)` pairs that must be heap-allocated via `Box`
/// to break recursive direct-value struct cycles (E0072).
pub(crate) fn compute_boxed_recursive_fields(
    types: &[TypeDef],
    inlines: &BTreeMap<String, Vec<FieldDef>>,
) -> HashSet<(String, String)> {
    let mut alias_map: HashMap<String, &TypeIR> = HashMap::new();
    for td in types {
        if let TypeDef::Alias { name, target, .. } = td {
            alias_map.insert(name.clone(), target);
            alias_map.insert(type_ident(name), target);
        }
    }

    let mut struct_names: HashSet<String> = HashSet::new();
    for td in types {
        if let TypeDef::Struct { name, .. } = td {
            struct_names.insert(type_ident(name));
        }
    }
    for name in inlines.keys() {
        struct_names.insert(name.clone());
    }

    fn extract_direct_struct_deps(
        ty: &TypeIR,
        alias_map: &HashMap<String, &TypeIR>,
        seen_aliases: &mut HashSet<String>,
        out: &mut Vec<String>,
    ) {
        match ty {
            TypeIR::Option(inner) => {
                extract_direct_struct_deps(inner, alias_map, seen_aliases, out)
            }
            TypeIR::Tuple(elems) => {
                for e in elems {
                    extract_direct_struct_deps(e, alias_map, seen_aliases, out);
                }
            }
            TypeIR::InlineStruct(fields) => {
                out.push(inline_struct_name(fields));
            }
            TypeIR::Named(n) => {
                let tid = type_ident(n);
                if let Some(target) = alias_map.get(n).or_else(|| alias_map.get(&tid)) {
                    if seen_aliases.insert(tid) {
                        extract_direct_struct_deps(target, alias_map, seen_aliases, out);
                    }
                } else {
                    out.push(tid);
                }
            }
            // Heap-allocated containers and non-struct primitives break value-size cycles.
            TypeIR::Array(_)
            | TypeIR::Map(_, _)
            | TypeIR::Callback { .. }
            | TypeIR::String
            | TypeIR::Number
            | TypeIR::Bool
            | TypeIR::Void
            | TypeIR::Null
            | TypeIR::JsonValue
            | TypeIR::Any => {}
        }
    }

    let mut graph: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut add_struct = |struct_name: String, fields: &[FieldDef]| {
        let edges = graph.entry(struct_name).or_default();
        for f in fields {
            let rust_name = if f.rust_name.is_empty() {
                var_ident(&f.name)
            } else {
                sanitize_rust_ident(&f.rust_name)
            };
            let mut deps = Vec::new();
            let mut seen_aliases = HashSet::new();
            extract_direct_struct_deps(&f.ty, &alias_map, &mut seen_aliases, &mut deps);
            for dep in deps {
                if struct_names.contains(&dep) {
                    edges.push((rust_name.clone(), dep));
                }
            }
        }
    };

    for td in types {
        if let TypeDef::Struct { name, fields, .. } = td {
            add_struct(type_ident(name), fields);
        }
    }
    for (name, fields) in inlines {
        add_struct(name.clone(), fields);
    }

    fn dfs(
        node: &str,
        graph: &BTreeMap<String, Vec<(String, String)>>,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
        boxed: &mut HashSet<(String, String)>,
    ) {
        if visited.contains(node) {
            return;
        }
        visiting.insert(node.to_string());
        if let Some(edges) = graph.get(node) {
            for (field_rust_name, target) in edges {
                if visiting.contains(target) {
                    boxed.insert((node.to_string(), field_rust_name.clone()));
                } else if !visited.contains(target) {
                    dfs(target, graph, visiting, visited, boxed);
                }
            }
        }
        visiting.remove(node);
        visited.insert(node.to_string());
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    let mut boxed = HashSet::new();
    for node in graph.keys() {
        if !visited.contains(node) {
            dfs(node, &graph, &mut visiting, &mut visited, &mut boxed);
        }
    }
    boxed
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

/// Collect inline object structs reachable from a single [`TypeIR`].
pub(crate) fn collect_inline_structs_from_type(
    ty: &TypeIR,
    out: &mut BTreeMap<String, Vec<FieldDef>>,
) {
    visit_type_for_inlines(ty, out);
}

fn visit_type_for_inlines(ty: &TypeIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match ty {
        TypeIR::Array(inner) | TypeIR::Option(inner) => visit_type_for_inlines(inner, out),
        TypeIR::Tuple(elems) => {
            for e in elems {
                visit_type_for_inlines(e, out);
            }
        }
        TypeIR::Map(k, v) => {
            visit_type_for_inlines(k, out);
            visit_type_for_inlines(v, out);
        }
        TypeIR::Callback { params, ret } => {
            for p in params {
                visit_type_for_inlines(p, out);
            }
            visit_type_for_inlines(ret, out);
        }
        TypeIR::InlineStruct(fields) => {
            for f in fields {
                visit_type_for_inlines(&f.ty, out);
            }
            let name = inline_struct_name(fields);
            out.entry(name).or_insert_with(|| fields.clone());
        }
        _ => {}
    }
}

fn visit_param_for_inlines(p: &ParamIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    if let Some(t) = &p.ty {
        visit_type_for_inlines(t, out);
    }
    if let Some(d) = &p.default_value {
        visit_expr_for_inlines(d, out);
    }
}

fn visit_stmt_for_inlines(stmt: &StmtIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match stmt {
        StmtIR::Let { ty, init, .. } => {
            if let Some(t) = ty {
                visit_type_for_inlines(t, out);
            }
            visit_expr_for_inlines(init, out);
        }
        StmtIR::Assign { target, value, .. } => {
            visit_expr_for_inlines(target, out);
            visit_expr_for_inlines(value, out);
        }
        StmtIR::Expr(e) | StmtIR::Throw(e) => visit_expr_for_inlines(e, out),
        StmtIR::Return(Some(e)) => visit_expr_for_inlines(e, out),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_for_inlines(test, out);
            for s in consequent {
                visit_stmt_for_inlines(s, out);
            }
            if let Some(alt) = alternate {
                for s in alt {
                    visit_stmt_for_inlines(s, out);
                }
            }
        }
        StmtIR::While { test, body } => {
            visit_expr_for_inlines(test, out);
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
        }
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            if let Some(i) = init {
                visit_stmt_for_inlines(i, out);
            }
            if let Some(t) = test {
                visit_expr_for_inlines(t, out);
            }
            if let Some(u) = update {
                visit_stmt_for_inlines(u, out);
            }
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
        }
        StmtIR::ForOf { iterable, body, .. } => {
            visit_expr_for_inlines(iterable, out);
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
        }
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            visit_expr_for_inlines(discriminant, out);
            for c in cases {
                if let Some(t) = &c.test {
                    visit_expr_for_inlines(t, out);
                }
                for s in &c.body {
                    visit_stmt_for_inlines(s, out);
                }
            }
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            for s in try_body {
                visit_stmt_for_inlines(s, out);
            }
            for s in catch_body {
                visit_stmt_for_inlines(s, out);
            }
            for s in finally_body {
                visit_stmt_for_inlines(s, out);
            }
        }
        StmtIR::Return(None)
        | StmtIR::Break
        | StmtIR::Continue
        | StmtIR::PreventDefault
        | StmtIR::NativeRust(_) => {}
    }
}

fn visit_expr_for_inlines(expr: &ExprIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match expr {
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Spread(object)
        | ExprIR::InstanceOf { expr: object, .. }
        | ExprIR::Await(object)
        | ExprIR::Delete(object)
        | ExprIR::Update { target: object, .. } => visit_expr_for_inlines(object, out),
        ExprIR::Index { object, index } => {
            visit_expr_for_inlines(object, out);
            visit_expr_for_inlines(index, out);
        }
        ExprIR::Binary { left, right, .. } => {
            visit_expr_for_inlines(left, out);
            visit_expr_for_inlines(right, out);
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_for_inlines(test, out);
            visit_expr_for_inlines(consequent, out);
            visit_expr_for_inlines(alternate, out);
        }
        ExprIR::Template(parts) => {
            for p in parts {
                if let TemplatePart::Expr(e) = p {
                    visit_expr_for_inlines(e, out);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => visit_expr_for_inlines(e, out),
                }
            }
        }
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            if let Some(s) = spread {
                visit_expr_for_inlines(s, out);
            }
            for s in extra_spreads {
                visit_expr_for_inlines(s, out);
            }
            for f in fields {
                visit_expr_for_inlines(&f.value, out);
            }
            for (k, v) in computed_fields {
                visit_expr_for_inlines(k, out);
                visit_expr_for_inlines(v, out);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            visit_expr_for_inlines(callee, out);
            for a in args {
                visit_expr_for_inlines(a, out);
            }
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            visit_expr_for_inlines(receiver, out);
            for a in args {
                visit_expr_for_inlines(a, out);
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            for p in params {
                visit_param_for_inlines(p, out);
            }
            match body {
                ArrowBody::Expr(e) => visit_expr_for_inlines(e, out),
                ArrowBody::Block(stmts) => {
                    for s in stmts {
                        visit_stmt_for_inlines(s, out);
                    }
                }
            }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            visit_expr_for_inlines(url, out);
            if let Some(h) = headers {
                visit_expr_for_inlines(h, out);
            }
            if let Some(b) = body {
                visit_expr_for_inlines(b, out);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            visit_expr_for_inlines(object, out);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(idx) => visit_expr_for_inlines(idx, out),
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        visit_expr_for_inlines(a, out);
                    }
                }
            }
        }
        ExprIR::Jsx(view) => visit_view_for_inlines(view, out),
        ExprIR::Assign { target, value, .. } => {
            visit_expr_for_inlines(target, out);
            visit_expr_for_inlines(value, out);
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                visit_expr_for_inlines(a, out);
            }
        }
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::Ident(_)
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => {}
    }
}

fn visit_hook_for_inlines(hook: &HookIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match hook {
        HookIR::UseState {
            value_type,
            initial,
            ..
        }
        | HookIR::UseRef {
            value_type,
            initial,
            ..
        } => {
            visit_type_for_inlines(value_type, out);
            visit_expr_for_inlines(initial, out);
        }
        HookIR::UseEffect { body, deps, .. } | HookIR::UseLayoutEffect { body, deps, .. } => {
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
            if let Some(ds) = deps {
                for d in ds {
                    visit_expr_for_inlines(d, out);
                }
            }
        }
        HookIR::UseMemo {
            value_type,
            body,
            deps,
            ..
        } => {
            visit_type_for_inlines(value_type, out);
            match body {
                ArrowBody::Expr(e) => visit_expr_for_inlines(e, out),
                ArrowBody::Block(stmts) => {
                    for s in stmts {
                        visit_stmt_for_inlines(s, out);
                    }
                }
            }
            for d in deps {
                visit_expr_for_inlines(d, out);
            }
        }
        HookIR::UseCallback {
            params, body, deps, ..
        } => {
            for p in params {
                visit_param_for_inlines(p, out);
            }
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
            for d in deps {
                visit_expr_for_inlines(d, out);
            }
        }
        HookIR::UseFrame { body, .. } => {
            for s in body {
                visit_stmt_for_inlines(s, out);
            }
        }
        HookIR::UseReducer {
            reducer,
            initial,
            state_type,
            action_type,
            ..
        } => {
            visit_expr_for_inlines(reducer, out);
            visit_expr_for_inlines(initial, out);
            visit_type_for_inlines(state_type, out);
            visit_type_for_inlines(action_type, out);
        }
        HookIR::UseContext { value_type, .. } => visit_type_for_inlines(value_type, out),
        HookIR::UseDeferredValue {
            value, value_type, ..
        } => {
            visit_expr_for_inlines(value, out);
            visit_type_for_inlines(value_type, out);
        }
        HookIR::UseNavigate { .. }
        | HookIR::UseParams { .. }
        | HookIR::UseLocation { .. }
        | HookIR::UseId { .. }
        | HookIR::UseSearchParams { .. }
        | HookIR::UseTransition { .. } => {}
    }
}

fn visit_vec3_for_inlines(v: &Vec3IR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    visit_expr_for_inlines(&v.x, out);
    visit_expr_for_inlines(&v.y, out);
    visit_expr_for_inlines(&v.z, out);
}

fn visit_scene_node_for_inlines(node: &SceneNodeIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match node {
        SceneNodeIR::AmbientLight { color, intensity } => {
            if let Some(c) = color {
                visit_expr_for_inlines(c, out);
            }
            if let Some(i) = intensity {
                visit_expr_for_inlines(i, out);
            }
        }
        SceneNodeIR::DirectionalLight {
            color,
            intensity,
            position,
        }
        | SceneNodeIR::PointLight {
            color,
            intensity,
            position,
        } => {
            if let Some(c) = color {
                visit_expr_for_inlines(c, out);
            }
            if let Some(i) = intensity {
                visit_expr_for_inlines(i, out);
            }
            if let Some(p) = position {
                visit_vec3_for_inlines(p, out);
            }
        }
        SceneNodeIR::Mesh {
            geometry,
            material,
            position,
            rotation,
            scale,
            spin,
        } => {
            match geometry {
                GeometryIR::Box { args }
                | GeometryIR::Sphere { args }
                | GeometryIR::Plane { args }
                | GeometryIR::Torus { args }
                | GeometryIR::Cylinder { args } => {
                    for a in args {
                        visit_expr_for_inlines(a, out);
                    }
                }
            }
            match material {
                MaterialIR::Standard {
                    color,
                    roughness,
                    metalness,
                    wireframe,
                } => {
                    for e in [color, roughness, metalness, wireframe]
                        .into_iter()
                        .flatten()
                    {
                        visit_expr_for_inlines(e, out);
                    }
                }
                MaterialIR::Basic { color, wireframe } => {
                    for e in [color, wireframe].into_iter().flatten() {
                        visit_expr_for_inlines(e, out);
                    }
                }
                MaterialIR::Shader { wgsl, uniforms } => {
                    visit_expr_for_inlines(wgsl, out);
                    for (_, u) in uniforms {
                        visit_expr_for_inlines(u, out);
                    }
                }
            }
            for v in [position, rotation, scale, spin].into_iter().flatten() {
                visit_vec3_for_inlines(v, out);
            }
        }
        SceneNodeIR::Group {
            position,
            rotation,
            scale,
            children,
        } => {
            for v in [position, rotation, scale].into_iter().flatten() {
                visit_vec3_for_inlines(v, out);
            }
            for c in children {
                visit_scene_node_for_inlines(c, out);
            }
        }
    }
}

fn visit_route_for_inlines(route: &RouteNode, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    visit_view_for_inlines(&route.element, out);
    for child in &route.children {
        visit_route_for_inlines(child, out);
    }
}

fn visit_view_for_inlines(view: &ViewNodeIR, out: &mut BTreeMap<String, Vec<FieldDef>>) {
    match view {
        ViewNodeIR::Element(el) => {
            if let Some(dc) = &el.dynamic_class {
                visit_expr_for_inlines(dc, out);
            }
            for (_, v) in &el.dynamic_style {
                visit_expr_for_inlines(v, out);
            }
            if let Some(k) = &el.key {
                visit_expr_for_inlines(k, out);
            }
            for (_, attr) in &el.attrs {
                if let AttrValue::Dynamic(e) = attr {
                    visit_expr_for_inlines(e, out);
                }
            }
            for ev in &el.events {
                visit_expr_for_inlines(&ev.handler, out);
            }
            for child in &el.children {
                visit_view_for_inlines(child, out);
            }
        }
        ViewNodeIR::ExprText(e) => visit_expr_for_inlines(e, out),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            for (_, e) in props {
                visit_expr_for_inlines(e, out);
            }
            if let Some(k) = key {
                visit_expr_for_inlines(k, out);
            }
            for child in children {
                visit_view_for_inlines(child, out);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_for_inlines(test, out);
            visit_view_for_inlines(consequent, out);
            if let Some(alt) = alternate {
                visit_view_for_inlines(alt, out);
            }
        }
        ViewNodeIR::List {
            iterable,
            key_expr,
            item_stmts,
            item_view,
            ..
        } => {
            visit_expr_for_inlines(iterable, out);
            if let Some(k) = key_expr {
                visit_expr_for_inlines(k, out);
            }
            for s in item_stmts {
                visit_stmt_for_inlines(s, out);
            }
            visit_view_for_inlines(item_view, out);
        }
        ViewNodeIR::Block { stmts, view } => {
            for s in stmts {
                visit_stmt_for_inlines(s, out);
            }
            visit_view_for_inlines(view, out);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for child in children {
                visit_view_for_inlines(child, out);
            }
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                visit_route_for_inlines(r, out);
            }
        }
        ViewNodeIR::Link {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        }
        | ViewNodeIR::NavLink {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        } => {
            visit_expr_for_inlines(to, out);
            if let Some(dc) = dynamic_class {
                visit_expr_for_inlines(dc, out);
            }
            for (_, v) in dynamic_style {
                visit_expr_for_inlines(v, out);
            }
            for child in children {
                visit_view_for_inlines(child, out);
            }
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            visit_expr_for_inlines(value, out);
            for child in children {
                visit_view_for_inlines(child, out);
            }
        }
        ViewNodeIR::Navigate { to, .. } => visit_expr_for_inlines(to, out),
        ViewNodeIR::Canvas3D(c) => {
            if let Some(dc) = &c.dynamic_class {
                visit_expr_for_inlines(dc, out);
            }
            for (_, v) in &c.dynamic_style {
                visit_expr_for_inlines(v, out);
            }
            if let Some(fov) = &c.camera.fov {
                visit_expr_for_inlines(fov, out);
            }
            if let Some(p) = &c.camera.position {
                visit_vec3_for_inlines(p, out);
            }
            if let Some(t) = &c.camera.target {
                visit_vec3_for_inlines(t, out);
            }
            for child in &c.children {
                visit_scene_node_for_inlines(child, out);
            }
        }
        ViewNodeIR::WgslCanvas(w) => {
            if let Some(dc) = &w.dynamic_class {
                visit_expr_for_inlines(dc, out);
            }
            for (_, v) in &w.dynamic_style {
                visit_expr_for_inlines(v, out);
            }
            visit_expr_for_inlines(&w.wgsl, out);
            for (_, u) in &w.uniforms {
                visit_expr_for_inlines(u, out);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Empty => {}
    }
}

/// Collect all inline object structs occurring anywhere in `app` (deduplicated by canonical name).
pub fn collect_inline_structs(app: &AppIR) -> BTreeMap<String, Vec<FieldDef>> {
    let mut out = BTreeMap::new();
    for td in &app.types {
        match td {
            TypeDef::Struct { fields, .. } => {
                for f in fields {
                    visit_type_for_inlines(&f.ty, &mut out);
                }
            }
            TypeDef::Alias { target, .. } => visit_type_for_inlines(target, &mut out),
            TypeDef::Enum { .. } => {}
        }
    }
    for c in &app.constants {
        if let Some(t) = &c.ty {
            visit_type_for_inlines(t, &mut out);
        }
        visit_expr_for_inlines(&c.init, &mut out);
    }
    for ctx_def in &app.contexts {
        visit_type_for_inlines(&ctx_def.value_type, &mut out);
        visit_expr_for_inlines(&ctx_def.default_value, &mut out);
    }
    for h in &app.helpers {
        for p in &h.params {
            visit_param_for_inlines(p, &mut out);
        }
        if let Some(rt) = &h.return_type {
            visit_type_for_inlines(rt, &mut out);
        }
        for s in &h.body {
            visit_stmt_for_inlines(s, &mut out);
        }
    }
    for cls in &app.classes {
        for f in &cls.fields {
            visit_type_for_inlines(&f.ty, &mut out);
            if let Some(init) = &f.initial {
                visit_expr_for_inlines(init, &mut out);
            }
        }
        for p in &cls.constructor_params {
            visit_param_for_inlines(p, &mut out);
        }
        for s in &cls.constructor_body {
            visit_stmt_for_inlines(s, &mut out);
        }
        for m in &cls.methods {
            for p in &m.params {
                visit_param_for_inlines(p, &mut out);
            }
            if let Some(rt) = &m.return_type {
                visit_type_for_inlines(rt, &mut out);
            }
            for s in &m.body {
                visit_stmt_for_inlines(s, &mut out);
            }
        }
    }
    for comp in &app.components {
        for p in &comp.props {
            visit_type_for_inlines(&p.ty, &mut out);
            if let Some(d) = &p.default_value {
                visit_expr_for_inlines(d, &mut out);
            }
        }
        for hook in &comp.hooks {
            visit_hook_for_inlines(hook, &mut out);
        }
        for l in &comp.locals {
            if let Some(t) = &l.ty {
                visit_type_for_inlines(t, &mut out);
            }
            visit_expr_for_inlines(&l.init, &mut out);
        }
        for h in &comp.handlers {
            for p in &h.params {
                visit_param_for_inlines(p, &mut out);
            }
            if let Some(rt) = &h.return_type {
                visit_type_for_inlines(rt, &mut out);
            }
            for s in &h.body {
                visit_stmt_for_inlines(s, &mut out);
            }
        }
        visit_view_for_inlines(&comp.body, &mut out);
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
    for td in &module.types {
        match td {
            TypeDef::Struct { fields, .. } => {
                for f in fields {
                    visit_type_for_inlines(&f.ty, out);
                }
            }
            TypeDef::Alias { target, .. } => visit_type_for_inlines(target, out),
            TypeDef::Enum { .. } => {}
        }
    }
    for c in &module.constants {
        if let Some(t) = &c.ty {
            visit_type_for_inlines(t, out);
        }
        visit_expr_for_inlines(&c.init, out);
    }
    for ctx_def in &module.contexts {
        visit_type_for_inlines(&ctx_def.value_type, out);
        visit_expr_for_inlines(&ctx_def.default_value, out);
    }
    for h in &module.helpers {
        for p in &h.params {
            visit_param_for_inlines(p, out);
        }
        if let Some(rt) = &h.return_type {
            visit_type_for_inlines(rt, out);
        }
        for s in &h.body {
            visit_stmt_for_inlines(s, out);
        }
    }
    for cls in &module.classes {
        for f in &cls.fields {
            visit_type_for_inlines(&f.ty, out);
            if let Some(init) = &f.initial {
                visit_expr_for_inlines(init, out);
            }
        }
        for p in &cls.constructor_params {
            visit_param_for_inlines(p, out);
        }
        for s in &cls.constructor_body {
            visit_stmt_for_inlines(s, out);
        }
        for m in &cls.methods {
            for p in &m.params {
                visit_param_for_inlines(p, out);
            }
            if let Some(rt) = &m.return_type {
                visit_type_for_inlines(rt, out);
            }
            for s in &m.body {
                visit_stmt_for_inlines(s, out);
            }
        }
    }
    for comp in &module.components {
        for p in &comp.props {
            visit_type_for_inlines(&p.ty, out);
            if let Some(d) = &p.default_value {
                visit_expr_for_inlines(d, out);
            }
        }
        for hook in &comp.hooks {
            visit_hook_for_inlines(hook, out);
        }
        for l in &comp.locals {
            if let Some(t) = &l.ty {
                visit_type_for_inlines(t, out);
            }
            visit_expr_for_inlines(&l.init, out);
        }
        for h in &comp.handlers {
            for p in &h.params {
                visit_param_for_inlines(p, out);
            }
            if let Some(rt) = &h.return_type {
                visit_type_for_inlines(rt, out);
            }
            for s in &h.body {
                visit_stmt_for_inlines(s, out);
            }
        }
        visit_view_for_inlines(&comp.body, out);
    }
}

/// Resolve a user-declared type that shares its name with a builtin (e.g. `Group`, `Line`, `Clock`,
/// `Scene`, `Camera`, `Ray`) so user types take precedence over Three.js/DOM builtin type mappings.
fn user_named_type_override(
    stripped: &str,
    name: &str,
    ctx: Option<&CodegenCtx>,
) -> Option<String> {
    let c = ctx?;
    if c.module_mode {
        let path = c
            .type_paths
            .get(stripped)
            .or_else(|| c.type_paths.get(name))
            .or_else(|| c.type_paths.get(&type_ident(stripped)))?;
        Some(path.clone())
    } else if c.type_aliases.contains_key(stripped)
        || c.type_aliases.contains_key(name)
        || c.enum_names.contains(stripped)
        || c.enum_names.contains(name)
        || c.class_names.contains(stripped)
        || c.class_names.contains(&type_ident(stripped))
        || (c.struct_fields.contains_key(&type_ident(stripped))
            && !is_builtin_runtime_type_name(stripped))
    {
        Some(type_ident(stripped))
    } else {
        None
    }
}

/// Convert a [`TypeIR`] into its Rust type syntax without module-level path qualification.
pub fn type_ir_to_rust(ty: &TypeIR) -> String {
    type_ir_to_rust_impl(ty, None)
}

/// Convert a [`TypeIR`] into its Rust type syntax, qualifying types via `ctx.type_paths` in module mode.
pub fn type_ir_to_rust_in_ctx(ty: &TypeIR, ctx: &CodegenCtx) -> String {
    type_ir_to_rust_impl(ty, Some(ctx))
}

fn type_ir_to_rust_impl(ty: &TypeIR, ctx: Option<&CodegenCtx>) -> String {
    match ty {
        TypeIR::String => "String".to_string(),
        TypeIR::Number => "f64".to_string(),
        TypeIR::Bool => "bool".to_string(),
        TypeIR::Void | TypeIR::Null => "()".to_string(),
        TypeIR::Array(inner) => format!("Vec<{}>", type_ir_to_rust_impl(inner, ctx)),
        TypeIR::Tuple(items) => {
            if items.is_empty() {
                "()".to_string()
            } else if items.len() == 1 {
                format!("({},)", type_ir_to_rust_impl(&items[0], ctx))
            } else {
                format!(
                    "({})",
                    items
                        .iter()
                        .map(|t| type_ir_to_rust_impl(t, ctx))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeIR::Option(inner) => format!("Option<{}>", type_ir_to_rust_impl(inner, ctx)),
        TypeIR::Map(k, v) => {
            let k_r = ctx
                .map(|c| c.resolve_alias(k))
                .unwrap_or_else(|| k.as_ref());
            let k_rust = match k_r {
                TypeIR::Number => "i64".to_string(),
                TypeIR::Any | TypeIR::JsonValue => "String".to_string(),
                _ => type_ir_to_rust_impl(k, ctx),
            };
            format!("HashMap<{k_rust}, {}>", type_ir_to_rust_impl(v, ctx))
        }
        TypeIR::InlineStruct(fields) => inline_struct_name(fields),
        TypeIR::Named(name) => {
            let is_three = name.starts_with("THREE.");
            let stripped = name
                .strip_prefix("React.")
                .or_else(|| name.strip_prefix("THREE."))
                .unwrap_or(name.as_str());
            if !is_three && is_dom_event_type_name(stripped) {
                match stripped {
                    "KeyboardEvent" => "KeyboardEvent".to_string(),
                    "PointerEvent" | "MouseEvent" | "TouchEvent" | "WheelEvent" | "FocusEvent"
                    | "SyntheticEvent" => "DomEvent".to_string(),
                    _ => "()".to_string(),
                }
            } else if !is_three
                && let Some(user_ty) = user_named_type_override(stripped, name, ctx)
            {
                user_ty
            } else {
                match stripped {
                    "ReactPointerEvent" => "DomEvent".to_string(),
                    "Promise" => "Promise".to_string(),
                    "WebSocket" => "WebSocket".to_string(),
                    "IUniform" => "IUniform".to_string(),
                    "Window" => "Window".to_string(),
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
                    "Response" => "Response".to_string(),
                    "ErrorInfo" => "ErrorInfo".to_string(),
                    "DomEvent" => "DomEvent".to_string(),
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
                    // Zod runtime types
                    "z.infer" | "z_infer" | "z.input" | "z_input" | "z.output" | "z_output"
                    | "zod.infer" | "zod_infer" | "zod.input" | "zod.output" => {
                        "serde_json::Value".to_string()
                    }
                    "Zod" => "Zod".to_string(),
                    "ZodCoerce" => "ZodCoerce".to_string(),
                    "ZodIssueCode" | "z.ZodIssueCode" | "z_ZodIssueCode" => {
                        "ZodIssueCode".to_string()
                    }
                    "ZodSafeParseResult" => "ZodSafeParseResult".to_string(),
                    "ZodError" | "z.ZodError" | "z_ZodError" => "ZodError".to_string(),
                    "ZodIssue" | "z.ZodIssue" | "z_ZodIssue" => "ZodIssue".to_string(),
                    "ZodRawShape" | "z.ZodRawShape" | "z_ZodRawShape" => {
                        "HashMap<String, ZodSchema>".to_string()
                    }
                    "ZodSchema"
                    | "z.ZodSchema"
                    | "z_ZodSchema"
                    | "ZodType"
                    | "z.ZodType"
                    | "z_ZodType"
                    | "ZodTypeAny"
                    | "z.ZodTypeAny"
                    | "z_ZodTypeAny"
                    | "ZodObject"
                    | "z.ZodObject"
                    | "z_ZodObject"
                    | "ZodString"
                    | "z.ZodString"
                    | "z_ZodString"
                    | "ZodNumber"
                    | "z.ZodNumber"
                    | "z_ZodNumber"
                    | "ZodBoolean"
                    | "z.ZodBoolean"
                    | "z_ZodBoolean"
                    | "ZodArray"
                    | "z.ZodArray"
                    | "z_ZodArray"
                    | "ZodEnum"
                    | "z.ZodEnum"
                    | "z_ZodEnum"
                    | "ZodEffects"
                    | "z.ZodEffects"
                    | "z_ZodEffects"
                    | "ZodOptional"
                    | "z.ZodOptional"
                    | "z_ZodOptional"
                    | "ZodNullable"
                    | "z.ZodNullable"
                    | "z_ZodNullable"
                    | "ZodUnion"
                    | "z.ZodUnion"
                    | "z_ZodUnion"
                    | "ZodDiscriminatedUnion"
                    | "z.ZodDiscriminatedUnion"
                    | "z_ZodDiscriminatedUnion"
                    | "ZodRecord"
                    | "z.ZodRecord"
                    | "z_ZodRecord"
                    | "ZodTuple"
                    | "z.ZodTuple"
                    | "z_ZodTuple"
                    | "ZodLiteral"
                    | "z.ZodLiteral"
                    | "z_ZodLiteral"
                    | "ZodDefault"
                    | "z.ZodDefault"
                    | "z_ZodDefault"
                    | "ZodCatch"
                    | "z.ZodCatch"
                    | "z_ZodCatch" => "ZodSchema".to_string(),
                    // Bare TS collection types (when written without type arguments)
                    "Map" | "ReadonlyMap" | "WeakMap" => {
                        "HashMap<String, serde_json::Value>".to_string()
                    }
                    "Set" | "ReadonlySet" | "Iterable" | "IterableIterator" => {
                        "Vec<serde_json::Value>".to_string()
                    }
                    "String" => "String".to_string(),
                    "RefObject" | "MutableRefObject" | "ForwardedRef" | "LegacyRef" | "Ref" => {
                        "RefHandle<serde_json::Value>".to_string()
                    }
                    "ComponentType"
                    | "FC"
                    | "FunctionComponent"
                    | "Component"
                    | "ReactPortal"
                    | "PropsWithChildren"
                    | "Dispatch"
                    | "SetStateAction"
                    | "ReactEventHandler"
                    | "ChangeEventHandler"
                    | "MouseEventHandler"
                    | "KeyboardEventHandler"
                    | "FocusEventHandler"
                    | "FormEventHandler"
                    | "PointerEventHandler"
                    | "DragEventHandler"
                    | "HTMLAttributes"
                    | "ButtonHTMLAttributes"
                    | "InputHTMLAttributes"
                    | "SVGProps"
                    | "SVGAttributes"
                    | "ComponentProps"
                    | "ComponentPropsWithoutRef"
                    | "ComponentPropsWithRef" => "serde_json::Value".to_string(),
                    "ArrayLike" | "ReadonlyArray" | "WeakSet" => {
                        "Vec<serde_json::Value>".to_string()
                    }
                    "ArrayBufferView"
                    | "ArrayBufferLike"
                    | "Transferable"
                    | "RequestInit"
                    | "ResponseInit"
                    | "HeadersInit"
                    | "BodyInit"
                    | "AddEventListenerOptions"
                    | "EventListenerOptions"
                    | "EventListener"
                    | "ScrollBehavior"
                    | "ScrollIntoViewOptions"
                    | "CanvasImageSource"
                    | "CanvasTextAlign"
                    | "CanvasTextBaseline"
                    | "CanvasLineCap"
                    | "CanvasLineJoin"
                    | "GlobalCompositeOperation"
                    | "ImageBitmap"
                    | "OffscreenCanvas"
                    | "DOMMatrix"
                    | "DOMPoint"
                    | "DataTransfer"
                    | "FileList"
                    | "PromiseLike"
                    | "IArguments"
                    | "PropertyKey"
                    | "WebAssembly.Module"
                    | "WebAssembly_Module"
                    | "WebAssembly.Instance"
                    | "WebAssembly_Instance"
                    | "WebAssembly.Memory"
                    | "WebAssembly_Memory"
                    | "EncodedVideoChunk"
                    | "EncodedVideoChunkMetadata"
                    | "VideoEncoder"
                    | "VideoDecoder"
                    | "VideoFrame"
                    | "AudioData"
                    | "IntersectionObserver"
                    | "MutationObserver"
                    | "PerformanceObserver"
                    | "ResizeObserverEntry"
                    | "LucideIcon"
                    | "LucideProps"
                    | "OrbitControls"
                    | "MapLibre_Map"
                    | "MapLibre.Map"
                    | "MapboxGeoJSONFeature" => "serde_json::Value".to_string(),
                    "MediaQueryList" => "MediaQueryList".to_string(),
                    "ImageData" => "ImageData".to_string(),
                    "UseBoundStore" | "StoreApi" | "StateCreator" => "ZustandStore".to_string(),
                    "WebGPURenderer" => "WebGLRenderer".to_string(),
                    "QuadMesh" => "Object3D".to_string(),
                    "UniformNode" => "UniformNode".to_string(),
                    "TextureNode" => "TextureNode".to_string(),
                    "Texture3DNode" => "Texture3DNode".to_string(),
                    "ShaderNodeObject" => "ShaderNodeObject".to_string(),
                    s if (s.starts_with("HTML") || s.starts_with("SVG"))
                        && s.ends_with("Element") =>
                    {
                        "HTMLElement".to_string()
                    }
                    "JsSet" => "JsSet<serde_json::Value>".to_string(),
                    other if other.starts_with("JsSet<") => other.to_string(),
                    _ => {
                        if let Some(ctx) = ctx
                            && ctx.module_mode
                            && let Some(path) = ctx
                                .type_paths
                                .get(stripped)
                                .or_else(|| ctx.type_paths.get(name))
                                .or_else(|| ctx.type_paths.get(&type_ident(stripped)))
                        {
                            path.clone()
                        } else {
                            type_ident(stripped)
                        }
                    }
                }
            }
        }
        TypeIR::Callback { params, ret } => {
            let arg_ty = if params.is_empty() {
                "()".to_string()
            } else if params.len() == 1 {
                type_ir_to_rust_impl(&params[0], ctx)
            } else {
                let tuple = params
                    .iter()
                    .map(|p| type_ir_to_rust_impl(p, ctx))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({tuple})")
            };
            if !matches!(ret.as_ref(), TypeIR::Void | TypeIR::Null | TypeIR::Any) {
                format!("Callback<{arg_ty}, {}>", type_ir_to_rust_impl(ret, ctx))
            } else {
                format!("Callback<{arg_ty}>")
            }
        }
        TypeIR::JsonValue | TypeIR::Any => "serde_json::Value".to_string(),
    }
}

/// Convert a struct field or prop type to Rust, qualifying user types via `ctx.type_paths`.
pub fn field_type_to_rust_in_ctx(ty: &TypeIR, optional: bool, ctx: &CodegenCtx) -> String {
    field_type_to_rust_opt(ty, optional, Some(ctx))
}

fn field_type_to_rust_opt(ty: &TypeIR, optional: bool, ctx: Option<&CodegenCtx>) -> String {
    if optional {
        match ty {
            TypeIR::Option(_) => type_ir_to_rust_impl(ty, ctx),
            _ => format!("Option<{}>", type_ir_to_rust_impl(ty, ctx)),
        }
    } else {
        type_ir_to_rust_impl(ty, ctx)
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
            let stripped = name
                .strip_prefix("React.")
                .or_else(|| name.strip_prefix("THREE."))
                .unwrap_or(name.as_str());
            callback_types.contains(name) || is_non_serializable_type_name(stripped)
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

pub(crate) fn is_non_serializable_type_name(stripped: &str) -> bool {
    if (stripped.starts_with("HTML") || stripped.starts_with("SVG"))
        && stripped.ends_with("Element")
    {
        return true;
    }
    matches!(
        stripped,
        "ReactNode"
            | "JSX.Element"
            | "ReactElement"
            | "WebGL2RenderingContext"
            | "WebGLRenderingContext"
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
            | "Camera"
            | "PerspectiveCamera"
            | "OrthographicCamera"
            | "Scene"
            | "WebGLRenderer"
            | "WebGPURenderer"
            | "WebGLRenderTarget"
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
            | "BufferAttribute"
            | "Float32BufferAttribute"
            | "Uint16BufferAttribute"
            | "Uint32BufferAttribute"
            | "InstancedBufferAttribute"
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
            | "InstancedMesh"
            | "QuadMesh"
            | "Element"
            | "Node"
            | "Image"
            | "CanvasRenderingContext2D"
            | "Path2D"
            | "AbortController"
            | "ResizeObserver"
            | "AudioContext"
            | "AudioBuffer"
            | "MediaStream"
            | "MediaStreamAudioSourceNode"
            | "AnalyserNode"
            | "ScriptProcessorNode"
            | "GainNode"
            | "JsWorker"
            | "Worker"
            | "JsDocument"
            | "Document"
            | "JsEventTarget"
            | "EventTarget"
            | "FontFace"
            | "FontFaceSet"
            | "ArrayBuffer"
            | "DataView"
            | "TextDecoder"
            | "TextEncoder"
            | "ZodSchema"
            | "z.ZodSchema"
            | "z_ZodSchema"
            | "ZodType"
            | "z.ZodType"
            | "z_ZodType"
            | "ZodTypeAny"
            | "z.ZodTypeAny"
            | "z_ZodTypeAny"
            | "ZodObject"
            | "z.ZodObject"
            | "z_ZodObject"
            | "ZodString"
            | "z.ZodString"
            | "z_ZodString"
            | "ZodNumber"
            | "z.ZodNumber"
            | "z_ZodNumber"
            | "ZodBoolean"
            | "z.ZodBoolean"
            | "z_ZodBoolean"
            | "ZodArray"
            | "z.ZodArray"
            | "z_ZodArray"
            | "ZodEnum"
            | "z.ZodEnum"
            | "z_ZodEnum"
            | "ZodEffects"
            | "z.ZodEffects"
            | "z_ZodEffects"
            | "ZodOptional"
            | "z.ZodOptional"
            | "z_ZodOptional"
            | "ZodNullable"
            | "z.ZodNullable"
            | "z_ZodNullable"
            | "ZodUnion"
            | "z.ZodUnion"
            | "z_ZodUnion"
            | "ZodDiscriminatedUnion"
            | "z.ZodDiscriminatedUnion"
            | "z_ZodDiscriminatedUnion"
            | "ZodRecord"
            | "z.ZodRecord"
            | "z_ZodRecord"
            | "ZodTuple"
            | "z.ZodTuple"
            | "z_ZodTuple"
            | "ZodLiteral"
            | "z.ZodLiteral"
            | "z_ZodLiteral"
            | "ZodDefault"
            | "z.ZodDefault"
            | "z_ZodDefault"
            | "ZodCatch"
            | "z.ZodCatch"
            | "z_ZodCatch"
            | "ZodRawShape"
            | "z.ZodRawShape"
            | "z_ZodRawShape"
            | "RefObject"
            | "MutableRefObject"
            | "ForwardedRef"
            | "LegacyRef"
            | "Ref"
            | "Response"
            | "FetchResponse"
            | "DomEvent"
            | "ReactPointerEvent"
            | "PointerEvent"
            | "MouseEvent"
            | "TouchEvent"
            | "WheelEvent"
            | "FocusEvent"
            | "SyntheticEvent"
            | "WebSocket"
            | "Window"
            | "JsCss"
            | "JsWebAssembly"
            | "ThreeDataUtils"
            | "ThreeNamespace"
            | "ZustandStore"
            | "ZustandSet"
            | "ZustandGet"
    )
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
            let code = emit_struct_def(
                &rust_type_name,
                fields,
                &ctx.callback_types,
                has_children,
                &ctx.boxed_fields,
                Some(ctx),
            );
            (rust_type_name, code)
        }
        TypeDef::Enum { name, variants, .. } => {
            let rust_type_name = type_ident(name);
            let code = emit_enum_def(&rust_type_name, variants);
            (rust_type_name, code)
        }
        TypeDef::Alias { name, target, .. } => {
            let rust_type_name = type_ident(name);
            let code = format!(
                "pub type {rust_type_name} = {};",
                type_ir_to_rust_in_ctx(target, ctx)
            );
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
    Some((
        props_name.clone(),
        emit_props_struct_def(&props_name, &fields, comp.has_children, ctx),
    ))
}

/// Emit a module-level constant as a helper function (`pub fn const_<name>() -> T`),
/// or as a `thread_local!` `RefCell` + getter + setter when mutated anywhere in the module.
pub(crate) fn emit_const_fn(binding: &LocalBindingIR, ctx: &CodegenCtx) -> String {
    let fn_name = const_fn_name(&binding.name);
    let inferred_ty = binding
        .ty
        .clone()
        .or_else(|| infer_const_type(&binding.init, ctx))
        .or_else(|| crate::emit_expr::infer_expr_type(&binding.init, ctx, &Scope::new()))
        .unwrap_or(TypeIR::JsonValue);
    let ret_ty = type_ir_to_rust_in_ctx(&inferred_ty, ctx);
    let mut scope = Scope::new();
    scope.expected_type = Some(inferred_ty);
    let body = emit_expr(&binding.init, ctx, &scope);
    if let Some(cell_name) = ctx.mutable_consts.get(&binding.name) {
        format!(
            "thread_local! {{\n    static {cell_name}: std::cell::RefCell<{ret_ty}> = std::cell::RefCell::new({body});\n}}\n\npub fn {fn_name}() -> {ret_ty} {{\n    {cell_name}.with(|__c| __c.borrow().clone())\n}}\n\npub fn set_{fn_name}(__val: {ret_ty}) {{\n    {cell_name}.with(|__c| *__c.borrow_mut() = __val);\n}}"
        )
    } else {
        format!("pub fn {fn_name}() -> {ret_ty} {{\n    {body}\n}}")
    }
}

/// Emit a minimal `src/types.rs` for module mode containing only shared content-hashed `Inline*` structs.
pub(crate) fn emit_inline_structs_only(
    inline_structs: &BTreeMap<String, Vec<FieldDef>>,
    callback_types: &HashSet<String>,
    boxed_fields: &HashSet<(String, String)>,
) -> String {
    if inline_structs.is_empty() {
        return "// Shared inline structs (none required for this project).\n".to_string();
    }
    let mut sections = Vec::new();
    let imports = [
        "use rusty_runtime::prelude::*;".to_string(),
        "#[allow(unused_imports)]\nuse serde::{Deserialize, Serialize};".to_string(),
    ];
    sections.push(imports.join("\n"));
    for (name, fields) in inline_structs {
        sections.push(emit_struct_def(
            name,
            fields,
            callback_types,
            false,
            boxed_fields,
            None,
        ));
    }
    format!("{}\n", sections.join("\n\n"))
}

/// Emit a single hoisted `Inline*` struct definition (used for module-private inline structs).
pub(crate) fn emit_inline_struct_def(
    name: &str,
    fields: &[FieldDef],
    callback_types: &HashSet<String>,
    boxed_fields: &HashSet<(String, String)>,
    ctx: &CodegenCtx,
) -> String {
    emit_struct_def(
        name,
        fields,
        callback_types,
        false,
        boxed_fields,
        Some(ctx),
    )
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
    if (stripped.starts_with("HTML") || stripped.starts_with("SVG"))
        && stripped.ends_with("Element")
    {
        return true;
    }
    matches!(
        stripped,
        "String"
            | "ReactNode"
            | "JSX.Element"
            | "ReactElement"
            | "CSSProperties"
            | "RefObject"
            | "MutableRefObject"
            | "ForwardedRef"
            | "LegacyRef"
            | "Ref"
            | "ComponentType"
            | "FC"
            | "FunctionComponent"
            | "Component"
            | "ReactPortal"
            | "PropsWithChildren"
            | "Dispatch"
            | "SetStateAction"
            | "ReactEventHandler"
            | "ChangeEventHandler"
            | "MouseEventHandler"
            | "KeyboardEventHandler"
            | "FocusEventHandler"
            | "FormEventHandler"
            | "PointerEventHandler"
            | "DragEventHandler"
            | "HTMLAttributes"
            | "ButtonHTMLAttributes"
            | "InputHTMLAttributes"
            | "SVGProps"
            | "SVGAttributes"
            | "ComponentProps"
            | "ComponentPropsWithoutRef"
            | "ComponentPropsWithRef"
            | "ArrayLike"
            | "ReadonlyArray"
            | "WeakSet"
            | "ArrayBufferView"
            | "ArrayBufferLike"
            | "Transferable"
            | "RequestInit"
            | "ResponseInit"
            | "HeadersInit"
            | "BodyInit"
            | "AddEventListenerOptions"
            | "EventListenerOptions"
            | "EventListener"
            | "ScrollBehavior"
            | "ScrollIntoViewOptions"
            | "CanvasImageSource"
            | "CanvasTextAlign"
            | "CanvasTextBaseline"
            | "CanvasLineCap"
            | "CanvasLineJoin"
            | "GlobalCompositeOperation"
            | "ImageBitmap"
            | "OffscreenCanvas"
            | "DOMMatrix"
            | "DOMPoint"
            | "DataTransfer"
            | "FileList"
            | "PromiseLike"
            | "IArguments"
            | "PropertyKey"
            | "WebAssembly.Module"
            | "WebAssembly_Module"
            | "WebAssembly.Instance"
            | "WebAssembly_Instance"
            | "WebAssembly.Memory"
            | "WebAssembly_Memory"
            | "EncodedVideoChunk"
            | "EncodedVideoChunkMetadata"
            | "VideoEncoder"
            | "VideoDecoder"
            | "VideoFrame"
            | "AudioData"
            | "IntersectionObserver"
            | "MutationObserver"
            | "PerformanceObserver"
            | "ResizeObserverEntry"
            | "LucideIcon"
            | "LucideProps"
            | "OrbitControls"
            | "MapLibre_Map"
            | "MapLibre.Map"
            | "MapboxGeoJSONFeature"
            | "MediaQueryList"
            | "ImageData"
            | "UseBoundStore"
            | "StoreApi"
            | "StateCreator"
            | "ZustandStore"
            | "ZustandSet"
            | "ZustandGet"
            | "Response"
            | "FetchResponse"
            | "ErrorInfo"
            | "DomEvent"
            | "Promise"
            | "WebSocket"
            | "IUniform"
            | "Window"
            | "JsCss"
            | "JsWebAssembly"
            | "ThreeDataUtils"
            | "ThreeNamespace"
            | "WebGPURenderer"
            | "QuadMesh"
            | "UniformNode"
            | "TextureNode"
            | "Texture3DNode"
            | "ShaderNodeObject"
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
    let imports = [
        "use rusty_runtime::prelude::*;".to_string(),
        "#[allow(unused_imports)]\nuse serde::{Deserialize, Serialize};".to_string(),
    ];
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
            sections.push(emit_struct_def(
                name,
                fields,
                &ctx.callback_types,
                false,
                &ctx.boxed_fields,
                Some(ctx),
            ));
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

pub(crate) fn is_react_component_super(super_class: &str) -> bool {
    super_class == "Component"
        || super_class == "PureComponent"
        || super_class.ends_with(".Component")
        || super_class.ends_with(".PureComponent")
}

pub(crate) fn emit_class_def(cls: &ClassDefIR, ctx: &CodegenCtx) -> String {
    let class_name = type_ident(&cls.name);
    let inner_name = format!("{class_name}Inner");
    let mut out = Vec::new();
    let needs_react_props = cls.super_class.as_deref().is_some_and(is_react_component_super)
        && !cls.fields.iter().any(|f| f.name == "props");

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
            type_ir_to_rust_in_ctx(&TypeIR::Named(parent_name.clone()), ctx)
        };
        inner_lines.push(format!("    pub(crate) base: {parent_rust},"));
    }
    if needs_react_props {
        inner_lines.push("    pub(crate) props: serde_json::Value,".to_string());
    }
    for f in &cls.fields {
        let fname = if f.rust_name.is_empty() {
            var_ident(&f.name)
        } else {
            sanitize_rust_ident(&f.rust_name)
        };
        inner_lines.push(format!(
            "    pub(crate) {fname}: {},",
            type_ir_to_rust_in_ctx(&f.ty, ctx)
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
    ctor_scope.class_self_ident = Some("this".to_string());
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
            format!("{rp}: {}", type_ir_to_rust_in_ctx(ty, ctx))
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
    if needs_react_props {
        init_fields.push("            props: serde_json::Value::Null,".to_string());
    }

    let mut hoisted_ctor_fields: HashSet<String> = HashSet::new();
    let mut deferred_field_inits: Vec<String> = Vec::new();
    for f in &cls.fields {
        let fname = if f.rust_name.is_empty() {
            var_ident(&f.name)
        } else {
            sanitize_rust_ident(&f.rust_name)
        };
        let init_code = if let Some(init_expr) = &f.initial {
            let fscope = ctor_scope.with_expected_type(Some(f.ty.clone()));
            let code = emit_expr_owned(init_expr, ctx, &fscope);
            if expr_references_this(init_expr) {
                deferred_field_inits.push(format!(
                    "        this.inner.lock().unwrap().{fname} = {code};"
                ));
                "Default::default()".to_string()
            } else {
                code
            }
        } else {
            let assigned_in_ctor = cls.constructor_body.iter().find_map(|s| {
                if let rusty_ir::StmtIR::Assign {
                    target: ExprIR::Member { object, property },
                    value,
                    ..
                } = s
                    && matches!(object.as_ref(), ExprIR::Ident(id) if id == "this")
                    && property == &f.name
                    && !expr_references_this(value)
                {
                    Some(value)
                } else {
                    None
                }
            });
            if let Some(val) = assigned_in_ctor {
                hoisted_ctor_fields.insert(f.name.clone());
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
                        && hoisted_ctor_fields.contains(property)
                )
        })
        .cloned()
        .collect();

    impl_lines.push(format!("    pub fn new({ctor_params}) -> Self {{"));
    impl_lines.push(format!(
        "        let this = Self {{\n            inner: Arc::new(std::sync::Mutex::new({inner_name} {{\n{}\n            }})),\n        }};",
        init_fields.join("\n")
    ));
    for line in deferred_field_inits {
        impl_lines.push(line);
    }
    if !ctor_extra_stmts.is_empty() {
        let mutables = find_reassigned_locals(&ctor_extra_stmts);
        let extra = emit_stmts(&ctor_extra_stmts, ctx, &mut ctor_scope, &mutables, 2);
        impl_lines.push(extra);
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
                format!("{rp}: {}", type_ir_to_rust_in_ctx(ty, ctx))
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
            .map(|t| format!(" -> {}", type_ir_to_rust_in_ctx(t, ctx)))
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
                        format!("{rp}: {}", type_ir_to_rust_in_ctx(ty, ctx))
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
                    .map(|t| format!(" -> {}", type_ir_to_rust_in_ctx(t, ctx)))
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

    // Provide `Default` for classes whose constructor arguments can all be default-constructed.
    let ctor_defaults: Option<Vec<&'static str>> = cls
        .constructor_params
        .iter()
        .map(|p| {
            let ty = p.ty.as_ref().unwrap_or(&TypeIR::Any);
            if type_trait_support(ty, Some(ctx), &ctx.callback_types, &mut Vec::new()).default {
                Some("Default::default()")
            } else {
                None
            }
        })
        .collect();
    if let Some(default_args) = ctor_defaults {
        out.push(format!(
            "impl Default for {class_name} {{\n    fn default() -> Self {{\n        Self::new({})\n    }}\n}}",
            default_args.join(", ")
        ));
    }

    out.join("\n\n")
}

fn emit_struct_def(
    name: &str,
    fields: &[FieldDef],
    callback_types: &HashSet<String>,
    has_children: bool,
    boxed_fields: &HashSet<(String, String)>,
    ctx: Option<&CodegenCtx>,
) -> String {
    let mut lines = Vec::new();
    let field_caps: Vec<TraitSupport> = fields
        .iter()
        .map(|f| {
            field_def_caps(
                &f.ty,
                f.optional,
                &f.name,
                ctx,
                callback_types,
                &mut Vec::new(),
            )
        })
        .collect();
    let mut caps = combine_struct_fields_caps(&field_caps);
    if has_children {
        // `pub children: Vec<VNode>` implements Clone/Debug/Default but not PartialEq.
        caps.partial_eq = false;
    }
    let mut derives = Vec::new();
    if caps.debug {
        derives.push("Debug");
    }
    if caps.clone {
        derives.push("Clone");
    }
    if caps.partial_eq {
        derives.push("PartialEq");
    }
    if caps.default {
        derives.push("Default");
    }
    if caps.serialize {
        derives.push("Serialize");
    }
    if caps.deserialize {
        derives.push("Deserialize");
    }
    lines.push(format!("#[derive({})]", derives.join(", ")));
    lines.push(format!("pub struct {name} {{"));
    for (idx, field) in fields.iter().enumerate() {
        let rust_name = if field.rust_name.is_empty() {
            var_ident(&field.name)
        } else {
            sanitize_rust_ident(&field.rust_name)
        };
        if caps.serialize {
            let fc = field_caps[idx];
            let mut attrs = Vec::new();
            if !(fc.serialize && fc.deserialize) {
                attrs.push("skip".to_string());
            } else {
                if rust_name != field.name {
                    attrs.push(format!("rename = \"{}\"", escape_rust_string(&field.name)));
                }
                if field.optional {
                    attrs.push("default".to_string());
                }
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
        } else if boxed_fields.contains(&(name.to_string(), rust_name.clone())) {
            if field.optional || matches!(&field.ty, TypeIR::Option(_)) {
                let inner = match &field.ty {
                    TypeIR::Option(inner) => type_ir_to_rust_impl(inner, ctx),
                    other => type_ir_to_rust_impl(other, ctx),
                };
                format!("Option<Box<{inner}>>")
            } else {
                format!("Box<{}>", type_ir_to_rust_impl(&field.ty, ctx))
            }
        } else {
            field_type_to_rust_opt(&field.ty, field.optional, ctx)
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
    has_children: bool,
    ctx: &CodegenCtx,
) -> String {
    let mut lines = Vec::new();
    let field_caps: Vec<TraitSupport> = fields
        .iter()
        .map(|f| {
            field_def_caps(
                &f.ty,
                f.optional,
                &f.name,
                Some(ctx),
                &ctx.callback_types,
                &mut Vec::new(),
            )
        })
        .collect();
    let mut caps = combine_struct_fields_caps(&field_caps);
    if has_children {
        caps.partial_eq = false;
    }
    let mut derives = Vec::new();
    if caps.debug {
        derives.push("Debug");
    }
    if caps.clone {
        derives.push("Clone");
    }
    if caps.partial_eq {
        derives.push("PartialEq");
    }
    if caps.default {
        derives.push("Default");
    }
    lines.push(format!("#[derive({})]", derives.join(", ")));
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
            field_type_to_rust_in_ctx(&field.ty, field.optional, ctx)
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
        lines.push(
            "#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]".to_string(),
        );
        lines.push(format!("pub enum {name} {{}}"));
        return lines.join("\n");
    }

    lines.push(
        "#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]".to_string(),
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

pub(crate) fn infer_const_type(expr: &ExprIR, ctx: &CodegenCtx) -> Option<TypeIR> {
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
                "Map" | "WeakMap" => Some(TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::Any),
                )),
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
        ExprIR::Call { callee, .. }
            if matches!(callee.as_ref(), ExprIR::Ident(n) if n == "create")
                && !ctx.helpers.contains_key("create") =>
        {
            Some(TypeIR::Named("ZustandStore".to_string()))
        }
        ExprIR::Ident(name) => ctx.constants.get(name).and_then(|(_, ty)| ty.clone()),
        _ => None,
    }
}

/// Scan local module items for any assignment, update, or delete mutating a local constant.
/// Returns a map from both the JS name and `var_ident(name)` to the `thread_local!` static name.
pub(crate) fn collect_mutated_consts(
    constants: &[LocalBindingIR],
    helpers: &[HelperFnIR],
    components: &[ComponentIR],
    classes: &[ClassDefIR],
) -> HashMap<String, String> {
    let const_names: HashSet<&str> = constants.iter().map(|c| c.name.as_str()).collect();
    if const_names.is_empty() {
        return HashMap::new();
    }
    let mut mutated: HashSet<String> = HashSet::new();

    for c in constants {
        scan_expr_for_const_mutations(&c.init, &const_names, &HashSet::new(), &mut mutated);
    }
    for h in helpers {
        let mut shadowed: HashSet<String> = h.params.iter().map(|p| p.name.clone()).collect();
        scan_stmts_for_const_mutations(&h.body, &const_names, &mut shadowed, &mut mutated);
    }
    for comp in components {
        let mut shadowed: HashSet<String> = comp.props.iter().map(|p| p.name.clone()).collect();
        for hook in &comp.hooks {
            match hook {
                HookIR::UseState {
                    state_var,
                    setter_var,
                    initial,
                    ..
                } => {
                    scan_expr_for_const_mutations(initial, &const_names, &shadowed, &mut mutated);
                    shadowed.insert(state_var.clone());
                    shadowed.insert(setter_var.clone());
                }
                HookIR::UseRef {
                    var_name, initial, ..
                } => {
                    scan_expr_for_const_mutations(initial, &const_names, &shadowed, &mut mutated);
                    shadowed.insert(var_name.clone());
                }
                HookIR::UseMemo {
                    var_name,
                    body,
                    deps,
                    ..
                } => {
                    for d in deps {
                        scan_expr_for_const_mutations(d, &const_names, &shadowed, &mut mutated);
                    }
                    scan_arrow_body_for_const_mutations(body, &[], &const_names, &shadowed, &mut mutated);
                    shadowed.insert(var_name.clone());
                }
                HookIR::UseCallback {
                    var_name,
                    params,
                    body,
                    deps,
                } => {
                    for d in deps {
                        scan_expr_for_const_mutations(d, &const_names, &shadowed, &mut mutated);
                    }
                    let mut inner = shadowed.clone();
                    for p in params {
                        inner.insert(p.name.clone());
                    }
                    scan_stmts_for_const_mutations(body, &const_names, &mut inner, &mut mutated);
                    shadowed.insert(var_name.clone());
                }
                HookIR::UseEffect { body, deps, .. }
                | HookIR::UseLayoutEffect { body, deps, .. } => {
                    if let Some(d) = deps {
                        for e in d {
                            scan_expr_for_const_mutations(e, &const_names, &shadowed, &mut mutated);
                        }
                    }
                    let mut inner = shadowed.clone();
                    scan_stmts_for_const_mutations(body, &const_names, &mut inner, &mut mutated);
                }
                HookIR::UseFrame {
                    delta_var,
                    elapsed_var,
                    body,
                } => {
                    let mut inner = shadowed.clone();
                    inner.insert(delta_var.clone());
                    if let Some(ev) = elapsed_var {
                        inner.insert(ev.clone());
                    }
                    scan_stmts_for_const_mutations(body, &const_names, &mut inner, &mut mutated);
                }
                HookIR::UseReducer {
                    state_var,
                    dispatch_var,
                    reducer,
                    initial,
                    ..
                } => {
                    scan_expr_for_const_mutations(reducer, &const_names, &shadowed, &mut mutated);
                    scan_expr_for_const_mutations(initial, &const_names, &shadowed, &mut mutated);
                    shadowed.insert(state_var.clone());
                    shadowed.insert(dispatch_var.clone());
                }
                HookIR::UseNavigate { var_name }
                | HookIR::UseParams { var_name }
                | HookIR::UseLocation { var_name }
                | HookIR::UseContext { var_name, .. }
                | HookIR::UseId { var_name } => {
                    shadowed.insert(var_name.clone());
                }
                HookIR::UseSearchParams {
                    params_var,
                    setter_var,
                } => {
                    shadowed.insert(params_var.clone());
                    if let Some(sv) = setter_var {
                        shadowed.insert(sv.clone());
                    }
                }
                HookIR::UseTransition {
                    is_pending_var,
                    start_var,
                } => {
                    shadowed.insert(is_pending_var.clone());
                    shadowed.insert(start_var.clone());
                }
                HookIR::UseDeferredValue {
                    var_name, value, ..
                } => {
                    scan_expr_for_const_mutations(value, &const_names, &shadowed, &mut mutated);
                    shadowed.insert(var_name.clone());
                }
            }
        }
        for local in &comp.locals {
            scan_expr_for_const_mutations(&local.init, &const_names, &shadowed, &mut mutated);
            shadowed.insert(local.name.clone());
        }
        for handler in &comp.handlers {
            let mut inner = shadowed.clone();
            for p in &handler.params {
                inner.insert(p.name.clone());
            }
            scan_stmts_for_const_mutations(&handler.body, &const_names, &mut inner, &mut mutated);
            shadowed.insert(handler.name.clone());
        }
        scan_view_for_const_mutations(&comp.body, &const_names, &shadowed, &mut mutated);
    }
    for cls in classes {
        for f in &cls.fields {
            if let Some(init) = &f.initial {
                scan_expr_for_const_mutations(init, &const_names, &HashSet::new(), &mut mutated);
            }
        }
        let mut ctor_shadowed: HashSet<String> = cls
            .constructor_params
            .iter()
            .map(|p| p.name.clone())
            .collect();
        scan_stmts_for_const_mutations(
            &cls.constructor_body,
            &const_names,
            &mut ctor_shadowed,
            &mut mutated,
        );
        for m in &cls.methods {
            let mut inner: HashSet<String> = m.params.iter().map(|p| p.name.clone()).collect();
            scan_stmts_for_const_mutations(&m.body, &const_names, &mut inner, &mut mutated);
        }
    }

    let mut cells = HashMap::new();
    for c in constants {
        if mutated.contains(&c.name) {
            let base = const_fn_name(&c.name);
            let upper = base.strip_prefix("r#").unwrap_or(&base).to_ascii_uppercase();
            let cell_name = format!("CELL_{upper}");
            cells.insert(c.name.clone(), cell_name.clone());
            cells.insert(var_ident(&c.name), cell_name);
        }
    }
    cells
}

fn root_ident_of_expr(expr: &ExprIR) -> Option<&str> {
    match expr {
        ExprIR::Ident(name) => Some(name.as_str()),
        ExprIR::Member { object, .. }
        | ExprIR::Index { object, .. }
        | ExprIR::OptionalChain { object, .. } => root_ident_of_expr(object),
        _ => None,
    }
}

fn record_mutated_target(
    target: &ExprIR,
    const_names: &HashSet<&str>,
    shadowed: &HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    if let Some(root) = root_ident_of_expr(target)
        && const_names.contains(root)
        && !shadowed.contains(root)
    {
        mutated.insert(root.to_string());
    }
}

fn scan_stmts_for_const_mutations(
    stmts: &[StmtIR],
    const_names: &HashSet<&str>,
    shadowed: &mut HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            StmtIR::Let { name, init, .. } => {
                scan_expr_for_const_mutations(init, const_names, shadowed, mutated);
                shadowed.insert(name.clone());
            }
            StmtIR::Assign { target, value, .. } => {
                record_mutated_target(target, const_names, shadowed, mutated);
                scan_expr_for_const_mutations(target, const_names, shadowed, mutated);
                scan_expr_for_const_mutations(value, const_names, shadowed, mutated);
            }
            StmtIR::Expr(e) | StmtIR::Return(Some(e)) | StmtIR::Throw(e) => {
                scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
            }
            StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                scan_expr_for_const_mutations(test, const_names, shadowed, mutated);
                let mut cons_shadow = shadowed.clone();
                scan_stmts_for_const_mutations(consequent, const_names, &mut cons_shadow, mutated);
                if let Some(alt) = alternate {
                    let mut alt_shadow = shadowed.clone();
                    scan_stmts_for_const_mutations(alt, const_names, &mut alt_shadow, mutated);
                }
            }
            StmtIR::While { test, body } => {
                scan_expr_for_const_mutations(test, const_names, shadowed, mutated);
                let mut inner = shadowed.clone();
                scan_stmts_for_const_mutations(body, const_names, &mut inner, mutated);
            }
            StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                let mut inner = shadowed.clone();
                if let Some(init_s) = init {
                    scan_stmts_for_const_mutations(
                        std::slice::from_ref(init_s.as_ref()),
                        const_names,
                        &mut inner,
                        mutated,
                    );
                }
                if let Some(t) = test {
                    scan_expr_for_const_mutations(t, const_names, &inner, mutated);
                }
                if let Some(u) = update {
                    scan_stmts_for_const_mutations(
                        std::slice::from_ref(u.as_ref()),
                        const_names,
                        &mut inner,
                        mutated,
                    );
                }
                scan_stmts_for_const_mutations(body, const_names, &mut inner, mutated);
            }
            StmtIR::ForOf {
                binding,
                iterable,
                body,
            } => {
                scan_expr_for_const_mutations(iterable, const_names, shadowed, mutated);
                let mut inner = shadowed.clone();
                inner.insert(binding.clone());
                scan_stmts_for_const_mutations(body, const_names, &mut inner, mutated);
            }
            StmtIR::Switch { discriminant, cases } => {
                scan_expr_for_const_mutations(discriminant, const_names, shadowed, mutated);
                for case in cases {
                    if let Some(t) = &case.test {
                        scan_expr_for_const_mutations(t, const_names, shadowed, mutated);
                    }
                    let mut inner = shadowed.clone();
                    scan_stmts_for_const_mutations(&case.body, const_names, &mut inner, mutated);
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_param,
                catch_body,
                finally_body,
            } => {
                let mut try_shadow = shadowed.clone();
                scan_stmts_for_const_mutations(try_body, const_names, &mut try_shadow, mutated);
                let mut catch_shadow = shadowed.clone();
                if let Some(cp) = catch_param {
                    catch_shadow.insert(cp.clone());
                }
                scan_stmts_for_const_mutations(catch_body, const_names, &mut catch_shadow, mutated);
                let mut fin_shadow = shadowed.clone();
                scan_stmts_for_const_mutations(finally_body, const_names, &mut fin_shadow, mutated);
            }
            StmtIR::Return(None)
            | StmtIR::Break
            | StmtIR::Continue
            | StmtIR::PreventDefault
            | StmtIR::NativeRust(_) => {}
        }
    }
}

fn scan_arrow_body_for_const_mutations(
    body: &ArrowBody,
    params: &[ParamIR],
    const_names: &HashSet<&str>,
    shadowed: &HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    let mut inner = shadowed.clone();
    for p in params {
        inner.insert(p.name.clone());
    }
    match body {
        ArrowBody::Expr(e) => scan_expr_for_const_mutations(e, const_names, &inner, mutated),
        ArrowBody::Block(stmts) => {
            scan_stmts_for_const_mutations(stmts, const_names, &mut inner, mutated);
        }
    }
}

fn scan_expr_for_const_mutations(
    expr: &ExprIR,
    const_names: &HashSet<&str>,
    shadowed: &HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    match expr {
        ExprIR::Assign { target, value, .. } => {
            record_mutated_target(target, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(target, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(value, const_names, shadowed, mutated);
        }
        ExprIR::Update { target, .. } => {
            record_mutated_target(target, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(target, const_names, shadowed, mutated);
        }
        ExprIR::Delete(inner) => {
            record_mutated_target(inner, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(inner, const_names, shadowed, mutated);
        }
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Spread(object)
        | ExprIR::InstanceOf { expr: object, .. }
        | ExprIR::Await(object) => {
            scan_expr_for_const_mutations(object, const_names, shadowed, mutated);
        }
        ExprIR::Index { object, index } => {
            scan_expr_for_const_mutations(object, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(index, const_names, shadowed, mutated);
        }
        ExprIR::Binary { left, right, .. } => {
            scan_expr_for_const_mutations(left, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(right, const_names, shadowed, mutated);
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            scan_expr_for_const_mutations(test, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(consequent, const_names, shadowed, mutated);
            scan_expr_for_const_mutations(alternate, const_names, shadowed, mutated);
        }
        ExprIR::Template(parts) => {
            for p in parts {
                if let TemplatePart::Expr(e) = p {
                    scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => {
                        scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
                    }
                }
            }
        }
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            if let Some(s) = spread {
                scan_expr_for_const_mutations(s, const_names, shadowed, mutated);
            }
            for s in extra_spreads {
                scan_expr_for_const_mutations(s, const_names, shadowed, mutated);
            }
            for f in fields {
                scan_expr_for_const_mutations(&f.value, const_names, shadowed, mutated);
            }
            for (k, v) in computed_fields {
                scan_expr_for_const_mutations(k, const_names, shadowed, mutated);
                scan_expr_for_const_mutations(v, const_names, shadowed, mutated);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            scan_expr_for_const_mutations(callee, const_names, shadowed, mutated);
            for a in args {
                scan_expr_for_const_mutations(a, const_names, shadowed, mutated);
            }
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                scan_expr_for_const_mutations(a, const_names, shadowed, mutated);
            }
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            scan_expr_for_const_mutations(receiver, const_names, shadowed, mutated);
            for a in args {
                scan_expr_for_const_mutations(a, const_names, shadowed, mutated);
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            scan_arrow_body_for_const_mutations(body, params, const_names, shadowed, mutated);
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            scan_expr_for_const_mutations(url, const_names, shadowed, mutated);
            if let Some(h) = headers {
                scan_expr_for_const_mutations(h, const_names, shadowed, mutated);
            }
            if let Some(b) = body {
                scan_expr_for_const_mutations(b, const_names, shadowed, mutated);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            scan_expr_for_const_mutations(object, const_names, shadowed, mutated);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(i) => {
                    scan_expr_for_const_mutations(i, const_names, shadowed, mutated);
                }
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        scan_expr_for_const_mutations(a, const_names, shadowed, mutated);
                    }
                }
            }
        }
        ExprIR::Jsx(view) => {
            scan_view_for_const_mutations(view, const_names, shadowed, mutated);
        }
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::Ident(_)
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => {}
    }
}

fn scan_route_for_const_mutations(
    route: &RouteNode,
    const_names: &HashSet<&str>,
    shadowed: &HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    scan_view_for_const_mutations(&route.element, const_names, shadowed, mutated);
    for child in &route.children {
        scan_route_for_const_mutations(child, const_names, shadowed, mutated);
    }
}

fn scan_view_for_const_mutations(
    view: &ViewNodeIR,
    const_names: &HashSet<&str>,
    shadowed: &HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    match view {
        ViewNodeIR::Element(el) => {
            if let Some(k) = &el.key {
                scan_expr_for_const_mutations(k, const_names, shadowed, mutated);
            }
            for (_, val) in &el.attrs {
                if let AttrValue::Dynamic(e) = val {
                    scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
                }
            }
            for ev in &el.events {
                scan_expr_for_const_mutations(&ev.handler, const_names, shadowed, mutated);
            }
            if let Some(dc) = &el.dynamic_class {
                scan_expr_for_const_mutations(dc, const_names, shadowed, mutated);
            }
            for (_, e) in &el.dynamic_style {
                scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
            }
            for c in &el.children {
                scan_view_for_const_mutations(c, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::ExprText(e) => {
            scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
        }
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            for (_, e) in props {
                scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
            }
            if let Some(k) = key {
                scan_expr_for_const_mutations(k, const_names, shadowed, mutated);
            }
            for c in children {
                scan_view_for_const_mutations(c, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            scan_expr_for_const_mutations(test, const_names, shadowed, mutated);
            scan_view_for_const_mutations(consequent, const_names, shadowed, mutated);
            if let Some(alt) = alternate {
                scan_view_for_const_mutations(alt, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::List {
            iterable,
            item_var,
            index_var,
            key_expr,
            item_stmts,
            item_view,
        } => {
            scan_expr_for_const_mutations(iterable, const_names, shadowed, mutated);
            let mut inner = shadowed.clone();
            inner.insert(item_var.clone());
            if let Some(idx) = index_var {
                inner.insert(idx.clone());
            }
            if let Some(k) = key_expr {
                scan_expr_for_const_mutations(k, const_names, &inner, mutated);
            }
            scan_stmts_for_const_mutations(item_stmts, const_names, &mut inner, mutated);
            scan_view_for_const_mutations(item_view, const_names, &inner, mutated);
        }
        ViewNodeIR::Block { stmts, view } => {
            let mut inner = shadowed.clone();
            scan_stmts_for_const_mutations(stmts, const_names, &mut inner, mutated);
            scan_view_for_const_mutations(view, const_names, &inner, mutated);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for c in children {
                scan_view_for_const_mutations(c, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                scan_route_for_const_mutations(r, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::Link {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        }
        | ViewNodeIR::NavLink {
            to,
            dynamic_class,
            dynamic_style,
            children,
            ..
        } => {
            scan_expr_for_const_mutations(to, const_names, shadowed, mutated);
            if let Some(dc) = dynamic_class {
                scan_expr_for_const_mutations(dc, const_names, shadowed, mutated);
            }
            for (_, e) in dynamic_style {
                scan_expr_for_const_mutations(e, const_names, shadowed, mutated);
            }
            for c in children {
                scan_view_for_const_mutations(c, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            scan_expr_for_const_mutations(value, const_names, shadowed, mutated);
            for c in children {
                scan_view_for_const_mutations(c, const_names, shadowed, mutated);
            }
        }
        ViewNodeIR::Navigate { to, .. } => {
            scan_expr_for_const_mutations(to, const_names, shadowed, mutated);
        }
        ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Text(_)
        | ViewNodeIR::Empty
        | ViewNodeIR::Outlet => {}
    }
}

#[cfg(test)]
mod slice5_tests {
    use super::*;
    use crate::emit_expr::StructFieldInfo;
    use rusty_ir::ClassDefIR;

    fn empty_ctx() -> CodegenCtx {
        CodegenCtx {
            struct_fields: HashMap::new(),
            enum_names: HashSet::new(),
            class_names: HashSet::new(),
            class_super: HashMap::new(),
            class_defs: HashMap::<String, ClassDefIR>::new(),
            type_aliases: HashMap::new(),
            callback_types: HashSet::new(),
            boxed_fields: HashSet::new(),
            external_icon_imports: HashMap::new(),
            constants: HashMap::new(),
            mutable_consts: HashMap::new(),
            helpers: HashMap::new(),
            helper_sigs: HashMap::new(),
            class_ctor_params: HashMap::new(),
            class_method_sigs: HashMap::new(),
            custom_hooks: HashSet::new(),
            contexts: HashMap::new(),
            shaders: HashMap::new(),
            has_css_rules: false,
            component_sigs: HashMap::new(),
            module_mode: true,
            const_paths: HashMap::new(),
            helper_paths: HashMap::new(),
            context_paths: HashMap::new(),
            component_paths: HashMap::new(),
            type_paths: HashMap::new(),
            async_helpers: HashSet::new(),
        }
    }

    fn fld(name: &str, ty: TypeIR) -> FieldDef {
        FieldDef {
            name: name.to_string(),
            rust_name: var_ident(name),
            ty,
            optional: false,
        }
    }

    fn derive_of(src: &str, struct_name: &str) -> String {
        let idx = src
            .find(&format!("pub struct {struct_name} {{"))
            .unwrap_or_else(|| panic!("missing struct {struct_name} in:\n{src}"));
        src[..idx]
            .lines()
            .rev()
            .find(|l| l.starts_with("#[derive("))
            .unwrap_or_else(|| panic!("missing derive above {struct_name} in:\n{src}"))
            .to_string()
    }

    #[test]
    fn plain_jsset_webgl_and_enum_fields_derive_all_traits() {
        let mut ctx = empty_ctx();
        ctx.enum_names.insert("Mode".to_string());
        ctx.callback_types.insert("ShouldNotPoison".to_string());
        let fields = vec![
            fld("name", TypeIR::String),
            fld("count", TypeIR::Number),
            fld("tags", TypeIR::Named("JsSet<String>".to_string())),
            fld("nums", TypeIR::Named("JsSet<f64>".to_string())),
            fld("prog", TypeIR::Named("WebGLProgram".to_string())),
            fld("tex", TypeIR::Named("WebGLTexture".to_string())),
            fld("mode", TypeIR::Named("Mode".to_string())),
        ];
        let cb_types = ctx.callback_types.clone();
        let src = emit_struct_def("ShouldNotPoison", &fields, &cb_types, false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "ShouldNotPoison");
        for t in ["Debug", "Clone", "PartialEq", "Default", "Serialize", "Deserialize"] {
            assert!(d.contains(t), "expected {t} in {d}");
        }
        assert!(!src.contains("#[serde(skip)]"), "unexpected skip in:\n{src}");
    }

    #[test]
    fn callback_fields_skip_serde_while_keeping_clone_debug_partial_eq_and_default() {
        let ctx = empty_ctx();
        let fields = vec![
            fld("label", TypeIR::String),
            FieldDef {
                name: "onSelect".to_string(),
                rust_name: "on_select".to_string(),
                ty: TypeIR::Callback {
                    params: vec![TypeIR::Number],
                    ret: Box::new(TypeIR::Bool),
                },
                optional: false,
            },
            FieldDef {
                name: "item".to_string(),
                rust_name: "item".to_string(),
                ty: TypeIR::Named("Object3D".to_string()),
                optional: false,
            },
            FieldDef {
                name: "ref".to_string(),
                rust_name: "ref_".to_string(),
                ty: TypeIR::Named("RefObject".to_string()),
                optional: false,
            },
        ];
        let cb_types: HashSet<String> = ["MyType".to_string()].into_iter().collect();
        let src = emit_struct_def("MyType", &fields, &cb_types, false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "MyType");
        for t in ["Debug", "Clone", "PartialEq", "Default", "Serialize", "Deserialize"] {
            assert!(d.contains(t), "expected {t} in {d}");
        }
        assert_eq!(src.matches("#[serde(skip)]").count(), 3, "expected 3 skipped fields:\n{src}");
        assert!(src.contains("pub on_select: Callback<f64, bool>"), "field kept in:\n{src}");
    }

    #[test]
    fn non_default_non_serde_field_omits_default_and_serde_without_orphan_attrs() {
        let ctx = empty_ctx();
        let fields = vec![
            fld("id", TypeIR::String),
            FieldDef {
                name: "make".to_string(),
                rust_name: "make".to_string(),
                ty: TypeIR::Callback {
                    params: vec![],
                    ret: Box::new(TypeIR::Named("UnknownNonDefault".to_string())),
                },
                optional: false,
            },
        ];
        let src = emit_struct_def("Mixed", &fields, &HashSet::new(), false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "Mixed");
        assert!(d.contains("Clone") && d.contains("Debug") && d.contains("PartialEq"), "got {d}");
        assert!(!d.contains("Default"), "should omit Default: {d}");
        assert!(!d.contains("Serialize") && !d.contains("Deserialize"), "should omit serde: {d}");
        assert!(!src.contains("#[serde("), "no orphan serde attributes allowed: {src}");
    }

    #[test]
    fn optional_non_serializable_field_defaults_to_none_and_is_skipped() {
        let ctx = empty_ctx();
        let fields = vec![FieldDef {
            name: "cb".to_string(),
            rust_name: "cb".to_string(),
            ty: TypeIR::Callback {
                params: vec![],
                ret: Box::new(TypeIR::Named("UnknownNonDefault".to_string())),
            },
            optional: true,
        }];
        let src = emit_struct_def("OptCb", &fields, &HashSet::new(), false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "OptCb");
        assert!(d.contains("Default"), "optional field makes Default derivable: {d}");
        assert!(d.contains("Serialize") && d.contains("Deserialize"), "serde skip works on Option: {d}");
        assert!(src.contains("#[serde(skip)]"), "got:\n{src}");
    }

    #[test]
    fn cross_module_type_name_does_not_poison_struct_with_matching_name() {
        let mut ctx = empty_ctx();
        // Simulate another module's `Frame` struct having a callback field and polluting
        // the global callback_types set, while this module's `Frame` fields are pure data.
        ctx.callback_types.insert("Frame".to_string());
        let fields = vec![fld("site", TypeIR::String), fld("number", TypeIR::Number)];
        let src = emit_struct_def("Frame", &fields, &ctx.callback_types, false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "Frame");
        assert!(d.contains("Default") && d.contains("Serialize") && d.contains("Deserialize"), "got {d}");

        // And a second struct referencing `Frame` resolves fields via ctx.struct_fields.
        let mut ctx2 = empty_ctx();
        ctx2.callback_types.insert("Frame".to_string());
        ctx2.struct_fields.insert(
            "Frame".to_string(),
            vec![StructFieldInfo {
                js_name: "site".to_string(),
                rust_name: "site".to_string(),
                ty: TypeIR::String,
                optional: false,
            }],
        );
        let holder = vec![fld("frame", TypeIR::Named("Frame".to_string()))];
        let src2 = emit_struct_def("Holder", &holder, &ctx2.callback_types, false, &ctx2.boxed_fields, Some(&ctx2));
        let d2 = derive_of(&src2, "Holder");
        assert!(d2.contains("Default") && d2.contains("Serialize"), "got {d2}");
    }

    #[test]
    fn props_structs_with_children_and_callbacks_derive_clone_debug_default() {
        let ctx = empty_ctx();
        let fields = vec![FieldDef {
            name: "onClick".to_string(),
            rust_name: "on_click".to_string(),
            ty: TypeIR::Callback {
                params: vec![],
                ret: Box::new(TypeIR::Callback {
                    params: vec![],
                    ret: Box::new(TypeIR::Void),
                }),
            },
            optional: false,
        }];
        let src = emit_props_struct_def("ChildProps", &fields, true, &ctx);
        let d = derive_of(&src, "ChildProps");
        assert!(d.contains("Clone") && d.contains("Default") && d.contains("Debug"), "got {d}");
        assert!(!d.contains("PartialEq"), "Vec<VNode> lacks PartialEq: {d}");
        assert!(!src.contains("#[serde("), "props structs have no serde attrs:\n{src}");
    }

    #[test]
    fn enum_derives_hash_for_map_keys() {
        let e = emit_enum_def("OverlayParts", &["basemap".to_string(), "weather".to_string()]);
        assert!(e.contains("Hash"), "got:\n{e}");
    }

    #[test]
    fn user_type_named_group_overrides_three_group_builtin_mapping() {
        let mut ctx = empty_ctx();
        ctx.type_paths.insert(
            "Group".to_string(),
            "crate::modules::lib::groups::Group".to_string(),
        );
        ctx.struct_fields.insert(
            "Group".to_string(),
            vec![StructFieldInfo {
                js_name: "label".to_string(),
                rust_name: "label".to_string(),
                ty: TypeIR::String,
                optional: false,
            }],
        );
        let mapped = type_ir_to_rust_in_ctx(&TypeIR::Named("Group".to_string()), &ctx);
        assert_eq!(mapped, "crate::modules::lib::groups::Group");
        // Explicit THREE.Group still maps to Three's Object3D.
        assert_eq!(
            type_ir_to_rust_in_ctx(&TypeIR::Named("THREE.Group".to_string()), &ctx),
            "Object3D"
        );
        // Field of user Group type derives serde/Clone from user Group fields (String).
        let fields = vec![fld("items", TypeIR::Array(Box::new(TypeIR::Named("Group".to_string()))))];
        let src = emit_struct_def("Holder", &fields, &ctx.callback_types, false, &ctx.boxed_fields, Some(&ctx));
        let d = derive_of(&src, "Holder");
        assert!(d.contains("Serialize") && d.contains("Deserialize") && d.contains("Default"), "got {d} in:\n{src}");
    }
}
