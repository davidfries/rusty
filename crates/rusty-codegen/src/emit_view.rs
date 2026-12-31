use std::collections::HashSet;

use rusty_ir::{
    ArrowBody, AttrValue, Canvas3DNode, ElementNode, EventBinding, EventKind, ExprIR, GeometryIR,
    MaterialIR, SceneNodeIR, TypeIR, Vec3IR, ViewNodeIR, WgslCanvasNode,
};

use crate::emit_expr::{
    BindingInfo, CodegenCtx, Scope, VarKind, clone_preamble, collect_free_vars_expr,
    collect_free_vars_stmts, collect_free_vars_view, emit_bool_expr, emit_expr, emit_expr_as_str,
    emit_expr_owned, emit_stmts, find_reassigned_locals, infer_expr_type, is_option_expr,
    is_string_expr, wrap_optional_value,
};
use crate::emit_style::{
    dynamic_style_field, dynamic_style_field_expects_number, emit_color, emit_style_expr,
};
use crate::util::{escape_rust_string, format_f32, indent, var_ident};

/// Emit a [`ViewNodeIR`] tree as a valid Rust expression evaluating to `VNode`.
pub fn emit_view(node: &ViewNodeIR, ctx: &CodegenCtx, scope: &Scope, depth: usize) -> String {
    let pad = indent(depth);
    match node {
        ViewNodeIR::Element(el) => emit_element(el, ctx, scope, depth),
        ViewNodeIR::Text(s) => format!("{pad}text(\"{}\")", escape_rust_string(s)),
        ViewNodeIR::ExprText(e) => {
            if let ExprIR::Ident(name) = e
                && scope.get(name).is_some_and(|b| b.kind == VarKind::Children)
            {
                let rust_name = scope
                    .get(name)
                    .map(|b| b.rust_name.clone())
                    .unwrap_or_else(|| var_ident(name));
                format!("{pad}fragment({rust_name}.clone())")
            } else {
                let expr_ty = infer_expr_type(e, ctx, scope);
                let is_vnode_name = |n: &str| {
                    matches!(
                        n.strip_prefix("React.").unwrap_or(n),
                        "ReactNode" | "JSX.Element" | "ReactElement"
                    )
                };
                match expr_ty {
                    Some(TypeIR::Named(ref n)) if is_vnode_name(n) => {
                        format!("{pad}{}.clone()", emit_expr(e, ctx, scope))
                    }
                    Some(TypeIR::Option(ref inner)) if matches!(inner.as_ref(), TypeIR::Named(n) if is_vnode_name(n)) =>
                    {
                        format!(
                            "{pad}{}.clone().unwrap_or_else(empty)",
                            emit_expr(e, ctx, scope)
                        )
                    }
                    Some(TypeIR::JsonValue | TypeIR::Any) => {
                        format!(
                            "{pad}text({{ let __v = {}; __v.as_str().map(str::to_string).unwrap_or_else(|| __v.to_string()) }})",
                            emit_expr(e, ctx, scope)
                        )
                    }
                    Some(TypeIR::Option(_)) => {
                        format!(
                            "{pad}text({}.as_ref().map(|__v| format!(\"{{__v}}\")).unwrap_or_default())",
                            emit_expr(e, ctx, scope)
                        )
                    }
                    _ => format!("{pad}text(format!(\"{{}}\", {}))", emit_expr(e, ctx, scope)),
                }
            }
        }
        ViewNodeIR::ComponentCall {
            name,
            props,
            children,
            key,
        } => emit_component_call(name, props, children, key.as_ref(), ctx, scope, depth),
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            let cond = emit_bool_expr(test, ctx, scope);
            let cons = emit_view(consequent, ctx, scope, depth + 1);
            let alt = alternate
                .as_deref()
                .map(|a| emit_view(a, ctx, scope, depth + 1))
                .unwrap_or_else(|| format!("{}empty()", indent(depth + 1)));
            format!("{pad}if {cond} {{\n{cons}\n{pad}}} else {{\n{alt}\n{pad}}}")
        }
        ViewNodeIR::List {
            iterable,
            item_var,
            index_var,
            key_expr,
            item_stmts,
            item_view,
        } => emit_list(
            iterable,
            item_var,
            index_var.as_deref(),
            key_expr.as_ref(),
            item_stmts,
            item_view,
            ctx,
            scope,
            depth,
        ),
        ViewNodeIR::Block { stmts, view } => {
            let mut inner_scope = scope.child();
            let mutables = crate::emit_expr::find_reassigned_locals(stmts);
            let stmts_code =
                crate::emit_expr::emit_stmts(stmts, ctx, &mut inner_scope, &mutables, depth + 1);
            let view_code = emit_view(view, ctx, &inner_scope, depth + 1);
            if stmts_code.is_empty() {
                view_code
            } else {
                format!("{pad}{{\n{stmts_code}\n{view_code}\n{pad}}}")
            }
        }
        ViewNodeIR::Fragment(children) => {
            if children.is_empty() {
                format!("{pad}empty()")
            } else {
                let items = children
                    .iter()
                    .map(|c| emit_view(c, ctx, scope, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!("{pad}fragment(vec![\n{items},\n{pad}])")
            }
        }
        ViewNodeIR::Router { children } => {
            let items = children
                .iter()
                .map(|c| emit_view(c, ctx, scope, depth + 1))
                .collect::<Vec<_>>()
                .join(",\n");
            format!("{pad}router(vec![\n{items},\n{pad}])")
        }
        ViewNodeIR::Routes { routes } => {
            let items = routes
                .iter()
                .map(|r| emit_route_node(r, ctx, scope, depth + 1))
                .collect::<Vec<_>>()
                .join(",\n");
            format!("{pad}routes(cx, vec![\n{items},\n{pad}])")
        }
        ViewNodeIR::Link {
            to,
            style,
            dynamic_class,
            dynamic_style,
            children,
        } => {
            let to_str = emit_expr_as_str(to, ctx, scope);
            let style_expr = emit_container_style(
                "a",
                None,
                style,
                dynamic_class.as_ref(),
                dynamic_style,
                ctx,
                scope,
            );
            if children.is_empty() {
                format!("{pad}link(cx, {to_str}, {style_expr}, vec![])")
            } else {
                let items = children
                    .iter()
                    .map(|c| emit_view(c, ctx, scope, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!("{pad}link(cx, {to_str}, {style_expr}, vec![\n{items},\n{pad}])")
            }
        }
        ViewNodeIR::NavLink {
            to,
            style,
            active_style,
            dynamic_class,
            dynamic_style,
            children,
        } => {
            let to_str = emit_expr_as_str(to, ctx, scope);
            let style_expr = emit_container_style(
                "a",
                None,
                style,
                dynamic_class.as_ref(),
                dynamic_style,
                ctx,
                scope,
            );
            let active_opt = active_style
                .as_ref()
                .map(|s| format!("Some({})", emit_style_expr(s)))
                .unwrap_or_else(|| "None".to_string());
            if children.is_empty() {
                format!("{pad}nav_link(cx, {to_str}, {style_expr}, {active_opt}, vec![])")
            } else {
                let items = children
                    .iter()
                    .map(|c| emit_view(c, ctx, scope, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!(
                    "{pad}nav_link(cx, {to_str}, {style_expr}, {active_opt}, vec![\n{items},\n{pad}])"
                )
            }
        }
        ViewNodeIR::ContextProvider {
            context_name,
            value,
            children,
        } => {
            let ctx_lit = escape_rust_string(context_name);
            let val_scope = if ctx.module_mode {
                let expected = ctx
                    .contexts
                    .get(context_name)
                    .map(|c| c.value_type.clone())
                    .filter(|t| !matches!(t, TypeIR::Any));
                scope.with_expected_type(expected)
            } else {
                scope.clone()
            };
            let val_code = emit_expr_owned(value, ctx, &val_scope);
            let free = children
                .iter()
                .flat_map(|c| collect_free_vars_view(c, ctx, scope, &HashSet::new()))
                .collect::<Vec<_>>();
            let clones = clone_preamble(&free, scope);
            let inner_pad = indent(depth + 1);
            let body = if children.is_empty() {
                format!("{inner_pad}empty()")
            } else if children.len() == 1 {
                emit_view(&children[0], ctx, scope, depth + 1)
            } else {
                let items = children
                    .iter()
                    .map(|c| emit_view(c, ctx, scope, depth + 2))
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!("{inner_pad}fragment(vec![\n{items},\n{inner_pad}])")
            };
            if clones.is_empty() {
                format!(
                    "{pad}cx.provide_context(\"{ctx_lit}\", {val_code}, move |cx| {{\n{body}\n{pad}}})"
                )
            } else {
                format!(
                    "{pad}cx.provide_context(\"{ctx_lit}\", {val_code}, {{\n{inner_pad}{}\n{inner_pad}move |cx| {{\n{body}\n{inner_pad}}}\n{pad}}})",
                    clones.join(" ")
                )
            }
        }
        ViewNodeIR::Outlet => format!("{pad}outlet(cx)"),
        ViewNodeIR::Navigate { to, replace } => {
            let to_str = emit_expr_as_str(to, ctx, scope);
            format!("{pad}navigate(cx, {to_str}, {replace})")
        }
        ViewNodeIR::EscapeHatch {
            label,
            rust_code,
            fallback_note,
        } => {
            if let Some(code) = rust_code.as_deref().filter(|s| !s.trim().is_empty()) {
                format!(
                    "{pad}{{ /* escape hatch: {} */ {code} }}",
                    escape_rust_string(label)
                )
            } else {
                format!(
                    "{pad}escape_hatch(\"{}\", \"{}\")",
                    escape_rust_string(label),
                    escape_rust_string(fallback_note)
                )
            }
        }
        ViewNodeIR::Canvas3D(node) => emit_canvas_3d(node, ctx, scope, depth),
        ViewNodeIR::WgslCanvas(node) => emit_wgsl_canvas(node, ctx, scope, depth),
        ViewNodeIR::Empty => format!("{pad}empty()"),
    }
}

fn emit_route_node(
    r: &rusty_ir::RouteNode,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let r_pad = indent(depth);
    let path_str = if r.index && r.path.is_empty() {
        ""
    } else {
        &r.path
    };
    let path = escape_rust_string(path_str);
    let free = collect_free_vars_view(&r.element, ctx, scope, &HashSet::new());
    let clones = clone_preamble(&free, scope);
    let body = emit_view(&r.element, ctx, scope, depth + 1);
    let builder_closure = if clones.is_empty() {
        format!("move |cx| {{\n{body}\n{r_pad}}}")
    } else {
        let clone_lines = clones
            .iter()
            .map(|c| format!("{}{c}", indent(depth + 1)))
            .collect::<Vec<_>>()
            .join("\n");
        let body_pad = indent(depth + 1);
        format!("{{\n{clone_lines}\n{body_pad}move |cx| {{\n{body}\n{body_pad}}}\n{r_pad}}}")
    };

    if r.children.is_empty() {
        format!("{r_pad}route(\"{path}\", {builder_closure})")
    } else {
        let child_items = r
            .children
            .iter()
            .map(|c| emit_route_node(c, ctx, scope, depth + 1))
            .collect::<Vec<_>>()
            .join(",\n");
        format!(
            "{r_pad}route_with_children(\"{path}\", {builder_closure}, vec![\n{child_items},\n{r_pad}])"
        )
    }
}

fn emit_container_style(
    tag: &str,
    id_attr: Option<&str>,
    style: &rusty_style::NativeStyle,
    dynamic_class: Option<&ExprIR>,
    dynamic_style: &[(String, ExprIR)],
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let base_style = emit_style_expr(style);
    let with_class = if let Some(dc) = dynamic_class {
        let dc_str = emit_expr_as_str(dc, ctx, scope);
        let class_call = if let Some(id) = id_attr {
            format!(
                "cx.style_classes_with_id(\"{}\", Some(\"{}\"), {dc_str})",
                escape_rust_string(tag),
                escape_rust_string(id)
            )
        } else {
            format!(
                "cx.style_classes(\"{}\", {dc_str})",
                escape_rust_string(tag)
            )
        };
        if style.is_default() {
            class_call
        } else {
            format!("{class_call}.merge(&{base_style})")
        }
    } else {
        base_style
    };
    if dynamic_style.is_empty() {
        with_class
    } else {
        let entries = dynamic_style
            .iter()
            .map(|(k, v)| {
                format!(
                    "(\"{}\", format!(\"{{}}\", {}))",
                    escape_rust_string(k),
                    emit_expr(v, ctx, scope)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("merge_dynamic_style({with_class}, &[{entries}])")
    }
}

fn emit_f32_expr(expr: &ExprIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    format!("(({}) as f32)", emit_expr(expr, ctx, scope))
}

fn emit_f32_arg(
    args: &[ExprIR],
    idx: usize,
    default: f32,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    args.get(idx)
        .map(|e| emit_f32_expr(e, ctx, scope))
        .unwrap_or_else(|| format_f32(default))
}

fn emit_u32_arg(
    args: &[ExprIR],
    idx: usize,
    default: u32,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    args.get(idx)
        .map(|e| format!("(({}) as u32)", emit_expr(e, ctx, scope)))
        .unwrap_or_else(|| format!("{default}_u32"))
}

fn emit_vec3(vec: Option<&Vec3IR>, default: [f32; 3], ctx: &CodegenCtx, scope: &Scope) -> String {
    if let Some(v) = vec {
        format!(
            "[{}, {}, {}]",
            emit_f32_expr(&v.x, ctx, scope),
            emit_f32_expr(&v.y, ctx, scope),
            emit_f32_expr(&v.z, ctx, scope),
        )
    } else {
        format!(
            "[{}, {}, {}]",
            format_f32(default[0]),
            format_f32(default[1]),
            format_f32(default[2]),
        )
    }
}

fn emit_color_expr(expr: Option<&ExprIR>, ctx: &CodegenCtx, scope: &Scope) -> String {
    match expr {
        None => "Color::WHITE".to_string(),
        Some(ExprIR::StringLit(s)) => {
            format!(
                "parse_color(\"{}\").unwrap_or(Color::WHITE)",
                escape_rust_string(s)
            )
        }
        Some(other) => {
            format!(
                "parse_color(&format!(\"{{}}\", {})).unwrap_or(Color::WHITE)",
                emit_expr(other, ctx, scope)
            )
        }
    }
}

fn emit_uniforms(uniforms: &[(String, ExprIR)], ctx: &CodegenCtx, scope: &Scope) -> String {
    if uniforms.is_empty() {
        return "vec![]".to_string();
    }
    let items = uniforms
        .iter()
        .map(|(name, expr)| {
            format!(
                "(\"{}\".to_string(), {})",
                escape_rust_string(name),
                emit_f32_expr(expr, ctx, scope)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("vec![{items}]")
}

fn emit_geometry(geometry: &GeometryIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match geometry {
        GeometryIR::Box { args } => format!(
            "Geometry3D::Box {{ width: {}, height: {}, depth: {} }}",
            emit_f32_arg(args, 0, 1.0, ctx, scope),
            emit_f32_arg(args, 1, 1.0, ctx, scope),
            emit_f32_arg(args, 2, 1.0, ctx, scope),
        ),
        GeometryIR::Sphere { args } => format!(
            "Geometry3D::Sphere {{ radius: {}, width_segments: {}, height_segments: {} }}",
            emit_f32_arg(args, 0, 1.0, ctx, scope),
            emit_u32_arg(args, 1, 24, ctx, scope),
            emit_u32_arg(args, 2, 16, ctx, scope),
        ),
        GeometryIR::Plane { args } => format!(
            "Geometry3D::Plane {{ width: {}, height: {} }}",
            emit_f32_arg(args, 0, 10.0, ctx, scope),
            emit_f32_arg(args, 1, 10.0, ctx, scope),
        ),
        GeometryIR::Torus { args } => format!(
            "Geometry3D::Torus {{ radius: {}, tube: {}, radial_segments: {}, tubular_segments: {} }}",
            emit_f32_arg(args, 0, 1.0, ctx, scope),
            emit_f32_arg(args, 1, 0.35, ctx, scope),
            emit_u32_arg(args, 2, 16, ctx, scope),
            emit_u32_arg(args, 3, 48, ctx, scope),
        ),
        GeometryIR::Cylinder { args } => format!(
            "Geometry3D::Cylinder {{ radius_top: {}, radius_bottom: {}, height: {}, radial_segments: {} }}",
            emit_f32_arg(args, 0, 0.5, ctx, scope),
            emit_f32_arg(args, 1, 0.5, ctx, scope),
            emit_f32_arg(args, 2, 1.5, ctx, scope),
            emit_u32_arg(args, 3, 24, ctx, scope),
        ),
    }
}

fn emit_material(material: &MaterialIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    match material {
        MaterialIR::Standard {
            color,
            roughness,
            metalness,
            wireframe,
        } => format!(
            "Material3D::Standard {{ color: {}, roughness: {}, metalness: {}, wireframe: {} }}",
            emit_color_expr(color.as_ref(), ctx, scope),
            roughness
                .as_ref()
                .map(|e| emit_f32_expr(e, ctx, scope))
                .unwrap_or_else(|| format_f32(0.5)),
            metalness
                .as_ref()
                .map(|e| emit_f32_expr(e, ctx, scope))
                .unwrap_or_else(|| format_f32(0.1)),
            wireframe
                .as_ref()
                .map(|e| emit_bool_expr(e, ctx, scope))
                .unwrap_or_else(|| "false".to_string()),
        ),
        MaterialIR::Basic { color, wireframe } => format!(
            "Material3D::Basic {{ color: {}, wireframe: {} }}",
            emit_color_expr(color.as_ref(), ctx, scope),
            wireframe
                .as_ref()
                .map(|e| emit_bool_expr(e, ctx, scope))
                .unwrap_or_else(|| "false".to_string()),
        ),
        MaterialIR::Shader { wgsl, uniforms } => format!(
            "Material3D::Shader {{ wgsl: format!(\"{{}}\", {}), uniforms: {} }}",
            emit_expr(wgsl, ctx, scope),
            emit_uniforms(uniforms, ctx, scope),
        ),
    }
}

fn emit_scene_node(node: &SceneNodeIR, ctx: &CodegenCtx, scope: &Scope, depth: usize) -> String {
    let pad = indent(depth);
    match node {
        SceneNodeIR::AmbientLight { color, intensity } => format!(
            "{pad}SceneObject::AmbientLight {{ color: {}, intensity: {} }}",
            emit_color_expr(color.as_ref(), ctx, scope),
            intensity
                .as_ref()
                .map(|e| emit_f32_expr(e, ctx, scope))
                .unwrap_or_else(|| format_f32(0.5)),
        ),
        SceneNodeIR::DirectionalLight {
            color,
            intensity,
            position,
        } => format!(
            "{pad}SceneObject::DirectionalLight {{ color: {}, intensity: {}, position: {} }}",
            emit_color_expr(color.as_ref(), ctx, scope),
            intensity
                .as_ref()
                .map(|e| emit_f32_expr(e, ctx, scope))
                .unwrap_or_else(|| format_f32(1.0)),
            emit_vec3(position.as_ref(), [5.0, 8.0, 5.0], ctx, scope),
        ),
        SceneNodeIR::PointLight {
            color,
            intensity,
            position,
        } => format!(
            "{pad}SceneObject::PointLight {{ color: {}, intensity: {}, position: {} }}",
            emit_color_expr(color.as_ref(), ctx, scope),
            intensity
                .as_ref()
                .map(|e| emit_f32_expr(e, ctx, scope))
                .unwrap_or_else(|| format_f32(1.0)),
            emit_vec3(position.as_ref(), [0.0, 0.0, 0.0], ctx, scope),
        ),
        SceneNodeIR::Mesh {
            geometry,
            material,
            position,
            rotation,
            scale,
            spin,
        } => format!(
            "{pad}SceneObject::Mesh {{ geometry: {}, material: {}, position: {}, rotation: {}, scale: {}, spin: {} }}",
            emit_geometry(geometry, ctx, scope),
            emit_material(material, ctx, scope),
            emit_vec3(position.as_ref(), [0.0, 0.0, 0.0], ctx, scope),
            emit_vec3(rotation.as_ref(), [0.0, 0.0, 0.0], ctx, scope),
            emit_vec3(scale.as_ref(), [1.0, 1.0, 1.0], ctx, scope),
            emit_vec3(spin.as_ref(), [0.0, 0.0, 0.0], ctx, scope),
        ),
        SceneNodeIR::Group {
            position,
            rotation,
            scale,
            children,
        } => {
            let pos = emit_vec3(position.as_ref(), [0.0, 0.0, 0.0], ctx, scope);
            let rot = emit_vec3(rotation.as_ref(), [0.0, 0.0, 0.0], ctx, scope);
            let scl = emit_vec3(scale.as_ref(), [1.0, 1.0, 1.0], ctx, scope);
            if children.is_empty() {
                format!(
                    "{pad}SceneObject::Group {{ position: {pos}, rotation: {rot}, scale: {scl}, children: vec![] }}"
                )
            } else {
                let inner_pad = indent(depth + 1);
                let items = children
                    .iter()
                    .map(|c| emit_scene_node(c, ctx, scope, depth + 2))
                    .collect::<Vec<_>>()
                    .join(",\n");
                format!(
                    "{pad}SceneObject::Group {{\n{inner_pad}position: {pos},\n{inner_pad}rotation: {rot},\n{inner_pad}scale: {scl},\n{inner_pad}children: vec![\n{items},\n{inner_pad}],\n{pad}}}"
                )
            }
        }
    }
}

fn emit_canvas_3d(node: &Canvas3DNode, ctx: &CodegenCtx, scope: &Scope, depth: usize) -> String {
    let pad = indent(depth);
    let inner_pad = indent(depth + 1);
    let style_expr = emit_container_style(
        "canvas",
        None,
        &node.style,
        node.dynamic_class.as_ref(),
        &node.dynamic_style,
        ctx,
        scope,
    );
    let fov = node
        .camera
        .fov
        .as_ref()
        .map(|e| emit_f32_expr(e, ctx, scope))
        .unwrap_or_else(|| format_f32(50.0));
    let cam_pos = emit_vec3(node.camera.position.as_ref(), [0.0, 0.0, 5.0], ctx, scope);
    let cam_target = emit_vec3(node.camera.target.as_ref(), [0.0, 0.0, 0.0], ctx, scope);
    let bg = node
        .background
        .map(emit_color)
        .unwrap_or_else(|| "Color::BLACK".to_string());
    let nodes = if node.children.is_empty() {
        "vec![]".to_string()
    } else {
        let items = node
            .children
            .iter()
            .map(|c| emit_scene_node(c, ctx, scope, depth + 2))
            .collect::<Vec<_>>()
            .join(",\n");
        format!("vec![\n{items},\n{inner_pad}]")
    };
    format!(
        "{pad}canvas_3d(\n{inner_pad}{style_expr},\n{inner_pad}Scene3D {{\n{inner_pad}    camera: Camera3D {{ fov_deg: {fov}, position: {cam_pos}, target: {cam_target} }},\n{inner_pad}    background: {bg},\n{inner_pad}    orbit_controls: {},\n{inner_pad}    nodes: {nodes},\n{inner_pad}}},\n{pad})",
        node.orbit_controls
    )
}

fn emit_wgsl_canvas(
    node: &WgslCanvasNode,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let inner_pad = indent(depth + 1);
    let style_expr = emit_container_style(
        "canvas",
        None,
        &node.style,
        node.dynamic_class.as_ref(),
        &node.dynamic_style,
        ctx,
        scope,
    );
    let wgsl = emit_expr(&node.wgsl, ctx, scope);
    let vertex = escape_rust_string(&node.vertex_entry);
    let fragment = escape_rust_string(&node.fragment_entry);
    let uniforms = emit_uniforms(&node.uniforms, ctx, scope);
    format!(
        "{pad}wgsl_canvas(\n{inner_pad}{style_expr},\n{inner_pad}WgslProgram {{\n{inner_pad}    wgsl: format!(\"{{}}\", {wgsl}),\n{inner_pad}    vertex_entry: \"{vertex}\".to_string(),\n{inner_pad}    fragment_entry: \"{fragment}\".to_string(),\n{inner_pad}    uniforms: {uniforms},\n{inner_pad}}},\n{pad})"
    )
}

fn emit_element(el: &ElementNode, ctx: &CodegenCtx, scope: &Scope, depth: usize) -> String {
    let pad = indent(depth);
    let inner_pad = indent(depth + 1);
    let mut lines = vec![format!("{pad}el(\"{}\")", escape_rust_string(&el.tag))];

    if let Some(dc) = &el.dynamic_class {
        let dc_str = emit_expr_as_str(dc, ctx, scope);
        let class_call = if let Some(id) = &el.id_attr {
            format!(
                "cx.style_classes_with_id(\"{}\", Some(\"{}\"), {dc_str})",
                escape_rust_string(&el.tag),
                escape_rust_string(id)
            )
        } else {
            format!(
                "cx.style_classes(\"{}\", {dc_str})",
                escape_rust_string(&el.tag)
            )
        };
        if el.style.is_default() {
            lines.push(format!("{inner_pad}.merge_style({class_call})"));
        } else {
            lines.push(format!("{inner_pad}.style({class_call})"));
            lines.push(format!(
                "{inner_pad}.merge_style({})",
                emit_style_expr(&el.style)
            ));
        }
    } else if !el.style.is_default() {
        lines.push(format!("{inner_pad}.style({})", emit_style_expr(&el.style)));
    }

    let mut dyn_style_fields = Vec::new();
    let mut dyn_style_generic = Vec::new();
    for (prop, val) in &el.dynamic_style {
        let val_code = emit_expr(val, ctx, scope);
        let skip_typed =
            dynamic_style_field_expects_number(prop) && is_string_expr(val, ctx, scope);
        if !skip_typed && let Some(field) = dynamic_style_field(prop, &val_code) {
            dyn_style_fields.push(field);
        } else {
            dyn_style_generic.push(format!(
                "(\"{}\", format!(\"{{}}\", {val_code}))",
                escape_rust_string(prop)
            ));
        }
    }
    if !dyn_style_fields.is_empty() {
        lines.push(format!(
            "{inner_pad}.merge_style(NativeStyle {{ {}, ..NativeStyle::default() }})",
            dyn_style_fields.join(", ")
        ));
    }
    if !dyn_style_generic.is_empty() {
        lines.push(format!(
            "{inner_pad}.merge_style(merge_dynamic_style(NativeStyle::default(), &[{}]))",
            dyn_style_generic.join(", ")
        ));
    }

    if let Some(key) = &el.key {
        let key_expr = emit_expr(key, ctx, scope);
        lines.push(format!(
            "{inner_pad}.key(format!(\"{{}}\", {key_expr}).as_str())"
        ));
    }

    if ctx.has_css_rules
        && let Some(cls) = el.static_class.as_deref().filter(|s| !s.trim().is_empty())
        && !el.attrs.iter().any(|(k, _)| k == "class")
    {
        lines.push(format!(
            "{inner_pad}.attr(\"class\", \"{}\")",
            escape_rust_string(cls)
        ));
    }

    for (attr_name, attr_val) in &el.attrs {
        lines.push(format!(
            "{inner_pad}{}",
            emit_attr(attr_name, attr_val, ctx, scope)
        ));
    }

    for ev in &el.events {
        lines.push(format!(
            "{inner_pad}{}",
            emit_event(ev, ctx, scope, depth + 1)
        ));
    }

    if !el.children.is_empty() {
        let children_code = el
            .children
            .iter()
            .map(|c| emit_view(c, ctx, scope, depth + 2))
            .collect::<Vec<_>>()
            .join(",\n");
        lines.push(format!(
            "{inner_pad}.children(vec![\n{children_code},\n{inner_pad}])"
        ));
    }

    lines.push(format!("{inner_pad}.build()"));
    lines.join("\n")
}

fn emit_attr(name: &str, value: &AttrValue, ctx: &CodegenCtx, scope: &Scope) -> String {
    match name {
        "value" => match value {
            AttrValue::Static(s) => format!(".value(\"{}\")", escape_rust_string(s)),
            AttrValue::Dynamic(e) => format!(".value({})", emit_expr_as_str(e, ctx, scope)),
            AttrValue::Bool(b) => format!(".value(\"{b}\")"),
        },
        "placeholder" => match value {
            AttrValue::Static(s) => format!(".placeholder(\"{}\")", escape_rust_string(s)),
            AttrValue::Dynamic(e) => format!(".placeholder({})", emit_expr_as_str(e, ctx, scope)),
            AttrValue::Bool(b) => format!(".placeholder(\"{b}\")"),
        },
        "type" => match value {
            AttrValue::Static(s) => format!(".input_type(\"{}\")", escape_rust_string(s)),
            AttrValue::Dynamic(e) => format!(".input_type({})", emit_expr_as_str(e, ctx, scope)),
            AttrValue::Bool(b) => format!(".input_type(\"{b}\")"),
        },
        "disabled" => match value {
            AttrValue::Bool(b) => format!(".disabled({b})"),
            AttrValue::Dynamic(e) => format!(".disabled({})", emit_bool_expr(e, ctx, scope)),
            AttrValue::Static(_) => ".disabled(true)".to_string(),
        },
        "checked" => match value {
            AttrValue::Bool(b) => format!(".checked({b})"),
            AttrValue::Dynamic(e) => format!(".checked({})", emit_bool_expr(e, ctx, scope)),
            AttrValue::Static(_) => ".checked(true)".to_string(),
        },
        "tabIndex" | "tabindex" => match value {
            AttrValue::Static(s) => {
                let n = s.trim().parse::<i32>().unwrap_or(0);
                format!(".tab_index({n})")
            }
            AttrValue::Dynamic(e) => format!(".tab_index(({}) as i32)", emit_expr(e, ctx, scope)),
            AttrValue::Bool(b) => format!(".tab_index({})", if *b { 0 } else { -1 }),
        },
        _ => {
            let k = escape_rust_string(name);
            match value {
                AttrValue::Static(s) => format!(".attr(\"{k}\", \"{}\")", escape_rust_string(s)),
                AttrValue::Bool(b) => format!(".attr(\"{k}\", \"{b}\")"),
                AttrValue::Dynamic(e) => {
                    format!(".attr(\"{k}\", {})", emit_expr_as_str(e, ctx, scope))
                }
            }
        }
    }
}

fn emit_event(ev: &EventBinding, ctx: &CodegenCtx, scope: &Scope, depth: usize) -> String {
    let _ = depth;
    if ev.event == EventKind::Scroll {
        let closure = match &ev.handler {
            ExprIR::ArrowFn { params, body, .. } => {
                let mut bound = HashSet::new();
                let mut inner_scope = scope.child();
                let mut param_bindings = Vec::new();
                if let Some(p) = params.first() {
                    let rp = var_ident(&p.name);
                    bound.insert(p.name.clone());
                    bound.insert(rp.clone());
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: rp.clone(),
                            kind: VarKind::LambdaParam,
                            ty: Some(TypeIR::Number),
                            is_fetch_response: false,
                        },
                    );
                    param_bindings.push(format!("let {rp} = __sx as f64;"));
                }
                if let Some(p) = params.get(1) {
                    let rp = var_ident(&p.name);
                    bound.insert(p.name.clone());
                    bound.insert(rp.clone());
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: rp.clone(),
                            kind: VarKind::LambdaParam,
                            ty: Some(TypeIR::Number),
                            is_fetch_response: false,
                        },
                    );
                    param_bindings.push(format!("let {rp} = __sy as f64;"));
                }
                let free = match body {
                    ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
                    ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
                };
                let clones = clone_preamble(&free, scope);
                let body_code = match body {
                    ArrowBody::Expr(e) => format!("{};", emit_expr(e, ctx, &inner_scope)),
                    ArrowBody::Block(stmts) => {
                        let mutables = find_reassigned_locals(stmts);
                        emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 0)
                    }
                };
                let inner = if param_bindings.is_empty() {
                    body_code
                } else if body_code.is_empty() {
                    param_bindings.join(" ")
                } else {
                    format!("{} {body_code}", param_bindings.join(" "))
                };
                if clones.is_empty() {
                    format!("move |__sx: f32, __sy: f32| {{ {inner} }}")
                } else {
                    format!(
                        "{{ {} move |__sx: f32, __sy: f32| {{ {inner} }} }}",
                        clones.join(" ")
                    )
                }
            }
            ExprIR::Ident(name) => {
                let binding = scope.get(name);
                let rust_name = binding
                    .map(|b| b.rust_name.clone())
                    .unwrap_or_else(|| var_ident(name));
                let is_zero_arg = binding.is_some_and(|b| {
                    matches!(
                        b.kind,
                        VarKind::Handler { param_count: 0, .. }
                            | VarKind::CallbackVar { param_count: 0 }
                    )
                });
                let call_stmt = if is_zero_arg {
                    format!("{rust_name}.call(());")
                } else {
                    format!("{rust_name}.call((__sx as f64, __sy as f64));")
                };
                if binding.is_some() {
                    format!(
                        "{{ let {rust_name} = {rust_name}.clone(); move |__sx: f32, __sy: f32| {{ {call_stmt} }} }}"
                    )
                } else {
                    format!("move |__sx: f32, __sy: f32| {{ {call_stmt} }}")
                }
            }
            other => {
                let free = collect_free_vars_expr(other, ctx, scope, &HashSet::new());
                let clones = clone_preamble(&free, scope);
                let code = emit_expr(other, ctx, scope);
                if clones.is_empty() {
                    format!("move |__sx: f32, __sy: f32| {{ {code}; }}")
                } else {
                    format!(
                        "{{ {} move |__sx: f32, __sy: f32| {{ {code}; }} }}",
                        clones.join(" ")
                    )
                }
            }
        };
        return format!(".on_scroll({closure})");
    }
    let uses_checked = ev.event == EventKind::Change && expr_uses_event_checked(&ev.handler);
    let builder_method = if uses_checked {
        "on_change_checked"
    } else {
        match ev.event {
            EventKind::Click => "on_click",
            EventKind::DoubleClick => "on_double_click",
            EventKind::Submit => "on_submit",
            EventKind::Change | EventKind::Input => "on_change",
            EventKind::KeyDown => "on_key_down",
            EventKind::KeyUp => "on_key_up",
            EventKind::Focus => "on_focus",
            EventKind::Blur => "on_blur",
            EventKind::MouseDown => "on_mouse_down",
            EventKind::MouseUp => "on_mouse_up",
            EventKind::MouseEnter => "on_mouse_enter",
            EventKind::MouseLeave => "on_mouse_leave",
            EventKind::PointerDown => "on_pointer_down",
            EventKind::PointerUp => "on_pointer_up",
            EventKind::PointerMove => "on_pointer_move",
            EventKind::PointerCancel => "on_pointer_cancel",
            EventKind::MouseMove => "on_mouse_move",
            EventKind::Wheel => "on_wheel",
            EventKind::ContextMenu => "on_context_menu",
            EventKind::DragStart => "on_drag_start",
            EventKind::DragOver => "on_drag_over",
            EventKind::Drop => "on_drop",
            EventKind::TouchStart => "on_touch_start",
            EventKind::TouchMove => "on_touch_move",
            EventKind::TouchEnd => "on_touch_end",
            EventKind::KeyPress => "on_key_press",
            EventKind::Scroll => unreachable!(),
        }
    };
    let takes_string = !uses_checked
        && matches!(
            ev.event,
            EventKind::Change
                | EventKind::Input
                | EventKind::KeyDown
                | EventKind::KeyUp
                | EventKind::KeyPress
        );
    let is_key_event = matches!(
        ev.event,
        EventKind::KeyDown | EventKind::KeyUp | EventKind::KeyPress
    );
    let arg_name = if uses_checked {
        "__checked"
    } else if is_key_event {
        "__key"
    } else {
        "__val"
    };

    let closure = match &ev.handler {
        ExprIR::ArrowFn { params, body, .. } => {
            let mut bound = HashSet::new();
            let mut inner_scope = scope.child();
            inner_scope.in_async = false;
            let mut event_preamble = String::new();
            if uses_checked {
                inner_scope.event_checked_var = Some(arg_name.to_string());
                if let Some(p) = params.first() {
                    bound.insert(p.name.clone());
                    bound.insert(var_ident(&p.name));
                }
            } else if takes_string {
                if is_key_event {
                    inner_scope.event_key_var = Some(arg_name.to_string());
                } else {
                    inner_scope.event_value_var = Some(arg_name.to_string());
                }
                if let Some(p) = params.first() {
                    let rp = var_ident(&p.name);
                    bound.insert(p.name.clone());
                    bound.insert(rp.clone());
                    if !is_key_event && arrow_body_uses_event_target(body, &p.name) {
                        event_preamble =
                            format!("let mut {rp} = ChangeEvent::from_value({arg_name}.clone()); ");
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: rp,
                                kind: VarKind::LambdaParam,
                                ty: Some(TypeIR::Named("ChangeEvent".to_string())),
                                is_fetch_response: false,
                            },
                        );
                    } else {
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: arg_name.to_string(),
                                kind: VarKind::LambdaParam,
                                ty: Some(TypeIR::String),
                                is_fetch_response: false,
                            },
                        );
                    }
                }
            } else if let Some(p) = params.first() {
                let rp = var_ident(&p.name);
                bound.insert(p.name.clone());
                bound.insert(rp.clone());
                if arrow_body_mentions_ident(body, &p.name) {
                    event_preamble = format!("let mut {rp} = DomEvent::default(); ");
                    inner_scope.insert(
                        p.name.clone(),
                        BindingInfo {
                            rust_name: rp,
                            kind: VarKind::LambdaParam,
                            ty: Some(TypeIR::Named("DomEvent".to_string())),
                            is_fetch_response: false,
                        },
                    );
                }
            }
            let free = match body {
                ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
                ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
            };
            let clones = clone_preamble(&free, scope);
            let body_code = match body {
                ArrowBody::Expr(e) => format!("{};", emit_expr(e, ctx, &inner_scope)),
                ArrowBody::Block(stmts) => {
                    let mutables = find_reassigned_locals(stmts);
                    emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 0)
                }
            };
            let sig = if uses_checked {
                format!("move |{arg_name}: bool|")
            } else if takes_string {
                format!("move |{arg_name}: String|")
            } else {
                "move ||".to_string()
            };
            if clones.is_empty() {
                format!("{sig} {{ {event_preamble}{body_code} }}")
            } else {
                format!(
                    "{{ {} {sig} {{ {event_preamble}{body_code} }} }}",
                    clones.join(" ")
                )
            }
        }
        ExprIR::Ident(name) => {
            let binding = scope.get(name);
            let rust_name = binding
                .map(|b| b.rust_name.clone())
                .unwrap_or_else(|| var_ident(name));
            let is_setter = binding.is_some_and(|b| b.kind == VarKind::Setter);
            let call_stmt = if is_setter {
                if uses_checked || takes_string {
                    format!("{rust_name}.set({arg_name});")
                } else {
                    format!("{rust_name}.set(());")
                }
            } else if uses_checked || takes_string {
                format!("{rust_name}.call({arg_name});")
            } else {
                format!("{rust_name}.call(());")
            };
            let sig = if uses_checked {
                format!("move |{arg_name}: bool|")
            } else if takes_string {
                format!("move |{arg_name}: String|")
            } else {
                "move ||".to_string()
            };
            if binding.is_some() {
                format!("{{ let {rust_name} = {rust_name}.clone(); {sig} {{ {call_stmt} }} }}")
            } else {
                format!("{sig} {{ {call_stmt} }}")
            }
        }
        other => {
            let free = collect_free_vars_expr(other, ctx, scope, &HashSet::new());
            let clones = clone_preamble(&free, scope);
            let mut inner_scope = scope.child();
            if uses_checked {
                inner_scope.event_checked_var = Some(arg_name.to_string());
            } else if takes_string {
                if is_key_event {
                    inner_scope.event_key_var = Some(arg_name.to_string());
                } else {
                    inner_scope.event_value_var = Some(arg_name.to_string());
                }
            }
            let code = emit_expr(other, ctx, &inner_scope);
            let sig = if uses_checked {
                format!("move |{arg_name}: bool|")
            } else if takes_string {
                format!("move |{arg_name}: String|")
            } else {
                "move ||".to_string()
            };
            if clones.is_empty() {
                format!("{sig} {{ {code}; }}")
            } else {
                format!("{{ {} {sig} {{ {code}; }} }}", clones.join(" "))
            }
        }
    };

    let _ = depth;
    format!(".{builder_method}({closure})")
}

fn arrow_body_mentions_ident(body: &ArrowBody, target: &str) -> bool {
    let target_rust = var_ident(target);
    match body {
        ArrowBody::Expr(e) => expr_mentions_ident(e, target, &target_rust, &HashSet::new()),
        ArrowBody::Block(stmts) => {
            stmts_mention_ident(stmts, target, &target_rust, &mut HashSet::new())
        }
    }
}

fn expr_mentions_ident(
    expr: &ExprIR,
    target: &str,
    target_rust: &str,
    shadowed: &HashSet<String>,
) -> bool {
    match expr {
        ExprIR::Ident(name) => {
            (name == target || var_ident(name) == target_rust)
                && !shadowed.contains(name)
                && !shadowed.contains(&var_ident(name))
        }
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Spread(object)
        | ExprIR::InstanceOf { expr: object, .. }
        | ExprIR::Await(object)
        | ExprIR::Delete(object)
        | ExprIR::Update { target: object, .. } => {
            expr_mentions_ident(object, target, target_rust, shadowed)
        }
        ExprIR::Index { object, index } => {
            expr_mentions_ident(object, target, target_rust, shadowed)
                || expr_mentions_ident(index, target, target_rust, shadowed)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_mentions_ident(left, target, target_rust, shadowed)
                || expr_mentions_ident(right, target, target_rust, shadowed)
        }
        ExprIR::Assign {
            target: lhs, value, ..
        } => {
            expr_mentions_ident(lhs, target, target_rust, shadowed)
                || expr_mentions_ident(value, target, target_rust, shadowed)
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_mentions_ident(test, target, target_rust, shadowed)
                || expr_mentions_ident(consequent, target, target_rust, shadowed)
                || expr_mentions_ident(alternate, target, target_rust, shadowed)
        }
        ExprIR::Template(parts) => parts.iter().any(|p| {
            matches!(p, rusty_ir::TemplatePart::Expr(e) if expr_mentions_ident(e, target, target_rust, shadowed))
        }),
        ExprIR::ArrayLit(items) => items.iter().any(|item| match item {
            rusty_ir::SpreadItem::Item(e) | rusty_ir::SpreadItem::Spread(e) => {
                expr_mentions_ident(e, target, target_rust, shadowed)
            }
        }),
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            spread
                .as_deref()
                .is_some_and(|s| expr_mentions_ident(s, target, target_rust, shadowed))
                || extra_spreads
                    .iter()
                    .any(|s| expr_mentions_ident(s, target, target_rust, shadowed))
                || fields
                    .iter()
                    .any(|f| expr_mentions_ident(&f.value, target, target_rust, shadowed))
                || computed_fields.iter().any(|(k, v)| {
                    expr_mentions_ident(k, target, target_rust, shadowed)
                        || expr_mentions_ident(v, target, target_rust, shadowed)
                })
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            expr_mentions_ident(callee, target, target_rust, shadowed)
                || args
                    .iter()
                    .any(|a| expr_mentions_ident(a, target, target_rust, shadowed))
        }
        ExprIR::SuperCall(args) => args
            .iter()
            .any(|a| expr_mentions_ident(a, target, target_rust, shadowed)),
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_mentions_ident(receiver, target, target_rust, shadowed)
                || args
                    .iter()
                    .any(|a| expr_mentions_ident(a, target, target_rust, shadowed))
        }
        ExprIR::OptionalChain { object, op } => {
            expr_mentions_ident(object, target, target_rust, shadowed)
                || match op {
                    rusty_ir::OptionalChainOp::Member(_) => false,
                    rusty_ir::OptionalChainOp::Index(i) => {
                        expr_mentions_ident(i, target, target_rust, shadowed)
                    }
                    rusty_ir::OptionalChainOp::Call(args)
                    | rusty_ir::OptionalChainOp::MethodCall { args, .. } => args
                        .iter()
                        .any(|a| expr_mentions_ident(a, target, target_rust, shadowed)),
                }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            let mut inner = shadowed.clone();
            for p in params {
                inner.insert(p.name.clone());
                inner.insert(var_ident(&p.name));
            }
            match body {
                ArrowBody::Expr(e) => expr_mentions_ident(e, target, target_rust, &inner),
                ArrowBody::Block(stmts) => stmts_mention_ident(stmts, target, target_rust, &mut inner),
            }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            expr_mentions_ident(url, target, target_rust, shadowed)
                || headers
                    .as_deref()
                    .is_some_and(|h| expr_mentions_ident(h, target, target_rust, shadowed))
                || body
                    .as_deref()
                    .is_some_and(|b| expr_mentions_ident(b, target, target_rust, shadowed))
        }
        ExprIR::Jsx(view) => view_mentions_ident(view, target, target_rust, shadowed),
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
        | ExprIR::Unsupported { .. } => false,
    }
}

fn stmts_mention_ident(
    stmts: &[rusty_ir::StmtIR],
    target: &str,
    target_rust: &str,
    shadowed: &mut HashSet<String>,
) -> bool {
    for stmt in stmts {
        match stmt {
            rusty_ir::StmtIR::Let { name, init, .. } => {
                if expr_mentions_ident(init, target, target_rust, shadowed) {
                    return true;
                }
                shadowed.insert(name.clone());
                shadowed.insert(var_ident(name));
            }
            rusty_ir::StmtIR::Assign {
                target: lhs, value, ..
            } => {
                if expr_mentions_ident(lhs, target, target_rust, shadowed)
                    || expr_mentions_ident(value, target, target_rust, shadowed)
                {
                    return true;
                }
            }
            rusty_ir::StmtIR::Expr(e)
            | rusty_ir::StmtIR::Return(Some(e))
            | rusty_ir::StmtIR::Throw(e) => {
                if expr_mentions_ident(e, target, target_rust, shadowed) {
                    return true;
                }
            }
            rusty_ir::StmtIR::If {
                test,
                consequent,
                alternate,
            } => {
                if expr_mentions_ident(test, target, target_rust, shadowed) {
                    return true;
                }
                let mut cons_shadow = shadowed.clone();
                if stmts_mention_ident(consequent, target, target_rust, &mut cons_shadow) {
                    return true;
                }
                if let Some(alt) = alternate {
                    let mut alt_shadow = shadowed.clone();
                    if stmts_mention_ident(alt, target, target_rust, &mut alt_shadow) {
                        return true;
                    }
                }
            }
            rusty_ir::StmtIR::While { test, body } => {
                if expr_mentions_ident(test, target, target_rust, shadowed) {
                    return true;
                }
                let mut inner = shadowed.clone();
                if stmts_mention_ident(body, target, target_rust, &mut inner) {
                    return true;
                }
            }
            rusty_ir::StmtIR::For {
                init,
                test,
                update,
                body,
            } => {
                let mut inner = shadowed.clone();
                if let Some(init_s) = init
                    && stmts_mention_ident(
                        std::slice::from_ref(init_s.as_ref()),
                        target,
                        target_rust,
                        &mut inner,
                    )
                {
                    return true;
                }
                if let Some(t) = test
                    && expr_mentions_ident(t, target, target_rust, &inner)
                {
                    return true;
                }
                if let Some(u) = update
                    && stmts_mention_ident(
                        std::slice::from_ref(u.as_ref()),
                        target,
                        target_rust,
                        &mut inner,
                    )
                {
                    return true;
                }
                if stmts_mention_ident(body, target, target_rust, &mut inner) {
                    return true;
                }
            }
            rusty_ir::StmtIR::ForOf {
                binding,
                iterable,
                body,
            } => {
                if expr_mentions_ident(iterable, target, target_rust, shadowed) {
                    return true;
                }
                let mut inner = shadowed.clone();
                inner.insert(binding.clone());
                inner.insert(var_ident(binding));
                if stmts_mention_ident(body, target, target_rust, &mut inner) {
                    return true;
                }
            }
            rusty_ir::StmtIR::Switch { discriminant, cases } => {
                if expr_mentions_ident(discriminant, target, target_rust, shadowed) {
                    return true;
                }
                for case in cases {
                    if let Some(t) = &case.test
                        && expr_mentions_ident(t, target, target_rust, shadowed)
                    {
                        return true;
                    }
                    let mut inner = shadowed.clone();
                    if stmts_mention_ident(&case.body, target, target_rust, &mut inner) {
                        return true;
                    }
                }
            }
            rusty_ir::StmtIR::TryCatch {
                try_body,
                catch_param,
                catch_body,
                finally_body,
            } => {
                let mut try_shadow = shadowed.clone();
                if stmts_mention_ident(try_body, target, target_rust, &mut try_shadow) {
                    return true;
                }
                let mut catch_shadow = shadowed.clone();
                if let Some(cp) = catch_param {
                    catch_shadow.insert(cp.clone());
                    catch_shadow.insert(var_ident(cp));
                }
                if stmts_mention_ident(catch_body, target, target_rust, &mut catch_shadow) {
                    return true;
                }
                let mut fin_shadow = shadowed.clone();
                if stmts_mention_ident(finally_body, target, target_rust, &mut fin_shadow) {
                    return true;
                }
            }
            rusty_ir::StmtIR::Return(None)
            | rusty_ir::StmtIR::Break
            | rusty_ir::StmtIR::Continue
            | rusty_ir::StmtIR::PreventDefault
            | rusty_ir::StmtIR::NativeRust(_) => {}
        }
    }
    false
}

fn view_mentions_ident(
    view: &ViewNodeIR,
    target: &str,
    target_rust: &str,
    shadowed: &HashSet<String>,
) -> bool {
    match view {
        ViewNodeIR::Element(el) => {
            el.key
                .as_ref()
                .is_some_and(|k| expr_mentions_ident(k, target, target_rust, shadowed))
                || el.attrs.iter().any(|(_, v)| {
                    matches!(v, AttrValue::Dynamic(e) if expr_mentions_ident(e, target, target_rust, shadowed))
                })
                || el
                    .events
                    .iter()
                    .any(|ev| expr_mentions_ident(&ev.handler, target, target_rust, shadowed))
                || el
                    .dynamic_class
                    .as_ref()
                    .is_some_and(|dc| expr_mentions_ident(dc, target, target_rust, shadowed))
                || el
                    .dynamic_style
                    .iter()
                    .any(|(_, e)| expr_mentions_ident(e, target, target_rust, shadowed))
                || el
                    .children
                    .iter()
                    .any(|c| view_mentions_ident(c, target, target_rust, shadowed))
        }
        ViewNodeIR::ExprText(e) => expr_mentions_ident(e, target, target_rust, shadowed),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            props
                .iter()
                .any(|(_, e)| expr_mentions_ident(e, target, target_rust, shadowed))
                || key
                    .as_ref()
                    .is_some_and(|k| expr_mentions_ident(k, target, target_rust, shadowed))
                || children
                    .iter()
                    .any(|c| view_mentions_ident(c, target, target_rust, shadowed))
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_mentions_ident(test, target, target_rust, shadowed)
                || view_mentions_ident(consequent, target, target_rust, shadowed)
                || alternate
                    .as_deref()
                    .is_some_and(|a| view_mentions_ident(a, target, target_rust, shadowed))
        }
        ViewNodeIR::List {
            iterable,
            item_var,
            index_var,
            key_expr,
            item_stmts,
            item_view,
        } => {
            if expr_mentions_ident(iterable, target, target_rust, shadowed) {
                return true;
            }
            let mut inner = shadowed.clone();
            inner.insert(item_var.clone());
            inner.insert(var_ident(item_var));
            if let Some(idx) = index_var {
                inner.insert(idx.clone());
                inner.insert(var_ident(idx));
            }
            key_expr
                .as_ref()
                .is_some_and(|k| expr_mentions_ident(k, target, target_rust, &inner))
                || stmts_mention_ident(item_stmts, target, target_rust, &mut inner)
                || view_mentions_ident(item_view, target, target_rust, &inner)
        }
        ViewNodeIR::Block { stmts, view } => {
            let mut inner = shadowed.clone();
            stmts_mention_ident(stmts, target, target_rust, &mut inner)
                || view_mentions_ident(view, target, target_rust, &inner)
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => children
            .iter()
            .any(|c| view_mentions_ident(c, target, target_rust, shadowed)),
        ViewNodeIR::Routes { routes } => routes.iter().any(|r| {
            view_mentions_ident(&r.element, target, target_rust, shadowed)
                || r.children
                    .iter()
                    .any(|c| view_mentions_ident(&c.element, target, target_rust, shadowed))
        }),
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
            expr_mentions_ident(to, target, target_rust, shadowed)
                || dynamic_class
                    .as_ref()
                    .is_some_and(|dc| expr_mentions_ident(dc, target, target_rust, shadowed))
                || dynamic_style
                    .iter()
                    .any(|(_, e)| expr_mentions_ident(e, target, target_rust, shadowed))
                || children
                    .iter()
                    .any(|c| view_mentions_ident(c, target, target_rust, shadowed))
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            expr_mentions_ident(value, target, target_rust, shadowed)
                || children
                    .iter()
                    .any(|c| view_mentions_ident(c, target, target_rust, shadowed))
        }
        ViewNodeIR::Navigate { to, .. } => expr_mentions_ident(to, target, target_rust, shadowed),
        ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Text(_)
        | ViewNodeIR::Empty
        | ViewNodeIR::Outlet => false,
    }
}

fn arrow_body_uses_event_target(body: &ArrowBody, param_name: &str) -> bool {
    match body {
        ArrowBody::Expr(e) => expr_uses_event_target(e, param_name),
        ArrowBody::Block(stmts) => stmts.iter().any(|s| stmt_uses_event_target(s, param_name)),
    }
}

fn expr_uses_event_target(expr: &ExprIR, param_name: &str) -> bool {
    match expr {
        ExprIR::Member { object, property } => {
            (matches!(object.as_ref(), ExprIR::Ident(n) if n == param_name) && property == "target")
                || expr_uses_event_target(object, param_name)
        }
        ExprIR::OptionalChain { object, op } => {
            expr_uses_event_target(object, param_name)
                || match op {
                    rusty_ir::OptionalChainOp::Member(p) => {
                        matches!(object.as_ref(), ExprIR::Ident(n) if n == param_name)
                            && p == "target"
                    }
                    rusty_ir::OptionalChainOp::Index(i) => expr_uses_event_target(i, param_name),
                    rusty_ir::OptionalChainOp::Call(args)
                    | rusty_ir::OptionalChainOp::MethodCall { args, .. } => {
                        args.iter().any(|a| expr_uses_event_target(a, param_name))
                    }
                }
        }
        ExprIR::Index { object, index } => {
            expr_uses_event_target(object, param_name) || expr_uses_event_target(index, param_name)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_uses_event_target(left, param_name) || expr_uses_event_target(right, param_name)
        }
        ExprIR::Unary { operand, .. } | ExprIR::Await(operand) | ExprIR::Spread(operand) => {
            expr_uses_event_target(operand, param_name)
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_uses_event_target(test, param_name)
                || expr_uses_event_target(consequent, param_name)
                || expr_uses_event_target(alternate, param_name)
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            expr_uses_event_target(callee, param_name)
                || args.iter().any(|a| expr_uses_event_target(a, param_name))
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_uses_event_target(receiver, param_name)
                || args.iter().any(|a| expr_uses_event_target(a, param_name))
        }
        _ => false,
    }
}

fn stmt_uses_event_target(stmt: &rusty_ir::StmtIR, param_name: &str) -> bool {
    match stmt {
        rusty_ir::StmtIR::Let { init, .. }
        | rusty_ir::StmtIR::Expr(init)
        | rusty_ir::StmtIR::Return(Some(init))
        | rusty_ir::StmtIR::Throw(init) => expr_uses_event_target(init, param_name),
        rusty_ir::StmtIR::Assign { target, value, .. } => {
            expr_uses_event_target(target, param_name) || expr_uses_event_target(value, param_name)
        }
        rusty_ir::StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_uses_event_target(test, param_name)
                || consequent
                    .iter()
                    .any(|s| stmt_uses_event_target(s, param_name))
                || alternate
                    .as_deref()
                    .is_some_and(|a| a.iter().any(|s| stmt_uses_event_target(s, param_name)))
        }
        _ => false,
    }
}

fn expr_uses_event_checked(expr: &ExprIR) -> bool {
    match expr {
        ExprIR::EventTargetChecked => true,
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Await(object) => expr_uses_event_checked(object),
        ExprIR::Index { object, index } => {
            expr_uses_event_checked(object) || expr_uses_event_checked(index)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_uses_event_checked(left) || expr_uses_event_checked(right)
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_uses_event_checked(test)
                || expr_uses_event_checked(consequent)
                || expr_uses_event_checked(alternate)
        }
        ExprIR::Call { callee, args } => {
            expr_uses_event_checked(callee) || args.iter().any(expr_uses_event_checked)
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_uses_event_checked(receiver) || args.iter().any(expr_uses_event_checked)
        }
        ExprIR::ArrowFn { body, .. } => match body {
            ArrowBody::Expr(e) => expr_uses_event_checked(e),
            ArrowBody::Block(stmts) => stmts.iter().any(stmt_uses_event_checked),
        },
        _ => false,
    }
}

fn stmt_uses_event_checked(stmt: &rusty_ir::StmtIR) -> bool {
    match stmt {
        rusty_ir::StmtIR::Let { init, .. }
        | rusty_ir::StmtIR::Assign { value: init, .. }
        | rusty_ir::StmtIR::Expr(init)
        | rusty_ir::StmtIR::Return(Some(init))
        | rusty_ir::StmtIR::Throw(init) => expr_uses_event_checked(init),
        rusty_ir::StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_uses_event_checked(test)
                || consequent.iter().any(stmt_uses_event_checked)
                || alternate
                    .as_deref()
                    .is_some_and(|a| a.iter().any(stmt_uses_event_checked))
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_list(
    iterable: &ExprIR,
    item_var: &str,
    index_var: Option<&str>,
    key_expr: Option<&ExprIR>,
    item_stmts: &[rusty_ir::StmtIR],
    item_view: &ViewNodeIR,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let inner_pad = indent(depth + 1);
    let iter_expr = emit_expr(iterable, ctx, scope);
    let iter_ty = infer_expr_type(iterable, ctx, scope).map(|t| ctx.resolve_alias(&t).clone());
    let is_json_list = matches!(iter_ty, Some(TypeIR::JsonValue | TypeIR::Any));
    let elem_ty = match iter_ty {
        Some(TypeIR::Array(inner)) => Some(*inner),
        Some(TypeIR::JsonValue | TypeIR::Any) => Some(TypeIR::JsonValue),
        _ => None,
    };

    let mut inner_scope = scope.child();
    let item_rust = var_ident(item_var);
    inner_scope.insert(
        item_var.to_string(),
        BindingInfo {
            rust_name: item_rust.clone(),
            kind: VarKind::Local,
            ty: elem_ty,
            is_fetch_response: false,
        },
    );

    let idx_binding = if let Some(idx_name) = index_var {
        let idx_rust = var_ident(idx_name);
        inner_scope.insert(
            idx_name.to_string(),
            BindingInfo {
                rust_name: idx_rust.clone(),
                kind: VarKind::Local,
                ty: Some(TypeIR::Number),
                is_fetch_response: false,
            },
        );
        Some(idx_rust)
    } else {
        None
    };

    let idx_param = if idx_binding.is_some() {
        "__rusty_idx"
    } else {
        "_"
    };

    let mut setup_lines = vec![format!(
        "{}let {item_rust} = __rusty_item.clone();",
        indent(depth + 2)
    )];
    if let Some(idx_rust) = idx_binding.as_ref() {
        setup_lines.push(format!(
            "{}let {idx_rust} = __rusty_idx as f64;",
            indent(depth + 2)
        ));
    }
    if !item_stmts.is_empty() {
        let item_muts = crate::emit_expr::find_reassigned_locals(item_stmts);
        let item_code =
            crate::emit_expr::emit_stmts(item_stmts, ctx, &mut inner_scope, &item_muts, depth + 2);
        setup_lines.push(item_code);
    }

    // Forward list key into ComponentCall when the item view doesn't already carry its own key.
    let body_view =
        if let (Some(k), ViewNodeIR::ComponentCall { key: None, .. }) = (key_expr, item_view) {
            let mut cloned = item_view.clone();
            if let ViewNodeIR::ComponentCall { key, .. } = &mut cloned {
                *key = Some(k.clone());
            }
            emit_view(&cloned, ctx, &inner_scope, depth + 2)
        } else if let Some(k) = key_expr {
            let k_code = emit_expr(k, ctx, &inner_scope);
            let view_code = emit_view(item_view, ctx, &inner_scope, depth + 3);
            format!(
                "{}cx.component(&format!(\"item:{{}}\", {k_code}), |cx| {{\n{view_code}\n{}}})",
                indent(depth + 2),
                indent(depth + 2)
            )
        } else {
            emit_view(item_view, ctx, &inner_scope, depth + 2)
        };

    let list_iter_expr = if is_json_list {
        format!("js_iter(&{iter_expr}).iter()")
    } else {
        format!("{iter_expr}.iter()")
    };
    format!(
        "{pad}fragment(\n{inner_pad}{list_iter_expr}.enumerate().map(|({idx_param}, __rusty_item)| {{\n{}\n{body_view}\n{inner_pad}}}).collect::<Vec<VNode>>(),\n{pad})",
        setup_lines.join("\n")
    )
}

fn emit_component_call(
    name: &str,
    props: &[(String, ExprIR)],
    children: &[ViewNodeIR],
    key: Option<&ExprIR>,
    ctx: &CodegenCtx,
    scope: &Scope,
    depth: usize,
) -> String {
    let pad = indent(depth);
    let Some(sig) = ctx.component_sigs.get(name) else {
        return format!(
            "{pad}escape_hatch(\"{}\", \"Component not found in IR\")",
            escape_rust_string(name)
        );
    };

    let (fn_path, props_struct_path) = ctx.component_call_paths(name, sig);

    let call_expr = if let Some(props_struct) = &props_struct_path {
        let mut emitted_fields = Vec::new();
        let mut provided = HashSet::new();

        for (js_name, expr) in props {
            let prop_info = sig
                .props
                .iter()
                .find(|p| p.js_name == *js_name || p.rust_name == *js_name);
            let Some(info) = prop_info else {
                continue;
            };
            provided.insert(info.rust_name.clone());

            let val_code = emit_prop_value(expr, &info.ty, info.optional, ctx, scope);
            emitted_fields.push(format!("{}: {val_code}", info.rust_name));
        }

        for info in &sig.props {
            if provided.contains(&info.rust_name) {
                continue;
            }
            if info.optional {
                emitted_fields.push(format!("{}: None", info.rust_name));
            } else {
                let default_expr = info
                    .default_value
                    .as_ref()
                    .map(|d| emit_expr_owned(d, ctx, scope))
                    .unwrap_or_else(|| "Default::default()".to_string());
                emitted_fields.push(format!("{}: {default_expr}", info.rust_name));
            }
        }

        if sig.has_children {
            if children.is_empty() {
                emitted_fields.push("children: vec![]".to_string());
            } else {
                let child_items = children
                    .iter()
                    .map(|c| emit_view(c, ctx, scope, depth + 1))
                    .collect::<Vec<_>>()
                    .join(", ");
                emitted_fields.push(format!("children: vec![{child_items}]"));
            }
        }
        let has_jsx_prop = props.iter().any(|(_, e)| matches!(e, ExprIR::Jsx(_)));
        if (sig.has_children && !children.is_empty()) || has_jsx_prop {
            format!(
                "{{ let __props = {props_struct} {{ {} }}; {fn_path}(cx, __props) }}",
                emitted_fields.join(", ")
            )
        } else {
            format!(
                "{fn_path}(cx, {props_struct} {{ {} }})",
                emitted_fields.join(", ")
            )
        }
    } else if sig.has_props_alias {
        if props.is_empty() {
            format!("{fn_path}(cx, serde_json::Value::Null)")
        } else {
            let mut stmts = vec![format!(
                "let mut __map = serde_json::Map::with_capacity({});",
                props.len()
            )];
            for (k, v) in props {
                let val_expr = if matches!(v, ExprIR::Jsx(_) | ExprIR::ArrowFn { .. }) {
                    "serde_json::Value::Null".to_string()
                } else {
                    format!(
                        "serde_json::to_value({}).unwrap_or(serde_json::Value::Null)",
                        emit_expr_owned(v, ctx, scope)
                    )
                };
                stmts.push(format!(
                    "__map.insert(\"{}\".to_string(), {val_expr});",
                    escape_rust_string(k)
                ));
            }
            stmts.push("serde_json::Value::Object(__map)".to_string());
            format!(
                "{{ let __props = {{ {} }}; {fn_path}(cx, __props) }}",
                stmts.join(" ")
            )
        }
    } else {
        format!("{fn_path}(cx)")
    };

    if let Some(k) = key {
        let k_code = emit_expr(k, ctx, scope);
        format!(
            "{pad}cx.component(&format!(\"{}:{{}}\", {k_code}), |cx| {call_expr})",
            escape_rust_string(name)
        )
    } else {
        format!(
            "{pad}cx.component(\"{}\", |cx| {call_expr})",
            escape_rust_string(name)
        )
    }
}

fn emit_prop_value(
    expr: &ExprIR,
    ty: &TypeIR,
    optional: bool,
    ctx: &CodegenCtx,
    scope: &Scope,
) -> String {
    let mut raw = if matches!(ty, TypeIR::Callback { .. }) {
        emit_callback_prop_value(expr, ty, ctx, scope)
    } else {
        let prop_scope = scope.with_expected_type(Some(ty.clone()));
        emit_expr_owned(expr, ctx, &prop_scope)
    };
    if !optional
        && !matches!(ty, TypeIR::Option(_) | TypeIR::Any | TypeIR::JsonValue)
        && is_option_expr(expr, ctx, scope)
        && !matches!(expr, ExprIR::NullLit)
    {
        raw = format!("{raw}.unwrap_or_default()");
    }
    wrap_optional_value(expr, raw, optional, ty, ctx, scope)
}

fn emit_callback_prop_value(expr: &ExprIR, ty: &TypeIR, ctx: &CodegenCtx, scope: &Scope) -> String {
    let (expected_params, expected_ret) = match ty {
        TypeIR::Callback { params, ret } => (params, ret.as_ref()),
        _ => return emit_expr_owned(expr, ctx, scope),
    };
    let returns_value = !matches!(expected_ret, TypeIR::Void | TypeIR::Null | TypeIR::Any);

    match expr {
        ExprIR::Ident(name) => {
            if let Some(binding) = scope.get(name) {
                match binding.kind {
                    VarKind::CallbackVar { param_count } | VarKind::Handler { param_count, .. }
                        if param_count == expected_params.len()
                            || (param_count == 0 && expected_params.is_empty()) =>
                    {
                        return format!("{}.clone()", binding.rust_name);
                    }
                    _ => {
                        let rust_name = &binding.rust_name;
                        if expected_params.is_empty() {
                            return format!(
                                "Callback::new({{ let {rust_name} = {rust_name}.clone(); move |_: ()| {rust_name}.call(()) }})"
                            );
                        }
                        return format!(
                            "Callback::new({{ let {rust_name} = {rust_name}.clone(); move |__arg| {rust_name}.call(__arg) }})"
                        );
                    }
                }
            }
            emit_expr_owned(expr, ctx, scope)
        }
        ExprIR::ArrowFn { params, body, .. } => {
            let mut bound = HashSet::new();
            let mut inner_scope = scope.child();
            inner_scope.in_async = false;
            let param_pat = if expected_params.is_empty() && params.is_empty() {
                "_: ()".to_string()
            } else if params.len() == 1 {
                let p = &params[0];
                let rp = var_ident(&p.name);
                bound.insert(p.name.clone());
                bound.insert(rp.clone());
                inner_scope.insert(
                    p.name.clone(),
                    BindingInfo {
                        rust_name: rp.clone(),
                        kind: VarKind::LambdaParam,
                        ty: p.ty.clone().or_else(|| expected_params.first().cloned()),
                        is_fetch_response: false,
                    },
                );
                rp
            } else if params.is_empty() {
                "_: ()".to_string()
            } else {
                let names = params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let rp = var_ident(&p.name);
                        bound.insert(p.name.clone());
                        bound.insert(rp.clone());
                        inner_scope.insert(
                            p.name.clone(),
                            BindingInfo {
                                rust_name: rp.clone(),
                                kind: VarKind::LambdaParam,
                                ty: p.ty.clone().or_else(|| expected_params.get(i).cloned()),
                                is_fetch_response: false,
                            },
                        );
                        rp
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({names})")
            };

            let free = match body {
                ArrowBody::Expr(e) => collect_free_vars_expr(e, ctx, scope, &bound),
                ArrowBody::Block(stmts) => collect_free_vars_stmts(stmts, ctx, scope, &bound),
            };
            let clones = clone_preamble(&free, scope);
            if returns_value {
                inner_scope.return_type = Some(expected_ret.clone());
                inner_scope.expected_type = Some(expected_ret.clone());
            }
            let body_code = match body {
                ArrowBody::Expr(e) if returns_value => emit_expr_owned(e, ctx, &inner_scope),
                ArrowBody::Expr(e) => format!("{};", emit_expr(e, ctx, &inner_scope)),
                ArrowBody::Block(stmts) => {
                    let mutables = find_reassigned_locals(stmts);
                    emit_stmts(stmts, ctx, &mut inner_scope, &mutables, 0)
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
        other => {
            let free = collect_free_vars_expr(other, ctx, scope, &HashSet::new());
            let clones = clone_preamble(&free, scope);
            if clones.is_empty() {
                format!(
                    "Callback::new(move |_| {{ {}; }})",
                    emit_expr(other, ctx, scope)
                )
            } else {
                format!(
                    "Callback::new({{ {} move |_| {{ {}; }} }})",
                    clones.join(" "),
                    emit_expr(other, ctx, scope)
                )
            }
        }
    }
}
