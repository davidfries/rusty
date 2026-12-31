use std::collections::{BTreeSet, HashMap, HashSet};

use rusty_ir::{
    AppIR, ArrowBody, AssignOp, BinaryOp, ClassDefIR, ContextDefIR, ElementNode, ExprIR,
    GeometryIR, MaterialIR, OptionalChainOp, ParamIR, SceneNodeIR, SpreadItem, StmtIR,
    TemplatePart, TypeDef, TypeIR, UnaryOp, UpdateOp, Vec3IR, ViewNodeIR, sanitize_rust_ident,
};

use crate::emit_types::{
    collect_callback_types, collect_inline_structs, collect_mutated_consts,
    compute_boxed_recursive_fields, inline_struct_name, is_dom_event_type_name,
    is_react_component_super, struct_fields_support_default, type_ir_to_rust_in_ctx,
    type_supports_deserialize_default, type_supports_serialize,
};
use crate::emit_view::emit_view;
use crate::util::{
    component_fn_name, const_fn_name, default_props_struct_name, escape_format_literal,
    escape_rust_string, format_f64, indent, indent_block, rust_raw_string, type_ident, var_ident,
};

#[derive(Debug, Clone)]
pub struct StructFieldInfo {
    pub js_name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub struct PropInfo {
    pub js_name: String,
    pub rust_name: String,
    pub ty: TypeIR,
    pub optional: bool,
    pub default_value: Option<ExprIR>,
}

#[derive(Debug, Clone)]
pub struct ComponentSig {
    pub fn_name: String,
    pub props_struct_name: Option<String>,
    pub props: Vec<PropInfo>,
    pub has_children: bool,
    pub has_props_alias: bool,
}

pub(crate) fn component_has_props_alias(comp: &rusty_ir::ComponentIR) -> bool {
    comp.locals
        .iter()
        .any(|l| matches!(&l.init, ExprIR::Ident(id) if id == "props") && l.ty.is_none())
}

#[derive(Debug, Clone)]
pub struct HelperSig {
    pub params: Vec<ParamIR>,
    pub return_type: Option<TypeIR>,
}

/// Application-wide metadata shared across type, expression, view, and component emission.
#[derive(Debug, Clone)]
pub struct CodegenCtx {
    pub struct_fields: HashMap<String, Vec<StructFieldInfo>>,
    pub enum_names: HashSet<String>,
    pub class_names: HashSet<String>,
    pub class_super: HashMap<String, String>,
    pub class_defs: HashMap<String, ClassDefIR>,
    pub type_aliases: HashMap<String, TypeIR>,
    pub callback_types: HashSet<String>,
    pub boxed_fields: HashSet<(String, String)>,
    pub external_icon_imports: HashMap<String, String>,
    pub constants: HashMap<String, (String, Option<TypeIR>)>,
    pub mutable_consts: HashMap<String, String>,
    pub helpers: HashMap<String, String>,
    pub helper_sigs: HashMap<String, HelperSig>,
    pub class_ctor_params: HashMap<String, Vec<ParamIR>>,
    pub class_method_sigs: HashMap<(String, String), HelperSig>,
    pub custom_hooks: HashSet<String>,
    pub contexts: HashMap<String, ContextDefIR>,
    pub shaders: HashMap<String, String>,
    pub has_css_rules: bool,
    pub component_sigs: HashMap<String, ComponentSig>,
    pub module_mode: bool,
    pub const_paths: HashMap<String, String>,
    pub helper_paths: HashMap<String, String>,
    pub context_paths: HashMap<String, String>,
    /// Maps component JS name -> `(fn_call_path, optional props_struct_path)`.
    pub component_paths: HashMap<String, (String, Option<String>)>,
    pub type_paths: HashMap<String, String>,
    /// Helper call paths (`helper_call_path` results) for helpers emitted as `pub async fn`.
    pub async_helpers: HashSet<String>,
}

impl CodegenCtx {
    pub fn from_app(app: &AppIR) -> Self {
        let callback_types = collect_callback_types(app);
        let mut struct_fields = HashMap::new();
        let mut enum_names = HashSet::new();
        let mut class_names = HashSet::new();
        let mut type_aliases = HashMap::new();

        for td in &app.types {
            match td {
                TypeDef::Struct { name, fields, .. } => {
                    let infos: Vec<StructFieldInfo> = fields
                        .iter()
                        .map(|f| StructFieldInfo {
                            js_name: f.name.clone(),
                            rust_name: if f.rust_name.is_empty() {
                                var_ident(&f.name)
                            } else {
                                sanitize_rust_ident(&f.rust_name)
                            },
                            ty: f.ty.clone(),
                            optional: f.optional,
                        })
                        .collect();
                    struct_fields.insert(name.clone(), infos);
                }
                TypeDef::Enum { name, .. } => {
                    enum_names.insert(name.clone());
                    enum_names.insert(type_ident(name));
                }
                TypeDef::Alias { name, target, .. } => {
                    type_aliases.insert(name.clone(), target.clone());
                }
            }
        }

        // Register hoisted structs for inline TypeScript object types (`{ a: T, b: U }`).
        let inline_structs = collect_inline_structs(app);
        let boxed_fields = compute_boxed_recursive_fields(&app.types, &inline_structs);
        for (name, fields) in inline_structs {
            let infos: Vec<StructFieldInfo> = fields
                .iter()
                .map(|f| StructFieldInfo {
                    js_name: f.name.clone(),
                    rust_name: if f.rust_name.is_empty() {
                        var_ident(&f.name)
                    } else {
                        sanitize_rust_ident(&f.rust_name)
                    },
                    ty: f.ty.clone(),
                    optional: f.optional,
                })
                .collect();
            struct_fields.entry(name).or_insert(infos);
        }

        // Register built-in runtime bridge types (DOM, Web Audio, Canvas, Events, Files).
        register_builtin_struct_fields(&mut struct_fields);

        let mut class_ctor_params = HashMap::new();
        let mut class_method_sigs = HashMap::new();
        let mut class_super = HashMap::new();
        let mut class_defs = HashMap::new();
        for class in &app.classes {
            class_names.insert(class.name.clone());
            class_names.insert(type_ident(&class.name));
            if let Some(sup) = &class.super_class {
                class_super.insert(class.name.clone(), sup.clone());
                class_super.insert(type_ident(&class.name), sup.clone());
            }
            class_defs.insert(class.name.clone(), class.clone());
            class_defs.insert(type_ident(&class.name), class.clone());
            let mut infos: Vec<StructFieldInfo> = class
                .fields
                .iter()
                .map(|f| StructFieldInfo {
                    js_name: f.name.clone(),
                    rust_name: sanitize_rust_ident(&f.rust_name),
                    ty: f.ty.clone(),
                    optional: matches!(f.ty, TypeIR::Option(_)),
                })
                .collect();
            if class
                .super_class
                .as_deref()
                .is_some_and(is_react_component_super)
                && !class.fields.iter().any(|f| f.name == "props")
            {
                infos.push(StructFieldInfo {
                    js_name: "props".to_string(),
                    rust_name: "props".to_string(),
                    ty: TypeIR::JsonValue,
                    optional: false,
                });
            }
            struct_fields.insert(class.name.clone(), infos);
            class_ctor_params.insert(class.name.clone(), class.constructor_params.clone());
            class_ctor_params.insert(type_ident(&class.name), class.constructor_params.clone());
            for m in &class.methods {
                let sig = HelperSig {
                    params: m.params.clone(),
                    return_type: m.return_type.clone(),
                };
                class_method_sigs.insert((class.name.clone(), m.name.clone()), sig.clone());
                class_method_sigs.insert((class.name.clone(), var_ident(&m.name)), sig);
            }
        }

        let mut constants = HashMap::new();
        for binding in &app.constants {
            let fn_name = const_fn_name(&binding.name);
            constants.insert(binding.name.clone(), (fn_name.clone(), binding.ty.clone()));
            constants.insert(var_ident(&binding.name), (fn_name, binding.ty.clone()));
        }

        let mut helpers = HashMap::new();
        let mut helper_sigs = HashMap::new();
        let mut custom_hooks = HashSet::new();
        let mut async_helpers = HashSet::new();
        for helper in &app.helpers {
            let fn_name = var_ident(&helper.name);
            helpers.insert(helper.name.clone(), fn_name.clone());
            helpers.insert(fn_name.clone(), fn_name.clone());
            if helper.is_async {
                async_helpers.insert(format!("crate::helpers::{fn_name}"));
            }
            let sig = HelperSig {
                params: helper.params.clone(),
                return_type: helper.return_type.clone(),
            };
            helper_sigs.insert(helper.name.clone(), sig.clone());
            helper_sigs.insert(fn_name.clone(), sig);
            if helper.takes_cx {
                custom_hooks.insert(helper.name.clone());
                custom_hooks.insert(fn_name);
            }
        }

        let mut contexts = HashMap::new();
        for c in &app.contexts {
            contexts.insert(c.name.clone(), c.clone());
        }

        let mut shaders = HashMap::new();
        for shader in &app.shaders {
            let rust_const = type_ident(&shader.const_name);
            shaders.insert(shader.const_name.clone(), rust_const.clone());
            shaders.insert(rust_const.clone(), rust_const);
        }

        let mut component_sigs = HashMap::new();
        for comp in &app.components {
            let fn_name = component_fn_name(&comp.name);
            if comp.props.is_empty() && !comp.has_children {
                component_sigs.insert(
                    comp.name.clone(),
                    ComponentSig {
                        fn_name,
                        props_struct_name: None,
                        props: Vec::new(),
                        has_children: false,
                        has_props_alias: component_has_props_alias(comp),
                    },
                );
                continue;
            }

            let candidate_a = format!("{}Props", comp.name);
            let candidate_b = default_props_struct_name(&comp.name);
            let existing_name = if struct_fields.contains_key(&candidate_a) {
                Some(candidate_a)
            } else if struct_fields.contains_key(&candidate_b) {
                Some(candidate_b)
            } else {
                None
            };

            let props_struct_name = existing_name
                .as_deref()
                .map(type_ident)
                .unwrap_or_else(|| default_props_struct_name(&comp.name));

            let existing_fields = existing_name.as_deref().and_then(|n| struct_fields.get(n));
            let props = comp
                .props
                .iter()
                .map(|p| {
                    let matched_rust_name = existing_fields
                        .and_then(|fs| fs.iter().find(|f| f.js_name == p.name))
                        .map(|f| f.rust_name.clone());
                    PropInfo {
                        js_name: p.name.clone(),
                        rust_name: matched_rust_name.unwrap_or_else(|| {
                            if p.rust_name.is_empty() {
                                var_ident(&p.name)
                            } else {
                                sanitize_rust_ident(&p.rust_name)
                            }
                        }),
                        ty: p.ty.clone(),
                        optional: p.optional,
                        default_value: p.default_value.clone(),
                    }
                })
                .collect();

            component_sigs.insert(
                comp.name.clone(),
                ComponentSig {
                    fn_name,
                    props_struct_name: Some(props_struct_name),
                    props,
                    has_children: comp.has_children,
                    has_props_alias: component_has_props_alias(comp),
                },
            );
        }

        let mutable_consts =
            collect_mutated_consts(&app.constants, &app.helpers, &app.components, &app.classes);

        let mut ctx = Self {
            struct_fields,
            enum_names,
            class_names,
            class_super,
            class_defs,
            type_aliases,
            callback_types,
            boxed_fields,
            external_icon_imports: HashMap::new(),
            constants,
            mutable_consts,
            helpers,
            helper_sigs,
            class_ctor_params,
            class_method_sigs,
            custom_hooks,
            contexts,
            shaders,
            has_css_rules: !app.stylesheet.rules.is_empty(),
            component_sigs,
            module_mode: false,
            const_paths: HashMap::new(),
            helper_paths: HashMap::new(),
            context_paths: HashMap::new(),
            component_paths: HashMap::new(),
            type_paths: HashMap::new(),
            async_helpers,
        };
        for b in &app.constants {
            if b.ty.is_none() {
                let init_ty = infer_const_fallback_type(&b.init, &ctx);
                let fn_name = const_fn_name(&b.name);
                ctx.constants
                    .insert(b.name.clone(), (fn_name.clone(), Some(init_ty.clone())));
                ctx.constants
                    .insert(var_ident(&b.name), (fn_name, Some(init_ty)));
            }
        }
        ctx
    }

    pub fn const_call_path<'a>(&'a self, name: &str) -> Option<&'a str> {
        if self.module_mode {
            self.const_paths
                .get(name)
                .or_else(|| self.const_paths.get(&var_ident(name)))
                .map(String::as_str)
        } else {
            self.constants
                .get(name)
                .map(|(fn_name, _)| fn_name.as_str())
        }
    }

    pub fn helper_call_path(&self, name: &str, helper_fn: &str) -> String {
        if self.module_mode
            && let Some(path) = self
                .helper_paths
                .get(name)
                .or_else(|| self.helper_paths.get(helper_fn))
        {
            return path.clone();
        }
        format!("crate::helpers::{helper_fn}")
    }

    pub fn context_default_path(&self, context_name: &str) -> Option<String> {
        if self.module_mode {
            self.context_paths.get(context_name).cloned()
        } else if self.contexts.contains_key(context_name) {
            Some(format!(
                "crate::contexts::default_{}",
                var_ident(context_name)
            ))
        } else {
            None
        }
    }

    pub fn component_call_paths(
        &self,
        comp_name: &str,
        sig: &ComponentSig,
    ) -> (String, Option<String>) {
        if self.module_mode
            && let Some((fn_path, props_path)) = self.component_paths.get(comp_name)
        {
            return (fn_path.clone(), props_path.clone());
        }
        (
            format!("crate::components::{}", sig.fn_name),
            sig.props_struct_name.clone(),
        )
    }

    pub fn rust_type_path(&self, name: &str) -> String {
        if self.module_mode
            && let Some(path) = self
                .type_paths
                .get(name)
                .or_else(|| self.type_paths.get(&type_ident(name)))
        {
            return path.clone();
        }
        type_ident(name)
    }

    pub fn resolve_alias<'a>(&'a self, ty: &'a TypeIR) -> &'a TypeIR {
        let mut cur = ty;
        for _ in 0..8 {
            if let TypeIR::Named(name) = cur
                && let Some(target) = self.type_aliases.get(name)
            {
                cur = target;
                continue;
            }
            break;
        }
        cur
    }

    pub fn lookup_struct_field(
        &self,
        struct_name: &str,
        js_prop: &str,
    ) -> Option<&StructFieldInfo> {
        let canonical = canonical_runtime_struct_name(struct_name);
        if let Some(fields) = self
            .struct_fields
            .get(struct_name)
            .or_else(|| self.struct_fields.get(canonical))
            && let Some(f) = fields
                .iter()
                .find(|f| f.js_name == js_prop || f.rust_name == js_prop)
        {
            return Some(f);
        }
        let (field, _) = self.lookup_class_field_with_depth(struct_name, js_prop)?;
        Some(field)
    }

    pub fn lookup_class_field_with_depth(
        &self,
        class_name: &str,
        js_prop: &str,
    ) -> Option<(&StructFieldInfo, usize)> {
        let mut cur = class_name;
        for depth in 0..=16 {
            let canonical = canonical_runtime_struct_name(cur);
            if let Some(fields) = self
                .struct_fields
                .get(cur)
                .or_else(|| self.struct_fields.get(canonical))
                && let Some(f) = fields
                    .iter()
                    .find(|f| f.js_name == js_prop || f.rust_name == js_prop)
            {
                return Some((f, depth));
            }
            let Some(next) = self
                .class_super
                .get(cur)
                .or_else(|| self.class_super.get(&type_ident(cur)))
            else {
                break;
            };
            cur = next.as_str();
        }
        None
    }

    pub fn lookup_class_method_sig(&self, class_name: &str, method: &str) -> Option<&HelperSig> {
        let mut cur = class_name;
        let snake = var_ident(method);
        for _ in 0..=16 {
            if let Some(sig) = self
                .class_method_sigs
                .get(&(cur.to_string(), method.to_string()))
                .or_else(|| {
                    self.class_method_sigs
                        .get(&(cur.to_string(), snake.clone()))
                })
            {
                return Some(sig);
            }
            let Some(next) = self
                .class_super
                .get(cur)
                .or_else(|| self.class_super.get(&type_ident(cur)))
            else {
                break;
            };
            cur = next.as_str();
        }
        None
    }

    pub fn is_subclass_of(&self, class_name: &str, target: &str) -> bool {
        let target_ident = type_ident(target);
        let mut cur = class_name;
        for _ in 0..=16 {
            if cur == target
                || type_ident(cur) == target_ident
                || canonical_runtime_struct_name(cur) == canonical_runtime_struct_name(target)
                || (matches!(target, "EventTarget" | "JsEventTarget")
                    && matches!(cur, "EventTarget" | "JsEventTarget"))
                || (matches!(
                    target,
                    "Error"
                        | "JsError"
                        | "TypeError"
                        | "RangeError"
                        | "ReferenceError"
                        | "SyntaxError"
                        | "URIError"
                        | "EvalError"
                        | "DOMException"
                ) && matches!(cur, "Error" | "JsError"))
            {
                return true;
            }
            let Some(next) = self
                .class_super
                .get(cur)
                .or_else(|| self.class_super.get(&type_ident(cur)))
            else {
                break;
            };
            cur = next.as_str();
        }
        false
    }

    pub fn resolve_struct_fields(&self, name: &str) -> Option<&[StructFieldInfo]> {
        let canonical = canonical_runtime_struct_name(name);
        self.struct_fields
            .get(name)
            .or_else(|| self.struct_fields.get(canonical))
            .map(Vec::as_slice)
    }
}

fn canonical_runtime_struct_name(name: &str) -> &str {
    let is_three = name.starts_with("THREE.");
    let stripped = name
        .strip_prefix("THREE.")
        .or_else(|| name.strip_prefix("React."))
        .unwrap_or(name);
    if is_three && stripped == "Color" {
        return "ThreeColor";
    }
    match stripped {
        "Document" => "JsDocument",
        "Window" => "JsWindow",
        "Element" | "Node" => "HTMLElement",
        "Image" => "HTMLImageElement",
        "Worker" => "JsWorker",
        "EventTarget" => "JsEventTarget",
        "RegExp" => "JsRegExp",
        "URL" => "JsUrl",
        "WebGLRenderingContext" => "WebGL2RenderingContext",
        "Intl.DateTimeFormat" => "IntlDateTimeFormat",
        "Intl.NumberFormat" => "IntlNumberFormat",
        "Float32BufferAttribute"
        | "Uint16BufferAttribute"
        | "Uint32BufferAttribute"
        | "InstancedBufferAttribute" => "BufferAttribute",
        "BoxGeometry"
        | "SphereGeometry"
        | "PlaneGeometry"
        | "CylinderGeometry"
        | "TorusGeometry"
        | "CircleGeometry"
        | "RingGeometry"
        | "ConeGeometry"
        | "IcosahedronGeometry"
        | "InstancedBufferGeometry" => "BufferGeometry",
        "DataTexture" | "Data3DTexture" | "DataArrayTexture" | "CanvasTexture" | "CubeTexture"
        | "DepthTexture" => "Texture",
        "MeshBasicMaterial"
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
        | "SpriteMaterial" => "Material",
        "Group" | "Mesh" | "Points" | "Line" | "LineSegments" | "Sprite" | "AmbientLight"
        | "DirectionalLight" | "PointLight" | "HemisphereLight" | "SpotLight" => "Object3D",
        "WebGLRenderer" | "WebGPURenderer" => "WebGLRenderer",
        other => other,
    }
}

fn builtin_field(js: &str, rust: &str, ty: TypeIR) -> StructFieldInfo {
    let optional = matches!(ty, TypeIR::Option(_));
    StructFieldInfo {
        js_name: js.to_string(),
        rust_name: rust.to_string(),
        ty,
        optional,
    }
}

pub(crate) fn register_builtin_struct_fields(map: &mut HashMap<String, Vec<StructFieldInfo>>) {
    let opt = |t: TypeIR| TypeIR::Option(Box::new(t));
    let named = |n: &str| TypeIR::Named(n.to_string());
    let builtins: &[(&str, Vec<StructFieldInfo>)] = &[
        (
            "HTMLCanvasElement",
            vec![
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("clientWidth", "client_width", TypeIR::Number),
                builtin_field("clientHeight", "client_height", TypeIR::Number),
                builtin_field("style", "style", named("CSSStyleDeclaration")),
                builtin_field("dataset", "dataset", TypeIR::JsonValue),
            ],
        ),
        (
            "DomEvent",
            vec![
                builtin_field("target", "target", named("HTMLElement")),
                builtin_field("currentTarget", "current_target", named("HTMLElement")),
                builtin_field("value", "value", TypeIR::String),
                builtin_field("checked", "checked", TypeIR::Bool),
                builtin_field("key", "key", TypeIR::String),
                builtin_field("code", "code", TypeIR::String),
                builtin_field("clientX", "client_x", TypeIR::Number),
                builtin_field("clientY", "client_y", TypeIR::Number),
                builtin_field("pageX", "page_x", TypeIR::Number),
                builtin_field("pageY", "page_y", TypeIR::Number),
                builtin_field("offsetX", "offset_x", TypeIR::Number),
                builtin_field("offsetY", "offset_y", TypeIR::Number),
                builtin_field("button", "button", TypeIR::Number),
                builtin_field("buttons", "buttons", TypeIR::Number),
                builtin_field("shiftKey", "shift_key", TypeIR::Bool),
                builtin_field("ctrlKey", "ctrl_key", TypeIR::Bool),
                builtin_field("altKey", "alt_key", TypeIR::Bool),
                builtin_field("metaKey", "meta_key", TypeIR::Bool),
                builtin_field("deltaX", "delta_x", TypeIR::Number),
                builtin_field("deltaY", "delta_y", TypeIR::Number),
                builtin_field("deltaZ", "delta_z", TypeIR::Number),
                builtin_field("pointerId", "pointer_id", TypeIR::Number),
                builtin_field("pointerType", "pointer_type", TypeIR::String),
            ],
        ),
        (
            "ThreeNamespace",
            vec![builtin_field(
                "DataUtils",
                "data_utils",
                named("ThreeDataUtils"),
            )],
        ),
        (
            "CanvasRenderingContext2D",
            vec![
                builtin_field("fillStyle", "fill_style", TypeIR::String),
                builtin_field("strokeStyle", "stroke_style", TypeIR::String),
                builtin_field("font", "font", TypeIR::String),
                builtin_field("textAlign", "text_align", TypeIR::String),
                builtin_field("textBaseline", "text_baseline", TypeIR::String),
                builtin_field("lineWidth", "line_width", TypeIR::Number),
                builtin_field("lineCap", "line_cap", TypeIR::String),
                builtin_field("lineJoin", "line_join", TypeIR::String),
                builtin_field("miterLimit", "miter_limit", TypeIR::Number),
                builtin_field(
                    "globalCompositeOperation",
                    "global_composite_operation",
                    TypeIR::String,
                ),
                builtin_field("shadowColor", "shadow_color", TypeIR::String),
                builtin_field("shadowBlur", "shadow_blur", TypeIR::Number),
                builtin_field("shadowOffsetX", "shadow_offset_x", TypeIR::Number),
                builtin_field("shadowOffsetY", "shadow_offset_y", TypeIR::Number),
                builtin_field("globalAlpha", "global_alpha", TypeIR::Number),
                builtin_field("imageSmoothingEnabled", "image_smoothing_enabled", TypeIR::Bool),
            ],
        ),
        (
            "HTMLAudioElement",
            vec![
                builtin_field("src", "src", TypeIR::String),
                builtin_field("duration", "duration", TypeIR::Number),
                builtin_field("currentTime", "current_time", TypeIR::Number),
                builtin_field("paused", "paused", TypeIR::Bool),
                builtin_field("ended", "ended", TypeIR::Bool),
            ],
        ),
        (
            "HTMLInputElement",
            vec![
                builtin_field("value", "value", TypeIR::String),
                builtin_field(
                    "files",
                    "files",
                    opt(TypeIR::Array(Box::new(named("File")))),
                ),
            ],
        ),
        (
            "ChangeEvent",
            vec![builtin_field("target", "target", named("HTMLInputElement"))],
        ),
        (
            "AudioContext",
            vec![
                builtin_field("sampleRate", "sample_rate", TypeIR::Number),
                builtin_field("state", "state", TypeIR::String),
                builtin_field("destination", "destination", named("AudioDestinationNode")),
            ],
        ),
        (
            "AudioBuffer",
            vec![
                builtin_field("sampleRate", "sample_rate", TypeIR::Number),
                builtin_field("numberOfChannels", "number_of_channels", TypeIR::Number),
            ],
        ),
        (
            "AnalyserNode",
            vec![
                builtin_field("fftSize", "fft_size", TypeIR::Number),
                builtin_field(
                    "smoothingTimeConstant",
                    "smoothing_time_constant",
                    TypeIR::Number,
                ),
                builtin_field("frequencyBinCount", "frequency_bin_count", TypeIR::Number),
            ],
        ),
        (
            "GainNode",
            vec![builtin_field("gain", "gain", named("AudioParam"))],
        ),
        (
            "AudioParam",
            vec![builtin_field("value", "value", TypeIR::Number)],
        ),
        (
            "ScriptProcessorNode",
            vec![builtin_field(
                "onaudioprocess",
                "onaudioprocess",
                opt(TypeIR::Callback {
                    params: vec![named("AudioProcessingEvent")],
                    ret: Box::new(TypeIR::Void),
                }),
            )],
        ),
        (
            "AudioProcessingEvent",
            vec![builtin_field(
                "inputBuffer",
                "input_buffer",
                named("AudioBuffer"),
            )],
        ),
        (
            "JsWindow",
            vec![
                builtin_field("devicePixelRatio", "device_pixel_ratio", TypeIR::Number),
                builtin_field("innerWidth", "inner_width", TypeIR::Number),
                builtin_field("innerHeight", "inner_height", TypeIR::Number),
                builtin_field("location", "location", named("JsUrl")),
                builtin_field("navigator", "navigator", named("JsNavigator")),
                builtin_field("document", "document", named("JsDocument")),
                builtin_field("localStorage", "local_storage", named("JsStorage")),
                builtin_field("sessionStorage", "session_storage", named("JsStorage")),
                builtin_field("fetch", "fetch", TypeIR::JsonValue),
            ],
        ),
        (
            "JsNavigator",
            vec![
                builtin_field("mediaDevices", "media_devices", opt(named("MediaDevices"))),
                builtin_field("gpu", "gpu", opt(named("GPU"))),
                builtin_field("userAgent", "user_agent", TypeIR::String),
            ],
        ),
        (
            "JsDocument",
            vec![
                builtin_field("body", "body", named("HTMLElement")),
                builtin_field("head", "head", named("HTMLElement")),
                builtin_field("documentElement", "document_element", named("HTMLElement")),
                builtin_field("visibilityState", "visibility_state", TypeIR::String),
                builtin_field("hidden", "hidden", TypeIR::Bool),
                builtin_field(
                    "fullscreenElement",
                    "fullscreen_element",
                    opt(named("HTMLElement")),
                ),
                builtin_field("fonts", "fonts", named("FontFaceSet")),
                builtin_field("title", "title", TypeIR::String),
            ],
        ),
        (
            "HTMLElement",
            vec![
                builtin_field("tagName", "tag_name", TypeIR::String),
                builtin_field("id", "id", TypeIR::String),
                builtin_field("className", "class_name", TypeIR::String),
                builtin_field("classList", "class_list", named("DOMTokenList")),
                builtin_field("innerHTML", "inner_html", TypeIR::String),
                builtin_field("textContent", "text_content", TypeIR::String),
                builtin_field("style", "style", named("CSSStyleDeclaration")),
                builtin_field("dataset", "dataset", TypeIR::JsonValue),
                builtin_field("isConnected", "is_connected", TypeIR::Bool),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("clientWidth", "client_width", TypeIR::Number),
                builtin_field("clientHeight", "client_height", TypeIR::Number),
                builtin_field("offsetWidth", "offset_width", TypeIR::Number),
                builtin_field("offsetHeight", "offset_height", TypeIR::Number),
                builtin_field("scrollTop", "scroll_top", TypeIR::Number),
                builtin_field("scrollLeft", "scroll_left", TypeIR::Number),
                builtin_field(
                    "children",
                    "children",
                    TypeIR::Array(Box::new(named("HTMLElement"))),
                ),
            ],
        ),
        (
            "DOMRect",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("top", "top", TypeIR::Number),
                builtin_field("right", "right", TypeIR::Number),
                builtin_field("bottom", "bottom", TypeIR::Number),
                builtin_field("left", "left", TypeIR::Number),
            ],
        ),
        (
            "CSSStyleDeclaration",
            vec![
                builtin_field("width", "width", TypeIR::String),
                builtin_field("height", "height", TypeIR::String),
                builtin_field("left", "left", TypeIR::String),
                builtin_field("top", "top", TypeIR::String),
                builtin_field("right", "right", TypeIR::String),
                builtin_field("bottom", "bottom", TypeIR::String),
                builtin_field("display", "display", TypeIR::String),
                builtin_field("opacity", "opacity", TypeIR::String),
                builtin_field("transform", "transform", TypeIR::String),
                builtin_field("cursor", "cursor", TypeIR::String),
                builtin_field("cssText", "css_text", TypeIR::String),
            ],
        ),
        (
            "FontFace",
            vec![
                builtin_field("family", "family", TypeIR::String),
                builtin_field("source", "source", TypeIR::String),
                builtin_field("status", "status", TypeIR::String),
            ],
        ),
        (
            "FontFaceSet",
            vec![
                builtin_field("status", "status", TypeIR::String),
                builtin_field("ready", "ready", named("JsPromiseStub")),
            ],
        ),
        (
            "HTMLImageElement",
            vec![
                builtin_field("src", "src", TypeIR::String),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("naturalWidth", "natural_width", TypeIR::Number),
                builtin_field("naturalHeight", "natural_height", TypeIR::Number),
                builtin_field("complete", "complete", TypeIR::Bool),
                builtin_field("crossOrigin", "cross_origin", TypeIR::String),
                builtin_field(
                    "onload",
                    "onload",
                    opt(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::Void),
                    }),
                ),
                builtin_field(
                    "onerror",
                    "onerror",
                    opt(TypeIR::Callback {
                        params: vec![],
                        ret: Box::new(TypeIR::Void),
                    }),
                ),
            ],
        ),
        (
            "JsWorker",
            vec![
                builtin_field("scriptUrl", "script_url", TypeIR::String),
                builtin_field(
                    "onmessage",
                    "onmessage",
                    opt(TypeIR::Callback {
                        params: vec![TypeIR::JsonValue],
                        ret: Box::new(TypeIR::Void),
                    }),
                ),
                builtin_field(
                    "onerror",
                    "onerror",
                    opt(TypeIR::Callback {
                        params: vec![TypeIR::JsonValue],
                        ret: Box::new(TypeIR::Void),
                    }),
                ),
            ],
        ),
        (
            "AbortController",
            vec![builtin_field("signal", "signal", named("AbortSignal"))],
        ),
        (
            "JsUrl",
            vec![
                builtin_field("href", "href", TypeIR::String),
                builtin_field("protocol", "protocol", TypeIR::String),
                builtin_field("host", "host", TypeIR::String),
                builtin_field("hostname", "hostname", TypeIR::String),
                builtin_field("port", "port", TypeIR::String),
                builtin_field("pathname", "pathname", TypeIR::String),
                builtin_field("search", "search", TypeIR::String),
                builtin_field("hash", "hash", TypeIR::String),
                builtin_field("origin", "origin", TypeIR::String),
                builtin_field("searchParams", "search_params", named("URLSearchParams")),
            ],
        ),
        (
            "JsImportMeta",
            vec![
                builtin_field("url", "url", TypeIR::String),
                builtin_field(
                    "env",
                    "env",
                    TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::String)),
                ),
                builtin_field("hot", "hot", opt(TypeIR::JsonValue)),
            ],
        ),
        (
            "JsRegExp",
            vec![
                builtin_field("source", "source", TypeIR::String),
                builtin_field("flags", "flags", TypeIR::String),
                builtin_field("global", "global", TypeIR::Bool),
                builtin_field("ignoreCase", "ignore_case", TypeIR::Bool),
                builtin_field("multiline", "multiline", TypeIR::Bool),
                builtin_field("dotAll", "dot_all", TypeIR::Bool),
            ],
        ),
        (
            "TextDecoder",
            vec![builtin_field("encoding", "encoding", TypeIR::String)],
        ),
        (
            "TextEncoder",
            vec![builtin_field("encoding", "encoding", TypeIR::String)],
        ),
        (
            "IntlDateTimeFormat",
            vec![
                builtin_field("locale", "locale", TypeIR::String),
                builtin_field("options", "options", TypeIR::JsonValue),
            ],
        ),
        (
            "IntlNumberFormat",
            vec![
                builtin_field("locale", "locale", TypeIR::String),
                builtin_field("options", "options", TypeIR::JsonValue),
            ],
        ),
        (
            "WebGL2RenderingContext",
            vec![
                builtin_field("drawingBufferWidth", "drawing_buffer_width", TypeIR::Number),
                builtin_field(
                    "drawingBufferHeight",
                    "drawing_buffer_height",
                    TypeIR::Number,
                ),
            ],
        ),
        (
            "GPUAdapter",
            vec![
                builtin_field("name", "name", TypeIR::String),
                builtin_field(
                    "features",
                    "features",
                    TypeIR::Array(Box::new(TypeIR::String)),
                ),
                builtin_field("limits", "limits", TypeIR::JsonValue),
                builtin_field("isFallbackAdapter", "is_fallback_adapter", TypeIR::Bool),
            ],
        ),
        (
            "GPUDevice",
            vec![
                builtin_field("queue", "queue", named("GPUQueue")),
                builtin_field("label", "label", TypeIR::String),
                builtin_field(
                    "features",
                    "features",
                    TypeIR::Array(Box::new(TypeIR::String)),
                ),
                builtin_field("limits", "limits", TypeIR::JsonValue),
            ],
        ),
        (
            "GPUBuffer",
            vec![
                builtin_field("size", "size", TypeIR::Number),
                builtin_field("usage", "usage", TypeIR::Number),
                builtin_field("label", "label", TypeIR::String),
            ],
        ),
        (
            "GPUTexture",
            vec![
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field(
                    "depthOrArrayLayers",
                    "depth_or_array_layers",
                    TypeIR::Number,
                ),
                builtin_field("format", "format", TypeIR::String),
                builtin_field("usage", "usage", TypeIR::Number),
                builtin_field("mipLevelCount", "mip_level_count", TypeIR::Number),
                builtin_field("sampleCount", "sample_count", TypeIR::Number),
                builtin_field("dimension", "dimension", TypeIR::String),
                builtin_field("label", "label", TypeIR::String),
            ],
        ),
        (
            "GPUTextureView",
            vec![
                builtin_field("label", "label", TypeIR::String),
                builtin_field("format", "format", TypeIR::String),
                builtin_field("dimension", "dimension", TypeIR::String),
                builtin_field("baseMipLevel", "base_mip_level", TypeIR::Number),
                builtin_field("mipLevelCount", "mip_level_count", TypeIR::Number),
                builtin_field("baseArrayLayer", "base_array_layer", TypeIR::Number),
                builtin_field("arrayLayerCount", "array_layer_count", TypeIR::Number),
                builtin_field("aspect", "aspect", TypeIR::String),
            ],
        ),
        (
            "Vector2",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
            ],
        ),
        (
            "Vector3",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
                builtin_field("z", "z", TypeIR::Number),
            ],
        ),
        (
            "Vector4",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
                builtin_field("z", "z", TypeIR::Number),
                builtin_field("w", "w", TypeIR::Number),
            ],
        ),
        (
            "Euler",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
                builtin_field("z", "z", TypeIR::Number),
                builtin_field("order", "order", TypeIR::String),
            ],
        ),
        (
            "Quaternion",
            vec![
                builtin_field("x", "x", TypeIR::Number),
                builtin_field("y", "y", TypeIR::Number),
                builtin_field("z", "z", TypeIR::Number),
                builtin_field("w", "w", TypeIR::Number),
            ],
        ),
        (
            "Matrix3",
            vec![builtin_field(
                "elements",
                "elements",
                TypeIR::Array(Box::new(TypeIR::Number)),
            )],
        ),
        (
            "Matrix4",
            vec![builtin_field(
                "elements",
                "elements",
                TypeIR::Array(Box::new(TypeIR::Number)),
            )],
        ),
        (
            "Box3",
            vec![
                builtin_field("min", "min", named("Vector3")),
                builtin_field("max", "max", named("Vector3")),
            ],
        ),
        (
            "Sphere",
            vec![
                builtin_field("center", "center", named("Vector3")),
                builtin_field("radius", "radius", TypeIR::Number),
            ],
        ),
        (
            "Ray",
            vec![
                builtin_field("origin", "origin", named("Vector3")),
                builtin_field("direction", "direction", named("Vector3")),
            ],
        ),
        (
            "Raycaster",
            vec![
                builtin_field("ray", "ray", named("Ray")),
                builtin_field("near", "near", TypeIR::Number),
                builtin_field("far", "far", TypeIR::Number),
            ],
        ),
        (
            "Plane",
            vec![
                builtin_field("normal", "normal", named("Vector3")),
                builtin_field("constant", "constant", TypeIR::Number),
            ],
        ),
        (
            "Frustum",
            vec![builtin_field(
                "planes",
                "planes",
                TypeIR::Array(Box::new(named("Plane"))),
            )],
        ),
        (
            "Clock",
            vec![
                builtin_field("autoStart", "auto_start", TypeIR::Bool),
                builtin_field("startTime", "start_time", TypeIR::Number),
                builtin_field("oldTime", "old_time", TypeIR::Number),
                builtin_field("elapsedTime", "elapsed_time", TypeIR::Number),
                builtin_field("running", "running", TypeIR::Bool),
            ],
        ),
        (
            "ThreeColor",
            vec![
                builtin_field("r", "r", TypeIR::Number),
                builtin_field("g", "g", TypeIR::Number),
                builtin_field("b", "b", TypeIR::Number),
            ],
        ),
        (
            "BufferAttribute",
            vec![
                builtin_field("array", "array", TypeIR::Array(Box::new(TypeIR::Number))),
                builtin_field("itemSize", "item_size", TypeIR::Number),
                builtin_field("count", "count", TypeIR::Number),
                builtin_field("normalized", "normalized", TypeIR::Bool),
                builtin_field("needsUpdate", "needs_update", TypeIR::Bool),
            ],
        ),
        (
            "BufferGeometry",
            vec![
                builtin_field("id", "id", TypeIR::Number),
                builtin_field(
                    "attributes",
                    "attributes",
                    TypeIR::Map(Box::new(TypeIR::String), Box::new(named("BufferAttribute"))),
                ),
                builtin_field("index", "index", opt(named("BufferAttribute"))),
                builtin_field("boundingBox", "bounding_box", opt(named("Box3"))),
                builtin_field("boundingSphere", "bounding_sphere", opt(named("Sphere"))),
                builtin_field("disposed", "disposed", TypeIR::Bool),
            ],
        ),
        (
            "Texture",
            vec![
                builtin_field("id", "id", TypeIR::Number),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("depth", "depth", TypeIR::Number),
                builtin_field("format", "format", TypeIR::Number),
                builtin_field("type", "r#type", TypeIR::Number),
                builtin_field("minFilter", "min_filter", TypeIR::Number),
                builtin_field("magFilter", "mag_filter", TypeIR::Number),
                builtin_field("wrapS", "wrap_s", TypeIR::Number),
                builtin_field("wrapT", "wrap_t", TypeIR::Number),
                builtin_field("wrapR", "wrap_r", TypeIR::Number),
                builtin_field("colorSpace", "color_space", TypeIR::String),
                builtin_field("flipY", "flip_y", TypeIR::Bool),
                builtin_field("generateMipmaps", "generate_mipmaps", TypeIR::Bool),
                builtin_field("needsUpdate", "needs_update", TypeIR::Bool),
                builtin_field("disposed", "disposed", TypeIR::Bool),
            ],
        ),
        (
            "WebGLRenderTarget",
            vec![
                builtin_field("id", "id", TypeIR::Number),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("depth", "depth", TypeIR::Number),
                builtin_field("texture", "texture", named("Texture")),
                builtin_field("disposed", "disposed", TypeIR::Bool),
            ],
        ),
        (
            "Material",
            vec![
                builtin_field("id", "id", TypeIR::Number),
                builtin_field("materialType", "material_type", TypeIR::String),
                builtin_field("name", "name", TypeIR::String),
                builtin_field("color", "color", named("ThreeColor")),
                builtin_field("opacity", "opacity", TypeIR::Number),
                builtin_field("transparent", "transparent", TypeIR::Bool),
                builtin_field("depthTest", "depth_test", TypeIR::Bool),
                builtin_field("depthWrite", "depth_write", TypeIR::Bool),
                builtin_field("side", "side", TypeIR::Number),
                builtin_field("blending", "blending", TypeIR::Number),
                builtin_field("wireframe", "wireframe", TypeIR::Bool),
                builtin_field("metalness", "metalness", TypeIR::Number),
                builtin_field("roughness", "roughness", TypeIR::Number),
                builtin_field("emissive", "emissive", named("ThreeColor")),
                builtin_field("vertexShader", "vertex_shader", TypeIR::String),
                builtin_field("fragmentShader", "fragment_shader", TypeIR::String),
                builtin_field(
                    "uniforms",
                    "uniforms",
                    TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::JsonValue)),
                ),
                builtin_field("visible", "visible", TypeIR::Bool),
                builtin_field("needsUpdate", "needs_update", TypeIR::Bool),
                builtin_field("disposed", "disposed", TypeIR::Bool),
                builtin_field("colorNode", "color_node", opt(TypeIR::JsonValue)),
            ],
        ),
        (
            "Object3D",
            vec![
                builtin_field("id", "id", TypeIR::Number),
                builtin_field("name", "name", TypeIR::String),
                builtin_field("objectType", "object_type", TypeIR::String),
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("quaternion", "quaternion", named("Quaternion")),
                builtin_field("scale", "scale", named("Vector3")),
                builtin_field("matrix", "matrix", named("Matrix4")),
                builtin_field("matrixWorld", "matrix_world", named("Matrix4")),
                builtin_field("visible", "visible", TypeIR::Bool),
                builtin_field("renderOrder", "render_order", TypeIR::Number),
                builtin_field("frustumCulled", "frustum_culled", TypeIR::Bool),
                builtin_field("userData", "user_data", TypeIR::JsonValue),
                builtin_field(
                    "children",
                    "children",
                    TypeIR::Array(Box::new(named("Object3D"))),
                ),
                builtin_field("geometry", "geometry", opt(named("BufferGeometry"))),
                builtin_field("material", "material", opt(named("Material"))),
            ],
        ),
        (
            "InstancedMesh",
            vec![
                builtin_field("object", "object", named("Object3D")),
                builtin_field("count", "count", TypeIR::Number),
                builtin_field(
                    "instanceMatrix",
                    "instance_matrix",
                    TypeIR::Array(Box::new(named("Matrix4"))),
                ),
                builtin_field("id", "id", TypeIR::Number),
                builtin_field("name", "name", TypeIR::String),
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("quaternion", "quaternion", named("Quaternion")),
                builtin_field("scale", "scale", named("Vector3")),
                builtin_field("matrix", "matrix", named("Matrix4")),
                builtin_field("matrixWorld", "matrix_world", named("Matrix4")),
                builtin_field("visible", "visible", TypeIR::Bool),
            ],
        ),
        (
            "Scene",
            vec![
                builtin_field("root", "root", named("Object3D")),
                builtin_field("background", "background", opt(named("ThreeColor"))),
                builtin_field("environment", "environment", opt(named("Texture"))),
                builtin_field(
                    "children",
                    "children",
                    TypeIR::Array(Box::new(named("Object3D"))),
                ),
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("scale", "scale", named("Vector3")),
            ],
        ),
        (
            "Camera",
            vec![
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("quaternion", "quaternion", named("Quaternion")),
                builtin_field("scale", "scale", named("Vector3")),
                builtin_field("matrix", "matrix", named("Matrix4")),
                builtin_field("matrixWorld", "matrix_world", named("Matrix4")),
                builtin_field(
                    "matrixWorldInverse",
                    "matrix_world_inverse",
                    named("Matrix4"),
                ),
                builtin_field("projectionMatrix", "projection_matrix", named("Matrix4")),
                builtin_field(
                    "projectionMatrixInverse",
                    "projection_matrix_inverse",
                    named("Matrix4"),
                ),
            ],
        ),
        (
            "PerspectiveCamera",
            vec![
                builtin_field("camera", "camera", named("Camera")),
                builtin_field("fov", "fov", TypeIR::Number),
                builtin_field("aspect", "aspect", TypeIR::Number),
                builtin_field("near", "near", TypeIR::Number),
                builtin_field("far", "far", TypeIR::Number),
                builtin_field("zoom", "zoom", TypeIR::Number),
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("quaternion", "quaternion", named("Quaternion")),
                builtin_field("scale", "scale", named("Vector3")),
                builtin_field("matrix", "matrix", named("Matrix4")),
                builtin_field("matrixWorld", "matrix_world", named("Matrix4")),
                builtin_field(
                    "matrixWorldInverse",
                    "matrix_world_inverse",
                    named("Matrix4"),
                ),
                builtin_field("projectionMatrix", "projection_matrix", named("Matrix4")),
                builtin_field(
                    "projectionMatrixInverse",
                    "projection_matrix_inverse",
                    named("Matrix4"),
                ),
            ],
        ),
        (
            "OrthographicCamera",
            vec![
                builtin_field("camera", "camera", named("Camera")),
                builtin_field("left", "left", TypeIR::Number),
                builtin_field("right", "right", TypeIR::Number),
                builtin_field("top", "top", TypeIR::Number),
                builtin_field("bottom", "bottom", TypeIR::Number),
                builtin_field("near", "near", TypeIR::Number),
                builtin_field("far", "far", TypeIR::Number),
                builtin_field("zoom", "zoom", TypeIR::Number),
                builtin_field("position", "position", named("Vector3")),
                builtin_field("rotation", "rotation", named("Euler")),
                builtin_field("quaternion", "quaternion", named("Quaternion")),
                builtin_field("scale", "scale", named("Vector3")),
                builtin_field("matrix", "matrix", named("Matrix4")),
                builtin_field("matrixWorld", "matrix_world", named("Matrix4")),
                builtin_field(
                    "matrixWorldInverse",
                    "matrix_world_inverse",
                    named("Matrix4"),
                ),
                builtin_field("projectionMatrix", "projection_matrix", named("Matrix4")),
                builtin_field(
                    "projectionMatrixInverse",
                    "projection_matrix_inverse",
                    named("Matrix4"),
                ),
            ],
        ),
        (
            "WebGLRenderer",
            vec![
                builtin_field("domElement", "dom_element", named("HTMLCanvasElement")),
                builtin_field("context", "context", named("WebGL2RenderingContext")),
                builtin_field("pixelRatio", "pixel_ratio", TypeIR::Number),
                builtin_field("width", "width", TypeIR::Number),
                builtin_field("height", "height", TypeIR::Number),
                builtin_field("clearColor", "clear_color", named("ThreeColor")),
                builtin_field("clearAlpha", "clear_alpha", TypeIR::Number),
                builtin_field("toneMapping", "tone_mapping", TypeIR::Number),
                builtin_field(
                    "toneMappingExposure",
                    "tone_mapping_exposure",
                    TypeIR::Number,
                ),
                builtin_field("autoClear", "auto_clear", TypeIR::Bool),
                builtin_field("outputColorSpace", "output_color_space", TypeIR::String),
                builtin_field("disposed", "disposed", TypeIR::Bool),
                builtin_field("backend", "backend", TypeIR::JsonValue),
            ],
        ),
        (
            "File",
            vec![
                builtin_field("name", "name", TypeIR::String),
                builtin_field("size", "size", TypeIR::Number),
                builtin_field("type", "r#type", TypeIR::String),
            ],
        ),
        (
            "Blob",
            vec![
                builtin_field("size", "size", TypeIR::Number),
                builtin_field("type", "r#type", TypeIR::String),
            ],
        ),
        (
            "KeyboardEvent",
            vec![
                builtin_field("key", "key", TypeIR::String),
                builtin_field("code", "code", TypeIR::String),
                builtin_field("ctrlKey", "ctrl_key", TypeIR::Bool),
                builtin_field("shiftKey", "shift_key", TypeIR::Bool),
                builtin_field("altKey", "alt_key", TypeIR::Bool),
                builtin_field("metaKey", "meta_key", TypeIR::Bool),
            ],
        ),
        (
            "Zod",
            vec![
                builtin_field("coerce", "coerce", named("ZodCoerce")),
                builtin_field("ZodIssueCode", "zod_issue_code", named("ZodIssueCode")),
            ],
        ),
        (
            "ZodSchema",
            vec![
                builtin_field(
                    "shape",
                    "shape",
                    TypeIR::Map(Box::new(TypeIR::String), Box::new(named("ZodSchema"))),
                ),
                builtin_field(
                    "options",
                    "options",
                    TypeIR::Array(Box::new(TypeIR::String)),
                ),
            ],
        ),
        (
            "ZodSafeParseResult",
            vec![
                builtin_field("success", "success", TypeIR::Bool),
                builtin_field("data", "data", TypeIR::JsonValue),
                builtin_field("error", "error", opt(named("ZodError"))),
            ],
        ),
        (
            "ZodError",
            vec![
                builtin_field(
                    "issues",
                    "issues",
                    TypeIR::Array(Box::new(named("ZodIssue"))),
                ),
                builtin_field("message", "message", TypeIR::String),
            ],
        ),
        (
            "ZodIssue",
            vec![
                builtin_field("code", "code", TypeIR::String),
                builtin_field("path", "path", TypeIR::Array(Box::new(TypeIR::JsonValue))),
                builtin_field("message", "message", TypeIR::String),
            ],
        ),
        (
            "JsPerformance",
            vec![builtin_field("timeOrigin", "time_origin", TypeIR::Number)],
        ),
        (
            "JsLocation",
            vec![
                builtin_field("href", "href", TypeIR::String),
                builtin_field("origin", "origin", TypeIR::String),
                builtin_field("protocol", "protocol", TypeIR::String),
                builtin_field("host", "host", TypeIR::String),
                builtin_field("hostname", "hostname", TypeIR::String),
                builtin_field("port", "port", TypeIR::String),
                builtin_field("pathname", "pathname", TypeIR::String),
                builtin_field("search", "search", TypeIR::String),
                builtin_field("hash", "hash", TypeIR::String),
            ],
        ),
    ];
    for (name, fields) in builtins {
        map.entry((*name).to_string())
            .or_insert_with(|| fields.clone());
    }
    let fetch_fields = vec![
        builtin_field("headers", "headers", TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::String))),
        builtin_field("ok", "ok", TypeIR::Bool),
        builtin_field("status", "status", TypeIR::Number),
        builtin_field("url", "url", TypeIR::String),
        builtin_field("body", "body", TypeIR::String),
    ];
    for n in ["FetchResponse", "Response"] {
        map.entry(n.to_string()).or_insert_with(|| fetch_fields.clone());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarKind {
    State,
    Setter,
    Dispatch,
    Transition,
    Ref,
    Memo,
    CallbackVar {
        param_count: usize,
    },
    Handler {
        param_count: usize,
        is_event_handler: bool,
    },
    Navigate,
    Params,
    SearchParams,
    Location,
    Context,
    JsError,
    Prop,
    Children,
    Local,
    ClosureMutLocal,
    LambdaParam,
}

#[derive(Debug, Clone)]
pub struct BindingInfo {
    pub rust_name: String,
    pub kind: VarKind,
    pub ty: Option<TypeIR>,
    pub is_fetch_response: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TryReturnMode {
    #[default]
    None,
    Void,
    Value,
    OptionValue,
}

/// Lexical scope tracking variables, types, and lowering context inside a component.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    bindings: HashMap<String, BindingInfo>,
    pub event_value_var: Option<String>,
    pub event_checked_var: Option<String>,
    pub event_key_var: Option<String>,
    pub in_async: bool,
    pub in_try_block: bool,
    pub try_return_mode: TryReturnMode,
    pub in_effect: bool,
    pub in_class: Option<String>,
    pub class_self_ident: Option<String>,
    pub return_type: Option<TypeIR>,
    pub in_switch_arm: bool,
    pub expected_type: Option<TypeIR>,
    pub defining_local: Option<String>,
}

impl Scope {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, raw_name: impl Into<String>, info: BindingInfo) {
        let raw = raw_name.into();
        let snake = var_ident(&raw);
        self.bindings.insert(raw, info.clone());
        self.bindings.insert(snake, info);
    }

    pub fn get(&self, name: &str) -> Option<&BindingInfo> {
        // Never allow case-folded local bindings (e.g. `let url = ...`) to shadow
        // built-in PascalCase/ALL-CAPS JavaScript globals (`URL`, `Math`, `Date`, `Infinity`).
        if matches!(
            name,
            "URL"
                | "Math"
                | "JSON"
                | "Object"
                | "Array"
                | "Number"
                | "Date"
                | "Promise"
                | "Infinity"
                | "NaN"
                | "AbortSignal"
                | "Float32Array"
                | "Uint8Array"
                | "Path2D"
                | "console"
        ) {
            return self.bindings.get(name);
        }
        self.bindings
            .get(name)
            .or_else(|| self.bindings.get(&var_ident(name)))
    }

    pub fn child(&self) -> Self {
        self.clone()
    }

    pub fn with_expected_type(&self, ty: Option<TypeIR>) -> Self {
        let mut s = self.clone();
        s.expected_type = ty;
        s
    }

    pub fn self_ident(&self) -> &str {
        self.class_self_ident.as_deref().unwrap_or("self")
    }

    pub fn is_copy_binding(info: &BindingInfo) -> bool {
        if info.is_fetch_response
            || matches!(
                info.kind,
                VarKind::Setter
                    | VarKind::Dispatch
                    | VarKind::Transition
                    | VarKind::Ref
                    | VarKind::ClosureMutLocal
                    | VarKind::CallbackVar { .. }
                    | VarKind::Handler { .. }
                    | VarKind::Navigate
                    | VarKind::Params
                    | VarKind::SearchParams
                    | VarKind::Location
                    | VarKind::JsError
                    | VarKind::Children
            )
        {
            return false;
        }
        matches!(
            info.ty,
            Some(TypeIR::Number | TypeIR::Bool | TypeIR::Void | TypeIR::Null)
        )
    }
}

/// Emit a Rust expression, cloning a bare non-Copy variable or member access so surrounding code keeps ownership.
pub fn emit_expr_owned(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                if binding.kind == VarKind::ClosureMutLocal {
                    format!("{}.get()", binding.rust_name)
                } else if Scope::is_copy_binding(binding) {
                    binding.rust_name.clone()
                } else {
                    format!("{}.clone()", binding.rust_name)
                }
            } else if name == "Infinity" {
                "f64::INFINITY".to_string()
            } else if name == "NaN" {
                "f64::NAN".to_string()
            } else if name == "window" || name == "globalThis" || name == "self" {
                "js_window()".to_string()
            } else if name == "innerWidth" {
                "js_window().inner_width".to_string()
            } else if name == "innerHeight" {
                "js_window().inner_height".to_string()
            } else if name == "devicePixelRatio" {
                "js_window().device_pixel_ratio".to_string()
            } else if name == "console" {
                "serde_json::Value::Null".to_string()
            } else if name == "CSS" {
                "js_css()".to_string()
            } else if name == "WebAssembly" {
                "js_web_assembly()".to_string()
            } else if name == "navigator" {
                "js_navigator()".to_string()
            } else if name == "document" {
                "js_document()".to_string()
            } else if name == "Intl" {
                "js_intl()".to_string()
            } else if name == "URL" {
                "js_url()".to_string()
            } else if name == "crypto" {
                "js_crypto()".to_string()
            } else if name == "performance" {
                "js_performance()".to_string()
            } else if name == "location" {
                "js_location()".to_string()
            } else if name == "this" && scope.in_class.is_none() {
                "serde_json::Value::Null".to_string()
            } else if name == "arguments" {
                "Vec::<serde_json::Value>::new()".to_string()
            } else if name == "THREE" {
                "js_three()".to_string()
            } else if name == "positionLocal" {
                "tsl_position_local()".to_string()
            } else if let Some(icon_name) = ctx.external_icon_imports.get(name) {
                format!("\"{}\".to_string()", escape_rust_string(icon_name))
            } else if name == "z" {
                "js_zod()".to_string()
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                format!("{shader_const}.to_string()")
            } else if let Some(const_fn) = ctx.const_call_path(name) {
                format!("{const_fn}()")
            } else if let Some(helper_fn) = ctx.helpers.get(name) {
                ctx.helper_call_path(name, helper_fn)
            } else if let Some((comp_path, _)) = ctx.component_paths.get(name) {
                comp_path.clone()
            } else {
                var_ident(name)
            }
        }
        ExprIR::Member { .. } => {
            let emitted = emit_expr(expr, ctx, scope);
            let is_copy = matches!(
                infer_expr_type(expr, ctx, scope),
                Some(TypeIR::Number | TypeIR::Bool | TypeIR::Void | TypeIR::Null)
            );
            if is_copy
                || emitted.ends_with(".clone()")
                || emitted.ends_with(".cloned()")
                || emitted.ends_with(".get()")
                || emitted.ends_with("as f64)")
                || emitted == "std::f64::consts::PI"
            {
                emitted
            } else {
                format!("{emitted}.clone()")
            }
        }
        _ => emit_expr(expr, ctx, scope),
    }
}

/// Emit a Rust expression guaranteed to evaluate to `&str` (works for both `&str` and `impl Into<String>`).
pub fn emit_expr_as_str(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::StringLit(s) => format!("\"{}\"", escape_rust_string(s)),
        ExprIR::Template(parts) => {
            if let Some(plain) = single_literal_template(parts) {
                format!("\"{}\"", escape_rust_string(plain))
            } else {
                format!("{}.as_str()", emit_template(parts, ctx, scope))
            }
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            if let (ExprIR::StringLit(a), ExprIR::StringLit(b)) =
                (consequent.as_ref(), alternate.as_ref())
            {
                format!(
                    "if {} {{ \"{}\" }} else {{ \"{}\" }}",
                    emit_bool_expr(test, ctx, scope),
                    escape_rust_string(a),
                    escape_rust_string(b),
                )
            } else {
                format!("({}).as_str()", emit_expr(expr, ctx, scope))
            }
        }
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                let expr_ref = if binding.kind == VarKind::ClosureMutLocal {
                    format!("{}.get()", binding.rust_name)
                } else {
                    binding.rust_name.clone()
                };
                match &binding.ty {
                    Some(TypeIR::String) => format!("{expr_ref}.as_str()"),
                    Some(TypeIR::Option(inner))
                        if matches!(ctx.resolve_alias(inner), TypeIR::String) =>
                    {
                        format!("{expr_ref}.as_deref().unwrap_or(\"\")")
                    }
                    Some(TypeIR::Option(inner))
                        if is_json_type(inner, ctx) =>
                    {
                        format!(
                            "&{expr_ref}.as_ref().map(|__v| js_as_string(__v)).unwrap_or_default()"
                        )
                    }
                    Some(TypeIR::Option(_)) => {
                        format!(
                            "{expr_ref}.as_ref().map(|__v| format!(\"{{__v}}\")).unwrap_or_default().as_str()"
                        )
                    }
                    Some(TypeIR::JsonValue | TypeIR::Any) => {
                        format!("(&js_as_string(&{expr_ref}))")
                    }
                    _ => format!("format!(\"{{}}\", {expr_ref}).as_str()"),
                }
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                shader_const.clone()
            } else {
                format!("{}.as_str()", emit_expr(expr, ctx, scope))
            }
        }
        ExprIR::NumberLit(_) | ExprIR::BoolLit(_) => {
            format!(
                "format!(\"{{}}\", {}).as_str()",
                emit_expr(expr, ctx, scope)
            )
        }
        _ => match infer_expr_type(expr, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()) {
            Some(TypeIR::String) => format!("({}).as_str()", emit_expr(expr, ctx, scope)),
            Some(TypeIR::Option(inner)) if matches!(ctx.resolve_alias(&inner), TypeIR::String) => {
                format!("({}).as_deref().unwrap_or(\"\")", emit_expr(expr, ctx, scope))
            }
            Some(TypeIR::Option(ref inner)) if is_json_type(inner, ctx) => format!(
                "(&({}).as_ref().map(|__v| js_as_string(__v)).unwrap_or_default())",
                emit_expr(expr, ctx, scope)
            ),
            Some(TypeIR::Option(_)) => format!(
                "(&({}).as_ref().map(|__v| format!(\"{{}}\", __v)).unwrap_or_default())",
                emit_expr(expr, ctx, scope)
            ),
            Some(TypeIR::JsonValue | TypeIR::Any) => {
                format!("(&js_as_string(&({})))", emit_expr(expr, ctx, scope))
            }
            _ => format!(
                "format!(\"{{}}\", {}).as_str()",
                emit_expr(expr, ctx, scope)
            ),
        },
    }
}

fn is_non_option_dom_element(ty: &TypeIR) -> bool {
    matches!(
        ty,
        TypeIR::Named(n)
            if matches!(
                n.as_str(),
                "HTMLElement"
                    | "HTMLCanvasElement"
                    | "HTMLAudioElement"
                    | "HTMLInputElement"
                    | "HTMLImageElement"
                    | "Element"
                    | "Node"
                    | "EventTarget"
                    | "WebGL2RenderingContext"
                    | "WebGLRenderingContext"
                    | "CanvasRenderingContext2D"
            )
    )
}

/// Emit a Rust expression in boolean context (converting JS truthiness for String/Option/Number/Value).
pub fn emit_bool_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    if matches!(expr, ExprIR::NullLit) {
        return "false".to_string();
    }
    match expr {
        ExprIR::Unary {
            op: UnaryOp::Not,
            operand,
        } => {
            if matches!(operand.as_ref(), ExprIR::NullLit) {
                return "true".to_string();
            }
            if is_builtin_method_feature_check(operand, ctx, scope) {
                return "false".to_string();
            }
            let op_ty = infer_expr_type(operand, ctx, scope)
                .map(|t| ctx.resolve_alias(&t).clone());
            if matches!(op_ty, Some(TypeIR::Void | TypeIR::Null)) {
                return "true".to_string();
            }
            if is_option_expr(operand, ctx, scope) {
                format!("{}.is_none()", operand_wrap(&emit_expr(operand, ctx, scope)))
            } else if matches!(op_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                format!("!js_value_truthy(&{})", operand_wrap(&emit_expr(operand, ctx, scope)))
            } else if op_ty.as_ref().is_some_and(is_non_option_dom_element) {
                "false".to_string()
            } else if matches!(op_ty, Some(TypeIR::String)) {
                format!("{}.is_empty()", operand_wrap(&emit_expr(operand, ctx, scope)))
            } else if matches!(op_ty, Some(TypeIR::Number)) {
                format!("(({}) == 0.0_f64)", emit_expr(operand, ctx, scope))
            } else if matches!(
                op_ty,
                Some(
                    TypeIR::Bool
                )
            ) {
                format!("!{}", wrap_if_needed(operand, ctx, scope))
            } else if matches!(
                op_ty,
                Some(
                    TypeIR::Array(_)
                        | TypeIR::Map(_, _)
                        | TypeIR::Tuple(_)
                        | TypeIR::InlineStruct(_)
                        | TypeIR::Named(_)
                        | TypeIR::Callback { .. }
                )
            ) {
                let code = emit_expr(operand, ctx, scope);
                if matches!(
                    operand.as_ref(),
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. }
                ) {
                    format!("{{ let _ = {code}; false }}")
                } else {
                    "false".to_string()
                }
            } else {
                format!(
                    "!rusty_runtime::js_web::js_to_bool(&({}))",
                    emit_expr(operand, ctx, scope)
                )
            }
        }
        ExprIR::Binary {
            op: BinaryOp::And,
            left,
            right,
        } => format!(
            "({} && {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        ExprIR::Binary {
            op: BinaryOp::Or,
            left,
            right,
        } => format!(
            "({} || {})",
            emit_bool_expr(left, ctx, scope),
            emit_bool_expr(right, ctx, scope)
        ),
        _ => {
            if is_builtin_method_feature_check(expr, ctx, scope) {
                return "true".to_string();
            }
            let e_ty = infer_expr_type(expr, ctx, scope)
                .map(|t| ctx.resolve_alias(&t).clone());
            if matches!(e_ty, Some(TypeIR::Void | TypeIR::Null)) {
                let code = emit_expr(expr, ctx, scope);
                return format!("{{ let _ = {code}; false }}");
            }
            if is_option_expr(expr, ctx, scope) {
                format!("{}.is_some()", operand_wrap(&emit_expr(expr, ctx, scope)))
            } else if matches!(e_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                format!("js_value_truthy(&{})", operand_wrap(&emit_expr(expr, ctx, scope)))
            } else if e_ty.as_ref().is_some_and(is_non_option_dom_element) {
                "true".to_string()
            } else if matches!(e_ty, Some(TypeIR::String)) {
                format!("!{}.is_empty()", operand_wrap(&emit_expr(expr, ctx, scope)))
            } else if matches!(e_ty, Some(TypeIR::Number)) {
                format!("(({}) != 0.0_f64)", emit_expr(expr, ctx, scope))
            } else if matches!(e_ty, Some(TypeIR::Bool)) {
                emit_expr(expr, ctx, scope)
            } else if matches!(
                e_ty,
                Some(
                    TypeIR::Array(_)
                        | TypeIR::Map(_, _)
                        | TypeIR::Tuple(_)
                        | TypeIR::InlineStruct(_)
                        | TypeIR::Named(_)
                        | TypeIR::Callback { .. }
                )
            ) {
                let code = emit_expr(expr, ctx, scope);
                if matches!(
                    expr,
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. }
                ) {
                    format!("{{ let _ = {code}; true }}")
                } else {
                    "true".to_string()
                }
            } else {
                format!(
                    "rusty_runtime::js_web::js_to_bool(&({}))",
                    emit_expr(expr, ctx, scope)
                )
            }
        }
    }
}

fn is_builtin_method_feature_check(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    let ExprIR::Member { object, property } = expr else {
        return false;
    };
    let obj_ty = match infer_expr_type(object, ctx, scope) {
        Some(TypeIR::Option(inner)) => Some(*inner),
        other => other,
    };
    match (obj_ty, property.as_str()) {
        (Some(TypeIR::Named(n)), "getUserMedia") if n == "MediaDevices" => true,
        (Some(TypeIR::Named(n)), "randomUUID") if n == "JsCrypto" => true,
        (Some(TypeIR::Named(n)), "createObjectURL" | "revokeObjectURL") if n == "JsUrl" => true,
        _ => false,
    }
}

fn wrap_if_needed(operand: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match operand {
        ExprIR::Binary { .. } | ExprIR::Conditional { .. } => {
            format!("({})", emit_bool_expr(operand, ctx, scope))
        }
        _ => emit_expr(operand, ctx, scope),
    }
}

/// Emit any [`ExprIR`] as valid Rust expression syntax.
pub fn emit_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::StringLit(s) => format!("\"{}\".to_string()", escape_rust_string(s)),
        ExprIR::NumberLit(n) => format_f64(*n),
        ExprIR::BoolLit(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        ExprIR::NullLit => {
            let exp_r = scope.expected_type.as_ref().map(|t| ctx.resolve_alias(t));
            if matches!(exp_r, Some(TypeIR::JsonValue | TypeIR::Any)) {
                "serde_json::Value::Null".to_string()
            } else if matches!(exp_r, Some(TypeIR::Void | TypeIR::Null)) {
                "()".to_string()
            } else {
                "None".to_string()
            }
        }
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                if binding.kind == VarKind::ClosureMutLocal {
                    format!("{}.get()", binding.rust_name)
                } else {
                    binding.rust_name.clone()
                }
            } else if name == "this" && scope.in_class.is_some() {
                scope.self_ident().to_string()
            } else if name == "this" {
                "serde_json::Value::Null".to_string()
            } else if name == "arguments" {
                "Vec::<serde_json::Value>::new()".to_string()
            } else if name == "THREE" {
                "js_three()".to_string()
            } else if name == "positionLocal" {
                "tsl_position_local()".to_string()
            } else if let Some(icon_name) = ctx.external_icon_imports.get(name) {
                format!("\"{}\".to_string()", escape_rust_string(icon_name))
            } else if name == "Infinity" {
                "f64::INFINITY".to_string()
            } else if name == "NaN" {
                "f64::NAN".to_string()
            } else if name == "window" || name == "globalThis" || name == "self" {
                "js_window()".to_string()
            } else if name == "innerWidth" {
                "js_window().inner_width".to_string()
            } else if name == "innerHeight" {
                "js_window().inner_height".to_string()
            } else if name == "devicePixelRatio" {
                "js_window().device_pixel_ratio".to_string()
            } else if name == "console" {
                "serde_json::Value::Null".to_string()
            } else if name == "CSS" {
                "js_css()".to_string()
            } else if name == "WebAssembly" {
                "js_web_assembly()".to_string()
            } else if name == "navigator" {
                "js_navigator()".to_string()
            } else if name == "document" {
                "js_document()".to_string()
            } else if name == "Intl" {
                "js_intl()".to_string()
            } else if name == "URL" {
                "js_url()".to_string()
            } else if name == "crypto" {
                "js_crypto()".to_string()
            } else if name == "performance" {
                "js_performance()".to_string()
            } else if name == "location" {
                "js_location()".to_string()
            } else if name == "z" {
                "js_zod()".to_string()
            } else if let Some(shader_const) = ctx.shaders.get(name) {
                format!("{shader_const}.to_string()")
            } else if let Some(const_fn) = ctx.const_call_path(name) {
                format!("{const_fn}()")
            } else if let Some(helper_fn) = ctx.helpers.get(name) {
                ctx.helper_call_path(name, helper_fn)
            } else if let Some((comp_path, _)) = ctx.component_paths.get(name) {
                comp_path.clone()
            } else {
                var_ident(name)
            }
        }
        ExprIR::Member { object, property } => {
            if property == "value"
                && let Some(code) = try_emit_next_value_member(object, ctx, scope)
            {
                code
            } else {
                emit_member(object, property, ctx, scope)
            }
        }
        ExprIR::Index { object, index } => {
            let raw_obj = emit_expr(object, ctx, scope);
            let obj_ty = infer_expr_type(object, ctx, scope);
            let (obj, unwrapped_ty) = match obj_ty {
                Some(TypeIR::Option(inner)) => {
                    (format!("{raw_obj}.as_ref().unwrap()"), Some(*inner))
                }
                other => {
                    let o = if matches!(object.as_ref(), ExprIR::Conditional { .. }) {
                        format!("({raw_obj})")
                    } else {
                        raw_obj
                    };
                    (o, other)
                }
            };
            if let Some(TypeIR::Tuple(_)) = unwrapped_ty
                && let ExprIR::NumberLit(n) = index.as_ref()
            {
                return format!("{obj}.{}.clone()", *n as usize);
            }
            let idx = emit_expr(index, ctx, scope);
            let resolved_unwrapped = unwrapped_ty
                .as_ref()
                .map(|t| ctx.resolve_alias(t).clone());
            if let Some(TypeIR::Map(ref k_ty, _)) = resolved_unwrapped {
                if is_option_expr(index, ctx, scope)
                    && matches!(
                        ctx.resolve_alias(k_ty),
                        TypeIR::String | TypeIR::Any | TypeIR::JsonValue
                    )
                {
                    format!(
                        "{obj}.get({idx}.as_deref().unwrap_or(\"\")).cloned().unwrap_or_default()"
                    )
                } else {
                    let key_code = emit_map_key(index, k_ty, ctx, scope);
                    format!("{obj}.get(&{key_code}).cloned().unwrap_or_default()")
                }
            } else if matches!(resolved_unwrapped, Some(TypeIR::JsonValue | TypeIR::Any))
                || (resolved_unwrapped.is_none()
                    && !matches!(infer_expr_type(index, ctx, scope), Some(TypeIR::Number)))
            {
                format!("js_index_value(&{obj}, &{idx})")
            } else if let Some(TypeIR::Named(ref sname)) = resolved_unwrapped {
                // Struct-typed object indexed with a string key: map onto the field when the
                // name matches, otherwise fall back to the serde bridge.
                if let ExprIR::StringLit(key) = index.as_ref()
                    && let Some(f) = ctx.lookup_struct_field(sname, key)
                {
                    return format!("{obj}.{}", f.rust_name);
                }
                format!(
                    "js_index_value(&serde_json::to_value(&{obj}).unwrap_or(serde_json::Value::Null), &{idx})"
                )
            } else if let Some(TypeIR::InlineStruct(ref fields)) = resolved_unwrapped {
                // Same treatment for inline/alias struct types (`type Job = { .. }`).
                let sname = inline_struct_name(fields);
                if let ExprIR::StringLit(key) = index.as_ref()
                    && let Some(f) = ctx.lookup_struct_field(&sname, key)
                {
                    return format!("{obj}.{}", f.rust_name);
                }
                format!(
                    "js_index_value(&serde_json::to_value(&{obj}).unwrap_or(serde_json::Value::Null), &{idx})"
                )
            } else {
                format!("{obj}[{} as usize].clone()", emit_num_operand(index, ctx, scope))
            }
        }
        ExprIR::Binary { op, left, right } => emit_binary(*op, left, right, ctx, scope),
        ExprIR::Unary { op, operand } => match op {
            UnaryOp::Not => emit_bool_expr(expr, ctx, scope),
            UnaryOp::Neg => {
                let op_ty = infer_expr_type(operand, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone());
                let code = emit_expr(operand, ctx, scope);
                if matches!(op_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!("(-js_as_f64(&{code}))")
                } else if is_option_expr(operand, ctx, scope) {
                    format!("(-{code}.unwrap_or(0.0_f64))")
                } else {
                    format!("(-{code})")
                }
            }
            UnaryOp::Plus => emit_num_operand(operand, ctx, scope),
            UnaryOp::BitNot => format!(
                "(!({} as i64) as f64)",
                emit_num_operand(operand, ctx, scope)
            ),
            UnaryOp::TypeOf => match operand.as_ref() {
                ExprIR::Ident(name)
                    if scope.get(name).is_none()
                        && !ctx.constants.contains_key(name)
                        && !ctx.helpers.contains_key(name)
                        && matches!(
                            name.as_str(),
                            "Math"
                                | "JSON"
                                | "console"
                                | "window"
                                | "document"
                                | "navigator"
                                | "performance"
                                | "crypto"
                                | "Intl"
                                | "CSS"
                                | "WebAssembly"
                                | "localStorage"
                                | "sessionStorage"
                                | "location"
                        ) =>
                {
                    "\"object\".to_string()".to_string()
                }
                ExprIR::Ident(name)
                    if scope.get(name).is_none()
                        && !ctx.constants.contains_key(name)
                        && !ctx.helpers.contains_key(name)
                        && matches!(
                            name.as_str(),
                            "Path2D"
                                | "createImageBitmap"
                                | "AbortSignal"
                                | "AbortController"
                                | "Float32Array"
                                | "Uint8Array"
                                | "Int32Array"
                                | "Uint16Array"
                                | "Int16Array"
                                | "Uint32Array"
                                | "Int8Array"
                                | "Uint8ClampedArray"
                                | "Float64Array"
                                | "ArrayBuffer"
                                | "DataView"
                                | "Promise"
                                | "Map"
                                | "Set"
                                | "WeakMap"
                                | "WeakSet"
                                | "URL"
                                | "URLSearchParams"
                                | "TextEncoder"
                                | "TextDecoder"
                                | "BroadcastChannel"
                                | "WebSocket"
                                | "Worker"
                                | "OffscreenCanvas"
                                | "ImageData"
                                | "ResizeObserver"
                                | "IntersectionObserver"
                                | "MutationObserver"
                                | "PerformanceObserver"
                                | "Request"
                                | "Response"
                                | "Headers"
                                | "Blob"
                                | "File"
                                | "FormData"
                                | "ReadableStream"
                                | "WritableStream"
                                | "TransformStream"
                                | "fetch"
                                | "structuredClone"
                                | "queueMicrotask"
                                | "requestAnimationFrame"
                                | "cancelAnimationFrame"
                                | "AudioContext"
                                | "matchMedia"
                        ) =>
                {
                    "\"function\".to_string()".to_string()
                }
                ExprIR::Member { object, property }
                    if matches!(object.as_ref(), ExprIR::Ident(n) if n == "crypto")
                        && property == "randomUUID" =>
                {
                    "\"function\".to_string()".to_string()
                }
                _ => format!("js_typeof(&{})", emit_expr(operand, ctx, scope)),
            },
        },
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let cons_ty_raw = infer_expr_type(consequent, ctx, scope);
            let alt_ty_raw = infer_expr_type(alternate, ctx, scope);
            let tt = unified_value_type(
                &cons_ty_raw,
                &alt_ty_raw,
                matches!(consequent.as_ref(), ExprIR::NullLit),
                matches!(alternate.as_ref(), ExprIR::NullLit),
                scope.expected_type.as_ref(),
                ctx,
            );
            if let Some(ref target) = tt {
                let b_scope = scope.with_expected_type(Some(target.clone()));
                let cons_raw = emit_expr_owned(consequent, ctx, &b_scope);
                let alt_raw = emit_expr_owned(alternate, ctx, &b_scope);
                let cons = coerce_emitted_to_expected(consequent, cons_raw, target, ctx, &b_scope);
                let alt = coerce_emitted_to_expected(alternate, alt_raw, target, ctx, &b_scope);
                format!("if {cond} {{ {cons} }} else {{ {alt} }}")
            } else {
                let cons = emit_expr_owned(consequent, ctx, scope);
                let alt = emit_expr_owned(alternate, ctx, scope);
                format!("if {cond} {{ {cons} }} else {{ {alt} }}")
            }
        }
        ExprIR::Template(parts) => emit_template(parts, ctx, scope),
        ExprIR::ArrayLit(items) => emit_array_lit(items, ctx, scope),
        ExprIR::ObjectLit {
            type_hint,
            spread,
            extra_spreads,
            fields,
            computed_fields,
        } => emit_object_lit(
            type_hint.as_deref(),
            spread.as_deref(),
            extra_spreads,
            fields,
            computed_fields,
            ctx,
            scope,
        ),
        ExprIR::Call { callee, args } => emit_call(callee, args, ctx, scope),
        ExprIR::New { callee, args } => emit_new(callee, args, ctx, scope),
        ExprIR::Spread(inner) => emit_expr(inner, ctx, scope),
        ExprIR::InstanceOf { expr, class_name } => emit_instance_of(expr, class_name, ctx, scope),
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => emit_method_call(receiver, method, args, ctx, scope),
        ExprIR::OptionalChain { object, op } => emit_optional_chain(object, op, ctx, scope),
        ExprIR::ArrowFn {
            params,
            body,
            is_async,
        } => {
            if !*is_async
                && let Some(ref exp) = scope.expected_type
                && let TypeIR::Callback { params: cb_params, ret } = ctx.resolve_alias(exp)
            {
                emit_callback_wrapper_for_arrow(expr, cb_params, Some(ret.as_ref()), ctx, scope)
            } else {
                emit_arrow_fn(params, body, *is_async, ctx, scope)
            }
        }
        ExprIR::Await(inner) => {
            if !scope.in_async {
                if let ExprIR::OptionalChain { object, op } = inner.as_ref() {
                    emit_optional_chain_inner(object, op, false, ctx, scope)
                } else {
                    emit_expr(inner, ctx, scope)
                }
            } else if matches!(inner.as_ref(), ExprIR::Fetch { .. }) {
                if scope.in_try_block {
                    format!("{}.await?", emit_expr(inner, ctx, scope))
                } else {
                    format!("{}.await", emit_expr(inner, ctx, scope))
                }
            } else if let ExprIR::OptionalChain { object, op } = inner.as_ref() {
                emit_optional_chain_inner(object, op, true, ctx, scope)
            } else if !should_emit_await(inner, ctx, scope) {
                emit_expr_owned(inner, ctx, scope)
            } else {
                format!("{}.await", emit_expr(inner, ctx, scope))
            }
        }
        ExprIR::Fetch {
            url,
            method,
            headers,
            body,
        } => {
            let url_str = emit_expr_as_str(url, ctx, scope);
            let is_simple_get = method
                .as_deref()
                .map(|m| m.eq_ignore_ascii_case("GET"))
                .unwrap_or(true)
                && headers.is_none()
                && body.is_none();
            if is_simple_get {
                format!("fetch({url_str})")
            } else {
                let method_str = method.as_deref().unwrap_or("GET").to_ascii_uppercase();
                let headers_expr = headers
                    .as_deref()
                    .map(|h| emit_fetch_headers(h, ctx, scope))
                    .unwrap_or_else(|| "HashMap::new()".to_string());
                let body_expr = body
                    .as_deref()
                    .map(|b| format!("Some({})", emit_expr_owned(b, ctx, scope)))
                    .unwrap_or_else(|| "None".to_string());
                format!(
                    "fetch_with({url_str}, FetchOptions {{ method: \"{method_str}\".to_string(), headers: {headers_expr}, body: {body_expr} }})"
                )
            }
        }
        ExprIR::EventTargetValue => scope
            .event_value_var
            .as_ref()
            .map(|v| format!("{v}.clone()"))
            .unwrap_or_else(|| "String::new()".to_string()),
        ExprIR::EventTargetChecked => scope
            .event_checked_var
            .clone()
            .unwrap_or_else(|| "false".to_string()),
        ExprIR::EventKey => scope
            .event_key_var
            .as_ref()
            .or(scope.event_value_var.as_ref())
            .map(|v| format!("{v}.clone()"))
            .unwrap_or_else(|| "String::new()".to_string()),
        ExprIR::StopPropagation => "/* stopPropagation */ ()".to_string(),
        ExprIR::Jsx(view) => emit_view(view, ctx, scope, 0),
        ExprIR::NativeRust(code) => code.clone(),
        ExprIR::RegExpLit { pattern, flags } => format!(
            "JsRegExp::new(\"{}\", \"{}\")",
            escape_rust_string(pattern),
            escape_rust_string(flags)
        ),
        ExprIR::Update { target, op, prefix } => emit_update_expr(target, *op, *prefix, ctx, scope),
        ExprIR::Delete(inner) => emit_delete_expr(inner, ctx, scope),
        ExprIR::ImportMeta => "js_import_meta()".to_string(),
        ExprIR::Assign { target, op, value } => emit_assign_expr(target, *op, value, ctx, scope),
        ExprIR::SuperCall(_) => "()".to_string(),
        ExprIR::SuperMember(prop) => {
            if let Some(cls_name) = &scope.in_class
                && let Some(parent_name) = ctx
                    .class_super
                    .get(cls_name)
                    .or_else(|| ctx.class_super.get(&type_ident(cls_name)))
            {
                let self_id = scope.self_ident();
                if ctx.class_names.contains(parent_name)
                    || ctx.class_names.contains(&type_ident(parent_name))
                {
                    if let Some((f, rel_depth)) =
                        ctx.lookup_class_field_with_depth(parent_name, prop)
                    {
                        return emit_class_field_chain_read(
                            self_id,
                            parent_name,
                            rel_depth + 1,
                            &f.rust_name,
                            ctx,
                        );
                    }
                    let rust_field = var_ident(prop);
                    return emit_class_field_chain_read(self_id, parent_name, 1, &rust_field, ctx);
                }
                let rust_field = ctx
                    .lookup_struct_field(parent_name, prop)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(prop));
                return format!("{self_id}.inner.lock().unwrap().base.{rust_field}.clone()");
            }
            "()".to_string()
        }
        ExprIR::Unsupported { source, .. } => {
            format!(
                "unsupported_browser_api(\"{}\")",
                escape_rust_string(source)
            )
        }
    }
}

fn emit_class_field_chain_read(
    root_expr: &str,
    root_class: &str,
    depth: usize,
    rust_field: &str,
    ctx: &CodegenCtx,
) -> String {
    if depth == 0 {
        return format!(
            "{{ let __v = {root_expr}.inner.lock().unwrap().{rust_field}.clone(); __v }}"
        );
    }
    let mut parts = Vec::new();
    let mut prev = root_expr.to_string();
    let mut cur_class = root_class;
    for i in 0..depth {
        let next_class = ctx
            .class_super
            .get(cur_class)
            .or_else(|| ctx.class_super.get(&type_ident(cur_class)))
            .map(String::as_str);
        let is_user_next = next_class.is_some_and(|nc| {
            ctx.class_names.contains(nc) || ctx.class_names.contains(&type_ident(nc))
        });
        if i + 1 == depth && !is_user_next {
            parts.push(format!(
                "let __v = {prev}.inner.lock().unwrap().base.{rust_field}.clone(); __v"
            ));
            return format!("{{ {} }}", parts.join(" "));
        }
        let bname = format!("__b{i}");
        parts.push(format!(
            "let {bname} = {prev}.inner.lock().unwrap().base.clone();"
        ));
        prev = bname;
        if let Some(nc) = next_class {
            cur_class = nc;
        } else {
            break;
        }
    }
    parts.push(format!(
        "let __v = {prev}.inner.lock().unwrap().{rust_field}.clone(); __v"
    ));
    format!("{{ {} }}", parts.join(" "))
}

fn emit_class_field_chain_guard(
    self_id: &str,
    cls_name: &str,
    depth: usize,
    ctx: &CodegenCtx,
) -> (Vec<String>, String, bool) {
    if depth == 0 {
        return (Vec::new(), format!("{self_id}.inner.lock().unwrap()"), true);
    }
    let mut setup = Vec::new();
    let mut prev = self_id.to_string();
    let mut cur_class = cls_name;
    for i in 0..depth {
        let next_class = ctx
            .class_super
            .get(cur_class)
            .or_else(|| ctx.class_super.get(&type_ident(cur_class)))
            .map(String::as_str);
        let is_user_next = next_class.is_some_and(|nc| {
            ctx.class_names.contains(nc) || ctx.class_names.contains(&type_ident(nc))
        });
        if i + 1 == depth && !is_user_next {
            return (setup, format!("{prev}.inner.lock().unwrap().base"), false);
        }
        let bname = format!("__b{i}");
        setup.push(format!(
            "let {bname} = {prev}.inner.lock().unwrap().base.clone();"
        ));
        prev = bname;
        if let Some(nc) = next_class {
            cur_class = nc;
        } else {
            break;
        }
    }
    (setup, format!("{prev}.inner.lock().unwrap()"), true)
}

fn emit_update_expr(
    target: &ExprIR,
    op: UpdateOp,
    prefix: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let assign_op = match op {
        UpdateOp::Inc => "+=",
        UpdateOp::Dec => "-=",
    };
    if let ExprIR::Member { object, property } = target
        && property == "current"
        && is_ref_handle_expr(object, ctx, scope)
    {
        let ref_inner_ty = if let ExprIR::Ident(name) = object.as_ref()
            && let Some(binding) = scope.get(name)
            && binding.kind == VarKind::Ref
        {
            binding.ty.clone().unwrap_or(TypeIR::Number)
        } else {
            match infer_expr_type(object, ctx, scope).as_ref() {
                Some(t) => ref_handle_inner_ir_type(ctx, t),
                None => TypeIR::Number,
            }
        };
        if matches!(ctx.resolve_alias(&ref_inner_ty), TypeIR::Number) {
            let ref_code = emit_expr(object, ctx, scope);
            return if prefix {
                format!("{{ let __r = {ref_code}; __r.update(|__v| *__v {assign_op} 1.0_f64); __r.get() }}")
            } else {
                format!("{{ let __r = {ref_code}; let __prev = __r.get(); __r.update(|__v| *__v {assign_op} 1.0_f64); __prev }}")
            };
        }
    }
    match target {
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name)
                && binding.kind == VarKind::ClosureMutLocal
            {
                let r = &binding.rust_name;
                return if prefix {
                    format!("{{ {r}.update(|__v| *__v {assign_op} 1.0_f64); {r}.get() }}")
                } else {
                    format!(
                        "{{ let __prev = {r}.get(); {r}.update(|__v| *__v {assign_op} 1.0_f64); __prev }}"
                    )
                };
            }
            if scope.get(name).is_none()
                && let Some(cell_name) = ctx.mutable_consts.get(name)
            {
                return if prefix {
                    format!(
                        "{{ {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g {assign_op} 1.0_f64; *__g }}) }}"
                    )
                } else {
                    format!(
                        "{{ {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); let __prev = *__g; *__g {assign_op} 1.0_f64; __prev }}) }}"
                    )
                };
            }
            let var = scope
                .get(name)
                .map(|b| b.rust_name.clone())
                .unwrap_or_else(|| var_ident(name));
            if prefix {
                format!("{{ {var} {assign_op} 1.0_f64; {var} }}")
            } else {
                format!("{{ let __prev = {var}; {var} {assign_op} 1.0_f64; __prev }}")
            }
        }
        ExprIR::Member { object, property }
            if matches!(object.as_ref(), ExprIR::Ident(n) if n == "this")
                && scope.in_class.is_some() =>
        {
            let cls_name = scope.in_class.as_deref().unwrap_or("");
            let self_id = scope.self_ident();
            let (rust_field, depth) = ctx
                .lookup_class_field_with_depth(cls_name, property)
                .map(|(f, d)| (f.rust_name.clone(), d))
                .unwrap_or_else(|| (var_ident(property), 0));
            let (setup, guard_expr, _) =
                emit_class_field_chain_guard(self_id, cls_name, depth, ctx);
            let setup_str = if setup.is_empty() {
                String::new()
            } else {
                format!("{} ", setup.join(" "))
            };
            if prefix {
                format!(
                    "{{ {setup_str}let mut __g = {guard_expr}; __g.{rust_field} {assign_op} 1.0_f64; __g.{rust_field} }}"
                )
            } else {
                format!(
                    "{{ {setup_str}let mut __g = {guard_expr}; let __prev = __g.{rust_field}; __g.{rust_field} {assign_op} 1.0_f64; __prev }}"
                )
            }
        }
        ExprIR::Index { object, index } => {
            if let Some(root_name) = expr_root_ident(object)
                && scope.get(root_name).is_none()
            {
                let obj_ty =
                    infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
                    let place_obj = emit_place_with_root(object, "(*__g)", ctx, scope);
                    if let Some(TypeIR::Map(ref k_ty, _)) = obj_ty {
                        let key = emit_map_key(index, k_ty, ctx, scope);
                        return if prefix {
                            format!(
                                "{{ let __k = {key}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); let __e = {place_obj}.entry(__k).or_default(); *__e {assign_op} 1.0_f64; *__e }}) }}"
                            )
                        } else {
                            format!(
                                "{{ let __k = {key}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); let __e = {place_obj}.entry(__k).or_default(); let __prev = *__e; *__e {assign_op} 1.0_f64; __prev }}) }}"
                            )
                        };
                    }
                    let idx = emit_expr(index, ctx, scope);
                    return if prefix {
                        format!(
                            "{{ let __idx = ({idx}) as usize; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); {place_obj}[__idx] {assign_op} 1.0_f64; {place_obj}[__idx] }}) }}"
                        )
                    } else {
                        format!(
                            "{{ let __idx = ({idx}) as usize; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); let __prev = {place_obj}[__idx]; {place_obj}[__idx] {assign_op} 1.0_f64; __prev }}) }}"
                        )
                    };
                }
                if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
                    let place_obj = emit_place_with_root(object, "__root", ctx, scope);
                    if let Some(TypeIR::Map(ref k_ty, _)) = obj_ty {
                        let key = emit_map_key(index, k_ty, ctx, scope);
                        return if prefix {
                            format!(
                                "{{ let mut __root = {root_expr}; let __k = {key}; let __e = {place_obj}.entry(__k).or_default(); *__e {assign_op} 1.0_f64; *__e }}"
                            )
                        } else {
                            format!(
                                "{{ let mut __root = {root_expr}; let __k = {key}; let __e = {place_obj}.entry(__k).or_default(); let __prev = *__e; *__e {assign_op} 1.0_f64; __prev }}"
                            )
                        };
                    }
                    let idx = emit_expr(index, ctx, scope);
                    return if prefix {
                        format!(
                            "{{ let mut __root = {root_expr}; let __idx = ({idx}) as usize; {place_obj}[__idx] {assign_op} 1.0_f64; {place_obj}[__idx] }}"
                        )
                    } else {
                        format!(
                            "{{ let mut __root = {root_expr}; let __idx = ({idx}) as usize; let __prev = {place_obj}[__idx]; {place_obj}[__idx] {assign_op} 1.0_f64; __prev }}"
                        )
                    };
                }
            }
            let obj = emit_place_expr(object, ctx, scope);
            let obj_ty =
                infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            if let Some(TypeIR::Map(ref k_ty, _)) = obj_ty {
                let key = emit_map_key(index, k_ty, ctx, scope);
                if prefix {
                    format!(
                        "{{ let __k = {key}; let __e = {obj}.entry(__k).or_default(); *__e {assign_op} 1.0_f64; *__e }}"
                    )
                } else {
                    format!(
                        "{{ let __k = {key}; let __e = {obj}.entry(__k).or_default(); let __prev = *__e; *__e {assign_op} 1.0_f64; __prev }}"
                    )
                }
            } else {
                let idx = emit_expr(index, ctx, scope);
                if prefix {
                    format!(
                        "{{ let __idx = ({idx}) as usize; {obj}[__idx] {assign_op} 1.0_f64; {obj}[__idx] }}"
                    )
                } else {
                    format!(
                        "{{ let __idx = ({idx}) as usize; let __prev = {obj}[__idx]; {obj}[__idx] {assign_op} 1.0_f64; __prev }}"
                    )
                }
            }
        }
        _ => {
            if let Some(root_name) = expr_root_ident(target)
                && scope.get(root_name).is_none()
            {
                if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
                    let place = emit_place_with_root(target, "(*__g)", ctx, scope);
                    return if prefix {
                        format!(
                            "{{ {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); {place} {assign_op} 1.0_f64; {place} }}) }}"
                        )
                    } else {
                        format!(
                            "{{ {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); let __prev = {place}; {place} {assign_op} 1.0_f64; __prev }}) }}"
                        )
                    };
                }
                if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
                    let place = emit_place_with_root(target, "__root", ctx, scope);
                    return if prefix {
                        format!(
                            "{{ let mut __root = {root_expr}; {place} {assign_op} 1.0_f64; {place} }}"
                        )
                    } else {
                        format!(
                            "{{ let mut __root = {root_expr}; let __prev = {place}; {place} {assign_op} 1.0_f64; __prev }}"
                        )
                    };
                }
            }
            let place = emit_place_expr(target, ctx, scope);
            if prefix {
                format!("{{ {place} {assign_op} 1.0_f64; {place} }}")
            } else {
                format!("{{ let __prev = {place}; {place} {assign_op} 1.0_f64; __prev }}")
            }
        }
    }
}

fn emit_delete_expr(inner: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match inner {
        ExprIR::Index { object, index } => {
            let obj_ty =
                infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            let root_unscoped = expr_root_ident(object).filter(|r| scope.get(r).is_none());
            match obj_ty {
                Some(TypeIR::Map(ref k_ty, _)) => {
                    let idx = emit_map_key(index, k_ty, ctx, scope);
                    if let Some(root_name) = root_unscoped {
                        if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
                            let obj = emit_place_with_root(object, "(*__g)", ctx, scope);
                            return format!(
                                "{{ let __k = {idx}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); {obj}.remove(&__k).is_some() }}) }}"
                            );
                        }
                        if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
                            let obj = emit_place_with_root(object, "__root", ctx, scope);
                            return format!(
                                "{{ let mut __root = {root_expr}; let __k = {idx}; {obj}.remove(&__k).is_some() }}"
                            );
                        }
                    }
                    let obj = emit_place_expr(object, ctx, scope);
                    format!("{{ let __k = {idx}; {obj}.remove(&__k).is_some() }}")
                }
                Some(TypeIR::JsonValue | TypeIR::Any) | None => {
                    let idx = emit_expr(index, ctx, scope);
                    if let Some(root_name) = root_unscoped {
                        if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
                            let obj = emit_place_with_root(object, "(*__g)", ctx, scope);
                            return format!(
                                "{{ let __k = format!(\"{{}}\", {idx}); {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); js_delete_json_key(&mut {obj}, &__k) }}) }}"
                            );
                        }
                        if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
                            let obj = emit_place_with_root(object, "__root", ctx, scope);
                            return format!(
                                "{{ let mut __root = {root_expr}; js_delete_json_key(&mut {obj}, &format!(\"{{}}\", {idx})) }}"
                            );
                        }
                    }
                    let obj = emit_place_expr(object, ctx, scope);
                    format!("js_delete_json_key(&mut {obj}, &format!(\"{{}}\", {idx}))")
                }
                _ => {
                    let obj = emit_expr(object, ctx, scope);
                    let idx = emit_expr(index, ctx, scope);
                    format!("{{ let _ = ({obj}, {idx}); true }}")
                }
            }
        }
        ExprIR::Member { object, property } => {
            let obj_ty = infer_expr_type(object, ctx, scope);
            let root_unscoped = expr_root_ident(object).filter(|r| scope.get(r).is_none());
            match obj_ty {
                Some(TypeIR::JsonValue | TypeIR::Any) | None => {
                    let key_lit = escape_rust_string(property);
                    if let Some(root_name) = root_unscoped {
                        if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
                            let obj = emit_place_with_root(object, "(*__g)", ctx, scope);
                            return format!(
                                "{cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); js_delete_json_key(&mut {obj}, \"{key_lit}\") }})"
                            );
                        }
                        if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
                            let obj = emit_place_with_root(object, "__root", ctx, scope);
                            return format!(
                                "{{ let mut __root = {root_expr}; js_delete_json_key(&mut {obj}, \"{key_lit}\") }}"
                            );
                        }
                    }
                    let obj = emit_place_expr(object, ctx, scope);
                    format!("js_delete_json_key(&mut {obj}, \"{key_lit}\")")
                }
                _ => {
                    let obj = emit_expr(object, ctx, scope);
                    format!("{{ let _ = {obj}; true }}")
                }
            }
        }
        _ => format!("{{ let _ = {}; true }}", emit_expr(inner, ctx, scope)),
    }
}

fn emit_assign_expr(
    target: &ExprIR,
    op: AssignOp,
    value: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if op == AssignOp::Assign {
        let target_ty = infer_expr_type(target, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        let assign_scope = scope.with_expected_type(target_ty.clone());
        let rhs_raw = emit_expr_owned(value, ctx, &assign_scope);
        let rhs = match target_ty {
            Some(ref t) => coerce_emitted_to_expected(value, rhs_raw, t, ctx, &assign_scope),
            None => rhs_raw,
        };
        let stmt = emit_assign_stmt_with_rhs(
            target,
            op,
            value,
            &ExprIR::NativeRust("__v.clone()".to_string()),
            ctx,
            scope,
            0,
        );
        return format!("{{ let __v = {rhs}; {} __v }}", stmt.trim());
    }
    let stmt = emit_assign_stmt(target, op, value, ctx, scope, 0);
    let read_back = emit_expr(target, ctx, scope);
    format!("{{ {} {read_back} }}", stmt.trim())
}

fn three_const_name(prop: &str) -> Option<(&'static str, bool)> {
    // Returns (rust_const_name, is_string_const)
    Some(match prop {
        "FrontSide" => ("FRONT_SIDE", false),
        "BackSide" => ("BACK_SIDE", false),
        "DoubleSide" => ("DOUBLE_SIDE", false),
        "NoBlending" => ("NO_BLENDING", false),
        "NormalBlending" => ("NORMAL_BLENDING", false),
        "AdditiveBlending" => ("ADDITIVE_BLENDING", false),
        "SubtractiveBlending" => ("SUBTRACTIVE_BLENDING", false),
        "MultiplyBlending" => ("MULTIPLY_BLENDING", false),
        "NearestFilter" => ("NEAREST_FILTER", false),
        "LinearFilter" => ("LINEAR_FILTER", false),
        "LinearMipmapLinearFilter" => ("LINEAR_MIPMAP_LINEAR_FILTER", false),
        "RepeatWrapping" => ("REPEAT_WRAPPING", false),
        "ClampToEdgeWrapping" => ("CLAMP_TO_EDGE_WRAPPING", false),
        "MirroredRepeatWrapping" => ("MIRRORED_REPEAT_WRAPPING", false),
        "RGBAFormat" => ("RGBA_FORMAT", false),
        "RGBFormat" => ("RGB_FORMAT", false),
        "RedFormat" => ("RED_FORMAT", false),
        "RGFormat" => ("RG_FORMAT", false),
        "DepthFormat" => ("DEPTH_FORMAT", false),
        "UnsignedByteType" => ("UNSIGNED_BYTE_TYPE", false),
        "UnsignedShortType" => ("UNSIGNED_SHORT_TYPE", false),
        "UnsignedIntType" => ("UNSIGNED_INT_TYPE", false),
        "FloatType" => ("FLOAT_TYPE", false),
        "HalfFloatType" => ("HALF_FLOAT_TYPE", false),
        "NoColorSpace" => ("NO_COLOR_SPACE", true),
        "SRGBColorSpace" => ("SRGB_COLOR_SPACE", true),
        "LinearSRGBColorSpace" => ("LINEAR_SRGB_COLOR_SPACE", true),
        "NoToneMapping" => ("NO_TONE_MAPPING", false),
        "LinearToneMapping" => ("LINEAR_TONE_MAPPING", false),
        "ReinhardToneMapping" => ("REINHARD_TONE_MAPPING", false),
        "CineonToneMapping" => ("CINEON_TONE_MAPPING", false),
        "ACESFilmicToneMapping" => ("ACES_FILMIC_TONE_MAPPING", false),
        _ => return None,
    })
}

fn is_upper_snake_const(prop: &str) -> bool {
    prop.len() > 1
        && prop
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && prop.chars().any(|c| c.is_ascii_uppercase())
}

fn is_map_type(ctx: &CodegenCtx, ty: &TypeIR) -> bool {
    match ctx.resolve_alias(ty) {
        TypeIR::Map(_, _) => true,
        TypeIR::Named(n) => {
            let s = n.strip_prefix("React.").unwrap_or(n.as_str());
            matches!(s, "Map" | "ReadonlyMap" | "WeakMap") || s.starts_with("HashMap<")
        }
        _ => false,
    }
}

fn is_ref_handle_ir_type(ctx: &CodegenCtx, ty: &TypeIR) -> bool {
    match ctx.resolve_alias(ty) {
        TypeIR::Option(inner) => is_ref_handle_ir_type(ctx, inner),
        TypeIR::Named(n) => {
            let s = n.strip_prefix("React.").unwrap_or(n.as_str());
            s == "RefHandle"
                || s.starts_with("RefHandle<")
                || matches!(
                    s,
                    "RefObject" | "MutableRefObject" | "ForwardedRef" | "LegacyRef" | "Ref"
                )
        }
        _ => false,
    }
}

fn parse_rust_type_str_inner(s: &str) -> TypeIR {
    let t = s.trim();
    if let Some(rest) = t.strip_prefix("Option<")
        && let Some(inner) = rest.strip_suffix('>')
    {
        return TypeIR::Option(Box::new(parse_rust_type_str_inner(inner)));
    }
    match t {
        "serde_json::Value" | "Value" => TypeIR::JsonValue,
        "f64" | "f32" | "usize" | "u64" | "i64" | "u32" | "i32" => TypeIR::Number,
        "bool" => TypeIR::Bool,
        "String" | "std::string::String" => TypeIR::String,
        _ => {
            let last = t.rsplit("::").next().unwrap_or(t);
            if !last.contains('<') && !last.contains('(') && !last.is_empty() {
                TypeIR::Named(last.to_string())
            } else {
                TypeIR::JsonValue
            }
        }
    }
}

fn ref_handle_inner_ir_type(ctx: &CodegenCtx, ty: &TypeIR) -> TypeIR {
    match ctx.resolve_alias(ty) {
        TypeIR::Option(inner) => ref_handle_inner_ir_type(ctx, inner),
        TypeIR::Named(n) => {
            let s = n.strip_prefix("React.").unwrap_or(n.as_str());
            if let Some(rest) = s.strip_prefix("RefHandle<")
                && let Some(inner) = rest.strip_suffix('>')
            {
                parse_rust_type_str_inner(inner)
            } else {
                TypeIR::JsonValue
            }
        }
        _ => TypeIR::JsonValue,
    }
}

fn is_ref_handle_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    if let ExprIR::Ident(name) = expr
        && let Some(binding) = scope.get(name)
    {
        if binding.kind == VarKind::ClosureMutLocal {
            return false;
        }
        if binding.kind == VarKind::Ref {
            return true;
        }
    }
    infer_expr_type(expr, ctx, scope).is_some_and(|t| is_ref_handle_ir_type(ctx, &t))
}

fn is_tsl_swizzle_prop(prop: &str) -> bool {
    matches!(
        prop,
        "x" | "y" | "z" | "w" | "r" | "g" | "b" | "a" | "xy" | "xz" | "yz" | "xyz" | "rgb" | "rgba"
    )
}

fn emit_member(object: &ExprIR, property: &str, ctx: &CodegenCtx, scope: &Scope) -> String {
    // `import.meta.url` / `.env` / `.hot`
    if matches!(object, ExprIR::ImportMeta) {
        return match property {
            "url" => "js_import_meta().url".to_string(),
            "env" => "js_import_meta().env".to_string(),
            "hot" => "js_import_meta().hot".to_string(),
            _ => format!(
                "js_import_meta().env.get(\"{}\").cloned().unwrap_or_default()",
                escape_rust_string(property)
            ),
        };
    }
    // `import.meta.env.DEV` / `.PROD` / `.<KEY>`
    if let ExprIR::Member {
        object: inner,
        property: mid,
    } = object
        && matches!(inner.as_ref(), ExprIR::ImportMeta)
        && mid == "env"
    {
        return match property {
            "DEV" => "js_import_meta().env.get(\"DEV\").is_some_and(|v| v == \"true\")".to_string(),
            "PROD" => {
                "js_import_meta().env.get(\"PROD\").is_some_and(|v| v == \"true\")".to_string()
            }
            _ => format!(
                "js_import_meta().env.get(\"{}\").cloned().unwrap_or_default()",
                escape_rust_string(property)
            ),
        };
    }
    if let ExprIR::Ident(name) = object {
        if matches!(
            name.as_str(),
            "GPUBufferUsage"
                | "GPUTextureUsage"
                | "GPUShaderStage"
                | "GPUMapMode"
                | "GPUColorWrite"
        ) {
            return format!("{name}::{property}");
        }
        if matches!(
            name.as_str(),
            "WebGL2RenderingContext" | "WebGLRenderingContext"
        ) && is_upper_snake_const(property)
        {
            return format!("WebGL2RenderingContext::{property}");
        }
        if name == "THREE" {
            if let Some((c_name, is_str)) = three_const_name(property) {
                return if is_str {
                    format!("three_const::{c_name}.to_string()")
                } else {
                    format!("three_const::{c_name}")
                };
            }
            if is_upper_snake_const(property) {
                return format!("three_const::{property}");
            }
        }
    }
    if let ExprIR::Ident(name) = object
        && ctx.enum_names.contains(name)
        && scope.get(name).is_none()
    {
        return format!(
            "{}::{}",
            ctx.rust_type_path(name),
            sanitize_rust_ident(&rusty_ir::to_pascal_case(property))
        );
    }
    if matches!(object, ExprIR::Ident(name) if name == "Math") && scope.get("Math").is_none() {
        match property {
            "PI" => return "std::f64::consts::PI".to_string(),
            "E" => return "std::f64::consts::E".to_string(),
            "LN2" => return "std::f64::consts::LN_2".to_string(),
            "LN10" => return "std::f64::consts::LN_10".to_string(),
            "SQRT2" => return "std::f64::consts::SQRT_2".to_string(),
            "SQRT1_2" => return "std::f64::consts::FRAC_1_SQRT_2".to_string(),
            "LOG2E" => return "std::f64::consts::LOG2_E".to_string(),
            "LOG10E" => return "std::f64::consts::LOG10_E".to_string(),
            "ceil" => return "Callback::new(move |x: f64| x.ceil())".to_string(),
            "floor" => return "Callback::new(move |x: f64| x.floor())".to_string(),
            "round" => return "Callback::new(move |x: f64| x.round())".to_string(),
            "fround" => return "Callback::new(move |x: f64| (x as f32) as f64)".to_string(),
            "abs" => return "Callback::new(move |x: f64| x.abs())".to_string(),
            "sqrt" => return "Callback::new(move |x: f64| x.sqrt())".to_string(),
            "trunc" => return "Callback::new(move |x: f64| x.trunc())".to_string(),
            "sign" => {
                return "Callback::new(move |x: f64| if x == 0.0 || x.is_nan() { x } else { x.signum() })"
                    .to_string();
            }
            "sin" => return "Callback::new(move |x: f64| x.sin())".to_string(),
            "cos" => return "Callback::new(move |x: f64| x.cos())".to_string(),
            "tan" => return "Callback::new(move |x: f64| x.tan())".to_string(),
            "exp" => return "Callback::new(move |x: f64| x.exp())".to_string(),
            "ln" | "log" => return "Callback::new(move |x: f64| x.ln())".to_string(),
            _ => {}
        }
    }
    if matches!(object, ExprIR::Ident(name) if name == "this")
        && let Some(cls_name) = &scope.in_class
    {
        let self_id = scope.self_ident();
        let field_hit = ctx.lookup_class_field_with_depth(cls_name, property);
        if field_hit.is_none() && ctx.lookup_class_method_sig(cls_name, property).is_some() {
            let m = var_ident(property);
            return format!("{{ let __this = {self_id}.clone(); move || __this.{m}() }}");
        }
        let (rust_field, depth) = field_hit
            .map(|(f, d)| (f.rust_name.clone(), d))
            .unwrap_or_else(|| (var_ident(property), 0));
        return emit_class_field_chain_read(self_id, cls_name, depth, &rust_field, ctx);
    }
    if matches!(object, ExprIR::Ident(name) if name == "window")
        && matches!(property, "AudioContext" | "webkitAudioContext")
    {
        return "AudioContext::new".to_string();
    }
    if let ExprIR::Ident(name) = object
        && let Some(binding) = scope.get(name)
    {
        if property == "current" && binding.kind == VarKind::Ref {
            return format!("{}.get()", binding.rust_name);
        }
        if binding.kind == VarKind::JsError {
            match property {
                "message" => return format!("{}.message.clone()", binding.rust_name),
                "status" => return format!("{}.status()", binding.rust_name),
                "detail" => return format!("{}.detail()", binding.rust_name),
                _ => {}
            }
        }
        if binding.kind == VarKind::Params {
            return format!(
                "{}.get(\"{}\").cloned()",
                binding.rust_name,
                escape_rust_string(property)
            );
        }
        if binding.kind == VarKind::Location && matches!(property, "pathname" | "search" | "hash") {
            return format!("{}.{}.clone()", binding.rust_name, property);
        }
        if binding.is_fetch_response {
            if property == "ok" {
                return format!("{}.ok", binding.rust_name);
            }
            if property == "status" {
                return format!("({}.status as f64)", binding.rust_name);
            }
        }
    }

    let obj_ty = infer_expr_type(object, ctx, scope);
    let resolved_obj_ty = obj_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    let resolved_opt_inner = match &resolved_obj_ty {
        Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(inner).clone()),
        _ => None,
    };
    let unwrapped_pre = match &resolved_obj_ty {
        Some(TypeIR::Option(_)) => resolved_opt_inner.as_ref(),
        other => other.as_ref(),
    };
    // `gl.<UPPER_SNAKE_CONST>` -> `WebGL2RenderingContext::<CONST>`
    if matches!(
        unwrapped_pre,
        Some(TypeIR::Named(n)) if matches!(n.as_str(), "WebGL2RenderingContext" | "WebGLRenderingContext")
    ) && is_upper_snake_const(property)
    {
        return format!("WebGL2RenderingContext::{property}");
    }

    let raw_obj = emit_expr(object, ctx, scope);
    let obj = if matches!(object, ExprIR::Conditional { .. }) {
        format!("({raw_obj})")
    } else {
        raw_obj
    };
    if property == "current" && is_ref_handle_expr(object, ctx, scope) {
        if matches!(resolved_obj_ty, Some(TypeIR::Option(_))) {
            return format!("{obj}.as_ref().unwrap().get()");
        }
        return format!("{obj}.get()");
    }

    if let ExprIR::MethodCall {
        receiver: next_recv,
        method: next_method,
        ..
    } = object
        && next_method == "next"
    {
        if property == "value" {
            return if matches!(
                next_recv.as_ref(),
                ExprIR::MethodCall { method, .. }
                    if matches!(method.as_str(), "keys" | "values" | "iter" | "entries")
            ) {
                format!("{obj}.cloned().unwrap_or_default()")
            } else {
                format!("{obj}.unwrap_or_default()")
            };
        }
        if property == "done" {
            return format!("{obj}.is_none()");
        }
    }

    if property == "length" {
        if matches!(resolved_obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            return format!("js_val_len(&{obj})");
        }
        if matches!(resolved_opt_inner, Some(TypeIR::JsonValue | TypeIR::Any)) {
            return format!(
                "{obj}.as_ref().map(|__opt| js_val_len(__opt)).unwrap_or(0.0_f64)"
            );
        }
        return if matches!(resolved_obj_ty, Some(TypeIR::Option(_))) {
            format!("({obj}.as_ref().unwrap().len() as f64)")
        } else {
            format!("({obj}.len() as f64)")
        };
    }

    if matches!(resolved_obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
        return format!("{obj}[\"{}\"].clone()", escape_rust_string(property));
    }
    if matches!(resolved_opt_inner, Some(TypeIR::JsonValue | TypeIR::Any)) {
        return format!(
            "{obj}.as_ref().map(|__opt| __opt[\"{}\"].clone()).unwrap_or(serde_json::Value::Null)",
            escape_rust_string(property)
        );
    }
    if property == "size" {
        if resolved_opt_inner.as_ref().is_some_and(|t| is_map_type(ctx, t)) {
            return format!("({obj}.as_ref().map(|__m| __m.len() as f64).unwrap_or(0.0_f64))");
        }
        if resolved_obj_ty.as_ref().is_some_and(|t| {
            is_map_type(ctx, t)
                || matches!(ctx.resolve_alias(t), TypeIR::Array(_))
        }) || matches!(
            resolved_obj_ty.as_ref(),
            Some(TypeIR::Named(n)) if matches!(n.as_str(), "Set" | "ReadonlySet")
        ) {
            return format!("({obj}.len() as f64)");
        }
    }

    let (typed_array_base, typed_array_ty) = match &resolved_obj_ty {
        Some(TypeIR::Option(_)) => (
            Some(format!("{obj}.as_ref().unwrap()")),
            resolved_opt_inner.as_ref(),
        ),
        Some(t) => (Some(obj.clone()), Some(t)),
        None => (None, None),
    };
    if let (Some(TypeIR::Named(n)), Some(u8_base)) = (typed_array_ty, &typed_array_base)
        && matches!(
            n.as_str(),
            "Uint8Array"
                | "Int8Array"
                | "Uint8ClampedArray"
                | "Uint16Array"
                | "Int16Array"
                | "Uint32Array"
                | "Int32Array"
        )
    {
        if property == "buffer" {
            return format!(
                "ArrayBuffer::from_bytes({u8_base}.0.iter().map(|__b| __b.clamp(0.0, 255.0) as u8).collect::<Vec<u8>>())"
            );
        }
        if property == "byteLength" {
            return format!("({u8_base}.len() as f64)");
        }
    }

    if resolved_obj_ty.as_ref().is_some_and(|t| is_map_type(ctx, t)) {
        return format!(
            "{obj}.get(\"{}\").cloned().unwrap_or_default()",
            escape_rust_string(property)
        );
    }

    let recv_was_option = matches!(resolved_obj_ty, Some(TypeIR::Option(_)));
    let (base_expr, unwrapped_ty) = match resolved_obj_ty {
        Some(TypeIR::Option(_)) => (format!("{obj}.as_ref().unwrap()"), resolved_opt_inner),
        other => (obj, other),
    };

    // Runtime method-backed properties
    if let Some(TypeIR::Named(ref n)) = unwrapped_ty {
        if n == "TslNode" && is_tsl_swizzle_prop(property) {
            return format!("{base_expr}.clone()");
        }
        match (n.as_str(), property) {
            ("AbortSignal", "aborted") => return format!("{base_expr}.aborted()"),
            ("AbortSignal", "reason") => return format!("{base_expr}.reason()"),
            ("JsError" | "Error", "status") => return format!("{base_expr}.status()"),
            ("JsError" | "Error", "detail") => return format!("{base_expr}.detail()"),
            ("URLSearchParams", "size") | ("Blob", "size") => return format!("{base_expr}.size()"),
            (s, "size") if s.starts_with("JsSet<") => return format!("{base_expr}.size()"),
            ("ArrayBuffer", "byteLength") => return format!("{base_expr}.byte_length()"),
            ("FetchResponse" | "Response", "status") => {
                return format!("({base_expr}.status as f64)");
            }
            _ => {}
        }
    }

    if let Some(TypeIR::Named(ref cls_name)) = unwrapped_ty
        && (ctx.class_names.contains(cls_name) || ctx.class_names.contains(&type_ident(cls_name)))
        && let Some((f, depth)) = ctx.lookup_class_field_with_depth(cls_name, property)
    {
        return emit_class_field_chain_read(&base_expr, cls_name, depth, &f.rust_name, ctx);
    }

    // Method referenced as a value (`obj.method` without a call): Rust rejects taking the
    // value of a method (E0615), so wrap it in a `Callback` closure. Fields win over methods,
    // and we only do this when every parameter has a concrete type to bind in the closure.
    if let Some(TypeIR::Named(ref cls_name)) = unwrapped_ty
        && !recv_was_option
        && ctx.lookup_struct_field(cls_name, property).is_none()
        && let Some(sig) = ctx.lookup_class_method_sig(cls_name, property)
        && sig.params.iter().all(|p| p.ty.is_some())
    {
        let recv = format!("({base_expr}).clone()");
        let m_rust = var_ident(property);
        return match sig.params.len() {
            0 => format!("Callback::new(move |_: ()| {{ {recv}.{m_rust}() }})"),
            1 => {
                let t = type_ir_to_rust_in_ctx(sig.params[0].ty.as_ref().unwrap(), ctx);
                format!("Callback::new(move |__p0: {t}| {{ {recv}.{m_rust}(__p0) }})")
            }
            _ => {
                // Multi-param callbacks carry a tuple argument (`Callback<(A, B), R>`).
                let names: Vec<String> = (0..sig.params.len())
                    .map(|i| format!("__p{i}"))
                    .collect();
                let tys: Vec<String> = sig
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        format!(
                            "__p{i}: {}",
                            type_ir_to_rust_in_ctx(p.ty.as_ref().unwrap(), ctx)
                        )
                    })
                    .collect();
                let tuple_ty = tys
                    .iter()
                    .map(|t| t.split_once(": ").map(|(_, r)| r.to_string()).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Callback::new(move |__tuple: ({tuple_ty})| {{ let ({}) = __tuple; {recv}.{m_rust}({}) }})",
                    names.join(", "),
                    names.join(", ")
                )
            }
        };
    }

    if matches!(unwrapped_ty, Some(TypeIR::Tuple(_))) && property.parse::<usize>().is_ok() {
        return format!("{base_expr}.{property}");
    }
    let field_name = match unwrapped_ty {
        Some(TypeIR::Named(struct_name)) => ctx
            .lookup_struct_field(&struct_name, property)
            .map(|f| f.rust_name.clone())
            .unwrap_or_else(|| var_ident(property)),
        Some(TypeIR::InlineStruct(fields)) => {
            let sname = inline_struct_name(&fields);
            ctx.lookup_struct_field(&sname, property)
                .map(|f| f.rust_name.clone())
                .unwrap_or_else(|| var_ident(property))
        }
        _ => var_ident(property),
    };
    format!("{base_expr}.{field_name}")
}

fn emit_num_operand(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    if matches!(expr, ExprIR::NullLit) {
        return "0.0_f64".to_string();
    }
    let code = emit_expr(expr, ctx, scope);
    let resolved = infer_expr_type(expr, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    if let Some(TypeIR::Option(inner)) = &resolved {
        return if matches!(ctx.resolve_alias(inner), TypeIR::Number) {
            format!("({code}).unwrap_or(0.0_f64)")
        } else {
            format!("rusty_runtime::js_web::js_to_f64(&({code}))")
        };
    }
    if is_option_expr(expr, ctx, scope) {
        return format!("rusty_runtime::js_web::js_to_f64(&({code}))");
    }
    let cw = operand_wrap(&code);
    match resolved {
        Some(TypeIR::JsonValue | TypeIR::Any) => format!("js_as_f64(&{cw})"),
        Some(TypeIR::String) => {
            format!("({code}).trim().parse::<f64>().unwrap_or(f64::NAN)")
        }
        Some(TypeIR::Bool) => format!("(if ({code}) {{ 1.0_f64 }} else {{ 0.0_f64 }})"),
        Some(TypeIR::Void | TypeIR::Null) => format!("{{ let _ = {code}; 0.0_f64 }}"),
        Some(TypeIR::Number) => code,
        _ => format!("rusty_runtime::js_web::js_to_f64(&({code}))"),
    }
}

fn unified_value_type(
    l_ty: &Option<TypeIR>,
    r_ty: &Option<TypeIR>,
    l_null: bool,
    r_null: bool,
    expected: Option<&TypeIR>,
    ctx: &CodegenCtx,
) -> Option<TypeIR> {
    if let Some(exp) = expected {
        let er = ctx.resolve_alias(exp);
        if !matches!(er, TypeIR::Void | TypeIR::Null) {
            if is_json_type(er, ctx) {
                return Some(TypeIR::JsonValue);
            }
            return Some(er.clone());
        }
    }
    let l_res = l_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    let r_res = r_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    if l_null {
        return match r_res {
            Some(TypeIR::Option(_)) => r_res,
            Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
            Some(t) => Some(TypeIR::Option(Box::new(t))),
            None => None,
        };
    }
    if r_null {
        return match l_res {
            Some(TypeIR::Option(_)) => l_res,
            Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
            Some(t) => Some(TypeIR::Option(Box::new(t))),
            None => None,
        };
    }
    match (l_res, r_res) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(TypeIR::Option(ai)), Some(TypeIR::Option(bi))) => {
            let air = ctx.resolve_alias(&ai);
            let bir = ctx.resolve_alias(&bi);
            if air == bir {
                Some(TypeIR::Option(ai))
            } else {
                Some(TypeIR::Option(Box::new(TypeIR::JsonValue)))
            }
        }
        (Some(TypeIR::Option(ai)), Some(b)) => {
            let air = ctx.resolve_alias(&ai);
            if air == &b {
                Some(TypeIR::Option(ai))
            } else {
                Some(TypeIR::Option(Box::new(TypeIR::JsonValue)))
            }
        }
        (Some(a), Some(TypeIR::Option(bi))) => {
            let bir = ctx.resolve_alias(&bi);
            if bir == &a {
                Some(TypeIR::Option(bi))
            } else {
                Some(TypeIR::Option(Box::new(TypeIR::JsonValue)))
            }
        }
        (Some(_), Some(_)) => Some(TypeIR::JsonValue),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn emit_binary(
    op: BinaryOp,
    left: &ExprIR,
    right: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    match op {
        BinaryOp::Add => {
            if is_string_expr(left, ctx, scope) || is_string_expr(right, ctx, scope) {
                format!(
                    "format!(\"{{}}{{}}\", {}, {})",
                    emit_display_arg(left, ctx, scope),
                    emit_display_arg(right, ctx, scope)
                )
            } else {
                format!(
                    "({} + {})",
                    emit_num_operand(left, ctx, scope),
                    emit_num_operand(right, ctx, scope)
                )
            }
        }
        BinaryOp::Sub => format!(
            "({} - {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Mul => format!(
            "({} * {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Div => format!(
            "({} / {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Mod => format!(
            "({} % {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Pow => format!(
            "({}).powf({})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::BitAnd => format!(
            "(({} as i64 & {} as i64) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::BitOr => format!(
            "(({} as i64 | {} as i64) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::BitXor => format!(
            "(({} as i64 ^ {} as i64) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Shl => format!(
            "((({} as i64) << (({} as u32) & 31)) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Shr => format!(
            "((({} as i64) >> (({} as u32) & 31)) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::UShr => format!(
            "((({} as u32) >> (({} as u32) & 31)) as f64)",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Eq | BinaryOp::Ne => emit_equality(op, left, right, ctx, scope),
        BinaryOp::Lt => format!(
            "({} < {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Le => format!(
            "({} <= {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Gt => format!(
            "({} > {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::Ge => format!(
            "({} >= {})",
            emit_num_operand(left, ctx, scope),
            emit_num_operand(right, ctx, scope)
        ),
        BinaryOp::And => {
            if is_string_expr(right, ctx, scope) && !is_string_expr(left, ctx, scope) {
                format!(
                    "if {} {{ {} }} else {{ String::new() }}",
                    emit_bool_expr(left, ctx, scope),
                    emit_expr_owned(right, ctx, scope)
                )
            } else {
                format!(
                    "({} && {})",
                    emit_bool_expr(left, ctx, scope),
                    emit_bool_expr(right, ctx, scope)
                )
            }
        }
        BinaryOp::Or => {
            if matches!(
                left,
                ExprIR::Member { object, property }
                    if matches!(object.as_ref(), ExprIR::Ident(w) if w == "window")
                        && matches!(property.as_str(), "AudioContext" | "webkitAudioContext")
            ) {
                return "AudioContext::new".to_string();
            }
            let l_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            let r_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            let expected_bool = scope
                .expected_type
                .as_ref()
                .is_some_and(|t| matches!(ctx.resolve_alias(t), TypeIR::Bool));
            if is_string_expr(left, ctx, scope)
                && is_string_expr(right, ctx, scope)
                && !expected_bool
            {
                let l = emit_expr_owned(left, ctx, scope);
                let r = emit_display_arg(right, ctx, scope);
                format!("{{ let __lhs = {l}; if !__lhs.is_empty() {{ __lhs }} else {{ {r} }} }}")
            } else if matches!(l_ty, Some(TypeIR::Number)) && matches!(r_ty, Some(TypeIR::Number)) && !expected_bool {
                let l = emit_num_operand(left, ctx, scope);
                let r = emit_num_operand(right, ctx, scope);
                format!(
                    "{{ let __n = {l}; if __n != 0.0_f64 && !__n.is_nan() {{ __n }} else {{ {r} }} }}"
                )
            } else if is_option_expr(left, ctx, scope)
                && matches!(right, ExprIR::NullLit)
                && !expected_bool
            {
                // `optStr || undefined` -> keep Option<String>, filtering empty strings to None
                let l = emit_expr_owned(left, ctx, scope);
                if matches!(l_ty, Some(TypeIR::Option(ref inner)) if matches!(ctx.resolve_alias(inner), TypeIR::String))
                {
                    format!("({l}).filter(|__s| !__s.is_empty())")
                } else {
                    l
                }
            } else if is_option_expr(left, ctx, scope)
                && !is_option_expr(right, ctx, scope)
                && !expected_bool
            {
                let l = emit_expr(left, ctx, scope);
                let lw = operand_wrap(&l);
                let r = emit_expr_owned(right, ctx, scope);
                if let Some(TypeIR::Option(inner)) = &l_ty {
                    let r_s = scope.with_expected_type(Some(inner.as_ref().clone()));
                    let r = coerce_emitted_to_expected(right, r, inner, ctx, &r_s);
                    format!("{lw}.unwrap_or_else(|| {r})")
                } else {
                    format!("{lw}.clone().unwrap_or_else(|| {r})")
                }
            } else if is_option_expr(left, ctx, scope)
                && is_option_expr(right, ctx, scope)
                && !expected_bool
            {
                let l = emit_expr(left, ctx, scope);
                let lw = operand_wrap(&l);
                let r = emit_expr_owned(right, ctx, scope);
                if let Some(ref lt) = l_ty {
                    let r_s = scope.with_expected_type(Some(lt.clone()));
                    let r = coerce_emitted_to_expected(right, r, lt, ctx, &r_s);
                    format!("{lw}.or_else(|| {r})")
                } else {
                    format!("{lw}.or_else(|| {r})")
                }
            } else if matches!(l_ty, Some(TypeIR::JsonValue | TypeIR::Any)) && !expected_bool {
                let tt = unified_value_type(
                    &l_ty,
                    &r_ty,
                    false,
                    matches!(right, ExprIR::NullLit),
                    scope.expected_type.as_ref(),
                    ctx,
                )
                .unwrap_or(TypeIR::JsonValue);
                let l = emit_expr_owned(left, ctx, scope);
                let l_s = scope.with_expected_type(Some(tt.clone()));
                let r_s = scope.with_expected_type(Some(tt.clone()));
                let l_branch = coerce_emitted_to_expected(left, "__v".to_string(), &tt, ctx, &l_s);
                let r_raw = emit_expr_owned(right, ctx, &r_s);
                let r_branch = coerce_emitted_to_expected(right, r_raw, &tt, ctx, &r_s);
                format!(
                    "{{ let __v = {l}; if js_value_truthy(&__v) {{ {l_branch} }} else {{ {r_branch} }} }}"
                )
            } else if expected_bool
                || (matches!(l_ty, Some(TypeIR::Bool)) && matches!(r_ty, Some(TypeIR::Bool)))
            {
                format!(
                    "({} || {})",
                    emit_bool_expr(left, ctx, scope),
                    emit_bool_expr(right, ctx, scope)
                )
            } else {
                let tt = unified_value_type(
                    &l_ty,
                    &r_ty,
                    false,
                    matches!(right, ExprIR::NullLit),
                    scope.expected_type.as_ref(),
                    ctx,
                )
                .unwrap_or_else(|| l_ty.clone().unwrap_or(TypeIR::JsonValue));
                let l_s = scope.with_expected_type(Some(tt.clone()));
                let r_s = scope.with_expected_type(Some(tt.clone()));
                let l_raw = emit_expr_owned(left, ctx, &l_s);
                let r_raw = emit_expr_owned(right, ctx, &r_s);
                let l_branch = coerce_emitted_to_expected(left, l_raw, &tt, ctx, &l_s);
                let r_branch = coerce_emitted_to_expected(right, r_raw, &tt, ctx, &r_s);
                let cond = emit_bool_expr(left, ctx, scope);
                format!("if {cond} {{ {l_branch} }} else {{ {r_branch} }}")
            }
        }
        BinaryOp::NullishCoalesce => {
            if let ExprIR::Index { object, index } = left
                && let Some(TypeIR::Map(ref k_ty, ref v_ty)) =
                    infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone())
            {
                let obj = emit_expr(object, ctx, scope);
                let idx = emit_map_key(index, k_ty, ctx, scope);
                let v_s = scope.with_expected_type(Some(v_ty.as_ref().clone()));
                let r_raw = emit_expr_owned(right, ctx, &v_s);
                let r = coerce_emitted_to_expected(right, r_raw, v_ty, ctx, &v_s);
                if scope.in_async && expr_contains_await(right) {
                    return format!(
                        "match {obj}.get(&{idx}).cloned() {{ Some(__v) => __v, None => {r} }}"
                    );
                }
                return format!("{obj}.get(&{idx}).cloned().unwrap_or_else(|| {r})");
            }
            let l_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            let r_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            if is_option_expr(left, ctx, scope) {
                let l = emit_expr(left, ctx, scope);
                let lw = operand_wrap(&l);
                let r_is_opt = is_option_expr(right, ctx, scope);
                let target_ty = if r_is_opt {
                    l_ty.clone().or_else(|| infer_expr_type(right, ctx, scope))
                } else if let Some(TypeIR::Option(inner)) = &l_ty {
                    Some(inner.as_ref().clone())
                } else {
                    None
                };
                let r = if let Some(ref tt) = target_ty {
                    let r_s = scope.with_expected_type(Some(tt.clone()));
                    let r_raw = emit_expr_owned(right, ctx, &r_s);
                    coerce_emitted_to_expected(right, r_raw, tt, ctx, &r_s)
                } else {
                    emit_expr_owned(right, ctx, scope)
                };
                if scope.in_async && expr_contains_await(right) {
                    return if r_is_opt {
                        format!("match {lw} {{ Some(__v) => Some(__v), None => {r} }}")
                    } else {
                        format!("match {lw} {{ Some(__v) => __v, None => {r} }}")
                    };
                }
                let free = collect_free_vars_expr(right, ctx, scope, &HashSet::new());
                let clones = clone_preamble(&free, scope);
                let combinator = if r_is_opt { "or_else" } else { "unwrap_or_else" };
                if clones.is_empty() {
                    format!("{lw}.{combinator}(|| {r})")
                } else {
                    format!("{lw}.{combinator}({{ {} move || {r} }})", clones.join(" "))
                }
            } else if matches!(l_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                let tt = unified_value_type(
                    &l_ty,
                    &r_ty,
                    false,
                    matches!(right, ExprIR::NullLit),
                    scope.expected_type.as_ref(),
                    ctx,
                )
                .unwrap_or(TypeIR::JsonValue);
                let l = emit_expr_owned(left, ctx, scope);
                let s_tt = scope.with_expected_type(Some(tt.clone()));
                let l_branch = coerce_emitted_to_expected(left, "__nv".to_string(), &tt, ctx, &s_tt);
                let r_raw = emit_expr_owned(right, ctx, &s_tt);
                let r_branch = coerce_emitted_to_expected(right, r_raw, &tt, ctx, &s_tt);
                format!("{{ let __nv = {l}; if __nv.is_null() {{ {r_branch} }} else {{ {l_branch} }} }}")
            } else {
                emit_expr(left, ctx, scope)
            }
        }
    }
}

fn is_serde_type(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    type_supports_serialize(ty, ctx) && type_supports_deserialize_default(ty, ctx)
}

/// Whether `serde_json::to_value` can be applied to `expr` based on its known type.
fn expr_supports_serialize(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    if matches!(expr, ExprIR::ArrowFn { .. }) {
        return false;
    }
    if let ExprIR::Ident(name) = expr
        && let Some(b) = scope.get(name)
        && matches!(b.kind, VarKind::CallbackVar { .. } | VarKind::Handler { .. })
    {
        return false;
    }
    infer_expr_type(expr, ctx, scope)
        .map(|t| type_supports_serialize(&t, ctx))
        .unwrap_or(true)
}

fn emit_map_key(key: &ExprIR, k_ty: &TypeIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let kr = ctx.resolve_alias(k_ty);
    if matches!(kr, TypeIR::Number) {
        format!("({} as i64)", emit_num_operand(key, ctx, scope))
    } else if matches!(kr, TypeIR::String | TypeIR::Any | TypeIR::JsonValue) {
        let key_ty = infer_expr_type(key, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        match key_ty {
            Some(TypeIR::JsonValue | TypeIR::Any) => {
                format!("js_as_string(&{})", emit_expr(key, ctx, scope))
            }
            Some(TypeIR::Number) => {
                format!("format!(\"{{}}\", {})", emit_num_operand(key, ctx, scope))
            }
            Some(TypeIR::Bool) => format!("({}).to_string()", emit_expr(key, ctx, scope)),
            Some(TypeIR::Option(inner)) => {
                let code = emit_expr(key, ctx, scope);
                match ctx.resolve_alias(&inner) {
                    TypeIR::String => format!("({code}.clone().unwrap_or_default())"),
                    TypeIR::JsonValue | TypeIR::Any => format!(
                        "({code}.as_ref().map(|__k| js_as_string(__k)).unwrap_or_default())"
                    ),
                    _ => emit_expr_owned(key, ctx, scope),
                }
            }
            None => format!("format!(\"{{}}\", {})", emit_expr(key, ctx, scope)),
            _ => emit_expr_owned(key, ctx, scope),
        }
    } else {
        emit_expr_owned(key, ctx, scope)
    }
}

fn is_json_type(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    matches!(ctx.resolve_alias(ty), TypeIR::JsonValue | TypeIR::Any)
}

fn is_option_type(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    matches!(ctx.resolve_alias(ty), TypeIR::Option(_))
}

fn ty_has_default(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    type_supports_deserialize_default(ty, ctx)
}

fn expr_definitely_non_option(expr: &ExprIR) -> bool {
    matches!(
        expr,
        ExprIR::StringLit(_)
            | ExprIR::NumberLit(_)
            | ExprIR::BoolLit(_)
            | ExprIR::ArrayLit(_)
            | ExprIR::ObjectLit { .. }
            | ExprIR::Template(_)
            | ExprIR::RegExpLit { .. }
            | ExprIR::New { .. }
            | ExprIR::Jsx(_)
            | ExprIR::Unary { .. }
            | ExprIR::InstanceOf { .. }
    )
}

fn is_already_json_expr(emitted: &str) -> bool {
    emitted.starts_with("serde_json::Value")
        || (emitted.starts_with("serde_json::to_value") && emitted.contains(".unwrap"))
        || emitted.starts_with("serde_json::json!")
}

fn is_closure_like_code(code: &str) -> bool {
    let t = code.trim_start();
    t.starts_with("move |")
        || t.starts_with('|')
        || t.starts_with("async move")
        || t.starts_with("Callback::new")
        || (t.starts_with('{') && t.contains("move |"))
}

fn expr_is_fn_reference(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    match expr {
        ExprIR::Ident(name) => {
            scope.get(name).is_none()
                && (ctx.helpers.contains_key(name) || ctx.constants.contains_key(name))
        }
        _ => false,
    }
}

fn is_unawaited_async_call(
    emitted: &str,
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> bool {
    if emitted.ends_with(".await") || emitted.ends_with(".await?") {
        return false;
    }
    match expr {
        ExprIR::Fetch { .. } => true,
        ExprIR::Call { callee, .. } => match callee.as_ref() {
            ExprIR::Ident(name) if scope.get(name).is_none() => {
                if name == "createImageBitmap" && !ctx.helpers.contains_key(name) {
                    return true;
                }
                if let Some(helper_fn) = ctx.helpers.get(name) {
                    return ctx
                        .async_helpers
                        .contains(&ctx.helper_call_path(name, helper_fn));
                }
                false
            }
            ExprIR::ArrowFn { is_async: true, .. } => true,
            _ => false,
        },
        ExprIR::MethodCall {
            receiver, method, ..
        } => {
            if let ExprIR::Ident(n) = receiver.as_ref()
                && n == "Promise"
                && matches!(method.as_str(), "all" | "allSettled" | "race")
            {
                return true;
            }
            let mut r_ty = infer_expr_type(receiver, ctx, scope)
                .map(|t| ctx.resolve_alias(&t).clone());
            if let Some(TypeIR::Option(inner_r)) = r_ty {
                r_ty = Some(ctx.resolve_alias(&inner_r).clone());
            }
            if matches!(
                method.as_str(),
                "init" | "readRenderTargetPixelsAsync" | "read_render_target_pixels_async"
            ) && matches!(
                r_ty,
                Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "WebGLRenderer" | "WebGPURenderer")
            ) {
                return true;
            }
            if let Some(TypeIR::Named(cls_name)) = &r_ty
                && let Some(m_ir) = lookup_class_method_ir(ctx, cls_name, method)
            {
                return m_ir.is_async;
            }
            false
        }
        _ => false,
    }
}

fn emit_promise_combinator_arg(
    arg: Option<&ExprIR>,
    force_json: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let Some(arg) = arg else {
        return "Vec::<serde_json::Value>::new()".to_string();
    };
    if let ExprIR::ArrayLit(items) = arg
        && !items.is_empty()
        && items.iter().all(|i| matches!(i, SpreadItem::Item(_)))
    {
        let mut first_ty: Option<TypeIR> = None;
        let mut mixed = false;
        let mut any_sync_unawaited_async = false;
        for i in items {
            let SpreadItem::Item(item) = i else {
                continue;
            };
            let t = infer_expr_type(item, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
            match (&first_ty, &t) {
                (None, Some(t)) => first_ty = Some(t.clone()),
                (Some(a), Some(b)) if a == b => {}
                (_, Some(_)) => mixed = true,
                _ => {}
            }
            if !scope.in_async
                && matches!(
                    item,
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. } | ExprIR::Fetch { .. }
                )
                && should_emit_await(item, ctx, scope)
            {
                any_sync_unawaited_async = true;
            }
        }
        let use_json = force_json || mixed || any_sync_unawaited_async;
        let elem_scope = if use_json {
            scope.with_expected_type(Some(TypeIR::JsonValue))
        } else {
            scope.with_expected_type(None)
        };
        let emitted: Vec<String> = items
            .iter()
            .filter_map(|i| match i {
                SpreadItem::Item(item) => {
                    let raw = emit_expr_owned(item, ctx, &elem_scope);
                    if use_json {
                        let act = infer_expr_type(item, ctx, &elem_scope)
                            .map(|t| ctx.resolve_alias(&t).clone());
                        Some(to_json_coerce(&raw, item, act.as_ref(), ctx, &elem_scope))
                    } else if is_unawaited_async_call(&raw, item, ctx, &elem_scope) {
                        if scope.in_async {
                            Some(format!("{raw}.await"))
                        } else {
                            Some("serde_json::Value::Null".to_string())
                        }
                    } else {
                        Some(raw)
                    }
                }
                SpreadItem::Spread(_) => None,
            })
            .collect();
        return format!("vec![{}]", emitted.join(", "));
    }
    emit_expr_owned(arg, ctx, scope)
}

/// Convert an emitted Rust expression into a `serde_json::Value` expression safely.
fn to_json_coerce(
    emitted: &str,
    expr: &ExprIR,
    act: Option<&TypeIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if matches!(expr, ExprIR::NullLit) || matches!(act, Some(TypeIR::Null)) {
        return "serde_json::Value::Null".to_string();
    }
    if is_unawaited_async_call(emitted, expr, ctx, scope) {
        if !scope.in_async {
            return "serde_json::Value::Null".to_string();
        }
        if matches!(act, Some(TypeIR::JsonValue | TypeIR::Any)) {
            return format!("{emitted}.await");
        }
        if matches!(act, Some(TypeIR::Void)) {
            return format!("{{ {emitted}.await; serde_json::Value::Null }}");
        }
        if let Some(a) = act {
            if is_serde_type(a, ctx) {
                return format!(
                    "serde_json::to_value({emitted}.await).unwrap_or(serde_json::Value::Null)"
                );
            }
            return "serde_json::Value::Null".to_string();
        }
        return format!("serde_json::to_value({emitted}.await).unwrap_or(serde_json::Value::Null)");
    }
    if matches!(act, Some(TypeIR::JsonValue | TypeIR::Any)) || is_already_json_expr(emitted) {
        return emitted.to_string();
    }
    if matches!(act, Some(TypeIR::Void)) {
        return format!("{{ {emitted}; serde_json::Value::Null }}");
    }
    if matches!(expr, ExprIR::ArrowFn { .. })
        || matches!(act, Some(TypeIR::Callback { .. }))
        || is_closure_like_code(emitted)
        || expr_is_fn_reference(expr, ctx, scope)
        || !expr_supports_serialize(expr, ctx, scope)
    {
        return "serde_json::Value::Null".to_string();
    }
    if let Some(a) = act {
        if is_serde_type(a, ctx) {
            return format!("serde_json::to_value({emitted}).unwrap_or(serde_json::Value::Null)");
        }
        return "serde_json::Value::Null".to_string();
    }
    // Unknown inferred type: only serialize syntactically value-shaped expressions.
    if matches!(
        expr,
        ExprIR::NumberLit(_)
            | ExprIR::StringLit(_)
            | ExprIR::BoolLit(_)
            | ExprIR::ArrayLit(_)
            | ExprIR::ObjectLit { .. }
            | ExprIR::Template(_)
            | ExprIR::Binary { .. }
            | ExprIR::Unary { .. }
            | ExprIR::InstanceOf { .. }
    ) {
        return format!("serde_json::to_value({emitted}).unwrap_or(serde_json::Value::Null)");
    }
    emitted.to_string()
}

fn emit_display_arg(e: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let code = emit_expr(e, ctx, scope);
    let w = operand_wrap(&code);
    let ty = infer_expr_type(e, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    match ty {
        Some(TypeIR::Option(inner)) => match ctx.resolve_alias(&inner) {
            TypeIR::String => format!("{w}.as_deref().unwrap_or(\"\")"),
            TypeIR::Number | TypeIR::Bool => {
                format!("{w}.map(|__v| __v.to_string()).unwrap_or_default()")
            }
            TypeIR::JsonValue | TypeIR::Any => {
                format!("{w}.as_ref().map(|__v| js_as_string(__v)).unwrap_or_default()")
            }
            _ => format!(
                "{w}.as_ref().map(|__v| format!(\"{{__v:?}}\")).unwrap_or_default()"
            ),
        },
        Some(TypeIR::JsonValue | TypeIR::Any) => format!("js_as_string(&{w})"),
        Some(TypeIR::Array(_)) => format!(
            "{{ let __arr_s = {code}; __arr_s.iter().map(|__x| format!(\"{{}}\", __x)).collect::<Vec<_>>().join(\",\") }}"
        ),
        _ => code,
    }
}

/// Wrap a Rust expression in parentheses only when needed as a method/field receiver or unary operand.
fn operand_wrap(code: &str) -> String {
    let t = code.trim();
    if t.is_empty() {
        return "None".to_string();
    }
    let mut depth = 0i32;
    let mut prev_non_ws = '\0';
    let mut ok = true;
    for c in t.chars() {
        if c == '(' || c == '[' {
            depth += 1;
        } else if c == ')' || c == ']' {
            depth -= 1;
            if depth < 0 {
                ok = false;
                break;
            }
        } else if depth == 0
            && (c.is_whitespace()
                || matches!(
                    c,
                    '{' | '}' | '+' | '-' | '*' | '/' | '=' | '&' | '!' | ',' | '<' | '>' | '"' | '\''
                ))
        {
            ok = false;
            break;
        }
        prev_non_ws = c;
    }
    if depth != 0 {
        ok = false;
    }
    if ok && !matches!(prev_non_ws, '+' | '-' | '*' | '/') {
        t.to_string()
    } else {
        format!("({t})")
    }
}

fn value_to_non_option_code(
    emitted: &str,
    exp: &TypeIR,
    exp_r: &TypeIR,
    ctx: &CodegenCtx,
) -> Option<String> {
    let ew = operand_wrap(emitted);
    let code = match exp_r {
        TypeIR::String => format!("js_as_string(&{ew})"),
        TypeIR::Number => format!("js_as_f64(&{ew})"),
        TypeIR::Bool => format!("js_value_truthy(&({emitted}))"),
        TypeIR::Array(inner) if is_serde_type(inner, ctx) => format!(
            "serde_json::from_value::<Vec<{}>>({emitted}).unwrap_or_default()",
            type_ir_to_rust_in_ctx(inner, ctx)
        ),
        TypeIR::Map(k, v)
            if matches!(
                ctx.resolve_alias(k),
                TypeIR::String | TypeIR::Any | TypeIR::JsonValue
            ) && is_serde_type(v, ctx) =>
        {
            format!(
                "serde_json::from_value::<{}>({emitted}).unwrap_or_default()",
                type_ir_to_rust_in_ctx(exp, ctx)
            )
        }
        TypeIR::Tuple(items)
            if items.iter().all(|t| is_serde_type(t, ctx)) && ty_has_default(exp_r, ctx) =>
        {
            format!(
                "serde_json::from_value::<{}>({emitted}).unwrap_or_default()",
                type_ir_to_rust_in_ctx(exp, ctx)
            )
        }
        TypeIR::Named(_) | TypeIR::InlineStruct(_)
            if is_serde_type(exp_r, ctx) && ty_has_default(exp_r, ctx) =>
        {
            format!(
                "serde_json::from_value::<{}>({emitted}).unwrap_or_default()",
                type_ir_to_rust_in_ctx(exp, ctx)
            )
        }
        _ => return None,
    };
    Some(code)
}

fn coerce_non_option_to_concrete(
    _expr: &ExprIR,
    emitted: String,
    exp_r: &TypeIR,
    act_r: Option<&TypeIR>,
    ctx: &CodegenCtx,
) -> String {
    let Some(a) = act_r else {
        return emitted;
    };
    if a == exp_r {
        return emitted;
    }
    match (exp_r, a) {
        (TypeIR::String, TypeIR::Number | TypeIR::Bool) => {
            format!("format!(\"{{}}\", ({emitted}))")
        }
        (TypeIR::Number, TypeIR::String) => {
            format!("({emitted}).trim().parse::<f64>().unwrap_or(0.0_f64)")
        }
        (TypeIR::Number, TypeIR::Bool) => {
            format!("(if ({emitted}) {{ 1.0_f64 }} else {{ 0.0_f64 }})")
        }
        (TypeIR::Bool, TypeIR::Number) => format!("(({emitted}) != 0.0_f64)"),
        (TypeIR::Bool, TypeIR::String) => format!("(!({emitted}).is_empty())"),
        (TypeIR::Array(inner), TypeIR::Named(n)) if n == "Float32Array" => {
            if matches!(ctx.resolve_alias(inner), TypeIR::Number) {
                format!("({emitted}).0.clone()")
            } else if matches!(ctx.resolve_alias(inner), TypeIR::JsonValue | TypeIR::Any) {
                format!(
                    "({emitted}).0.iter().map(|__v| serde_json::to_value(__v).unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>()"
                )
            } else {
                emitted
            }
        }
        (TypeIR::Array(inner), TypeIR::Named(n)) if n.starts_with("JsSet<") => {
            let elem_code = match ctx.resolve_alias(inner) {
                TypeIR::Number => "__v".to_string(),
                TypeIR::String => "__v.clone()".to_string(),
                TypeIR::JsonValue | TypeIR::Any => {
                    "serde_json::to_value(__v).unwrap_or(serde_json::Value::Null)".to_string()
                }
                _ => "__v.clone()".to_string(),
            };
            format!("({emitted}).iter().map(|__v| {elem_code}).collect::<Vec<_>>()")
        }
        _ => emitted,
    }
}

fn coerce_emitted_to_expected(
    expr: &ExprIR,
    emitted: String,
    expected: &TypeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let exp = ctx.resolve_alias(expected).clone();
    if matches!(exp, TypeIR::Null | TypeIR::Void) {
        return match expr {
            ExprIR::NullLit => "()".to_string(),
            _ => format!("{{ {emitted}; () }}"),
        };
    }
    if matches!(expr, ExprIR::NullLit) {
        return match exp {
            TypeIR::JsonValue | TypeIR::Any => "serde_json::Value::Null".to_string(),
            TypeIR::Option(_) => "None".to_string(),
            _ if ty_has_default(&exp, ctx) => "Default::default()".to_string(),
            _ => emitted,
        };
    }
    if matches!(expr, ExprIR::Conditional { .. })
        && scope
            .expected_type
            .as_ref()
            .is_some_and(|t| ctx.resolve_alias(t) == &exp)
    {
        return emitted;
    }

    let act = infer_expr_type(expr, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());

    if matches!(act, Some(TypeIR::Void)) {
        return match exp {
            TypeIR::JsonValue | TypeIR::Any => format!("{{ {emitted}; serde_json::Value::Null }}"),
            TypeIR::Option(_) => format!("{{ {emitted}; None }}"),
            _ if ty_has_default(&exp, ctx) => format!("{{ {emitted}; Default::default() }}"),
            _ => emitted,
        };
    }

    // Expected `serde_json::Value` / `any`.
    if matches!(exp, TypeIR::JsonValue | TypeIR::Any) {
        return to_json_coerce(&emitted, expr, act.as_ref(), ctx, scope);
    }

    // Expected `Callback`.
    if let TypeIR::Callback { params, ret } = &exp {
        if matches!(expr, ExprIR::ArrowFn { .. }) && !emitted.starts_with("Callback::new(") {
            return emit_callback_wrapper_for_arrow(expr, params, Some(ret), ctx, scope);
        }
        if let ExprIR::Ident(name) = expr
            && let Some(helper_fn) = ctx.helpers.get(name)
            && !matches!(act, Some(TypeIR::Callback { .. }))
        {
            let path = ctx.helper_call_path(name, helper_fn);
            let returns_value = !matches!(ctx.resolve_alias(ret), TypeIR::Void | TypeIR::Null);
            let call_suffix = if returns_value { "" } else { ";" };
            return if params.is_empty() {
                format!("Callback::new(move |_: ()| {{ {path}(){call_suffix} }})")
            } else if params.len() == 1 {
                let pt = type_ir_to_rust_in_ctx(&params[0], ctx);
                format!("Callback::new(move |__a0: {pt}| {{ {path}(__a0){call_suffix} }})")
            } else {
                let names = (0..params.len())
                    .map(|i| format!("__a{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let tys = params
                    .iter()
                    .map(|t| type_ir_to_rust_in_ctx(t, ctx))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Callback::new(move |({names}): ({tys})| {{ {path}({names}){call_suffix} }})"
                )
            };
        }
        return emitted;
    }

    // Expected `Option<T>`.
    if let TypeIR::Option(inner) = &exp {
        let ew = operand_wrap(&emitted);
        if emitted == "None" || emitted.starts_with("Some(") {
            return emitted;
        }
        let inner_r = ctx.resolve_alias(inner).clone();
        if let Some(ref a) = act {
            if let TypeIR::Option(act_inner) = a {
                let act_inner_r = ctx.resolve_alias(act_inner);
                if act_inner_r == &inner_r {
                    return emitted;
                }
                if matches!(inner_r, TypeIR::JsonValue | TypeIR::Any) {
                    if is_serde_type(act_inner_r, ctx) {
                        return format!(
                            "{ew}.map(|__v| serde_json::to_value(__v).unwrap_or(serde_json::Value::Null))"
                        );
                    }
                    return format!(
                        "{ew}.map(|__v| {{ let _ = __v; serde_json::Value::Null }})"
                    );
                }
                return match act_inner_r {
                    TypeIR::JsonValue | TypeIR::Any => match inner_r {
                        TypeIR::String => format!(
                            "{ew}.and_then(|__v| if __v.is_null() {{ None }} else {{ Some(js_as_string(&__v)) }})"
                        ),
                        TypeIR::Number => format!(
                            "{ew}.and_then(|__v| if __v.is_null() {{ None }} else {{ Some(js_as_f64(&__v)) }})"
                        ),
                        TypeIR::Bool => format!(
                            "{ew}.and_then(|__v| if __v.is_null() {{ None }} else {{ Some(js_value_truthy(&__v)) }})"
                        ),
                        _ if is_serde_type(&inner_r, ctx) => {
                            let ir = type_ir_to_rust_in_ctx(inner, ctx);
                            format!(
                                "{ew}.and_then(|__v| serde_json::from_value::<{ir}>(__v).ok())"
                            )
                        }
                        _ => emitted,
                    },
                    TypeIR::String if matches!(inner_r, TypeIR::Number) => format!(
                        "{ew}.map(|__s| __s.trim().parse::<f64>().unwrap_or(0.0_f64))"
                    ),
                    TypeIR::Number if matches!(inner_r, TypeIR::String) => {
                        format!("{ew}.map(|__n| __n.to_string())")
                    }
                    _ => emitted,
                };
            }
            if matches!(a, TypeIR::JsonValue | TypeIR::Any) {
                return match inner_r {
                    TypeIR::String => format!("{ew}.as_str().map(str::to_string)"),
                    TypeIR::Number => format!("{ew}.as_f64()"),
                    TypeIR::Bool => format!("{ew}.as_bool()"),
                    TypeIR::JsonValue | TypeIR::Any => {
                        format!(
                            "{{ let __v = {emitted}; if __v.is_null() {{ None }} else {{ Some(__v) }} }}"
                        )
                    }
                    _ if is_serde_type(&inner_r, ctx) => {
                        let ir = type_ir_to_rust_in_ctx(inner, ctx);
                        format!(
                            "serde_json::from_value::<Option<{ir}>>({emitted}).unwrap_or(None)"
                        )
                    }
                    _ => emitted,
                };
            }
            // Concrete non-Option actual -> inner coercion then wrap in `Some(...)`.
            if matches!(inner_r, TypeIR::JsonValue | TypeIR::Any) {
                let v = to_json_coerce(&emitted, expr, Some(a), ctx, scope);
                return format!("Some({v})");
            }
            if !matches!(a, TypeIR::Void | TypeIR::Callback { .. } | TypeIR::Null) {
                let inner_code = coerce_non_option_to_concrete(
                    expr,
                    emitted.clone(),
                    &inner_r,
                    Some(a),
                    ctx,
                );
                if inner_code != emitted || inner_r == *a {
                    return format!("Some({inner_code})");
                }
                if matches!(inner_r, TypeIR::JsonValue | TypeIR::Any) {
                    let v = to_json_coerce(&emitted, expr, Some(a), ctx, scope);
                    if v != "serde_json::Value::Null" || matches!(expr, ExprIR::NullLit) {
                        return format!("Some({v})");
                    }
                }
            }
            return emitted;
        }

        // `act` unknown: only wrap syntactically concrete non-Option forms.
        if expr_definitely_non_option(expr) && !is_option_expr(expr, ctx, scope) {
            if matches!(inner_r, TypeIR::JsonValue | TypeIR::Any) {
                let v = to_json_coerce(&emitted, expr, None, ctx, scope);
                return format!("Some({v})");
            }
            if let TypeIR::Callback { .. } = inner_r
                && matches!(expr, ExprIR::ArrowFn { .. })
            {
                let inner_code = coerce_emitted_to_expected(
                    expr,
                    emitted,
                    inner,
                    ctx,
                    &scope.with_expected_type(Some(inner.as_ref().clone())),
                );
                return format!("Some({inner_code})");
            }
            let inner_code =
                coerce_non_option_to_concrete(expr, emitted.clone(), &inner_r, None, ctx);
            if inner_r == TypeIR::String && matches!(expr, ExprIR::StringLit(_))
                || inner_r == TypeIR::Number && matches!(expr, ExprIR::NumberLit(_))
                || inner_r == TypeIR::Bool && matches!(expr, ExprIR::BoolLit(_))
                || inner_code != emitted
            {
                return format!("Some({inner_code})");
            }
        }
        return emitted;
    }

    // Expected concrete non-Option `T`.
    let ew = operand_wrap(&emitted);
    if matches!(act, Some(TypeIR::Option(_))) || (act.is_none() && is_option_expr(expr, ctx, scope)) {
        if let Some(ref a) = act
            && let TypeIR::Option(act_inner) = a
        {
            let act_inner_r = ctx.resolve_alias(act_inner);
            if act_inner_r == &exp {
                return format!("{ew}.unwrap_or_default()");
            }
            if matches!(act_inner_r, TypeIR::JsonValue | TypeIR::Any) {
                return match exp {
                    TypeIR::String => format!(
                        "{ew}.as_ref().map(|__v| js_as_string(__v)).unwrap_or_default()"
                    ),
                    TypeIR::Number => format!(
                        "{ew}.as_ref().map(|__v| js_as_f64(__v)).unwrap_or(0.0_f64)"
                    ),
                    TypeIR::Bool => format!(
                        "{ew}.as_ref().map(|__v| js_value_truthy(__v)).unwrap_or(false)"
                    ),
                    _ if is_serde_type(&exp, ctx) => {
                        let exp_t = type_ir_to_rust_in_ctx(expected, ctx);
                        format!(
                            "{ew}.and_then(|__v| serde_json::from_value::<{exp_t}>(__v).ok()).unwrap_or_default()"
                        )
                    }
                    _ => emitted,
                };
            }
            return match act_inner_r {
                TypeIR::String if matches!(exp, TypeIR::Number) => format!(
                    "{ew}.map(|__s| __s.trim().parse::<f64>().unwrap_or(0.0_f64)).unwrap_or(0.0_f64)"
                ),
                TypeIR::String if matches!(exp, TypeIR::Bool) => {
                    format!("(!{ew}.unwrap_or_default().is_empty())")
                }
                TypeIR::Number if matches!(exp, TypeIR::String) => {
                    format!("{ew}.map(|__n| __n.to_string()).unwrap_or_default()")
                }
                _ if ty_has_default(&exp, ctx) => format!("{ew}.unwrap_or_default()"),
                _ => emitted,
            };
        }
        if ty_has_default(&exp, ctx) {
            return format!("{ew}.unwrap_or_default()");
        }
        return emitted;
    }

    // Both concrete non-Option: cross-primitive conversions.
    if matches!(act, Some(TypeIR::JsonValue | TypeIR::Any)) {
        if let Some(c) = value_to_non_option_code(&emitted, expected, &exp, ctx) {
            return c;
        }
        return emitted;
    }
    coerce_non_option_to_concrete(expr, emitted, &exp, act.as_ref(), ctx)
}

fn emit_null_equality(op: BinaryOp, other: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let ty = infer_expr_type(other, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let x = emit_expr(other, ctx, scope);
    if x == "None" {
        return if op == BinaryOp::Eq { "true" } else { "false" }.to_string();
    }
    if matches!(ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
        return if op == BinaryOp::Eq {
            format!("{}.is_null()", operand_wrap(&x))
        } else {
            format!("!{}.is_null()", operand_wrap(&x))
        };
    }
    if matches!(ty, Some(TypeIR::Option(_))) || is_option_expr(other, ctx, scope) {
        let method = if op == BinaryOp::Eq {
            "is_none"
        } else {
            "is_some"
        };
        return format!("{}.{method}()", operand_wrap(&x));
    }
    if ty.is_none() {
        return if op == BinaryOp::Eq {
            format!("rusty_runtime::js_web::js_is_nullish(&({x}))")
        } else {
            format!("!rusty_runtime::js_web::js_is_nullish(&({x}))")
        };
    }
    if matches!(
        ty,
        Some(
            TypeIR::String
                | TypeIR::Number
                | TypeIR::Bool
                | TypeIR::Array(_)
                | TypeIR::Map(_, _)
                | TypeIR::Tuple(_)
                | TypeIR::Named(_)
                | TypeIR::InlineStruct(_)
                | TypeIR::Callback { .. }
        )
    ) {
        let lit = if op == BinaryOp::Eq { "false" } else { "true" };
        let has_side_effect = matches!(
            other,
            ExprIR::Call { .. }
                | ExprIR::MethodCall { .. }
                | ExprIR::New { .. }
                | ExprIR::Update { .. }
                | ExprIR::Await(_)
        );
        return if has_side_effect {
            format!("{{ let _ = {x}; {lit} }}")
        } else {
            lit.to_string()
        };
    }
    let method = if op == BinaryOp::Eq {
        "is_none"
    } else {
        "is_some"
    };
    format!("{x}.{method}()")
}

fn emit_equality(
    op: BinaryOp,
    left: &ExprIR,
    right: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let sym = if op == BinaryOp::Eq { "==" } else { "!=" };

    if matches!(right, ExprIR::NullLit) {
        return emit_null_equality(op, left, ctx, scope);
    }
    if matches!(left, ExprIR::NullLit) {
        return emit_null_equality(op, right, ctx, scope);
    }

    if let ExprIR::StringLit(s) = right {
        let esc = escape_rust_string(s);
        let x = emit_expr(left, ctx, scope);
        let other_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        let xw = operand_wrap(&x);
        if matches!(other_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            return format!("({xw}.as_str() {sym} Some(\"{esc}\"))");
        }
        if matches!(
            other_ty,
            Some(TypeIR::Option(ref inner))
                if matches!(ctx.resolve_alias(inner), TypeIR::JsonValue | TypeIR::Any)
        ) {
            return format!("({xw}.as_ref().and_then(|__v| __v.as_str()) {sym} Some(\"{esc}\"))");
        }
        if is_option_expr(left, ctx, scope) {
            return format!("({xw}.as_deref() {sym} Some(\"{esc}\"))");
        }
        if matches!(other_ty, Some(TypeIR::String)) {
            return format!("({xw}.as_str() {sym} \"{esc}\")");
        }
        let xo = emit_expr_owned(left, ctx, scope);
        return format!(
            "(js_as_string(&serde_json::to_value(&({xo})).unwrap_or(serde_json::Value::Null)) {sym} \"{esc}\")"
        );
    }
    if let ExprIR::StringLit(s) = left {
        let esc = escape_rust_string(s);
        let x = emit_expr(right, ctx, scope);
        let other_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        let xw = operand_wrap(&x);
        if matches!(other_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            return format!("({xw}.as_str() {sym} Some(\"{esc}\"))");
        }
        if matches!(
            other_ty,
            Some(TypeIR::Option(ref inner))
                if matches!(ctx.resolve_alias(inner), TypeIR::JsonValue | TypeIR::Any)
        ) {
            return format!("({xw}.as_ref().and_then(|__v| __v.as_str()) {sym} Some(\"{esc}\"))");
        }
        if is_option_expr(right, ctx, scope) {
            return format!("({xw}.as_deref() {sym} Some(\"{esc}\"))");
        }
        if matches!(other_ty, Some(TypeIR::String)) {
            return format!("(\"{esc}\" {sym} {xw}.as_str())");
        }
        let xo = emit_expr_owned(right, ctx, scope);
        return format!(
            "(\"{esc}\" {sym} js_as_string(&serde_json::to_value(&({xo})).unwrap_or(serde_json::Value::Null)))"
        );
    }

    let l_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let r_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let left_opt = is_option_expr(left, ctx, scope);
    let right_opt = is_option_expr(right, ctx, scope);
    if left_opt && !right_opt {
        let l = emit_expr_owned(left, ctx, scope);
        let r = emit_expr_owned(right, ctx, scope);
        if let Some(TypeIR::Option(inner)) = &l_ty {
            let r_s = scope.with_expected_type(Some(inner.as_ref().clone()));
            let r = coerce_emitted_to_expected(right, r, inner, ctx, &r_s);
            return format!("({l} {sym} Some({r}))");
        }
        return format!("({l} {sym} Some({r}))");
    }
    if !left_opt && right_opt {
        let l = emit_expr_owned(left, ctx, scope);
        let r = emit_expr_owned(right, ctx, scope);
        if let Some(TypeIR::Option(inner)) = &r_ty {
            let l_s = scope.with_expected_type(Some(inner.as_ref().clone()));
            let l = coerce_emitted_to_expected(left, l, inner, ctx, &l_s);
            return format!("(Some({l}) {sym} {r})");
        }
        return format!("(Some({l}) {sym} {r})");
    }
    if left_opt && right_opt {
        let l = emit_expr_owned(left, ctx, scope);
        let r = emit_expr_owned(right, ctx, scope);
        if let (Some(lt), Some(rt)) = (&l_ty, &r_ty)
            && lt != rt
        {
            let r_s = scope.with_expected_type(Some(lt.clone()));
            let r = coerce_emitted_to_expected(right, r, lt, ctx, &r_s);
            return format!("({l} {sym} {r})");
        }
        return format!("({l} {sym} {r})");
    }

    let l = emit_expr(left, ctx, scope);
    let r = emit_expr(right, ctx, scope);
    let lw = operand_wrap(&l);
    let rw = operand_wrap(&r);
    match (l_ty.as_ref(), r_ty.as_ref()) {
        (Some(TypeIR::JsonValue | TypeIR::Any), Some(TypeIR::String)) => {
            format!("(js_as_string(&{lw}) {sym} {r})")
        }
        (Some(TypeIR::String), Some(TypeIR::JsonValue | TypeIR::Any)) => {
            format!("({l} {sym} js_as_string(&{rw}))")
        }
        (Some(TypeIR::JsonValue | TypeIR::Any), Some(TypeIR::Number)) => {
            format!("(js_as_f64(&{lw}) {sym} {r})")
        }
        (Some(TypeIR::Number), Some(TypeIR::JsonValue | TypeIR::Any)) => {
            format!("({l} {sym} js_as_f64(&{rw}))")
        }
        (Some(TypeIR::JsonValue | TypeIR::Any), Some(TypeIR::Bool)) => {
            format!("(js_value_truthy(&{lw}) {sym} {r})")
        }
        (Some(TypeIR::Bool), Some(TypeIR::JsonValue | TypeIR::Any)) => {
            format!("({l} {sym} js_value_truthy(&{rw}))")
        }
        (Some(TypeIR::JsonValue | TypeIR::Any), Some(TypeIR::JsonValue | TypeIR::Any)) => {
            format!("({l} {sym} {r})")
        }
        (Some(TypeIR::String), Some(TypeIR::Number)) => {
            format!("(({lw}.trim().parse::<f64>().unwrap_or(f64::NAN)) {sym} {r})")
        }
        (Some(TypeIR::Number), Some(TypeIR::String)) => {
            format!("({l} {sym} {rw}.trim().parse::<f64>().unwrap_or(f64::NAN))")
        }
        (Some(TypeIR::JsonValue | TypeIR::Any), Some(TypeIR::Option(_)))
        | (Some(TypeIR::Option(_)), Some(TypeIR::JsonValue | TypeIR::Any)) => {
            // One side is JSON value and other Option: compare as JSON values.
            format!(
                "(serde_json::to_value(&({l})).unwrap_or(serde_json::Value::Null) {sym} serde_json::to_value(&({r})).unwrap_or(serde_json::Value::Null))"
            )
        }
        _ => format!("(({l}) {sym} ({r}))"),
    }
}

fn single_literal_template(parts: &[TemplatePart]) -> Option<&str> {
    match parts {
        [] => Some(""),
        [TemplatePart::Literal(s)] => Some(s.as_str()),
        _ => None,
    }
}

fn emit_template(parts: &[TemplatePart], ctx: &CodegenCtx, scope: &Scope) -> String {
    if let Some(plain) = single_literal_template(parts) {
        return format!("\"{}\".to_string()", escape_rust_string(plain));
    }

    let t_scope = scope.with_expected_type(None);
    let mut fmt = String::new();
    let mut args = Vec::new();
    for part in parts {
        match part {
            TemplatePart::Literal(s) => fmt.push_str(&escape_format_literal(s)),
            TemplatePart::Expr(e) => {
                fmt.push_str("{}");
                args.push(emit_display_arg(e, ctx, &t_scope));
            }
        }
    }
    if args.is_empty() {
        format!("\"{fmt}\".to_string()")
    } else {
        format!("format!(\"{fmt}\", {})", args.join(", "))
    }
}

fn try_expr_to_json_value(expr: &ExprIR) -> Option<serde_json::Value> {
    match expr {
        ExprIR::NullLit => Some(serde_json::Value::Null),
        ExprIR::BoolLit(b) => Some(serde_json::Value::Bool(*b)),
        ExprIR::NumberLit(n) => {
            if !n.is_finite() {
                return None;
            }
            let normalized = if *n == 0.0 { 0.0 } else { *n };
            serde_json::Number::from_f64(normalized).map(serde_json::Value::Number)
        }
        ExprIR::Unary {
            op: UnaryOp::Neg,
            operand,
        } => {
            if let ExprIR::NumberLit(n) = operand.as_ref() {
                let v = -*n;
                if !v.is_finite() {
                    return None;
                }
                let normalized = if v == 0.0 { 0.0 } else { v };
                serde_json::Number::from_f64(normalized).map(serde_json::Value::Number)
            } else {
                None
            }
        }
        ExprIR::StringLit(s) => Some(serde_json::Value::String(s.clone())),
        ExprIR::ArrayLit(items) => try_array_items_to_json(items),
        ExprIR::ObjectLit {
            spread: None,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } if extra_spreads.is_empty() && computed_fields.is_empty() => {
            try_object_fields_to_json(fields)
        }
        _ => None,
    }
}

fn try_array_items_to_json(items: &[SpreadItem]) -> Option<serde_json::Value> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let SpreadItem::Item(e) = item else {
            return None;
        };
        out.push(try_expr_to_json_value(e)?);
    }
    Some(serde_json::Value::Array(out))
}

fn try_object_fields_to_json(fields: &[rusty_ir::ObjectFieldIR]) -> Option<serde_json::Value> {
    let mut map = serde_json::Map::with_capacity(fields.len());
    for f in fields {
        map.insert(f.key.clone(), try_expr_to_json_value(&f.value)?);
    }
    Some(serde_json::Value::Object(map))
}

fn emit_array_lit(items: &[SpreadItem], ctx: &CodegenCtx, scope: &Scope) -> String {
    if scope.expected_type.as_ref().is_some_and(|t| is_json_type(t, ctx)) {
        if items.is_empty() {
            return "serde_json::Value::Array(Vec::new())".to_string();
        }
        if let Some(json_val) = try_array_items_to_json(items)
            && let Ok(json_str) = serde_json::to_string(&json_val)
        {
            return format!(
                "serde_json::from_str::<serde_json::Value>({}).unwrap()",
                rust_raw_string(&json_str)
            );
        }
        let elem_scope = scope.with_expected_type(Some(TypeIR::JsonValue));
        let mut stmts = vec![format!(
            "let mut __arr = Vec::<serde_json::Value>::with_capacity({});",
            items.len()
        )];
        for item in items {
            match item {
                SpreadItem::Spread(e) => {
                    let s_code = emit_expr(e, ctx, scope);
                    let is_set = infer_expr_type(e, ctx, scope)
                        .map(|t| ctx.resolve_alias(&t).clone())
                        .as_ref()
                        .is_some_and(is_js_set_ty);
                    if is_set {
                        stmts.push(format!(
                            "__arr.extend(({s_code}).0.iter().map(|__x| serde_json::to_value(__x).unwrap_or(serde_json::Value::Null)));"
                        ));
                    } else if expr_supports_serialize(e, ctx, scope) {
                        stmts.push(format!(
                            "if let serde_json::Value::Array(__a) = serde_json::to_value(&{s_code}).unwrap_or(serde_json::Value::Null) {{ __arr.extend(__a); }}"
                        ));
                    }
                }
                SpreadItem::Item(e) => {
                    let v_code = emit_expr_owned(e, ctx, &elem_scope);
                    let v_coerced =
                        coerce_emitted_to_expected(e, v_code, &TypeIR::JsonValue, ctx, &elem_scope);
                    stmts.push(format!("__arr.push({v_coerced});"));
                }
            }
        }
        stmts.push("serde_json::Value::Array(__arr)".to_string());
        return format!("{{ {} }}", stmts.join(" "));
    }

    if items.is_empty() {
        return "Vec::new()".to_string();
    }

    // Emit a Rust tuple literal `(a, b)` when the expected type is `TypeIR::Tuple`.
    let resolved_expected = scope.expected_type.as_ref().map(|t| ctx.resolve_alias(t));
    let tuple_types: Option<&Vec<TypeIR>> = match resolved_expected {
        Some(TypeIR::Tuple(et)) => Some(et),
        _ => None,
    };
    let can_emit_tuple = tuple_types.is_some_and(|et| {
        items.iter().all(|i| matches!(i, SpreadItem::Item(_)))
            && items.len() <= et.len()
            && et[items.len()..].iter().all(|t| is_option_type(t, ctx))
    });
    if can_emit_tuple {
        let Some(TypeIR::Tuple(elem_types)) = resolved_expected else {
            return "Vec::new()".to_string();
        };
        let mut emitted = items
            .iter()
            .zip(elem_types.iter())
            .filter_map(|(item, ty)| match item {
                SpreadItem::Item(e) => {
                    let s = scope.with_expected_type(Some(ty.clone()));
                    let raw = emit_expr_owned(e, ctx, &s);
                    Some(coerce_emitted_to_expected(e, raw, ty, ctx, &s))
                }
                SpreadItem::Spread(_) => None,
            })
            .collect::<Vec<_>>();
        for ty in elem_types.iter().skip(items.len()) {
            emitted.push(if is_option_type(ty, ctx) {
                "None".to_string()
            } else {
                "Default::default()".to_string()
            });
        }
        if emitted.len() == 1 {
            return format!("({},)", emitted[0]);
        }
        return format!("({})", emitted.join(", "));
    }

    let elem_ty = match resolved_expected {
        Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
        _ => {
            let mut first: Option<TypeIR> = None;
            let mut mixed = false;
            for it in items {
                let SpreadItem::Item(e) = it else { continue };
                let t = infer_expr_type(e, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                match (&first, &t) {
                    (None, Some(t)) => first = Some(t.clone()),
                    (Some(a), Some(b)) if a == b => {}
                    (_, Some(_)) => mixed = true,
                    _ => {}
                }
            }
            if mixed {
                Some(TypeIR::JsonValue)
            } else {
                first
            }
        }
    };
    let elem_scope = scope.with_expected_type(elem_ty.clone());

    let has_spread = items.iter().any(|i| matches!(i, SpreadItem::Spread(_)));
    if !has_spread {
        let emitted = items
            .iter()
            .filter_map(|i| match i {
                SpreadItem::Item(e) => {
                    let raw = emit_expr_owned(e, ctx, &elem_scope);
                    Some(match &elem_ty {
                        Some(et) => coerce_emitted_to_expected(e, raw, et, ctx, &elem_scope),
                        None => raw,
                    })
                }
                SpreadItem::Spread(_) => None,
            })
            .collect::<Vec<_>>();
        return format!("vec![{}]", emitted.join(", "));
    }

    let elem_r = elem_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    let any_json_spread = items.iter().any(|i| match i {
        SpreadItem::Spread(e) => matches!(
            infer_expr_type(e, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()),
            Some(TypeIR::JsonValue | TypeIR::Any)
        ),
        SpreadItem::Item(_) => false,
    });
    let vec_of_json = matches!(elem_r, Some(TypeIR::JsonValue | TypeIR::Any))
        || (elem_r.is_none() && any_json_spread);
    let item_scope = if vec_of_json {
        scope.with_expected_type(Some(TypeIR::JsonValue))
    } else {
        elem_scope.clone()
    };
    let vec_decl = if vec_of_json {
        "let mut __v: Vec<serde_json::Value> = Vec::new();".to_string()
    } else { match &elem_ty {
        Some(et) if !is_json_type(et, ctx) => {
            format!(
                "let mut __v: Vec<{}> = Vec::new();",
                type_ir_to_rust_in_ctx(et, ctx)
            )
        }
        Some(_) => "let mut __v: Vec<serde_json::Value> = Vec::new();".to_string(),
        None => "let mut __v = Vec::new();".to_string(),
    }};
    let mut stmts = vec![vec_decl];
    for item in items {
        match item {
            SpreadItem::Spread(e) => {
                let s_ref = emit_expr(e, ctx, scope);
                let s_ty = infer_expr_type(e, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone());
                match s_ty {
                    Some(TypeIR::JsonValue | TypeIR::Any) => match &elem_r {
                        Some(TypeIR::Number) => stmts.push(format!(
                            "__v.extend(js_iter(&{s_ref}).iter().map(|__x| js_as_f64(__x)));"
                        )),
                        Some(TypeIR::String) => stmts.push(format!(
                            "__v.extend(js_iter(&{s_ref}).iter().map(|__x| js_as_string(__x)));"
                        )),
                        Some(TypeIR::Bool) => stmts.push(format!(
                            "__v.extend(js_iter(&{s_ref}).iter().map(|__x| js_value_truthy(__x)));"
                        )),
                        Some(et) if is_serde_type(et, ctx) => {
                            let rt = type_ir_to_rust_in_ctx(et, ctx);
                            stmts.push(format!(
                                "__v.extend(js_iter(&{s_ref}).iter().filter_map(|__x| serde_json::from_value::<{rt}>(__x.clone()).ok()));"
                            ));
                        }
                        _ => stmts.push(format!(
                            "__v.extend(js_iter(&{s_ref}).iter().cloned());"
                        )),
                    },
                    Some(TypeIR::Named(ref n)) if n == "JsSet" || n.starts_with("JsSet<") => {
                        stmts.push(format!("__v.extend(({s_ref}).0.iter().cloned());"));
                    }
                    Some(TypeIR::Named(ref n))
                        if matches!(
                            n.as_str(),
                            "Float32Array" | "Uint8Array" | "Float64Array"
                        ) =>
                    {
                        stmts.push(format!("__v.extend(({s_ref}).0.iter().cloned());"));
                    }
                    Some(TypeIR::Option(inner_t))
                        if matches!(ctx.resolve_alias(&inner_t), TypeIR::Array(_)) =>
                    {
                        let s_own = emit_expr_owned(e, ctx, scope);
                        stmts.push(format!(
                            "__v.extend(({s_own}.clone().unwrap_or_default()).into_iter());"
                        ));
                    }
                    _ => {
                        let s_own = emit_expr_owned(e, ctx, scope);
                        stmts.push(format!("__v.extend({s_own});"));
                    }
                }
            }
            SpreadItem::Item(e) => {
                let raw = emit_expr_owned(e, ctx, &item_scope);
                let val = if vec_of_json {
                    coerce_emitted_to_expected(e, raw, &TypeIR::JsonValue, ctx, &item_scope)
                } else if let Some(et) = &elem_ty {
                    coerce_emitted_to_expected(e, raw, et, ctx, &item_scope)
                } else {
                    raw
                };
                stmts.push(format!("__v.push({val});"));
            }
        }
    }
    stmts.push("__v".to_string());
    format!("{{ {} }}", stmts.join(" "))
}

fn emit_object_lit(
    type_hint: Option<&str>,
    spread: Option<&ExprIR>,
    extra_spreads: &[ExprIR],
    fields: &[rusty_ir::ObjectFieldIR],
    computed_fields: &[(ExprIR, ExprIR)],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    // Unwrap Option<T> expected type so returning/assigning an object literal into Option<Struct>
    // emits `Some(Struct { ... })`.
    let (wrap_some, unwrapped_expected) = match &scope.expected_type {
        Some(TypeIR::Option(inner)) => (true, Some(inner.as_ref().clone())),
        other => (false, other.clone()),
    };

    // Emit HashMap construction when expected type is `TypeIR::Map(k, v)`.
    if let Some(TypeIR::Map(k_ty, v_ty)) = &unwrapped_expected
        && spread.is_none()
        && extra_spreads.is_empty()
        && computed_fields.is_empty()
    {
        let map_code = if fields.is_empty() {
            "HashMap::new()".to_string()
        } else {
            let val_scope = scope.with_expected_type(Some(v_ty.as_ref().clone()));
            let key_is_num = matches!(ctx.resolve_alias(k_ty), TypeIR::Number);
            let pairs = fields
                .iter()
                .map(|f| {
                    let key_code = if key_is_num {
                        let n: f64 = f.key.parse().unwrap_or(0.0);
                        format!("({n:?}_f64 as i64)")
                    } else {
                        format!("\"{}\".to_string()", escape_rust_string(&f.key))
                    };
                    let v_raw = emit_expr_owned(&f.value, ctx, &val_scope);
                    let v_code = if matches!(ctx.resolve_alias(v_ty), TypeIR::Any) {
                        v_raw
                    } else {
                        coerce_emitted_to_expected(&f.value, v_raw, v_ty, ctx, &val_scope)
                    };
                    format!("({key_code}, {v_code})")
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("HashMap::from([{pairs}])")
        };
        return if wrap_some {
            format!("Some({map_code})")
        } else {
            map_code
        };
    }

    let has_dynamic_shape = !extra_spreads.is_empty() || !computed_fields.is_empty();
    let resolved_name = if has_dynamic_shape {
        None
    } else {
        type_hint
            .map(str::to_string)
            .or_else(|| match &unwrapped_expected {
                Some(TypeIR::Named(n)) if ctx.struct_fields.contains_key(n) => Some(n.clone()),
                Some(TypeIR::InlineStruct(fs)) => Some(inline_struct_name(fs)),
                _ => None,
            })
            .or_else(|| {
                spread.and_then(|s| match infer_expr_type(s, ctx, scope) {
                    Some(TypeIR::Named(n)) if ctx.struct_fields.contains_key(&n) => Some(n),
                    Some(TypeIR::InlineStruct(fs)) => Some(inline_struct_name(&fs)),
                    _ => None,
                })
            })
    };

    if let Some(struct_name) = resolved_name {
        let rust_struct = ctx.rust_type_path(&struct_name);
        let struct_fields = ctx.resolve_struct_fields(&struct_name);
        let mut emitted_fields = Vec::new();
        let mut provided_keys = HashSet::new();

        for field in fields {
            let field_info = ctx.lookup_struct_field(&struct_name, &field.key);
            let rust_field = field_info
                .map(|f| f.rust_name.clone())
                .unwrap_or_else(|| var_ident(&field.key));
            provided_keys.insert(rust_field.clone());

            let expected_field_ty = field_info.map(|info| {
                if info.optional && !is_option_type(&info.ty, ctx) {
                    TypeIR::Option(Box::new(info.ty.clone()))
                } else {
                    info.ty.clone()
                }
            });
            let field_scope = scope.with_expected_type(expected_field_ty.clone());
            let is_cb_field = field_info.is_some_and(|info| {
                matches!(ctx.resolve_alias(&info.ty), TypeIR::Callback { .. })
                    || matches!(ctx.resolve_alias(&info.ty), TypeIR::Option(inner) if matches!(ctx.resolve_alias(inner), TypeIR::Callback { .. }))
            });
            let raw_val = if let Some(info) = field_info
                && is_cb_field
                && matches!(field.value, ExprIR::ArrowFn { .. })
            {
                let (cb_params, cb_ret) = match ctx.resolve_alias(&info.ty) {
                    TypeIR::Callback { params, ret } => (params.as_slice(), Some(ret.as_ref())),
                    TypeIR::Option(inner) => match ctx.resolve_alias(inner) {
                        TypeIR::Callback { params, ret } => {
                            (params.as_slice(), Some(ret.as_ref()))
                        }
                        _ => (&[][..], None),
                    },
                    _ => (&[][..], None),
                };
                emit_callback_wrapper_for_arrow(&field.value, cb_params, cb_ret, ctx, &field_scope)
            } else {
                emit_expr_owned(&field.value, ctx, &field_scope)
            };
            let val = if let Some(info) = field_info {
                let is_boxed = ctx
                    .boxed_fields
                    .contains(&(type_ident(&struct_name), rust_field.clone()))
                    || ctx
                        .boxed_fields
                        .contains(&(struct_name.clone(), rust_field.clone()));
                if is_boxed {
                    let field_opt = info.optional || matches!(info.ty, TypeIR::Option(_));
                    let adjusted = if !field_opt
                        && !matches!(info.ty, TypeIR::Any | TypeIR::JsonValue)
                        && is_option_expr(&field.value, ctx, scope)
                        && !matches!(field.value, ExprIR::NullLit)
                    {
                        format!("({raw_val}).unwrap_or_default()")
                    } else {
                        raw_val
                    };
                    let wrapped = wrap_optional_value(
                        &field.value,
                        adjusted,
                        field_opt,
                        &info.ty,
                        ctx,
                        &field_scope,
                    );
                    if field_opt {
                        if wrapped == "None" {
                            wrapped
                        } else if let Some(inner) = unwrap_outer_some(&wrapped) {
                            format!("Some(Box::new({inner}))")
                        } else if is_option_expr(&field.value, ctx, scope) {
                            format!("({wrapped}).map(Box::new)")
                        } else {
                            format!("Some(Box::new({wrapped}))")
                        }
                    } else {
                        format!("Box::new({wrapped})")
                    }
                } else if let Some(ref exp_ty) = expected_field_ty {
                    coerce_emitted_to_expected(&field.value, raw_val, exp_ty, ctx, &field_scope)
                } else {
                    raw_val
                }
            } else {
                raw_val
            };
            emitted_fields.push(format!("{rust_field}: {val}"));
        }

        if let Some(spread_expr) = spread {
            emitted_fields.push(format!("..{}", emit_expr_owned(spread_expr, ctx, scope)));
        } else if let Some(all_fields) = struct_fields {
            let missing_any = all_fields
                .iter()
                .any(|f| !provided_keys.contains(&f.rust_name));
            if missing_any {
                if struct_fields_support_default(all_fields, ctx) {
                    emitted_fields.push(format!("..{rust_struct}::default()"));
                } else {
                    for f in all_fields {
                        if !provided_keys.contains(&f.rust_name) {
                            let default_val = if f.optional || matches!(f.ty, TypeIR::Option(_)) {
                                "None".to_string()
                            } else {
                                "Default::default()".to_string()
                            };
                            emitted_fields.push(format!("{}: {default_val}", f.rust_name));
                        }
                    }
                }
            }
        }

        let lit = if emitted_fields.is_empty() {
            format!("{rust_struct}::default()")
        } else {
            format!("{rust_struct} {{ {} }}", emitted_fields.join(", "))
        };
        return if wrap_some {
            format!("Some({lit})")
        } else {
            lit
        };
    }

    if spread.is_none()
        && extra_spreads.is_empty()
        && computed_fields.is_empty()
        && fields.is_empty()
    {
        return "serde_json::Value::Object(serde_json::Map::new())".to_string();
    }

    if spread.is_none()
        && extra_spreads.is_empty()
        && computed_fields.is_empty()
        && let Some(json_val) = try_object_fields_to_json(fields)
        && let Ok(json_str) = serde_json::to_string(&json_val)
    {
        return format!(
            "serde_json::from_str::<serde_json::Value>({}).unwrap()",
            rust_raw_string(&json_str)
        );
    }

    let json_scope = scope.with_expected_type(Some(TypeIR::JsonValue));
    let mut stmts = if spread.is_none() && extra_spreads.is_empty() {
        vec![format!(
            "let mut __map = serde_json::Map::with_capacity({});",
            fields.len() + computed_fields.len()
        )]
    } else {
        vec!["let mut __map = serde_json::Map::new();".to_string()]
    };
    for s in spread.into_iter().chain(extra_spreads.iter()) {
        if expr_supports_serialize(s, ctx, scope) {
            let s_code = emit_expr(s, ctx, scope);
            stmts.push(format!(
                "if let serde_json::Value::Object(__o) = serde_json::to_value(&{s_code}).unwrap_or(serde_json::Value::Null) {{ __map.extend(__o); }}"
            ));
        }
    }
    for f in fields {
        let v_raw = emit_expr_owned(&f.value, ctx, &json_scope);
        let v_code = coerce_emitted_to_expected(
            &f.value,
            v_raw,
            &TypeIR::JsonValue,
            ctx,
            &json_scope,
        );
        stmts.push(format!(
            "__map.insert(\"{}\".to_string(), {v_code});",
            escape_rust_string(&f.key)
        ));
    }
    for (k, v) in computed_fields {
        let k_code = emit_expr_as_str(k, ctx, scope);
        let v_raw = emit_expr_owned(v, ctx, &json_scope);
        let v_code = coerce_emitted_to_expected(v, v_raw, &TypeIR::JsonValue, ctx, &json_scope);
        stmts.push(format!(
            "__map.insert({k_code}.to_string(), {v_code});"
        ));
    }
    stmts.push("serde_json::Value::Object(__map)".to_string());
    format!("{{ {} }}", stmts.join(" "))
}

fn unwrap_outer_some(s: &str) -> Option<&str> {
    let inner = s.strip_prefix("Some(")?.strip_suffix(')')?;
    let mut depth = 0i32;
    for ch in inner.chars() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth == 0 { Some(inner) } else { None }
}

pub fn wrap_optional_value(
    expr: &ExprIR,
    emitted: String,
    optional: bool,
    ty: &TypeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    if !optional {
        return emitted;
    }
    if emitted == "None" || emitted.starts_with("Some(") {
        return emitted;
    }
    if matches!(expr, ExprIR::NullLit) || is_option_expr(expr, ctx, scope) {
        emitted
    } else if matches!(ty, TypeIR::Option(_)) || optional {
        format!("Some({emitted})")
    } else {
        emitted
    }
}

fn emit_callback_wrapper_for_arrow(
    expr: &ExprIR,
    expected_params: &[TypeIR],
    expected_ret: Option<&TypeIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let ExprIR::ArrowFn { params, body, .. } = expr else {
        return emit_expr_owned(expr, ctx, scope);
    };
    let returns_value = expected_ret
        .is_some_and(|ret| !matches!(ctx.resolve_alias(ret), TypeIR::Void | TypeIR::Null));
    let mut bound = HashSet::new();
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    inner_scope.try_return_mode = TryReturnMode::None;
    inner_scope.in_effect = false;
    inner_scope.return_type = if returns_value {
        expected_ret.cloned()
    } else {
        None
    };
    inner_scope.expected_type = if returns_value {
        expected_ret.cloned()
    } else {
        None
    };
    // `Callback::new(move |...| { ... })` is always a synchronous closure in Rust.
    inner_scope.in_async = false;
    let mut clones = Vec::new();
    let body_uses_this = match body {
        ArrowBody::Expr(e) => expr_references_this(e),
        ArrowBody::Block(stmts) => stmts_reference_this(stmts),
    };
    if scope.in_class.is_some() && body_uses_this {
        let cur_self = scope.self_ident();
        clones.push(format!("let __this = {cur_self}.clone();"));
        inner_scope.class_self_ident = Some("__this".to_string());
    }
    let param_pat = if params.is_empty() {
        "_: ()".to_string()
    } else if params.len() == 1 {
        let p = &params[0];
        let rp = var_ident(&p.name);
        let pty = p.ty.clone().or_else(|| expected_params.first().cloned());
        bound.insert(p.name.clone());
        bound.insert(rp.clone());
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rp.clone(),
                kind: VarKind::LambdaParam,
                ty: pty.clone(),
                is_fetch_response: false,
            },
        );
        if let Some(t) = pty {
            format!("{rp}: {}", type_ir_to_rust_in_ctx(&t, ctx))
        } else {
            rp
        }
    } else {
        let mut names = Vec::new();
        let mut tys = Vec::new();
        let mut all_typed = true;
        for (i, p) in params.iter().enumerate() {
            let rp = var_ident(&p.name);
            let pty = p.ty.clone().or_else(|| expected_params.get(i).cloned());
            bound.insert(p.name.clone());
            bound.insert(rp.clone());
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rp.clone(),
                    kind: VarKind::LambdaParam,
                    ty: pty.clone(),
                    is_fetch_response: false,
                },
            );
            names.push(rp);
            if let Some(t) = pty {
                tys.push(type_ir_to_rust_in_ctx(&t, ctx));
            } else {
                all_typed = false;
            }
        }
        if all_typed {
            format!("({}): ({})", names.join(", "), tys.join(", "))
        } else {
            format!("({})", names.join(", "))
        }
    };
    let free = match body {
        ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
        ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
    };
    clones.extend(clone_preamble(&free, scope));
    let body_code = match body {
        ArrowBody::Expr(e) if returns_value => {
            let val = emit_expr_owned(e, ctx, &inner_scope);
            if let Some(rt) = expected_ret {
                coerce_emitted_to_expected(e, val, rt, ctx, &inner_scope)
            } else {
                val
            }
        }
        ArrowBody::Expr(e) => format!("{};", emit_expr(e, ctx, &inner_scope)),
        ArrowBody::Block(stmts) => {
            let mutables = find_reassigned_locals(stmts);
            let block_code = emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 0);
            if returns_value && !stmts_always_return(stmts) && let Some(rt) = expected_ret {
                let tail = match ctx.resolve_alias(rt) {
                    TypeIR::JsonValue | TypeIR::Any => "serde_json::Value::Null",
                    TypeIR::Option(_) => "None",
                    _ => "Default::default()",
                };
                format!("{block_code}\n{tail}")
            } else {
                block_code
            }
        }
    };
    if clones.is_empty() {
        format!("Callback::new(move |{param_pat}| {{ {body_code} }})")
    } else {
        format!(
            "Callback::new({{ {} move |{param_pat}| {{ {body_code} }} }})",
            clones.join(" ")
        )
    }
}

/// Iterator expression yielding owned items from a `Value`, `JsSet`, typed array, or `Vec` source.
fn emit_cloned_iter_over(expr_ir: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let code = emit_expr(expr_ir, ctx, scope);
    emit_cloned_iter_over_code(expr_ir, &code, ctx, scope)
}

fn emit_cloned_iter_over_code(
    expr_ir: &ExprIR,
    code: &str,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let ty = infer_expr_type(expr_ir, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    match ty {
        Some(TypeIR::JsonValue | TypeIR::Any) => format!("js_iter(&{code}).iter().cloned()"),
        Some(TypeIR::Named(ref n)) if n == "JsSet" || n.starts_with("JsSet<") => {
            format!("({code}).0.iter().cloned()")
        }
        Some(TypeIR::Named(ref n))
            if matches!(n.as_str(), "Float32Array" | "Uint8Array" | "Float64Array") =>
        {
            format!("({code}).0.iter().cloned()")
        }
        _ => format!("({code}).iter().cloned()"),
    }
}

/// Statement extending a `Vec<f64>` (`target`) with values from a spread source.
fn emit_f64_spread_extend(
    target: &str,
    inner: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let code = emit_expr(inner, ctx, scope);
    let ty = infer_expr_type(inner, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let ty_unwrapped = match &ty {
        Some(TypeIR::Option(inner_t)) => Some(ctx.resolve_alias(inner_t).clone()),
        other => other.clone(),
    };
    match ty_unwrapped {
        Some(TypeIR::JsonValue | TypeIR::Any) => format!(
            "{target}.extend(js_iter(&{code}).iter().map(|__v| js_as_f64(__v)));"
        ),
        Some(TypeIR::Array(ref elem))
            if matches!(ctx.resolve_alias(elem), TypeIR::JsonValue | TypeIR::Any) =>
        {
            let iter_src = if matches!(ty, Some(TypeIR::Option(_))) {
                format!("({code}.clone().unwrap_or_default())")
            } else {
                format!("({code})")
            };
            format!("{target}.extend({iter_src}.iter().map(|__v| js_as_f64(__v)));")
        }
        Some(TypeIR::Named(ref n))
            if matches!(n.as_str(), "Float32Array" | "Uint8Array" | "Float64Array") =>
        {
            format!("{target}.extend(({code}).0.iter().copied());")
        }
        Some(TypeIR::Option(inner_t))
            if matches!(ctx.resolve_alias(&inner_t), TypeIR::Array(_)) =>
        {
            format!(
                "{target}.extend(({code}.clone().unwrap_or_default()).iter().copied());"
            )
        }
        _ => format!("{target}.extend(({code}).iter().copied());"),
    }
}

fn emit_spread_f64_build(args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> Vec<String> {
    let mut lines = vec!["let mut __spread: Vec<f64> = Vec::new();".to_string()];
    for arg in args {
        match arg {
            ExprIR::Spread(inner) => {
                lines.push(emit_f64_spread_extend("__spread", inner, ctx, scope));
            }
            other => lines.push(format!(
                "__spread.push(({}) as f64);",
                emit_num_operand(other, ctx, scope)
            )),
        }
    }
    lines
}

fn emit_spread_json_build(args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> Vec<String> {
    let mut lines = vec!["let mut __args: Vec<serde_json::Value> = Vec::new();".to_string()];
    for arg in args {
        match arg {
            ExprIR::Spread(inner) => {
                let it = emit_cloned_iter_over(inner, ctx, scope);
                lines.push(format!(
                    "__args.extend(({it}).map(|__x| serde_json::to_value(__x).unwrap_or(serde_json::Value::Null)));"
                ));
            }
            other => {
                if expr_supports_serialize(other, ctx, scope) {
                    lines.push(format!(
                        "__args.push(serde_json::to_value({}).unwrap_or(serde_json::Value::Null));",
                        emit_expr(other, ctx, scope)
                    ));
                } else {
                    lines.push("__args.push(serde_json::Value::Null);".to_string());
                }
            }
        }
    }
    lines
}

fn substitute_stmt_idents(stmts: &[StmtIR], subs: &HashMap<&str, &ExprIR>) -> Vec<StmtIR> {
    let mut active = subs.clone();
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        out.push(match stmt {
            StmtIR::Let {
                name,
                ty,
                init,
                mutable,
            } => {
                let new_init = substitute_expr_idents(init, &active);
                active.remove(name.as_str());
                StmtIR::Let {
                    name: name.clone(),
                    ty: ty.clone(),
                    init: new_init,
                    mutable: *mutable,
                }
            }
            StmtIR::Assign { target, op, value } => StmtIR::Assign {
                target: substitute_expr_idents(target, &active),
                op: *op,
                value: substitute_expr_idents(value, &active),
            },
            StmtIR::Expr(e) => StmtIR::Expr(substitute_expr_idents(e, &active)),
            StmtIR::Return(e) => StmtIR::Return(e.as_ref().map(|x| substitute_expr_idents(x, &active))),
            StmtIR::Throw(e) => StmtIR::Throw(substitute_expr_idents(e, &active)),
            StmtIR::If {
                test,
                consequent,
                alternate,
            } => StmtIR::If {
                test: substitute_expr_idents(test, &active),
                consequent: substitute_stmt_idents(consequent, &active),
                alternate: alternate
                    .as_ref()
                    .map(|a| substitute_stmt_idents(a, &active)),
            },
            StmtIR::While { test, body } => StmtIR::While {
                test: substitute_expr_idents(test, &active),
                body: substitute_stmt_idents(body, &active),
            },
            StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                let mut loop_subs = active.clone();
                let new_init = init.as_ref().map(|i| {
                    let s = substitute_stmt_idents(&[(**i).clone()], &loop_subs);
                    if let StmtIR::Let { name, .. } = i.as_ref() {
                        loop_subs.remove(name.as_str());
                    }
                    Box::new(s.into_iter().next().unwrap())
                });
                StmtIR::For {
                    init: new_init,
                    test: test
                        .as_ref()
                        .map(|t| substitute_expr_idents(t, &loop_subs)),
                    update: update.as_ref().map(|u| {
                        Box::new(
                            substitute_stmt_idents(&[(**u).clone()], &loop_subs)
                                .into_iter()
                                .next()
                                .unwrap(),
                        )
                    }),
                    body: substitute_stmt_idents(body, &loop_subs),
                }
            }
            StmtIR::ForOf {
                binding,
                iterable,
                body,
            } => {
                let new_iter = substitute_expr_idents(iterable, &active);
                let mut inner = active.clone();
                inner.remove(binding.as_str());
                StmtIR::ForOf {
                    binding: binding.clone(),
                    iterable: new_iter,
                    body: substitute_stmt_idents(body, &inner),
                }
            }
            StmtIR::Switch {
                discriminant,
                cases,
            } => StmtIR::Switch {
                discriminant: substitute_expr_idents(discriminant, &active),
                cases: cases
                    .iter()
                    .map(|c| rusty_ir::SwitchCaseIR {
                        test: c
                            .test
                            .as_ref()
                            .map(|t| substitute_expr_idents(t, &active)),
                        body: substitute_stmt_idents(&c.body, &active),
                    })
                    .collect(),
            },
            StmtIR::TryCatch {
                try_body,
                catch_param,
                catch_body,
                finally_body,
            } => {
                let mut catch_subs = active.clone();
                if let Some(cp) = catch_param {
                    catch_subs.remove(cp.as_str());
                }
                StmtIR::TryCatch {
                    try_body: substitute_stmt_idents(try_body, &active),
                    catch_param: catch_param.clone(),
                    catch_body: substitute_stmt_idents(catch_body, &catch_subs),
                    finally_body: substitute_stmt_idents(finally_body, &active),
                }
            }
            StmtIR::Break | StmtIR::Continue | StmtIR::PreventDefault | StmtIR::NativeRust(_) => {
                stmt.clone()
            }
        });
    }
    out
}

fn substitute_expr_idents(expr: &ExprIR, subs: &HashMap<&str, &ExprIR>) -> ExprIR {
    if subs.is_empty() {
        return expr.clone();
    }
    match expr {
        ExprIR::Ident(name) => subs
            .get(name.as_str())
            .map(|e| (*e).clone())
            .unwrap_or_else(|| expr.clone()),
        ExprIR::Member { object, property } => ExprIR::Member {
            object: Box::new(substitute_expr_idents(object, subs)),
            property: property.clone(),
        },
        ExprIR::Index { object, index } => ExprIR::Index {
            object: Box::new(substitute_expr_idents(object, subs)),
            index: Box::new(substitute_expr_idents(index, subs)),
        },
        ExprIR::Binary { op, left, right } => ExprIR::Binary {
            op: *op,
            left: Box::new(substitute_expr_idents(left, subs)),
            right: Box::new(substitute_expr_idents(right, subs)),
        },
        ExprIR::Unary { op, operand } => ExprIR::Unary {
            op: *op,
            operand: Box::new(substitute_expr_idents(operand, subs)),
        },
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => ExprIR::Conditional {
            test: Box::new(substitute_expr_idents(test, subs)),
            consequent: Box::new(substitute_expr_idents(consequent, subs)),
            alternate: Box::new(substitute_expr_idents(alternate, subs)),
        },
        ExprIR::Template(parts) => ExprIR::Template(
            parts
                .iter()
                .map(|p| match p {
                    TemplatePart::Literal(s) => TemplatePart::Literal(s.clone()),
                    TemplatePart::Expr(e) => TemplatePart::Expr(substitute_expr_idents(e, subs)),
                })
                .collect(),
        ),
        ExprIR::ArrayLit(items) => ExprIR::ArrayLit(
            items
                .iter()
                .map(|item| match item {
                    SpreadItem::Item(e) => SpreadItem::Item(substitute_expr_idents(e, subs)),
                    SpreadItem::Spread(e) => SpreadItem::Spread(substitute_expr_idents(e, subs)),
                })
                .collect(),
        ),
        ExprIR::ObjectLit {
            type_hint,
            spread,
            extra_spreads,
            fields,
            computed_fields,
        } => ExprIR::ObjectLit {
            type_hint: type_hint.clone(),
            spread: spread
                .as_ref()
                .map(|s| Box::new(substitute_expr_idents(s, subs))),
            extra_spreads: extra_spreads
                .iter()
                .map(|s| substitute_expr_idents(s, subs))
                .collect(),
            fields: fields
                .iter()
                .map(|f| rusty_ir::ObjectFieldIR {
                    key: f.key.clone(),
                    value: substitute_expr_idents(&f.value, subs),
                })
                .collect(),
            computed_fields: computed_fields
                .iter()
                .map(|(k, v)| {
                    (
                        substitute_expr_idents(k, subs),
                        substitute_expr_idents(v, subs),
                    )
                })
                .collect(),
        },
        ExprIR::Call { callee, args } => ExprIR::Call {
            callee: Box::new(substitute_expr_idents(callee, subs)),
            args: args
                .iter()
                .map(|a| substitute_expr_idents(a, subs))
                .collect(),
        },
        ExprIR::New { callee, args } => ExprIR::New {
            callee: Box::new(substitute_expr_idents(callee, subs)),
            args: args
                .iter()
                .map(|a| substitute_expr_idents(a, subs))
                .collect(),
        },
        ExprIR::Spread(inner) => ExprIR::Spread(Box::new(substitute_expr_idents(inner, subs))),
        ExprIR::InstanceOf {
            expr: inner,
            class_name,
        } => ExprIR::InstanceOf {
            expr: Box::new(substitute_expr_idents(inner, subs)),
            class_name: class_name.clone(),
        },
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => ExprIR::MethodCall {
            receiver: Box::new(substitute_expr_idents(receiver, subs)),
            method: method.clone(),
            args: args
                .iter()
                .map(|a| substitute_expr_idents(a, subs))
                .collect(),
        },
        ExprIR::ArrowFn {
            params,
            body,
            is_async,
        } => {
            let mut inner = subs.clone();
            for p in params {
                inner.remove(p.name.as_str());
            }
            let new_body = match body {
                ArrowBody::Expr(e) => ArrowBody::Expr(Box::new(substitute_expr_idents(e, &inner))),
                ArrowBody::Block(stmts) => ArrowBody::Block(substitute_stmt_idents(stmts, &inner)),
            };
            ExprIR::ArrowFn {
                params: params.clone(),
                body: new_body,
                is_async: *is_async,
            }
        }
        ExprIR::Await(inner) => ExprIR::Await(Box::new(substitute_expr_idents(inner, subs))),
        ExprIR::Fetch {
            url,
            method,
            headers,
            body,
        } => ExprIR::Fetch {
            url: Box::new(substitute_expr_idents(url, subs)),
            method: method.clone(),
            headers: headers
                .as_ref()
                .map(|h| Box::new(substitute_expr_idents(h, subs))),
            body: body
                .as_ref()
                .map(|b| Box::new(substitute_expr_idents(b, subs))),
        },
        ExprIR::OptionalChain { object, op } => ExprIR::OptionalChain {
            object: Box::new(substitute_expr_idents(object, subs)),
            op: match op {
                OptionalChainOp::Member(p) => OptionalChainOp::Member(p.clone()),
                OptionalChainOp::Index(idx) => {
                    OptionalChainOp::Index(Box::new(substitute_expr_idents(idx, subs)))
                }
                OptionalChainOp::MethodCall { method, args } => OptionalChainOp::MethodCall {
                    method: method.clone(),
                    args: args
                        .iter()
                        .map(|a| substitute_expr_idents(a, subs))
                        .collect(),
                },
                OptionalChainOp::Call(args) => OptionalChainOp::Call(
                    args.iter()
                        .map(|a| substitute_expr_idents(a, subs))
                        .collect(),
                ),
            },
        },
        ExprIR::Update { target, op, prefix } => ExprIR::Update {
            target: Box::new(substitute_expr_idents(target, subs)),
            op: *op,
            prefix: *prefix,
        },
        ExprIR::Delete(inner) => ExprIR::Delete(Box::new(substitute_expr_idents(inner, subs))),
        ExprIR::Assign { target, op, value } => ExprIR::Assign {
            target: Box::new(substitute_expr_idents(target, subs)),
            op: *op,
            value: Box::new(substitute_expr_idents(value, subs)),
        },
        ExprIR::SuperCall(args) => ExprIR::SuperCall(
            args.iter()
                .map(|a| substitute_expr_idents(a, subs))
                .collect(),
        ),
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::Jsx(_)
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => expr.clone(),
    }
}

fn emit_unpacked_params_from_json(params: &[ParamIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    let mut prev_exprs: Vec<ExprIR> = Vec::with_capacity(params.len());
    params
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            let ty = p.ty.as_ref().unwrap_or(&TypeIR::JsonValue);
            let rust_ty = type_ir_to_rust_in_ctx(ty, ctx);
            let code = if matches!(ty, TypeIR::JsonValue | TypeIR::Any) {
                format!("__args.get({idx}).cloned().unwrap_or(serde_json::Value::Null)")
            } else if let Some(def) = &p.default_value {
                let subs: HashMap<&str, &ExprIR> = params
                    .iter()
                    .take(idx)
                    .enumerate()
                    .map(|(j, prev)| (prev.name.as_str(), &prev_exprs[j]))
                    .collect();
                let substituted = substitute_expr_idents(def, &subs);
                let dscope = scope.with_expected_type(Some(ty.clone()));
                let def_code = emit_expr_owned(&substituted, ctx, &dscope);
                format!(
                    "__args.get({idx}).cloned().and_then(|__v| serde_json::from_value::<{rust_ty}>(__v).ok()).unwrap_or_else(|| {def_code})"
                )
            } else {
                format!(
                    "__args.get({idx}).cloned().and_then(|__v| serde_json::from_value::<{rust_ty}>(__v).ok()).unwrap_or_default()"
                )
            };
            prev_exprs.push(ExprIR::NativeRust(code.clone()));
            code
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn emit_vec_f64_from_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let ty = infer_expr_type(arg, ctx, scope);
    let code = emit_expr(arg, ctx, scope);
    match ty {
        Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "Float32Array" | "Uint8Array") => {
            format!("{code}.0.clone()")
        }
        _ => emit_expr_owned(arg, ctx, scope),
    }
}

fn emit_vec_u8_from_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let ty = infer_expr_type(arg, ctx, scope);
    let code = emit_expr(arg, ctx, scope);
    match ty {
        Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "Float32Array" | "Uint8Array") => {
            format!("{code}.0.iter().map(|__v| *__v as u8).collect::<Vec<u8>>()")
        }
        Some(TypeIR::Array(ref inner)) if matches!(inner.as_ref(), TypeIR::Number) => {
            format!("{code}.iter().map(|__v| *__v as u8).collect::<Vec<u8>>()")
        }
        _ => emit_expr_owned(arg, ctx, scope),
    }
}

/// Whether a `new Map(iterable)` argument is a `Vec` of array values (rather than Rust tuples).
fn arg_is_pair_vec_list(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    if let Some(ty) = infer_expr_type(arg, ctx, scope)
        && let TypeIR::Array(inner) = ctx.resolve_alias(&ty)
    {
        return matches!(
            ctx.resolve_alias(inner),
            TypeIR::JsonValue | TypeIR::Any | TypeIR::Array(_)
        );
    }
    if let ExprIR::MethodCall { method, args, .. } = arg
        && method == "map"
        && let Some(ExprIR::ArrowFn { body, .. }) = args.first()
        && let ArrowBody::Expr(b) = body
        && matches!(b.as_ref(), ExprIR::ArrayLit(_))
    {
        return true;
    }
    false
}

pub(crate) fn emit_new(
    callee: &ExprIR,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let is_three_member = matches!(
        callee,
        ExprIR::Member { object, .. } if matches!(object.as_ref(), ExprIR::Ident(n) if n == "THREE")
    );
    let name = match callee {
        ExprIR::Ident(name) => name.strip_prefix("THREE.").unwrap_or(name.as_str()),
        ExprIR::Member { property, .. } => property.as_str(),
        _ => {
            let callee_code = emit_expr(callee, ctx, scope);
            let args_code = args
                .iter()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .collect::<Vec<_>>()
                .join(", ");
            return format!("{callee_code}::{args_code}");
        }
    };
    let is_three_color = name == "ThreeColor"
        || (name == "Color"
            && (is_three_member || matches!(callee, ExprIR::Ident(n) if n.starts_with("THREE."))));

    // Handle spread arguments in `new` constructors cleanly without `unimplemented!`.
    if has_spread_arg(args) {
        if ctx.class_names.contains(name) || ctx.class_names.contains(&type_ident(name)) {
            let ctor_params = ctx
                .class_ctor_params
                .get(name)
                .or_else(|| ctx.class_ctor_params.get(&type_ident(name)));
            let mut lines = emit_spread_json_build(args, ctx, scope);
            let call_args = ctor_params
                .map(|ps| emit_unpacked_params_from_json(ps, ctx, scope))
                .unwrap_or_default();
            lines.push(format!("{}::new({call_args})", ctx.rust_type_path(name)));
            return format!("{{ {} }}", lines.join(" "));
        }
        let get_f64 = |i: usize, def: &str| format!("__spread.get({i}).copied().unwrap_or({def})");
        let numeric_ctor = match name {
            "Vector2" => Some(format!(
                "Vector2::new({}, {})",
                get_f64(0, "0.0_f64"),
                get_f64(1, "0.0_f64")
            )),
            "Vector3" => Some(format!(
                "Vector3::new({}, {}, {})",
                get_f64(0, "0.0_f64"),
                get_f64(1, "0.0_f64"),
                get_f64(2, "0.0_f64")
            )),
            "Vector4" => Some(format!(
                "Vector4::new({}, {}, {}, {})",
                get_f64(0, "0.0_f64"),
                get_f64(1, "0.0_f64"),
                get_f64(2, "0.0_f64"),
                get_f64(3, "0.0_f64")
            )),
            "Euler" => Some(format!(
                "Euler::new({}, {}, {})",
                get_f64(0, "0.0_f64"),
                get_f64(1, "0.0_f64"),
                get_f64(2, "0.0_f64")
            )),
            "Quaternion" => Some(format!(
                "Quaternion::new({}, {}, {}, {})",
                get_f64(0, "0.0_f64"),
                get_f64(1, "0.0_f64"),
                get_f64(2, "0.0_f64"),
                get_f64(3, "1.0_f64")
            )),
            "BoxGeometry" => Some(format!(
                "BoxGeometry::new({}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "1.0_f64")
            )),
            "SphereGeometry" => Some(format!(
                "SphereGeometry::new({}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "32.0_f64"),
                get_f64(2, "16.0_f64")
            )),
            "PlaneGeometry" => Some(format!(
                "PlaneGeometry::new({}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "1.0_f64")
            )),
            "CylinderGeometry" => Some(format!(
                "CylinderGeometry::new({}, {}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "1.0_f64"),
                get_f64(3, "32.0_f64")
            )),
            "TorusGeometry" => Some(format!(
                "TorusGeometry::new({}, {}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "0.4_f64"),
                get_f64(2, "12.0_f64"),
                get_f64(3, "48.0_f64")
            )),
            "ConeGeometry" => Some(format!(
                "ConeGeometry::new({}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "32.0_f64")
            )),
            "CircleGeometry" => Some(format!(
                "CircleGeometry::new({}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "32.0_f64")
            )),
            "RingGeometry" => Some(format!(
                "RingGeometry::new({}, {}, {})",
                get_f64(0, "0.5_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "32.0_f64")
            )),
            "IcosahedronGeometry" => Some(format!(
                "IcosahedronGeometry::new({}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "0.0_f64")
            )),
            "PerspectiveCamera" => Some(format!(
                "PerspectiveCamera::new({}, {}, {}, {})",
                get_f64(0, "50.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "0.1_f64"),
                get_f64(3, "2000.0_f64")
            )),
            "OrthographicCamera" => Some(format!(
                "OrthographicCamera::new({}, {}, {}, {}, {}, {})",
                get_f64(0, "-1.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "1.0_f64"),
                get_f64(3, "-1.0_f64"),
                get_f64(4, "0.1_f64"),
                get_f64(5, "2000.0_f64")
            )),
            _ if is_three_color => Some(format!(
                "ThreeColor::new({}, {}, {})",
                get_f64(0, "1.0_f64"),
                get_f64(1, "1.0_f64"),
                get_f64(2, "1.0_f64")
            )),
            "Array" => {
                let mut lines = emit_spread_f64_build(args, ctx, scope);
                lines.push("__spread".to_string());
                return format!("{{ {} }}", lines.join(" "));
            }
            _ => None,
        };
        if let Some(call) = numeric_ctor {
            let mut lines = emit_spread_f64_build(args, ctx, scope);
            lines.push(call);
            return format!("{{ {} }}", lines.join(" "));
        }
        let mut lines = emit_spread_json_build(args, ctx, scope);
        lines.push(format!("{}::new(__args)", type_ident(name)));
        return format!("{{ {} }}", lines.join(" "));
    }

    let arg_scope = scope.with_expected_type(None);
    let a = |idx: usize| -> Option<String> {
        args.get(idx).map(|e| emit_expr_owned(e, ctx, &arg_scope))
    };
    let raw_arg =
        |idx: usize| -> Option<String> { args.get(idx).map(|e| emit_expr(e, ctx, &arg_scope)) };
    let str_arg = |idx: usize| -> Option<String> {
        args.get(idx).map(|e| emit_expr_as_str(e, ctx, &arg_scope))
    };
    let num_arg =
        |idx: usize, def: &str| -> String { raw_arg(idx).unwrap_or_else(|| def.to_string()) };
    let json_arg = |idx: usize| -> String {
        args.get(idx)
            .map(|e| {
                let code =
                    emit_expr_owned(e, ctx, &scope.with_expected_type(Some(TypeIR::JsonValue)));
                if matches!(
                    infer_expr_type(e, ctx, scope),
                    Some(TypeIR::JsonValue | TypeIR::Any)
                ) || code.starts_with("serde_json::")
                {
                    code
                } else {
                    format!("serde_json::to_value({code}).unwrap_or(serde_json::Value::Null)")
                }
            })
            .unwrap_or_else(|| "serde_json::json!({})".to_string())
    };

    if ctx.class_names.contains(name) || ctx.class_names.contains(&type_ident(name)) {
        let ctor_params = ctx
            .class_ctor_params
            .get(name)
            .or_else(|| ctx.class_ctor_params.get(&type_ident(name)));
        let emitted = emit_args_with_sig(args, ctor_params.map(Vec::as_slice), ctx, scope);
        return format!("{}::new({emitted})", ctx.rust_type_path(name));
    }

    if is_three_color {
        return match args.len() {
            0 => "ThreeColor::default()".to_string(),
            1 => {
                let arg = &args[0];
                if is_string_expr(arg, ctx, scope) {
                    format!(
                        "ThreeColor::from(parse_color({}).unwrap_or(Color::WHITE))",
                        emit_expr_as_str(arg, ctx, &arg_scope)
                    )
                } else {
                    format!(
                        "ThreeColor::from_hex(({}) as u32)",
                        emit_expr(arg, ctx, &arg_scope)
                    )
                }
            }
            _ => format!(
                "ThreeColor::new({}, {}, {})",
                num_arg(0, "1.0_f64"),
                num_arg(1, "1.0_f64"),
                num_arg(2, "1.0_f64")
            ),
        };
    }

    match name {
        "RegExp" => {
            let pat = str_arg(0).unwrap_or_else(|| "\"\"".to_string());
            let flags = str_arg(1).unwrap_or_else(|| "\"\"".to_string());
            format!("JsRegExp::new({pat}, {flags})")
        }
        "TextDecoder" => match args.first() {
            Some(arg) => format!(
                "TextDecoder::new({})",
                emit_expr_owned(arg, ctx, &arg_scope)
            ),
            None => "TextDecoder::default_utf8()".to_string(),
        },
        "TextEncoder" => "TextEncoder::new()".to_string(),
        "URLSearchParams" => match args.first() {
            Some(arg) => format!(
                "URLSearchParams::new({})",
                emit_expr_as_str(arg, ctx, &arg_scope)
            ),
            None => "URLSearchParams::empty()".to_string(),
        },
        "Path2D" => match args.first() {
            None => "Path2D::new()".to_string(),
            Some(arg)
                if matches!(
                    infer_expr_type(arg, ctx, scope),
                    Some(TypeIR::Named(ref n)) if n == "Path2D"
                ) =>
            {
                format!("Path2D::from_path(&{})", emit_expr(arg, ctx, &arg_scope))
            }
            Some(arg) => format!(
                "Path2D::from_svg({})",
                emit_expr_owned(arg, ctx, &arg_scope)
            ),
        },
        "AbortController" => "AbortController::new()".to_string(),
        "DateTimeFormat" => {
            let locale = a(0).unwrap_or_else(|| "\"\"".to_string());
            let opts = json_arg(1);
            format!("IntlDateTimeFormat::new({locale}, {opts})")
        }
        "NumberFormat" => {
            let locale = a(0).unwrap_or_else(|| "\"\"".to_string());
            let opts = json_arg(1);
            format!("IntlNumberFormat::new({locale}, {opts})")
        }
        "Worker" => {
            let script = a(0).unwrap_or_else(|| "\"\"".to_string());
            if args.len() >= 2 {
                format!("JsWorker::new_with_options({script}, {})", json_arg(1))
            } else {
                format!("JsWorker::new({script})")
            }
        }
        "Image" | "HTMLImageElement" => {
            if args.len() >= 2 {
                format!(
                    "HTMLImageElement::with_size({}, {})",
                    num_arg(0, "0.0_f64"),
                    num_arg(1, "0.0_f64")
                )
            } else {
                "HTMLImageElement::new()".to_string()
            }
        }
        "EventTarget" => "JsEventTarget::new()".to_string(),
        "FontFace" => format!(
            "FontFace::new({}, {})",
            a(0).unwrap_or_else(|| "\"\"".to_string()),
            a(1).unwrap_or_else(|| "\"\"".to_string())
        ),
        "ImageData" => format!(
            "ImageData::new({}, {})",
            num_arg(0, "0.0_f64"),
            num_arg(1, "0.0_f64")
        ),
        "Float32Array" | "Float64Array" => {
            if let Some(arg) = args.first() {
                if matches!(infer_expr_type(arg, ctx, scope), Some(TypeIR::Array(_))) {
                    return format!("Float32Array::from_vec({})", emit_expr(arg, ctx, scope));
                }
                return format!("Float32Array::new({})", emit_expr(arg, ctx, scope));
            }
            "Float32Array::new(0.0_f64)".to_string()
        }
        "Uint8Array" | "Int8Array" | "Uint8ClampedArray" | "Uint16Array" | "Int16Array"
        | "Uint32Array" | "Int32Array" => {
            if let Some(arg) = args.first() {
                if matches!(infer_expr_type(arg, ctx, scope), Some(TypeIR::Array(_))) {
                    return format!(
                        "Uint8Array::new(({}).len() as f64)",
                        emit_expr(arg, ctx, scope)
                    );
                }
                return format!("Uint8Array::new({})", emit_expr(arg, ctx, scope));
            }
            "Uint8Array::new(0.0_f64)".to_string()
        }
        "ArrayBuffer" => format!("ArrayBuffer::new({})", num_arg(0, "0.0_f64")),
        "DataView" => format!(
            "DataView::new({})",
            a(0).unwrap_or_else(|| "ArrayBuffer::new(0.0_f64)".to_string())
        ),
        "Blob" => {
            let parts = a(0).unwrap_or_else(|| "Vec::new()".to_string());
            let opts = json_arg(1);
            format!("Blob::new({parts}, {opts})")
        }
        "File" => {
            let file_name = a(0).unwrap_or_else(|| "\"file\"".to_string());
            format!("File::new({file_name}, Vec::new(), \"\")")
        }
        "Date" => match args.first() {
            None => "JsDate::new_now()".to_string(),
            Some(arg) if is_string_expr(arg, ctx, scope) => {
                format!(
                    "JsDate::from_str_input({})",
                    emit_expr_owned(arg, ctx, scope)
                )
            }
            Some(arg) => format!("JsDate::from_ms({})", emit_expr(arg, ctx, scope)),
        },
        "WeakSet" => match args.first() {
            None => "Vec::<serde_json::Value>::new()".to_string(),
            Some(arg) => {
                let m_scope = map_pairs_arg_scope(arg, ctx, scope);
                let code = emit_expr(arg, ctx, &m_scope);
                let ty = infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                if matches!(ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!("js_iter(&{code}).to_vec()")
                } else if ty.as_ref().is_some_and(is_js_set_ty) {
                    format!(
                        "{code}.0.iter().map(|__x| serde_json::to_value(__x).unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>()"
                    )
                } else {
                    format!(
                        "{code}.iter().map(|__x| serde_json::to_value(__x).unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>()"
                    )
                }
            }
        },
        "Set" => match args.first() {
            None => "JsSet::empty()".to_string(),
            Some(arg) => {
                let code = emit_expr(arg, ctx, scope);
                let ty = infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                let exp_f64 = matches!(
                    scope.expected_type.as_ref().map(|t| ctx.resolve_alias(t)),
                    Some(TypeIR::Named(n)) if n.contains("f64")
                );
                if ty.as_ref().is_some_and(is_js_set_ty) {
                    format!("{code}.clone()")
                } else if matches!(ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    if exp_f64 {
                        format!(
                            "JsSet::new(js_iter(&{code}).iter().map(|__x| js_as_f64(__x)).collect::<Vec<f64>>())"
                        )
                    } else {
                        format!(
                            "JsSet::new(js_iter(&{code}).iter().map(|__x| js_as_string(__x)).collect::<Vec<String>>())"
                        )
                    }
                } else if matches!(
                    ty.as_ref().and_then(|t| match t { TypeIR::Array(i) => Some(i), _ => None })
                        .map(|i| ctx.resolve_alias(i)),
                    Some(TypeIR::JsonValue | TypeIR::Any)
                ) {
                    format!(
                        "JsSet::new({code}.iter().map(|__x| js_as_string(__x)).collect::<Vec<String>>())"
                    )
                } else {
                    format!("JsSet::new({code})")
                }
            }
        },
        "Map" | "WeakMap" => match args.first() {
            None => "HashMap::new()".to_string(),
            Some(arg) => {
                let code = emit_expr(arg, ctx, scope);
                let ty = infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                if matches!(ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!(
                        "{{ let __ms = js_iter(&{code}); __ms.iter().filter_map(|__e| {{ let __a = js_iter(__e); if __a.len() >= 2 {{ Some((js_as_string(&__a[0]), __a[1].clone())) }} else {{ None }} }}).collect::<HashMap<_, _>>() }}"
                    )
                } else if arg_is_pair_vec_list(arg, ctx, scope) {
                    format!(
                        "({code}).into_iter().filter_map(|__e| {{ if __e.len() >= 2 {{ Some((js_as_string(&__e[0]), __e[1].clone())) }} else {{ None }} }}).collect::<HashMap<_, _>>()"
                    )
                } else {
                    format!("({code}).into_iter().collect::<HashMap<_, _>>()")
                }
            }
        },
        "Promise" => "JsPromiseStub".to_string(),
        "Response" => match args.first() {
            None => "FetchResponse::default()".to_string(),
            Some(arg) if is_string_expr(arg, ctx, scope) => {
                format!("FetchResponse::new({})", emit_expr_owned(arg, ctx, scope))
            }
            Some(arg) => format!(
                "FetchResponse::new(format!(\"{{}}\", {}))",
                emit_expr(arg, ctx, scope)
            ),
        },
        "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError" | "URIError"
        | "EvalError" | "DOMException" => {
            let msg = match args.first() {
                Some(arg) => emit_expr_as_str(arg, ctx, scope).to_string(),
                None => "\"\"".to_string(),
            };
            format!("JsError {{ message: {msg}.to_string() }}")
        }
        "URL" => match (str_arg(0), str_arg(1)) {
            (Some(u), Some(base)) => format!("JsUrl::parse_with_base({u}, {base})"),
            (Some(u), None) => format!("JsUrl::parse({u})"),
            _ => "js_url()".to_string(),
        },
        "ResizeObserver" => format!(
            "ResizeObserver::new({})",
            a(0).unwrap_or_else(|| "move |_: Vec<serde_json::Value>| {}".to_string())
        ),
        "AudioContext" | "webkitAudioContext" => "AudioContext::new()".to_string(),
        "HTMLCanvasElement" => "HTMLCanvasElement::default()".to_string(),
        "HTMLAudioElement" => "HTMLAudioElement::default()".to_string(),
        "HTMLInputElement" => "HTMLInputElement::default()".to_string(),
        "Array" => match args.first() {
            Some(arg) => format!("js_array_len({})", emit_expr(arg, ctx, scope)),
            None => "Vec::<f64>::new()".to_string(),
        },
        // Three.js imperative constructors
        "Vector2" => format!(
            "Vector2::new({}, {})",
            num_arg(0, "0.0_f64"),
            num_arg(1, "0.0_f64")
        ),
        "Vector3" => format!(
            "Vector3::new({}, {}, {})",
            num_arg(0, "0.0_f64"),
            num_arg(1, "0.0_f64"),
            num_arg(2, "0.0_f64")
        ),
        "Vector4" => format!(
            "Vector4::new({}, {}, {}, {})",
            num_arg(0, "0.0_f64"),
            num_arg(1, "0.0_f64"),
            num_arg(2, "0.0_f64"),
            num_arg(3, "0.0_f64")
        ),
        "Euler" => {
            if args.len() >= 4 {
                format!(
                    "Euler::with_order({}, {}, {}, {})",
                    num_arg(0, "0.0_f64"),
                    num_arg(1, "0.0_f64"),
                    num_arg(2, "0.0_f64"),
                    a(3).unwrap_or_else(|| "\"XYZ\"".to_string())
                )
            } else {
                format!(
                    "Euler::new({}, {}, {})",
                    num_arg(0, "0.0_f64"),
                    num_arg(1, "0.0_f64"),
                    num_arg(2, "0.0_f64")
                )
            }
        }
        "Quaternion" => {
            if args.is_empty() {
                "Quaternion::identity()".to_string()
            } else {
                format!(
                    "Quaternion::new({}, {}, {}, {})",
                    num_arg(0, "0.0_f64"),
                    num_arg(1, "0.0_f64"),
                    num_arg(2, "0.0_f64"),
                    num_arg(3, "1.0_f64")
                )
            }
        }
        "Matrix3" => "Matrix3::identity()".to_string(),
        "Matrix4" => "Matrix4::identity()".to_string(),
        "Box3" => {
            if args.len() >= 2 {
                format!(
                    "Box3::new({}, {})",
                    a(0).unwrap_or_else(|| "Vector3::new(0.0_f64, 0.0_f64, 0.0_f64)".to_string()),
                    a(1).unwrap_or_else(|| "Vector3::new(0.0_f64, 0.0_f64, 0.0_f64)".to_string())
                )
            } else {
                "Box3::default()".to_string()
            }
        }
        "Sphere" => {
            if args.len() >= 2 {
                format!(
                    "Sphere::new({}, {})",
                    a(0).unwrap_or_else(|| "Vector3::new(0.0_f64, 0.0_f64, 0.0_f64)".to_string()),
                    num_arg(1, "0.0_f64")
                )
            } else {
                "Sphere::default()".to_string()
            }
        }
        "Ray" => {
            if args.len() >= 2 {
                format!(
                    "Ray::new({}, {})",
                    a(0).unwrap_or_else(|| "Vector3::new(0.0_f64, 0.0_f64, 0.0_f64)".to_string()),
                    a(1).unwrap_or_else(|| "Vector3::new(0.0_f64, 0.0_f64, -1.0_f64)".to_string())
                )
            } else {
                "Ray::default()".to_string()
            }
        }
        "Plane" => {
            if args.len() >= 2 {
                format!(
                    "Plane::new({}, {})",
                    a(0).unwrap_or_else(|| "Vector3::new(0.0_f64, 1.0_f64, 0.0_f64)".to_string()),
                    num_arg(1, "0.0_f64")
                )
            } else {
                "Plane::default()".to_string()
            }
        }
        "Raycaster" => "Raycaster::new()".to_string(),
        "Frustum" => {
            if let Some(p) = a(0) {
                format!("Frustum::new({p})")
            } else {
                "Frustum::default()".to_string()
            }
        }
        "Clock" => format!(
            "Clock::new({})",
            raw_arg(0).unwrap_or_else(|| "true".to_string())
        ),
        "BufferAttribute"
        | "Float32BufferAttribute"
        | "Uint16BufferAttribute"
        | "Uint32BufferAttribute"
        | "InstancedBufferAttribute" => {
            let arr = args
                .first()
                .map(|arg| emit_vec_f64_from_arg(arg, ctx, scope))
                .unwrap_or_else(|| "Vec::new()".to_string());
            let item_size = num_arg(1, "3.0_f64");
            format!("{name}::new({arr}, {item_size})")
        }
        "BufferGeometry" => "BufferGeometry::new()".to_string(),
        "InstancedBufferGeometry" => "InstancedBufferGeometry::new()".to_string(),
        "BoxGeometry" => format!(
            "BoxGeometry::new({}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "1.0_f64")
        ),
        "SphereGeometry" => format!(
            "SphereGeometry::new({}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "32.0_f64"),
            num_arg(2, "16.0_f64")
        ),
        "PlaneGeometry" => format!(
            "PlaneGeometry::new({}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64")
        ),
        "CylinderGeometry" => format!(
            "CylinderGeometry::new({}, {}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "1.0_f64"),
            num_arg(3, "32.0_f64")
        ),
        "TorusGeometry" => format!(
            "TorusGeometry::new({}, {}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "0.4_f64"),
            num_arg(2, "12.0_f64"),
            num_arg(3, "48.0_f64")
        ),
        "ConeGeometry" => format!(
            "ConeGeometry::new({}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "32.0_f64")
        ),
        "CircleGeometry" => format!(
            "CircleGeometry::new({}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "32.0_f64")
        ),
        "RingGeometry" => format!(
            "RingGeometry::new({}, {}, {})",
            num_arg(0, "0.5_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "32.0_f64")
        ),
        "IcosahedronGeometry" => format!(
            "IcosahedronGeometry::new({}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "0.0_f64")
        ),
        "Texture" => "Texture::new()".to_string(),
        "DataTexture" => {
            let data = args
                .first()
                .map(|arg| emit_vec_u8_from_arg(arg, ctx, scope))
                .unwrap_or_else(|| "Vec::new()".to_string());
            let w = num_arg(1, "1.0_f64");
            let h = num_arg(2, "1.0_f64");
            let fmt = num_arg(3, "three_const::RGBA_FORMAT");
            let ty = num_arg(4, "three_const::UNSIGNED_BYTE_TYPE");
            format!("DataTexture::new({data}, {w}, {h}, {fmt}, {ty})")
        }
        "Data3DTexture" | "DataArrayTexture" => {
            let data = args
                .first()
                .map(|arg| emit_vec_u8_from_arg(arg, ctx, scope))
                .unwrap_or_else(|| "Vec::new()".to_string());
            format!(
                "{name}::new({data}, {}, {}, {})",
                num_arg(1, "1.0_f64"),
                num_arg(2, "1.0_f64"),
                num_arg(3, "1.0_f64")
            )
        }
        "CanvasTexture" => {
            let canvas = raw_arg(0)
                .map(|c| format!("&{c}"))
                .unwrap_or_else(|| "&HTMLCanvasElement::default()".to_string());
            format!("CanvasTexture::new({canvas})")
        }
        "CubeTexture" => "CubeTexture::new()".to_string(),
        "DepthTexture" => format!(
            "DepthTexture::new({}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64")
        ),
        "WebGLRenderTarget" => format!(
            "WebGLRenderTarget::new({}, {}, {})",
            num_arg(0, "1.0_f64"),
            num_arg(1, "1.0_f64"),
            json_arg(2)
        ),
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
        | "SpriteMaterial" => format!("{name}::new({})", json_arg(0)),
        "Object3D" => "Object3D::new()".to_string(),
        "Group" => "Group::new()".to_string(),
        "Scene" => "Scene::new()".to_string(),
        "Mesh" | "Points" | "Line" | "LineSegments" => {
            let geo = a(0).unwrap_or_else(|| "BufferGeometry::new()".to_string());
            let mat = a(1).unwrap_or_else(|| "Material::default()".to_string());
            format!("{name}::new({geo}, {mat})")
        }
        "InstancedMesh" => {
            let geo = a(0).unwrap_or_else(|| "BufferGeometry::new()".to_string());
            let mat = a(1).unwrap_or_else(|| "Material::default()".to_string());
            let count = num_arg(2, "0.0_f64");
            format!("InstancedMesh::new({geo}, {mat}, {count})")
        }
        "Sprite" => {
            let mat = a(0).unwrap_or_else(|| "Material::default()".to_string());
            format!("Sprite::new({mat})")
        }
        "Camera" => "Camera::new()".to_string(),
        "PerspectiveCamera" => format!(
            "PerspectiveCamera::new({}, {}, {}, {})",
            num_arg(0, "50.0_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "0.1_f64"),
            num_arg(3, "2000.0_f64")
        ),
        "OrthographicCamera" => format!(
            "OrthographicCamera::new({}, {}, {}, {}, {}, {})",
            num_arg(0, "-1.0_f64"),
            num_arg(1, "1.0_f64"),
            num_arg(2, "1.0_f64"),
            num_arg(3, "-1.0_f64"),
            num_arg(4, "0.1_f64"),
            num_arg(5, "2000.0_f64")
        ),
        "AmbientLight" | "DirectionalLight" => {
            let color = a(0).unwrap_or_else(|| "0xFFFFFF_u32".to_string());
            let intensity = num_arg(1, "1.0_f64");
            format!("{name}::new({color}, {intensity})")
        }
        "PointLight" => {
            let color = a(0).unwrap_or_else(|| "0xFFFFFF_u32".to_string());
            format!(
                "PointLight::new({color}, {}, {}, {})",
                num_arg(1, "1.0_f64"),
                num_arg(2, "0.0_f64"),
                num_arg(3, "2.0_f64")
            )
        }
        "HemisphereLight" => {
            let sky = a(0).unwrap_or_else(|| "0xFFFFFF_u32".to_string());
            let ground = a(1).unwrap_or_else(|| "0xFFFFFF_u32".to_string());
            format!(
                "HemisphereLight::new({sky}, {ground}, {})",
                num_arg(2, "1.0_f64")
            )
        }
        "SpotLight" => {
            let color = a(0).unwrap_or_else(|| "0xFFFFFF_u32".to_string());
            format!(
                "SpotLight::new({color}, {}, {}, {}, {}, {})",
                num_arg(1, "1.0_f64"),
                num_arg(2, "0.0_f64"),
                num_arg(3, "std::f64::consts::FRAC_PI_3"),
                num_arg(4, "0.0_f64"),
                num_arg(5, "2.0_f64")
            )
        }
        "WebGLRenderer" => format!("WebGLRenderer::new({})", json_arg(0)),
        "WebGPURenderer" => format!("WebGPURenderer::new({})", json_arg(0)),
        _ => {
            if let Some(binding) = scope.get(name) {
                let emitted_args = args
                    .iter()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}({emitted_args})", binding.rust_name)
            } else {
                // Avoid poisoning downstream bindings with Rust's never type (`!`).
                "serde_json::Value::Null".to_string()
            }
        }
    }
}

fn emit_instance_of(expr: &ExprIR, class_name: &str, ctx: &CodegenCtx, scope: &Scope) -> String {
    let ty = infer_expr_type(expr, ctx, scope);
    let matches_name = |want: &str| -> bool {
        match &ty {
            Some(TypeIR::Named(n)) => ctx.is_subclass_of(n, want),
            _ => false,
        }
    };
    if ctx.class_names.contains(class_name) || ctx.class_names.contains(&type_ident(class_name)) {
        return matches_name(class_name).to_string();
    }
    match class_name {
        "Array" => matches!(ty, Some(TypeIR::Array(_))).to_string(),
        "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError" | "URIError"
        | "EvalError" | "DOMException" => {
            (matches_name("JsError") || matches_name(class_name) || matches_name("Error"))
                .to_string()
        }
        "Element" | "HTMLElement" | "HTMLCanvasElement" | "HTMLAudioElement"
        | "HTMLInputElement" | "Node" => {
            let is_el = match &ty {
                Some(TypeIR::Named(n)) => {
                    n.contains("Element") || n.contains("HTML") || n == "Node"
                }
                _ => false,
            };
            is_el.to_string()
        }
        "Float32Array" | "Float64Array" => matches_name("Float32Array").to_string(),
        "Uint8Array" | "Int8Array" | "Uint8ClampedArray" | "Uint16Array" | "Int16Array"
        | "Uint32Array" | "Int32Array" => matches_name(class_name).to_string(),
        "String" => matches!(ty, Some(TypeIR::String)).to_string(),
        "Number" => matches!(ty, Some(TypeIR::Number)).to_string(),
        "Boolean" => matches!(ty, Some(TypeIR::Bool)).to_string(),
        _ => matches_name(class_name).to_string(),
    }
}

pub(crate) fn emit_args_with_sig(
    args: &[ExprIR],
    params: Option<&[ParamIR]>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let Some(params) = params else {
        return args
            .iter()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .collect::<Vec<_>>()
            .join(", ");
    };
    let mut emitted = Vec::with_capacity(params.len().max(args.len()));
    let rest_elem_ty: Option<TypeIR> = if !params.is_empty() && args.len() > params.len() {
        params
            .last()
            .and_then(|p| p.ty.as_ref())
            .and_then(|t| match ctx.resolve_alias(t) {
                TypeIR::Array(inner) => Some(inner.as_ref().clone()),
                _ => None,
            })
    } else {
        None
    };
    // Extra JS arguments past a non-rest signature would be an arity error in Rust
    // (E0057/E0061); drop them so the call compiles.
    let effective_args: &[ExprIR] = if rest_elem_ty.is_none() && args.len() > params.len() {
        &args[..params.len()]
    } else {
        args
    };
    for (idx, arg) in effective_args.iter().enumerate() {
        if let Some(ref et) = rest_elem_ty
            && idx == params.len() - 1
        {
            let rest_args = &args[idx..];
            let mut items = Vec::with_capacity(rest_args.len());
            for a in rest_args {
                let es = scope.with_expected_type(Some(et.clone()));
                let raw = emit_expr_owned(a, ctx, &es);
                items.push(coerce_emitted_to_expected(a, raw, et, ctx, &es));
            }
            emitted.push(format!("vec![{}]", items.join(", ")));
            break;
        }
        let param_ty = params.get(idx).and_then(|p| p.ty.clone());
        let arg_scope = scope.with_expected_type(param_ty.clone());
        let code = emit_expr_owned(arg, ctx, &arg_scope);
        let code = match param_ty {
            Some(ref pty) => coerce_emitted_to_expected(arg, code, pty, ctx, &arg_scope),
            None => code,
        };
        emitted.push(code);
    }
    // Fill missing trailing arguments from parameter default values (or `Default::default()`).
    for (offset, p) in params.iter().enumerate().skip(effective_args.len()) {
        if let Some(def) = &p.default_value {
            let subs: HashMap<&str, &ExprIR> = params
                .iter()
                .take(effective_args.len().min(offset))
                .enumerate()
                .map(|(j, prev)| (prev.name.as_str(), &effective_args[j]))
                .collect();
            let substituted = substitute_expr_idents(def, &subs);
            let arg_scope = scope.with_expected_type(p.ty.clone());
            let raw = emit_expr_owned(&substituted, ctx, &arg_scope);
            let val = match p.ty {
                Some(ref pty) => {
                    coerce_emitted_to_expected(&substituted, raw, pty, ctx, &arg_scope)
                }
                None => raw,
            };
            emitted.push(val);
        } else if p.ty.as_ref().is_some_and(|t| is_option_type(t, ctx)) {
            emitted.push("None".to_string());
        } else {
            emitted.push("Default::default()".to_string());
        }
    }
    emitted.join(", ")
}

fn has_spread_arg(args: &[ExprIR]) -> bool {
    args.iter().any(|a| matches!(a, ExprIR::Spread(_)))
}

fn emit_call(callee: &ExprIR, args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    if has_spread_arg(args) {
        if let ExprIR::Ident(name) = callee {
            if let Some(binding) = scope.get(name) {
                let mut lines = emit_spread_json_build(args, ctx, scope);
                let unpacked = match binding.ty.as_ref().map(|t| ctx.resolve_alias(t)) {
                    Some(TypeIR::Callback { params, .. }) => {
                        params
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                let rt = type_ir_to_rust_in_ctx(t, ctx);
                                if matches!(t, TypeIR::JsonValue | TypeIR::Any) {
                                    format!(
                                        "__args.get({i}).cloned().unwrap_or(serde_json::Value::Null)"
                                    )
                                } else {
                                    format!(
                                        "__args.get({i}).cloned().and_then(|__v| serde_json::from_value::<{rt}>(__v).ok()).unwrap_or_default()"
                                    )
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                    _ => "__args".to_string(),
                };
                lines.push(format!("{}({unpacked})", binding.rust_name));
                return format!("{{ {} }}", lines.join(" "));
            }
            if let Some(helper_fn) = ctx.helpers.get(name) {
                let is_hook =
                    ctx.custom_hooks.contains(name) || ctx.custom_hooks.contains(helper_fn);
                let helper_params = ctx
                    .helper_sigs
                    .get(name)
                    .or_else(|| ctx.helper_sigs.get(helper_fn))
                    .map(|s| s.params.as_slice());
                let mut lines = emit_spread_json_build(args, ctx, scope);
                let unpacked = helper_params
                    .map(|ps| emit_unpacked_params_from_json(ps, ctx, scope))
                    .unwrap_or_default();
                let helper_path = ctx.helper_call_path(name, helper_fn);
                let call = match (is_hook, unpacked.is_empty()) {
                    (true, true) => format!("{helper_path}(cx)"),
                    (true, false) => format!("{helper_path}(cx, {unpacked})"),
                    (false, true) => format!("{helper_path}()"),
                    (false, false) => format!("{helper_path}({unpacked})"),
                };
                lines.push(call);
                return format!("{{ {} }}", lines.join(" "));
            }
        }
        let callee_str = emit_expr(callee, ctx, scope);
        let mut lines = emit_spread_json_build(args, ctx, scope);
        lines.push(format!("{callee_str}(__args)"));
        return format!("{{ {} }}", lines.join(" "));
    }
    if let ExprIR::Ident(name) = callee {
        if let Some(binding) = scope.get(name) {
            match &binding.kind {
                VarKind::Setter => {
                    if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                        let mut bound = HashSet::new();
                        let mut inner_scope = scope.child();
                        inner_scope.in_try_block = false;
                        inner_scope.expected_type = binding.ty.clone();
                        let param_setup = if let Some(p) = params.first() {
                            let rust_p = var_ident(&p.name);
                            bound.insert(p.name.clone());
                            bound.insert(rust_p.clone());
                            inner_scope.insert(
                                p.name.clone(),
                                BindingInfo {
                                    rust_name: rust_p.clone(),
                                    kind: VarKind::LambdaParam,
                                    ty: p.ty.clone().or_else(|| binding.ty.clone()),
                                    is_fetch_response: false,
                                },
                            );
                            Some(rust_p)
                        } else {
                            None
                        };
                        let free = match body {
                            ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
                            ArrowBody::Block(stmts) => {
                                collect_free_vars_stmts(stmts, ctx, scope, &bound)
                            }
                        };
                        let clones = clone_preamble(&free, scope);
                        let body_muts = match body {
                            ArrowBody::Block(stmts) => find_reassigned_locals(stmts),
                            ArrowBody::Expr(_) => HashSet::new(),
                        };
                        let body_code = match body {
                            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
                            ArrowBody::Block(stmts) => {
                                emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                            }
                        };
                        let closure = match param_setup {
                            Some(rust_p) => {
                                let mut_kw = if body_muts.contains(&rust_p) {
                                    "mut "
                                } else {
                                    ""
                                };
                                format!(
                                    "move |__{rust_p}| {{ let {mut_kw}{rust_p} = __{rust_p}.clone(); {body_code} }}"
                                )
                            }
                            None => format!("move |_| {body_code}"),
                        };
                        if clones.is_empty() {
                            return format!("{}.update({closure})", binding.rust_name);
                        }
                        return format!(
                            "{}.update({{ {} {closure} }})",
                            binding.rust_name,
                            clones.join(" ")
                        );
                    }
                    let setter_scope = scope.with_expected_type(binding.ty.clone());
                    let arg = args
                        .first()
                        .map(|a| {
                            let code = emit_expr_owned(a, ctx, &setter_scope);
                            if matches!(binding.ty, Some(TypeIR::Option(_)))
                                && !is_option_expr(a, ctx, scope)
                                && !matches!(a, ExprIR::NullLit)
                                && !code.starts_with("Some(")
                                && code != "None"
                            {
                                format!("Some({code})")
                            } else {
                                code
                            }
                        })
                        .unwrap_or_else(|| "()".to_string());
                    return format!("{}.set({arg})", binding.rust_name);
                }
                VarKind::Dispatch => {
                    let arg = args
                        .first()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .unwrap_or_else(|| "()".to_string());
                    return format!("{}.call({arg})", binding.rust_name);
                }
                VarKind::Transition => {
                    if let Some(ExprIR::ArrowFn { body, .. }) = args.first() {
                        let free = match body {
                            ArrowBody::Expr(e) => {
                                collect_free_vars_expr(e, ctx, scope, &HashSet::new())
                            }
                            ArrowBody::Block(stmts) => {
                                collect_free_vars_stmts(stmts, ctx, scope, &HashSet::new())
                            }
                        };
                        let clones = clone_preamble(&free, scope);
                        let inner_scope = scope.child();
                        let body_code = match body {
                            ArrowBody::Expr(e) => format!("{};", emit_expr(e, ctx, &inner_scope)),
                            ArrowBody::Block(stmts) => {
                                let mut s = inner_scope;
                                let mutables = find_reassigned_locals(stmts);
                                emit_stmts(stmts, ctx, &mut s, &mutables, 0)
                            }
                        };
                        let closure = if clones.is_empty() {
                            format!("move || {{ {body_code} }}")
                        } else {
                            format!("{{ {} move || {{ {body_code} }} }}", clones.join(" "))
                        };
                        return format!("{}.call(Arc::new({closure}))", binding.rust_name);
                    }
                    let arg = args
                        .first()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .unwrap_or_else(|| "move || {}".to_string());
                    return format!("{}.call(Arc::new({arg}))", binding.rust_name);
                }
                VarKind::Navigate => {
                    let target = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"/\"".to_string());
                    return format!("{}.push({target})", binding.rust_name);
                }
                VarKind::CallbackVar { param_count } => {
                    return emit_callback_call(
                        &binding.rust_name,
                        *param_count,
                        binding.ty.as_ref(),
                        args,
                        ctx,
                        scope,
                    );
                }
                VarKind::Handler {
                    param_count,
                    is_event_handler,
                } => {
                    if *is_event_handler || *param_count == 0 {
                        return format!("{}.call(())", binding.rust_name);
                    }
                    return emit_callback_call(
                        &binding.rust_name,
                        *param_count,
                        binding.ty.as_ref(),
                        args,
                        ctx,
                        scope,
                    );
                }
                _ => {
                    if let Some(ty) = &binding.ty {
                        let resolved = ctx.resolve_alias(ty);
                        if matches!(resolved, TypeIR::Named(n) if n == "ZustandSet") {
                            return emit_zustand_set_call(&binding.rust_name, args, ctx, scope);
                        }
                        if matches!(resolved, TypeIR::Named(n) if n == "ZustandGet") {
                            return format!("{}.call()", binding.rust_name);
                        }
                        if let TypeIR::Callback { params, .. } = resolved {
                            return emit_callback_call(
                                &binding.rust_name,
                                params.len(),
                                Some(resolved),
                                args,
                                ctx,
                                scope,
                            );
                        }
                    }
                }
            }
        }

        match name.as_str() {
            "Number" => {
                if let Some(arg) = args.first() {
                    if is_string_expr(arg, ctx, scope) {
                        return format!(
                            "{}.trim().parse::<f64>().unwrap_or(0.0_f64)",
                            emit_expr_as_str(arg, ctx, scope)
                        );
                    }
                    return format!("({} as f64)", emit_num_operand(arg, ctx, scope));
                }
                return "0.0_f64".to_string();
            }
            "isFinite" if scope.get(name).is_none() && !ctx.helpers.contains_key("isFinite") => {
                let val = match args.first() {
                    Some(arg) if is_string_expr(arg, ctx, scope) => format!(
                        "{}.trim().parse::<f64>().unwrap_or(f64::NAN)",
                        emit_expr_as_str(arg, ctx, scope)
                    ),
                    Some(arg) => emit_num_operand(arg, ctx, scope),
                    None => "f64::NAN".to_string(),
                };
                return format!("js_is_finite({val})");
            }
            "String" => {
                if let Some(arg) = args.first() {
                    if infer_expr_type(arg, ctx, scope).is_some_and(|t| is_json_type(&t, ctx)) {
                        return format!("js_as_string(&({}))", emit_expr(arg, ctx, scope));
                    }
                    return emit_display_arg(arg, ctx, scope);
                }
                return "String::new()".to_string();
            }
            "Boolean" => {
                if let Some(arg) = args.first() {
                    return emit_bool_expr(arg, ctx, scope);
                }
                return "false".to_string();
            }
            "parseInt" => {
                if let Some(arg) = args.first() {
                    if let Some(radix) = args.get(1) {
                        return format!(
                            "(i64::from_str_radix({}.trim(), ({}) as u32).unwrap_or(0) as f64)",
                            emit_expr_as_str(arg, ctx, scope),
                            emit_num_operand(radix, ctx, scope)
                        );
                    }
                    return format!(
                        "{}.trim().parse::<f64>().unwrap_or(0.0_f64)",
                        emit_expr_as_str(arg, ctx, scope)
                    );
                }
                return "0.0_f64".to_string();
            }
            "parseFloat" => {
                if let Some(arg) = args.first() {
                    return format!(
                        "{}.trim().parse::<f64>().unwrap_or(0.0_f64)",
                        emit_expr_as_str(arg, ctx, scope)
                    );
                }
                return "0.0_f64".to_string();
            }
            "clsx" | "cn" | "twMerge" => {
                return emit_clsx_call(args, ctx, scope);
            }
            "setTimeout" => {
                let cb = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "move || {}".to_string());
                let ms = args
                    .get(1)
                    .map(|a| format!("(({}) as f64)", emit_num_operand(a, ctx, scope)))
                    .unwrap_or_else(|| "0.0_f64".to_string());
                return format!("(rusty_runtime::timers::set_timeout({cb}, {ms}) as f64)");
            }
            "setInterval" => {
                let cb = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "move || {}".to_string());
                let ms = args
                    .get(1)
                    .map(|a| format!("(({}) as f64)", emit_num_operand(a, ctx, scope)))
                    .unwrap_or_else(|| "0.0_f64".to_string());
                return format!("(rusty_runtime::timers::set_interval({cb}, {ms}) as f64)");
            }
            "clearTimeout" | "clearInterval" => {
                let id = args
                    .first()
                    .map(|a| format!("({}) as u64", emit_num_operand(a, ctx, scope)))
                    .unwrap_or_else(|| "0_u64".to_string());
                return format!("rusty_runtime::timers::clear_timer({id})");
            }
            "requestAnimationFrame" => {
                if let Some(ExprIR::Ident(arg_name)) = args.first()
                    && scope.defining_local.as_deref() == Some(arg_name.as_str())
                {
                    return "request_animation_frame(|| {})".to_string();
                }
                let cb = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "|| {}".to_string());
                return format!("request_animation_frame({cb})");
            }
            "cancelAnimationFrame" => {
                let id = args
                    .first()
                    .map(|a| emit_num_operand(a, ctx, scope))
                    .unwrap_or_else(|| "0.0_f64".to_string());
                return format!("cancel_animation_frame({id})");
            }
            "structuredClone" => {
                let val = args
                    .first()
                    .map(|a| emit_expr(a, ctx, scope))
                    .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                return format!("({val}).clone()");
            }
            "encodeURIComponent" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_encode_uri_component({s})");
            }
            "decodeURIComponent" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_decode_uri_component({s})");
            }
            "encodeURI" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_encode_uri({s})");
            }
            "decodeURI" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_decode_uri({s})");
            }
            "btoa" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_btoa({s})");
            }
            "atob" => {
                let s = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_atob({s})");
            }
            "queueMicrotask" => {
                let cb = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "|| {}".to_string());
                return format!("js_queue_microtask({cb})");
            }
            "getComputedStyle" => {
                let el = args
                    .first()
                    .map(|a| emit_expr(a, ctx, scope))
                    .unwrap_or_else(|| "()".to_string());
                return format!("js_get_computed_style(&{el})");
            }
            "matchMedia" if scope.get(name).is_none() => {
                let q = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("match_media({q})");
            }
            "addEventListener" if scope.get(name).is_none() => {
                let ev = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                let cb = args
                    .get(1)
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "|| {}".to_string());
                return format!("add_event_listener({ev}, {cb})");
            }
            "removeEventListener" if scope.get(name).is_none() => {
                let ev = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                let cb = args
                    .get(1)
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "|| {}".to_string());
                return format!("remove_event_listener({ev}, {cb})");
            }
            "lazy" if scope.get(name).is_none() => {
                let loader = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "|| ()".to_string());
                return format!("js_lazy({loader})");
            }
            "require" if scope.get(name).is_none() => {
                let module = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("js_require({module})");
            }
            "useShallow" if scope.get(name).is_none() => {
                let selector = match args.first() {
                    Some(ExprIR::ArrowFn {
                        params,
                        body,
                        is_async,
                    }) => emit_arrow_fn_with_param_types(
                        params,
                        body,
                        *is_async,
                        &[TypeIR::JsonValue],
                        None,
                        ctx,
                        scope,
                    ),
                    Some(a) => emit_expr_owned(a, ctx, scope),
                    None => "|s| s".to_string(),
                };
                return format!("use_shallow({selector})");
            }
            "useSyncExternalStore" if scope.get(name).is_none() => {
                let emitted_args = args
                    .iter()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .collect::<Vec<_>>()
                    .join(", ");
                if args.len() >= 3 {
                    return format!("use_sync_external_store_3({emitted_args})");
                }
                return format!("use_sync_external_store({emitted_args})");
            }
            "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError"
            | "URIError" | "EvalError" | "DOMException"
                if scope.get(name).is_none() && !ctx.helpers.contains_key(name) =>
            {
                let msg = match args.first() {
                    Some(arg) => emit_expr_as_str(arg, ctx, scope).to_string(),
                    None => "\"\"".to_string(),
                };
                return format!("JsError {{ message: {msg}.to_string() }}");
            }
            "useMemo" if scope.get(name).is_none() && !ctx.helpers.contains_key(name) => {
                if let Some(first) = args.first() {
                    return format!("({})()", emit_expr(first, ctx, scope));
                }
            }
            "useCallback" if scope.get(name).is_none() && !ctx.helpers.contains_key(name) => {
                if let Some(first) = args.first() {
                    return emit_expr_owned(first, ctx, scope);
                }
            }
            "create" if scope.get(name).is_none() && !ctx.helpers.contains_key("create") => {
                if args.len() == 1
                    && let Some(ExprIR::ArrowFn {
                        params,
                        body,
                        is_async,
                    }) = args.first()
                {
                    return match params.len() {
                        0 => format!(
                            "zustand_create_0({})",
                            emit_arrow_fn_with_param_types(
                                params, body, *is_async, &[], None, ctx, scope
                            )
                        ),
                        1 => format!(
                            "zustand_create_1({})",
                            emit_arrow_fn_with_param_types(
                                params,
                                body,
                                *is_async,
                                &[TypeIR::Named("ZustandSet".to_string())],
                                None,
                                ctx,
                                scope,
                            )
                        ),
                        2 => format!(
                            "zustand_create_2({})",
                            emit_arrow_fn_with_param_types(
                                params,
                                body,
                                *is_async,
                                &[
                                    TypeIR::Named("ZustandSet".to_string()),
                                    TypeIR::Named("ZustandGet".to_string()),
                                ],
                                None,
                                ctx,
                                scope,
                            )
                        ),
                        _ => format!(
                            "create({})",
                            emit_arrow_fn(params, body, *is_async, ctx, scope)
                        ),
                    };
                }
                let emitted_args = args
                    .iter()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .collect::<Vec<_>>()
                    .join(", ");
                return format!("create({emitted_args})");
            }
            "vec2" if scope.get(name).is_none() && !ctx.helpers.contains_key("vec2") => {
                if matches!(args.len(), 1 | 2) {
                    let emitted = args
                        .iter()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("tsl_vec2_{}({emitted})", args.len());
                }
            }
            "vec3" if scope.get(name).is_none() && !ctx.helpers.contains_key("vec3") => {
                if matches!(args.len(), 1..=3) {
                    let emitted = args
                        .iter()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("tsl_vec3_{}({emitted})", args.len());
                }
            }
            "vec4" if scope.get(name).is_none() && !ctx.helpers.contains_key("vec4") => {
                if matches!(args.len(), 1..=4) {
                    let emitted = args
                        .iter()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("tsl_vec4_{}({emitted})", args.len());
                }
            }
            "texture" if scope.get(name).is_none() && !ctx.helpers.contains_key("texture") => {
                if matches!(args.len(), 1..=3) {
                    let emitted = args
                        .iter()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("tsl_texture_{}({emitted})", args.len());
                }
            }
            "texture3D" if scope.get(name).is_none() && !ctx.helpers.contains_key("texture3D") => {
                if matches!(args.len(), 1..=3) {
                    let emitted = args
                        .iter()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("tsl_texture3d_{}({emitted})", args.len());
                }
            }
            "createImageBitmap"
                if scope.get(name).is_none() && !ctx.helpers.contains_key(name) =>
            {
                let src = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                return format!("create_image_bitmap({src})");
            }
            "__rusty_object_omit" => {
                let src_arg = args.first();
                let src = src_arg
                    .map(|a| emit_expr(a, ctx, scope))
                    .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                let keys = match args.get(1) {
                    Some(ExprIR::ArrayLit(items)) => items
                        .iter()
                        .filter_map(|it| match it {
                            SpreadItem::Item(ExprIR::StringLit(s)) => {
                                Some(format!("\"{}\"", escape_rust_string(s)))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => String::new(),
                };
                let is_json_src = src_arg
                    .and_then(|a| infer_expr_type(a, ctx, scope))
                    .is_some_and(|t| matches!(ctx.resolve_alias(&t), TypeIR::JsonValue | TypeIR::Any));
                if is_json_src {
                    return format!("js_object_omit(&{src}, &[{keys}])");
                }
                return format!(
                    "js_object_omit(&serde_json::to_value(&{src}).unwrap_or(serde_json::Value::Null), &[{keys}])"
                );
            }
            _ => {
                if scope.get(name).is_none()
                    && let Some(helper_fn) = ctx.helpers.get(name)
                {
                    let helper_params = ctx
                        .helper_sigs
                        .get(name)
                        .or_else(|| ctx.helper_sigs.get(helper_fn))
                        .map(|s| s.params.as_slice());
                    let emitted_args = emit_args_with_sig(args, helper_params, ctx, scope);
                    let helper_path = ctx.helper_call_path(name, helper_fn);
                    if ctx.custom_hooks.contains(name) || ctx.custom_hooks.contains(helper_fn) {
                        if emitted_args.is_empty() {
                            return format!("{helper_path}(cx)");
                        }
                        return format!("{helper_path}(cx, {emitted_args})");
                    }
                    return format!("{helper_path}({emitted_args})");
                }
            }
        }
    }

    let callee_str = emit_expr(callee, ctx, scope);
    let callee_ty = infer_expr_type(callee, ctx, scope);
    let resolved_callee_ty = callee_ty.as_ref().map(|t| ctx.resolve_alias(t));
    if let Some(cb_ty @ TypeIR::Callback { params, .. }) = resolved_callee_ty {
        return emit_callback_call(&callee_str, params.len(), Some(cb_ty), args, ctx, scope);
    }
    if matches!(resolved_callee_ty, Some(TypeIR::Named(n)) if n == "ZustandSet") {
        return emit_zustand_set_call(&callee_str, args, ctx, scope);
    }
    if matches!(resolved_callee_ty, Some(TypeIR::Named(n)) if n == "ZustandGet") {
        return format!("{callee_str}.call()");
    }
    if matches!(
        resolved_callee_ty,
        Some(TypeIR::Named(n)) if matches!(n.as_str(), "ZustandStore" | "UseBoundStore" | "StoreApi")
    ) {
        if args.is_empty() {
            return format!("{callee_str}.get_state()");
        }
        if args.len() == 1 {
            let sel = match &args[0] {
                ExprIR::ArrowFn {
                    params,
                    body,
                    is_async,
                } => emit_arrow_fn_with_param_types(
                    params,
                    body,
                    *is_async,
                    &[TypeIR::JsonValue],
                    None,
                    ctx,
                    scope,
                ),
                other => emit_expr_owned(other, ctx, scope),
            };
            return format!("{callee_str}.select({sel})");
        }
    }
    // Immediately-invoked arrow functions: `(async () => { ... })()`. Without parentheses Rust
    // parses `move || async move { .. }()` as calling the async block itself (E0618), so wrap
    // the closure. An async closure yields a future — run it instead of dropping it.
    if let ExprIR::ArrowFn { .. } = callee {
        let closure = emit_expr(callee, ctx, scope);
        let emitted_args = args
            .iter()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .collect::<Vec<_>>()
            .join(", ");
        let called = format!("({closure})({emitted_args})");
        if matches!(callee, ExprIR::ArrowFn { is_async: true, .. }) {
            if scope.in_async {
                return format!("{called}.await");
            }
            return format!("{{ spawn_async({called}); serde_json::Value::Null }}");
        }
        return called;
    }
    // A JSON `Value`/string is not callable in Rust (E0618). Evaluate the arguments for their
    // side effects and yield the expected type's default instead.
    if matches!(
        resolved_callee_ty,
        Some(TypeIR::JsonValue | TypeIR::String | TypeIR::Any)
    ) {
        let mut parts: Vec<String> = Vec::with_capacity(args.len() + 1);
        for a in args {
            let code = emit_expr_owned(a, ctx, scope);
            parts.push(format!("let _ = {code};"));
        }
        let tail = match scope
            .expected_type
            .as_ref()
            .map(|t| ctx.resolve_alias(t).clone())
        {
            Some(TypeIR::Option(_)) => "None".to_string(),
            Some(ref t) if ty_has_default(t, ctx) => "Default::default()".to_string(),
            _ => "serde_json::Value::Null".to_string(),
        };
        parts.push(tail);
        return format!("{{ {} }}", parts.join(" "));
    }
    // An optional `Callback` binding: guard the call so `None` degrades to a default value
    // instead of failing to compile (E0618 on `Option<Callback<..>>`).
    if let Some(TypeIR::Option(inner)) = resolved_callee_ty
        && let TypeIR::Callback {
            params: cb_params, ..
        } = ctx.resolve_alias(inner)
    {
        let guarded = emit_callback_call(
            "__f",
            cb_params.len(),
            Some(ctx.resolve_alias(inner)),
            args,
            ctx,
            scope,
        );
        let none_arm = match scope
            .expected_type
            .as_ref()
            .map(|t| ctx.resolve_alias(t).clone())
        {
            Some(TypeIR::Option(_)) => "None".to_string(),
            Some(ref t) if ty_has_default(t, ctx) => "Default::default()".to_string(),
            _ => "serde_json::Value::Null".to_string(),
        };
        return format!(
            "{{ let __wave8_opt_cb = {callee_str}; match __wave8_opt_cb {{ Some(__f) => {{ {guarded} }}, None => {{ {none_arm} }} }} }}"
        );
    }
    let emitted_args = args
        .iter()
        .map(|a| emit_expr_owned(a, ctx, scope))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{callee_str}({emitted_args})")
}

fn emit_zustand_value_arg(arg: Option<&ExprIR>, ctx: &CodegenCtx, scope: &Scope) -> String {
    let Some(arg) = arg else {
        return "serde_json::Value::Null".to_string();
    };
    let json_scope = scope.with_expected_type(Some(TypeIR::JsonValue));
    let code = emit_expr_owned(arg, ctx, &json_scope);
    let is_json = infer_expr_type(arg, ctx, &json_scope)
        .is_some_and(|t| matches!(ctx.resolve_alias(&t), TypeIR::JsonValue | TypeIR::Any));
    if is_json || code.starts_with("serde_json::") {
        code
    } else {
        format!("serde_json::to_value({code}).unwrap_or(serde_json::Value::Null)")
    }
}

fn emit_zustand_set_call(recv: &str, args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    if let Some(ExprIR::ArrowFn {
        params,
        body,
        is_async,
    }) = args.first()
    {
        let closure = emit_arrow_fn_with_param_types(
            params,
            body,
            *is_async,
            &[TypeIR::JsonValue],
            Some(TypeIR::JsonValue),
            ctx,
            scope,
        );
        return format!("{recv}.update({closure})");
    }
    format!(
        "{recv}.call({})",
        emit_zustand_value_arg(args.first(), ctx, scope)
    )
}

fn emit_callback_call(
    rust_name: &str,
    param_count: usize,
    cb_ty: Option<&TypeIR>,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let expected_params: &[TypeIR] = match cb_ty.map(|t| ctx.resolve_alias(t)) {
        Some(TypeIR::Callback { params, .. }) => params.as_slice(),
        _ => &[],
    };
    let effective_count = param_count.max(expected_params.len());
    if effective_count == 0 {
        return format!("{rust_name}.call(())");
    }
    let mut emitted = Vec::with_capacity(effective_count.max(args.len()));
    for (idx, arg) in args.iter().enumerate() {
        let pty = expected_params.get(idx);
        let arg_scope = scope.with_expected_type(pty.cloned());
        let code = emit_expr_owned(arg, ctx, &arg_scope);
        let code = match pty {
            Some(t) => coerce_emitted_to_expected(arg, code, t, ctx, &arg_scope),
            None => code,
        };
        emitted.push(code);
    }
    for idx in args.len()..effective_count {
        if let Some(TypeIR::Option(_)) = expected_params.get(idx) {
            emitted.push("None".to_string());
        } else {
            emitted.push("Default::default()".to_string());
        }
    }
    if emitted.len() == 1 {
        format!("{rust_name}.call({})", emitted[0])
    } else {
        format!("{rust_name}.call(({}))", emitted.join(", "))
    }
}

fn emit_fetch_headers(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    if let ExprIR::ObjectLit { fields, .. } = expr {
        if fields.is_empty() {
            return "HashMap::new()".to_string();
        }
        let entries = fields
            .iter()
            .map(|f| {
                format!(
                    "(\"{}\".to_string(), format!(\"{{}}\", {}))",
                    escape_rust_string(&f.key),
                    emit_expr(&f.value, ctx, scope)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return format!("HashMap::from([{entries}])");
    }
    emit_expr_owned(expr, ctx, scope)
}

fn emit_clsx_map(fields: &[rusty_ir::ObjectFieldIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    let pairs = fields
        .iter()
        .map(|f| {
            format!(
                "(\"{}\", {})",
                escape_rust_string(&f.key),
                emit_bool_expr(&f.value, ctx, scope)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("clsx_map(&[{pairs}])")
}

fn emit_clsx_call(args: &[ExprIR], ctx: &CodegenCtx, scope: &Scope) -> String {
    let has_object_arg = args.iter().any(|a| matches!(a, ExprIR::ObjectLit { .. }));
    if has_object_arg {
        let non_empty: Vec<&ExprIR> = args
            .iter()
            .filter(|a| !matches!(a, ExprIR::NullLit | ExprIR::BoolLit(false)))
            .collect();
        if non_empty.len() == 1
            && let ExprIR::ObjectLit { fields, .. } = non_empty[0]
        {
            return emit_clsx_map(fields, ctx, scope);
        }
        let entries = non_empty
            .iter()
            .map(|arg| match arg {
                ExprIR::ObjectLit { fields, .. } => emit_clsx_map(fields, ctx, scope),
                ExprIR::Binary {
                    op: BinaryOp::And,
                    left,
                    right,
                } => format!(
                    "if {} {{ format!(\"{{}}\", {}) }} else {{ String::new() }}",
                    emit_bool_expr(left, ctx, scope),
                    emit_expr(right, ctx, scope)
                ),
                ExprIR::Conditional {
                    test,
                    consequent,
                    alternate,
                } => format!(
                    "if {} {{ format!(\"{{}}\", {}) }} else {{ format!(\"{{}}\", {}) }}",
                    emit_bool_expr(test, ctx, scope),
                    emit_expr(consequent, ctx, scope),
                    emit_expr(alternate, ctx, scope)
                ),
                other if is_option_expr(other, ctx, scope) => format!(
                    "{}.as_ref().map(|__c| format!(\"{{}}\", __c)).unwrap_or_default()",
                    emit_expr(other, ctx, scope)
                ),
                other => format!("format!(\"{{}}\", {})", emit_expr(other, ctx, scope)),
            })
            .collect::<Vec<_>>()
            .join(", ");
        return format!("join_classes(&[{entries}])");
    }

    let entries = args
        .iter()
        .map(|arg| match arg {
            ExprIR::Binary {
                op: BinaryOp::And,
                left,
                right,
            } => format!(
                "if {} {{ Some(format!(\"{{}}\", {})) }} else {{ None }}",
                emit_bool_expr(left, ctx, scope),
                emit_expr(right, ctx, scope)
            ),
            ExprIR::Conditional {
                test,
                consequent,
                alternate,
            } => format!(
                "if {} {{ Some(format!(\"{{}}\", {})) }} else {{ Some(format!(\"{{}}\", {})) }}",
                emit_bool_expr(test, ctx, scope),
                emit_expr(consequent, ctx, scope),
                emit_expr(alternate, ctx, scope)
            ),
            ExprIR::NullLit | ExprIR::BoolLit(false) => "None".to_string(),
            other if is_option_expr(other, ctx, scope) => {
                format!(
                    "{}.as_ref().map(|__c| format!(\"{{}}\", __c))",
                    emit_expr(other, ctx, scope)
                )
            }
            other => format!("Some(format!(\"{{}}\", {}))", emit_expr(other, ctx, scope)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("clsx(&[{entries}])")
}

fn emit_storage_method(
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    match method {
        "getItem" => {
            let key = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            Some(format!("rusty_runtime::storage::get_item({key})"))
        }
        "setItem" => {
            let key = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            let val = args
                .get(1)
                .map(|a| format!("&format!(\"{{}}\", {})", emit_expr(a, ctx, scope)))
                .unwrap_or_else(|| "\"\"".to_string());
            Some(format!("rusty_runtime::storage::set_item({key}, {val})"))
        }
        "removeItem" => {
            let key = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            Some(format!("rusty_runtime::storage::remove_item({key})"))
        }
        "clear" => Some("rusty_runtime::storage::clear()".to_string()),
        _ => None,
    }
}

fn is_regexp_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    matches!(expr, ExprIR::RegExpLit { .. })
        || matches!(
            infer_expr_type(expr, ctx, scope),
            Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsRegExp" | "RegExp")
        )
}

/// Key/value `TypeIR` for a JS Map-like receiver whose Rust representation is `HashMap`.
fn map_key_val_ty(ty: &TypeIR, ctx: &CodegenCtx) -> Option<(TypeIR, TypeIR)> {
    match ctx.resolve_alias(ty) {
        TypeIR::Map(k, v) => Some((k.as_ref().clone(), v.as_ref().clone())),
        TypeIR::Named(n) if matches!(n.as_str(), "Map" | "ReadonlyMap" | "WeakMap") => {
            // Bare TS Map types lower to `HashMap<String, serde_json::Value>`.
            Some((TypeIR::String, TypeIR::JsonValue))
        }
        _ => None,
    }
}

fn map_key_val_ty_of_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> Option<(TypeIR, TypeIR)> {
    let ty = infer_expr_type(expr, ctx, scope)?;
    let unwrapped = match ty {
        TypeIR::Option(inner) => *inner,
        other => other,
    };
    map_key_val_ty(&unwrapped, ctx)
}

fn is_js_set_ty(ty: &TypeIR) -> bool {
    matches!(ty, TypeIR::Named(n) if n == "JsSet" || n.starts_with("JsSet<"))
}

fn is_promise_stub_ty(ty: &TypeIR, ctx: &CodegenCtx) -> bool {
    matches!(
        ctx.resolve_alias(ty),
        TypeIR::Named(n) if matches!(n.as_str(), "Promise" | "JsPromiseStub")
    )
}

fn lookup_class_method_ir<'a>(
    ctx: &'a CodegenCtx,
    cls_name: &str,
    method: &str,
) -> Option<&'a rusty_ir::ClassMethodIR> {
    let mut cur = cls_name.to_string();
    let snake = var_ident(method);
    for _ in 0..=16 {
        let tid = type_ident(&cur);
        if let Some(cls) = ctx.class_defs.get(&cur).or_else(|| ctx.class_defs.get(&tid))
            && let Some(m) = cls
                .methods
                .iter()
                .find(|m| m.name == method || m.name == snake || var_ident(&m.name) == snake)
        {
            return Some(m);
        }
        let next = ctx
            .class_super
            .get(&cur)
            .or_else(|| ctx.class_super.get(&tid))
            .cloned();
        match next {
            Some(n) => cur = n,
            None => break,
        }
    }
    None
}

fn callback_ret_is_future(receiver: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    match infer_expr_type(receiver, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()) {
        Some(TypeIR::Callback { ret, .. }) => is_promise_stub_ty(&ret, ctx),
        Some(TypeIR::Option(inner)) => match ctx.resolve_alias(&inner) {
            TypeIR::Callback { ret, .. } => is_promise_stub_ty(ret, ctx),
            _ => false,
        },
        _ => false,
    }
}

/// Decide whether `await <inner>` should emit `.await` in Rust.
/// Rust `async fn` / `Future` values need `.await`, whereas JS `Promise<T>` values that were
/// lowered to plain synchronous Rust types (`Value`, `Vec<T>`, structs, `Callback::call` results,
/// non-async helpers returning `Promise<T>` in TS) are already resolved values.
fn should_emit_await(inner: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    match inner {
        ExprIR::Fetch { .. } => true,
        ExprIR::Unsupported { .. } => false,
        ExprIR::MethodCall {
            receiver, method, ..
        } => {
            if let ExprIR::Ident(name) = receiver.as_ref()
                && name == "Promise"
            {
                return match method.as_str() {
                    "all" | "allSettled" | "race" => true,
                    "resolve" | "reject" => false,
                    _ => true,
                };
            }
            if matches!(method.as_str(), "json" | "blob") {
                return false;
            }
            if matches!(method.as_str(), "text" | "arrayBuffer") {
                let r_ty = infer_expr_type(receiver, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone());
                let mut rt = r_ty;
                if let Some(TypeIR::Option(inner_r)) = rt {
                    rt = Some(ctx.resolve_alias(&inner_r).clone());
                }
                return matches!(
                    rt,
                    Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "Blob" | "File")
                );
            }
            if method == "call" {
                return callback_ret_is_future(receiver, ctx, scope);
            }
            let raw_r_ty = infer_expr_type(receiver, ctx, scope)
                .map(|t| ctx.resolve_alias(&t).clone());
            if matches!(method.as_str(), "finally" | "catch" | "then")
                && !matches!(raw_r_ty, Some(TypeIR::JsonValue | TypeIR::Any))
                && !matches!(
                    raw_r_ty,
                    Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "JsPromiseStub" | "Promise")
                )
            {
                return false;
            }
            let mut r_ty = raw_r_ty;
            if let Some(TypeIR::Option(inner_r)) = r_ty {
                r_ty = Some(ctx.resolve_alias(&inner_r).clone());
            }
            if matches!(
                method.as_str(),
                "init" | "readRenderTargetPixelsAsync" | "read_render_target_pixels_async"
            ) && matches!(
                r_ty,
                Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "WebGLRenderer" | "WebGPURenderer")
            ) {
                return true;
            }
            if let Some(TypeIR::Named(cls_name)) = &r_ty
                && let Some(m_ir) = lookup_class_method_ir(ctx, cls_name, method)
            {
                if m_ir.is_async {
                    return true;
                }
                return m_ir
                    .return_type
                    .as_ref()
                    .is_some_and(|rt| is_promise_stub_ty(rt, ctx));
            }
            // Struct fields holding a `Callback` are always synchronous unless they return a Promise stub.
            if let Some(TypeIR::Named(cls_name)) = &r_ty
                && let Some(field) = ctx.lookup_struct_field(cls_name, method)
            {
                let fty = ctx.resolve_alias(&field.ty);
                let maybe_ret = match fty {
                    TypeIR::Callback { ret, .. } => Some(ret.as_ref()),
                    TypeIR::Option(inner) => match ctx.resolve_alias(inner) {
                        TypeIR::Callback { ret, .. } => Some(ret.as_ref()),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(ret) = maybe_ret {
                    return is_promise_stub_ty(ret, ctx);
                }
            }
            !matches!(r_ty, Some(TypeIR::JsonValue | TypeIR::Any))
        }
        ExprIR::Call { callee, .. } => {
            if let ExprIR::Ident(name) = callee.as_ref() {
                let mut handled_binding = false;
                if let Some(binding) = scope.get(name) {
                    match &binding.kind {
                        VarKind::CallbackVar { .. } | VarKind::Handler { .. } => {
                            handled_binding = true;
                        }
                        VarKind::Setter | VarKind::Transition | VarKind::Navigate => {
                            return false;
                        }
                        _ => {}
                    }
                    if !handled_binding
                        && let Some(ty) = &binding.ty
                        && let TypeIR::Callback { .. } = ctx.resolve_alias(ty)
                    {
                        handled_binding = true;
                    }
                    if handled_binding {
                        return binding
                            .ty
                            .as_ref()
                            .and_then(|t| match ctx.resolve_alias(t) {
                                TypeIR::Callback { ret, .. } => Some(is_promise_stub_ty(ret, ctx)),
                                _ => None,
                            })
                            .unwrap_or(false);
                    }
                    if let Some(ty) = &binding.ty
                        && let TypeIR::Named(n) = ctx.resolve_alias(ty)
                        && matches!(n.as_str(), "ZustandSet" | "ZustandGet")
                    {
                        return false;
                    }
                }
                if scope.get(name).is_none() && ctx.const_call_path(name).is_some() {
                    return false;
                }
                if name == "createImageBitmap"
                    && scope.get(name).is_none()
                    && !ctx.helpers.contains_key(name)
                {
                    return true;
                }
                // Local bindings shadow cross-module helpers; never consult ctx.helpers when shadowed.
                if scope.get(name).is_none()
                    && let Some(helper_fn) = ctx.helpers.get(name)
                {
                    if ctx.async_helpers.contains(&ctx.helper_call_path(name, helper_fn)) {
                        return true;
                    }
                    return ctx
                        .helper_sigs
                        .get(name)
                        .or_else(|| ctx.helper_sigs.get(helper_fn))
                        .and_then(|s| s.return_type.as_ref())
                        .is_some_and(|rt| is_promise_stub_ty(rt, ctx));
                }
            } else {
                if let Some(cb_ty) = infer_expr_type(callee, ctx, scope) {
                    let resolved = ctx.resolve_alias(&cb_ty);
                    let maybe_ret = match resolved {
                        TypeIR::Callback { ret, .. } => Some(ret.as_ref()),
                        TypeIR::Option(inner) => match ctx.resolve_alias(inner) {
                            TypeIR::Callback { ret, .. } => Some(ret.as_ref()),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(ret) = maybe_ret {
                        return is_promise_stub_ty(ret, ctx);
                    }
                }
                if let ExprIR::Member { property, .. } = callee.as_ref()
                    && scope.get(property).is_none()
                    && let Some(helper_fn) = ctx.helpers.get(property)
                {
                    if ctx.async_helpers.contains(&ctx.helper_call_path(property, helper_fn)) {
                        return true;
                    }
                    return ctx
                        .helper_sigs
                        .get(property)
                        .or_else(|| ctx.helper_sigs.get(helper_fn))
                        .and_then(|s| s.return_type.as_ref())
                        .is_some_and(|rt| is_promise_stub_ty(rt, ctx));
                }
            }
            if let Some(ty) = infer_expr_type(callee, ctx, scope)
                && let TypeIR::Callback { ret, .. } = ctx.resolve_alias(&ty)
            {
                return is_promise_stub_ty(ret, ctx);
            }
            true
        }
        ExprIR::Ident(_)
        | ExprIR::Member { .. }
        | ExprIR::Index { .. }
        | ExprIR::ArrayLit(_)
        | ExprIR::ObjectLit { .. }
        | ExprIR::NumberLit(_)
        | ExprIR::StringLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit => match infer_expr_type(inner, ctx, scope) {
            Some(t) if is_promise_stub_ty(&t, ctx) => true,
            Some(_) => false,
            None => true,
        },
        _ => true,
    }
}

/// Emit `.keys().next().value` / `.entries().next().value` iterator-result property access.
fn try_emit_next_value_member(
    object: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    let ExprIR::MethodCall {
        receiver: next_recv,
        method: next_method,
        args: next_args,
    } = object
    else {
        return None;
    };
    if next_method != "next" || !next_args.is_empty() {
        return None;
    }
    let ExprIR::MethodCall {
        receiver: src,
        method: src_method,
        args: src_args,
    } = next_recv.as_ref()
    else {
        return None;
    };
    if !src_args.is_empty() {
        return None;
    }
    if map_key_val_ty_of_expr(src, ctx, scope).is_some() {
        let raw_src = emit_expr(src, ctx, scope);
        let src_is_opt = matches!(
            infer_expr_type(src, ctx, scope),
            Some(TypeIR::Option(_))
        );
        let src_code = if src_is_opt {
            format!("({raw_src}.as_ref().unwrap())")
        } else if matches!(src.as_ref(), ExprIR::Conditional { .. }) {
            format!("({raw_src})")
        } else {
            raw_src
        };
        return match src_method.as_str() {
            "keys" => Some(format!("({src_code}).keys().next().cloned()")),
            "values" => Some(format!("({src_code}).values().next().cloned()")),
            "entries" => Some(format!(
                "({src_code}).iter().next().map(|(__k, __v)| (__k.clone(), __v.clone()))"
            )),
            _ => None,
        };
    }
    None
}

/// Equality condition comparing a loop item binding (`item_var` is a reference) to a JS value.
fn eq_item_expr(
    arg: Option<&ExprIR>,
    item_var: &str,
    elem_ty: Option<&TypeIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let Some(arg) = arg else {
        return "false".to_string();
    };
    let inner_r = elem_ty.map(|t| ctx.resolve_alias(t).clone());
    match inner_r {
        Some(TypeIR::Number) => {
            format!("*{item_var} == {}", emit_num_operand(arg, ctx, scope))
        }
        Some(TypeIR::String) => {
            if matches!(
                infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()),
                Some(TypeIR::JsonValue | TypeIR::Any)
            ) {
                format!(
                    "{item_var}.as_str() == js_as_string(&{}).as_str()",
                    emit_expr(arg, ctx, scope)
                )
            } else {
                format!("{item_var}.as_str() == {}", emit_expr_as_str(arg, ctx, scope))
            }
        }
        Some(TypeIR::Bool) => {
            format!("*{item_var} == {}", emit_bool_expr(arg, ctx, scope))
        }
        _ => {
            format!("*{item_var} == {}", emit_expr(arg, ctx, scope))
        }
    }
}

fn index_cmp_expr(
    arg: &ExprIR,
    recv_ty: &Option<TypeIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let elem_ty = match recv_ty {
        Some(TypeIR::Array(i)) => Some(i.as_ref()),
        _ => None,
    };
    eq_item_expr(Some(arg), "__item", elem_ty, ctx, scope)
}

fn emit_splice_call(
    recv: &str,
    is_json: bool,
    elem_ty: Option<TypeIR>,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let start = args
        .first()
        .map(|a| emit_num_operand(a, ctx, scope))
        .unwrap_or_else(|| "0.0_f64".to_string());
    let (dc_prelude, end_calc) = if let Some(dc) = args.get(1) {
        (
            format!(
                "let __splice_dc_raw = {};",
                emit_num_operand(dc, ctx, scope)
            ),
            "let __splice_end = (__splice_start + (__splice_dc_raw.max(0.0_f64) as usize)).min(__splice_len);".to_string(),
        )
    } else {
        (
            String::new(),
            "let __splice_end = __splice_len;".to_string(),
        )
    };
    let exp_item = if is_json {
        TypeIR::JsonValue
    } else {
        elem_ty.unwrap_or(TypeIR::Any)
    };
    let item_scope = scope.with_expected_type(Some(exp_item.clone()));
    let items: Vec<String> = args
        .iter()
        .skip(2)
        .map(|a| {
            let raw = emit_expr_owned(a, ctx, &item_scope);
            coerce_emitted_to_expected(a, raw, &exp_item, ctx, &item_scope)
        })
        .collect();
    let items_vec = format!("vec![{}]", items.join(", "));
    let prelude =
        format!("let __splice_items = {items_vec}; let __splice_start_raw = {start}; {dc_prelude}");
    if is_json {
        format!(
            "{{ {prelude} let __arr_src = {recv}; let mut __arr = js_iter(&__arr_src).to_vec(); let __splice_len = __arr.len(); let __splice_start = (__splice_start_raw.max(0.0_f64) as usize).min(__splice_len); {end_calc} __arr.splice(__splice_start..__splice_end, __splice_items).collect::<Vec<_>>() }}"
        )
    } else {
        format!(
            "{{ {prelude} let __st = &mut {recv}; let __splice_len = __st.len(); let __splice_start = (__splice_start_raw.max(0.0_f64) as usize).min(__splice_len); {end_calc} __st.splice(__splice_start..__splice_end, __splice_items).collect::<Vec<_>>() }}"
        )
    }
}

fn emit_method_call(
    receiver: &ExprIR,
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    // `super.method(args)` inside a subclass method
    if matches!(receiver, ExprIR::Ident(n) if n == "super")
        && let Some(cls_name) = &scope.in_class
        && let Some(parent_name) = ctx
            .class_super
            .get(cls_name)
            .or_else(|| ctx.class_super.get(&type_ident(cls_name)))
    {
        let m_params = ctx
            .lookup_class_method_sig(parent_name, method)
            .map(|s| s.params.as_slice());
        let emitted = emit_args_with_sig(args, m_params, ctx, scope);
        let self_id = scope.self_ident();
        let m_ident = var_ident(method);
        if ctx.class_names.contains(parent_name)
            || ctx.class_names.contains(&type_ident(parent_name))
        {
            return format!(
                "{{ let __base = {self_id}.inner.lock().unwrap().base.clone(); __base.{m_ident}({emitted}) }}"
            );
        }
        return format!("{self_id}.inner.lock().unwrap().base.{m_ident}({emitted})");
    }

    // `console.<method>.bind(console)`
    if method == "bind"
        && let ExprIR::Member { object, property } = receiver
        && matches!(object.as_ref(), ExprIR::Ident(n) if n == "console")
        && scope.get("console").is_none()
    {
        let macro_name = if matches!(property.as_str(), "error" | "warn") {
            "eprintln"
        } else {
            "println"
        };
        return format!(
            "Callback::new(move |__msg: serde_json::Value| {{ {macro_name}!(\"{{__msg}}\"); }})"
        );
    }

    // `THREE.MathUtils.<method>(...)`
    if let ExprIR::Member { object, property } = receiver
        && matches!(object.as_ref(), ExprIR::Ident(n) if n == "THREE")
        && property == "MathUtils"
    {
        let emitted = args
            .iter()
            .map(|a| emit_expr(a, ctx, scope))
            .collect::<Vec<_>>()
            .join(", ");
        return format!("ThreeMathUtils::{}({emitted})", var_ident(method));
    }

    if let ExprIR::Ident(name) = receiver {
        match name.as_str() {
            "document" if method == "createElement" => {
                if matches!(args.first(), Some(ExprIR::StringLit(s)) if s == "canvas") {
                    return "js_document().create_element_canvas()".to_string();
                }
                let tag = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "\"div\"".to_string());
                return format!("js_document().create_element({tag})");
            }
            "Intl" if method == "DateTimeFormat" => {
                let loc = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                let opts = args
                    .get(1)
                    .map(|a| {
                        emit_expr_owned(a, ctx, &scope.with_expected_type(Some(TypeIR::JsonValue)))
                    })
                    .unwrap_or_else(|| "serde_json::json!({})".to_string());
                return format!("js_intl().date_time_format({loc}, {opts})");
            }
            "Intl" if method == "NumberFormat" => {
                let loc = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                let opts = args
                    .get(1)
                    .map(|a| {
                        emit_expr_owned(a, ctx, &scope.with_expected_type(Some(TypeIR::JsonValue)))
                    })
                    .unwrap_or_else(|| "serde_json::json!({})".to_string());
                return format!("js_intl().number_format({loc}, {opts})");
            }
            "AbortSignal" if method == "abort" => {
                return "AbortSignal::abort()".to_string();
            }
            "AbortSignal" if method == "timeout" => {
                let ms = args
                    .first()
                    .map(|a| emit_num_operand(a, ctx, scope))
                    .unwrap_or_else(|| "0.0_f64".to_string());
                return format!("AbortSignal::timeout({ms})");
            }
            "AbortSignal" if method == "any" => {
                let sigs = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "Vec::<AbortSignal>::new()".to_string());
                return format!("AbortSignal::any({sigs})");
            }
            "Float32Array" | "Float64Array" | "Uint8Array" | "Int8Array" | "Uint8ClampedArray"
            | "Int16Array" | "Uint16Array" | "Int32Array" | "Uint32Array"
                if method == "from" =>
            {
                let is_float = matches!(name.as_str(), "Float32Array" | "Float64Array");
                let wrap = |vec_expr: String| {
                    if is_float {
                        format!("Float32Array::from_vec({vec_expr})")
                    } else {
                        format!("Uint8Array({vec_expr})")
                    }
                };
                let Some(arg0) = args.first() else {
                    return if is_float {
                        "Float32Array::new(0.0_f64)".to_string()
                    } else {
                        "Uint8Array::new(0.0_f64)".to_string()
                    };
                };
                let src = emit_expr_owned(arg0, ctx, scope);
                let src_ty = infer_expr_type(arg0, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone());
                let src_is_str =
                    matches!(src_ty, Some(TypeIR::String)) || is_string_expr(arg0, ctx, scope);
                let src_is_json = matches!(src_ty, Some(TypeIR::JsonValue | TypeIR::Any));
                let src_is_typed_arr = matches!(
                    &src_ty,
                    Some(TypeIR::Named(n))
                        if matches!(n.as_str(), "Float32Array" | "Uint8Array" | "Float64Array")
                );
                let src_is_js_set = src_ty.as_ref().is_some_and(is_js_set_ty);
                if let Some(ExprIR::ArrowFn { params, body, .. }) = args.get(1) {
                    let mut inner_scope = scope.child();
                    let elem_ty = if src_is_str {
                        Some(TypeIR::String)
                    } else if src_is_json {
                        Some(TypeIR::JsonValue)
                    } else if let Some(TypeIR::Array(inner)) = &src_ty {
                        Some(inner.as_ref().clone())
                    } else if src_is_typed_arr {
                        Some(TypeIR::Number)
                    } else {
                        None
                    };
                    let p0_name = params
                        .first()
                        .map(|p| var_ident(&p.name))
                        .unwrap_or_else(|| "__item".to_string());
                    if let Some(p) = params.first() {
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: p0_name.clone(),
                                kind: VarKind::Local,
                                ty: p.ty.clone().or(elem_ty),
                                is_fetch_response: false,
                            },
                        );
                    }
                    let idx_bind = if let Some(p) = params.get(1) {
                        let idx_name = var_ident(&p.name);
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: idx_name.clone(),
                                kind: VarKind::Local,
                                ty: Some(TypeIR::Number),
                                is_fetch_response: false,
                            },
                        );
                        Some(idx_name)
                    } else {
                        None
                    };
                    let body_code = match body {
                        ArrowBody::Expr(e) => {
                            let raw = emit_expr_owned(e, ctx, &inner_scope);
                            let bt = infer_expr_type(e, ctx, &inner_scope)
                                .map(|t| ctx.resolve_alias(&t).clone());
                            if matches!(bt, Some(TypeIR::JsonValue | TypeIR::Any)) {
                                format!("js_as_f64(&({raw}))")
                            } else {
                                format!("({raw}) as f64")
                            }
                        }
                        ArrowBody::Block(stmts) => {
                            let raw = emit_arrow_block(stmts, false, ctx, &mut inner_scope);
                            format!("({raw}) as f64")
                        }
                    };
                    let iter_src = if src_is_str {
                        format!("({src}).chars()")
                    } else if src_is_json {
                        format!("js_iter(&{src}).iter()")
                    } else if src_is_typed_arr || src_is_js_set {
                        format!("{src}.0.iter()")
                    } else {
                        format!("{src}.into_iter()")
                    };
                    let item_bind = if src_is_str {
                        format!("let {p0_name} = __rusty_item.to_string();")
                    } else {
                        format!("let {p0_name} = __rusty_item.clone();")
                    };
                    let mapped = if let Some(idx_name) = idx_bind {
                        format!(
                            "{iter_src}.enumerate().map(|(__rusty_idx, __rusty_item)| {{ {item_bind} let {idx_name} = __rusty_idx as f64; {body_code} }}).collect::<Vec<f64>>()"
                        )
                    } else {
                        format!(
                            "{iter_src}.map(|__rusty_item| {{ {item_bind} {body_code} }}).collect::<Vec<f64>>()"
                        )
                    };
                    return wrap(mapped);
                }
                let vec_expr = if src_is_json {
                    format!(
                        "js_iter(&{src}).iter().map(|__v| js_as_f64(__v)).collect::<Vec<f64>>()"
                    )
                } else if src_is_typed_arr {
                    format!("{src}.0.clone()")
                } else if src_is_js_set {
                    format!("{src}.0.iter().cloned().collect::<Vec<f64>>()")
                } else if src_is_str {
                    format!(
                        "({src}).chars().map(|__ch| __ch.to_string().parse::<f64>().unwrap_or(f64::NAN)).collect::<Vec<f64>>()"
                    )
                } else if matches!(
                    &src_ty,
                    Some(TypeIR::Array(inner)) if matches!(ctx.resolve_alias(inner), TypeIR::JsonValue | TypeIR::Any)
                ) {
                    format!("{src}.into_iter().map(|__v| js_as_f64(&__v)).collect::<Vec<f64>>()")
                } else {
                    format!("{src}.into_iter().map(|__v| __v as f64).collect::<Vec<f64>>()")
                };
                return wrap(vec_expr);
            }
            "String" if method == "fromCharCode" => {
                if has_spread_arg(args) {
                    let mut lines = emit_spread_f64_build(args, ctx, scope);
                    lines.push("__spread.into_iter().filter_map(|__c| char::from_u32(__c as u32)).collect::<String>()".to_string());
                    return format!("{{ {} }}", lines.join(" "));
                }
                let mut lines = vec!["let mut __codes: Vec<f64> = Vec::new();".to_string()];
                for arg in args {
                    lines.push(format!(
                        "__codes.push(({}) as f64);",
                        emit_expr(arg, ctx, scope)
                    ));
                }
                lines.push("__codes.into_iter().filter_map(|__c| char::from_u32(__c as u32)).collect::<String>()".to_string());
                return format!("{{ {} }}", lines.join(" "));
            }
            "localStorage" => {
                if let Some(code) = emit_storage_method(method, args, ctx, scope) {
                    return code;
                }
            }
            "performance" if method == "now" => {
                return "js_performance().now()".to_string();
            }
            "Promise" => match method {
                "resolve" => {
                    return if let Some(arg) = args.first() {
                        emit_expr_owned(arg, ctx, scope)
                    } else {
                        "JsPromiseStub".to_string()
                    };
                }
                "reject" => {
                    if scope.in_try_block {
                        let err = args
                            .first()
                            .map(|a| emit_expr(a, ctx, scope))
                            .unwrap_or_else(|| "\"Promise rejected\"".to_string());
                        return format!(
                            "{{ return Err(JsError::new(format!(\"{{:?}}\", {err}))); }}"
                        );
                    }
                    return "Default::default()".to_string();
                }
                "all" => {
                    let arg = emit_promise_combinator_arg(args.first(), false, ctx, scope);
                    return format!("js_promise_all({arg})");
                }
                "allSettled" => {
                    let arg = emit_promise_combinator_arg(args.first(), true, ctx, scope);
                    return format!("js_promise_all_settled({arg})");
                }
                "race" => {
                    let arg = emit_promise_combinator_arg(args.first(), false, ctx, scope);
                    return format!("js_promise_race({arg})");
                }
                _ => {}
            },
            "Date" if method == "now" => {
                return "now_ms()".to_string();
            }
            "Date" if method == "parse" => {
                let arg = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                return format!("JsDate::from_str_input({arg}).epoch_ms");
            }
            "Date" if method == "UTC" => {
                let year = args
                    .first()
                    .map(|a| emit_num_operand(a, ctx, scope))
                    .unwrap_or_else(|| "1970.0_f64".to_string());
                let month = args
                    .get(1)
                    .map(|a| emit_num_operand(a, ctx, scope))
                    .unwrap_or_else(|| "0.0_f64".to_string());
                let day = args
                    .get(2)
                    .map(|a| emit_num_operand(a, ctx, scope))
                    .unwrap_or_else(|| "1.0_f64".to_string());
                return format!(
                    "JsDate::from_str_input(&format!(\"{{:04}}-{{:02}}-{{:02}}T00:00:00.000Z\", ({year}) as i32, (({month}) as i32) + 1, ({day}) as i32)).epoch_ms"
                );
            }
            "Number" => {
                if method == "isNaN" {
                    let arg = args
                        .first()
                        .map(|a| emit_num_operand(a, ctx, scope))
                        .unwrap_or_else(|| "0.0_f64".to_string());
                    return format!("(({arg}) as f64).is_nan()");
                }
                if method == "isFinite" {
                    let arg = args
                        .first()
                        .map(|a| emit_num_operand(a, ctx, scope))
                        .unwrap_or_else(|| "0.0_f64".to_string());
                    return format!("(({arg}) as f64).is_finite()");
                }
                if method == "isInteger" {
                    let arg = args
                        .first()
                        .map(|a| emit_num_operand(a, ctx, scope))
                        .unwrap_or_else(|| "0.0_f64".to_string());
                    return format!(
                        "{{ let __n = ({arg}) as f64; __n.is_finite() && __n.fract() == 0.0_f64 }}"
                    );
                }
                if method == "isSafeInteger" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr(a, ctx, scope))
                        .unwrap_or_else(|| "0.0_f64".to_string());
                    return format!(
                        "{{ let __n = ({arg}) as f64; __n.is_finite() && __n.fract() == 0.0_f64 && __n.abs() <= 9007199254740991.0_f64 }}"
                    );
                }
                if method == "parseFloat" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"\"".to_string());
                    return format!("({arg}).trim().parse::<f64>().unwrap_or(f64::NAN)");
                }
                if method == "parseInt" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"\"".to_string());
                    let radix = args
                        .get(1)
                        .map(|a| format!("(({}) as u32)", emit_num_operand(a, ctx, scope)))
                        .unwrap_or_else(|| "10_u32".to_string());
                    return format!(
                        "i64::from_str_radix(({arg}).trim(), {radix}).map(|__n| __n as f64).unwrap_or(f64::NAN)"
                    );
                }
            }
            "Array" => {
                if method == "isArray" {
                    let Some(arg) = args.first() else {
                        return "false".to_string();
                    };
                    return if matches!(
                        infer_expr_type(arg, ctx, scope),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        format!("{}.is_array()", emit_expr(arg, ctx, scope))
                    } else {
                        matches!(infer_expr_type(arg, ctx, scope), Some(TypeIR::Array(_)))
                            .to_string()
                    };
                }
                if method == "from" {
                    if let Some(ExprIR::ObjectLit { fields, .. }) = args.first()
                        && let Some(len_field) = fields.iter().find(|f| f.key == "length")
                    {
                        let len_code = emit_expr(&len_field.value, ctx, scope);
                        if let Some(ExprIR::ArrowFn { params, body, .. }) = args.get(1) {
                            let idx_name = params
                                .get(1)
                                .map(|p| var_ident(&p.name))
                                .unwrap_or_else(|| "__idx".to_string());
                            let mut inner_scope = scope.child();
                            if let Some(p) = params.get(1) {
                                inner_scope.insert(
                                    p.name.clone(),
                                    BindingInfo {
                                        rust_name: idx_name.clone(),
                                        kind: VarKind::Local,
                                        ty: Some(TypeIR::Number),
                                        is_fetch_response: false,
                                    },
                                );
                            }
                            if let Some(p) = params.first() {
                                inner_scope.insert(
                                    p.name.clone(),
                                    BindingInfo {
                                        rust_name: "_".to_string(),
                                        kind: VarKind::Local,
                                        ty: None,
                                        is_fetch_response: false,
                                    },
                                );
                            }
                            inner_scope.expected_type = match &scope.expected_type {
                                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                                _ => None,
                            };
                            let body_code = match body {
                                ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
                                ArrowBody::Block(stmts) => {
                                    emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                                }
                            };
                            return format!(
                                "(0..(({len_code}) as usize)).map(|__i| {{ let {idx_name} = __i as f64; {body_code} }}).collect::<Vec<_>>()"
                            );
                        }
                        return format!("vec![Default::default(); ({len_code}) as usize]");
                    }
                    let arg = args
                        .first()
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .unwrap_or_else(|| "Vec::new()".to_string());
                    let a_ty = args.first().and_then(|a| infer_expr_type(a, ctx, scope));
                    if matches!(
                        a_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        return format!("js_iter(&{arg}).to_vec()");
                    }
                    if a_ty.as_ref().is_some_and(|t| is_js_set_ty(ctx.resolve_alias(t))) {
                        return format!("{arg}.0.iter().cloned().collect::<Vec<_>>()");
                    }
                    if matches!(
                        a_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::Named(n)) if matches!(n.as_str(), "Float32Array" | "Uint8Array" | "Float64Array")
                    ) {
                        return format!("{arg}.0.clone()");
                    }
                    return format!("{arg}.into_iter().collect::<Vec<_>>()");
                }
            }
            "Object" => {
                if let Some(arg) = args.first() {
                    let obj = emit_expr(arg, ctx, scope);
                    match method {
                        "keys" => {
                            if matches!(
                                infer_expr_type(arg, ctx, scope)
                                    .as_ref()
                                    .map(|t| ctx.resolve_alias(t)),
                                Some(TypeIR::Map(_, _))
                            ) {
                                return format!("{obj}.keys().cloned().collect::<Vec<_>>()");
                            }
                            return format!("js_object_keys(&{obj})");
                        }
                        "values" => {
                            if matches!(
                                infer_expr_type(arg, ctx, scope)
                                    .as_ref()
                                    .map(|t| ctx.resolve_alias(t)),
                                Some(TypeIR::Map(_, _))
                            ) {
                                return format!("{obj}.values().cloned().collect::<Vec<_>>()");
                            }
                            return format!("js_object_values(&{obj})");
                        }
                        "entries" => {
                            if matches!(
                                infer_expr_type(arg, ctx, scope)
                                    .as_ref()
                                    .map(|t| ctx.resolve_alias(t)),
                                Some(TypeIR::Map(_, _))
                            ) {
                                return format!(
                                    "{obj}.iter().map(|(__k, __v)| (__k.clone(), __v.clone())).collect::<Vec<_>>()"
                                );
                            }
                            return format!("js_object_entries(&{obj})");
                        }
                        "fromEntries" => {
                            if matches!(
                                infer_expr_type(arg, ctx, scope)
                                    .as_ref()
                                    .map(|t| ctx.resolve_alias(t)),
                                Some(TypeIR::JsonValue | TypeIR::Any)
                            ) {
                                return format!("js_object_from_entries(&{obj})");
                            }
                            let m_scope = map_pairs_arg_scope(arg, ctx, scope);
                            let entries_code = emit_expr(arg, ctx, &m_scope);
                            return format!(
                                "{entries_code}.into_iter().collect::<HashMap<_, _>>()"
                            );
                        }
                        "freeze" => {
                            return format!("{obj}.clone()");
                        }
                        "is" => {
                            let rhs = args
                                .get(1)
                                .map(|a| emit_expr(a, ctx, scope))
                                .unwrap_or_else(|| "()".to_string());
                            return format!("({obj} == {rhs})");
                        }
                        "hasOwn" => {
                            let key = args
                                .get(1)
                                .map(|a| emit_expr_as_str(a, ctx, scope))
                                .unwrap_or_else(|| "\"\"".to_string());
                            return if matches!(
                                infer_expr_type(arg, ctx, scope),
                                Some(TypeIR::JsonValue | TypeIR::Any)
                            ) {
                                format!("{obj}.get({key}).is_some()")
                            } else {
                                format!("{obj}.contains_key({key})")
                            };
                        }
                        "assign" => {
                            let target_ser = args
                                .first()
                                .is_none_or(|a| expr_supports_serialize(a, ctx, scope));
                            let mut stmts = if target_ser {
                                vec![format!(
                                    "let mut __obj = serde_json::to_value(&{obj}).unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()));"
                                )]
                            } else {
                                vec!["let mut __obj = serde_json::Value::Object(serde_json::Map::new());".to_string()]
                            };
                            for src in args.iter().skip(1) {
                                if expr_supports_serialize(src, ctx, scope) {
                                    let src_code = emit_expr(src, ctx, scope);
                                    stmts.push(format!(
                                        "if let (Some(__dst), serde_json::Value::Object(__src)) = (__obj.as_object_mut(), serde_json::to_value(&{src_code}).unwrap_or(serde_json::Value::Null)) {{ __dst.extend(__src); }}"
                                    ));
                                }
                            }
                            stmts.push("__obj".to_string());
                            return format!("{{ {} }}", stmts.join(" "));
                        }
                        _ => {}
                    }
                }
            }
            "Math" => {
                if let Some(code) = emit_math_method(method, args, ctx, scope) {
                    return code;
                }
            }
            "JSON" => {
                if method == "stringify" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr(a, ctx, scope))
                        .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                    return format!("serde_json::to_string(&{arg}).unwrap_or_default()");
                }
                if method == "parse" {
                    let arg = args
                        .first()
                        .map(|a| emit_expr_as_str(a, ctx, scope))
                        .unwrap_or_else(|| "\"null\"".to_string());
                    return format!(
                        "serde_json::from_str::<serde_json::Value>({arg}).unwrap_or(serde_json::Value::Null)"
                    );
                }
            }
            "console" => {
                if matches!(method, "log" | "warn" | "error" | "info" | "debug") {
                    let macro_name = if matches!(method, "warn" | "error") {
                        "eprintln"
                    } else {
                        "println"
                    };
                    if args.is_empty() {
                        return format!("{macro_name}!()");
                    }
                    if has_spread_arg(args) {
                        let mut lines =
                            vec!["let mut __parts: Vec<String> = Vec::new();".to_string()];
                        for arg in args {
                            match arg {
                                ExprIR::Spread(inner) => lines.push(format!(
                                    "__parts.extend(({}).iter().map(|__x| format!(\"{{__x:?}}\")));",
                                    emit_expr(inner, ctx, scope)
                                )),
                                other => lines.push(format!(
                                    "__parts.push(format!(\"{{:?}}\", {}));",
                                    emit_expr(other, ctx, scope)
                                )),
                            }
                        }
                        lines.push(format!("{macro_name}!(\"{{}}\", __parts.join(\" \"))"));
                        return format!("{{ {} }}", lines.join(" "));
                    }
                    let placeholders = args
                        .iter()
                        .map(|a| {
                            if matches!(
                                infer_expr_type(a, ctx, scope),
                                Some(TypeIR::String | TypeIR::Number | TypeIR::Bool)
                            ) {
                                "{}"
                            } else {
                                "{:?}"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let emitted_args = args
                        .iter()
                        .map(|a| emit_expr(a, ctx, scope))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return format!("{macro_name}!(\"{placeholders}\", {emitted_args})");
                }
            }
            _ => {}
        }
    }

    if matches!(
        receiver,
        ExprIR::Member { object, property }
            if matches!(object.as_ref(), ExprIR::Ident(w) if w == "window")
                && property == "localStorage"
    ) && let Some(code) = emit_storage_method(method, args, ctx, scope)
    {
        return code;
    }

    if method == "call"
        && let ExprIR::Ident(name) = receiver
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::Setter
    {
        let arg = args
            .first()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .unwrap_or_else(|| "()".to_string());
        return format!("{}.set({arg})", binding.rust_name);
    }

    if has_spread_arg(args) {
        let raw_recv = emit_expr(receiver, ctx, scope);
        let recv_ty = infer_expr_type(receiver, ctx, scope);
        if method == "push" {
            let mut lines = Vec::new();
            let target_elem = match recv_ty.as_ref().map(|t| ctx.resolve_alias(t)) {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            for arg in args {
                match arg {
                    ExprIR::Spread(inner) => {
                        let inner_ty = infer_expr_type(inner, ctx, scope)
                            .map(|t| ctx.resolve_alias(&t).clone());
                        let is_f64_vec_target = target_elem
                            .as_ref()
                            .is_some_and(|et| matches!(ctx.resolve_alias(et), TypeIR::Number));
                        let inner_has_values = matches!(
                            inner_ty,
                            Some(TypeIR::JsonValue | TypeIR::Any)
                        ) || matches!(
                            &inner_ty,
                            Some(TypeIR::Array(elem))
                                if matches!(ctx.resolve_alias(elem), TypeIR::JsonValue | TypeIR::Any)
                        );
                        if is_f64_vec_target && inner_has_values {
                            lines.push(emit_f64_spread_extend(&raw_recv, inner, ctx, scope));
                        } else {
                            let it = emit_cloned_iter_over(inner, ctx, scope);
                            lines.push(format!("{raw_recv}.extend({it});"));
                        }
                    }
                    other => {
                        let raw = emit_expr_owned(other, ctx, scope);
                        let pushed = match &target_elem {
                            Some(et) => coerce_emitted_to_expected(other, raw, et, ctx, scope),
                            None => raw,
                        };
                        lines.push(format!("{raw_recv}.push({pushed});"));
                    }
                }
            }
            lines.push(format!("({raw_recv}.len() as f64)"));
            return format!("{{ {} }}", lines.join(" "));
        }
        let unwrapped_cls = match recv_ty {
            Some(TypeIR::Option(inner)) => match *inner {
                TypeIR::Named(n) => Some(n),
                _ => None,
            },
            Some(TypeIR::Named(n)) => Some(n),
            _ => None,
        };
        let m_params = unwrapped_cls
            .as_deref()
            .and_then(|c| ctx.lookup_class_method_sig(c, method))
            .map(|s| s.params.as_slice());
        let mut lines = emit_spread_json_build(args, ctx, scope);
        let m_ident = var_ident(method);
        if let Some(params) = m_params {
            let unpacked = emit_unpacked_params_from_json(params, ctx, scope);
            lines.push(format!("{raw_recv}.{m_ident}({unpacked})"));
        } else {
            lines.push(format!("{raw_recv}.{m_ident}(__args)"));
        }
        return format!("{{ {} }}", lines.join(" "));
    }

    // `new Array(n).fill(v)` -> `js_array_filled(n, v)`
    if method == "fill"
        && let ExprIR::New {
            callee,
            args: new_args,
        } = receiver
        && matches!(callee.as_ref(), ExprIR::Ident(n) if n == "Array")
    {
        let len = new_args
            .first()
            .map(|a| emit_expr(a, ctx, scope))
            .unwrap_or_else(|| "0.0_f64".to_string());
        let val = args
            .first()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .unwrap_or_else(|| "0.0_f64".to_string());
        return format!("js_array_filled({len}, {val})");
    }

    // `ref.current(...)` when `ref` holds a `Callback`
    if method == "current"
        && let ExprIR::Ident(name) = receiver
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::Ref
    {
        let cb_ty = match &binding.ty {
            Some(TypeIR::Option(inner)) => Some(inner.as_ref()),
            other => other.as_ref(),
        };
        let param_count = match cb_ty {
            Some(TypeIR::Callback { params, .. }) => params.len(),
            _ => args.len(),
        };
        return emit_callback_call(
            &format!("{}.get()", binding.rust_name),
            param_count,
            cb_ty,
            args,
            ctx,
            scope,
        );
    }

    // `this.method(...)` inside class methods -> `self.method(...)` with default args filled
    if matches!(receiver, ExprIR::Ident(n) if n == "this")
        && let Some(cls_name) = &scope.in_class
    {
        let m_params = ctx
            .lookup_class_method_sig(cls_name, method)
            .map(|s| s.params.as_slice());
        let emitted = emit_args_with_sig(args, m_params, ctx, scope);
        let self_id = scope.self_ident();
        return format!("{self_id}.{}({emitted})", var_ident(method));
    }

    let raw_recv = emit_expr(receiver, ctx, scope);
    let recv_ty = infer_expr_type(receiver, ctx, scope);
    let recv_was_option = matches!(recv_ty, Some(TypeIR::Option(_)));
    let raw_recv_for_opt = if recv_was_option {
        Some(raw_recv.clone())
    } else {
        None
    };
    let (recv, recv_ty) = if recv_was_option
        && !matches!(
            method,
            "is_some" | "is_none" | "unwrap_or" | "unwrap_or_else" | "map" | "and_then"
        ) {
        let unwrapped = match recv_ty {
            Some(TypeIR::Option(inner)) => Some(*inner),
            other => other,
        };
        let borrow_fn = if matches!(
            method,
            "push"
                | "pop"
                | "shift"
                | "unshift"
                | "set"
                | "fill"
                | "add"
                | "delete"
                | "clear"
                | "splice"
                | "append"
                | "replaceChildren"
        ) {
            "as_mut"
        } else {
            "as_ref"
        };
        (format!("{raw_recv}.{borrow_fn}().unwrap()"), unwrapped)
    } else {
        let r = if matches!(receiver, ExprIR::Conditional { .. }) {
            format!("({raw_recv})")
        } else {
            raw_recv
        };
        (r, recv_ty)
    };

    let resolved_recv_ty = recv_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    let is_json_recv = matches!(resolved_recv_ty, Some(TypeIR::JsonValue | TypeIR::Any));
    let is_js_set_recv = resolved_recv_ty.as_ref().is_some_and(is_js_set_ty);
    let iter_expr = if is_json_recv {
        format!("js_iter(&{recv}).iter()")
    } else if is_js_set_recv {
        format!("{recv}.0.iter()")
    } else {
        format!("{recv}.iter()")
    };

    if is_js_set_recv {
        let set_elem_is_string = matches!(
            resolved_recv_ty.as_ref(),
            Some(TypeIR::Named(n)) if n.contains("String") || n == "JsSet"
        );
        let set_key_arg = |a: Option<&ExprIR>| -> String {
            match a {
                Some(arg) if set_elem_is_string && is_option_expr(arg, ctx, scope) => {
                    format!("({}.clone().unwrap_or_default())", emit_expr(arg, ctx, scope))
                }
                Some(arg) if set_elem_is_string => {
                    match infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone())
                    {
                        Some(TypeIR::JsonValue | TypeIR::Any) => {
                            format!("js_as_string(&{})", emit_expr(arg, ctx, scope))
                        }
                        _ => emit_expr_owned(arg, ctx, scope),
                    }
                }
                Some(arg) => emit_expr_owned(arg, ctx, scope),
                None => "Default::default()".to_string(),
            }
        };
        match method {
            "has" => {
                let k = set_key_arg(args.first());
                return format!("{recv}.has(&{k})");
            }
            "delete" => {
                let k = set_key_arg(args.first());
                return format!("{recv}.delete(&{k})");
            }
            "add" => {
                let v = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "Default::default()".to_string());
                return format!("{recv}.add({v})");
            }
            "clear" => return format!("{recv}.clear()"),
            "size" => return format!("{recv}.size()"),
            "iter" | "keys" | "values" => return format!("{recv}.0.iter()"),
            "entries" => {
                return format!(
                    "{recv}.0.iter().map(|__v| (__v.clone(), __v.clone())).collect::<Vec<_>>()"
                );
            }
            _ => {}
        }
    }

    // ZustandStore `setState` / `set_state`
    if matches!(method, "setState" | "set_state")
        && matches!(
            resolved_recv_ty.as_ref(),
            Some(TypeIR::Named(n)) if matches!(n.as_str(), "ZustandStore" | "UseBoundStore" | "StoreApi")
        )
    {
        if let Some(ExprIR::ArrowFn {
            params,
            body,
            is_async,
        }) = args.first()
        {
            let closure = emit_arrow_fn_with_param_types(
                params,
                body,
                *is_async,
                &[TypeIR::JsonValue],
                Some(TypeIR::JsonValue),
                ctx,
                scope,
            );
            return format!("{recv}.set_state_fn({closure})");
        }
        return format!(
            "{recv}.set_state({})",
            emit_zustand_value_arg(args.first(), ctx, scope)
        );
    }

    // Document `createElement`
    if method == "createElement"
        && matches!(
            recv_ty.as_ref(),
            Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsDocument" | "Document")
        )
    {
        if matches!(args.first(), Some(ExprIR::StringLit(s)) if s == "canvas") {
            return format!("{recv}.create_element_canvas()");
        }
        let tag = args
            .first()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .unwrap_or_else(|| "\"div\"".to_string());
        return format!("{recv}.create_element({tag})");
    }

    // Canvas `getContext` dispatch
    if method == "getContext" {
        if let Some(ExprIR::StringLit(kind)) = args.first() {
            return match kind.as_str() {
                "webgl2" | "webgl" | "experimental-webgl" => {
                    format!("{recv}.get_context_webgl2()")
                }
                "webgpu" => format!("{recv}.get_context_webgpu()"),
                _ => format!(
                    "{recv}.get_context(\"{}\".to_string())",
                    escape_rust_string(kind)
                ),
            };
        }
        let kind = args
            .first()
            .map(|a| emit_expr_owned(a, ctx, scope))
            .unwrap_or_else(|| "\"2d\".to_string()".to_string());
        return format!("{recv}.get_context({kind})");
    }

    // RegExp receiver methods (`re.test(s)`, `re.exec(s)`)
    if matches!(
        recv_ty.as_ref(),
        Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsRegExp" | "RegExp")
    ) {
        let s_arg = args
            .first()
            .map(|a| emit_expr_as_str(a, ctx, scope))
            .unwrap_or_else(|| "\"\"".to_string());
        match method {
            "test" => return format!("{recv}.test({s_arg})"),
            "exec" => return format!("{recv}.exec({s_arg})"),
            _ => {}
        }
    }

    // String + RegExp methods (`s.match(re)`, `s.search(re)`, `s.replace(re, r)`, `s.replaceAll(re, r)`, `s.split(re)`)
    if matches!(
        method,
        "match" | "search" | "replace" | "replaceAll" | "split"
    ) && (matches!(recv_ty, Some(TypeIR::String) | None))
        && let Some(first_arg) = args.first()
        && is_regexp_expr(first_arg, ctx, scope)
    {
        let re_code = emit_expr(first_arg, ctx, scope);
        let recv_str = if matches!(recv_ty, Some(TypeIR::String)) {
            format!("{recv}.as_str()")
        } else {
            format!("format!(\"{{}}\", {recv}).as_str()")
        };
        return match method {
            "match" => format!("({re_code}).match_str({recv_str})"),
            "search" => format!("({re_code}).search_str({recv_str})"),
            "replace" => {
                let repl = args
                    .get(1)
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                format!("({re_code}).replace_str({recv_str}, {repl})")
            }
            "replaceAll" => {
                let repl = args
                    .get(1)
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                format!("({re_code}).replace_all_str({recv_str}, {repl})")
            }
            "split" => format!("({re_code}).split_str({recv_str})"),
            _ => unreachable!(),
        };
    }

    // Zod runtime typed dispatch (must run before generic String/Array methods like
    // `.trim()`, `.min()`, `.max()`, `.startsWith()`, `.includes()`).
    if let Some(TypeIR::Named(ref zod_ty)) = recv_ty
        && matches!(zod_ty.as_str(), "Zod" | "ZodCoerce" | "ZodSchema")
        && let Some(emitted) = emit_zod_method_call(zod_ty, &recv, method, args, ctx, scope)
    {
        return emitted;
    }

    // AbortController
    if matches!(recv_ty.as_ref(), Some(TypeIR::Named(n)) if n == "AbortController")
        && method == "abort"
    {
        return if let Some(reason) = args.first() {
            format!(
                "{recv}.abort_with_reason({})",
                emit_expr_owned(reason, ctx, scope)
            )
        } else {
            format!("{recv}.abort()")
        };
    }

    // Path2D & CanvasRenderingContext2D path overloads
    if matches!(recv_ty.as_ref(), Some(TypeIR::Named(n)) if n == "Path2D") {
        if method == "arc" && args.len() >= 6 {
            let emitted = args
                .iter()
                .take(6)
                .map(|a| emit_expr(a, ctx, scope))
                .collect::<Vec<_>>()
                .join(", ");
            return format!("{recv}.arc_ccw({emitted})");
        }
        if method == "addPath"
            && let Some(other) = args.first()
        {
            return format!("{recv}.add_path(&{})", emit_expr(other, ctx, scope));
        }
    }
    if matches!(recv_ty.as_ref(), Some(TypeIR::Named(n)) if n == "CanvasRenderingContext2D") {
        if method == "stroke"
            && let Some(p) = args.first()
        {
            return format!("{recv}.stroke_path(&{})", emit_expr(p, ctx, scope));
        }
        if method == "fill"
            && let Some(p) = args.first()
        {
            return format!("{recv}.fill_path(&{})", emit_expr(p, ctx, scope));
        }
    }

    // WebGPU typed runtime dispatch
    if let Some(TypeIR::Named(ref gpu_ty)) = recv_ty {
        let json_arg_or_empty = |idx: usize| -> String {
            args.get(idx)
                .map(|e| {
                    let code =
                        emit_expr_owned(e, ctx, &scope.with_expected_type(Some(TypeIR::JsonValue)));
                    if matches!(
                        infer_expr_type(e, ctx, scope),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) || code.starts_with("serde_json::")
                    {
                        code
                    } else {
                        format!("serde_json::to_value({code}).unwrap_or(serde_json::Value::Null)")
                    }
                })
                .unwrap_or_else(|| "serde_json::json!({})".to_string())
        };
        let n_arg = |idx: usize, def: &str| {
            args.get(idx)
                .map(|e| emit_expr(e, ctx, scope))
                .unwrap_or_else(|| def.to_string())
        };
        match (gpu_ty.as_str(), method) {
            ("GPU", "requestAdapter") => {
                return format!("{recv}.request_adapter({})", json_arg_or_empty(0));
            }
            ("GPUAdapter", "requestDevice") => {
                return format!("{recv}.request_device({})", json_arg_or_empty(0));
            }
            ("GPUDevice", "createCommandEncoder")
            | ("GPUDevice", "createShaderModule")
            | ("GPUDevice", "createBuffer")
            | ("GPUDevice", "createTexture")
            | ("GPUDevice", "createSampler")
            | ("GPUDevice", "createBindGroupLayout")
            | ("GPUDevice", "createBindGroup")
            | ("GPUDevice", "createPipelineLayout")
            | ("GPUDevice", "createRenderPipeline")
            | ("GPUDevice", "createRenderPipelineAsync")
            | ("GPUDevice", "createComputePipeline")
            | ("GPUDevice", "createComputePipelineAsync")
            | ("GPUDevice", "createRenderBundleEncoder")
            | ("GPUDevice", "createQuerySet")
            | ("GPUCommandEncoder", "beginRenderPass")
            | ("GPUCommandEncoder", "beginComputePass")
            | ("GPUTexture", "createView")
            | ("GPUCanvasContext", "configure") => {
                return format!("{recv}.{}({})", var_ident(method), json_arg_or_empty(0));
            }
            ("GPUQueue", "writeBuffer") => {
                let buf = n_arg(0, "Default::default()");
                let off = n_arg(1, "0.0_f64");
                let data = args
                    .get(2)
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "Vec::<u8>::new()".to_string());
                if args.len() >= 4 {
                    return format!(
                        "{recv}.write_buffer_slice(&{buf}, {off}, {data}, {}, {})",
                        n_arg(3, "0.0_f64"),
                        n_arg(4, "0.0_f64")
                    );
                }
                return format!("{recv}.write_buffer(&{buf}, {off}, {data})");
            }
            ("GPUCommandEncoder", "copyBufferToBuffer") => {
                return format!(
                    "{recv}.copy_buffer_to_buffer(&{}, {}, &{}, {}, {})",
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64"),
                    n_arg(2, "Default::default()"),
                    n_arg(3, "0.0_f64"),
                    n_arg(4, "0.0_f64")
                );
            }
            ("GPUCommandEncoder", "clearBuffer") => {
                return format!(
                    "{recv}.clear_buffer(&{}, {}, {})",
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64"),
                    n_arg(2, "0.0_f64")
                );
            }
            ("GPUCommandEncoder", "resolveQuerySet") => {
                return format!(
                    "{recv}.resolve_query_set(&{}, {}, {}, &{}, {})",
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64"),
                    n_arg(2, "0.0_f64"),
                    n_arg(3, "Default::default()"),
                    n_arg(4, "0.0_f64")
                );
            }
            ("GPUCommandEncoder", "writeTimestamp") => {
                return format!(
                    "{recv}.write_timestamp(&{}, {})",
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64")
                );
            }
            (
                "GPURenderPassEncoder" | "GPUComputePassEncoder" | "GPURenderBundleEncoder",
                "setPipeline",
            ) => {
                return format!("{recv}.set_pipeline(&{})", n_arg(0, "Default::default()"));
            }
            (
                "GPURenderPassEncoder" | "GPUComputePassEncoder" | "GPURenderBundleEncoder",
                "setBindGroup",
            ) => {
                return format!(
                    "{recv}.set_bind_group({}, &{})",
                    n_arg(0, "0.0_f64"),
                    n_arg(1, "Default::default()")
                );
            }
            ("GPURenderPassEncoder" | "GPURenderBundleEncoder", "setVertexBuffer") => {
                return format!(
                    "{recv}.set_vertex_buffer({}, &{})",
                    n_arg(0, "0.0_f64"),
                    n_arg(1, "Default::default()")
                );
            }
            ("GPURenderPassEncoder" | "GPURenderBundleEncoder", "setIndexBuffer") => {
                let fmt = args
                    .get(1)
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "\"uint16\".to_string()".to_string());
                return format!(
                    "{recv}.set_index_buffer(&{}, {fmt})",
                    n_arg(0, "Default::default()")
                );
            }
            ("GPURenderPassEncoder" | "GPURenderBundleEncoder", "draw") => {
                return format!(
                    "{recv}.draw({}, {}, {}, {})",
                    n_arg(0, "0.0_f64"),
                    n_arg(1, "1.0_f64"),
                    n_arg(2, "0.0_f64"),
                    n_arg(3, "0.0_f64")
                );
            }
            ("GPURenderPassEncoder" | "GPURenderBundleEncoder", "drawIndexed") => {
                return format!(
                    "{recv}.draw_indexed({}, {}, {}, {}, {})",
                    n_arg(0, "0.0_f64"),
                    n_arg(1, "1.0_f64"),
                    n_arg(2, "0.0_f64"),
                    n_arg(3, "0.0_f64"),
                    n_arg(4, "0.0_f64")
                );
            }
            ("GPURenderPassEncoder", "drawIndirect" | "drawIndexedIndirect") => {
                return format!(
                    "{recv}.{}(&{}, {})",
                    var_ident(method),
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64")
                );
            }
            ("GPUComputePassEncoder", "dispatchWorkgroups") => {
                return format!(
                    "{recv}.dispatch_workgroups({}, {}, {})",
                    n_arg(0, "1.0_f64"),
                    n_arg(1, "1.0_f64"),
                    n_arg(2, "1.0_f64")
                );
            }
            ("GPUComputePassEncoder", "dispatchWorkgroupsIndirect") => {
                return format!(
                    "{recv}.dispatch_workgroups_indirect(&{}, {})",
                    n_arg(0, "Default::default()"),
                    n_arg(1, "0.0_f64")
                );
            }
            ("WebGL2RenderingContext" | "WebGLRenderingContext", "readPixels")
                if args.len() >= 7 =>
            {
                let mut parts: Vec<String> = args
                    .iter()
                    .take(6)
                    .map(|a| emit_expr(a, ctx, scope))
                    .collect();
                parts.push(format!("&mut {}", emit_place_expr(&args[6], ctx, scope)));
                return format!("{recv}.read_pixels({})", parts.join(", "));
            }
            _ => {}
        }
    }

    // Imperative Three.js ref-taking / default-arg methods
    if let Some(TypeIR::Named(ref three_ty)) = recv_ty {
        let r_arg = |idx: usize| -> Option<String> {
            args.get(idx)
                .map(|e| format!("&{}", emit_expr(e, ctx, scope)))
        };
        let n_arg = |idx: usize, def: &str| {
            args.get(idx)
                .map(|e| emit_expr(e, ctx, scope))
                .unwrap_or_else(|| def.to_string())
        };
        match (three_ty.as_str(), method) {
            (
                "Vector2" | "Vector3" | "Vector4" | "Quaternion" | "Euler" | "Matrix3" | "Matrix4",
                "copy",
            )
            | (
                "Vector2" | "Vector3" | "Vector4",
                "add"
                | "sub"
                | "dot"
                | "distanceTo"
                | "distanceToSquared"
                | "equals"
                | "multiply"
                | "cross"
                | "min"
                | "max"
                | "applyMatrix4"
                | "applyQuaternion"
                | "applyEuler"
                | "setFromMatrixPosition"
                | "fromArray",
            )
            | (
                "Quaternion",
                "setFromEuler" | "setFromRotationMatrix" | "multiply" | "premultiply",
            )
            | ("Euler", "setFromQuaternion")
            | ("Matrix3" | "Matrix4", "multiply" | "premultiply" | "fromArray")
            | (
                "Box3",
                "setFromPoints" | "expandByPoint" | "containsPoint" | "intersectsBox" | "union",
            )
            | ("Sphere", "containsPoint" | "intersectsSphere")
            | ("Plane", "distanceToPoint")
            | (
                "Frustum",
                "setFromProjectionMatrix" | "containsPoint" | "intersectsSphere" | "intersectsBox",
            )
            | ("Object3D" | "Camera" | "PerspectiveCamera" | "OrthographicCamera", "lookAt")
            | ("Scene", "toScene3D")
                if args.len() == 1 =>
            {
                if let Some(arg0) = r_arg(0) {
                    return format!("{recv}.{}({arg0})", var_ident(method));
                }
            }
            ("Vector2" | "Vector3" | "Vector4" | "ThreeColor" | "Quaternion", "lerp" | "slerp")
            | ("Vector3", "addScaledVector" | "clamp")
            | ("Vector3", "addVectors" | "subVectors" | "crossVectors")
            | ("Matrix4", "multiplyMatrices")
            | ("Plane", "setFromNormalAndCoplanarPoint")
            | ("Quaternion", "setFromAxisAngle" | "setFromUnitVectors")
                if args.len() == 2 =>
            {
                let second_is_ref = matches!(
                    method,
                    "addVectors"
                        | "subVectors"
                        | "crossVectors"
                        | "multiplyMatrices"
                        | "setFromNormalAndCoplanarPoint"
                        | "setFromUnitVectors"
                        | "clamp"
                );
                let a0 = r_arg(0).unwrap_or_default();
                let a1 = if second_is_ref {
                    r_arg(1).unwrap_or_default()
                } else {
                    n_arg(1, "0.0_f64")
                };
                return format!("{recv}.{}({a0}, {a1})", var_ident(method));
            }
            ("Vector3", "lerpVectors") | ("Matrix4", "lookAt" | "compose") if args.len() >= 3 => {
                let a0 = r_arg(0).unwrap_or_default();
                let a1 = r_arg(1).unwrap_or_default();
                let a2 = if method == "lerpVectors" {
                    n_arg(2, "0.0_f64")
                } else {
                    r_arg(2).unwrap_or_default()
                };
                return format!("{recv}.{}({a0}, {a1}, {a2})", var_ident(method));
            }
            ("Matrix4", "decompose") if args.len() >= 3 => {
                return format!(
                    "{recv}.decompose(&mut {}, &mut {}, &mut {})",
                    emit_place_expr(&args[0], ctx, scope),
                    emit_place_expr(&args[1], ctx, scope),
                    emit_place_expr(&args[2], ctx, scope)
                );
            }
            ("Euler", "set") if args.len() == 3 => {
                return format!(
                    "{recv}.set({}, {}, {}, \"XYZ\")",
                    n_arg(0, "0.0_f64"),
                    n_arg(1, "0.0_f64"),
                    n_arg(2, "0.0_f64")
                );
            }
            ("InstancedMesh", "setMatrixAt") if args.len() >= 2 => {
                return format!(
                    "{recv}.set_matrix_at({}, {})",
                    n_arg(0, "0.0_f64"),
                    r_arg(1).unwrap_or_default()
                );
            }
            ("Raycaster", "setFromCamera") if args.len() >= 2 => {
                return format!(
                    "{recv}.set_from_camera({}, {})",
                    r_arg(0).unwrap_or_default(),
                    r_arg(1).unwrap_or_default()
                );
            }
            ("Raycaster", "intersectObject" | "intersectObjects") if !args.is_empty() => {
                let rec = n_arg(1, "true");
                return format!(
                    "{recv}.{}({}, {rec})",
                    var_ident(method),
                    r_arg(0).unwrap_or_default()
                );
            }
            ("WebGLRenderer" | "WebGPURenderer", "render") if args.len() >= 2 => {
                return format!(
                    "{recv}.render(&mut {}, &mut {})",
                    emit_place_expr(&args[0], ctx, scope),
                    emit_place_expr(&args[1], ctx, scope)
                );
            }
            ("WebGLRenderer" | "WebGPURenderer", "setClearColor") if args.len() == 1 => {
                return format!(
                    "{recv}.set_clear_color({}, 1.0_f64)",
                    emit_expr_owned(&args[0], ctx, scope)
                );
            }
            _ => {}
        }
    }

    let map_kv_ty = resolved_recv_ty
        .as_ref()
        .and_then(|t| map_key_val_ty(t, ctx));

    match method {
        "toLocaleTimeString" => {
            let locales = match args.first() {
                None => "Vec::<String>::new()".to_string(),
                Some(a) => {
                    let at = infer_expr_type(a, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                    match at {
                        Some(TypeIR::String) => {
                            format!("vec![{}]", emit_expr_owned(a, ctx, scope))
                        }
                        Some(TypeIR::JsonValue | TypeIR::Any) => {
                            format!(
                                "serde_json::from_value::<Vec<String>>({}).unwrap_or_default()",
                                emit_expr_owned(a, ctx, scope)
                            )
                        }
                        _ => emit_expr_owned(a, ctx, scope),
                    }
                }
            };
            let opts = args
                .get(1)
                .map(|a| {
                    let raw = emit_expr_owned(a, ctx, scope);
                    coerce_emitted_to_expected(a, raw, &TypeIR::JsonValue, ctx, scope)
                })
                .unwrap_or_else(|| "serde_json::Value::Object(serde_json::Map::new())".to_string());
            format!("{recv}.to_locale_time_string({locales}, {opts})")
        }
        "trim" => format!("{recv}.trim().to_string()"),
        "toLowerCase" => format!("{recv}.to_lowercase()"),
        "toUpperCase" => format!("{recv}.to_uppercase()"),
        "toString" => {
            if let Some(radix) = args.first()
                && matches!(recv_ty, Some(TypeIR::Number))
            {
                format!(
                    "js_number_to_radix({recv}, {})",
                    emit_expr(radix, ctx, scope)
                )
            } else {
                format!("format!(\"{{}}\", {recv})")
            }
        }
        "includes" => {
            let Some(arg) = args.first() else {
                return "false".to_string();
            };
            let is_weak_set = matches!(
                resolved_recv_ty.as_ref(),
                Some(TypeIR::Named(n)) if n == "WeakSet"
            );
            if matches!(resolved_recv_ty, Some(TypeIR::String)) {
                format!("{recv}.contains({})", emit_expr_as_str(arg, ctx, scope))
            } else if is_json_recv {
                let raw_arg = emit_expr_owned(arg, ctx, scope);
                let arg_code = match infer_expr_type(arg, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone())
                {
                    Some(TypeIR::JsonValue | TypeIR::Any) => raw_arg,
                    _ => format!(
                        "serde_json::to_value({raw_arg}).unwrap_or(serde_json::Value::Null)"
                    ),
                };
                format!(
                    "{{ let __inc_src = {recv}; let __inc_arg = {arg_code}; if let Some(__s) = __inc_src.as_str() {{ __s.contains(&js_as_string(&__inc_arg)) }} else {{ js_iter(&__inc_src).iter().any(|__v| *__v == __inc_arg) }} }}"
                )
            } else if is_weak_set {
                let arg_cmp = emit_expr(arg, ctx, scope);
                format!("{recv}.iter().any(|__v| *__v == {arg_cmp})")
            } else if let Some(TypeIR::Array(inner)) = &resolved_recv_ty {
                match ctx.resolve_alias(inner) {
                    TypeIR::JsonValue | TypeIR::Any => {
                        let arg_cmp = emit_expr(arg, ctx, scope);
                        format!("{recv}.iter().any(|__v| *__v == {arg_cmp})")
                    }
                    TypeIR::Number => {
                        let arg_cmp = emit_num_operand(arg, ctx, scope);
                        format!("{recv}.iter().any(|__v| *__v == {arg_cmp})")
                    }
                    TypeIR::String => {
                        let arg_str = if matches!(
                            infer_expr_type(arg, ctx, scope)
                                .map(|t| ctx.resolve_alias(&t).clone()),
                            Some(TypeIR::JsonValue | TypeIR::Any)
                        ) {
                            format!("js_as_string(&{})", emit_expr(arg, ctx, scope))
                        } else {
                            emit_expr(arg, ctx, scope)
                        };
                        format!("{recv}.iter().any(|__v| __v.as_str() == ({arg_str}).as_str())")
                    }
                    _ => format!("{recv}.contains(&{})", emit_expr(arg, ctx, scope)),
                }
            } else {
                format!("{recv}.contains(&{})", emit_expr(arg, ctx, scope))
            }
        }
        "startsWith" => {
            let arg = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.starts_with({arg})")
        }
        "endsWith" => {
            let arg = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.ends_with({arg})")
        }
        "split" => {
            let sep = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.split({sep}).map(|s| s.to_string()).collect::<Vec<_>>()")
        }
        "join" => {
            let sep = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\",\"".to_string());
            if is_json_recv {
                format!(
                    "js_iter(&{recv}).iter().map(|__v| if __v.is_null() {{ String::new() }} else {{ js_as_string(__v) }}).collect::<Vec<_>>().join({sep})"
                )
            } else if let Some(TypeIR::Array(inner)) = &resolved_recv_ty {
                if matches!(
                    ctx.resolve_alias(inner),
                    TypeIR::Number | TypeIR::Bool | TypeIR::JsonValue | TypeIR::Any
                ) {
                    format!(
                        "{recv}.iter().map(|__v| __v.to_string()).collect::<Vec<_>>().join({sep})"
                    )
                } else {
                    format!("{recv}.join({sep})")
                }
            } else {
                format!("{recv}.join({sep})")
            }
        }
        "push" => {
            let elem_ty = match &resolved_recv_ty {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            let push_scope = scope.with_expected_type(elem_ty.clone());
            let arg = match (args.first(), &elem_ty) {
                (Some(a), Some(et)) => {
                    let raw = emit_expr_owned(a, ctx, &push_scope);
                    coerce_emitted_to_expected(a, raw, et, ctx, &push_scope)
                }
                (Some(a), None) => emit_expr_owned(a, ctx, &push_scope),
                (None, _) => "()".to_string(),
            };
            if is_json_recv {
                let json_arg = if arg == "()" {
                    "serde_json::Value::Null".to_string()
                } else {
                    format!("serde_json::to_value({arg}).unwrap_or(serde_json::Value::Null)")
                };
                format!(
                    "{{ let __pa = &mut {recv}; if !__pa.is_array() {{ *__pa = serde_json::Value::Array(Vec::new()); }} __pa.as_array_mut().unwrap().push({json_arg}); (js_val_len(&*__pa)) }}"
                )
            } else {
                format!("{recv}.push({arg})")
            }
        }
        "filter" => {
            if matches!(args.first(), Some(ExprIR::Ident(name)) if name == "Boolean") {
                if matches!(
                    &resolved_recv_ty,
                    Some(TypeIR::Array(inner)) if matches!(inner.as_ref(), TypeIR::Option(_))
                ) {
                    format!("{recv}.iter().flatten().cloned().collect::<Vec<_>>()")
                } else if matches!(resolved_recv_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!(
                        "{iter_expr}.filter(|__x| js_value_truthy(__x)).cloned().collect::<Vec<_>>()"
                    )
                } else {
                    format!(
                        "{iter_expr}.filter(|__x| {{ let __s = format!(\"{{}}\", __x); !__s.is_empty() && __s != \"false\" && __s != \"0\" }}).cloned().collect::<Vec<_>>()"
                    )
                }
            } else if let Some(ExprIR::Ident(fn_name)) = args.first()
                && let Some(helper_fn) = ctx.helpers.get(fn_name)
            {
                let expects_json = ctx
                    .helper_sigs
                    .get(fn_name)
                    .or_else(|| ctx.helper_sigs.get(helper_fn))
                    .and_then(|s| s.params.first())
                    .and_then(|p| p.ty.as_ref())
                    .is_some_and(|t| matches!(t, TypeIR::Any | TypeIR::JsonValue));
                let elem_is_json = matches!(
                    &recv_ty,
                    Some(TypeIR::Array(inner)) if matches!(inner.as_ref(), TypeIR::Any | TypeIR::JsonValue)
                );
                let helper_path = ctx.helper_call_path(fn_name, helper_fn);
                if matches!(resolved_recv_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!(
                        "{recv}.as_array().map(|__a| __a.iter().filter(|__x| {helper_path}((*__x).clone())).filter_map(|__x| serde_json::from_value(__x.clone()).ok()).collect::<Vec<_>>()).unwrap_or_default()"
                    )
                } else if expects_json && !elem_is_json {
                    format!(
                        "{recv}.iter().filter(|__x| {helper_path}(serde_json::to_value(*__x).unwrap_or(serde_json::Value::Null))).cloned().collect::<Vec<_>>()"
                    )
                } else {
                    format!(
                        "{recv}.iter().filter(|__x| {helper_path}((*__x).clone())).cloned().collect::<Vec<_>>()"
                    )
                }
            } else if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if matches!(
                    &resolved_recv_ty,
                    Some(TypeIR::Array(inner)) if matches!(inner.as_ref(), TypeIR::Option(_))
                ) && is_not_null_filter_arrow(params, body)
                {
                    format!("{recv}.iter().flatten().cloned().collect::<Vec<_>>()")
                } else if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        true,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().filter(|(__rusty_idx, __rusty_item)| {{ let {param_name} = (*__rusty_item).clone(); let {idx_name} = *__rusty_idx as f64; {body_code} }}).map(|(_, __x)| __x.clone()).collect::<Vec<_>>()"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, true, ctx, scope);
                    format!(
                        "{iter_expr}.filter(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).cloned().collect::<Vec<_>>()"
                    )
                }
            } else {
                format!("{recv}.clone()")
            }
        }
        "map" => {
            if let Some(ExprIR::Ident(fn_name)) = args.first()
                && let Some(helper_fn) = ctx.helpers.get(fn_name)
            {
                let helper_path = ctx.helper_call_path(fn_name, helper_fn);
                if matches!(resolved_recv_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    format!(
                        "{recv}.as_array().map(|__a| __a.iter().map(|__x| {helper_path}(__x.clone())).collect::<Vec<_>>()).unwrap_or_default()"
                    )
                } else {
                    format!(
                        "{recv}.iter().map(|__x| {helper_path}(__x.clone())).collect::<Vec<_>>()"
                    )
                }
            } else if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        false,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().map(|(__rusty_idx, __rusty_item)| {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code} }}).collect::<Vec<_>>()"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, false, ctx, scope);
                    format!(
                        "{iter_expr}.map(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }}).collect::<Vec<_>>()"
                    )
                }
            } else {
                format!("{recv}.clone()")
            }
        }
        "find" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        true,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().find(|(__rusty_idx, __rusty_item)| {{ let {param_name} = (*__rusty_item).clone(); let {idx_name} = *__rusty_idx as f64; {body_code} }}).map(|(_, __x)| __x.clone())"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, true, ctx, scope);
                    format!(
                        "{iter_expr}.find(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).cloned()"
                    )
                }
            } else {
                "None".to_string()
            }
        }
        "some" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        true,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().any(|(__rusty_idx, __rusty_item)| {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code} }})"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, true, ctx, scope);
                    format!(
                        "{iter_expr}.any(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }})"
                    )
                }
            } else {
                "false".to_string()
            }
        }
        "every" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        true,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().all(|(__rusty_idx, __rusty_item)| {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code} }})"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, true, ctx, scope);
                    format!(
                        "{iter_expr}.all(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }})"
                    )
                }
            } else {
                "true".to_string()
            }
        }
        "reduce" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let acc_name = params
                    .first()
                    .map(|p| var_ident(&p.name))
                    .unwrap_or_else(|| "acc".to_string());
                let item_name = params
                    .get(1)
                    .map(|p| var_ident(&p.name))
                    .unwrap_or_else(|| "item".to_string());
                let is_empty_obj_init = matches!(
                    args.get(1),
                    Some(ExprIR::ObjectLit {
                        spread: None,
                        extra_spreads,
                        fields,
                        computed_fields,
                        ..
                    }) if extra_spreads.is_empty() && fields.is_empty() && computed_fields.is_empty()
                );
                let mutates_acc_index = params
                    .first()
                    .is_some_and(|p| arrow_body_mutates_ident_index(body, &p.name));
                let (init, acc_ty_override, mut_acc) = if is_empty_obj_init && mutates_acc_index {
                    (
                        "HashMap::<String, f64>::new()".to_string(),
                        Some(TypeIR::Map(
                            Box::new(TypeIR::String),
                            Box::new(TypeIR::Number),
                        )),
                        true,
                    )
                } else {
                    let init_str = args
                        .get(1)
                        .map(|a| emit_expr_owned(a, ctx, scope))
                        .unwrap_or_else(|| "Default::default()".to_string());
                    (init_str, None, mutates_acc_index)
                };
                let elem_ty = match &resolved_recv_ty {
                    Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                    Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
                    _ => None,
                };
                let mut inner_scope = scope.child();
                if let Some(p) = params.first() {
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: acc_name.clone(),
                            kind: VarKind::Local,
                            ty: acc_ty_override.or_else(|| p.ty.clone()).or_else(|| {
                                args.get(1).and_then(|a| infer_expr_type(a, ctx, scope))
                            }),
                            is_fetch_response: false,
                        },
                    );
                }
                if let Some(p) = params.get(1) {
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: item_name.clone(),
                            kind: VarKind::Local,
                            ty: elem_ty.or_else(|| p.ty.clone()),
                            is_fetch_response: false,
                        },
                    );
                }
                let idx_name = params.get(2).map(|p| {
                    let name = var_ident(&p.name);
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: name.clone(),
                            kind: VarKind::Local,
                            ty: Some(TypeIR::Number),
                            is_fetch_response: false,
                        },
                    );
                    name
                });
                let body_code = match body {
                    ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
                    ArrowBody::Block(stmts) => {
                        emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                    }
                };
                let mut_kw = if mut_acc { "mut " } else { "" };
                if let Some(idx_name) = idx_name {
                    format!(
                        "{iter_expr}.enumerate().fold({init}, |{mut_kw}{acc_name}, (__rusty_idx, __rusty_item)| {{ let {item_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code} }})"
                    )
                } else {
                    format!(
                        "{iter_expr}.fold({init}, |{mut_kw}{acc_name}, __rusty_item| {{ let {item_name} = __rusty_item.clone(); {body_code} }})"
                    )
                }
            } else {
                format!("{recv}.clone()")
            }
        }
        "forEach" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        false,
                        ctx,
                        scope,
                    );
                    format!(
                        "for (__rusty_idx, __rusty_item) in {iter_expr}.enumerate() {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code}; }}"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, false, ctx, scope);
                    format!(
                        "for __{param_name} in {iter_expr} {{ let {param_name} = __{param_name}.clone(); {body_code}; }}"
                    )
                }
            } else {
                "()".to_string()
            }
        }
        "flat" => {
            if is_json_recv {
                format!(
                    "{iter_expr}.flat_map(|__x| js_iter(__x).iter().cloned()).collect::<Vec<_>>()"
                )
            } else {
                format!("{iter_expr}.flat_map(|__x| __x.iter().cloned()).collect::<Vec<_>>()")
            }
        }
        "flatMap" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                // `flat_map` requires the closure to return `IntoIterator`; a `Value` result must be
                // converted into an owned `Vec` of its elements.
                let ret_is_json = match body {
                    ArrowBody::Expr(e) => matches!(
                        infer_expr_type(e, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ),
                    ArrowBody::Block(_) => false,
                };
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        false,
                        ctx,
                        scope,
                    );
                    if ret_is_json {
                        format!(
                            "{iter_expr}.enumerate().flat_map(|(__rusty_idx, __rusty_item)| {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; let __fm = {body_code}; js_iter(&__fm).to_vec() }}).collect::<Vec<_>>()"
                        )
                    } else {
                        format!(
                            "{iter_expr}.enumerate().flat_map(|(__rusty_idx, __rusty_item)| {{ let {param_name} = __rusty_item.clone(); let {idx_name} = __rusty_idx as f64; {body_code} }}).collect::<Vec<_>>()"
                        )
                    }
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, false, ctx, scope);
                    if ret_is_json {
                        format!(
                            "{iter_expr}.flat_map(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); let __fm = {body_code}; js_iter(&__fm).to_vec() }}).collect::<Vec<_>>()"
                        )
                    } else {
                        format!(
                            "{iter_expr}.flat_map(|__{param_name}| {{ let {param_name} = __{param_name}.clone(); {body_code} }}).collect::<Vec<_>>()"
                        )
                    }
                }
            } else {
                format!("{recv}.clone()")
            }
        }
        "sort" => {
            let base_vec = if is_json_recv {
                format!("js_iter(&{recv}).to_vec()")
            } else {
                format!("{recv}.clone()")
            };
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                let a = params
                    .first()
                    .map(|p| var_ident(&p.name))
                    .unwrap_or_else(|| "a".to_string());
                let b = params
                    .get(1)
                    .map(|p| var_ident(&p.name))
                    .unwrap_or_else(|| "b".to_string());
                let elem_ty = match &resolved_recv_ty {
                    Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                    Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
                    _ => None,
                };
                let mut inner_scope = scope.child();
                if let Some(p) = params.first() {
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: a.clone(),
                            kind: VarKind::Local,
                            ty: elem_ty.clone().or_else(|| p.ty.clone()),
                            is_fetch_response: false,
                        },
                    );
                }
                if let Some(p) = params.get(1) {
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: b.clone(),
                            kind: VarKind::Local,
                            ty: elem_ty.or_else(|| p.ty.clone()),
                            is_fetch_response: false,
                        },
                    );
                }
                let cmp = match body {
                    ArrowBody::Expr(e) => emit_expr(e, ctx, &inner_scope),
                    ArrowBody::Block(stmts) => {
                        emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                    }
                };
                format!(
                    "{{ let mut __s = {base_vec}; __s.sort_by(|__rusty_a, __rusty_b| {{ let {a} = __rusty_a.clone(); let {b} = __rusty_b.clone(); ({cmp} as f64).partial_cmp(&0.0_f64).unwrap_or(std::cmp::Ordering::Equal) }}); __s }}"
                )
            } else if is_json_recv {
                format!(
                    "{{ let mut __s = {base_vec}; __s.sort_by(|__a, __b| js_as_string(__a).cmp(&js_as_string(__b))); __s }}"
                )
            } else {
                format!("{{ let mut __s = {base_vec}; __s.sort(); __s }}")
            }
        }
        "reverse" => {
            if is_json_recv {
                format!("{{ let mut __r = js_iter(&{recv}).to_vec(); __r.reverse(); __r }}")
            } else {
                format!("{{ let mut __r = {recv}.clone(); __r.reverse(); __r }}")
            }
        }
        "concat" => {
            let mut parts = vec![if is_json_recv {
                format!("let mut __c = js_iter(&{recv}).to_vec();")
            } else {
                format!("let mut __c = {recv}.clone();")
            }];
            for a in args {
                if is_json_recv {
                    let a_ty = infer_expr_type(a, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                    if matches!(a_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                        let a_code = emit_expr(a, ctx, scope);
                        parts.push(format!(
                            "__c.extend(js_iter(&{a_code}).iter().cloned());"
                        ));
                    } else {
                        let it = emit_cloned_iter_over(a, ctx, scope);
                        parts.push(format!("__c.extend({it});"));
                    }
                } else {
                    let it = emit_cloned_iter_over(a, ctx, scope);
                    parts.push(format!("__c.extend({it});"));
                }
            }
            parts.push("__c".to_string());
            format!("{{ {} }}", parts.join(" "))
        }
        "pop" => {
            if is_json_recv {
                format!("{{ let __pa = &mut {recv}; __pa.as_array_mut().and_then(|__a| __a.pop()) }}")
            } else {
                format!("{recv}.pop()")
            }
        }
        "shift" => {
            format!("if {recv}.is_empty() {{ None }} else {{ Some({recv}.remove(0)) }}")
        }
        "unshift" => {
            let elem_ty = match &resolved_recv_ty {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            let u_scope = scope.with_expected_type(elem_ty.clone());
            let arg = args
                .first()
                .map(|a| {
                    let raw = emit_expr_owned(a, ctx, &u_scope);
                    match &elem_ty {
                        Some(et) => coerce_emitted_to_expected(a, raw, et, ctx, &u_scope),
                        None => raw,
                    }
                })
                .unwrap_or_else(|| "Default::default()".to_string());
            format!("{{ {recv}.insert(0, {arg}); ({recv}.len() as f64) }}")
        }
        "at" => {
            let idx = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            if is_json_recv {
                format!(
                    "{{ let __arr_val = {recv}; let __arr = js_iter(&__arr_val); let __i = ({idx}) as isize; let __len = __arr.len() as isize; let __pos = if __i < 0 {{ __len + __i }} else {{ __i }}; if __pos >= 0 && __pos < __len {{ __arr.get(__pos as usize).cloned() }} else {{ None }} }}"
                )
            } else {
                format!(
                    "{{ let __i = ({idx}) as isize; let __len = {recv}.len() as isize; let __pos = if __i < 0 {{ __len + __i }} else {{ __i }}; if __pos >= 0 && __pos < __len {{ {recv}.get(__pos as usize).cloned() }} else {{ None }} }}"
                )
            }
        }
        "lastIndexOf" => {
            let Some(arg) = args.first() else {
                return "(-1.0_f64)".to_string();
            };
            if matches!(resolved_recv_ty, Some(TypeIR::String)) {
                format!(
                    "{recv}.rfind({}).map(|i| i as f64).unwrap_or(-1.0_f64)",
                    emit_expr_as_str(arg, ctx, scope)
                )
            } else {
                let cmp = index_cmp_expr(arg, &resolved_recv_ty, ctx, scope);
                format!(
                    "{iter_expr}.rposition(|__item| {cmp}).map(|i| i as f64).unwrap_or(-1.0_f64)"
                )
            }
        }
        "substring" => {
            let start = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            if let Some(end) = args.get(1) {
                let end_code = emit_num_operand(end, ctx, scope);
                format!(
                    "{{ let __owned = {recv}; let __s = __owned.as_str(); let __a = ({start}).max(0.0_f64) as usize; let __b = ({end_code}).max(0.0_f64) as usize; let (__lo, __hi) = if __a <= __b {{ (__a, __b) }} else {{ (__b, __a) }}; __s.chars().skip(__lo).take(__hi - __lo).collect::<String>() }}"
                )
            } else {
                format!("{recv}.chars().skip(({start}).max(0.0_f64) as usize).collect::<String>()")
            }
        }
        "charAt" => {
            let idx = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            format!(
                "{recv}.chars().nth(({idx}).max(0.0_f64) as usize).map(|c| c.to_string()).unwrap_or_default()"
            )
        }
        "padStart" => {
            let target = args
                .first()
                .map(|a| format!("(({}) as usize)", emit_num_operand(a, ctx, scope)))
                .unwrap_or_else(|| "0_usize".to_string());
            let fill = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\" \"".to_string());
            format!(
                "{{ let __owned = {recv}; let __s = __owned.as_str(); let __need = ({target}).saturating_sub(__s.chars().count()); let __pad: String = ({fill}).chars().cycle().take(__need).collect(); format!(\"{{__pad}}{{__s}}\") }}"
            )
        }
        "padEnd" => {
            let target = args
                .first()
                .map(|a| format!("(({}) as usize)", emit_num_operand(a, ctx, scope)))
                .unwrap_or_else(|| "0_usize".to_string());
            let fill = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\" \"".to_string());
            format!(
                "{{ let __owned = {recv}; let __s = __owned.as_str(); let __need = ({target}).saturating_sub(__s.chars().count()); let __pad: String = ({fill}).chars().cycle().take(__need).collect(); format!(\"{{__s}}{{__pad}}\") }}"
            )
        }
        "repeat" => {
            let n = args
                .first()
                .map(|a| format!("(({}) as usize)", emit_num_operand(a, ctx, scope)))
                .unwrap_or_else(|| "0_usize".to_string());
            format!("{recv}.repeat({n})")
        }
        "localeCompare" => {
            let other = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!(
                "(match {recv}.as_str().cmp({other}) {{ std::cmp::Ordering::Less => -1.0_f64, std::cmp::Ordering::Equal => 0.0_f64, std::cmp::Ordering::Greater => 1.0_f64 }})"
            )
        }
        "replace" => {
            let from = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            let to = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.replacen({from}, {to}, 1)")
        }
        "replaceAll" => {
            let from = args
                .first()
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            let to = args
                .get(1)
                .map(|a| emit_expr_as_str(a, ctx, scope))
                .unwrap_or_else(|| "\"\"".to_string());
            format!("{recv}.replace({from}, {to})")
        }
        "indexOf" => {
            let Some(arg) = args.first() else {
                return "(-1.0_f64)".to_string();
            };
            if matches!(resolved_recv_ty, Some(TypeIR::String)) {
                format!(
                    "{recv}.find({}).map(|i| i as f64).unwrap_or(-1.0_f64)",
                    emit_expr_as_str(arg, ctx, scope)
                )
            } else {
                let cmp = index_cmp_expr(arg, &resolved_recv_ty, ctx, scope);
                format!(
                    "{iter_expr}.position(|__item| {cmp}).map(|i| i as f64).unwrap_or(-1.0_f64)"
                )
            }
        }
        "findIndex" => {
            if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                if params.len() >= 2 {
                    let (param_name, idx_name, body_code) = emit_iter_callback_with_index(
                        params,
                        body,
                        &resolved_recv_ty,
                        true,
                        ctx,
                        scope,
                    );
                    format!(
                        "{iter_expr}.enumerate().position(|(__rusty_idx, __rusty_item)| {{ let {param_name} = (*__rusty_item).clone(); let {idx_name} = __rusty_idx as f64; {body_code} }}).map(|i| i as f64).unwrap_or(-1.0_f64)"
                    )
                } else {
                    let (param_name, body_code) =
                        emit_iter_callback(params, body, &resolved_recv_ty, true, ctx, scope);
                    format!(
                        "{iter_expr}.position(|__{param_name}| {{ let {param_name} = (*__{param_name}).clone(); {body_code} }}).map(|i| i as f64).unwrap_or(-1.0_f64)"
                    )
                }
            } else {
                "(-1.0_f64)".to_string()
            }
        }
        "slice" => {
            if is_json_recv {
                let Some(start_expr) = args.first() else {
                    return format!("js_iter(&{recv}).to_vec()");
                };
                let start = emit_num_operand(start_expr, ctx, scope);
                let start_pos = format!(
                    "let __raw_start = {start}; let __start = (if __raw_start < 0.0 {{ (__slice_len as f64 + __raw_start).max(0.0) }} else {{ __raw_start }}).min(__slice_len as f64) as usize;"
                );
                if let Some(end_expr) = args.get(1) {
                    let end = emit_num_operand(end_expr, ctx, scope);
                    format!(
                        "{{ let __slice_val = {recv}; let __slice_src = js_iter(&__slice_val); let __slice_len = __slice_src.len(); {start_pos} let __raw_end = {end}; let __end = (if __raw_end < 0.0 {{ (__slice_len as f64 + __raw_end).max(0.0) }} else {{ __raw_end }}).clamp(__start as f64, __slice_len as f64) as usize; __slice_src[__start..__end].to_vec() }}"
                    )
                } else {
                    format!(
                        "{{ let __slice_val = {recv}; let __slice_src = js_iter(&__slice_val); let __slice_len = __slice_src.len(); {start_pos} __slice_src[__start..].to_vec() }}"
                    )
                }
            } else {
                let Some(start_expr) = args.first() else {
                    return format!("{recv}.clone()");
                };
                let start = emit_num_operand(start_expr, ctx, scope);
                if matches!(resolved_recv_ty, Some(TypeIR::String)) {
                    if let Some(end_expr) = args.get(1) {
                        let end = emit_num_operand(end_expr, ctx, scope);
                        format!(
                            "{{ let __owned = {recv}; let __s = __owned.as_str(); let __start = ({start}).max(0.0_f64) as usize; let __end = ({end}).max(0.0_f64) as usize; __s.chars().skip(__start).take(__end.saturating_sub(__start)).collect::<String>() }}"
                        )
                    } else {
                        format!(
                            "{recv}.chars().skip(({start}).max(0.0_f64) as usize).collect::<String>()"
                        )
                    }
                } else if let Some(end_expr) = args.get(1) {
                    let end = emit_num_operand(end_expr, ctx, scope);
                    format!(
                        "{{ let __slice_src = &{recv}; let __start = (({start}).max(0.0_f64) as usize).min(__slice_src.len()); let __end = (({end}).max(0.0_f64) as usize).clamp(__start, __slice_src.len()); __slice_src[__start..__end].to_vec() }}"
                    )
                } else {
                    format!(
                        "{{ let __slice_src = &{recv}; let __start = (({start}).max(0.0_f64) as usize).min(__slice_src.len()); __slice_src[__start..].to_vec() }}"
                    )
                }
            }
        }
        "json" => {
            let target_ty = scope
                .expected_type
                .as_ref()
                .filter(|t| !matches!(t, TypeIR::Any | TypeIR::Void))
                .map(|t| type_ir_to_rust_in_ctx(t, ctx))
                .unwrap_or_else(|| "serde_json::Value".to_string());
            if scope.in_try_block {
                format!("{recv}.json::<{target_ty}>()?")
            } else {
                format!("{recv}.json::<{target_ty}>().unwrap_or_default()")
            }
        }
        "text" => {
            let r_is_blob_file = matches!(
                resolved_recv_ty.as_ref(),
                Some(TypeIR::Named(n)) if matches!(n.as_str(), "Blob" | "File")
            );
            if r_is_blob_file {
                format!("{recv}.text()")
            } else {
                format!("{recv}.text().to_string()")
            }
        }
        "toFixed" => {
            let prec = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            format!("format!(\"{{:.prec$}}\", {recv}, prec = ({prec}) as usize)")
        }
        "call" => {
            if let Some(cb_ty @ TypeIR::Callback { params, .. }) = resolved_recv_ty.as_ref() {
                return emit_callback_call(&recv, params.len(), Some(cb_ty), args, ctx, scope);
            }
            let arg = args
                .iter()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{recv}.call({arg})")
        }
        "charCodeAt" => {
            let idx = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            format!("js_char_code_at(&{recv}, {idx})")
        }
        "set" => {
            if args.len() >= 2 {
                let is_typed_array = matches!(
                    resolved_recv_ty.as_ref(),
                    Some(TypeIR::Named(n))
                        if matches!(
                            n.as_str(),
                            "Float32Array"
                                | "Uint8Array"
                                | "Int32Array"
                                | "Uint16Array"
                                | "Uint32Array"
                                | "Float64Array"
                                | "Int16Array"
                                | "Int8Array"
                        )
                );
                if is_typed_array {
                    let src = emit_expr_owned(&args[0], ctx, scope);
                    let off = emit_num_operand(&args[1], ctx, scope);
                    format!("{recv}.set_at({src}, {off})")
                } else if let Some((ref k_ty, ref v_ty)) = map_kv_ty {
                    let k = emit_map_key(&args[0], k_ty, ctx, scope);
                    let v_scope = scope.with_expected_type(Some(v_ty.clone()));
                    let v_raw = emit_expr_owned(&args[1], ctx, &v_scope);
                    // Leave `Any`-valued maps (e.g. unannotated `HashMap::new()`) to Rust type inference.
                    let v = if matches!(ctx.resolve_alias(v_ty), TypeIR::Any) {
                        v_raw
                    } else {
                        coerce_emitted_to_expected(&args[1], v_raw, v_ty, ctx, &v_scope)
                    };
                    format!("{recv}.insert({k}, {v})")
                } else {
                    let k = emit_expr_owned(&args[0], ctx, scope);
                    let v = emit_expr_owned(&args[1], ctx, scope);
                    format!("{recv}.insert({k}, {v})")
                }
            } else {
                let arg = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "()".to_string());
                format!("{recv}.set({arg})")
            }
        }
        "get" if args.len() == 1 && map_kv_ty.is_some() => {
            let (k_ty, _) = map_kv_ty.clone().unwrap();
            let arg = emit_map_key(&args[0], &k_ty, ctx, scope);
            format!("{recv}.get(&{arg}).cloned()")
        }
        "delete" if map_kv_ty.is_some() => {
            let (k_ty, _) = map_kv_ty.clone().unwrap();
            if let Some(a) = args.first()
                && is_option_expr(a, ctx, scope)
            {
                format!(
                    "{{ let __del_key = {}; if let Some(__dk) = __del_key.as_ref() {{ {recv}.remove(__dk) }} else {{ None }} }}",
                    emit_expr_owned(a, ctx, scope)
                )
            } else {
                let arg = args
                    .first()
                    .map(|a| emit_map_key(a, &k_ty, ctx, scope))
                    .unwrap_or_else(|| "Default::default()".to_string());
                format!("{recv}.remove(&{arg})")
            }
        }
        "subarray" => {
            let start = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            if let Some(end) = args.get(1) {
                format!("{recv}.subarray({start}, {})", emit_num_operand(end, ctx, scope))
            } else {
                format!("{recv}.subarray_from({start})")
            }
        }
        "has" => {
            if let Some((ref k_ty, _)) = map_kv_ty {
                if let Some(a) = args.first()
                    && is_option_expr(a, ctx, scope)
                {
                    format!(
                        "{{ let __has_key = {}; __has_key.as_ref().is_some_and(|__hk| {recv}.contains_key(__hk)) }}",
                        emit_expr_owned(a, ctx, scope)
                    )
                } else {
                    let arg = args
                        .first()
                        .map(|a| emit_map_key(a, k_ty, ctx, scope))
                        .unwrap_or_else(|| "Default::default()".to_string());
                    format!("{recv}.contains_key(&{arg})")
                }
            } else if is_json_recv {
                let key_str = args
                    .first()
                    .map(|a| emit_expr_as_str(a, ctx, scope))
                    .unwrap_or_else(|| "\"\"".to_string());
                format!("{recv}.get({key_str}).is_some()")
            } else if let Some(TypeIR::Array(inner)) = &resolved_recv_ty {
                let elem_ty = inner.as_ref();
                let eq = eq_item_expr(
                    args.first(),
                    "__v",
                    Some(elem_ty),
                    ctx,
                    scope,
                );
                format!("{recv}.iter().any(|__v| {eq})")
            } else if matches!(
                resolved_recv_ty.as_ref(),
                Some(TypeIR::Named(n)) if n == "WeakSet"
            ) {
                let eq = eq_item_expr(args.first(), "__v", Some(&TypeIR::JsonValue), ctx, scope);
                format!("{recv}.iter().any(|__v| {eq})")
            } else {
                let elem_ty = js_set_elem_type(resolved_recv_ty.as_ref(), ctx);
                let arg = args
                    .first()
                    .map(|a| match &elem_ty {
                        Some(et) => {
                            let s = scope.with_expected_type(Some(et.clone()));
                            let raw = emit_expr_owned(a, ctx, &s);
                            coerce_emitted_to_expected(a, raw, et, ctx, &s)
                        }
                        None => emit_expr_owned(a, ctx, scope),
                    })
                    .unwrap_or_else(|| "Default::default()".to_string());
                format!("{recv}.has(&{arg})")
            }
        }
        "add" if js_set_elem_type(resolved_recv_ty.as_ref(), ctx).is_some()
            || recv.contains("JsSet") =>
        {
            let elem_ty = js_set_elem_type(resolved_recv_ty.as_ref(), ctx);
            let arg = args
                .first()
                .map(|a| match &elem_ty {
                    Some(et) => {
                        let s = scope.with_expected_type(Some(et.clone()));
                        let raw = emit_expr_owned(a, ctx, &s);
                        coerce_emitted_to_expected(a, raw, et, ctx, &s)
                    }
                    None => emit_expr_owned(a, ctx, scope),
                })
                .unwrap_or_else(|| "Default::default()".to_string());
            format!("{recv}.add({arg})")
        }
        "delete"
            if !matches!(resolved_recv_ty, Some(TypeIR::Map(_, _)))
                && (js_set_elem_type(resolved_recv_ty.as_ref(), ctx).is_some()
                    || recv.contains("JsSet")) =>
        {
            let elem_ty = js_set_elem_type(resolved_recv_ty.as_ref(), ctx);
            let arg = args
                .first()
                .map(|a| match &elem_ty {
                    Some(et) => {
                        let s = scope.with_expected_type(Some(et.clone()));
                        let raw = emit_expr_owned(a, ctx, &s);
                        coerce_emitted_to_expected(a, raw, et, ctx, &s)
                    }
                    None => emit_expr_owned(a, ctx, scope),
                })
                .unwrap_or_else(|| "Default::default()".to_string());
            format!("{recv}.delete(&{arg})")
        }
        "addColorStop" if args.len() >= 2 => {
            let off = emit_num_operand(&args[0], ctx, scope);
            let col_s = scope.with_expected_type(Some(TypeIR::String));
            let col_raw = emit_expr_owned(&args[1], ctx, &col_s);
            let col = coerce_emitted_to_expected(&args[1], col_raw, &TypeIR::String, ctx, &col_s);
            format!("{recv}.add_color_stop({off}, {col})")
        }
        "entries" if map_kv_ty.is_some() => {
            format!(
                "{recv}.iter().map(|(__k, __v)| (__k.clone(), __v.clone())).collect::<Vec<_>>()"
            )
        }
        "entries" if matches!(resolved_recv_ty, Some(TypeIR::Array(_))) => {
            format!(
                "{recv}.iter().enumerate().map(|(__i, __v)| (__i as f64, __v.clone())).collect::<Vec<_>>()"
            )
        }
        "splice" if matches!(resolved_recv_ty, Some(TypeIR::Array(_))) || is_json_recv => {
            let elem_ty = match &resolved_recv_ty {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            emit_splice_call(&recv, is_json_recv, elem_ty, args, ctx, scope)
        }
        "add" if matches!(resolved_recv_ty, Some(TypeIR::Array(_))) => {
            let elem_ty = match &resolved_recv_ty {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            if let Some(a) = args.first() {
                let a_scope = scope.with_expected_type(elem_ty.clone());
                let raw_a = emit_expr_owned(a, ctx, &a_scope);
                let arg_code = match &elem_ty {
                    Some(et) => coerce_emitted_to_expected(a, raw_a, et, ctx, &a_scope),
                    None => raw_a,
                };
                format!(
                    "{{ let __st = &mut {recv}; let __a = {arg_code}; if !__st.iter().any(|__v| __v == &__a) {{ __st.push(__a); }} }}"
                )
            } else {
                recv.clone()
            }
        }
        "delete" if matches!(resolved_recv_ty, Some(TypeIR::Array(_))) => {
            let elem_ty = match &resolved_recv_ty {
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                _ => None,
            };
            if let Some(a) = args.first() {
                let a_scope = scope.with_expected_type(elem_ty.clone());
                let raw_a = emit_expr_owned(a, ctx, &a_scope);
                let arg_code = match &elem_ty {
                    Some(et) => coerce_emitted_to_expected(a, raw_a, et, ctx, &a_scope),
                    None => raw_a,
                };
                format!(
                    "{{ let __st = &mut {recv}; let __a = {arg_code}; let __n0 = __st.len(); __st.retain(|__v| __v != &__a); __st.len() != __n0 }}"
                )
            } else {
                "false".to_string()
            }
        }
        "replaceChildren" if args.is_empty() => format!("{recv}.replace_children(())"),
        "append"
            if args.len() > 1
                && !matches!(
                    resolved_recv_ty.as_ref(),
                    Some(TypeIR::Named(n))
                        if matches!(n.as_str(), "FormData" | "URLSearchParams" | "Headers")
                ) =>
        {
            let stmts = args
                .iter()
                .map(|a| format!("__el.append({});", emit_expr_owned(a, ctx, scope)))
                .collect::<Vec<_>>()
                .join(" ");
            let is_local_place = matches!(receiver, ExprIR::Ident(n) if scope.get(n).is_some());
            if let Some(opt_recv) = &raw_recv_for_opt {
                if is_local_place {
                    format!("{{ if let Some(__el) = ({opt_recv}).as_mut() {{ {stmts} }} }}")
                } else {
                    format!(
                        "{{ let mut __opt = {opt_recv}; if let Some(__el) = __opt.as_mut() {{ {stmts} }} }}"
                    )
                }
            } else if is_local_place {
                format!("{{ let __el = &mut {recv}; {stmts} }}")
            } else {
                format!("{{ let mut __el = {recv}; {stmts} }}")
            }
        }
        "addEventListener" if args.len() >= 3 => {
            let ev = emit_expr_owned(&args[0], ctx, scope);
            let cb = emit_expr_owned(&args[1], ctx, scope);
            format!("{recv}.add_event_listener({ev}, {cb})")
        }
        "finally"
            if !is_json_recv
                && !matches!(
                    resolved_recv_ty.as_ref(),
                    Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsPromiseStub" | "Promise")
                ) =>
        {
            let recv_eval = if scope.in_async
                && !matches!(receiver, ExprIR::Await(_))
                && !recv.ends_with(".await")
                && !recv.ends_with(".await?")
                && matches!(
                    receiver,
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. } | ExprIR::Fetch { .. }
                )
                && should_emit_await(receiver, ctx, scope)
            {
                format!("{recv}.await")
            } else {
                recv.clone()
            };
            if let Some(cb_arg) = args.first() {
                let invoke = match cb_arg {
                    ExprIR::ArrowFn { params, body, .. } if params.is_empty() => match body {
                        ArrowBody::Expr(e) => emit_expr_owned(e, ctx, scope),
                        ArrowBody::Block(stmts) => {
                            let mut inner_scope = scope.child();
                            emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                        }
                    },
                    other => {
                        let cb_ty = infer_expr_type(other, ctx, scope)
                            .map(|t| ctx.resolve_alias(&t).clone());
                        let cb_code = emit_expr(other, ctx, scope);
                        if matches!(cb_ty, Some(TypeIR::Callback { .. })) {
                            format!("{cb_code}.call(())")
                        } else {
                            format!("({cb_code})()")
                        }
                    }
                };
                format!("{{ let __res = {recv_eval}; {invoke}; __res }}")
            } else {
                recv_eval
            }
        }
        "catch"
            if !is_json_recv
                && !matches!(
                    resolved_recv_ty.as_ref(),
                    Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsPromiseStub" | "Promise")
                ) =>
        {
            if scope.in_async
                && !matches!(receiver, ExprIR::Await(_))
                && !recv.ends_with(".await")
                && !recv.ends_with(".await?")
                && matches!(
                    receiver,
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. } | ExprIR::Fetch { .. }
                )
                && should_emit_await(receiver, ctx, scope)
            {
                format!("{recv}.await")
            } else {
                recv.clone()
            }
        }
        "then"
            if !is_json_recv
                && !matches!(
                    resolved_recv_ty.as_ref(),
                    Some(TypeIR::Named(n)) if matches!(n.as_str(), "JsPromiseStub" | "Promise")
                ) =>
        {
            let recv_eval = if scope.in_async
                && !matches!(receiver, ExprIR::Await(_))
                && !recv.ends_with(".await")
                && !recv.ends_with(".await?")
                && matches!(
                    receiver,
                    ExprIR::Call { .. } | ExprIR::MethodCall { .. } | ExprIR::Fetch { .. }
                )
                && should_emit_await(receiver, ctx, scope)
            {
                format!("{recv}.await")
            } else {
                recv.clone()
            };
            if let Some(cb_arg) = args.first() {
                match cb_arg {
                    ExprIR::ArrowFn { params, body, .. } => {
                        let mut inner_scope = scope.child();
                        let binding_stmt = if let Some(p) = params.first() {
                            let pname = var_ident(&p.name);
                            inner_scope.insert(
                                p.name.clone(),
                                BindingInfo {
                                    rust_name: pname.clone(),
                                    kind: VarKind::Local,
                                    ty: p.ty.clone().or_else(|| resolved_recv_ty.clone()),
                                    is_fetch_response: false,
                                },
                            );
                            format!("let {pname} = __v; ")
                        } else {
                            String::new()
                        };
                        let body_code = match body {
                            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
                            ArrowBody::Block(stmts) => {
                                emit_arrow_block(stmts, false, ctx, &mut inner_scope)
                            }
                        };
                        format!("{{ let __v = {recv_eval}; {binding_stmt}{body_code} }}")
                    }
                    other => {
                        let cb_ty = infer_expr_type(other, ctx, scope)
                            .map(|t| ctx.resolve_alias(&t).clone());
                        let cb_code = emit_expr(other, ctx, scope);
                        if matches!(cb_ty, Some(TypeIR::Callback { .. })) {
                            format!("{{ let __v = {recv_eval}; {cb_code}.call(__v) }}")
                        } else {
                            format!("{{ let __v = {recv_eval}; ({cb_code})(__v) }}")
                        }
                    }
                }
            } else {
                recv_eval
            }
        }
        "is_some" if is_json_recv => format!("!({recv}).is_null()"),
        "is_none" if is_json_recv => format!("({recv}).is_null()"),
        "unwrap_or_default" if is_json_recv => recv.to_string(),
        _ => {
            if let Some(TypeIR::Named(cls_name)) = &recv_ty
                && ctx.lookup_class_method_sig(cls_name, method).is_none()
                && let Some(field) = ctx.lookup_struct_field(cls_name, method)
                && let TypeIR::Callback { params, .. } = &field.ty
            {
                return emit_callback_call(
                    &format!("{recv}.{}", field.rust_name),
                    params.len(),
                    Some(&field.ty),
                    args,
                    ctx,
                    scope,
                );
            }
            let class_params = match &recv_ty {
                Some(TypeIR::Named(cls_name)) => ctx
                    .lookup_class_method_sig(cls_name, method)
                    .map(|s| s.params.as_slice()),
                _ => None,
            };
            let emitted_args = emit_args_with_sig(args, class_params, ctx, scope);
            format!("{recv}.{}({emitted_args})", var_ident(method))
        }
    }
}

fn map_pairs_arg_scope(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> Scope {
    let mut out = scope.clone();
    let first_pair: Option<(&ExprIR, &ExprIR)> = match arg {
        ExprIR::ArrayLit(items) => items.iter().find_map(|it| match it {
            SpreadItem::Item(ExprIR::ArrayLit(p)) if p.len() == 2 => match (&p[0], &p[1]) {
                (SpreadItem::Item(a), SpreadItem::Item(b)) => Some((a, b)),
                _ => None,
            },
            _ => None,
        }),
        ExprIR::MethodCall { method, args, .. } if method == "map" => {
            match args.first() {
                Some(ExprIR::ArrowFn { body: ArrowBody::Expr(be), .. }) => match be.as_ref() {
                    ExprIR::ArrayLit(p) if p.len() == 2 => match (&p[0], &p[1]) {
                        (SpreadItem::Item(a), SpreadItem::Item(b)) => {
                            Some((a, b))
                        }
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    };
    if let Some((_pa, pb)) = first_pair {
        let v_ty = infer_expr_type(pb, ctx, scope)
            .map(|t| ctx.resolve_alias(&t).clone())
            .filter(|t| !matches!(t, TypeIR::Void | TypeIR::Null))
            .unwrap_or(TypeIR::JsonValue);
        let tuple_ty = TypeIR::Tuple(vec![TypeIR::String, v_ty]);
        out.expected_type = Some(TypeIR::Array(Box::new(tuple_ty)));
    }
    out
}

fn infer_const_fallback_type(init: &ExprIR, ctx: &CodegenCtx) -> TypeIR {
    match init {
        ExprIR::StringLit(_) | ExprIR::Template(_) => TypeIR::String,
        ExprIR::NumberLit(_) => TypeIR::Number,
        ExprIR::BoolLit(_) => TypeIR::Bool,
        ExprIR::ObjectLit {
            type_hint: Some(name), ..
        } => TypeIR::Named(name.clone()),
        ExprIR::ArrayLit(items) => {
            match items.first() {
                Some(SpreadItem::Item(e)) => TypeIR::Array(Box::new(
                    infer_expr_type(e, ctx, &Scope::new()).unwrap_or(TypeIR::JsonValue),
                )),
                Some(SpreadItem::Spread(e)) => infer_expr_type(e, ctx, &Scope::new())
                    .unwrap_or_else(|| TypeIR::Array(Box::new(TypeIR::JsonValue))),
                None => TypeIR::Array(Box::new(TypeIR::JsonValue)),
            }
        }
        ExprIR::RegExpLit { .. } => TypeIR::Named("JsRegExp".to_string()),
        ExprIR::New { callee, .. } => match callee.as_ref() {
            ExprIR::Ident(name) => match name.as_str() {
                "Set" | "WeakSet" => TypeIR::Named("JsSet<String>".to_string()),
                "Map" | "WeakMap" => {
                    TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::Any))
                }
                other => TypeIR::Named(other.to_string()),
            },
            _ => infer_expr_type(init, ctx, &Scope::new()).unwrap_or(TypeIR::JsonValue),
        },
        _ => infer_expr_type(init, ctx, &Scope::new()).unwrap_or(TypeIR::JsonValue),
    }
}

fn js_set_elem_type(ty: Option<&TypeIR>, ctx: &CodegenCtx) -> Option<TypeIR> {
    match ty.map(|t| ctx.resolve_alias(t)) {
        Some(TypeIR::Named(n)) => n
            .strip_prefix("JsSet<")
            .and_then(|s| s.strip_suffix('>'))
            .and_then(|inner| match inner.trim() {
                "f64" => Some(TypeIR::Number),
                "String" => Some(TypeIR::String),
                "serde_json::Value" => Some(TypeIR::JsonValue),
                _ => None,
            }),
        _ => None,
    }
}

fn emit_zod_shape_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let schema_scope = scope.with_expected_type(Some(TypeIR::Named("ZodSchema".to_string())));
    if let ExprIR::ObjectLit {
        spread,
        extra_spreads,
        fields,
        computed_fields,
        ..
    } = arg
    {
        if spread.is_none() && extra_spreads.is_empty() && computed_fields.is_empty() {
            if fields.is_empty() {
                return "HashMap::<String, ZodSchema>::new()".to_string();
            }
            let pairs = fields
                .iter()
                .map(|f| {
                    format!(
                        "(\"{}\".to_string(), {})",
                        escape_rust_string(&f.key),
                        emit_expr_owned(&f.value, ctx, &schema_scope)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return format!("HashMap::from([{pairs}])");
        }
        let mut stmts =
            vec!["let mut __shape: HashMap<String, ZodSchema> = HashMap::new();".to_string()];
        for s in spread.as_deref().into_iter().chain(extra_spreads.iter()) {
            let s_code = emit_expr_owned(s, ctx, scope);
            stmts.push(format!("__shape.extend({s_code});"));
        }
        for f in fields {
            let v_code = emit_expr_owned(&f.value, ctx, &schema_scope);
            stmts.push(format!(
                "__shape.insert(\"{}\".to_string(), {v_code});",
                escape_rust_string(&f.key)
            ));
        }
        for (k, v) in computed_fields {
            let k_code = emit_expr(k, ctx, scope);
            let v_code = emit_expr_owned(v, ctx, &schema_scope);
            stmts.push(format!(
                "__shape.insert(format!(\"{{}}\", {k_code}), {v_code});"
            ));
        }
        stmts.push("__shape".to_string());
        return format!("{{ {} }}", stmts.join(" "));
    }
    emit_expr_owned(arg, ctx, scope)
}

fn emit_zod_schema_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let schema_scope = scope.with_expected_type(Some(TypeIR::Named("ZodSchema".to_string())));
    emit_expr_owned(arg, ctx, &schema_scope)
}

fn emit_zod_vec_schema_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let vec_scope = scope.with_expected_type(Some(TypeIR::Array(Box::new(TypeIR::Named(
        "ZodSchema".to_string(),
    )))));
    emit_expr_owned(arg, ctx, &vec_scope)
}

fn emit_zod_pred_closure(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    if let ExprIR::ArrowFn { params, body, .. } = arg {
        let mut inner_scope = scope.child();
        inner_scope.in_try_block = false;
        let bind_stmt = if let Some(p) = params.first() {
            let p_rust = var_ident(&p.name);
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: p_rust.clone(),
                    kind: VarKind::Local,
                    ty: p.ty.clone().or(Some(TypeIR::JsonValue)),
                    is_fetch_response: false,
                },
            );
            format!("let {p_rust} = __v; ")
        } else {
            "let _ = __v; ".to_string()
        };
        let body_code = match body {
            ArrowBody::Expr(e) => emit_bool_expr(e, ctx, &inner_scope),
            ArrowBody::Block(stmts) => emit_arrow_block(stmts, true, ctx, &mut inner_scope),
        };
        return format!("move |__v: serde_json::Value| {{ {bind_stmt}{body_code} }}");
    }
    let callee = emit_expr(arg, ctx, scope);
    format!("move |__v: serde_json::Value| {{ {callee}(__v) }}")
}

fn emit_zod_transform_closure(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    if let ExprIR::ArrowFn { params, body, .. } = arg {
        let mut inner_scope = scope.child();
        inner_scope.in_try_block = false;
        let bind_stmt = if let Some(p) = params.first() {
            let p_rust = var_ident(&p.name);
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: p_rust.clone(),
                    kind: VarKind::Local,
                    ty: p.ty.clone().or(Some(TypeIR::JsonValue)),
                    is_fetch_response: false,
                },
            );
            format!("let {p_rust} = __v; ")
        } else {
            "let _ = __v; ".to_string()
        };
        let body_code = match body {
            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
            ArrowBody::Block(stmts) => emit_arrow_block(stmts, false, ctx, &mut inner_scope),
        };
        return format!(
            "move |__v: serde_json::Value| {{ {bind_stmt}serde_json::to_value({body_code}).unwrap_or(serde_json::Value::Null) }}"
        );
    }
    let callee = emit_expr(arg, ctx, scope);
    format!(
        "move |__v: serde_json::Value| {{ serde_json::to_value({callee}(__v)).unwrap_or(serde_json::Value::Null) }}"
    )
}

fn emit_zod_lazy_closure(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let schema_scope = scope.with_expected_type(Some(TypeIR::Named("ZodSchema".to_string())));
    if let ExprIR::ArrowFn { body, .. } = arg {
        let mut inner_scope = schema_scope.child();
        inner_scope.in_try_block = false;
        let body_code = match body {
            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
            ArrowBody::Block(stmts) => emit_arrow_block(stmts, false, ctx, &mut inner_scope),
        };
        return format!("move || {{ {body_code} }}");
    }
    let callee = emit_expr(arg, ctx, &schema_scope);
    format!("move || {{ {callee}() }}")
}

fn emit_zod_default_arg(arg: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let json_scope = scope.with_expected_type(Some(TypeIR::JsonValue));
    if let ExprIR::ArrowFn { params, body, .. } = arg
        && params.is_empty()
    {
        let mut inner_scope = json_scope.child();
        inner_scope.in_try_block = false;
        return match body {
            ArrowBody::Expr(e) => emit_expr_owned(e, ctx, &inner_scope),
            ArrowBody::Block(stmts) => emit_arrow_block(stmts, false, ctx, &mut inner_scope),
        };
    }
    emit_expr_owned(arg, ctx, &json_scope)
}

fn emit_zod_method_call(
    zod_ty: &str,
    recv: &str,
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    if zod_ty == "ZodCoerce" {
        return match method {
            "string" | "number" | "boolean" | "date" | "bigint" => {
                Some(format!("{recv}.{method}()"))
            }
            _ => None,
        };
    }

    if zod_ty == "Zod" {
        return match method {
            "string" | "number" | "boolean" | "null" | "undefined" | "void" | "any" | "unknown"
            | "never" | "date" | "bigint" | "nan" | "symbol" => Some(format!("{recv}.{method}()")),
            "literal" => {
                let val = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                Some(format!("{recv}.literal({val})"))
            }
            "enum" => {
                let enum_scope =
                    scope.with_expected_type(Some(TypeIR::Array(Box::new(TypeIR::String))));
                let vals = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, &enum_scope))
                    .unwrap_or_else(|| "Vec::<String>::new()".to_string());
                Some(format!("{recv}.enum_({vals})"))
            }
            "nativeEnum" => {
                let vals = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "serde_json::Value::Null".to_string());
                Some(format!("{recv}.native_enum({vals})"))
            }
            "object" => {
                let shape = args
                    .first()
                    .map(|a| emit_zod_shape_arg(a, ctx, scope))
                    .unwrap_or_else(|| "HashMap::<String, ZodSchema>::new()".to_string());
                Some(format!("{recv}.object({shape})"))
            }
            "array" => {
                let elem = args
                    .first()
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                Some(format!("{recv}.array({elem})"))
            }
            "tuple" => {
                let items = args
                    .first()
                    .map(|a| emit_zod_vec_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "Vec::<ZodSchema>::new()".to_string());
                Some(format!("{recv}.tuple({items})"))
            }
            "record" => {
                if args.len() >= 2 {
                    let k = emit_zod_schema_arg(&args[0], ctx, scope);
                    let v = emit_zod_schema_arg(&args[1], ctx, scope);
                    Some(format!("{recv}.record_kv({k}, {v})"))
                } else {
                    let v = args
                        .first()
                        .map(|a| emit_zod_schema_arg(a, ctx, scope))
                        .unwrap_or_else(|| "js_zod().any()".to_string());
                    Some(format!("{recv}.record({v})"))
                }
            }
            "union" => {
                let opts = args
                    .first()
                    .map(|a| emit_zod_vec_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "Vec::<ZodSchema>::new()".to_string());
                Some(format!("{recv}.union({opts})"))
            }
            "discriminatedUnion" => {
                let disc = args
                    .first()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .unwrap_or_else(|| "\"type\".to_string()".to_string());
                let opts = args
                    .get(1)
                    .map(|a| emit_zod_vec_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "Vec::<ZodSchema>::new()".to_string());
                Some(format!("{recv}.discriminated_union({disc}, {opts})"))
            }
            "intersection" => {
                let left = args
                    .first()
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                let right = args
                    .get(1)
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                Some(format!("{recv}.intersection({left}, {right})"))
            }
            "optional" => {
                let inner = args
                    .first()
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                Some(format!("{recv}.optional({inner})"))
            }
            "nullable" => {
                let inner = args
                    .first()
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                Some(format!("{recv}.nullable({inner})"))
            }
            "preprocess" => {
                let f = args
                    .first()
                    .map(|a| emit_zod_transform_closure(a, ctx, scope))
                    .unwrap_or_else(|| "move |__v: serde_json::Value| __v".to_string());
                let schema = args
                    .get(1)
                    .map(|a| emit_zod_schema_arg(a, ctx, scope))
                    .unwrap_or_else(|| "js_zod().any()".to_string());
                Some(format!("{recv}.preprocess({f}, {schema})"))
            }
            "custom" => {
                if let Some(check) = args.first() {
                    let pred = emit_zod_pred_closure(check, ctx, scope);
                    Some(format!("{recv}.custom_with({pred})"))
                } else {
                    Some(format!("{recv}.custom()"))
                }
            }
            "lazy" => {
                let f = args
                    .first()
                    .map(|a| emit_zod_lazy_closure(a, ctx, scope))
                    .unwrap_or_else(|| "move || js_zod().any()".to_string());
                Some(format!("{recv}.lazy({f})"))
            }
            "instanceof" => {
                let name = args
                    .first()
                    .map(|a| match a {
                        ExprIR::Ident(id) => format!("\"{}\"", escape_rust_string(id)),
                        _ => emit_expr_owned(a, ctx, scope),
                    })
                    .unwrap_or_else(|| "\"Object\"".to_string());
                Some(format!("{recv}.instanceof({name})"))
            }
            _ => None,
        };
    }

    // ZodSchema methods
    match method {
        "min" | "max" | "length" | "gt" | "gte" | "lt" | "lte" | "multipleOf" => {
            let rust_method = if method == "multipleOf" {
                "multiple_of"
            } else {
                method
            };
            let n = args
                .first()
                .map(|a| emit_expr(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!("{recv}.{rust_method}(({n}) as f64)"))
        }
        "int" | "finite" | "positive" | "nonnegative" | "negative" | "nonpositive" | "safe"
        | "nonempty" | "email" | "url" | "uuid" | "cuid" | "cuid2" | "ulid" | "datetime"
        | "date" | "time" | "ip" | "trim" | "toLowerCase" | "toUpperCase" | "optional"
        | "nullable" | "nullish" | "readonly" | "brand" | "strict" | "strip" | "passthrough"
        | "partial" | "deepPartial" | "required" | "keyof" | "unwrap" | "element" => {
            let rust_method = match method {
                "toLowerCase" => "to_lower_case",
                "toUpperCase" => "to_upper_case",
                "deepPartial" => "deep_partial",
                other => other,
            };
            Some(format!("{recv}.{rust_method}()"))
        }
        "regex" => {
            let re = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "JsRegExp::new(\"\", \"\")".to_string());
            Some(format!("{recv}.regex({re})"))
        }
        "startsWith" | "endsWith" | "includes" | "describe" => {
            let rust_method = match method {
                "startsWith" => "starts_with",
                "endsWith" => "ends_with",
                other => other,
            };
            let s = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "\"\".to_string()".to_string());
            Some(format!("{recv}.{rust_method}({s})"))
        }
        "default" | "catch" => {
            let val = args
                .first()
                .map(|a| emit_zod_default_arg(a, ctx, scope))
                .unwrap_or_else(|| "serde_json::Value::Null".to_string());
            Some(format!("{recv}.{method}({val})"))
        }
        "pipe" | "or" | "and" | "merge" | "catchall" => {
            let other = args
                .first()
                .map(|a| emit_zod_schema_arg(a, ctx, scope))
                .unwrap_or_else(|| "js_zod().any()".to_string());
            Some(format!("{recv}.{method}({other})"))
        }
        "extend" => {
            let shape = args
                .first()
                .map(|a| emit_zod_shape_arg(a, ctx, scope))
                .unwrap_or_else(|| "HashMap::<String, ZodSchema>::new()".to_string());
            Some(format!("{recv}.extend({shape})"))
        }
        "pick" | "omit" => {
            let mask_scope = scope.with_expected_type(Some(TypeIR::JsonValue));
            let mask = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, &mask_scope))
                .unwrap_or_else(|| "serde_json::Value::Object(serde_json::Map::new())".to_string());
            Some(format!("{recv}.{method}({mask})"))
        }
        "refine" => {
            let pred = args
                .first()
                .map(|a| emit_zod_pred_closure(a, ctx, scope))
                .unwrap_or_else(|| {
                    "move |__v: serde_json::Value| { let _ = __v; true }".to_string()
                });
            if let Some(ExprIR::StringLit(msg)) = args.get(1) {
                Some(format!(
                    "{recv}.refine_with_message({pred}, \"{}\")",
                    escape_rust_string(msg)
                ))
            } else {
                Some(format!("{recv}.refine({pred})"))
            }
        }
        "superRefine" => Some(format!(
            "{recv}.super_refine(move |__v: serde_json::Value| {{ let _ = __v; None }})"
        )),
        "transform" => {
            let f = args
                .first()
                .map(|a| emit_zod_transform_closure(a, ctx, scope))
                .unwrap_or_else(|| "move |__v: serde_json::Value| __v".to_string());
            Some(format!("{recv}.transform({f})"))
        }
        "parse" => {
            let input = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "serde_json::Value::Null".to_string());
            Some(format!("{recv}.parse({input})"))
        }
        "safeParse" => {
            let input = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "serde_json::Value::Null".to_string());
            Some(format!("{recv}.safe_parse({input})"))
        }
        "parseAsync" => {
            let input = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "serde_json::Value::Null".to_string());
            Some(format!("{recv}.parse_async({input})"))
        }
        "safeParseAsync" => {
            let input = args
                .first()
                .map(|a| emit_expr_owned(a, ctx, scope))
                .unwrap_or_else(|| "serde_json::Value::Null".to_string());
            Some(format!("{recv}.safe_parse_async({input})"))
        }
        _ => None,
    }
}

fn emit_math_method(
    method: &str,
    args: &[ExprIR],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    let unary = |fn_name: &str| {
        let x = args
            .first()
            .map(|a| emit_num_operand(a, ctx, scope))
            .unwrap_or_else(|| "0.0_f64".to_string());
        format!("({x}).{fn_name}()")
    };
    match method {
        "random" => Some("math_random()".to_string()),
        "floor" => Some(unary("floor")),
        "ceil" => Some(unary("ceil")),
        "round" => Some(unary("round")),
        "abs" => Some(unary("abs")),
        "sqrt" => Some(unary("sqrt")),
        "cbrt" => Some(unary("cbrt")),
        "trunc" => Some(unary("trunc")),
        "log" => Some(unary("ln")),
        "log2" => Some(unary("log2")),
        "log10" => Some(unary("log10")),
        "exp" => Some(unary("exp")),
        "sin" => Some(unary("sin")),
        "cos" => Some(unary("cos")),
        "tan" => Some(unary("tan")),
        "asin" => Some(unary("asin")),
        "acos" => Some(unary("acos")),
        "atan" => Some(unary("atan")),
        "sinh" => Some(unary("sinh")),
        "cosh" => Some(unary("cosh")),
        "tanh" => Some(unary("tanh")),
        "asinh" => Some(unary("asinh")),
        "acosh" => Some(unary("acosh")),
        "atanh" => Some(unary("atanh")),
        "log1p" => Some(unary("ln_1p")),
        "expm1" => Some(unary("exp_m1")),
        "fround" => {
            let x = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!("((({x}) as f32) as f64)"))
        }
        "imul" => {
            let a = args
                .first()
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            let b = args
                .get(1)
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!(
                "(((({a}) as i32).wrapping_mul(({b}) as i32)) as f64)"
            ))
        }
        "clz32" => {
            let x = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!("((({x}) as u32).leading_zeros() as f64)"))
        }
        "sign" => {
            let x = args
                .first()
                .map(|a| emit_num_operand(a, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!(
                "(if ({x}) == 0.0_f64 {{ 0.0_f64 }} else {{ ({x}).signum() }})"
            ))
        }
        "atan2" => {
            let y = args
                .first()
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            let x = args
                .get(1)
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "1.0_f64".to_string());
            Some(format!("({y}).atan2({x})"))
        }
        "hypot" => {
            let a = args
                .first()
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            let b = args
                .get(1)
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            Some(format!("({a}).hypot({b})"))
        }
        "pow" => {
            let a = args
                .first()
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "0.0_f64".to_string());
            let b = args
                .get(1)
                .map(|x| emit_num_operand(x, ctx, scope))
                .unwrap_or_else(|| "1.0_f64".to_string());
            Some(format!("({a}).powf({b})"))
        }
        "min" | "max" => {
            if has_spread_arg(args) {
                let ident = if method == "min" {
                    "f64::INFINITY"
                } else {
                    "f64::NEG_INFINITY"
                };
                let mut lines = vec!["let mut __vals: Vec<f64> = Vec::new();".to_string()];
                for arg in args {
                    match arg {
                        ExprIR::Spread(inner) => {
                            lines.push(emit_f64_spread_extend("__vals", inner, ctx, scope));
                        }
                        other => {
                            lines.push(format!(
                                "__vals.push({});",
                                emit_num_operand(other, ctx, scope)
                            ));
                        }
                    }
                }
                lines.push(format!("__vals.into_iter().fold({ident}, f64::{method})"));
                return Some(format!("{{ {} }}", lines.join(" ")));
            }
            let mut iter = args.iter().map(|x| emit_num_operand(x, ctx, scope));
            let first = iter.next().unwrap_or_else(|| "0.0_f64".to_string());
            let mut acc = format!("({first})");
            for next in iter {
                acc = format!("{acc}.{method}({next})");
            }
            Some(acc)
        }
        _ => None,
    }
}

fn emit_optional_chain(
    object: &ExprIR,
    op: &OptionalChainOp,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    emit_optional_chain_inner(object, op, false, ctx, scope)
}

fn emit_optional_chain_inner(
    object: &ExprIR,
    op: &OptionalChainOp,
    is_awaited: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let obj_code = emit_expr(object, ctx, scope);
    let obj_ty = infer_expr_type(object, ctx, scope);
    let resolved_obj_ty = obj_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
    if matches!(resolved_obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
        return match op {
            OptionalChainOp::Member(prop) => {
                format!("{obj_code}[\"{}\"].clone()", escape_rust_string(prop))
            }
            OptionalChainOp::Index(index) => {
                let idx_code = emit_expr(index, ctx, scope);
                format!("js_index_value(&{obj_code}, &{idx_code})")
            }
            OptionalChainOp::MethodCall { method, args } => {
                let mut json_scope = scope.child();
                json_scope.insert(
                    "__opt",
                    BindingInfo {
                        rust_name: "__opt".to_string(),
                        kind: VarKind::Local,
                        ty: Some(TypeIR::JsonValue),
                        is_fetch_response: false,
                    },
                );
                let opt_ident = ExprIR::Ident("__opt".to_string());
                let body = emit_method_call(&opt_ident, method, args, ctx, &json_scope);
                let body = if is_awaited && scope.in_async {
                    format!("{body}.await")
                } else {
                    body
                };
                format!(
                    "{{ let __opt = {obj_code}.clone(); if !__opt.is_null() {{ {body} }} else {{ serde_json::Value::Null }} }}"
                )
            }
            OptionalChainOp::Call(args) => {
                // `__opt` is a plain JSON value here; a `Value` is not callable in Rust
                // (E0618), so evaluate the args for side effects and yield Null.
                let mut parts: Vec<String> = Vec::with_capacity(args.len() + 1);
                for a in args {
                    let code = emit_expr_owned(a, ctx, scope);
                    parts.push(format!("let _ = {code};"));
                }
                parts.push("serde_json::Value::Null".to_string());
                let call = format!("{{ {} }}", parts.join(" "));
                format!(
                    "{{ let __opt = {obj_code}.clone(); if !__opt.is_null() {{ {call} }} else {{ serde_json::Value::Null }} }}"
                )
            }
        };
    }
    let resolved_opt_inner = match &resolved_obj_ty {
        Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(inner).clone()),
        _ => None,
    };
    if matches!(resolved_opt_inner, Some(TypeIR::JsonValue | TypeIR::Any))
        && matches!(op, OptionalChainOp::Member(_) | OptionalChainOp::Index(_))
    {
        return match op {
            OptionalChainOp::Member(prop) => format!(
                "{obj_code}.as_ref().map(|__opt| __opt[\"{}\"].clone()).unwrap_or(serde_json::Value::Null)",
                escape_rust_string(prop)
            ),
            OptionalChainOp::Index(index) => {
                let idx_code = emit_expr(index, ctx, scope);
                format!(
                    "{obj_code}.as_ref().map(|__opt| js_index_value(__opt, {idx_code})).unwrap_or(serde_json::Value::Null)"
                )
            }
            _ => unreachable!(),
        };
    }

    let is_opt = is_option_expr(object, ctx, scope) || obj_ty.is_none();
    let inner_ty = match resolved_obj_ty {
        Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(&inner).clone()),
        ref other => other.clone().or(if is_opt {
            Some(TypeIR::JsonValue)
        } else {
            None
        }),
    };

    let mut inner_scope = scope.child();
    inner_scope.insert(
        "__opt",
        BindingInfo {
            rust_name: "__opt".to_string(),
            kind: VarKind::Local,
            ty: inner_ty.clone(),
            is_fetch_response: false,
        },
    );
    let opt_ident = ExprIR::Ident("__opt".to_string());

    let (body_code, returns_option) = match op {
        OptionalChainOp::Member(prop) => {
            let member_expr = ExprIR::Member {
                object: Box::new(opt_ident),
                property: prop.clone(),
            };
            let returns_opt = is_option_expr(&member_expr, ctx, &inner_scope);
            (
                emit_expr_owned(&member_expr, ctx, &inner_scope),
                returns_opt,
            )
        }
        OptionalChainOp::Index(index) => {
            if let Some(TypeIR::Map(ref k_ty, _)) = inner_ty {
                let idx_code = emit_map_key(index, k_ty, ctx, scope);
                (format!("__opt.get(&{idx_code}).cloned()"), true)
            } else if matches!(inner_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                let idx_code = emit_expr(index, ctx, scope);
                (format!("js_index_value(__opt, {idx_code})"), false)
            } else {
                let idx_code = emit_expr(index, ctx, scope);
                (format!("__opt.get({idx_code} as usize).cloned()"), true)
            }
        }
        OptionalChainOp::MethodCall { method, args } => {
            let call_expr = ExprIR::MethodCall {
                receiver: Box::new(opt_ident.clone()),
                method: method.clone(),
                args: args.clone(),
            };
            let returns_opt = is_option_expr(&call_expr, ctx, &inner_scope);
            (
                emit_method_call(&opt_ident, method, args, ctx, &inner_scope),
                returns_opt,
            )
        }
        OptionalChainOp::Call(args) => {
            let body = if let Some(TypeIR::Callback { params, .. }) = &inner_ty {
                emit_callback_call("__opt", params.len(), inner_ty.as_ref(), args, ctx, scope)
            } else if matches!(
                inner_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                Some(TypeIR::JsonValue | TypeIR::Any | TypeIR::String)
            ) {
                // A plain JSON value/string is not callable in Rust (E0618): evaluate the
                // arguments for their side effects and yield Null instead.
                let mut parts: Vec<String> = Vec::with_capacity(args.len() + 1);
                for a in args {
                    let code = emit_expr_owned(a, ctx, scope);
                    parts.push(format!("let _ = {code};"));
                }
                parts.push("serde_json::Value::Null".to_string());
                format!("{{ {} }}", parts.join(" "))
            } else {
                let emitted_args = args
                    .iter()
                    .map(|a| emit_expr_owned(a, ctx, scope))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("__opt({emitted_args})")
            };
            (body, false)
        }
    };

    let is_awaited = is_awaited && scope.in_async;
    let op_has_await = scope.in_async
        && match op {
            OptionalChainOp::MethodCall { args, .. } | OptionalChainOp::Call(args) => {
                args.iter().any(expr_contains_await)
            }
            OptionalChainOp::Index(idx) => expr_contains_await(idx),
            OptionalChainOp::Member(_) => false,
        };
    if is_awaited {
        let awaited_body = if returns_option {
            format!("{body_code}.await")
        } else {
            format!("Some({body_code}.await)")
        };
        if is_opt {
            format!("match {obj_code}.as_ref() {{ Some(__opt) => {awaited_body}, None => None }}")
        } else {
            format!("{{ let __opt = &{obj_code}; {awaited_body} }}")
        }
    } else if is_opt && op_has_await {
        let wrapped_body = if returns_option {
            body_code
        } else {
            format!("Some({body_code})")
        };
        format!("if let Some(__opt) = {obj_code}.as_ref() {{ {wrapped_body} }} else {{ None }}")
    } else if is_opt {
        let combinator = if returns_option { "and_then" } else { "map" };
        format!("{obj_code}.as_ref().{combinator}(|__opt| {body_code})")
    } else if returns_option {
        format!("{{ let __opt = &{obj_code}; {body_code} }}")
    } else {
        format!("{{ let __opt = &{obj_code}; Some({body_code}) }}")
    }
}

fn emit_iter_callback_with_index(
    params: &[ParamIR],
    body: &ArrowBody,
    recv_ty: &Option<TypeIR>,
    bool_result: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> (String, String, String) {
    let elem_ty = match recv_ty.as_ref().map(|t| ctx.resolve_alias(t)) {
        Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
        Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
        _ => None,
    };
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    inner_scope.in_async = false;
    inner_scope.expected_type = if bool_result {
        None
    } else {
        match &scope.expected_type {
            Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
            _ => None,
        }
    };
    let param_name = if let Some(p) = params.first() {
        let rust_p = var_ident(&p.name);
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rust_p.clone(),
                kind: VarKind::Local,
                ty: elem_ty.or_else(|| p.ty.clone()),
                is_fetch_response: false,
            },
        );
        rust_p
    } else {
        "item".to_string()
    };
    let idx_name = if let Some(p) = params.get(1) {
        let rust_i = var_ident(&p.name);
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rust_i.clone(),
                kind: VarKind::Local,
                ty: Some(TypeIR::Number),
                is_fetch_response: false,
            },
        );
        rust_i
    } else {
        "idx".to_string()
    };
    let body_code = match body {
        ArrowBody::Expr(e) => {
            if bool_result {
                emit_bool_expr(e, ctx, &inner_scope)
            } else {
                emit_expr_owned(e, ctx, &inner_scope)
            }
        }
        ArrowBody::Block(stmts) => emit_arrow_block(stmts, bool_result, ctx, &mut inner_scope),
    };
    (param_name, idx_name, body_code)
}

fn emit_iter_callback(
    params: &[ParamIR],
    body: &ArrowBody,
    recv_ty: &Option<TypeIR>,
    bool_result: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> (String, String) {
    let elem_ty = match recv_ty.as_ref().map(|t| ctx.resolve_alias(t)) {
        Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
        Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
        _ => None,
    };
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    inner_scope.in_async = false;
    inner_scope.expected_type = if bool_result {
        None
    } else {
        match &scope.expected_type {
            Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
            _ => None,
        }
    };
    let param_name = if let Some(p) = params.first() {
        let rust_p = var_ident(&p.name);
        inner_scope.insert(
            p.name.clone(),
            BindingInfo {
                rust_name: rust_p.clone(),
                kind: VarKind::Local,
                ty: elem_ty.or_else(|| p.ty.clone()),
                is_fetch_response: false,
            },
        );
        rust_p
    } else {
        "item".to_string()
    };

    let body_code = match body {
        ArrowBody::Expr(e) => {
            if bool_result {
                emit_bool_expr(e, ctx, &inner_scope)
            } else {
                emit_expr_owned(e, ctx, &inner_scope)
            }
        }
        ArrowBody::Block(stmts) => emit_arrow_block(stmts, bool_result, ctx, &mut inner_scope),
    };

    (param_name, body_code)
}

pub fn emit_arrow_block(
    stmts: &[StmtIR],
    bool_result: bool,
    ctx: &CodegenCtx,
    scope: &mut Scope,
) -> String {
    scope.return_type = None;
    let mut out = Vec::new();
    let mutables = find_reassigned_locals(stmts);
    for (idx, stmt) in stmts.iter().enumerate() {
        let is_last = idx + 1 == stmts.len();
        if is_last && let StmtIR::Return(Some(e)) = stmt {
            out.push(if bool_result {
                emit_bool_expr(e, ctx, scope)
            } else {
                emit_expr_owned(e, ctx, scope)
            });
            continue;
        }
        out.push(emit_stmt(stmt, ctx, scope, &mutables, 0));
    }
    format!("{{ {} }}", out.join(" "))
}

fn emit_arrow_fn(
    params: &[ParamIR],
    body: &ArrowBody,
    is_async: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    emit_arrow_fn_with_param_types(params, body, is_async, &[], None, ctx, scope)
}

fn emit_arrow_fn_with_param_types(
    params: &[ParamIR],
    body: &ArrowBody,
    is_async: bool,
    param_ty_overrides: &[TypeIR],
    expected_return_ty: Option<TypeIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let mut bound = HashSet::new();
    let mut inner_scope = scope.child();
    inner_scope.in_try_block = false;
    inner_scope.try_return_mode = TryReturnMode::None;
    inner_scope.in_effect = false;
    inner_scope.in_async = is_async;
    inner_scope.expected_type = expected_return_ty.clone();
    inner_scope.return_type = expected_return_ty;
    let mut clones = Vec::new();
    let body_uses_this = match body {
        ArrowBody::Expr(e) => expr_references_this(e),
        ArrowBody::Block(stmts) => stmts_reference_this(stmts),
    };
    if scope.in_class.is_some() && body_uses_this {
        let cur_self = scope.self_ident();
        clones.push(format!("let __this = {cur_self}.clone();"));
        inner_scope.class_self_ident = Some("__this".to_string());
    }

    let param_list = params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let rust_p = var_ident(&p.name);
            bound.insert(p.name.clone());
            bound.insert(rust_p.clone());
            inner_scope.insert(
                p.name.clone(),
                BindingInfo {
                    rust_name: rust_p.clone(),
                    kind: VarKind::LambdaParam,
                    ty: p.ty.clone().or_else(|| param_ty_overrides.get(i).cloned()),
                    is_fetch_response: false,
                },
            );
            if let Some(ty) = &p.ty {
                format!("{rust_p}: {}", type_ir_to_rust_in_ctx(ty, ctx))
            } else {
                rust_p
            }
        })
        .collect::<Vec<_>>()
        .join(", ");

    let free = match body {
        ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
        ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
    };
    clones.extend(clone_preamble(&free, scope));

    let body_str = match body {
        ArrowBody::Expr(e) => {
            let expr_code = emit_expr_owned(e, ctx, &inner_scope);
            if is_async {
                format!("async move {{ {expr_code} }}")
            } else {
                expr_code
            }
        }
        ArrowBody::Block(stmts) => {
            let mutables = find_reassigned_locals(stmts);
            let lines = emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 1);
            if is_async {
                format!("async move {{\n{lines}\n}}")
            } else {
                format!("{{\n{lines}\n}}")
            }
        }
    };

    if clones.is_empty() {
        format!("move |{param_list}| {body_str}")
    } else {
        format!("{{ {} move |{param_list}| {body_str} }}", clones.join(" "))
    }
}

/// Emit a sequence of statements at the given indentation depth.
pub fn emit_stmts(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    depth: usize,
) -> String {
    let closure_muts = find_closure_mutated_locals(stmts);
    stmts
        .iter()
        .map(|s| emit_stmt_inner(s, ctx, scope, mutables, &closure_muts, depth))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Emit a single [`StmtIR`] at the given indentation depth.
pub fn emit_stmt(
    stmt: &StmtIR,
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    depth: usize,
) -> String {
    let empty = HashSet::new();
    emit_stmt_inner(stmt, ctx, scope, mutables, &empty, depth)
}

/// Build a bare `return` statement that matches the innermost return context.
///
/// A plain `return;` is only legal where the enclosing function/closure returns `()`;
/// inside try-block rewrites, effects, or value-returning functions we must instead
/// yield the context's default value (E0069 otherwise).
fn bare_return_stmt(pad: &str, ctx: &CodegenCtx, scope: &Scope) -> String {
    if scope.in_try_block {
        return match scope.try_return_mode {
            TryReturnMode::OptionValue => format!("{pad}return Ok(None);"),
            _ => format!("{pad}return Ok(());"),
        };
    }
    if scope.in_effect {
        return format!("{pad}return None;");
    }
    if let Some(ref rt) = scope.return_type {
        return match ctx.resolve_alias(rt) {
            TypeIR::Void | TypeIR::Null => format!("{pad}return;"),
            TypeIR::Option(_) => format!("{pad}return None;"),
            TypeIR::JsonValue | TypeIR::Any => format!("{pad}return serde_json::Value::Null;"),
            _ => format!("{pad}return Default::default();"),
        };
    }
    format!("{pad}return;")
}

fn emit_stmt_inner(
    stmt: &StmtIR,
    ctx: &CodegenCtx,
    scope: &mut Scope,
    mutables: &HashSet<String>,
    closure_muts: &HashSet<String>,
    depth: usize,
) -> String {
    let pad = indent(depth);
    match stmt {
        StmtIR::Let {
            name,
            ty,
            init,
            mutable,
        } => {
            let rust_name = var_ident(name);
            let is_fetch = matches!(
                init,
                ExprIR::Await(inner) if matches!(inner.as_ref(), ExprIR::Fetch { .. })
            ) || matches!(init, ExprIR::Fetch { .. });

            let mut init_scope = scope.clone();
            init_scope.defining_local = Some(name.clone());
            if !is_fetch {
                init_scope.expected_type = ty.clone();
            }

            let inferred_ty = if is_fetch {
                None
            } else {
                ty.clone()
                    .filter(|t| !matches!(t, TypeIR::Any))
                    .or_else(|| infer_expr_type(init, ctx, scope))
            };
            let is_fn_mut_local = matches!(
                inferred_ty,
                Some(TypeIR::Callback { ref ret, .. })
                    if !matches!(ret.as_ref(), TypeIR::Void | TypeIR::Null)
            );
            let is_closure_mut =
                !is_fetch && (closure_muts.contains(name) || closure_muts.contains(&rust_name));
            let is_mut = !is_closure_mut
                && (*mutable
                    || is_fn_mut_local
                    || mutables.contains(name)
                    || mutables.contains(&rust_name));
            let mut_kw = if is_mut { "mut " } else { "" };

            // Handle `await fetch(...)` outside try/catch without panicking on network failure.
            if matches!(init, ExprIR::Await(inner) if matches!(inner.as_ref(), ExprIR::Fetch { .. }))
                && !scope.in_try_block
            {
                let fetch_call = emit_expr(init, ctx, &init_scope);
                scope.insert(
                    name.clone(),
                    BindingInfo {
                        rust_name: rust_name.clone(),
                        kind: VarKind::Local,
                        ty: ty.clone(),
                        is_fetch_response: true,
                    },
                );
                // The enclosing function may return a value (E0069 if we bare-`return;`),
                // so the else-arm must yield whatever the surrounding context expects.
                let else_return = bare_return_stmt("", ctx, scope);
                let else_body = else_return.trim_start();
                return format!(
                    "{pad}let Ok({mut_kw}{rust_name}) = {fetch_call} else {{ {else_body} }};"
                );
            }

            let mut init_expr = emit_expr_owned(init, ctx, &init_scope);
            if !is_fetch
                && let Some(explicit) = ty.as_ref().filter(|t| !matches!(t, TypeIR::Any))
            {
                init_expr =
                    coerce_emitted_to_expected(init, init_expr, explicit, ctx, &init_scope);
            }

            if is_closure_mut {
                let ref_ty_ann =
                    if let Some(explicit) = ty.as_ref().filter(|t| !matches!(t, TypeIR::Any)) {
                        format!(": RefHandle<{}>", type_ir_to_rust_in_ctx(explicit, ctx))
                    } else {
                        String::new()
                    };
                scope.insert(
                    name.clone(),
                    BindingInfo {
                        rust_name: rust_name.clone(),
                        kind: VarKind::ClosureMutLocal,
                        ty: inferred_ty,
                        is_fetch_response: false,
                    },
                );
                return format!("{pad}let {rust_name}{ref_ty_ann} = RefHandle::new({init_expr});");
            }

            let ty_ann = if is_fetch {
                String::new()
            } else if let Some(explicit) = ty.as_ref().filter(|t| !matches!(t, TypeIR::Any)) {
                format!(": {}", type_ir_to_rust_in_ctx(explicit, ctx))
            } else if matches!(init, ExprIR::ArrayLit(items) if items.is_empty()) {
                ": Vec<serde_json::Value>".to_string()
            } else {
                String::new()
            };

            scope.insert(
                name.clone(),
                BindingInfo {
                    rust_name: rust_name.clone(),
                    kind: VarKind::Local,
                    ty: inferred_ty,
                    is_fetch_response: is_fetch,
                },
            );

            format!("{pad}let {mut_kw}{rust_name}{ty_ann} = {init_expr};")
        }
        StmtIR::Assign { target, op, value } => {
            emit_assign_stmt(target, *op, value, ctx, scope, depth)
        }
        StmtIR::Expr(expr) => format!("{pad}{};", emit_expr(expr, ctx, scope)),
        StmtIR::Return(opt) => match opt {
            None => bare_return_stmt(&pad, ctx, scope),
            Some(e) => {
                let ret_scope = scope.with_expected_type(scope.return_type.clone());
                let mut val = emit_expr_owned(e, ctx, &ret_scope);
                if let Some(ref rt) = scope.return_type {
                    val = coerce_emitted_to_expected(e, val, rt, ctx, &ret_scope);
                }
                if scope.in_try_block {
                    match scope.try_return_mode {
                        TryReturnMode::Value => format!("{pad}return Ok({val});"),
                        TryReturnMode::OptionValue => format!("{pad}return Ok(Some({val}));"),
                        TryReturnMode::Void | TryReturnMode::None => {
                            format!("{pad}let _ = {val};\n{pad}return Ok(());")
                        }
                    }
                } else {
                    format!("{pad}return {val};")
                }
            }
        },
        StmtIR::Throw(expr) => {
            let msg = emit_expr(expr, ctx, scope);
            if scope.in_try_block {
                format!("{pad}return Err(anyhow::anyhow!(\"{{}}\", {msg}));")
            } else {
                format!("{pad}/* uncaught throw: {} */", msg.replace("*/", "* /"))
            }
        }
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let mut then_scope = scope.child();
            let then_body = emit_stmts(consequent, ctx, &mut then_scope, mutables, depth + 1);
            if let Some(alt) = alternate {
                let mut else_scope = scope.child();
                let else_body = emit_stmts(alt, ctx, &mut else_scope, mutables, depth + 1);
                format!("{pad}if {cond} {{\n{then_body}\n{pad}}} else {{\n{else_body}\n{pad}}}")
            } else {
                format!("{pad}if {cond} {{\n{then_body}\n{pad}}}")
            }
        }
        StmtIR::While { test, body } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let mut loop_scope = scope.child();
            let inner_muts: HashSet<String> = mutables
                .union(&find_reassigned_locals(body))
                .cloned()
                .collect();
            let body_code = emit_stmts(body, ctx, &mut loop_scope, &inner_muts, depth + 1);
            format!("{pad}while {cond} {{\n{body_code}\n{pad}}}")
        }
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            let mut loop_scope = scope.child();
            let mut inner_muts: HashSet<String> = mutables.clone();
            if let Some(u) = update {
                inner_muts.extend(find_reassigned_locals(std::slice::from_ref(u.as_ref())));
            }
            inner_muts.extend(find_reassigned_locals(body));
            let mut lines = vec![format!("{pad}{{")];
            if let Some(init_stmt) = init {
                lines.push(emit_stmt(
                    init_stmt,
                    ctx,
                    &mut loop_scope,
                    &inner_muts,
                    depth + 1,
                ));
            }
            let cond = test
                .as_ref()
                .map(|t| emit_bool_expr(t, ctx, &loop_scope))
                .unwrap_or_else(|| "true".to_string());
            lines.push(format!("{}while {cond} {{", indent(depth + 1)));
            let body_code = emit_stmts(body, ctx, &mut loop_scope, &inner_muts, depth + 2);
            if !body_code.is_empty() {
                lines.push(body_code);
            }
            if let Some(up_stmt) = update {
                lines.push(emit_stmt(
                    up_stmt,
                    ctx,
                    &mut loop_scope,
                    &inner_muts,
                    depth + 2,
                ));
            }
            lines.push(format!("{}}}", indent(depth + 1)));
            lines.push(format!("{pad}}}"));
            lines.join("\n")
        }
        StmtIR::ForOf {
            binding,
            iterable,
            body,
        } => {
            let iter_code = emit_expr(iterable, ctx, scope);
            let bind_rust = var_ident(binding);
            let raw_iter_ty = infer_expr_type(iterable, ctx, scope)
                .map(|t| ctx.resolve_alias(&t).clone());
            let iter_ty = match &raw_iter_ty {
                Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(inner).clone()),
                other => other.clone(),
            };
            let is_entries = matches!(
                iterable,
                ExprIR::MethodCall { method, .. } if method == "entries"
            ) || matches!(
                iterable,
                ExprIR::Call { callee, .. } if matches!(callee.as_ref(), ExprIR::Ident(n) if n == "js_object_entries")
            ) || matches!(
                iterable,
                ExprIR::MethodCall { receiver, method, .. }
                    if method == "iter" && matches!(receiver.as_ref(), ExprIR::Call { callee, .. } if matches!(callee.as_ref(), ExprIR::Ident(n) if n == "js_object_entries"))
            );

            let mut is_pair_bind = false;
            let mut bind_init = format!("__{bind_rust}.clone()");
            let (iter_expr, elem_ty) = if matches!(
                iter_ty.as_ref(),
                Some(TypeIR::JsonValue | TypeIR::Any)
            ) {
                (
                    format!("js_iter(&{iter_code}).iter()"),
                    Some(TypeIR::JsonValue),
                )
            } else if let Some(map_kv) = iter_ty
                .as_ref()
                .and_then(|t| map_key_val_ty(t, ctx))
            {
                // Iterating a Map directly yields `(key, value)` pairs in JS.
                is_pair_bind = true;
                (
                    format!("{iter_code}.iter()"),
                    Some(TypeIR::Tuple(vec![map_kv.0, map_kv.1])),
                )
            } else if iter_ty.as_ref().is_some_and(is_js_set_ty) {
                let set_elem = match &iter_ty {
                    Some(TypeIR::Named(n)) if n.contains("String") => Some(TypeIR::String),
                    Some(TypeIR::Named(n)) if n.contains("f64") => Some(TypeIR::Number),
                    _ => None,
                };
                (format!("{iter_code}.0.iter()"), set_elem)
            } else if matches!(
                iter_ty.as_ref(),
                Some(TypeIR::Named(n)) if matches!(n.as_str(), "Float32Array" | "Uint8Array" | "Float64Array")
            ) {
                (format!("{iter_code}.0.iter()"), Some(TypeIR::Number))
            } else if matches!(iter_ty.as_ref(), Some(TypeIR::String)) {
                bind_init = format!("__{bind_rust}.to_string()");
                (format!("{iter_code}.chars()"), Some(TypeIR::String))
            } else if let Some(TypeIR::Array(inner)) = &iter_ty {
                (format!("{iter_code}.iter()"), Some(inner.as_ref().clone()))
            } else {
                let fallback = if is_entries {
                    Some(TypeIR::Tuple(vec![TypeIR::String, TypeIR::JsonValue]))
                } else {
                    None
                };
                (format!("{iter_code}.iter()"), fallback)
            };

            // `map.keys()` / `map.values()` already return Rust iterators (`hash_map::Keys` / `Values`).
            let (iter_expr, elem_ty) =
                if let ExprIR::MethodCall {
                    receiver: src,
                    method: src_method,
                    ..
                } = iterable
                    && matches!(src_method.as_str(), "keys" | "values")
                    && !matches!(
                        iter_ty.as_ref(),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    )
                    && let Some((k_ty, v_ty)) = map_key_val_ty_of_expr(src, ctx, scope)
                {
                    if src_method == "keys" {
                        (iter_code.clone(), Some(k_ty))
                    } else {
                        (iter_code.clone(), Some(v_ty))
                    }
                } else {
                    (iter_expr, elem_ty)
                };

            if is_pair_bind {
                bind_init = format!("(__{bind_rust}.0.clone(), __{bind_rust}.1.clone())");
            }

            let mut loop_scope = scope.child();
            loop_scope.insert(
                binding.clone(),
                BindingInfo {
                    rust_name: bind_rust.clone(),
                    kind: VarKind::Local,
                    ty: elem_ty,
                    is_fetch_response: false,
                },
            );
            let inner_muts: HashSet<String> = mutables
                .union(&find_reassigned_locals(body))
                .cloned()
                .collect();
            let mut_kw = if inner_muts.contains(binding) || inner_muts.contains(&bind_rust) {
                "mut "
            } else {
                ""
            };
            let body_code = emit_stmts(body, ctx, &mut loop_scope, &inner_muts, depth + 1);
            format!(
                "{pad}for __{bind_rust} in {iter_expr} {{\n{}let {mut_kw}{bind_rust} = {bind_init};\n{body_code}\n{pad}}}",
                indent(depth + 1)
            )
        }
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            let is_str = is_string_expr(discriminant, ctx, scope)
                || cases
                    .iter()
                    .any(|c| matches!(&c.test, Some(ExprIR::StringLit(_))));
            let disc = if is_str {
                emit_expr_as_str(discriminant, ctx, scope)
            } else {
                emit_expr(discriminant, ctx, scope)
            };
            let mut lines = vec![format!("{pad}match {disc} {{")];
            let mut has_default = false;
            for case in cases {
                let pat = match &case.test {
                    None => {
                        has_default = true;
                        "_".to_string()
                    }
                    Some(ExprIR::StringLit(s)) if is_str => {
                        format!("\"{}\"", escape_rust_string(s))
                    }
                    Some(ExprIR::BoolLit(b)) => b.to_string(),
                    Some(other) => {
                        let test_expr = if is_str {
                            emit_expr_as_str(other, ctx, scope)
                        } else {
                            emit_expr(other, ctx, scope)
                        };
                        format!("__sw if __sw == {test_expr}")
                    }
                };
                let stripped_body: &[StmtIR] = match case.body.split_last() {
                    Some((StmtIR::Break, rest)) => rest,
                    _ => &case.body,
                };
                let mut case_scope = scope.child();
                case_scope.in_switch_arm = true;
                let body_code =
                    emit_stmts(stripped_body, ctx, &mut case_scope, mutables, depth + 2);
                if body_code.is_empty() {
                    lines.push(format!("{}{pat} => {{}}", indent(depth + 1)));
                } else {
                    lines.push(format!(
                        "{}{pat} => {{\n{body_code}\n{}}}",
                        indent(depth + 1),
                        indent(depth + 1)
                    ));
                }
            }
            if !has_default {
                lines.push(format!("{}_ => {{}}", indent(depth + 1)));
            }
            lines.push(format!("{pad}}}"));
            lines.join("\n")
        }
        StmtIR::Break => {
            if scope.in_switch_arm {
                format!("{pad}/* break */")
            } else {
                format!("{pad}break;")
            }
        }
        StmtIR::Continue => format!("{pad}continue;"),
        StmtIR::TryCatch {
            try_body,
            catch_param,
            catch_body,
            finally_body,
        } => {
            let use_async = scope.in_async || stmts_contain_await(try_body);
            let has_value_return = stmts_contain_value_return(try_body);
            let ret_type = scope
                .return_type
                .as_ref()
                .filter(|t| !matches!(t, TypeIR::Void | TypeIR::Null));
            let always_returns = stmts_always_return(try_body);

            let (try_mode, result_inner_ty, trailing_ok) =
                if has_value_return && let Some(rt) = ret_type {
                    let rust_rt = type_ir_to_rust_in_ctx(rt, ctx);
                    if always_returns {
                        (TryReturnMode::Value, rust_rt, None)
                    } else {
                        (
                            TryReturnMode::OptionValue,
                            format!("Option<{rust_rt}>"),
                            Some("Ok(None)"),
                        )
                    }
                } else {
                    (TryReturnMode::Void, "()".to_string(), Some("Ok(())"))
                };

            let mut try_scope = scope.child();
            try_scope.in_try_block = true;
            try_scope.try_return_mode = try_mode;
            try_scope.in_async = try_scope.in_async || use_async;
            let inner_muts = find_reassigned_locals(try_body);
            let try_code = emit_stmts(try_body, ctx, &mut try_scope, &inner_muts, depth + 1);

            let mut catch_scope = scope.child();
            let mut catch_lines = Vec::new();
            if let Some(param) = catch_param {
                let p_rust = var_ident(param);
                catch_scope.insert(
                    param.clone(),
                    BindingInfo {
                        rust_name: p_rust.clone(),
                        kind: VarKind::JsError,
                        ty: Some(TypeIR::Named("JsError".to_string())),
                        is_fetch_response: false,
                    },
                );
                catch_lines.push(format!(
                    "{}let {p_rust} = JsError {{ message: __err.to_string() }};",
                    indent(depth + 1)
                ));
            }
            let catch_muts = find_reassigned_locals(catch_body);
            let rendered_catch =
                emit_stmts(catch_body, ctx, &mut catch_scope, &catch_muts, depth + 1);
            if !rendered_catch.is_empty() {
                catch_lines.push(rendered_catch);
            }
            let catch_code = catch_lines.join("\n");

            let finally_code = if finally_body.is_empty() {
                String::new()
            } else {
                let mut fin_scope = scope.child();
                fin_scope.in_try_block = false;
                fin_scope.try_return_mode = TryReturnMode::None;
                let fin_muts = find_reassigned_locals(finally_body);
                emit_stmts(finally_body, ctx, &mut fin_scope, &fin_muts, depth)
            };

            let tail_line = trailing_ok
                .map(|ok| format!("\n{}{ok}", indent(depth + 1)))
                .unwrap_or_default();

            // `async { .. }.await` is only legal inside an `async` fn/block (E0728). When this
            // try/catch sits in a synchronous closure (e.g. a `Callback::new(move |..| { .. })`
            // handler whose body awaits), run the whole construct as a spawned task instead —
            // matching JS fire-and-forget async-callback semantics.
            let spawn_wrap = use_async && !scope.in_async;

            let try_decl = if use_async {
                format!(
                    "{pad}let __try_res: anyhow::Result<{result_inner_ty}> = async {{\n{try_code}{tail_line}\n{pad}}}.await;"
                )
            } else {
                format!(
                    "{pad}let __try_res: anyhow::Result<{result_inner_ty}> = (|| -> anyhow::Result<{result_inner_ty}> {{\n{try_code}{tail_line}\n{pad}}})();"
                )
            };

            let handle_res = match try_mode {
                TryReturnMode::Value => {
                    let err_body = if catch_code.is_empty() {
                        format!("{}return Default::default();", indent(depth + 1))
                    } else if !stmts_always_return(catch_body) {
                        format!(
                            "{catch_code}\n{}return Default::default();",
                            indent(depth + 1)
                        )
                    } else {
                        catch_code
                    };
                    format!(
                        "{pad}match __try_res {{\n{}Ok(__ret) => return __ret,\n{}Err(__err) => {{\n{err_body}\n{}}}\n{pad}}}",
                        indent(depth + 1),
                        indent(depth + 1),
                        indent(depth + 1),
                    )
                }
                TryReturnMode::OptionValue => {
                    format!(
                        "{pad}match __try_res {{\n{}Ok(Some(__ret)) => return __ret,\n{}Ok(None) => {{}}\n{}Err(__err) => {{\n{catch_code}\n{}}}\n{pad}}}",
                        indent(depth + 1),
                        indent(depth + 1),
                        indent(depth + 1),
                        indent(depth + 1),
                    )
                }
                TryReturnMode::Void | TryReturnMode::None => {
                    format!("{pad}if let Err(__err) = __try_res {{\n{catch_code}\n{pad}}}")
                }
            };

            if spawn_wrap {
                // `handle_res` (and any `finally`) belong inside the spawned task so their
                // `return`s exit the task, not the surrounding sync closure.
                let inner = if finally_code.is_empty() {
                    format!("\n{handle_res}")
                } else {
                    format!("\n{finally_code}\n{handle_res}")
                };
                return format!(
                    "{pad}spawn_async(async move {{\n{}let __try_res: anyhow::Result<{result_inner_ty}> = async {{\n{try_code}{tail_line}\n{}}}.await;{inner}\n{pad}}});",
                    indent(depth + 1),
                    indent(depth + 1),
                );
            }
            if finally_code.is_empty() {
                format!("{try_decl}\n{handle_res}")
            } else {
                format!("{try_decl}\n{finally_code}\n{handle_res}")
            }
        }
        StmtIR::PreventDefault => format!("{pad}/* preventDefault handled by native runtime */"),
        StmtIR::NativeRust(code) => indent_block(code, depth),
    }
}

fn emit_assign_stmt(
    target: &ExprIR,
    op: AssignOp,
    value: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    emit_assign_stmt_with_rhs(target, op, value, value, ctx, scope, depth)
}

#[allow(clippy::too_many_arguments)]
fn emit_map_entry_assign(
    map_code: &str,
    key: &str,
    v_ty: &TypeIR,
    op: AssignOp,
    _orig_value: &ExprIR,
    rhs_value: &ExprIR,
    is_override_rhs: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
    pad: &str,
) -> String {
    match op {
        AssignOp::AddAssign
        | AssignOp::SubAssign
        | AssignOp::MulAssign
        | AssignOp::DivAssign
        | AssignOp::ModAssign => {
            let sym = match op {
                AssignOp::AddAssign => "+",
                AssignOp::SubAssign => "-",
                AssignOp::MulAssign => "*",
                AssignOp::DivAssign => "/",
                _ => "%",
            };
            let rhs_num = emit_num_operand(rhs_value, ctx, scope);
            if is_json_type(v_ty, ctx) {
                format!(
                    "{pad}{{ let __k = {key}; let __cur = {map_code}.get(&__k).map(|__v| js_as_f64(__v)).unwrap_or(0.0_f64); {map_code}.insert(__k, serde_json::Value::from(__cur {sym} {rhs_num})); }}"
                )
            } else {
                format!(
                    "{pad}{{ let __k = {key}; let __e = {map_code}.entry(__k).or_insert(0.0_f64); *__e {sym}= {rhs_num}; }}"
                )
            }
        }
        _ => {
            let val_scope = scope.with_expected_type(Some(v_ty.clone()));
            let val_raw = emit_expr_owned(rhs_value, ctx, &val_scope);
            let v_coerced = if !is_override_rhs && !matches!(ctx.resolve_alias(v_ty), TypeIR::Any) {
                coerce_emitted_to_expected(rhs_value, val_raw, v_ty, ctx, &val_scope)
            } else {
                val_raw
            };
            format!("{pad}{map_code}.insert({key}, {v_coerced});")
        }
    }
}

fn emit_assign_stmt_with_rhs(
    target: &ExprIR,
    op: AssignOp,
    orig_value: &ExprIR,
    rhs_value: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let is_override_rhs = !std::ptr::eq(orig_value, rhs_value);
    if let ExprIR::Ident(name) = target
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::ClosureMutLocal
    {
        let ref_scope = scope.with_expected_type(binding.ty.clone());
        let raw_val = emit_expr_owned(rhs_value, ctx, &ref_scope);
        let val = if !is_override_rhs && let Some(ref bt) = binding.ty {
            coerce_emitted_to_expected(orig_value, raw_val, bt, ctx, &ref_scope)
        } else {
            raw_val
        };
        let num_val = if !is_override_rhs {
            coerce_emitted_to_expected(orig_value, val.clone(), &TypeIR::Number, ctx, &ref_scope)
        } else {
            val.clone()
        };
        return match op {
            AssignOp::Assign => format!("{pad}{}.set({val});", binding.rust_name),
            AssignOp::AddAssign => {
                format!("{pad}{}.update(|v| *v += {num_val});", binding.rust_name)
            }
            AssignOp::SubAssign => {
                format!("{pad}{}.update(|v| *v -= {num_val});", binding.rust_name)
            }
            AssignOp::MulAssign => {
                format!("{pad}{}.update(|v| *v *= {num_val});", binding.rust_name)
            }
            AssignOp::DivAssign => {
                format!("{pad}{}.update(|v| *v /= {num_val});", binding.rust_name)
            }
            AssignOp::ModAssign => {
                format!("{pad}{}.update(|v| *v %= {num_val});", binding.rust_name)
            }
            _ => format!("{pad}{}.set({val});", binding.rust_name),
        };
    }
    if let ExprIR::Member { object, property } = target
        && property == "current"
        && is_ref_handle_expr(object, ctx, scope)
    {
        let (ref_code, ref_ty) = if let ExprIR::Ident(name) = object.as_ref()
            && let Some(binding) = scope.get(name)
            && binding.kind == VarKind::Ref
        {
            (binding.rust_name.clone(), binding.ty.clone())
        } else {
            let inner = infer_expr_type(object, ctx, scope)
                .as_ref()
                .map(|t| ref_handle_inner_ir_type(ctx, t));
            (emit_expr(object, ctx, scope), inner)
        };
        let ref_scope = scope.with_expected_type(ref_ty.clone());
        let raw_val = emit_expr_owned(rhs_value, ctx, &ref_scope);
        let val = if !is_override_rhs {
            if let Some(ref bt) = ref_ty {
                coerce_emitted_to_expected(orig_value, raw_val, bt, ctx, &ref_scope)
            } else {
                raw_val
            }
        } else {
            raw_val
        };
        let num_val = if !is_override_rhs {
            coerce_emitted_to_expected(orig_value, val.clone(), &TypeIR::Number, ctx, &ref_scope)
        } else {
            val.clone()
        };
        return match op {
            AssignOp::Assign => format!("{pad}{ref_code}.set({val});"),
            AssignOp::AddAssign => format!("{pad}{ref_code}.update(|v| *v += {num_val});"),
            AssignOp::SubAssign => format!("{pad}{ref_code}.update(|v| *v -= {num_val});"),
            AssignOp::MulAssign => format!("{pad}{ref_code}.update(|v| *v *= {num_val});"),
            AssignOp::DivAssign => format!("{pad}{ref_code}.update(|v| *v /= {num_val});"),
            AssignOp::ModAssign => format!("{pad}{ref_code}.update(|v| *v %= {num_val});"),
            AssignOp::BitAndAssign => {
                format!("{pad}{ref_code}.update(|v| *v = (*v as i64 & {val} as i64) as f64);")
            }
            AssignOp::BitOrAssign => {
                format!("{pad}{ref_code}.update(|v| *v = (*v as i64 | {val} as i64) as f64);")
            }
            AssignOp::BitXorAssign => {
                format!("{pad}{ref_code}.update(|v| *v = (*v as i64 ^ {val} as i64) as f64);")
            }
            AssignOp::ShlAssign | AssignOp::ShrAssign | AssignOp::UShrAssign => {
                format!("{pad}{ref_code}.update(|v| *v = {val});")
            }
            AssignOp::NullishAssign => {
                format!("{pad}{ref_code}.update(|v| if v.is_none() {{ *v = Some({val}); }});")
            }
            AssignOp::OrAssign | AssignOp::AndAssign => {
                format!("{pad}/* compound logical assignment on ref */")
            }
        };
    }
    if matches!(target, ExprIR::Member { .. } | ExprIR::Index { .. })
        && let Some(upd) = emit_ref_current_update(
            target,
            op,
            orig_value,
            rhs_value,
            is_override_rhs,
            &pad,
            ctx,
            scope,
        )
    {
        return upd;
    }
    if matches!(target, ExprIR::Member { .. } | ExprIR::Index { .. })
        && let Some(root_name) = expr_root_ident(target)
        && let Some(binding) = scope.get(root_name)
        && binding.kind == VarKind::ClosureMutLocal
        && let Some(place) = emit_place_under_base(target, "__cl", ctx, scope)
    {
        let target_ty = infer_expr_type(target, ctx, scope);
        let assign_scope = scope.with_expected_type(target_ty.clone());
        let mut val_code = emit_expr_owned(rhs_value, ctx, &assign_scope);
        if !is_override_rhs
            && op == AssignOp::Assign
            && matches!(target_ty, Some(TypeIR::Option(_)))
            && !is_option_expr(orig_value, ctx, scope)
            && !matches!(orig_value, ExprIR::NullLit)
            && !val_code.starts_with("Some(")
            && val_code != "None"
        {
            val_code = format!("Some({val_code})");
        }
        let op_str = match op {
            AssignOp::Assign => "=",
            AssignOp::AddAssign => "+=",
            AssignOp::SubAssign => "-=",
            AssignOp::MulAssign => "*=",
            AssignOp::DivAssign => "/=",
            AssignOp::ModAssign => "%=",
            _ => "=",
        };
        return format!(
            "{pad}{}.update(|__cl| {{ {place} {op_str} {val_code}; }});",
            binding.rust_name
        );
    }
    // `this.field = val` / `this.field += val` inside class methods (own or inherited)
    if let ExprIR::Member { object, property } = target
        && matches!(object.as_ref(), ExprIR::Ident(n) if n == "this")
        && let Some(cls_name) = &scope.in_class
    {
        let field_hit = ctx.lookup_class_field_with_depth(cls_name, property);
        let (field_info, depth_hops) = match field_hit {
            Some((f, d)) => (Some(f), d),
            None => (None, 0),
        };
        let rust_field = field_info
            .map(|f| f.rust_name.clone())
            .unwrap_or_else(|| var_ident(property));
        let expected_ft = field_info.map(|f| {
            if f.optional && !is_option_type(&f.ty, ctx) {
                TypeIR::Option(Box::new(f.ty.clone()))
            } else {
                f.ty.clone()
            }
        });
        let fscope = scope.with_expected_type(expected_ft.clone());
        let raw_val = emit_expr_owned(rhs_value, ctx, &fscope);
        let val = if !is_override_rhs && let Some(ref ft) = expected_ft {
            if op == AssignOp::Assign {
                coerce_emitted_to_expected(orig_value, raw_val, ft, ctx, &fscope)
            } else if matches!(
                op,
                AssignOp::AddAssign
                    | AssignOp::SubAssign
                    | AssignOp::MulAssign
                    | AssignOp::DivAssign
                    | AssignOp::ModAssign
            ) {
                coerce_emitted_to_expected(orig_value, raw_val, &TypeIR::Number, ctx, &fscope)
            } else {
                raw_val
            }
        } else {
            raw_val
        };
        let op_str = match op {
            AssignOp::AddAssign => "+=",
            AssignOp::SubAssign => "-=",
            AssignOp::MulAssign => "*=",
            AssignOp::DivAssign => "/=",
            AssignOp::ModAssign => "%=",
            _ => "=",
        };
        let self_id = scope.self_ident();
        let (setup, guard_expr, _) =
            emit_class_field_chain_guard(self_id, cls_name, depth_hops, ctx);
        if setup.is_empty() {
            return format!("{pad}{guard_expr}.{rust_field} {op_str} {val};");
        }
        return format!(
            "{pad}{{ {} {guard_expr}.{rust_field} {op_str} {val}; }}",
            setup.join(" ")
        );
    }

    if let ExprIR::Ident(name) = target
        && scope.get(name).is_none()
    {
        if let Some(cell_name) = ctx.mutable_consts.get(name) {
            let target_ty = ctx
                .constants
                .get(name)
                .and_then(|(_, t)| t.clone())
                .or_else(|| infer_expr_type(target, ctx, scope));
            let assign_scope = scope.with_expected_type(target_ty.clone());
            let mut val_code = emit_expr_owned(rhs_value, ctx, &assign_scope);
            let is_opt = matches!(target_ty, Some(TypeIR::Option(_)));
            if !is_override_rhs
                && op == AssignOp::Assign
                && is_opt
                && !is_option_expr(orig_value, ctx, scope)
                && !matches!(orig_value, ExprIR::NullLit)
                && !val_code.starts_with("Some(")
                && val_code != "None"
            {
                val_code = format!("Some({val_code})");
            }
            let const_fn = ctx
                .const_call_path(name)
                .map(str::to_string)
                .unwrap_or_else(|| const_fn_name(name));
            return match op {
                AssignOp::Assign => format!("{pad}set_{const_fn}({val_code});"),
                AssignOp::AddAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g += __val; }}); }}"
                ),
                AssignOp::SubAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g -= __val; }}); }}"
                ),
                AssignOp::MulAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g *= __val; }}); }}"
                ),
                AssignOp::DivAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g /= __val; }}); }}"
                ),
                AssignOp::ModAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g %= __val; }}); }}"
                ),
                AssignOp::BitAndAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = ((*__g as i64) & (__val as i64)) as f64; }}); }}"
                ),
                AssignOp::BitOrAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = ((*__g as i64) | (__val as i64)) as f64; }}); }}"
                ),
                AssignOp::BitXorAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = ((*__g as i64) ^ (__val as i64)) as f64; }}); }}"
                ),
                AssignOp::ShlAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = (((*__g as i64) << ((__val as u32) & 31)) as f64); }}); }}"
                ),
                AssignOp::ShrAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = (((*__g as i64) >> ((__val as u32) & 31)) as f64); }}); }}"
                ),
                AssignOp::UShrAssign => format!(
                    "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); *__g = (((*__g as u32) >> ((__val as u32) & 31)) as f64); }}); }}"
                ),
                AssignOp::NullishAssign => {
                    if is_opt {
                        format!(
                            "{pad}{{ let __val = {val_code}; {cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); if __g.is_none() {{ *__g = Some(__val); }} }}); }}"
                        )
                    } else {
                        format!("{pad}/* nullish assign on non-Option `{const_fn}` */")
                    }
                }
                AssignOp::OrAssign => {
                    let cond = emit_bool_expr(target, ctx, scope);
                    format!(
                        "{pad}{{ let __cond = {cond}; if !(__cond) {{ set_{const_fn}({val_code}); }} }}"
                    )
                }
                AssignOp::AndAssign => {
                    let cond = emit_bool_expr(target, ctx, scope);
                    format!(
                        "{pad}{{ let __cond = {cond}; if __cond {{ set_{const_fn}({val_code}); }} }}"
                    )
                }
            };
        }
        if ctx.const_call_path(name).is_some() {
            let val_code = emit_expr_owned(rhs_value, ctx, scope);
            return format!("{pad}{{ let _ = {val_code}; }}");
        }
    }
    if matches!(target, ExprIR::Member { .. } | ExprIR::Index { .. })
        && let Some(root_name) = expr_root_ident(target)
        && scope.get(root_name).is_none()
    {
        if let Some(cell_name) = ctx.mutable_consts.get(root_name) {
            return emit_rooted_assign(
                target,
                op,
                orig_value,
                rhs_value,
                is_override_rhs,
                RootMutTarget::Cell(cell_name),
                ctx,
                scope,
                &pad,
            );
        }
        if let Some(root_expr) = browser_global_or_const_expr(root_name, ctx) {
            return emit_rooted_assign(
                target,
                op,
                orig_value,
                rhs_value,
                is_override_rhs,
                RootMutTarget::TempRoot(&root_expr),
                ctx,
                scope,
                &pad,
            );
        }
    }

    // `map.prop = val` or `map[key] = val` / `map[key] += val` on `HashMap<K, V>`
    if let ExprIR::Member { object, property } = target
        && let Some(TypeIR::Map(k_ty, v_ty)) =
            infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone())
    {
        let map_code = emit_place_expr(object, ctx, scope);
        let prop_lit = ExprIR::StringLit(property.clone());
        let key = if matches!(ctx.resolve_alias(&k_ty), TypeIR::Number) {
            emit_map_key(&prop_lit, &k_ty, ctx, scope)
        } else {
            format!("\"{}\".to_string()", escape_rust_string(property))
        };
        return emit_map_entry_assign(
            &map_code, &key, &v_ty, op, orig_value, rhs_value, is_override_rhs, ctx, scope, &pad,
        );
    }
    if let ExprIR::Index { object, index } = target {
        if let ExprIR::Ident(name) = object.as_ref()
            && scope.get(name).is_none()
            && let Some(const_fn) = ctx.const_call_path(name)
        {
            let idx = emit_num_operand(index, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            let op_str = match op {
                AssignOp::Assign => "=",
                AssignOp::AddAssign => "+=",
                AssignOp::SubAssign => "-=",
                AssignOp::MulAssign => "*=",
                AssignOp::DivAssign => "/=",
                AssignOp::ModAssign => "%=",
                _ => "=",
            };
            return format!(
                "{pad}{{ let mut __arr = {const_fn}(); __arr[{idx} as usize] {op_str} {val}; }}"
            );
        }
        let obj_ty = infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        if let Some(TypeIR::Map(ref k_ty, ref v_ty)) = obj_ty {
            let map_code = emit_place_expr(object, ctx, scope);
            let key = emit_map_key(index, k_ty, ctx, scope);
            return emit_map_entry_assign(
                &map_code, &key, v_ty, op, orig_value, rhs_value, is_override_rhs, ctx, scope, &pad,
            );
        }
        if matches!(obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            let obj_code = emit_place_expr(object, ctx, scope);
            let key = emit_expr_as_str(index, ctx, scope);
            let val_raw = emit_expr_owned(rhs_value, ctx, scope);
            let val2 =
                coerce_emitted_to_expected(rhs_value, val_raw, &TypeIR::JsonValue, ctx, scope);
            if op == AssignOp::Assign {
                return format!(
                    "{pad}if let Some(__obj) = {obj_code}.as_object_mut() {{ __obj.insert({key}.to_string(), {val2}); }}"
                );
            }
            let rhs_num = emit_num_operand(rhs_value, ctx, scope);
            let sym = match op {
                AssignOp::AddAssign => "+",
                AssignOp::SubAssign => "-",
                AssignOp::MulAssign => "*",
                AssignOp::DivAssign => "/",
                _ => "+",
            };
            return format!(
                "{pad}if let Some(__obj) = {obj_code}.as_object_mut() {{ let __k = {key}.to_string(); let __cur = __obj.get(&__k).map(|__v| js_as_f64(__v)).unwrap_or(0.0_f64); __obj.insert(__k, serde_json::Value::from(__cur {sym} {rhs_num})); }}"
            );
        }
    }
    if let ExprIR::Member { object, property } = target
        && matches!(
            infer_expr_type(object, ctx, scope),
            Some(TypeIR::JsonValue | TypeIR::Any)
        )
    {
        let obj_code = emit_place_expr(object, ctx, scope);
        let val_raw = emit_expr_owned(rhs_value, ctx, scope);
        let val = coerce_emitted_to_expected(rhs_value, val_raw, &TypeIR::JsonValue, ctx, scope);
        if op == AssignOp::Assign {
            return format!(
                "{pad}if let Some(__obj) = {obj_code}.as_object_mut() {{ __obj.insert(\"{}\".to_string(), {val}); }}",
                escape_rust_string(property)
            );
        }
        let rhs_num = emit_num_operand(rhs_value, ctx, scope);
        let sym = match op {
            AssignOp::AddAssign => "+",
            AssignOp::SubAssign => "-",
            AssignOp::MulAssign => "*",
            AssignOp::DivAssign => "/",
            _ => "+",
        };
        return format!(
            "{pad}if let Some(__obj) = {obj_code}.as_object_mut() {{ let __k = \"{}\".to_string(); let __cur = __obj.get(&__k).map(|__v| js_as_f64(__v)).unwrap_or(0.0_f64); __obj.insert(__k, serde_json::Value::from(__cur {sym} {rhs_num})); }}",
            escape_rust_string(property)
        );
    }

    // Bitwise compound assignments on `f64` numbers (`<<=`, `>>=`, `>>>=`, `^=`, `&=`, `|=`).
    if matches!(
        op,
        AssignOp::BitAndAssign
            | AssignOp::BitOrAssign
            | AssignOp::BitXorAssign
            | AssignOp::ShlAssign
            | AssignOp::ShrAssign
            | AssignOp::UShrAssign
    ) {
        let place = emit_place_expr(target, ctx, scope);
        let val = emit_expr(rhs_value, ctx, scope);
        let rhs = match op {
            AssignOp::BitAndAssign => format!("(({place} as i64 & {val} as i64) as f64)"),
            AssignOp::BitOrAssign => format!("(({place} as i64 | {val} as i64) as f64)"),
            AssignOp::BitXorAssign => format!("(({place} as i64 ^ {val} as i64) as f64)"),
            AssignOp::ShlAssign => {
                format!("((({place} as i64) << (({val} as u32) & 31)) as f64)")
            }
            AssignOp::ShrAssign => {
                format!("((({place} as i64) >> (({val} as u32) & 31)) as f64)")
            }
            AssignOp::UShrAssign => {
                format!("((({place} as u32) >> (({val} as u32) & 31)) as f64)")
            }
            _ => unreachable!(),
        };
        return format!("{pad}{place} = {rhs};");
    }

    match op {
        AssignOp::NullishAssign => {
            let place = emit_place_expr(target, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            if is_option_expr(target, ctx, scope) {
                return format!("{pad}if {place}.is_none() {{ {place} = Some({val}); }}");
            }
            return format!("{pad}/* nullish assign on non-Option `{place}` */");
        }
        AssignOp::OrAssign => {
            let place = emit_place_expr(target, ctx, scope);
            let cond = emit_bool_expr(target, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            return format!("{pad}if !({cond}) {{ {place} = {val}; }}");
        }
        AssignOp::AndAssign => {
            let place = emit_place_expr(target, ctx, scope);
            let cond = emit_bool_expr(target, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            return format!("{pad}if {cond} {{ {place} = {val}; }}");
        }
        _ => {}
    }
    let target_ty = infer_expr_type(target, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let place = emit_place_expr(target, ctx, scope);
    if !is_override_rhs
        && target_ty.as_ref().is_some_and(|t| is_json_type(t, ctx))
        && matches!(
            op,
            AssignOp::AddAssign
                | AssignOp::SubAssign
                | AssignOp::MulAssign
                | AssignOp::DivAssign
                | AssignOp::ModAssign
        )
    {
        let sym = match op {
            AssignOp::AddAssign => "+",
            AssignOp::SubAssign => "-",
            AssignOp::MulAssign => "*",
            AssignOp::DivAssign => "/",
            _ => "%",
        };
        let rhs_num = emit_num_operand(rhs_value, ctx, scope);
        return format!(
            "{pad}{{ let __cur = {place}.clone(); {place} = serde_json::Value::from(js_as_f64(&__cur) {sym} {rhs_num}); }}"
        );
    }
    let op_str = match op {
        AssignOp::Assign => "=",
        AssignOp::AddAssign => "+=",
        AssignOp::SubAssign => "-=",
        AssignOp::MulAssign => "*=",
        AssignOp::DivAssign => "/=",
        AssignOp::ModAssign => "%=",
        _ => "=",
    };
    let assign_scope = scope.with_expected_type(target_ty.clone());
    let (cb_params_opt, cb_ret_opt) = match &target_ty {
        Some(TypeIR::Callback { params, ret }) => (Some(params.as_slice()), Some(ret.as_ref())),
        Some(TypeIR::Option(inner)) => match ctx.resolve_alias(inner) {
            TypeIR::Callback { params, ret } => (Some(params.as_slice()), Some(ret.as_ref())),
            _ => (None, None),
        },
        _ => (None, None),
    };
    let mut val_code = if !is_override_rhs
        && let Some(cb_params) = cb_params_opt
        && matches!(orig_value, ExprIR::ArrowFn { .. })
    {
        emit_callback_wrapper_for_arrow(orig_value, cb_params, cb_ret_opt, ctx, &assign_scope)
    } else {
        emit_expr_owned(rhs_value, ctx, &assign_scope)
    };
    if !is_override_rhs && let Some(ref tt) = target_ty {
        if op == AssignOp::Assign {
            val_code = coerce_emitted_to_expected(orig_value, val_code, tt, ctx, &assign_scope);
        } else if matches!(
            op,
            AssignOp::AddAssign
                | AssignOp::SubAssign
                | AssignOp::MulAssign
                | AssignOp::DivAssign
                | AssignOp::ModAssign
        ) {
            val_code =
                coerce_emitted_to_expected(orig_value, val_code, &TypeIR::Number, ctx, &assign_scope);
        }
    }
    format!("{pad}{place} {op_str} {val_code};")
}

enum RootMutTarget<'a> {
    Cell(&'a str),
    TempRoot(&'a str),
}

fn browser_global_expr(name: &str) -> Option<&'static str> {
    match name {
        "document" => Some("js_document()"),
        "window" | "globalThis" => Some("js_window()"),
        "location" => Some("js_location()"),
        "navigator" => Some("js_navigator()"),
        _ => None,
    }
}

fn browser_global_or_const_expr(name: &str, ctx: &CodegenCtx) -> Option<String> {
    browser_global_expr(name)
        .map(str::to_string)
        .or_else(|| ctx.const_call_path(name).map(|cf| format!("{cf}()")))
}

fn expr_root_ident(expr: &ExprIR) -> Option<&str> {
    match expr {
        ExprIR::Ident(name) => Some(name.as_str()),
        ExprIR::Member { object, .. }
        | ExprIR::Index { object, .. }
        | ExprIR::OptionalChain { object, .. } => expr_root_ident(object),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_rooted_assign(
    target: &ExprIR,
    op: AssignOp,
    orig_value: &ExprIR,
    rhs_value: &ExprIR,
    is_override_rhs: bool,
    root_target: RootMutTarget<'_>,
    ctx: &CodegenCtx,
    scope: &Scope,
    pad: &str,
) -> String {
    let root_code = match root_target {
        RootMutTarget::Cell(_) => "(*__g)",
        RootMutTarget::TempRoot(_) => "__root",
    };
    let wrap = |setup: String, body: String| -> String {
        let setup_sp = if setup.is_empty() {
            String::new()
        } else {
            format!("{setup} ")
        };
        match root_target {
            RootMutTarget::Cell(cell_name) => {
                format!("{pad}{{ {setup_sp}{cell_name}.with(|__c| {{ let mut __g = __c.borrow_mut(); {body} }}); }}")
            }
            RootMutTarget::TempRoot(root_expr) => {
                format!("{pad}{{ let mut __root = {root_expr}; {setup_sp}{body} }}")
            }
        }
    };
    if let ExprIR::Member { object, property } = target {
        let obj_ty = infer_expr_type(object, ctx, scope);
        if matches!(obj_ty, Some(TypeIR::Map(_, _))) {
            let map_code = emit_place_with_root(object, root_code, ctx, scope);
            let key = format!("\"{}\".to_string()", escape_rust_string(property));
            let val = emit_expr_owned(rhs_value, ctx, scope);
            let body = match op {
                AssignOp::AddAssign => format!("*{map_code}.entry({key}).or_default() += __val;"),
                AssignOp::SubAssign => format!("*{map_code}.entry({key}).or_default() -= __val;"),
                _ => format!("{map_code}.insert({key}, __val);"),
            };
            return wrap(format!("let __val = {val};"), body);
        }
        if matches!(obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            let obj_code = emit_place_with_root(object, root_code, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            let key_lit = escape_rust_string(property);
            return wrap(
                format!(
                    "let __val = serde_json::to_value({val}).unwrap_or(serde_json::Value::Null);"
                ),
                format!(
                    "if let Some(__obj) = {obj_code}.as_object_mut() {{ __obj.insert(\"{key_lit}\".to_string(), __val); }}"
                ),
            );
        }
    }
    if let ExprIR::Index { object, index } = target {
        let obj_ty = infer_expr_type(object, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
        if let Some(TypeIR::Map(ref k_ty, _)) = obj_ty {
            let map_code = emit_place_with_root(object, root_code, ctx, scope);
            let key = emit_map_key(index, k_ty, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            let body = match op {
                AssignOp::AddAssign => format!("*{map_code}.entry(__k).or_default() += __val;"),
                AssignOp::SubAssign => format!("*{map_code}.entry(__k).or_default() -= __val;"),
                _ => format!("{map_code}.insert(__k, __val);"),
            };
            return wrap(format!("let __k = {key}; let __val = {val};"), body);
        }
        if matches!(obj_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
            let obj_code = emit_place_with_root(object, root_code, ctx, scope);
            let key = emit_expr(index, ctx, scope);
            let val = emit_expr_owned(rhs_value, ctx, scope);
            return wrap(
                format!(
                    "let __k = format!(\"{{}}\", {key}); let __val = serde_json::to_value({val}).unwrap_or(serde_json::Value::Null);"
                ),
                format!("if let Some(__obj) = {obj_code}.as_object_mut() {{ __obj.insert(__k, __val); }}"),
            );
        }
    }
    let place = emit_place_with_root(target, root_code, ctx, scope);
    let target_ty = infer_expr_type(target, ctx, scope);
    let assign_scope = scope.with_expected_type(target_ty.clone());
    let (cb_params_opt, cb_ret_opt) = match &target_ty {
        Some(TypeIR::Callback { params, ret }) => (Some(params.as_slice()), Some(ret.as_ref())),
        Some(TypeIR::Option(inner)) => match inner.as_ref() {
            TypeIR::Callback { params, ret } => (Some(params.as_slice()), Some(ret.as_ref())),
            _ => (None, None),
        },
        _ => (None, None),
    };
    let mut val_code = if !is_override_rhs
        && let Some(cb_params) = cb_params_opt
        && matches!(orig_value, ExprIR::ArrowFn { .. })
    {
        emit_callback_wrapper_for_arrow(orig_value, cb_params, cb_ret_opt, ctx, &assign_scope)
    } else {
        emit_expr_owned(rhs_value, ctx, &assign_scope)
    };
    if !is_override_rhs
        && op == AssignOp::Assign
        && matches!(target_ty, Some(TypeIR::Option(_)))
        && !is_option_expr(orig_value, ctx, scope)
        && !matches!(orig_value, ExprIR::NullLit)
        && !val_code.starts_with("Some(")
        && val_code != "None"
    {
        val_code = format!("Some({val_code})");
    }
    let op_str = match op {
        AssignOp::Assign => "=",
        AssignOp::AddAssign => "+=",
        AssignOp::SubAssign => "-=",
        AssignOp::MulAssign => "*=",
        AssignOp::DivAssign => "/=",
        AssignOp::ModAssign => "%=",
        _ => "=",
    };
    wrap(
        format!("let __val = {val_code};"),
        format!("{place} {op_str} __val;"),
    )
}

fn emit_place_with_root(
    expr: &ExprIR,
    root_code: &str,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    match expr {
        ExprIR::Ident(_) => root_code.to_string(),
        ExprIR::Index { object, index } => {
            let obj = emit_place_with_root(object, root_code, ctx, scope);
            let idx = emit_expr(index, ctx, scope);
            if is_option_expr(object, ctx, scope) {
                format!("{obj}.as_mut().unwrap()[{idx} as usize]")
            } else {
                format!("{obj}[{idx} as usize]")
            }
        }
        ExprIR::Member { object, property } => {
            let obj = emit_place_with_root(object, root_code, ctx, scope);
            let obj_ty = infer_expr_type(object, ctx, scope);
            let (base, unwrapped_ty) = match obj_ty {
                Some(TypeIR::Option(inner)) => (format!("{obj}.as_mut().unwrap()"), Some(*inner)),
                other => (obj, other),
            };
            if matches!(
                unwrapped_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                Some(TypeIR::JsonValue | TypeIR::Any)
            ) {
                return format!("{base}[\"{}\"]", escape_rust_string(property));
            }
            let field_name = match unwrapped_ty {
                Some(TypeIR::Named(struct_name)) => ctx
                    .lookup_struct_field(&struct_name, property)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(property)),
                Some(TypeIR::InlineStruct(fields)) => {
                    let sname = inline_struct_name(&fields);
                    ctx.lookup_struct_field(&sname, property)
                        .map(|f| f.rust_name.clone())
                        .unwrap_or_else(|| var_ident(property))
                }
                _ => var_ident(property),
            };
            format!("{base}.{field_name}")
        }
        other => emit_expr(other, ctx, scope),
    }
}

enum RefCurrentSeg {
    Field(String),
    Index(ExprIR),
}

fn find_ref_current_chain(
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<(ExprIR, Vec<RefCurrentSeg>)> {
    match expr {
        ExprIR::Member { object, property }
            if property == "current" && is_ref_handle_expr(object, ctx, scope) =>
        {
            Some((object.as_ref().clone(), Vec::new()))
        }
        ExprIR::Member { object, property } => {
            let (ref_obj, mut segs) = find_ref_current_chain(object, ctx, scope)?;
            segs.push(RefCurrentSeg::Field(property.clone()));
            Some((ref_obj, segs))
        }
        ExprIR::Index { object, index } => {
            let (ref_obj, mut segs) = find_ref_current_chain(object, ctx, scope)?;
            segs.push(RefCurrentSeg::Index(index.as_ref().clone()));
            Some((ref_obj, segs))
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ref_current_update(
    target: &ExprIR,
    op: AssignOp,
    orig_value: &ExprIR,
    rhs_value: &ExprIR,
    is_override_rhs: bool,
    pad: &str,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    let (ref_obj, segs) = find_ref_current_chain(target, ctx, scope)?;
    if segs.is_empty() {
        return None;
    }
    let ref_code = if let ExprIR::Ident(name) = &ref_obj
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::Ref
    {
        binding.rust_name.clone()
    } else {
        emit_expr(&ref_obj, ctx, scope)
    };
    let mut cur_ty = if let ExprIR::Ident(name) = &ref_obj
        && let Some(binding) = scope.get(name)
        && binding.kind == VarKind::Ref
        && let Some(bt) = &binding.ty
    {
        bt.clone()
    } else {
        infer_expr_type(&ref_obj, ctx, scope)
            .as_ref()
            .map(|t| ref_handle_inner_ir_type(ctx, t))
            .unwrap_or(TypeIR::JsonValue)
    };

    let mut place = "__cur".to_string();
    let mut leaf_is_json = matches!(ctx.resolve_alias(&cur_ty), TypeIR::JsonValue | TypeIR::Any);
    for seg in &segs {
        if let TypeIR::Option(inner) = ctx.resolve_alias(&cur_ty).clone() {
            place = format!("{place}.as_mut().unwrap()");
            cur_ty = (*inner).clone();
        }
        leaf_is_json = matches!(ctx.resolve_alias(&cur_ty), TypeIR::JsonValue | TypeIR::Any);
        match seg {
            RefCurrentSeg::Field(prop) => {
                if leaf_is_json {
                    place = format!("{place}[\"{}\"]", escape_rust_string(prop));
                    cur_ty = TypeIR::JsonValue;
                } else {
                    let mut next_ty = TypeIR::Any;
                    let mut rust_field = var_ident(prop);
                    if let TypeIR::Named(sn) = ctx.resolve_alias(&cur_ty)
                        && let Some(f) = ctx.lookup_struct_field(sn, prop)
                    {
                        rust_field = f.rust_name.clone();
                        next_ty = f.ty.clone();
                    }
                    place = format!("{place}.{rust_field}");
                    cur_ty = next_ty;
                }
            }
            RefCurrentSeg::Index(idx_expr) => {
                let idx_code = emit_num_operand(idx_expr, ctx, scope);
                place = format!("{place}[({idx_code}) as usize]");
                cur_ty = match ctx.resolve_alias(&cur_ty) {
                    TypeIR::Array(inner) => inner.as_ref().clone(),
                    _ => TypeIR::JsonValue,
                };
            }
        }
    }

    let op_str = match op {
        AssignOp::Assign => "=",
        AssignOp::AddAssign => "+=",
        AssignOp::SubAssign => "-=",
        AssignOp::MulAssign => "*=",
        AssignOp::DivAssign => "/=",
        AssignOp::ModAssign => "%=",
        _ => "=",
    };
    let inner_stmt = if leaf_is_json {
        if op == AssignOp::Assign {
            let val = emit_expr_owned(rhs_value, ctx, &scope.with_expected_type(Some(TypeIR::JsonValue)));
            format!("{place} = serde_json::to_value({val}).unwrap_or(serde_json::Value::Null);")
        } else if matches!(op, AssignOp::AddAssign | AssignOp::SubAssign | AssignOp::MulAssign | AssignOp::DivAssign) {
            let sym = match op {
                AssignOp::AddAssign => "+",
                AssignOp::SubAssign => "-",
                AssignOp::MulAssign => "*",
                AssignOp::DivAssign => "/",
                _ => "+",
            };
            let num_val = emit_num_operand(rhs_value, ctx, scope);
            format!("{place} = serde_json::to_value(js_as_f64(&{place}) {sym} ({num_val})).unwrap_or(serde_json::Value::Null);")
        } else {
            return None;
        }
    } else {
        let assign_scope = scope.with_expected_type(Some(cur_ty.clone()));
        let mut val_code = emit_expr_owned(rhs_value, ctx, &assign_scope);
        if !is_override_rhs
            && op == AssignOp::Assign
            && matches!(cur_ty, TypeIR::Option(_))
            && !is_option_expr(orig_value, ctx, scope)
            && !matches!(orig_value, ExprIR::NullLit)
            && !val_code.starts_with("Some(")
            && val_code != "None"
        {
            val_code = format!("Some({val_code})");
        }
        format!("{place} {op_str} {val_code};")
    };
    Some(format!("{pad}{ref_code}.update(|__cur| {{ {inner_stmt} }});"))
}

fn emit_place_under_base(
    expr: &ExprIR,
    base_root: &str,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> Option<String> {
    match expr {
        ExprIR::Ident(_) => Some(base_root.to_string()),
        ExprIR::Member { object, property } => {
            let prev = emit_place_under_base(object, base_root, ctx, scope)?;
            let obj_ty = infer_expr_type(object, ctx, scope);
            let (base, unwrapped_ty) = match obj_ty {
                Some(TypeIR::Option(inner)) => (format!("{prev}.as_mut().unwrap()"), Some(*inner)),
                other => (prev, other),
            };
            let resolved = unwrapped_ty.as_ref().map(|t| ctx.resolve_alias(t).clone());
            if matches!(resolved, Some(TypeIR::JsonValue | TypeIR::Any)) {
                return Some(format!("{base}[\"{}\"]", escape_rust_string(property)));
            }
            let field_name = match &resolved {
                Some(TypeIR::Named(sn)) => ctx
                    .lookup_struct_field(sn, property)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(property)),
                _ => var_ident(property),
            };
            Some(format!("{base}.{field_name}"))
        }
        ExprIR::Index { object, index } => {
            let prev = emit_place_under_base(object, base_root, ctx, scope)?;
            let obj_ty = infer_expr_type(object, ctx, scope);
            let (base, unwrapped_ty) = match obj_ty {
                Some(TypeIR::Option(inner)) => (format!("{prev}.as_mut().unwrap()"), Some(*inner)),
                other => (prev, other),
            };
            let resolved = unwrapped_ty.as_ref().map(|t| ctx.resolve_alias(t));
            if matches!(resolved, Some(TypeIR::Map(_, _))) {
                return None;
            }
            let idx = emit_num_operand(index, ctx, scope);
            Some(format!("{base}[({idx}) as usize]"))
        }
        _ => None,
    }
}

fn emit_place_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                binding.rust_name.clone()
            } else if let Some(global) = browser_global_expr(name) {
                global.to_string()
            } else if let Some(const_fn) = ctx.const_call_path(name) {
                format!("{const_fn}()")
            } else {
                var_ident(name)
            }
        }
        ExprIR::Index { object, index } => {
            let obj = emit_place_expr(object, ctx, scope);
            let idx = emit_expr(index, ctx, scope);
            if is_option_expr(object, ctx, scope) {
                format!("{obj}.as_mut().unwrap()[{idx} as usize]")
            } else {
                format!("{obj}[{idx} as usize]")
            }
        }
        ExprIR::Member { object, property } => {
            if matches!(object.as_ref(), ExprIR::Ident(n) if n == "this")
                && let Some(cls_name) = &scope.in_class
            {
                let rust_field = ctx
                    .lookup_struct_field(cls_name, property)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(property));
                let self_id = scope.self_ident();
                return format!("{self_id}.inner.lock().unwrap().{rust_field}");
            }
            let obj = emit_place_expr(object, ctx, scope);
            let obj_ty = infer_expr_type(object, ctx, scope);
            let (base, unwrapped_ty) = match obj_ty {
                Some(TypeIR::Option(inner)) => (format!("{obj}.as_mut().unwrap()"), Some(*inner)),
                other => (obj, other),
            };
            if matches!(
                unwrapped_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                Some(TypeIR::JsonValue | TypeIR::Any)
            ) {
                return format!("{base}[\"{}\"]", escape_rust_string(property));
            }
            let field_name = match unwrapped_ty {
                Some(TypeIR::Named(struct_name)) => ctx
                    .lookup_struct_field(&struct_name, property)
                    .map(|f| f.rust_name.clone())
                    .unwrap_or_else(|| var_ident(property)),
                Some(TypeIR::InlineStruct(fields)) => {
                    let sname = inline_struct_name(&fields);
                    ctx.lookup_struct_field(&sname, property)
                        .map(|f| f.rust_name.clone())
                        .unwrap_or_else(|| var_ident(property))
                }
                _ => var_ident(property),
            };
            format!("{base}.{field_name}")
        }
        other => emit_expr(other, ctx, scope),
    }
}

fn is_not_null_filter_arrow(params: &[ParamIR], body: &ArrowBody) -> bool {
    let Some(p) = params.first() else {
        return false;
    };
    match body {
        ArrowBody::Expr(e) => match e.as_ref() {
            ExprIR::Binary {
                op: BinaryOp::Ne,
                left,
                right,
            } => {
                (matches!(left.as_ref(), ExprIR::Ident(n) if n == &p.name)
                    && matches!(right.as_ref(), ExprIR::NullLit))
                    || (matches!(right.as_ref(), ExprIR::Ident(n) if n == &p.name)
                        && matches!(left.as_ref(), ExprIR::NullLit))
            }
            ExprIR::Ident(n) => n == &p.name,
            _ => false,
        },
        _ => false,
    }
}

fn arrow_body_mutates_ident_index(body: &ArrowBody, ident: &str) -> bool {
    match body {
        ArrowBody::Expr(_) => false,
        ArrowBody::Block(stmts) => stmts.iter().any(|s| stmt_mutates_ident_index(s, ident)),
    }
}

fn stmt_mutates_ident_index(stmt: &StmtIR, ident: &str) -> bool {
    match stmt {
        StmtIR::Assign {
            target: ExprIR::Index { object, .. },
            ..
        } => matches!(object.as_ref(), ExprIR::Ident(n) if n == ident),
        StmtIR::If {
            consequent,
            alternate,
            ..
        } => {
            consequent
                .iter()
                .any(|s| stmt_mutates_ident_index(s, ident))
                || alternate
                    .as_deref()
                    .is_some_and(|a| a.iter().any(|s| stmt_mutates_ident_index(s, ident)))
        }
        _ => false,
    }
}

fn find_closure_mutated_locals(stmts: &[StmtIR]) -> HashSet<String> {
    let mut declared = HashSet::new();
    for s in stmts {
        if let StmtIR::Let { name, .. } = s {
            declared.insert(name.clone());
            declared.insert(var_ident(name));
        }
    }
    let mut mutated = HashSet::new();
    for s in stmts {
        collect_mutations_inside_arrows_stmt(s, &mut mutated);
    }
    mutated.retain(|k| declared.contains(k));
    mutated
}

fn collect_mutations_inside_arrows_stmt(stmt: &StmtIR, out: &mut HashSet<String>) {
    match stmt {
        StmtIR::Let { init, .. }
        | StmtIR::Assign { value: init, .. }
        | StmtIR::Expr(init)
        | StmtIR::Return(Some(init))
        | StmtIR::Throw(init) => collect_mutations_inside_arrows_expr(init, out),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            collect_mutations_inside_arrows_expr(test, out);
            for s in consequent {
                collect_mutations_inside_arrows_stmt(s, out);
            }
            if let Some(alt) = alternate {
                for s in alt {
                    collect_mutations_inside_arrows_stmt(s, out);
                }
            }
        }
        StmtIR::While { test, body } => {
            collect_mutations_inside_arrows_expr(test, out);
            for s in body {
                collect_mutations_inside_arrows_stmt(s, out);
            }
        }
        StmtIR::For { body, .. } | StmtIR::ForOf { body, .. } => {
            for s in body {
                collect_mutations_inside_arrows_stmt(s, out);
            }
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            for s in try_body.iter().chain(catch_body).chain(finally_body) {
                collect_mutations_inside_arrows_stmt(s, out);
            }
        }
        _ => {}
    }
}

fn collect_mutations_inside_arrows_expr(expr: &ExprIR, out: &mut HashSet<String>) {
    match expr {
        ExprIR::ArrowFn {
            body: ArrowBody::Block(stmts),
            ..
        } => {
            for name in find_reassigned_locals(stmts) {
                out.insert(name);
            }
            for s in stmts {
                collect_mutations_inside_arrows_stmt(s, out);
            }
        }
        ExprIR::ArrowFn {
            body: ArrowBody::Expr(e),
            ..
        } => {
            collect_expr_mutations(e, out);
            collect_mutations_inside_arrows_expr(e, out);
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            collect_mutations_inside_arrows_expr(callee, out);
            for a in args {
                collect_mutations_inside_arrows_expr(a, out);
            }
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            collect_mutations_inside_arrows_expr(receiver, out);
            for a in args {
                collect_mutations_inside_arrows_expr(a, out);
            }
        }
        ExprIR::ObjectLit { fields, .. } => {
            for f in fields {
                collect_mutations_inside_arrows_expr(&f.value, out);
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => {
                        collect_mutations_inside_arrows_expr(e, out)
                    }
                }
            }
        }
        ExprIR::Update { target, .. } | ExprIR::Delete(target) => {
            collect_mutations_inside_arrows_expr(target, out);
        }
        ExprIR::Assign { target, value, .. } => {
            collect_mutations_inside_arrows_expr(target, out);
            collect_mutations_inside_arrows_expr(value, out);
        }
        _ => {}
    }
}

pub(crate) fn collect_expr_mutations(expr: &ExprIR, out: &mut HashSet<String>) {
    match expr {
        ExprIR::Update { target, .. } => {
            if let Some(name) = root_ident_name(target) {
                out.insert(name.to_string());
                out.insert(var_ident(name));
            }
            collect_expr_mutations(target, out);
        }
        ExprIR::Delete(inner) => {
            match inner.as_ref() {
                ExprIR::Index { object, .. } | ExprIR::Member { object, .. } => {
                    if let Some(name) = root_ident_name(object) {
                        out.insert(name.to_string());
                        out.insert(var_ident(name));
                    }
                }
                _ => {}
            }
            collect_expr_mutations(inner, out);
        }
        ExprIR::Assign { target, value, .. } => {
            if let Some(name) = root_ident_name(target) {
                out.insert(name.to_string());
                out.insert(var_ident(name));
            }
            collect_expr_mutations(target, out);
            collect_expr_mutations(value, out);
        }
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Await(object)
        | ExprIR::Spread(object)
        | ExprIR::InstanceOf { expr: object, .. } => collect_expr_mutations(object, out),
        ExprIR::Index { object, index } => {
            collect_expr_mutations(object, out);
            collect_expr_mutations(index, out);
        }
        ExprIR::Binary { left, right, .. } => {
            collect_expr_mutations(left, out);
            collect_expr_mutations(right, out);
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            collect_expr_mutations(test, out);
            collect_expr_mutations(consequent, out);
            collect_expr_mutations(alternate, out);
        }
        ExprIR::Template(parts) => {
            for p in parts {
                if let TemplatePart::Expr(e) = p {
                    collect_expr_mutations(e, out);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for i in items {
                match i {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => collect_expr_mutations(e, out),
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
                collect_expr_mutations(s, out);
            }
            for s in extra_spreads {
                collect_expr_mutations(s, out);
            }
            for f in fields {
                collect_expr_mutations(&f.value, out);
            }
            for (k, v) in computed_fields {
                collect_expr_mutations(k, out);
                collect_expr_mutations(v, out);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            collect_expr_mutations(callee, out);
            for a in args {
                collect_expr_mutations(a, out);
            }
        }
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => {
            if matches!(
                method.as_str(),
                "setAttribute"
                    | "deleteAttribute"
                    | "setIndex"
                    | "computeVertexNormals"
                    | "computeBoundingBox"
                    | "computeBoundingSphere"
                    | "rotateX"
                    | "rotateY"
                    | "rotateZ"
                    | "dispose"
                    | "setSize"
                    | "setPixelRatio"
                    | "setClearColor"
                    | "lookAt"
                    | "updateMatrix"
                    | "updateMatrixWorld"
                    | "updateProjectionMatrix"
                    | "setMatrixAt"
                    | "setFromCamera"
                    | "setFromEuler"
                    | "setFromQuaternion"
                    | "setFromAxisAngle"
                    | "setFromRotationMatrix"
                    | "setFromUnitVectors"
                    | "setFromMatrixPosition"
                    | "setFromProjectionMatrix"
                    | "setFromPoints"
                    | "expandByPoint"
                    | "applyMatrix4"
                    | "applyQuaternion"
                    | "applyEuler"
                    | "multiplyScalar"
                    | "divideScalar"
                    | "normalize"
                    | "invert"
                    | "transpose"
                    | "compose"
                    | "premultiply"
                    | "multiplyMatrices"
                    | "fromArray"
                    | "setX"
                    | "setY"
                    | "setZ"
                    | "setW"
                    | "setXYZ"
                    | "setHex"
                    | "setRGB"
                    | "addVectors"
                    | "addScaledVector"
                    | "subVectors"
                    | "crossVectors"
                    | "lerpVectors"
                    | "makeTranslation"
                    | "makeRotationX"
                    | "makeRotationY"
                    | "makeRotationZ"
                    | "makeScale"
                    | "makePerspective"
                    | "makeOrthographic"
                    | "render"
                    | "appendChild"
                    | "removeChild"
                    | "getDelta"
                    | "getElapsedTime"
            ) && let Some(name) = root_ident_name(receiver)
            {
                out.insert(name.to_string());
                out.insert(var_ident(name));
            }
            if method == "render" && args.len() >= 2 {
                for a in args.iter().take(2) {
                    if let Some(name) = root_ident_name(a) {
                        out.insert(name.to_string());
                        out.insert(var_ident(name));
                    }
                }
            } else if method == "readPixels" && args.len() >= 7 {
                if let Some(name) = root_ident_name(&args[6]) {
                    out.insert(name.to_string());
                    out.insert(var_ident(name));
                }
            } else if method == "decompose" && args.len() >= 3 {
                for a in args.iter().take(3) {
                    if let Some(name) = root_ident_name(a) {
                        out.insert(name.to_string());
                        out.insert(var_ident(name));
                    }
                }
            }
            collect_expr_mutations(receiver, out);
            for a in args {
                collect_expr_mutations(a, out);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            collect_expr_mutations(object, out);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(idx) => collect_expr_mutations(idx, out),
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        collect_expr_mutations(a, out);
                    }
                }
            }
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                collect_expr_mutations(a, out);
            }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            collect_expr_mutations(url, out);
            if let Some(h) = headers {
                collect_expr_mutations(h, out);
            }
            if let Some(b) = body {
                collect_expr_mutations(b, out);
            }
        }
        _ => {}
    }
}

fn root_ident_name(expr: &ExprIR) -> Option<&str> {
    match expr {
        ExprIR::Ident(name) => Some(name.as_str()),
        ExprIR::Member { object, .. } | ExprIR::Index { object, .. } => root_ident_name(object),
        _ => None,
    }
}

/// Find variables declared inside `stmts` that are later reassigned or mutated in place.
pub fn find_reassigned_locals(stmts: &[StmtIR]) -> HashSet<String> {
    let mut out = HashSet::new();
    for stmt in stmts {
        match stmt {
            StmtIR::Assign { target, value, .. } => {
                if let Some(name) = root_ident_name(target) {
                    out.insert(name.to_string());
                    out.insert(var_ident(name));
                }
                collect_expr_mutations(value, &mut out);
            }
            StmtIR::Let { init, .. } => {
                collect_expr_mutations(init, &mut out);
            }
            StmtIR::Return(Some(e)) | StmtIR::Throw(e) => {
                collect_expr_mutations(e, &mut out);
            }
            StmtIR::Expr(ExprIR::MethodCall {
                receiver,
                method,
                args,
            }) if matches!(
                method.as_str(),
                "push"
                    | "pop"
                    | "shift"
                    | "unshift"
                    | "append"
                    | "replaceChildren"
                    | "set"
                    | "set_at"
                    | "fill"
                    | "sort"
                    | "add"
                    | "delete"
                    | "clear"
                    | "save"
                    | "restore"
                    | "scale"
                    | "translate"
                    | "fillRect"
                    | "strokeRect"
                    | "clearRect"
                    | "beginPath"
                    | "closePath"
                    | "moveTo"
                    | "lineTo"
                    | "arc"
                    | "stroke"
                    | "fillText"
                    | "strokeText"
            ) =>
            {
                if let Some(name) = root_ident_name(receiver) {
                    out.insert(name.to_string());
                    out.insert(var_ident(name));
                }
                for a in args {
                    collect_expr_mutations(a, &mut out);
                }
            }
            StmtIR::Expr(e) => {
                collect_expr_mutations(e, &mut out);
            }
            StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                collect_expr_mutations(test, &mut out);
                out.extend(find_reassigned_locals(consequent));
                if let Some(alt) = alternate {
                    out.extend(find_reassigned_locals(alt));
                }
            }
            StmtIR::While { test, body } => {
                collect_expr_mutations(test, &mut out);
                out.extend(find_reassigned_locals(body));
            }
            StmtIR::ForOf { iterable, body, .. } => {
                collect_expr_mutations(iterable, &mut out);
                out.extend(find_reassigned_locals(body));
            }
            StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                if let Some(i) = init {
                    out.extend(find_reassigned_locals(std::slice::from_ref(i.as_ref())));
                }
                if let Some(t) = test {
                    collect_expr_mutations(t, &mut out);
                }
                if let Some(u) = update {
                    out.extend(find_reassigned_locals(std::slice::from_ref(u.as_ref())));
                }
                out.extend(find_reassigned_locals(body));
            }
            StmtIR::Switch {
                discriminant,
                cases,
            } => {
                collect_expr_mutations(discriminant, &mut out);
                for c in cases {
                    if let Some(t) = &c.test {
                        collect_expr_mutations(t, &mut out);
                    }
                    out.extend(find_reassigned_locals(&c.body));
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                out.extend(find_reassigned_locals(try_body));
                out.extend(find_reassigned_locals(catch_body));
                out.extend(find_reassigned_locals(finally_body));
            }
            _ => {}
        }
    }
    out
}

fn stmts_contain_value_return(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(|s| match s {
        StmtIR::Return(Some(_)) => true,
        StmtIR::If {
            consequent,
            alternate,
            ..
        } => {
            stmts_contain_value_return(consequent)
                || alternate.as_deref().is_some_and(stmts_contain_value_return)
        }
        StmtIR::While { body, .. } | StmtIR::For { body, .. } | StmtIR::ForOf { body, .. } => {
            stmts_contain_value_return(body)
        }
        StmtIR::Switch { cases, .. } => cases.iter().any(|c| stmts_contain_value_return(&c.body)),
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            stmts_contain_value_return(try_body)
                || stmts_contain_value_return(catch_body)
                || stmts_contain_value_return(finally_body)
        }
        _ => false,
    })
}

fn stmts_always_return(stmts: &[StmtIR]) -> bool {
    matches!(stmts.last(), Some(StmtIR::Return(Some(_))))
}

pub fn stmts_contain_await(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(stmt_contains_await)
}

fn stmt_contains_await(stmt: &StmtIR) -> bool {
    match stmt {
        StmtIR::Let { init, .. } | StmtIR::Assign { value: init, .. } | StmtIR::Expr(init) => {
            expr_contains_await(init)
        }
        StmtIR::Return(Some(e)) | StmtIR::Throw(e) => expr_contains_await(e),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_await(test)
                || stmts_contain_await(consequent)
                || alternate.as_deref().is_some_and(stmts_contain_await)
        }
        StmtIR::While { test, body } => expr_contains_await(test) || stmts_contain_await(body),
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_contains_await)
                || test.as_ref().is_some_and(expr_contains_await)
                || update.as_deref().is_some_and(stmt_contains_await)
                || stmts_contain_await(body)
        }
        StmtIR::ForOf { iterable, body, .. } => {
            expr_contains_await(iterable) || stmts_contain_await(body)
        }
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            expr_contains_await(discriminant)
                || cases.iter().any(|c| {
                    c.test.as_ref().is_some_and(expr_contains_await) || stmts_contain_await(&c.body)
                })
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            stmts_contain_await(try_body)
                || stmts_contain_await(catch_body)
                || stmts_contain_await(finally_body)
        }
        StmtIR::Return(None)
        | StmtIR::Break
        | StmtIR::Continue
        | StmtIR::PreventDefault
        | StmtIR::NativeRust(_) => false,
    }
}

fn expr_contains_await(expr: &ExprIR) -> bool {
    match expr {
        ExprIR::Await(_) => true,
        ExprIR::Member { object, .. } => expr_contains_await(object),
        ExprIR::Index { object, index } => {
            expr_contains_await(object) || expr_contains_await(index)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_contains_await(left) || expr_contains_await(right)
        }
        ExprIR::Unary { operand, .. } => expr_contains_await(operand),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_await(test)
                || expr_contains_await(consequent)
                || expr_contains_await(alternate)
        }
        ExprIR::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Expr(e) => expr_contains_await(e),
            TemplatePart::Literal(_) => false,
        }),
        ExprIR::ArrayLit(items) => items.iter().any(|i| match i {
            SpreadItem::Item(e) | SpreadItem::Spread(e) => expr_contains_await(e),
        }),
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            spread.as_deref().is_some_and(expr_contains_await)
                || extra_spreads.iter().any(expr_contains_await)
                || fields.iter().any(|f| expr_contains_await(&f.value))
                || computed_fields
                    .iter()
                    .any(|(k, v)| expr_contains_await(k) || expr_contains_await(v))
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            expr_contains_await(callee) || args.iter().any(expr_contains_await)
        }
        ExprIR::Spread(inner) | ExprIR::InstanceOf { expr: inner, .. } => {
            expr_contains_await(inner)
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_contains_await(receiver) || args.iter().any(expr_contains_await)
        }
        ExprIR::OptionalChain { object, op } => {
            expr_contains_await(object)
                || match op {
                    OptionalChainOp::Member(_) => false,
                    OptionalChainOp::Index(idx) => expr_contains_await(idx),
                    OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                        args.iter().any(expr_contains_await)
                    }
                }
        }
        ExprIR::ArrowFn { .. } => false,
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            expr_contains_await(url)
                || headers.as_deref().is_some_and(expr_contains_await)
                || body.as_deref().is_some_and(expr_contains_await)
        }
        ExprIR::Update { target, .. } | ExprIR::Delete(target) => expr_contains_await(target),
        ExprIR::Assign { target, value, .. } => {
            expr_contains_await(target) || expr_contains_await(value)
        }
        ExprIR::SuperCall(args) => args.iter().any(expr_contains_await),
        _ => false,
    }
}

/// Infer the IR type of an expression when determinable from the scope and context.
pub fn infer_expr_type(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> Option<TypeIR> {
    match expr {
        ExprIR::StringLit(_)
        | ExprIR::Template(_)
        | ExprIR::EventTargetValue
        | ExprIR::EventKey => Some(TypeIR::String),
        ExprIR::EventTargetChecked => Some(TypeIR::Bool),
        ExprIR::RegExpLit { .. } => Some(TypeIR::Named("JsRegExp".to_string())),
        ExprIR::Update { .. } => Some(TypeIR::Number),
        ExprIR::Delete(_) => Some(TypeIR::Bool),
        ExprIR::ImportMeta => Some(TypeIR::Named("JsImportMeta".to_string())),
        ExprIR::Assign { target, value, .. } => {
            let target_ty = infer_expr_type(target, ctx, scope);
            if target_ty
                .as_ref()
                .is_some_and(|t| !matches!(ctx.resolve_alias(t), TypeIR::Any | TypeIR::JsonValue))
            {
                target_ty
            } else {
                infer_expr_type(value, ctx, scope).or(target_ty)
            }
        }
        ExprIR::StopPropagation => Some(TypeIR::Void),
        ExprIR::Jsx(_) => Some(TypeIR::Named("ReactNode".to_string())),
        ExprIR::NumberLit(_) => Some(TypeIR::Number),
        ExprIR::BoolLit(_) => Some(TypeIR::Bool),
        ExprIR::NullLit => Some(TypeIR::Option(Box::new(TypeIR::Any))),
        ExprIR::Ident(name) => scope
            .get(name)
            .and_then(|b| b.ty.clone())
            .or_else(|| match name.as_str() {
                "window" | "globalThis" | "self" => Some(TypeIR::Named("JsWindow".to_string())),
                "innerWidth" | "innerHeight" | "devicePixelRatio" => Some(TypeIR::Number),
                "CSS" => Some(TypeIR::Named("JsCss".to_string())),
                "WebAssembly" => Some(TypeIR::Named("JsWebAssembly".to_string())),
                "navigator" => Some(TypeIR::Named("JsNavigator".to_string())),
                "document" => Some(TypeIR::Named("JsDocument".to_string())),
                "Intl" => Some(TypeIR::Named("JsIntl".to_string())),
                "URL" => Some(TypeIR::Named("JsUrl".to_string())),
                "crypto" => Some(TypeIR::Named("JsCrypto".to_string())),
                "performance" => Some(TypeIR::Named("JsPerformance".to_string())),
                "location" => Some(TypeIR::Named("JsLocation".to_string())),
                "THREE" => Some(TypeIR::Named("ThreeNamespace".to_string())),
                "z" => Some(TypeIR::Named("Zod".to_string())),
                "Infinity" | "NaN" => Some(TypeIR::Number),
                _ => None,
            })
            .or_else(|| ctx.shaders.get(name).map(|_| TypeIR::String))
            .or_else(|| {
                ctx.constants
                    .get(name)
                    .map(|(_, t)| t.clone().unwrap_or(TypeIR::JsonValue))
            }),
        ExprIR::Member { object, property } => {
            if property == "value"
                && let ExprIR::MethodCall {
                    receiver: next_recv,
                    method: next_method,
                    args: next_args,
                } = object.as_ref()
                && next_method == "next"
                && next_args.is_empty()
                && let ExprIR::MethodCall {
                    receiver: src,
                    method: src_method,
                    args: src_args,
                } = next_recv.as_ref()
                && src_args.is_empty()
                && let Some((k_ty, v_ty)) = map_key_val_ty_of_expr(src, ctx, scope)
            {
                return match src_method.as_str() {
                    "keys" => Some(TypeIR::Option(Box::new(k_ty))),
                    "values" => Some(TypeIR::Option(Box::new(v_ty))),
                    "entries" => Some(TypeIR::Option(Box::new(TypeIR::Tuple(vec![k_ty, v_ty])))),
                    _ => None,
                };
            }
            if matches!(object.as_ref(), ExprIR::ImportMeta) {
                return match property.as_str() {
                    "url" => Some(TypeIR::String),
                    "env" => Some(TypeIR::Map(
                        Box::new(TypeIR::String),
                        Box::new(TypeIR::String),
                    )),
                    "hot" => Some(TypeIR::Option(Box::new(TypeIR::JsonValue))),
                    _ => Some(TypeIR::String),
                };
            }
            if let ExprIR::Member {
                object: inner,
                property: mid,
            } = object.as_ref()
                && matches!(inner.as_ref(), ExprIR::ImportMeta)
                && mid == "env"
            {
                return if matches!(property.as_str(), "DEV" | "PROD") {
                    Some(TypeIR::Bool)
                } else {
                    Some(TypeIR::String)
                };
            }
            if let ExprIR::Ident(name) = object.as_ref() {
                if matches!(
                    name.as_str(),
                    "GPUBufferUsage"
                        | "GPUTextureUsage"
                        | "GPUShaderStage"
                        | "GPUMapMode"
                        | "GPUColorWrite"
                        | "WebGL2RenderingContext"
                        | "WebGLRenderingContext"
                ) {
                    return Some(TypeIR::Number);
                }
                if name == "THREE"
                    && let Some((_, is_str)) = three_const_name(property)
                {
                    return Some(if is_str {
                        TypeIR::String
                    } else {
                        TypeIR::Number
                    });
                }
            }
            if matches!(object.as_ref(), ExprIR::Ident(name) if name == "this")
                && let Some(cls_name) = &scope.in_class
            {
                return ctx.lookup_struct_field(cls_name, property).map(|f| {
                    if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                        TypeIR::Option(Box::new(f.ty.clone()))
                    } else {
                        f.ty.clone()
                    }
                });
            }
            if matches!(object.as_ref(), ExprIR::Ident(name) if name == "Math")
                && scope.get("Math").is_none()
            {
                if matches!(
                    property.as_str(),
                    "PI" | "E" | "LN2" | "LN10" | "SQRT2" | "SQRT1_2" | "LOG2E" | "LOG10E"
                ) {
                    return Some(TypeIR::Number);
                }
                if matches!(
                    property.as_str(),
                    "ceil"
                        | "floor"
                        | "round"
                        | "fround"
                        | "abs"
                        | "sqrt"
                        | "trunc"
                        | "sign"
                        | "sin"
                        | "cos"
                        | "tan"
                        | "exp"
                        | "ln"
                        | "log"
                ) {
                    return Some(TypeIR::Callback {
                        params: vec![TypeIR::Number],
                        ret: Box::new(TypeIR::Number),
                    });
                }
            }
            if property == "length" {
                return Some(TypeIR::Number);
            }
            if let ExprIR::Ident(name) = object.as_ref()
                && let Some(binding) = scope.get(name)
            {
                if property == "current" && binding.kind == VarKind::Ref {
                    return binding.ty.clone();
                }
                if binding.kind == VarKind::JsError {
                    match property.as_str() {
                        "message" | "detail" => return Some(TypeIR::String),
                        "status" => return Some(TypeIR::Number),
                        _ => {}
                    }
                }
                if binding.kind == VarKind::Params {
                    return Some(TypeIR::Option(Box::new(TypeIR::String)));
                }
                if binding.kind == VarKind::Location
                    && matches!(property.as_str(), "pathname" | "search" | "hash")
                {
                    return Some(TypeIR::String);
                }
                if binding.is_fetch_response {
                    return match property.as_str() {
                        "ok" => Some(TypeIR::Bool),
                        "status" => Some(TypeIR::Number),
                        _ => None,
                    };
                }
            }
            let obj_ty = infer_expr_type(object, ctx, scope);
            let unwrapped_obj = match obj_ty {
                Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(&inner).clone()),
                Some(other) => Some(ctx.resolve_alias(&other).clone()),
                None => None,
            };
            if property == "current"
                && let Some(u) = &unwrapped_obj
                && is_ref_handle_ir_type(ctx, u)
            {
                return Some(ref_handle_inner_ir_type(ctx, u));
            }
            if property == "size"
                && (matches!(unwrapped_obj, Some(TypeIR::Map(_, _) | TypeIR::Array(_)))
                    || matches!(
                        unwrapped_obj,
                        Some(TypeIR::Named(ref n))
                            if matches!(n.as_str(), "Map" | "ReadonlyMap" | "WeakMap" | "Set" | "ReadonlySet")
                                || n.starts_with("HashMap<")
                    ))
            {
                return Some(TypeIR::Number);
            }
            match unwrapped_obj {
                Some(TypeIR::JsonValue | TypeIR::Any) => return Some(TypeIR::JsonValue),
                Some(TypeIR::Named(struct_name)) => {
                    match (struct_name.as_str(), property.as_str()) {
                        ("AbortSignal", "aborted") => return Some(TypeIR::Bool),
                        ("AbortSignal", "reason") => {
                            return Some(TypeIR::Option(Box::new(TypeIR::String)));
                        }
                        ("JsError" | "Error", "status") => return Some(TypeIR::Number),
                        ("JsError" | "Error", "detail") => return Some(TypeIR::String),
                        ("URLSearchParams", "size")
                        | ("Blob", "size")
                        | ("ArrayBuffer", "byteLength") => return Some(TypeIR::Number),
                        (
                            "Uint8Array"
                            | "Int8Array"
                            | "Uint8ClampedArray"
                            | "Uint16Array"
                            | "Int16Array"
                            | "Uint32Array"
                            | "Int32Array",
                            "byteLength",
                        ) => return Some(TypeIR::Number),
                        (
                            "Uint8Array"
                            | "Int8Array"
                            | "Uint8ClampedArray"
                            | "Uint16Array"
                            | "Int16Array"
                            | "Uint32Array"
                            | "Int32Array",
                            "buffer",
                        ) => {
                            return Some(TypeIR::Named("ArrayBuffer".to_string()));
                        }
                        ("TslNode", p) if is_tsl_swizzle_prop(p) => {
                            return Some(TypeIR::Named("TslNode".to_string()));
                        }
                        (s, "size") if s.starts_with("JsSet<") => return Some(TypeIR::Number),
                        ("WebGL2RenderingContext" | "WebGLRenderingContext", p)
                            if is_upper_snake_const(p) =>
                        {
                            return Some(TypeIR::Number);
                        }
                        _ => {}
                    }
                    // Method referenced as a value: infer it as a `Callback` so downstream
                    // call/optional-chain handling routes through `.call(..)` (mirrors the
                    // closure-wrapping rule in `emit_member`).
                    if !matches!(infer_expr_type(object, ctx, scope), Some(TypeIR::Option(_)))
                        && ctx.lookup_struct_field(&struct_name, property).is_none()
                        && let Some(sig) =
                            ctx.lookup_class_method_sig(struct_name.as_str(), property)
                        && sig.params.iter().all(|p| p.ty.is_some())
                    {
                        let params: Vec<TypeIR> =
                            sig.params.iter().filter_map(|p| p.ty.clone()).collect();
                        return Some(TypeIR::Callback {
                            params,
                            ret: Box::new(
                                sig.return_type.clone().unwrap_or(TypeIR::Any),
                            ),
                        });
                    }
                    return ctx.lookup_struct_field(&struct_name, property).map(|f| {
                        if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(f.ty.clone()))
                        } else {
                            f.ty.clone()
                        }
                    });
                }
                Some(TypeIR::InlineStruct(fields)) => {
                    let sname = inline_struct_name(&fields);
                    return ctx.lookup_struct_field(&sname, property).map(|f| {
                        if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(f.ty.clone()))
                        } else {
                            f.ty.clone()
                        }
                    });
                }
                Some(TypeIR::Map(_, val)) => return Some(*val),
                _ => {}
            }
            if matches!(object.as_ref(), ExprIR::Ident(n) if n == "window")
                && property == "devicePixelRatio"
            {
                return Some(TypeIR::Number);
            }
            None
        }
        ExprIR::Index { object, index } => {
            let unwrapped_obj = match infer_expr_type(object, ctx, scope) {
                Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(&inner).clone()),
                Some(other) => Some(ctx.resolve_alias(&other).clone()),
                None => None,
            };
            match unwrapped_obj.as_ref() {
                Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
                Some(TypeIR::Array(inner)) => Some(inner.as_ref().clone()),
                Some(TypeIR::Tuple(elems)) => {
                    if let ExprIR::NumberLit(n) = index.as_ref() {
                        elems.get(*n as usize).cloned()
                    } else {
                        None
                    }
                }
                Some(TypeIR::Map(_, val)) => Some(val.as_ref().clone()),
                Some(TypeIR::Named(n)) if matches!(n.as_str(), "Float32Array" | "Uint8Array") => {
                    Some(TypeIR::Number)
                }
                Some(TypeIR::Named(n)) => {
                    // Struct indexed by a literal key mirrors the field-access / serde-bridge
                    // emission in `emit_expr`; keep the inferred type aligned with that.
                    if let ExprIR::StringLit(key) = index.as_ref()
                        && let Some(f) = ctx.lookup_struct_field(n, key)
                    {
                        return Some(if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(f.ty.clone()))
                        } else {
                            f.ty.clone()
                        });
                    }
                    if !matches!(infer_expr_type(index, ctx, scope), Some(TypeIR::Number)) {
                        return Some(TypeIR::JsonValue);
                    }
                    None
                }
                Some(TypeIR::InlineStruct(fields)) => {
                    let sname = inline_struct_name(fields);
                    if let ExprIR::StringLit(key) = index.as_ref()
                        && let Some(f) = ctx.lookup_struct_field(&sname, key)
                    {
                        return Some(if f.optional && !matches!(f.ty, TypeIR::Option(_)) {
                            TypeIR::Option(Box::new(f.ty.clone()))
                        } else {
                            f.ty.clone()
                        });
                    }
                    if !matches!(infer_expr_type(index, ctx, scope), Some(TypeIR::Number)) {
                        return Some(TypeIR::JsonValue);
                    }
                    None
                }
                _ => {
                    if unwrapped_obj.is_none()
                        && !matches!(
                            infer_expr_type(index, ctx, scope),
                            Some(TypeIR::Number)
                        )
                    {
                        Some(TypeIR::JsonValue)
                    } else {
                        None
                    }
                }
            }
        }
        ExprIR::Binary { op, left, right } => match op {
            BinaryOp::Add => {
                if is_string_expr(left, ctx, scope) || is_string_expr(right, ctx, scope) {
                    Some(TypeIR::String)
                } else {
                    Some(TypeIR::Number)
                }
            }
            BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr
            | BinaryOp::UShr => Some(TypeIR::Number),
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => Some(TypeIR::Bool),
            BinaryOp::And => {
                if is_string_expr(right, ctx, scope) && !is_string_expr(left, ctx, scope) {
                    Some(TypeIR::String)
                } else {
                    Some(TypeIR::Bool)
                }
            }
            BinaryOp::Or => {
                let l_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                let r_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                let expected_bool = scope
                    .expected_type
                    .as_ref()
                    .is_some_and(|t| matches!(ctx.resolve_alias(t), TypeIR::Bool));
                if expected_bool {
                    Some(TypeIR::Bool)
                } else if is_string_expr(left, ctx, scope) && is_string_expr(right, ctx, scope) {
                    Some(TypeIR::String)
                } else if matches!(l_ty, Some(TypeIR::Number))
                    && matches!(r_ty, Some(TypeIR::Number))
                {
                    Some(TypeIR::Number)
                } else if is_option_expr(left, ctx, scope)
                    && matches!(right.as_ref(), ExprIR::NullLit)
                {
                    l_ty
                } else if is_option_expr(left, ctx, scope) && !is_option_expr(right, ctx, scope) {
                    match l_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        _ => r_ty,
                    }
                } else if is_option_expr(left, ctx, scope) && is_option_expr(right, ctx, scope) {
                    l_ty.or(r_ty)
                } else {
                    unified_value_type(
                        &l_ty,
                        &r_ty,
                        false,
                        matches!(right.as_ref(), ExprIR::NullLit),
                        scope.expected_type.as_ref(),
                        ctx,
                    )
                }
            }
            BinaryOp::NullishCoalesce => {
                let l_ty = infer_expr_type(left, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                let r_ty = infer_expr_type(right, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                if is_option_expr(left, ctx, scope) {
                    if is_option_expr(right, ctx, scope) {
                        l_ty.clone().or(r_ty)
                    } else if let Some(TypeIR::Option(inner)) = l_ty {
                        Some(*inner)
                    } else {
                        r_ty
                    }
                } else if matches!(l_ty, Some(TypeIR::JsonValue | TypeIR::Any)) {
                    Some(
                        unified_value_type(
                            &l_ty,
                            &r_ty,
                            false,
                            matches!(right.as_ref(), ExprIR::NullLit),
                            scope.expected_type.as_ref(),
                            ctx,
                        )
                        .unwrap_or(TypeIR::JsonValue),
                    )
                } else {
                    l_ty.or(r_ty)
                }
            }
        },
        ExprIR::Unary { op, .. } => match op {
            UnaryOp::Not => Some(TypeIR::Bool),
            UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot => Some(TypeIR::Number),
            UnaryOp::TypeOf => Some(TypeIR::String),
        },
        ExprIR::Conditional {
            consequent,
            alternate,
            ..
        } => {
            let cons_ty = infer_expr_type(consequent, ctx, scope);
            let alt_ty = infer_expr_type(alternate, ctx, scope);
            unified_value_type(
                &cons_ty,
                &alt_ty,
                matches!(consequent.as_ref(), ExprIR::NullLit),
                matches!(alternate.as_ref(), ExprIR::NullLit),
                scope.expected_type.as_ref(),
                ctx,
            )
        }
        ExprIR::ArrayLit(items) => {
            if matches!(scope.expected_type, Some(TypeIR::JsonValue | TypeIR::Any)) {
                return Some(TypeIR::JsonValue);
            }
            if let Some(ref exp) = scope.expected_type
                && let TypeIR::Array(inner) = ctx.resolve_alias(exp)
            {
                return Some(TypeIR::Array(inner.clone()));
            }
            let mut elem_t: Option<TypeIR> = None;
            let mut mixed = false;
            for it in items {
                let SpreadItem::Item(e) = it else { continue };
                let t = infer_expr_type(e, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                match (&elem_t, &t) {
                    (None, Some(t)) => elem_t = Some(t.clone()),
                    (Some(a), Some(b)) if a == b => {}
                    (_, Some(_)) => mixed = true,
                    _ => {}
                }
            }
            if mixed {
                Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
            } else {
                elem_t.map(|t| TypeIR::Array(Box::new(t)))
            }
        }
        ExprIR::ObjectLit {
            type_hint,
            spread,
            extra_spreads,
            computed_fields,
            ..
        } => {
            let has_dynamic_shape = !extra_spreads.is_empty() || !computed_fields.is_empty();
            if has_dynamic_shape {
                return Some(TypeIR::JsonValue);
            }
            if let Some(name) = type_hint {
                return Some(TypeIR::Named(name.clone()));
            }
            let unwrapped_expected = match scope.expected_type.as_ref().map(|t| ctx.resolve_alias(t)) {
                Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(inner)),
                other => other,
            };
            let resolved_from_expected = match unwrapped_expected {
                Some(TypeIR::Map(k, v)) if spread.is_none() => {
                    return Some(TypeIR::Map(k.clone(), v.clone()));
                }
                Some(TypeIR::Named(n)) if spread.is_none() && ctx.struct_fields.contains_key(n) => {
                    Some(n.clone())
                }
                Some(TypeIR::InlineStruct(fs)) if spread.is_none() => {
                    return Some(TypeIR::InlineStruct(fs.clone()));
                }
                _ => None,
            };
            if let Some(name) = resolved_from_expected {
                return Some(TypeIR::Named(name));
            }
            if let Some(sp) = spread
                && let Some(st) = infer_expr_type(sp, ctx, scope)
            {
                match ctx.resolve_alias(&st) {
                    TypeIR::Named(n) if ctx.struct_fields.contains_key(n) => {
                        return Some(TypeIR::Named(n.clone()));
                    }
                    TypeIR::InlineStruct(fs) => return Some(TypeIR::InlineStruct(fs.clone())),
                    _ => {}
                }
            }
            Some(TypeIR::JsonValue)
        }
        ExprIR::MethodCall {
            receiver,
            method,
            args,
        } => {
            if method == "bind"
                && let ExprIR::Member { object, .. } = receiver.as_ref()
                && matches!(object.as_ref(), ExprIR::Ident(n) if n == "console")
                && scope.get("console").is_none()
            {
                return Some(TypeIR::Callback {
                    params: vec![TypeIR::JsonValue],
                    ret: Box::new(TypeIR::Void),
                });
            }
            if let ExprIR::Ident(name) = receiver.as_ref() {
                if name == "Math"
                    && matches!(
                        method.as_str(),
                        "random"
                            | "floor"
                            | "ceil"
                            | "round"
                            | "abs"
                            | "sqrt"
                            | "cbrt"
                            | "trunc"
                            | "log"
                            | "log2"
                            | "log10"
                            | "exp"
                            | "sin"
                            | "cos"
                            | "tan"
                            | "asin"
                            | "acos"
                            | "atan"
                            | "sinh"
                            | "cosh"
                            | "tanh"
                            | "asinh"
                            | "acosh"
                            | "atanh"
                            | "log1p"
                            | "expm1"
                            | "fround"
                            | "imul"
                            | "clz32"
                            | "sign"
                            | "atan2"
                            | "hypot"
                            | "pow"
                            | "min"
                            | "max"
                    )
                {
                    return Some(TypeIR::Number);
                }
                if name == "performance" && method == "now" {
                    return Some(TypeIR::Number);
                }
                if name == "Date" && matches!(method.as_str(), "now" | "parse" | "UTC") {
                    return Some(TypeIR::Number);
                }
                if name == "crypto" && method == "randomUUID" {
                    return Some(TypeIR::String);
                }
                if name == "URL" && method == "createObjectURL" {
                    return Some(TypeIR::String);
                }
                if name == "Object"
                    && let Some(arg) = args.first()
                    && let Some(arg_ty) = infer_expr_type(arg, ctx, scope)
                {
                    match ctx.resolve_alias(&arg_ty) {
                        TypeIR::Map(k, v) => {
                            return match method.as_str() {
                                "keys" => Some(TypeIR::Array(k.clone())),
                                "values" => Some(TypeIR::Array(v.clone())),
                                "entries" => Some(TypeIR::Array(Box::new(TypeIR::Tuple(vec![
                                    k.as_ref().clone(),
                                    v.as_ref().clone(),
                                ])))),
                                _ => None,
                            };
                        }
                        TypeIR::JsonValue | TypeIR::Any => {
                            return match method.as_str() {
                                "keys" => Some(TypeIR::Array(Box::new(TypeIR::String))),
                                "values" => Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
                                "entries" => Some(TypeIR::Array(Box::new(TypeIR::Tuple(vec![
                                    TypeIR::String,
                                    TypeIR::JsonValue,
                                ])))),
                                _ => None,
                            };
                        }
                        _ => {}
                    }
                }
                if name == "Object"
                    && let Some(arg) = args.first()
                    && matches!(
                        infer_expr_type(arg, ctx, scope).map(|t| ctx.resolve_alias(&t).clone()),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    )
                {
                    return match method.as_str() {
                        "keys" => Some(TypeIR::Array(Box::new(TypeIR::String))),
                        "values" => Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
                        "entries" => Some(TypeIR::Array(Box::new(TypeIR::Tuple(vec![
                            TypeIR::String,
                            TypeIR::JsonValue,
                        ])))),
                        _ => None,
                    };
                }
                if name == "Number"
                    && matches!(
                        method.as_str(),
                        "isNaN" | "isFinite" | "isInteger" | "isSafeInteger"
                    )
                {
                    return Some(TypeIR::Bool);
                }
                if name == "Number" && matches!(method.as_str(), "parseFloat" | "parseInt") {
                    return Some(TypeIR::Number);
                }
                if name == "localStorage" && method == "getItem" {
                    return Some(TypeIR::Option(Box::new(TypeIR::String)));
                }
                if name == "Array" && method == "isArray" {
                    return Some(TypeIR::Bool);
                }
                if name == "JSON" {
                    return match method.as_str() {
                        "stringify" => Some(TypeIR::String),
                        "parse" => Some(TypeIR::JsonValue),
                        _ => None,
                    };
                }
                if name == "String" && method == "fromCharCode" {
                    return Some(TypeIR::String);
                }
                if name == "AbortSignal" && matches!(method.as_str(), "abort" | "timeout" | "any") {
                    return Some(TypeIR::Named("AbortSignal".to_string()));
                }
                if method == "from" {
                    if matches!(name.as_str(), "Float32Array" | "Float64Array") {
                        return Some(TypeIR::Named("Float32Array".to_string()));
                    }
                    if matches!(
                        name.as_str(),
                        "Uint8Array"
                            | "Int8Array"
                            | "Uint8ClampedArray"
                            | "Int16Array"
                            | "Uint16Array"
                            | "Int32Array"
                            | "Uint32Array"
                    ) {
                        return Some(TypeIR::Named("Uint8Array".to_string()));
                    }
                }
                if name == "Intl" {
                    return match method.as_str() {
                        "DateTimeFormat" => Some(TypeIR::Named("IntlDateTimeFormat".to_string())),
                        "NumberFormat" => Some(TypeIR::Named("IntlNumberFormat".to_string())),
                        _ => None,
                    };
                }
            }
            if let Some(TypeIR::Named(ref recv_name)) = infer_expr_type(receiver, ctx, scope) {
                if matches!(recv_name.as_str(), "Zod" | "ZodCoerce") {
                    return Some(TypeIR::Named("ZodSchema".to_string()));
                }
                if recv_name == "ZodSchema" {
                    return match method.as_str() {
                        "safeParse" | "safeParseAsync" => {
                            Some(TypeIR::Named("ZodSafeParseResult".to_string()))
                        }
                        "parse" | "parseAsync" => Some(TypeIR::JsonValue),
                        _ => Some(TypeIR::Named("ZodSchema".to_string())),
                    };
                }
            }
            if matches!(
                receiver.as_ref(),
                ExprIR::Member { object, property }
                    if matches!(object.as_ref(), ExprIR::Ident(w) if w == "window")
                        && property == "localStorage"
            ) && method == "getItem"
            {
                return Some(TypeIR::Option(Box::new(TypeIR::String)));
            }
            if matches!(method.as_str(), "pop" | "shift")
                && let Some(TypeIR::Array(inner)) = infer_expr_type(receiver, ctx, scope)
                    .map(|t| ctx.resolve_alias(&t).clone())
            {
                return Some(TypeIR::Option(inner));
            }
            if method == "clone" {
                return infer_expr_type(receiver, ctx, scope);
            }
            if method == "call" {
                let r_ty = infer_expr_type(receiver, ctx, scope);
                if let Some(t) = r_ty
                    && let TypeIR::Callback { ret, .. } = ctx.resolve_alias(&t)
                {
                    return Some((**ret).clone());
                }
            }
            if matches!(method.as_str(), "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default") {
                let r_ty = infer_expr_type(receiver, ctx, scope);
                if let Some(t) = r_ty
                    && let TypeIR::Option(inner) = ctx.resolve_alias(&t)
                {
                    return Some((**inner).clone());
                }
            }
            if method == "select" {
                let r_ty = infer_expr_type(receiver, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
                if matches!(
                    r_ty,
                    Some(TypeIR::Named(ref n)) if matches!(n.as_str(), "ZustandStore" | "UseBoundStore" | "StoreApi")
                ) && let Some(ExprIR::ArrowFn { params, body, .. }) = args.first()
                {
                    let mut inner_scope = scope.child();
                    if let Some(p) = params.first() {
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: var_ident(&p.name),
                                kind: VarKind::LambdaParam,
                                ty: p.ty.clone().or(Some(TypeIR::JsonValue)),
                                is_fetch_response: false,
                            },
                        );
                    }
                    return match body {
                        ArrowBody::Expr(e) => infer_expr_type(e, ctx, &inner_scope),
                        ArrowBody::Block(stmts) => stmts.iter().rev().find_map(|s| match s {
                            StmtIR::Return(Some(e)) => infer_expr_type(e, ctx, &inner_scope),
                            _ => None,
                        }),
                    };
                }
            }
            match method.as_str() {
                "trim"
                | "toLowerCase"
                | "toUpperCase"
                | "join"
                | "text"
                | "toString"
                | "toFixed"
                | "replace"
                | "replaceAll"
                | "substring"
                | "charAt"
                | "padStart"
                | "padEnd"
                | "repeat"
                | "toISOString"
                | "toLocaleTimeString"
                | "randomUUID"
                | "createObjectURL"
                | "decode"
                | "format"
                | "getShaderInfoLog"
                | "getProgramInfoLog"
                | "getPreferredCanvasFormat" => Some(TypeIR::String),
                "indexOf"
                | "lastIndexOf"
                | "findIndex"
                | "localeCompare"
                | "unshift"
                | "charCodeAt"
                | "getTime"
                | "setInterval"
                | "setTimeout"
                | "search"
                | "getAttribLocation"
                | "getUniformBlockIndex"
                | "checkFramebufferStatus"
                | "clientWaitSync"
                | "getError"
                | "distanceTo"
                | "distanceToSquared"
                | "dot"
                | "lengthSq"
                | "getDelta"
                | "getElapsedTime" => Some(TypeIR::Number),
                "createElement" => {
                    if matches!(args.first(), Some(ExprIR::StringLit(s)) if s == "canvas") {
                        Some(TypeIR::Named("HTMLCanvasElement".to_string()))
                    } else {
                        Some(TypeIR::Named("HTMLElement".to_string()))
                    }
                }
                "createElementNS" | "cloneNode" => Some(TypeIR::Named("HTMLElement".to_string())),
                "getElementById" | "querySelector" => Some(TypeIR::Option(Box::new(
                    TypeIR::Named("HTMLElement".to_string()),
                ))),
                "querySelectorAll" => Some(TypeIR::Array(Box::new(TypeIR::Named(
                    "HTMLElement".to_string(),
                )))),
                "getBoundingClientRect" => Some(TypeIR::Named("DOMRect".to_string())),
                "encode" => Some(TypeIR::Named("Uint8Array".to_string())),
                "test" | "hasFocus" | "isContextLost" | "aborted" | "check" => Some(TypeIR::Bool),
                "exec" | "match" => Some(TypeIR::Option(Box::new(TypeIR::Array(Box::new(
                    TypeIR::String,
                ))))),
                "subarray" => infer_expr_type(receiver, ctx, scope),
                "slice" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    if matches!(
                        r_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
                    } else {
                        r_ty
                    }
                }
                "getChannelData" => Some(TypeIR::Named("Float32Array".to_string())),
                "decodeAudioData" => Some(TypeIR::Named("AudioBuffer".to_string())),
                "arrayBuffer" | "getMappedRange" => Some(TypeIR::Named("ArrayBuffer".to_string())),
                "getUserMedia" => Some(TypeIR::Named("MediaStream".to_string())),
                "createMediaStreamSource" => {
                    Some(TypeIR::Named("MediaStreamAudioSourceNode".to_string()))
                }
                "createAnalyser" => Some(TypeIR::Named("AnalyserNode".to_string())),
                "createScriptProcessor" => Some(TypeIR::Named("ScriptProcessorNode".to_string())),
                "createGain" => Some(TypeIR::Named("GainNode".to_string())),
                "getTracks" => Some(TypeIR::Array(Box::new(TypeIR::Named(
                    "MediaStreamTrack".to_string(),
                )))),
                "getContext" => match args.first() {
                    Some(ExprIR::StringLit(k))
                        if matches!(k.as_str(), "webgl2" | "webgl" | "experimental-webgl") =>
                    {
                        Some(TypeIR::Option(Box::new(TypeIR::Named(
                            "WebGL2RenderingContext".to_string(),
                        ))))
                    }
                    Some(ExprIR::StringLit(k)) if k == "webgpu" => Some(TypeIR::Option(Box::new(
                        TypeIR::Named("GPUCanvasContext".to_string()),
                    ))),
                    _ => Some(TypeIR::Option(Box::new(TypeIR::Named(
                        "CanvasRenderingContext2D".to_string(),
                    )))),
                },
                // WebGL2
                "createBuffer" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match r_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    if matches!(unwrapped, Some(TypeIR::Named(ref n)) if n == "GPUDevice") {
                        Some(TypeIR::Named("GPUBuffer".to_string()))
                    } else {
                        Some(TypeIR::Named("WebGLBuffer".to_string()))
                    }
                }
                "createTexture" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match r_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    if matches!(unwrapped, Some(TypeIR::Named(ref n)) if n == "GPUDevice") {
                        Some(TypeIR::Named("GPUTexture".to_string()))
                    } else {
                        Some(TypeIR::Named("WebGLTexture".to_string()))
                    }
                }
                "createSampler" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match r_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    if matches!(unwrapped, Some(TypeIR::Named(ref n)) if n == "GPUDevice") {
                        Some(TypeIR::Named("GPUSampler".to_string()))
                    } else {
                        Some(TypeIR::Named("WebGLSampler".to_string()))
                    }
                }
                "createShader" => Some(TypeIR::Named("WebGLShader".to_string())),
                "createProgram" => Some(TypeIR::Named("WebGLProgram".to_string())),
                "createVertexArray" => Some(TypeIR::Named("WebGLVertexArrayObject".to_string())),
                "createFramebuffer" => Some(TypeIR::Named("WebGLFramebuffer".to_string())),
                "createRenderbuffer" => Some(TypeIR::Named("WebGLRenderbuffer".to_string())),
                "createQuery" => Some(TypeIR::Named("WebGLQuery".to_string())),
                "fenceSync" => Some(TypeIR::Named("WebGLSync".to_string())),
                "getUniformLocation" => Some(TypeIR::Option(Box::new(TypeIR::Named(
                    "WebGLUniformLocation".to_string(),
                )))),
                // WebGPU
                "requestAdapter" => Some(TypeIR::Option(Box::new(TypeIR::Named(
                    "GPUAdapter".to_string(),
                )))),
                "requestDevice" => Some(TypeIR::Named("GPUDevice".to_string())),
                "createShaderModule" => Some(TypeIR::Named("GPUShaderModule".to_string())),
                "createBindGroupLayout" | "getBindGroupLayout" => {
                    Some(TypeIR::Named("GPUBindGroupLayout".to_string()))
                }
                "createBindGroup" => Some(TypeIR::Named("GPUBindGroup".to_string())),
                "createPipelineLayout" => Some(TypeIR::Named("GPUPipelineLayout".to_string())),
                "createRenderPipeline" | "createRenderPipelineAsync" => {
                    Some(TypeIR::Named("GPURenderPipeline".to_string()))
                }
                "createComputePipeline" | "createComputePipelineAsync" => {
                    Some(TypeIR::Named("GPUComputePipeline".to_string()))
                }
                "createCommandEncoder" => Some(TypeIR::Named("GPUCommandEncoder".to_string())),
                "createRenderBundleEncoder" => {
                    Some(TypeIR::Named("GPURenderBundleEncoder".to_string()))
                }
                "createQuerySet" => Some(TypeIR::Named("GPUQuerySet".to_string())),
                "beginRenderPass" => Some(TypeIR::Named("GPURenderPassEncoder".to_string())),
                "beginComputePass" => Some(TypeIR::Named("GPUComputePassEncoder".to_string())),
                "createView" => Some(TypeIR::Named("GPUTextureView".to_string())),
                "getCurrentTexture" => Some(TypeIR::Named("GPUTexture".to_string())),
                "finish" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match r_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    match unwrapped {
                        Some(TypeIR::Named(ref n)) if n == "GPUCommandEncoder" => {
                            Some(TypeIR::Named("GPUCommandBuffer".to_string()))
                        }
                        Some(TypeIR::Named(ref n)) if n == "GPURenderBundleEncoder" => {
                            Some(TypeIR::Named("GPURenderBundle".to_string()))
                        }
                        _ => None,
                    }
                }
                "includes" | "startsWith" | "endsWith" | "some" | "every" | "has" => {
                    Some(TypeIR::Bool)
                }
                "split" => Some(TypeIR::Array(Box::new(TypeIR::String))),
                "filter" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    if matches!(
                        r_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        return Some(TypeIR::Array(Box::new(TypeIR::JsonValue)));
                    }
                    if let Some(TypeIR::Array(inner)) = &r_ty
                        && let TypeIR::Option(unwrapped) = inner.as_ref()
                        && let Some(ExprIR::ArrowFn { params, body, .. }) = args.first()
                        && is_not_null_filter_arrow(params, body)
                    {
                        Some(TypeIR::Array(unwrapped.clone()))
                    } else {
                        r_ty
                    }
                }
                "reduce" => {
                    if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first()
                        && matches!(
                            args.get(1),
                            Some(ExprIR::ObjectLit {
                                spread: None,
                                extra_spreads,
                                fields,
                                computed_fields,
                                ..
                            }) if extra_spreads.is_empty()
                                && fields.is_empty()
                                && computed_fields.is_empty()
                        )
                        && params
                            .first()
                            .is_some_and(|p| arrow_body_mutates_ident_index(body, &p.name))
                    {
                        Some(TypeIR::Map(
                            Box::new(TypeIR::String),
                            Box::new(TypeIR::Number),
                        ))
                    } else {
                        args.get(1).and_then(|a| infer_expr_type(a, ctx, scope))
                    }
                }
                "sort" | "reverse" | "concat" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    if matches!(
                        r_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
                    } else {
                        r_ty
                    }
                }
                "flat" | "splice" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    if matches!(
                        r_ty.as_ref().map(|t| ctx.resolve_alias(t)),
                        Some(TypeIR::JsonValue | TypeIR::Any)
                    ) {
                        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
                    } else if method == "splice" {
                        r_ty
                    } else if let Some(TypeIR::Array(inner)) = r_ty {
                        if let TypeIR::Array(elem) = ctx.resolve_alias(&inner) {
                            Some(TypeIR::Array(elem.clone()))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                "at" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    match r_ty.as_ref().map(|t| ctx.resolve_alias(t)) {
                        Some(TypeIR::Array(inner)) => Some(TypeIR::Option(inner.clone())),
                        Some(TypeIR::JsonValue | TypeIR::Any) => {
                            Some(TypeIR::Option(Box::new(TypeIR::JsonValue)))
                        }
                        _ => None,
                    }
                }
                "entries" | "keys" | "values" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match r_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    if let Some((k, v)) = unwrapped.as_ref().and_then(|t| map_key_val_ty(t, ctx)) {
                        match method.as_str() {
                            "keys" => Some(TypeIR::Array(Box::new(k))),
                            "values" => Some(TypeIR::Array(Box::new(v))),
                            _ => Some(TypeIR::Array(Box::new(TypeIR::Tuple(vec![k, v])))),
                        }
                    } else if method == "entries" {
                        match unwrapped.as_ref().map(|t| ctx.resolve_alias(t)) {
                            Some(TypeIR::Array(inner)) => Some(TypeIR::Array(Box::new(TypeIR::Tuple(
                                vec![TypeIR::Number, inner.as_ref().clone()],
                            )))),
                            _ => None,
                        }
                    } else {
                        None
                    }
                }
                "call" => match infer_expr_type(receiver, ctx, scope) {
                    Some(TypeIR::Callback { ret, .. }) => Some(*ret),
                    _ => None,
                },
                "unwrap_or" => match infer_expr_type(receiver, ctx, scope) {
                    Some(TypeIR::Option(inner)) => Some(*inner),
                    _ => None,
                },
                "find" => match infer_expr_type(receiver, ctx, scope) {
                    Some(TypeIR::Array(inner)) => Some(TypeIR::Option(inner)),
                    _ => Some(TypeIR::Option(Box::new(TypeIR::Any))),
                },
                "getState" | "get_state" => Some(TypeIR::JsonValue),
                "get" => {
                    if let ExprIR::Ident(rn) = receiver.as_ref()
                        && let Some(b) = scope.get(rn)
                        && matches!(b.kind, VarKind::Ref | VarKind::ClosureMutLocal)
                    {
                        return b.ty.clone();
                    }
                    if let Some(res) = map_key_val_ty_of_expr(receiver, ctx, scope) {
                        return Some(TypeIR::Option(Box::new(res.1)));
                    }
                    match infer_expr_type(receiver, ctx, scope)
                        .map(|t| ctx.resolve_alias(&t).clone())
                    {
                        Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
                        _ => None,
                    }
                },
                "json" => Some(
                    scope
                        .expected_type
                        .as_ref()
                        .filter(|t| !matches!(t, TypeIR::Any | TypeIR::Void))
                        .cloned()
                        .unwrap_or(TypeIR::JsonValue),
                ),
                "catch" | "finally" => infer_expr_type(receiver, ctx, scope),
                "then" => {
                    let r_ty = infer_expr_type(receiver, ctx, scope)
                        .map(|t| ctx.resolve_alias(&t).clone());
                    if matches!(r_ty, Some(TypeIR::JsonValue | TypeIR::Any))
                        || matches!(
                            r_ty,
                            Some(TypeIR::Named(ref n)) if n == "JsPromiseStub"
                        )
                    {
                        Some(TypeIR::JsonValue)
                    } else {
                        None
                    }
                }
                "unwrap_or_default" | "unwrap_or_else" | "unwrap" | "expect" => {
                    match infer_expr_type(receiver, ctx, scope)
                        .map(|t| ctx.resolve_alias(&t).clone())
                    {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        _ => None,
                    }
                }
                "map" => {
                    if let Some(ExprIR::Ident(fn_name)) = args.first()
                        && let Some(sig) = ctx.helper_sigs.get(fn_name)
                        && let Some(ret) = &sig.return_type
                    {
                        return Some(TypeIR::Array(Box::new(ret.clone())));
                    }
                    if let Some(ExprIR::ArrowFn { params, body, .. }) = args.first() {
                        let mut inner_scope = scope.child();
                        if let Some(p) = params.first() {
                            let param_ty = match infer_expr_type(receiver, ctx, scope)
                                .map(|t| ctx.resolve_alias(&t).clone())
                            {
                                Some(TypeIR::Array(elem)) => Some(*elem),
                                Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
                                other => other,
                            };
                            inner_scope.insert(
                                p.name.clone(),
                                BindingInfo {
                                    rust_name: var_ident(&p.name),
                                    kind: VarKind::Local,
                                    ty: param_ty.or_else(|| p.ty.clone()),
                                    is_fetch_response: false,
                                },
                            );
                        }
                        let elem_ret = match body {
                            ArrowBody::Expr(e) => infer_expr_type(e, ctx, &inner_scope),
                            ArrowBody::Block(stmts) => stmts.iter().rev().find_map(|s| match s {
                                StmtIR::Return(Some(e)) => infer_expr_type(e, ctx, &inner_scope),
                                _ => None,
                            }),
                        };
                        elem_ret.map(|t| TypeIR::Array(Box::new(t)))
                    } else {
                        None
                    }
                }
                _ => {
                    let recv_ty = infer_expr_type(receiver, ctx, scope);
                    let unwrapped = match recv_ty {
                        Some(TypeIR::Option(inner)) => Some(*inner),
                        other => other,
                    };
                    if let Some(TypeIR::Named(cls_name)) = unwrapped
                        && let Some(sig) = ctx.lookup_class_method_sig(&cls_name, method)
                    {
                        return sig.return_type.clone();
                    }
                    None
                }
            }
        }
        ExprIR::OptionalChain { object, op } => {
            let raw_obj_ty = infer_expr_type(object, ctx, scope);
            let raw_resolved = raw_obj_ty.as_ref().map(|t| ctx.resolve_alias(t));
            let is_json_or_opt_json = matches!(
                raw_resolved,
                Some(TypeIR::JsonValue | TypeIR::Any)
            ) || matches!(
                raw_resolved,
                Some(TypeIR::Option(inner))
                    if matches!(ctx.resolve_alias(inner), TypeIR::JsonValue | TypeIR::Any)
            );
            if is_json_or_opt_json
                && matches!(op, OptionalChainOp::Member(_) | OptionalChainOp::Index(_))
            {
                return Some(TypeIR::JsonValue);
            }
            let inner_obj_ty = match raw_obj_ty {
                Some(TypeIR::Option(inner)) => Some(ctx.resolve_alias(&inner).clone()),
                Some(other) => Some(ctx.resolve_alias(&other).clone()),
                None => None,
            };
            let mut inner_scope = scope.child();
            inner_scope.insert(
                "__opt",
                BindingInfo {
                    rust_name: "__opt".to_string(),
                    kind: VarKind::Local,
                    ty: inner_obj_ty.clone(),
                    is_fetch_response: false,
                },
            );
            let opt_ident = ExprIR::Ident("__opt".to_string());
            let result_ty = match op {
                OptionalChainOp::Member(prop) => infer_expr_type(
                    &ExprIR::Member {
                        object: Box::new(opt_ident),
                        property: prop.clone(),
                    },
                    ctx,
                    &inner_scope,
                ),
                OptionalChainOp::Index(_) => match inner_obj_ty {
                    Some(TypeIR::Array(inner)) => Some(*inner),
                    Some(TypeIR::Map(_, val)) => Some(*val),
                    _ => None,
                },
                OptionalChainOp::MethodCall { method, args } => infer_expr_type(
                    &ExprIR::MethodCall {
                        receiver: Box::new(opt_ident),
                        method: method.clone(),
                        args: args.clone(),
                    },
                    ctx,
                    &inner_scope,
                ),
                OptionalChainOp::Call(_) => match inner_obj_ty {
                    Some(TypeIR::Callback { ret, .. }) => Some(*ret),
                    _ => None,
                },
            };
            Some(match result_ty {
                Some(TypeIR::Option(inner)) => TypeIR::Option(inner),
                Some(inner) => TypeIR::Option(Box::new(inner)),
                None => TypeIR::Option(Box::new(TypeIR::Any)),
            })
        }
        ExprIR::Unsupported { .. } => Some(TypeIR::Option(Box::new(TypeIR::String))),
        ExprIR::New { callee, args } => {
            let (raw_name, is_three) = match callee.as_ref() {
                ExprIR::Ident(name) => (name.as_str(), name.starts_with("THREE.")),
                ExprIR::Member { object, property } => (
                    property.as_str(),
                    matches!(object.as_ref(), ExprIR::Ident(n) if n == "THREE"),
                ),
                _ => return None,
            };
            let stripped = raw_name.strip_prefix("THREE.").unwrap_or(raw_name);
            let is_intl = matches!(
                callee.as_ref(),
                ExprIR::Member { object, .. } if matches!(object.as_ref(), ExprIR::Ident(n) if n == "Intl")
            );
            match stripped {
                "Float32Array" | "Float64Array" => Some(TypeIR::Named("Float32Array".to_string())),
                "Uint8Array" | "Int8Array" | "Uint8ClampedArray" | "Uint16Array" | "Int16Array"
                | "Uint32Array" | "Int32Array" => Some(TypeIR::Named("Uint8Array".to_string())),
                "ArrayBuffer" => Some(TypeIR::Named("ArrayBuffer".to_string())),
                "DataView" => Some(TypeIR::Named("DataView".to_string())),
                "Blob" => Some(TypeIR::Named("Blob".to_string())),
                "File" => Some(TypeIR::Named("File".to_string())),
                "Date" => Some(TypeIR::Named("JsDate".to_string())),
                "RegExp" => Some(TypeIR::Named("JsRegExp".to_string())),
                "TextDecoder" => Some(TypeIR::Named("TextDecoder".to_string())),
                "TextEncoder" => Some(TypeIR::Named("TextEncoder".to_string())),
                "URLSearchParams" => Some(TypeIR::Named("URLSearchParams".to_string())),
                "URL" => Some(TypeIR::Named("JsUrl".to_string())),
                "Path2D" => Some(TypeIR::Named("Path2D".to_string())),
                "AbortController" => Some(TypeIR::Named("AbortController".to_string())),
                "DateTimeFormat" if is_intl || stripped == "DateTimeFormat" => {
                    Some(TypeIR::Named("IntlDateTimeFormat".to_string()))
                }
                "NumberFormat" if is_intl || stripped == "NumberFormat" => {
                    Some(TypeIR::Named("IntlNumberFormat".to_string()))
                }
                "Worker" => Some(TypeIR::Named("JsWorker".to_string())),
                "Image" | "HTMLImageElement" => Some(TypeIR::Named("HTMLImageElement".to_string())),
                "EventTarget" => Some(TypeIR::Named("JsEventTarget".to_string())),
                "Set" => {
                    let elem_num = args.first().and_then(|a| {
                        let at = infer_expr_type(a, ctx, scope)
                            .map(|t| ctx.resolve_alias(&t).clone());
                        match at {
                            Some(TypeIR::Array(inner)) => {
                                Some(matches!(ctx.resolve_alias(&inner), TypeIR::Number))
                            }
                            Some(TypeIR::JsonValue | TypeIR::Any) => Some(false),
                            _ => None,
                        }
                    });
                    if elem_num == Some(true) {
                        Some(TypeIR::Named("JsSet<f64>".to_string()))
                    } else {
                        Some(TypeIR::Named("JsSet<String>".to_string()))
                    }
                }
                "Map" | "WeakMap" => Some(TypeIR::Map(
                    Box::new(TypeIR::String),
                    Box::new(TypeIR::Any),
                )),
                "Array" => Some(TypeIR::Array(Box::new(TypeIR::Number))),
                "Color" if is_three => Some(TypeIR::Named("ThreeColor".to_string())),
                "ThreeColor" => Some(TypeIR::Named("ThreeColor".to_string())),
                "BufferAttribute"
                | "Float32BufferAttribute"
                | "Uint16BufferAttribute"
                | "Uint32BufferAttribute"
                | "InstancedBufferAttribute" => Some(TypeIR::Named("BufferAttribute".to_string())),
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
                | "InstancedBufferGeometry" => Some(TypeIR::Named("BufferGeometry".to_string())),
                "Texture" | "DataTexture" | "Data3DTexture" | "DataArrayTexture"
                | "CanvasTexture" | "CubeTexture" | "DepthTexture" => {
                    Some(TypeIR::Named("Texture".to_string()))
                }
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
                | "SpriteMaterial" => Some(TypeIR::Named("Material".to_string())),
                "Object3D" | "Group" | "Mesh" | "Points" | "Line" | "LineSegments" | "Sprite"
                | "AmbientLight" | "DirectionalLight" | "PointLight" | "HemisphereLight"
                | "SpotLight" => Some(TypeIR::Named("Object3D".to_string())),
                "WebGLRenderer" => Some(TypeIR::Named("WebGLRenderer".to_string())),
                "WebGPURenderer" => Some(TypeIR::Named("WebGPURenderer".to_string())),
                other => {
                    if ctx.class_names.contains(other)
                        || ctx.class_names.contains(&type_ident(other))
                        || ctx.struct_fields.contains_key(other)
                        || ctx.struct_fields.contains_key(&type_ident(other))
                        || matches!(
                            other,
                            "WebGLRenderTarget"
                                | "PerspectiveCamera"
                                | "OrthographicCamera"
                                | "Camera"
                                | "Scene"
                                | "InstancedMesh"
                                | "Raycaster"
                                | "Vector2"
                                | "Vector3"
                                | "Vector4"
                                | "Euler"
                                | "Matrix3"
                                | "Matrix4"
                                | "Quaternion"
                                | "Box3"
                                | "Sphere"
                                | "Ray"
                                | "Plane"
                                | "Frustum"
                                | "Clock"
                                | "AudioContext"
                                | "webkitAudioContext"
                                | "HTMLCanvasElement"
                                | "HTMLAudioElement"
                                | "HTMLInputElement"
                                | "WebSocket"
                                | "FormData"
                                | "Headers"
                                | "Request"
                                | "Response"
                                | "ReadableStream"
                                | "WritableStream"
                                | "TransformStream"
                                | "ResizeObserver"
                                | "IntersectionObserver"
                                | "MutationObserver"
                                | "PerformanceObserver"
                                | "OffscreenCanvas"
                                | "ImageData"
                                | "Error"
                                | "TypeError"
                                | "RangeError"
                                | "ReferenceError"
                                | "SyntaxError"
                                | "URIError"
                                | "EvalError"
                                | "DOMException"
                                | "Promise"
                                | "CustomEvent"
                                | "Event"
                                | "MessageEvent"
                                | "XMLHttpRequest"
                                | "FileReader"
                                | "FontFace"
                                | "DOMParser"
                                | "XMLSerializer"
                        )
                    {
                        Some(TypeIR::Named(other.to_string()))
                    } else {
                        Some(TypeIR::JsonValue)
                    }
                }
            }
        }
        ExprIR::Call { callee, args } => {
            if let ExprIR::Ident(name) = callee.as_ref() {
                if scope.get(name).is_none()
                    && !ctx.helpers.contains_key(name)
                    && matches!(
                        name.as_str(),
                        "uniform" | "texture" | "texture3D" | "vec2" | "vec3" | "vec4" | "float" | "int"
                    )
                {
                    return Some(TypeIR::Named("TslNode".to_string()));
                }
                match name.as_str() {
                    "Number" | "parseInt" | "parseFloat" | "requestAnimationFrame" | "now_ms" => {
                        Some(TypeIR::Number)
                    }
                    "String" | "clsx" | "cn" | "twMerge" | "encodeURIComponent"
                    | "decodeURIComponent" | "encodeURI" | "decodeURI" | "btoa" | "atob" => {
                        Some(TypeIR::String)
                    }
                    "getComputedStyle" => Some(TypeIR::Named("CSSStyleDeclaration".to_string())),
                    "__rusty_object_omit" | "createImageBitmap" => Some(TypeIR::JsonValue),
                    "js_index_value" | "js_prop" => Some(TypeIR::JsonValue),
                    "js_iter" => Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
                    "js_object_entries" => Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
                    "js_object_keys" => Some(TypeIR::Array(Box::new(TypeIR::String))),
                    "js_object_values" => Some(TypeIR::Array(Box::new(TypeIR::JsonValue))),
                    "js_promise_all" | "js_promise_all_settled" => {
                        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
                    }
                    "js_as_f64" | "js_val_len" => Some(TypeIR::Number),
                    "js_as_string" | "js_typeof" => Some(TypeIR::String),
                    "js_value_truthy" => Some(TypeIR::Bool),
                    "structuredClone" => args.first().and_then(|a| infer_expr_type(a, ctx, scope)),
                    "Boolean" => Some(TypeIR::Bool),
                    "isFinite"
                        if scope.get(name).is_none() && !ctx.helpers.contains_key("isFinite") =>
                    {
                        Some(TypeIR::Bool)
                    }
                    "create" if scope.get(name).is_none() && !ctx.helpers.contains_key("create") => {
                        Some(TypeIR::Named("ZustandStore".to_string()))
                    }
                    _ => {
                        if scope.get(name).is_none() {
                            let const_entry = ctx
                                .const_call_path(name)
                                .and_then(|cpath| {
                                    ctx.constants.values().find(|(p, _)| p == cpath)
                                })
                                .or_else(|| ctx.constants.get(name))
                                .or_else(|| {
                                    if name.starts_with("const_") {
                                        ctx.constants.values().find(|(p, _)| {
                                            p == name || p.ends_with(&format!("::{name}"))
                                        })
                                    } else {
                                        None
                                    }
                                });
                            if let Some((_, cty)) = const_entry {
                                return Some(cty.clone().unwrap_or(TypeIR::JsonValue));
                            }
                        }
                        if let Some(ty) = scope.get(name).and_then(|b| b.ty.as_ref()) {
                            match ctx.resolve_alias(ty) {
                                TypeIR::Named(n) if n == "ZustandGet" => {
                                    return Some(TypeIR::JsonValue);
                                }
                                TypeIR::Callback { ret, .. } => return Some((**ret).clone()),
                                _ => {}
                            }
                        }
                        if scope.get(name).is_none()
                            && !ctx.helpers.contains_key(name)
                            && ctx.const_call_path(name).is_some()
                            && let Some((_, ty_opt)) = ctx.constants.get(name)
                        {
                            return Some(ty_opt.clone().unwrap_or(TypeIR::JsonValue));
                        }
                        if let Some(binding) = scope.get(name) {
                            return binding.ty.clone();
                        }
                        ctx.helper_sigs
                            .get(name)
                            .map(|s| s.return_type.clone().unwrap_or(TypeIR::Void))
                    }
                }
            } else {
                let c_ty = infer_expr_type(callee, ctx, scope);
                if let Some(t) = c_ty
                    && let TypeIR::Callback { ret, .. } = ctx.resolve_alias(&t)
                {
                    return Some((**ret).clone());
                }
                None
            }
        }
        ExprIR::Await(inner) => infer_expr_type(inner, ctx, scope),
        _ => None,
    }
}

pub fn is_string_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    infer_expr_type(expr, ctx, scope)
        .is_some_and(|t| matches!(ctx.resolve_alias(&t), TypeIR::String))
}

pub fn is_option_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> bool {
    if let ExprIR::OptionalChain { object, .. } = expr
        && matches!(
            infer_expr_type(object, ctx, scope)
                .as_ref()
                .map(|t| ctx.resolve_alias(t)),
            Some(TypeIR::JsonValue | TypeIR::Any)
        )
    {
        return false;
    }
    matches!(
        expr,
        ExprIR::NullLit | ExprIR::OptionalChain { .. } | ExprIR::Unsupported { .. }
    ) || infer_expr_type(expr, ctx, scope)
        .is_some_and(|t| matches!(ctx.resolve_alias(&t), TypeIR::Option(_)))
}

/// Build `let x = x.clone();` preamble statements for captured non-Copy outer variables.
pub fn clone_preamble(free_vars: &[String], scope: &Scope) -> Vec<String> {
    free_vars
        .iter()
        .filter_map(|rust_name| {
            let binding = scope.get(rust_name)?;
            if Scope::is_copy_binding(binding) {
                return None;
            }
            Some(format!(
                "let {} = {}.clone();",
                binding.rust_name, binding.rust_name
            ))
        })
        .collect()
}

/// Return `true` if `expr` references `this` (or `super`) anywhere inside it.
pub fn expr_references_this(expr: &ExprIR) -> bool {
    match expr {
        ExprIR::Ident(name) => name == "this",
        ExprIR::SuperCall(args) => args.iter().any(expr_references_this),
        ExprIR::SuperMember(_) => true,
        ExprIR::Member { object, .. } => expr_references_this(object),
        ExprIR::Index { object, index } => {
            expr_references_this(object) || expr_references_this(index)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_references_this(left) || expr_references_this(right)
        }
        ExprIR::Unary { operand, .. } => expr_references_this(operand),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_references_this(test)
                || expr_references_this(consequent)
                || expr_references_this(alternate)
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            expr_references_this(callee) || args.iter().any(expr_references_this)
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_references_this(receiver) || args.iter().any(expr_references_this)
        }
        ExprIR::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Literal(_) => false,
            TemplatePart::Expr(e) => expr_references_this(e),
        }),
        ExprIR::ArrayLit(items) => items.iter().any(|i| match i {
            SpreadItem::Item(e) | SpreadItem::Spread(e) => expr_references_this(e),
        }),
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            spread.as_deref().is_some_and(expr_references_this)
                || extra_spreads.iter().any(expr_references_this)
                || fields.iter().any(|f| expr_references_this(&f.value))
                || computed_fields
                    .iter()
                    .any(|(k, v)| expr_references_this(k) || expr_references_this(v))
        }
        ExprIR::ArrowFn { body, .. } => match body {
            ArrowBody::Expr(e) => expr_references_this(e),
            ArrowBody::Block(stmts) => stmts_reference_this(stmts),
        },
        ExprIR::Assign { target, value, .. } => {
            expr_references_this(target) || expr_references_this(value)
        }
        ExprIR::Await(e) | ExprIR::Spread(e) | ExprIR::Delete(e) => expr_references_this(e),
        ExprIR::Update { target, .. } => expr_references_this(target),
        ExprIR::InstanceOf { expr, .. } => expr_references_this(expr),
        ExprIR::OptionalChain { object, op } => {
            expr_references_this(object)
                || match op {
                    OptionalChainOp::Member(_) => false,
                    OptionalChainOp::Index(idx) => expr_references_this(idx),
                    OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                        args.iter().any(expr_references_this)
                    }
                }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            expr_references_this(url)
                || headers.as_deref().is_some_and(expr_references_this)
                || body.as_deref().is_some_and(expr_references_this)
        }
        _ => false,
    }
}

pub fn stmts_reference_this(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(|s| match s {
        StmtIR::Let { init, .. } => expr_references_this(init),
        StmtIR::Assign { target, value, .. } => {
            expr_references_this(target) || expr_references_this(value)
        }
        StmtIR::Expr(e) | StmtIR::Throw(e) => expr_references_this(e),
        StmtIR::Return(opt) => opt.as_ref().is_some_and(expr_references_this),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_references_this(test)
                || stmts_reference_this(consequent)
                || alternate.as_deref().is_some_and(stmts_reference_this)
        }
        StmtIR::ForOf { iterable, body, .. } => {
            expr_references_this(iterable) || stmts_reference_this(body)
        }
        StmtIR::While { test, body } => expr_references_this(test) || stmts_reference_this(body),
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            expr_references_this(discriminant)
                || cases.iter().any(|c| {
                    c.test.as_ref().is_some_and(expr_references_this)
                        || stmts_reference_this(&c.body)
                })
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            stmts_reference_this(try_body)
                || stmts_reference_this(catch_body)
                || stmts_reference_this(finally_body)
        }
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            init.as_deref()
                .is_some_and(|s| stmts_reference_this(std::slice::from_ref(s)))
                || test.as_ref().is_some_and(expr_references_this)
                || update
                    .as_deref()
                    .is_some_and(|s| stmts_reference_this(std::slice::from_ref(s)))
                || stmts_reference_this(body)
        }
        StmtIR::Break | StmtIR::Continue | StmtIR::PreventDefault | StmtIR::NativeRust(_) => false,
    })
}

/// Collect deterministic sorted Rust names of free variables referenced inside `expr`.
pub fn collect_free_vars_expr(
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    visit_expr_free(expr, ctx, scope, bound, &mut out);
    out.into_iter().collect()
}

/// Collect deterministic sorted Rust names of free variables referenced inside `stmts`.
pub fn collect_free_vars_stmts(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &Scope,
    initial_bound: &HashSet<String>,
) -> Vec<String> {
    let mut bound = initial_bound.clone();
    let mut out = BTreeSet::new();
    visit_stmts_free(stmts, ctx, scope, &mut bound, &mut out);
    out.into_iter().collect()
}

/// Collect deterministic sorted Rust names of free variables referenced inside `node`.
pub fn collect_free_vars_view(
    node: &ViewNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    visit_view_free(node, ctx, scope, bound, &mut out);
    out.into_iter().collect()
}

fn record_ident(name: &str, scope: &Scope, bound: &HashSet<String>, out: &mut BTreeSet<String>) {
    let snake = var_ident(name);
    if bound.contains(name) || bound.contains(&snake) {
        return;
    }
    if let Some(binding) = scope.get(name) {
        out.insert(binding.rust_name.clone());
    }
}

fn visit_expr_free(
    expr: &ExprIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match expr {
        ExprIR::Ident(name) => record_ident(name, scope, bound, out),
        ExprIR::Member { object, .. } => visit_expr_free(object, ctx, scope, bound, out),
        ExprIR::Index { object, index } => {
            visit_expr_free(object, ctx, scope, bound, out);
            visit_expr_free(index, ctx, scope, bound, out);
        }
        ExprIR::Binary { left, right, .. } => {
            visit_expr_free(left, ctx, scope, bound, out);
            visit_expr_free(right, ctx, scope, bound, out);
        }
        ExprIR::Unary { operand, .. } => visit_expr_free(operand, ctx, scope, bound, out),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_free(test, ctx, scope, bound, out);
            visit_expr_free(consequent, ctx, scope, bound, out);
            visit_expr_free(alternate, ctx, scope, bound, out);
        }
        ExprIR::Template(parts) => {
            for part in parts {
                if let TemplatePart::Expr(e) = part {
                    visit_expr_free(e, ctx, scope, bound, out);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    SpreadItem::Item(e) | SpreadItem::Spread(e) => {
                        visit_expr_free(e, ctx, scope, bound, out);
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
                visit_expr_free(s, ctx, scope, bound, out);
            }
            for s in extra_spreads {
                visit_expr_free(s, ctx, scope, bound, out);
            }
            for f in fields {
                visit_expr_free(&f.value, ctx, scope, bound, out);
            }
            for (k, v) in computed_fields {
                visit_expr_free(k, ctx, scope, bound, out);
                visit_expr_free(v, ctx, scope, bound, out);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            visit_expr_free(callee, ctx, scope, bound, out);
            for a in args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
        }
        ExprIR::Spread(inner) | ExprIR::InstanceOf { expr: inner, .. } => {
            visit_expr_free(inner, ctx, scope, bound, out);
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            visit_expr_free(receiver, ctx, scope, bound, out);
            for a in args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            visit_expr_free(object, ctx, scope, bound, out);
            match op {
                OptionalChainOp::Member(_) => {}
                OptionalChainOp::Index(idx) => visit_expr_free(idx, ctx, scope, bound, out),
                OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        visit_expr_free(a, ctx, scope, bound, out);
                    }
                }
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            let mut inner = bound.clone();
            for p in params {
                inner.insert(p.name.clone());
                inner.insert(var_ident(&p.name));
            }
            match body {
                ArrowBody::Expr(e) => visit_expr_free(e, ctx, scope, &inner, out),
                ArrowBody::Block(stmts) => visit_stmts_free(stmts, ctx, scope, &mut inner, out),
            }
        }
        ExprIR::Await(inner) => visit_expr_free(inner, ctx, scope, bound, out),
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            visit_expr_free(url, ctx, scope, bound, out);
            if let Some(h) = headers {
                visit_expr_free(h, ctx, scope, bound, out);
            }
            if let Some(b) = body {
                visit_expr_free(b, ctx, scope, bound, out);
            }
        }
        ExprIR::Jsx(view) => visit_view_free(view, ctx, scope, bound, out),
        ExprIR::Update { target: inner, .. } | ExprIR::Delete(inner) => {
            visit_expr_free(inner, ctx, scope, bound, out);
        }
        ExprIR::Assign { target, value, .. } => {
            visit_expr_free(target, ctx, scope, bound, out);
            visit_expr_free(value, ctx, scope, bound, out);
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
        }
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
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

fn visit_stmts_free(
    stmts: &[StmtIR],
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &mut HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    for stmt in stmts {
        match stmt {
            StmtIR::Let { name, init, .. } => {
                visit_expr_free(init, ctx, scope, bound, out);
                bound.insert(name.clone());
                bound.insert(var_ident(name));
            }
            StmtIR::Assign { target, value, .. } => {
                visit_expr_free(target, ctx, scope, bound, out);
                visit_expr_free(value, ctx, scope, bound, out);
            }
            StmtIR::Expr(e) | StmtIR::Return(Some(e)) | StmtIR::Throw(e) => {
                visit_expr_free(e, ctx, scope, bound, out);
            }
            StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                visit_expr_free(test, ctx, scope, bound, out);
                let mut then_bound = bound.clone();
                visit_stmts_free(consequent, ctx, scope, &mut then_bound, out);
                if let Some(alt) = alternate {
                    let mut else_bound = bound.clone();
                    visit_stmts_free(alt, ctx, scope, &mut else_bound, out);
                }
            }
            StmtIR::While { test, body } => {
                visit_expr_free(test, ctx, scope, bound, out);
                let mut inner_bound = bound.clone();
                visit_stmts_free(body, ctx, scope, &mut inner_bound, out);
            }
            StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                let mut inner_bound = bound.clone();
                if let Some(i) = init {
                    visit_stmts_free(
                        std::slice::from_ref(i.as_ref()),
                        ctx,
                        scope,
                        &mut inner_bound,
                        out,
                    );
                }
                if let Some(t) = test {
                    visit_expr_free(t, ctx, scope, &inner_bound, out);
                }
                if let Some(u) = update {
                    visit_stmts_free(
                        std::slice::from_ref(u.as_ref()),
                        ctx,
                        scope,
                        &mut inner_bound,
                        out,
                    );
                }
                visit_stmts_free(body, ctx, scope, &mut inner_bound, out);
            }
            StmtIR::ForOf {
                binding,
                iterable,
                body,
            } => {
                visit_expr_free(iterable, ctx, scope, bound, out);
                let mut inner_bound = bound.clone();
                inner_bound.insert(binding.clone());
                inner_bound.insert(var_ident(binding));
                visit_stmts_free(body, ctx, scope, &mut inner_bound, out);
            }
            StmtIR::Switch {
                discriminant,
                cases,
            } => {
                visit_expr_free(discriminant, ctx, scope, bound, out);
                for c in cases {
                    if let Some(t) = &c.test {
                        visit_expr_free(t, ctx, scope, bound, out);
                    }
                    let mut inner_bound = bound.clone();
                    visit_stmts_free(&c.body, ctx, scope, &mut inner_bound, out);
                }
            }
            StmtIR::TryCatch {
                try_body,
                catch_param,
                catch_body,
                finally_body,
            } => {
                let mut try_bound = bound.clone();
                visit_stmts_free(try_body, ctx, scope, &mut try_bound, out);
                let mut catch_bound = bound.clone();
                if let Some(p) = catch_param {
                    catch_bound.insert(p.clone());
                    catch_bound.insert(var_ident(p));
                }
                visit_stmts_free(catch_body, ctx, scope, &mut catch_bound, out);
                let mut fin_bound = bound.clone();
                visit_stmts_free(finally_body, ctx, scope, &mut fin_bound, out);
            }
            StmtIR::Return(None)
            | StmtIR::Break
            | StmtIR::Continue
            | StmtIR::PreventDefault
            | StmtIR::NativeRust(_) => {}
        }
    }
}

fn visit_view_free(
    node: &ViewNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match node {
        ViewNodeIR::Element(el) => visit_element_free(el, ctx, scope, bound, out),
        ViewNodeIR::ExprText(e) => visit_expr_free(e, ctx, scope, bound, out),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            if let Some(k) = key {
                visit_expr_free(k, ctx, scope, bound, out);
            }
            for (_, v) in props {
                visit_expr_free(v, ctx, scope, bound, out);
            }
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            visit_expr_free(test, ctx, scope, bound, out);
            visit_view_free(consequent, ctx, scope, bound, out);
            if let Some(alt) = alternate {
                visit_view_free(alt, ctx, scope, bound, out);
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
            visit_expr_free(iterable, ctx, scope, bound, out);
            let mut inner = bound.clone();
            inner.insert(item_var.clone());
            inner.insert(var_ident(item_var));
            if let Some(idx) = index_var {
                inner.insert(idx.clone());
                inner.insert(var_ident(idx));
            }
            if let Some(k) = key_expr {
                visit_expr_free(k, ctx, scope, &inner, out);
            }
            if !item_stmts.is_empty() {
                let mut stmt_bound = inner.clone();
                visit_stmts_free(item_stmts, ctx, scope, &mut stmt_bound, out);
            }
            visit_view_free(item_view, ctx, scope, &inner, out);
        }
        ViewNodeIR::Block { stmts, view } => {
            let mut inner = bound.clone();
            visit_stmts_free(stmts, ctx, scope, &mut inner, out);
            visit_view_free(view, ctx, scope, &inner, out);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                visit_route_free(r, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            visit_expr_free(value, ctx, scope, bound, out);
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Navigate { to, .. } => {
            visit_expr_free(to, ctx, scope, bound, out);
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
            visit_expr_free(to, ctx, scope, bound, out);
            if let Some(dc) = dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            for (_, v) in dynamic_style {
                visit_expr_free(v, ctx, scope, bound, out);
            }
            for c in children {
                visit_view_free(c, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Canvas3D(canvas) => {
            if let Some(dc) = &canvas.dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            for (_, v) in &canvas.dynamic_style {
                visit_expr_free(v, ctx, scope, bound, out);
            }
            if let Some(fov) = &canvas.camera.fov {
                visit_expr_free(fov, ctx, scope, bound, out);
            }
            if let Some(pos) = &canvas.camera.position {
                visit_vec3_free(pos, ctx, scope, bound, out);
            }
            if let Some(target) = &canvas.camera.target {
                visit_vec3_free(target, ctx, scope, bound, out);
            }
            for child in &canvas.children {
                visit_scene_node_free(child, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::WgslCanvas(wgsl) => {
            if let Some(dc) = &wgsl.dynamic_class {
                visit_expr_free(dc, ctx, scope, bound, out);
            }
            for (_, v) in &wgsl.dynamic_style {
                visit_expr_free(v, ctx, scope, bound, out);
            }
            visit_expr_free(&wgsl.wgsl, ctx, scope, bound, out);
            for (_, val) in &wgsl.uniforms {
                visit_expr_free(val, ctx, scope, bound, out);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Empty => {}
    }
}

fn visit_route_free(
    route: &rusty_ir::RouteNode,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    visit_view_free(&route.element, ctx, scope, bound, out);
    for child in &route.children {
        visit_route_free(child, ctx, scope, bound, out);
    }
}

fn visit_vec3_free(
    vec: &Vec3IR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    visit_expr_free(&vec.x, ctx, scope, bound, out);
    visit_expr_free(&vec.y, ctx, scope, bound, out);
    visit_expr_free(&vec.z, ctx, scope, bound, out);
}

fn visit_scene_node_free(
    node: &SceneNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    match node {
        SceneNodeIR::AmbientLight { color, intensity } => {
            if let Some(c) = color {
                visit_expr_free(c, ctx, scope, bound, out);
            }
            if let Some(i) = intensity {
                visit_expr_free(i, ctx, scope, bound, out);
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
                visit_expr_free(c, ctx, scope, bound, out);
            }
            if let Some(i) = intensity {
                visit_expr_free(i, ctx, scope, bound, out);
            }
            if let Some(p) = position {
                visit_vec3_free(p, ctx, scope, bound, out);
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
            let geom_args = match geometry {
                GeometryIR::Box { args }
                | GeometryIR::Sphere { args }
                | GeometryIR::Plane { args }
                | GeometryIR::Torus { args }
                | GeometryIR::Cylinder { args } => args,
            };
            for a in geom_args {
                visit_expr_free(a, ctx, scope, bound, out);
            }
            match material {
                MaterialIR::Standard {
                    color,
                    roughness,
                    metalness,
                    wireframe,
                } => {
                    if let Some(c) = color {
                        visit_expr_free(c, ctx, scope, bound, out);
                    }
                    if let Some(r) = roughness {
                        visit_expr_free(r, ctx, scope, bound, out);
                    }
                    if let Some(m) = metalness {
                        visit_expr_free(m, ctx, scope, bound, out);
                    }
                    if let Some(w) = wireframe {
                        visit_expr_free(w, ctx, scope, bound, out);
                    }
                }
                MaterialIR::Basic { color, wireframe } => {
                    if let Some(c) = color {
                        visit_expr_free(c, ctx, scope, bound, out);
                    }
                    if let Some(w) = wireframe {
                        visit_expr_free(w, ctx, scope, bound, out);
                    }
                }
                MaterialIR::Shader { wgsl, uniforms } => {
                    visit_expr_free(wgsl, ctx, scope, bound, out);
                    for (_, val) in uniforms {
                        visit_expr_free(val, ctx, scope, bound, out);
                    }
                }
            }
            for vec in [position, rotation, scale, spin].into_iter().flatten() {
                visit_vec3_free(vec, ctx, scope, bound, out);
            }
        }
        SceneNodeIR::Group {
            position,
            rotation,
            scale,
            children,
        } => {
            for vec in [position, rotation, scale].into_iter().flatten() {
                visit_vec3_free(vec, ctx, scope, bound, out);
            }
            for child in children {
                visit_scene_node_free(child, ctx, scope, bound, out);
            }
        }
    }
}

fn visit_element_free(
    el: &ElementNode,
    ctx: &CodegenCtx,
    scope: &Scope,
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    if let Some(dc) = &el.dynamic_class {
        visit_expr_free(dc, ctx, scope, bound, out);
    }
    for (_, v) in &el.dynamic_style {
        visit_expr_free(v, ctx, scope, bound, out);
    }
    if let Some(k) = &el.key {
        visit_expr_free(k, ctx, scope, bound, out);
    }
    for (_, attr) in &el.attrs {
        if let rusty_ir::AttrValue::Dynamic(e) = attr {
            visit_expr_free(e, ctx, scope, bound, out);
        }
    }
    for ev in &el.events {
        visit_expr_free(&ev.handler, ctx, scope, bound, out);
    }
    for c in &el.children {
        visit_view_free(c, ctx, scope, bound, out);
    }
}

/// Detect whether a handler should be lowered as a 0-arg event callback (e.g., `handleAdd(event)`).
pub fn handler_is_zero_arg_event(
    handler: &rusty_ir::HandlerIR,
    event_bound_handlers: &HashSet<String>,
) -> bool {
    if handler.params.is_empty() {
        return true;
    }
    if handler.params.len() == 1 {
        let p = &handler.params[0];
        let is_any_or_event = match p.ty.as_ref() {
            None | Some(TypeIR::Any | TypeIR::Void) => true,
            Some(TypeIR::Named(name)) => is_dom_event_type_name(name),
            _ => false,
        };
        let has_prevent_default = handler
            .body
            .iter()
            .any(|s| matches!(s, StmtIR::PreventDefault));
        let bound_to_zero_arg_event = event_bound_handlers.contains(&handler.name)
            || event_bound_handlers.contains(&var_ident(&handler.name));
        if is_any_or_event && (has_prevent_default || bound_to_zero_arg_event) {
            return true;
        }
    }
    false
}

/// Collect names of handlers referenced by `Click` or `Submit` events in a view subtree.
pub fn collect_zero_arg_event_handlers(node: &ViewNodeIR, out: &mut HashSet<String>) {
    match node {
        ViewNodeIR::Element(el) => {
            for ev in &el.events {
                if matches!(
                    ev.event,
                    rusty_ir::EventKind::Click
                        | rusty_ir::EventKind::DoubleClick
                        | rusty_ir::EventKind::Submit
                        | rusty_ir::EventKind::Focus
                        | rusty_ir::EventKind::Blur
                        | rusty_ir::EventKind::MouseDown
                        | rusty_ir::EventKind::MouseUp
                        | rusty_ir::EventKind::MouseEnter
                        | rusty_ir::EventKind::MouseLeave
                        | rusty_ir::EventKind::PointerDown
                        | rusty_ir::EventKind::PointerUp
                        | rusty_ir::EventKind::PointerMove
                        | rusty_ir::EventKind::PointerCancel
                        | rusty_ir::EventKind::MouseMove
                        | rusty_ir::EventKind::Wheel
                        | rusty_ir::EventKind::ContextMenu
                        | rusty_ir::EventKind::DragStart
                        | rusty_ir::EventKind::DragOver
                        | rusty_ir::EventKind::Drop
                        | rusty_ir::EventKind::TouchStart
                        | rusty_ir::EventKind::TouchMove
                        | rusty_ir::EventKind::TouchEnd
                ) && let ExprIR::Ident(name) = &ev.handler
                {
                    out.insert(name.clone());
                    out.insert(var_ident(name));
                }
            }
            for c in &el.children {
                collect_zero_arg_event_handlers(c, out);
            }
        }
        ViewNodeIR::ComponentCall { children, .. }
        | ViewNodeIR::Fragment(children)
        | ViewNodeIR::Router { children }
        | ViewNodeIR::Link { children, .. }
        | ViewNodeIR::NavLink { children, .. }
        | ViewNodeIR::ContextProvider { children, .. } => {
            for c in children {
                collect_zero_arg_event_handlers(c, out);
            }
        }
        ViewNodeIR::Conditional {
            consequent,
            alternate,
            ..
        } => {
            collect_zero_arg_event_handlers(consequent, out);
            if let Some(alt) = alternate {
                collect_zero_arg_event_handlers(alt, out);
            }
        }
        ViewNodeIR::List { item_view, .. } => {
            collect_zero_arg_event_handlers(item_view, out);
        }
        ViewNodeIR::Block { view, .. } => {
            collect_zero_arg_event_handlers(view, out);
        }
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                collect_route_zero_arg_handlers(r, out);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::ExprText(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::Navigate { .. }
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::Empty => {}
    }
}

fn collect_route_zero_arg_handlers(route: &rusty_ir::RouteNode, out: &mut HashSet<String>) {
    collect_zero_arg_event_handlers(&route.element, out);
    for child in &route.children {
        collect_route_zero_arg_handlers(child, out);
    }
}
