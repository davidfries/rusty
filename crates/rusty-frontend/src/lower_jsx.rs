use std::collections::HashMap;

use oxc_ast::ast::{
    BindingPatternKind, Expression, JSXAttributeItem, JSXAttributeName, JSXAttributeValue,
    JSXChild, JSXElement, JSXElementName, JSXExpression, JSXMemberExpressionObject,
    LogicalOperator, ObjectPropertyKind, Statement,
};
use rusty_ir::{
    AttrValue, CameraIR, Canvas3DNode, Diagnostic, ElementNode, EventBinding, EventKind, ExprIR,
    GeometryIR, MaterialIR, RouteIR, RouteNode, SceneNodeIR, Vec3IR, ViewNodeIR, WgslCanvasNode,
};
use rusty_style::{Color, CssStylesheet, NativeStyle, parse_color, resolve_element_style_with_id};

use crate::lower_expr::{ExprLowerer, unwrap_expr};
use crate::lower_types::{binding_ident_name, property_key_name};
use crate::parser::SourceFile;

/// Context for lowering JSX trees into `ViewNodeIR` and collecting discovered routes.
pub struct JsxLowerer<'a, 'b> {
    pub source_file: &'a SourceFile<'a>,
    pub stylesheet: &'a CssStylesheet,
    pub diagnostics: &'b mut Vec<Diagnostic>,
    pub routes: &'b mut Vec<RouteIR>,
    shader_imports: Option<&'b HashMap<String, String>>,
    css_modules: Option<&'b HashMap<String, HashMap<String, String>>>,
    asset_imports: Option<&'b HashMap<String, String>>,
    local_objects: Option<&'b HashMap<String, Vec<(String, ExprIR)>>>,
}

type InlineStyleEntries = (Vec<(String, String)>, Vec<(String, ExprIR)>);

impl<'a, 'b> JsxLowerer<'a, 'b> {
    pub fn new(
        source_file: &'a SourceFile<'a>,
        stylesheet: &'a CssStylesheet,
        diagnostics: &'b mut Vec<Diagnostic>,
        routes: &'b mut Vec<RouteIR>,
    ) -> Self {
        Self {
            source_file,
            stylesheet,
            diagnostics,
            routes,
            shader_imports: None,
            css_modules: None,
            asset_imports: None,
            local_objects: None,
        }
    }

    /// Attach imported WGSL shader identifier mappings (`local_ident -> SHADER_CONST`).
    pub fn with_shader_imports(mut self, imports: &'b HashMap<String, String>) -> Self {
        self.shader_imports = Some(imports);
        self
    }

    /// Attach imported CSS Module bindings (`local_ident -> { class_name -> scoped_class }`).
    pub fn with_css_modules(
        mut self,
        modules: &'b HashMap<String, HashMap<String, String>>,
    ) -> Self {
        self.css_modules = Some(modules);
        self
    }

    /// Attach imported static asset identifier mappings (`local_ident -> "assets/<file>"`).
    pub fn with_asset_imports(mut self, imports: &'b HashMap<String, String>) -> Self {
        self.asset_imports = Some(imports);
        self
    }

    /// Attach known component-local object literal bindings for JSX `{...obj}` spreading.
    pub fn with_local_objects(
        mut self,
        objects: &'b HashMap<String, Vec<(String, ExprIR)>>,
    ) -> Self {
        self.local_objects = Some(objects);
        self
    }

    fn make_expr_lowerer(&mut self) -> ExprLowerer<'a, '_> {
        let mut lowerer = ExprLowerer::new(self.source_file, self.diagnostics);
        if let Some(s) = self.shader_imports {
            lowerer = lowerer.with_shader_imports(s);
        }
        if let Some(c) = self.css_modules {
            lowerer = lowerer.with_css_modules(c);
        }
        if let Some(a) = self.asset_imports {
            lowerer = lowerer.with_asset_imports(a);
        }
        lowerer
    }

    /// Lower an expression known to represent a JSX view (e.g. a component's return expression).
    pub fn lower_view_expr(&mut self, expr: &Expression<'a>) -> ViewNodeIR {
        let expr = unwrap_expr(expr);
        match expr {
            Expression::JSXElement(el) => self.lower_element(el),
            Expression::JSXFragment(frag) => {
                let children = self.lower_children(&frag.children);
                ViewNodeIR::Fragment(children)
            }
            Expression::NullLiteral(_) | Expression::BooleanLiteral(_) => ViewNodeIR::Empty,
            Expression::Identifier(id) if id.name == "undefined" => ViewNodeIR::Empty,
            Expression::StringLiteral(s) => ViewNodeIR::Text(s.value.to_string()),
            Expression::ConditionalExpression(cond) => {
                if expr_contains_jsx(&cond.consequent)
                    || expr_contains_jsx(&cond.alternate)
                    || is_nullish_expr(&cond.consequent)
                    || is_nullish_expr(&cond.alternate)
                {
                    let test = self.lower_expr(&cond.test);
                    let consequent = Box::new(self.lower_view_expr(&cond.consequent));
                    let alternate = Box::new(self.lower_view_expr(&cond.alternate));
                    ViewNodeIR::Conditional {
                        test,
                        consequent,
                        alternate: Some(alternate),
                    }
                } else {
                    ViewNodeIR::ExprText(self.lower_expr(expr))
                }
            }
            Expression::LogicalExpression(log) if log.operator == LogicalOperator::And => {
                let test = self.lower_expr(&log.left);
                let consequent = Box::new(self.lower_view_expr(&log.right));
                ViewNodeIR::Conditional {
                    test,
                    consequent,
                    alternate: None,
                }
            }
            Expression::LogicalExpression(log)
                if log.operator == LogicalOperator::Or
                    && (expr_contains_jsx(&log.left) || expr_contains_jsx(&log.right)) =>
            {
                let test = self.lower_expr(&log.left);
                let consequent = Box::new(self.lower_view_expr(&log.left));
                let alternate = Box::new(self.lower_view_expr(&log.right));
                ViewNodeIR::Conditional {
                    test,
                    consequent,
                    alternate: Some(alternate),
                }
            }
            Expression::CallExpression(call) => {
                if is_create_portal_call(call)
                    && let Some(first) = call.arguments.first().and_then(|a| a.as_expression())
                {
                    self.lower_view_expr(first)
                } else if let Some(list_node) = self.try_lower_map_call(call) {
                    list_node
                } else if let Some(block_node) = self.try_lower_jsx_iife(call) {
                    block_node
                } else {
                    ViewNodeIR::ExprText(self.lower_expr(expr))
                }
            }
            other => ViewNodeIR::ExprText(self.lower_expr(other)),
        }
    }

    fn lower_element(&mut self, el: &JSXElement<'a>) -> ViewNodeIR {
        let name = jsx_element_name(&el.opening_element.name);

        match name.as_str() {
            "React.Fragment" | "Fragment" => {
                let children = self.lower_children(&el.children);
                return ViewNodeIR::Fragment(children);
            }
            "BrowserRouter" | "HashRouter" | "MemoryRouter" => {
                let children = self.lower_children(&el.children);
                return ViewNodeIR::Router { children };
            }
            "Routes" => {
                let mut routes = Vec::new();
                for child in &el.children {
                    if let JSXChild::Element(child_el) = child
                        && jsx_element_name(&child_el.opening_element.name) == "Route"
                        && let Some(route_node) = self.lower_route_element(child_el)
                    {
                        routes.push(route_node);
                    }
                }
                return ViewNodeIR::Routes { routes };
            }
            "Outlet" => {
                return ViewNodeIR::Outlet;
            }
            "Navigate" => {
                return self.lower_navigate_element(el);
            }
            "Link" => {
                return self.lower_link_element(el, false);
            }
            "NavLink" => {
                return self.lower_link_element(el, true);
            }
            "Canvas" => {
                return self.lower_canvas3d_element(el);
            }
            "WgslCanvas" | "WebGPUCanvas" => {
                return self.lower_wgsl_canvas_element(el);
            }
            "canvas" if element_has_attr(el, "data-wgsl") => {
                return self.lower_wgsl_canvas_element(el);
            }
            other if other.ends_with(".Provider") => {
                let ctx_name = other.trim_end_matches(".Provider").to_string();
                return self.lower_context_provider(ctx_name, el);
            }
            _ => {}
        }

        if is_component_name(&name) {
            return self.lower_component_call(name, el);
        }

        self.lower_intrinsic_element(name, el)
    }

    fn lower_route_element(&mut self, el: &JSXElement<'a>) -> Option<RouteNode> {
        let mut path = None;
        let mut element = None;
        let mut index = false;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let attr_name = jsx_attr_name(&a.name);
            match attr_name.as_str() {
                "path" => {
                    if let Some(JSXAttributeValue::StringLiteral(s)) = &a.value {
                        path = Some(s.value.to_string());
                    }
                }
                "index" => {
                    index = match &a.value {
                        None => true,
                        Some(JSXAttributeValue::ExpressionContainer(c)) => c
                            .expression
                            .as_expression()
                            .and_then(|e| match unwrap_expr(e) {
                                Expression::BooleanLiteral(b) => Some(b.value),
                                _ => None,
                            })
                            .unwrap_or(true),
                        _ => true,
                    };
                }
                "element" => {
                    if let Some(val) = &a.value {
                        element = Some(match val {
                            JSXAttributeValue::ExpressionContainer(c) => {
                                match c.expression.as_expression() {
                                    Some(expr) => self.lower_view_expr(expr),
                                    None => ViewNodeIR::Empty,
                                }
                            }
                            JSXAttributeValue::Element(inner) => self.lower_element(inner),
                            JSXAttributeValue::Fragment(frag) => {
                                ViewNodeIR::Fragment(self.lower_children(&frag.children))
                            }
                            JSXAttributeValue::StringLiteral(s) => {
                                ViewNodeIR::Text(s.value.to_string())
                            }
                        });
                    }
                }
                _ => {}
            }
        }

        let path = match path {
            Some(p) => p,
            None if index => String::new(),
            None => return None,
        };
        let element_node = element.unwrap_or(ViewNodeIR::Empty);

        if let Some(component_name) = extract_route_component(&element_node) {
            self.routes.push(RouteIR {
                path: path.clone(),
                component: component_name,
            });
        }

        let mut children = Vec::new();
        for child in &el.children {
            if let JSXChild::Element(child_el) = child
                && jsx_element_name(&child_el.opening_element.name) == "Route"
                && let Some(nested) = self.lower_route_element(child_el)
            {
                children.push(nested);
            }
        }

        Some(RouteNode {
            path,
            element: Box::new(element_node),
            children,
            index,
        })
    }

    fn lower_navigate_element(&mut self, el: &JSXElement<'a>) -> ViewNodeIR {
        let mut to = ExprIR::StringLit("/".to_string());
        let mut replace = false;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            match jsx_attr_name(&a.name).as_str() {
                "to" => {
                    if let Some(val) = &a.value {
                        to = self.lower_attr_expr(val);
                    }
                }
                "replace" => {
                    replace = match &a.value {
                        None => true,
                        Some(JSXAttributeValue::ExpressionContainer(c)) => c
                            .expression
                            .as_expression()
                            .and_then(|e| match unwrap_expr(e) {
                                Expression::BooleanLiteral(b) => Some(b.value),
                                _ => None,
                            })
                            .unwrap_or(true),
                        _ => true,
                    };
                }
                _ => {}
            }
        }

        ViewNodeIR::Navigate { to, replace }
    }

    fn lower_context_provider(&mut self, context_name: String, el: &JSXElement<'a>) -> ViewNodeIR {
        let mut value = ExprIR::NullLit;
        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            if jsx_attr_name(&a.name) == "value"
                && let Some(val) = &a.value
            {
                value = self.lower_attr_expr(val);
            }
        }
        let children = self.lower_children(&el.children);
        ViewNodeIR::ContextProvider {
            context_name,
            value,
            children,
        }
    }

    fn lower_link_element(&mut self, el: &JSXElement<'a>, is_nav_link: bool) -> ViewNodeIR {
        let mut to = ExprIR::StringLit("/".to_string());
        let mut static_class: Option<String> = None;
        let mut dynamic_class: Option<ExprIR> = None;
        let mut static_inline: Vec<(String, String)> = Vec::new();
        let mut dynamic_style: Vec<(String, ExprIR)> = Vec::new();
        let mut active_inline: Vec<(String, String)> = Vec::new();
        let mut class_span = el.opening_element.span;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let attr_name = jsx_attr_name(&a.name);
            match attr_name.as_str() {
                "to" => {
                    if let Some(val) = &a.value {
                        to = self.lower_attr_expr(val);
                    }
                }
                "className" | "class" => {
                    class_span = a.span;
                    self.extract_class_attr(
                        a.value.as_ref(),
                        &mut static_class,
                        &mut dynamic_class,
                    );
                }
                "style" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        let (s, d) = self.extract_inline_style(expr);
                        static_inline.extend(s);
                        dynamic_style.extend(d);
                    }
                }
                "activeStyle" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        let (s, _) = self.extract_inline_style(expr);
                        active_inline.extend(s);
                    }
                }
                _ => {}
            }
        }

        let style = if dynamic_class.is_some() && static_class.is_none() {
            if static_inline.is_empty() {
                NativeStyle::default()
            } else {
                let (inline_style, warnings) = rusty_style::parse_inline_style_with_vars(
                    &static_inline,
                    &self.stylesheet.variables,
                );
                self.emit_style_warnings(warnings, class_span);
                inline_style
            }
        } else {
            let (resolved, warnings) = resolve_element_style_with_id(
                "a",
                None,
                static_class.as_deref(),
                &static_inline,
                Some(self.stylesheet),
            );
            self.emit_style_warnings(warnings, class_span);
            resolved
        };

        let active_style = if !active_inline.is_empty() {
            let (st, warnings) = rusty_style::parse_inline_style_with_vars(
                &active_inline,
                &self.stylesheet.variables,
            );
            self.emit_style_warnings(warnings, class_span);
            Some(st)
        } else {
            None
        };

        let children = self.lower_children(&el.children);
        if is_nav_link {
            ViewNodeIR::NavLink {
                to,
                style,
                active_style,
                dynamic_class,
                dynamic_style,
                children,
            }
        } else {
            ViewNodeIR::Link {
                to,
                style,
                dynamic_class,
                dynamic_style,
                children,
            }
        }
    }

    fn resolve_canvas_style(
        &mut self,
        el: &JSXElement<'a>,
    ) -> (NativeStyle, Option<ExprIR>, Vec<(String, ExprIR)>) {
        let mut static_class: Option<String> = None;
        let mut dynamic_class: Option<ExprIR> = None;
        let mut static_inline: Vec<(String, String)> = Vec::new();
        let mut dynamic_style: Vec<(String, ExprIR)> = Vec::new();
        let mut class_span = el.opening_element.span;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let attr_name = jsx_attr_name(&a.name);
            match attr_name.as_str() {
                "className" | "class" => {
                    class_span = a.span;
                    self.extract_class_attr(
                        a.value.as_ref(),
                        &mut static_class,
                        &mut dynamic_class,
                    );
                }
                "style" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        let (statics, dynamics) = self.extract_inline_style(expr);
                        static_inline.extend(statics);
                        dynamic_style.extend(dynamics);
                    }
                }
                _ => {}
            }
        }

        let style = if dynamic_class.is_some() && static_class.is_none() {
            if static_inline.is_empty() {
                NativeStyle::default()
            } else {
                let (inline_style, warnings) = rusty_style::parse_inline_style_with_vars(
                    &static_inline,
                    &self.stylesheet.variables,
                );
                self.emit_style_warnings(warnings, class_span);
                inline_style
            }
        } else {
            let (resolved, warnings) = resolve_element_style_with_id(
                "canvas",
                None,
                static_class.as_deref(),
                &static_inline,
                Some(self.stylesheet),
            );
            self.emit_style_warnings(warnings, class_span);
            resolved
        };

        (style, dynamic_class, dynamic_style)
    }

    fn lower_canvas3d_element(&mut self, el: &JSXElement<'a>) -> ViewNodeIR {
        let (style, dynamic_class, dynamic_style) = self.resolve_canvas_style(el);
        let mut camera = CameraIR::default();
        let mut background: Option<Color> = None;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let attr_name = jsx_attr_name(&a.name);
            match attr_name.as_str() {
                "camera" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        camera = self.extract_camera(expr);
                    }
                }
                "background" => {
                    if let Some(val) = &a.value
                        && let Some(color_str) = extract_static_string_attr(val)
                    {
                        background = parse_color(&color_str);
                    }
                }
                _ => {}
            }
        }

        let mut orbit_controls = false;
        let children =
            self.lower_scene_children(&el.children, &mut orbit_controls, &mut background);

        self.diagnostics.push(
            Diagnostic::info(
                "RUSTY_GPU_SCENE",
                "Lowered <Canvas> 3D scene to native wgpu scene graph",
            )
            .with_span(self.source_file.source_span(el.opening_element.span))
            .with_snippet(self.source_file.line_snippet(el.opening_element.span)),
        );

        ViewNodeIR::Canvas3D(Canvas3DNode {
            style,
            dynamic_class,
            dynamic_style,
            camera,
            background,
            orbit_controls,
            children,
        })
    }

    fn lower_wgsl_canvas_element(&mut self, el: &JSXElement<'a>) -> ViewNodeIR {
        let (style, dynamic_class, dynamic_style) = self.resolve_canvas_style(el);
        let mut wgsl = ExprIR::StringLit(String::new());
        let mut vertex_entry = "vs_main".to_string();
        let mut fragment_entry = "fs_main".to_string();
        let mut uniforms = Vec::new();

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let attr_name = jsx_attr_name(&a.name);
            match attr_name.as_str() {
                "wgsl" | "data-wgsl" => {
                    if let Some(val) = &a.value {
                        wgsl = self.lower_attr_expr(val);
                    }
                }
                "vertexEntry" | "data-vertex-entry" => {
                    if let Some(val) = &a.value
                        && let Some(entry) = extract_static_string_attr(val)
                    {
                        vertex_entry = entry;
                    }
                }
                "fragmentEntry" | "data-fragment-entry" => {
                    if let Some(val) = &a.value
                        && let Some(entry) = extract_static_string_attr(val)
                    {
                        fragment_entry = entry;
                    }
                }
                "uniforms" | "data-uniforms" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        uniforms = self.extract_uniforms(expr);
                    }
                }
                _ => {}
            }
        }

        self.diagnostics.push(
            Diagnostic::info(
                "RUSTY_GPU_SCENE",
                "Lowered custom WGSL shader canvas to native wgpu pipeline",
            )
            .with_span(self.source_file.source_span(el.opening_element.span))
            .with_snippet(self.source_file.line_snippet(el.opening_element.span)),
        );

        ViewNodeIR::WgslCanvas(WgslCanvasNode {
            style,
            dynamic_class,
            dynamic_style,
            wgsl,
            vertex_entry,
            fragment_entry,
            uniforms,
        })
    }

    fn lower_scene_children(
        &mut self,
        children: &[JSXChild<'a>],
        orbit_controls: &mut bool,
        background: &mut Option<Color>,
    ) -> Vec<SceneNodeIR> {
        let mut nodes = Vec::new();
        for child in children {
            match child {
                JSXChild::Element(el) => {
                    if let Some(node) = self.lower_scene_element(el, orbit_controls, background) {
                        nodes.push(node);
                    }
                }
                JSXChild::Fragment(frag) => {
                    nodes.extend(self.lower_scene_children(
                        &frag.children,
                        orbit_controls,
                        background,
                    ));
                }
                JSXChild::ExpressionContainer(_) | JSXChild::Text(_) | JSXChild::Spread(_) => {}
            }
        }
        nodes
    }

    fn lower_scene_element(
        &mut self,
        el: &JSXElement<'a>,
        orbit_controls: &mut bool,
        background: &mut Option<Color>,
    ) -> Option<SceneNodeIR> {
        let name = jsx_element_name(&el.opening_element.name);
        match name.as_str() {
            "OrbitControls" | "orbitControls" => {
                *orbit_controls = true;
                None
            }
            "color" => {
                if let Some(color) = extract_background_color_child(el) {
                    *background = Some(color);
                }
                None
            }
            "ambientLight" => {
                let mut color = None;
                let mut intensity = None;
                for attr in &el.opening_element.attributes {
                    let JSXAttributeItem::Attribute(a) = attr else {
                        continue;
                    };
                    match jsx_attr_name(&a.name).as_str() {
                        "color" => color = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                        "intensity" => {
                            intensity = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        _ => {}
                    }
                }
                Some(SceneNodeIR::AmbientLight { color, intensity })
            }
            "directionalLight" => {
                let (color, intensity, position) = self.extract_positioned_light_attrs(el);
                Some(SceneNodeIR::DirectionalLight {
                    color,
                    intensity,
                    position,
                })
            }
            "pointLight" => {
                let (color, intensity, position) = self.extract_positioned_light_attrs(el);
                Some(SceneNodeIR::PointLight {
                    color,
                    intensity,
                    position,
                })
            }
            "group" => {
                let (position, rotation, scale, _) = self.extract_transform_attrs(el);
                let children = self.lower_scene_children(&el.children, orbit_controls, background);
                Some(SceneNodeIR::Group {
                    position,
                    rotation,
                    scale,
                    children,
                })
            }
            "mesh" => {
                let (position, rotation, scale, spin) = self.extract_transform_attrs(el);
                let mut geometry = None;
                let mut material = None;
                self.extract_mesh_parts(&el.children, &mut geometry, &mut material);
                Some(SceneNodeIR::Mesh {
                    geometry: geometry.unwrap_or(GeometryIR::Box { args: Vec::new() }),
                    material: material.unwrap_or(MaterialIR::Standard {
                        color: None,
                        roughness: None,
                        metalness: None,
                        wireframe: None,
                    }),
                    position,
                    rotation,
                    scale,
                    spin,
                })
            }
            _ => None,
        }
    }

    fn extract_positioned_light_attrs(
        &mut self,
        el: &JSXElement<'a>,
    ) -> (Option<ExprIR>, Option<ExprIR>, Option<Vec3IR>) {
        let mut color = None;
        let mut intensity = None;
        let mut position = None;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            match jsx_attr_name(&a.name).as_str() {
                "color" => color = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                "intensity" => intensity = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                "position" => {
                    if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                        && let Some(expr) = c.expression.as_expression()
                    {
                        position = self.lower_vec3_expr(expr, 0.0, false);
                    }
                }
                _ => {}
            }
        }

        (color, intensity, position)
    }

    fn extract_transform_attrs(
        &mut self,
        el: &JSXElement<'a>,
    ) -> (
        Option<Vec3IR>,
        Option<Vec3IR>,
        Option<Vec3IR>,
        Option<Vec3IR>,
    ) {
        let mut position = None;
        let mut rotation = None;
        let mut scale = None;
        let mut spin = None;

        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value else {
                continue;
            };
            let Some(expr) = c.expression.as_expression() else {
                continue;
            };
            match jsx_attr_name(&a.name).as_str() {
                "position" => position = self.lower_vec3_expr(expr, 0.0, false),
                "rotation" => rotation = self.lower_vec3_expr(expr, 0.0, false),
                "scale" => scale = self.lower_vec3_expr(expr, 1.0, true),
                "spin" => spin = self.lower_vec3_expr(expr, 0.0, false),
                _ => {}
            }
        }

        (position, rotation, scale, spin)
    }

    fn extract_mesh_parts(
        &mut self,
        children: &[JSXChild<'a>],
        geometry: &mut Option<GeometryIR>,
        material: &mut Option<MaterialIR>,
    ) {
        for child in children {
            match child {
                JSXChild::Element(el) => {
                    let name = jsx_element_name(&el.opening_element.name);
                    if let Some(geom) = self.try_lower_geometry(&name, el) {
                        *geometry = Some(geom);
                    } else if let Some(mat) = self.try_lower_material(&name, el) {
                        *material = Some(mat);
                    }
                }
                JSXChild::Fragment(frag) => {
                    self.extract_mesh_parts(&frag.children, geometry, material);
                }
                _ => {}
            }
        }
    }

    fn try_lower_geometry(&mut self, name: &str, el: &JSXElement<'a>) -> Option<GeometryIR> {
        let args = self.extract_args_attr(el);
        match name {
            "boxGeometry" => Some(GeometryIR::Box { args }),
            "sphereGeometry" => Some(GeometryIR::Sphere { args }),
            "planeGeometry" => Some(GeometryIR::Plane { args }),
            "torusGeometry" => Some(GeometryIR::Torus { args }),
            "cylinderGeometry" => Some(GeometryIR::Cylinder { args }),
            _ => None,
        }
    }

    fn try_lower_material(&mut self, name: &str, el: &JSXElement<'a>) -> Option<MaterialIR> {
        match name {
            "meshStandardMaterial" => {
                let mut color = None;
                let mut roughness = None;
                let mut metalness = None;
                let mut wireframe = None;
                for attr in &el.opening_element.attributes {
                    let JSXAttributeItem::Attribute(a) = attr else {
                        continue;
                    };
                    match jsx_attr_name(&a.name).as_str() {
                        "color" => color = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                        "roughness" => {
                            roughness = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        "metalness" => {
                            metalness = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        "wireframe" => {
                            wireframe = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        _ => {}
                    }
                }
                Some(MaterialIR::Standard {
                    color,
                    roughness,
                    metalness,
                    wireframe,
                })
            }
            "meshBasicMaterial" => {
                let mut color = None;
                let mut wireframe = None;
                for attr in &el.opening_element.attributes {
                    let JSXAttributeItem::Attribute(a) = attr else {
                        continue;
                    };
                    match jsx_attr_name(&a.name).as_str() {
                        "color" => color = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                        "wireframe" => {
                            wireframe = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        _ => {}
                    }
                }
                Some(MaterialIR::Basic { color, wireframe })
            }
            "shaderMaterial" => {
                let mut wgsl = None;
                let mut vertex_shader = None;
                let mut fragment_shader = None;
                let mut uniforms = Vec::new();
                for attr in &el.opening_element.attributes {
                    let JSXAttributeItem::Attribute(a) = attr else {
                        continue;
                    };
                    match jsx_attr_name(&a.name).as_str() {
                        "wgsl" => wgsl = Some(self.lower_optional_attr_expr(a.value.as_ref())),
                        "vertexShader" => {
                            vertex_shader = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        "fragmentShader" => {
                            fragment_shader = Some(self.lower_optional_attr_expr(a.value.as_ref()))
                        }
                        "uniforms" => {
                            if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                                && let Some(expr) = c.expression.as_expression()
                            {
                                uniforms = self.extract_uniforms(expr);
                            }
                        }
                        _ => {}
                    }
                }
                let wgsl = wgsl
                    .or(fragment_shader)
                    .or(vertex_shader)
                    .unwrap_or_else(|| ExprIR::StringLit(String::new()));
                Some(MaterialIR::Shader { wgsl, uniforms })
            }
            _ => None,
        }
    }

    fn extract_camera(&mut self, expr: &Expression<'a>) -> CameraIR {
        let mut camera = CameraIR::default();
        let Expression::ObjectExpression(obj) = unwrap_expr(expr) else {
            return camera;
        };
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            let Some(key) = property_key_name(&p.key) else {
                continue;
            };
            match key.as_str() {
                "fov" => camera.fov = Some(self.lower_expr(&p.value)),
                "position" => camera.position = self.lower_vec3_expr(&p.value, 0.0, false),
                "target" => camera.target = self.lower_vec3_expr(&p.value, 0.0, false),
                _ => {}
            }
        }
        camera
    }

    fn extract_args_attr(&mut self, el: &JSXElement<'a>) -> Vec<ExprIR> {
        for attr in &el.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                continue;
            };
            if jsx_attr_name(&a.name) == "args"
                && let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                && let Some(expr) = c.expression.as_expression()
                && let Expression::ArrayExpression(arr) = unwrap_expr(expr)
            {
                return arr
                    .elements
                    .iter()
                    .filter_map(|elem| elem.as_expression().map(|e| self.lower_expr(e)))
                    .collect();
            }
        }
        Vec::new()
    }

    fn extract_uniforms(&mut self, expr: &Expression<'a>) -> Vec<(String, ExprIR)> {
        let mut uniforms = Vec::new();
        let Expression::ObjectExpression(obj) = unwrap_expr(expr) else {
            return uniforms;
        };
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            let Some(key) = property_key_name(&p.key) else {
                continue;
            };
            uniforms.push((key, self.lower_expr(&p.value)));
        }
        uniforms
    }

    fn lower_vec3_expr(
        &mut self,
        expr: &Expression<'a>,
        default_missing: f64,
        allow_scalar: bool,
    ) -> Option<Vec3IR> {
        let unwrapped = unwrap_expr(expr);
        if let Expression::ArrayExpression(arr) = unwrapped {
            let elems: Vec<&Expression<'a>> = arr
                .elements
                .iter()
                .filter_map(|elem| elem.as_expression())
                .collect();
            if elems.is_empty() {
                return None;
            }
            let x = elems
                .first()
                .map(|e| self.lower_expr(e))
                .unwrap_or(ExprIR::NumberLit(default_missing));
            let y = elems
                .get(1)
                .map(|e| self.lower_expr(e))
                .unwrap_or(ExprIR::NumberLit(default_missing));
            let z = elems
                .get(2)
                .map(|e| self.lower_expr(e))
                .unwrap_or(ExprIR::NumberLit(default_missing));
            Some(Vec3IR { x, y, z })
        } else if allow_scalar {
            let scalar = self.lower_expr(unwrapped);
            Some(Vec3IR {
                x: scalar.clone(),
                y: scalar.clone(),
                z: scalar,
            })
        } else {
            None
        }
    }

    fn lower_optional_attr_expr(&mut self, val: Option<&JSXAttributeValue<'a>>) -> ExprIR {
        match val {
            None => ExprIR::BoolLit(true),
            Some(v) => self.lower_attr_expr(v),
        }
    }

    fn lower_component_call(&mut self, name: String, el: &JSXElement<'a>) -> ViewNodeIR {
        let mut props = Vec::new();
        let mut key = None;

        for attr in &el.opening_element.attributes {
            match attr {
                JSXAttributeItem::Attribute(a) => {
                    let attr_name = jsx_attr_name(&a.name);
                    let value = match &a.value {
                        None => ExprIR::BoolLit(true),
                        Some(val) => self.lower_attr_expr(val),
                    };
                    if attr_name == "key" {
                        key = Some(value);
                    } else {
                        props.push((attr_name, value));
                    }
                }
                JSXAttributeItem::SpreadAttribute(spread) => match unwrap_expr(&spread.argument) {
                    Expression::ObjectExpression(obj) => {
                        for prop in &obj.properties {
                            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                                continue;
                            };
                            let Some(prop_name) = property_key_name(&p.key) else {
                                continue;
                            };
                            let value = self.lower_prop_value_expr(&p.value);
                            if prop_name == "key" {
                                key = Some(value);
                            } else {
                                props.push((prop_name, value));
                            }
                        }
                    }
                    Expression::Identifier(id) => {
                        if let Some(fields) = self
                            .local_objects
                            .and_then(|m| m.get(id.name.as_str()))
                            .cloned()
                        {
                            for (prop_name, value) in fields {
                                if prop_name == "key" {
                                    key = Some(value);
                                } else {
                                    props.push((prop_name, value));
                                }
                            }
                        }
                    }
                    _ => {}
                },
            }
        }

        let children = self.lower_children(&el.children);
        ViewNodeIR::ComponentCall {
            name,
            props,
            children,
            key,
        }
    }

    fn extract_class_attr(
        &mut self,
        value: Option<&JSXAttributeValue<'a>>,
        static_class: &mut Option<String>,
        dynamic_class: &mut Option<ExprIR>,
    ) {
        match value {
            Some(JSXAttributeValue::StringLiteral(s)) => {
                *static_class = Some(s.value.to_string());
            }
            Some(JSXAttributeValue::ExpressionContainer(c)) => {
                if let Some(expr) = c.expression.as_expression() {
                    if let Some(folded) = extract_static_string_expr(expr, self.css_modules) {
                        *static_class = Some(folded);
                    } else {
                        *dynamic_class = Some(self.lower_expr(expr));
                    }
                }
            }
            _ => {}
        }
    }

    fn lower_intrinsic_element(&mut self, tag: String, el: &JSXElement<'a>) -> ViewNodeIR {
        let mut static_class: Option<String> = None;
        let mut dynamic_class: Option<ExprIR> = None;
        let mut id_attr: Option<String> = None;
        let mut class_span = el.opening_element.span;
        let mut static_inline: Vec<(String, String)> = Vec::new();
        let mut dynamic_style: Vec<(String, ExprIR)> = Vec::new();
        let mut key: Option<ExprIR> = None;
        let mut attrs: Vec<(String, AttrValue)> = Vec::new();
        let mut events: Vec<EventBinding> = Vec::new();

        for attr in &el.opening_element.attributes {
            let a = match attr {
                JSXAttributeItem::Attribute(a) => a,
                JSXAttributeItem::SpreadAttribute(spread) => {
                    match unwrap_expr(&spread.argument) {
                        Expression::ObjectExpression(obj) => {
                            for prop in &obj.properties {
                                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                                    continue;
                                };
                                let Some(prop_name) = property_key_name(&p.key) else {
                                    continue;
                                };
                                if prop_name == "style" {
                                    let (statics, dynamics) = self.extract_inline_style(&p.value);
                                    static_inline.extend(statics);
                                    dynamic_style.extend(dynamics);
                                    continue;
                                }
                                if prop_name == "className" || prop_name == "class" {
                                    if let Some(folded) =
                                        extract_static_string_expr(&p.value, self.css_modules)
                                    {
                                        append_static_class(&mut static_class, &folded);
                                    } else {
                                        dynamic_class = Some(self.lower_expr(&p.value));
                                    }
                                    continue;
                                }
                                let value = self.lower_expr(&p.value);
                                apply_spread_intrinsic_attr(
                                    prop_name,
                                    value,
                                    &mut static_class,
                                    &mut dynamic_class,
                                    &mut static_inline,
                                    &mut dynamic_style,
                                    &mut id_attr,
                                    &mut key,
                                    &mut attrs,
                                    &mut events,
                                );
                            }
                        }
                        Expression::Identifier(id) => {
                            if let Some(fields) = self
                                .local_objects
                                .and_then(|m| m.get(id.name.as_str()))
                                .cloned()
                            {
                                for (prop_name, value) in fields {
                                    apply_spread_intrinsic_attr(
                                        prop_name,
                                        value,
                                        &mut static_class,
                                        &mut dynamic_class,
                                        &mut static_inline,
                                        &mut dynamic_style,
                                        &mut id_attr,
                                        &mut key,
                                        &mut attrs,
                                        &mut events,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
            };
            let attr_name = jsx_attr_name(&a.name);

            if attr_name == "key" {
                if let Some(val) = &a.value {
                    key = Some(self.lower_attr_expr(val));
                }
                continue;
            }

            if attr_name == "className" || attr_name == "class" {
                class_span = a.span;
                self.extract_class_attr(a.value.as_ref(), &mut static_class, &mut dynamic_class);
                continue;
            }

            if attr_name == "style" {
                if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                    && let Some(expr) = c.expression.as_expression()
                {
                    let (statics, dynamics) = self.extract_inline_style(expr);
                    static_inline.extend(statics);
                    dynamic_style.extend(dynamics);
                }
                continue;
            }

            if let Some(event_kind) = match_event_kind(&attr_name) {
                if let Some(val) = &a.value {
                    let handler = if matches!(
                        event_kind,
                        EventKind::KeyDown | EventKind::KeyUp | EventKind::KeyPress
                    ) {
                        self.lower_keydown_attr_expr(val)
                    } else {
                        self.lower_attr_expr(val)
                    };
                    events.push(EventBinding {
                        event: event_kind,
                        handler,
                    });
                }
                continue;
            }

            if is_unrecognized_event_prop(&attr_name)
                && let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                && let Some(expr) = c.expression.as_expression()
                && matches!(
                    unwrap_expr(expr),
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                )
            {
                self.diagnostics.push(
                    Diagnostic::warning(
                        "RUSTY_UNSUPPORTED_EVENT",
                        format!("Unsupported event handler `{attr_name}` was skipped"),
                    )
                    .with_span(self.source_file.source_span(a.span))
                    .with_snippet(self.source_file.line_snippet(a.span)),
                );
                continue;
            }

            if attr_name == "ref" {
                continue;
            }

            let attr_val = match &a.value {
                None => AttrValue::Bool(true),
                Some(JSXAttributeValue::StringLiteral(s)) => AttrValue::Static(s.value.to_string()),
                Some(JSXAttributeValue::ExpressionContainer(c)) => {
                    match c.expression.as_expression() {
                        Some(expr) => match unwrap_expr(expr) {
                            Expression::BooleanLiteral(b) => AttrValue::Bool(b.value),
                            Expression::StringLiteral(s) => AttrValue::Static(s.value.to_string()),
                            other => AttrValue::Dynamic(self.lower_expr(other)),
                        },
                        None => AttrValue::Bool(true),
                    }
                }
                Some(other) => AttrValue::Dynamic(self.lower_attr_expr(other)),
            };
            if attr_name == "id"
                && let AttrValue::Static(ref s) = attr_val
            {
                id_attr = Some(s.clone());
            }
            attrs.push((attr_name, attr_val));
        }

        let style = if dynamic_class.is_some() && static_class.is_none() {
            if static_inline.is_empty() {
                NativeStyle::default()
            } else {
                let (inline_style, warnings) = rusty_style::parse_inline_style_with_vars(
                    &static_inline,
                    &self.stylesheet.variables,
                );
                self.emit_style_warnings(warnings, class_span);
                inline_style
            }
        } else {
            let (resolved, warnings) = resolve_element_style_with_id(
                &tag,
                id_attr.as_deref(),
                static_class.as_deref(),
                &static_inline,
                Some(self.stylesheet),
            );
            self.emit_style_warnings(warnings, class_span);
            resolved
        };

        let children = self.lower_children(&el.children);

        ViewNodeIR::Element(ElementNode {
            tag,
            style,
            static_class,
            dynamic_class,
            dynamic_style,
            id_attr,
            key,
            attrs,
            events,
            children,
        })
    }

    fn lower_children(&mut self, children: &[JSXChild<'a>]) -> Vec<ViewNodeIR> {
        let mut out = Vec::new();
        for child in children {
            match child {
                JSXChild::Text(text) => {
                    let normalized = normalize_jsx_text(text.value.as_str());
                    if !normalized.is_empty() {
                        out.push(ViewNodeIR::Text(normalized));
                    }
                }
                JSXChild::Element(el) => {
                    out.push(self.lower_element(el));
                }
                JSXChild::Fragment(frag) => {
                    out.push(ViewNodeIR::Fragment(self.lower_children(&frag.children)));
                }
                JSXChild::ExpressionContainer(container) => match &container.expression {
                    JSXExpression::EmptyExpression(_) => {}
                    other => {
                        if let Some(expr) = other.as_expression() {
                            let node = self.lower_view_expr(expr);
                            if node != ViewNodeIR::Empty {
                                out.push(node);
                            }
                        }
                    }
                },
                JSXChild::Spread(spread) => {
                    out.push(ViewNodeIR::ExprText(self.lower_expr(&spread.expression)));
                }
            }
        }
        out
    }

    fn try_lower_jsx_iife(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'a>,
    ) -> Option<ViewNodeIR> {
        if !call.arguments.is_empty() {
            return None;
        }
        let (stmts_slice, body_expr) = match unwrap_expr(&call.callee) {
            Expression::ArrowFunctionExpression(arrow) if arrow.params.items.is_empty() => {
                if arrow.expression {
                    let Statement::ExpressionStatement(s) = arrow.body.statements.first()? else {
                        return None;
                    };
                    (&[][..], &s.expression)
                } else {
                    let (last, rest) = arrow.body.statements.split_last()?;
                    let Statement::ReturnStatement(r) = last else {
                        return None;
                    };
                    (rest, r.argument.as_ref()?)
                }
            }
            Expression::FunctionExpression(func) if func.params.items.is_empty() => {
                let body_stmts = &func.body.as_ref()?.statements;
                let (last, rest) = body_stmts.split_last()?;
                let Statement::ReturnStatement(r) = last else {
                    return None;
                };
                (rest, r.argument.as_ref()?)
            }
            _ => return None,
        };
        if !expr_contains_jsx(body_expr) {
            return None;
        }
        let stmts = if stmts_slice.is_empty() {
            Vec::new()
        } else {
            self.make_expr_lowerer().lower_stmts(stmts_slice)
        };
        let view = self.lower_view_expr(body_expr);
        if stmts.is_empty() {
            Some(view)
        } else {
            Some(ViewNodeIR::Block {
                stmts,
                view: Box::new(view),
            })
        }
    }

    fn try_lower_map_call(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'a>,
    ) -> Option<ViewNodeIR> {
        let Expression::StaticMemberExpression(member) = unwrap_expr(&call.callee) else {
            return None;
        };
        if member.property.name != "map" {
            return None;
        }
        let callback = call.arguments.first()?.as_expression()?;
        let (params, prefix_stmts, body_expr) = match unwrap_expr(callback) {
            Expression::ArrowFunctionExpression(arrow) => {
                if arrow.expression {
                    let body = match arrow.body.statements.first()? {
                        Statement::ExpressionStatement(s) => &s.expression,
                        _ => return None,
                    };
                    (&arrow.params.items, &[][..], body)
                } else {
                    let (last, rest) = arrow.body.statements.split_last()?;
                    let body = match last {
                        Statement::ReturnStatement(r) => r.argument.as_ref()?,
                        _ => return None,
                    };
                    (&arrow.params.items, rest, body)
                }
            }
            Expression::FunctionExpression(func) => {
                let body_stmts = &func.body.as_ref()?.statements;
                let (last, rest) = body_stmts.split_last()?;
                let body = match last {
                    Statement::ReturnStatement(r) => r.argument.as_ref()?,
                    _ => return None,
                };
                (&func.params.items, rest, body)
            }
            _ => return None,
        };

        if !expr_contains_jsx(body_expr) {
            return None;
        }

        let mut item_stmts = Vec::new();
        let (item_var, destructured_fields) = match params.first().map(|p| &p.pattern.kind) {
            Some(BindingPatternKind::BindingIdentifier(id)) => (id.name.to_string(), None),
            Some(BindingPatternKind::ObjectPattern(obj)) => {
                let mut map = HashMap::new();
                for prop in &obj.properties {
                    let Some(key) = property_key_name(&prop.key) else {
                        continue;
                    };
                    if let Some(local) = binding_ident_name(&prop.value) {
                        map.insert(local, key);
                    }
                }
                ("__item".to_string(), Some(map))
            }
            Some(BindingPatternKind::ArrayPattern(arr)) => {
                for (idx, elem) in arr.elements.iter().enumerate() {
                    if let Some(pat) = elem
                        && let Some(local) = binding_ident_name(pat)
                    {
                        item_stmts.push(rusty_ir::StmtIR::Let {
                            name: local,
                            ty: crate::lower_types::binding_pattern_type(pat),
                            init: ExprIR::Index {
                                object: Box::new(ExprIR::Ident("__item".to_string())),
                                index: Box::new(ExprIR::NumberLit(idx as f64)),
                            },
                            mutable: false,
                        });
                    }
                }
                ("__item".to_string(), None)
            }
            _ => ("item".to_string(), None),
        };

        if !prefix_stmts.is_empty() {
            item_stmts.extend(self.make_expr_lowerer().lower_stmts(prefix_stmts));
        }

        let index_var = params.get(1).and_then(|p| match &p.pattern.kind {
            BindingPatternKind::BindingIdentifier(id) => Some(id.name.to_string()),
            _ => None,
        });

        let iterable = self.lower_expr(&member.object);
        let mut item_view = self.lower_view_expr(body_expr);
        if let Some(field_map) = destructured_fields {
            substitute_destructured_view(&mut item_view, &item_var, &field_map);
        }
        let key_expr = match &item_view {
            ViewNodeIR::Element(el) => el.key.clone(),
            ViewNodeIR::ComponentCall { key, .. } => key.clone(),
            _ => None,
        };

        Some(ViewNodeIR::List {
            iterable,
            item_var,
            index_var,
            key_expr,
            item_stmts,
            item_view: Box::new(item_view),
        })
    }

    fn extract_inline_style(&mut self, expr: &Expression<'a>) -> InlineStyleEntries {
        let mut statics = Vec::new();
        let mut dynamics = Vec::new();

        let Expression::ObjectExpression(obj) = unwrap_expr(expr) else {
            return (statics, dynamics);
        };

        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            let Some(key) = property_key_name(&p.key) else {
                continue;
            };
            match unwrap_expr(&p.value) {
                Expression::StringLiteral(s) => statics.push((key, s.value.to_string())),
                Expression::NumericLiteral(n) => statics.push((key, format!("{}", n.value))),
                Expression::UnaryExpression(un) => match (un.operator, unwrap_expr(&un.argument)) {
                    (oxc_ast::ast::UnaryOperator::UnaryNegation, Expression::NumericLiteral(n)) => {
                        statics.push((key, format!("{}", -n.value)));
                    }
                    (oxc_ast::ast::UnaryOperator::UnaryPlus, Expression::NumericLiteral(n)) => {
                        statics.push((key, format!("{}", n.value)));
                    }
                    _ => {
                        let lowered = self.lower_expr(unwrap_expr(&p.value));
                        dynamics.push((key, lowered));
                    }
                },
                other => {
                    let lowered = self.lower_expr(other);
                    dynamics.push((key, lowered));
                }
            }
        }

        (statics, dynamics)
    }

    fn lower_prop_value_expr(&mut self, expr: &Expression<'a>) -> ExprIR {
        if expr_contains_jsx(expr) {
            ExprIR::Jsx(Box::new(self.lower_view_expr(expr)))
        } else {
            self.lower_expr(expr)
        }
    }

    fn lower_attr_expr(&mut self, val: &JSXAttributeValue<'a>) -> ExprIR {
        match val {
            JSXAttributeValue::StringLiteral(s) => ExprIR::StringLit(s.value.to_string()),
            JSXAttributeValue::ExpressionContainer(c) => match c.expression.as_expression() {
                Some(expr) => self.lower_prop_value_expr(expr),
                None => ExprIR::BoolLit(true),
            },
            JSXAttributeValue::Element(el) => ExprIR::Jsx(Box::new(self.lower_element(el))),
            JSXAttributeValue::Fragment(frag) => ExprIR::Jsx(Box::new(ViewNodeIR::Fragment(
                self.lower_children(&frag.children),
            ))),
        }
    }

    fn lower_keydown_attr_expr(&mut self, val: &JSXAttributeValue<'a>) -> ExprIR {
        if let JSXAttributeValue::ExpressionContainer(c) = val
            && let Some(expr) = c.expression.as_expression()
        {
            let keydown_param = match unwrap_expr(expr) {
                Expression::ArrowFunctionExpression(arrow) => arrow
                    .params
                    .items
                    .first()
                    .and_then(|p| binding_ident_name(&p.pattern)),
                Expression::FunctionExpression(func) => func
                    .params
                    .items
                    .first()
                    .and_then(|p| binding_ident_name(&p.pattern)),
                _ => None,
            };
            if keydown_param.is_some() {
                let mut lowerer = ExprLowerer::new(self.source_file, self.diagnostics)
                    .with_keydown_param(keydown_param);
                if let Some(imports) = self.shader_imports {
                    lowerer = lowerer.with_shader_imports(imports);
                }
                if let Some(modules) = self.css_modules {
                    lowerer = lowerer.with_css_modules(modules);
                }
                if let Some(assets) = self.asset_imports {
                    lowerer = lowerer.with_asset_imports(assets);
                }
                return lowerer.lower_event_handler_expr(expr);
            }
        }
        self.lower_attr_expr(val)
    }

    fn lower_expr(&mut self, expr: &Expression<'a>) -> ExprIR {
        let mut lowerer = ExprLowerer::new(self.source_file, self.diagnostics);
        if let Some(imports) = self.shader_imports {
            lowerer = lowerer.with_shader_imports(imports);
        }
        if let Some(modules) = self.css_modules {
            lowerer = lowerer.with_css_modules(modules);
        }
        if let Some(assets) = self.asset_imports {
            lowerer = lowerer.with_asset_imports(assets);
        }
        lowerer.lower_expr(expr)
    }

    fn emit_style_warnings(&mut self, warnings: Vec<String>, span: oxc_span::Span) {
        for warning in warnings {
            self.diagnostics.push(
                Diagnostic::warning("RUSTY_STYLE", warning)
                    .with_span(self.source_file.source_span(span))
                    .with_snippet(self.source_file.line_snippet(span)),
            );
        }
    }
}

fn element_has_attr(el: &JSXElement<'_>, target: &str) -> bool {
    el.opening_element.attributes.iter().any(|attr| {
        matches!(
            attr,
            JSXAttributeItem::Attribute(a) if jsx_attr_name(&a.name) == target
        )
    })
}

fn extract_static_string_attr(val: &JSXAttributeValue<'_>) -> Option<String> {
    match val {
        JSXAttributeValue::StringLiteral(s) => Some(s.value.to_string()),
        JSXAttributeValue::ExpressionContainer(c) => {
            c.expression
                .as_expression()
                .and_then(|expr| match unwrap_expr(expr) {
                    Expression::StringLiteral(s) => Some(s.value.to_string()),
                    _ => None,
                })
        }
        _ => None,
    }
}

fn extract_background_color_child(el: &JSXElement<'_>) -> Option<Color> {
    let mut is_background = false;
    let mut color = None;
    for attr in &el.opening_element.attributes {
        let JSXAttributeItem::Attribute(a) = attr else {
            continue;
        };
        match jsx_attr_name(&a.name).as_str() {
            "attach" => {
                is_background = a
                    .value
                    .as_ref()
                    .and_then(extract_static_string_attr)
                    .is_some_and(|s| s == "background");
            }
            "args" => {
                if let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value
                    && let Some(expr) = c.expression.as_expression()
                    && let Expression::ArrayExpression(arr) = unwrap_expr(expr)
                    && let Some(first) = arr.elements.first().and_then(|e| e.as_expression())
                    && let Expression::StringLiteral(s) = unwrap_expr(first)
                {
                    color = parse_color(s.value.as_str());
                }
            }
            _ => {}
        }
    }
    if is_background { color } else { None }
}

fn extract_route_component(node: &ViewNodeIR) -> Option<String> {
    match node {
        ViewNodeIR::ComponentCall { name, .. } => Some(name.clone()),
        ViewNodeIR::Fragment(children) if children.len() == 1 => {
            extract_route_component(&children[0])
        }
        _ => None,
    }
}

fn match_event_kind(attr_name: &str) -> Option<EventKind> {
    match attr_name {
        "onClick" => Some(EventKind::Click),
        "onDoubleClick" => Some(EventKind::DoubleClick),
        "onChange" => Some(EventKind::Change),
        "onInput" => Some(EventKind::Input),
        "onSubmit" => Some(EventKind::Submit),
        "onKeyDown" => Some(EventKind::KeyDown),
        "onKeyUp" => Some(EventKind::KeyUp),
        "onFocus" => Some(EventKind::Focus),
        "onBlur" => Some(EventKind::Blur),
        "onMouseDown" => Some(EventKind::MouseDown),
        "onMouseUp" => Some(EventKind::MouseUp),
        "onMouseEnter" | "onPointerEnter" | "onPointerOver" | "onMouseOver" => {
            Some(EventKind::MouseEnter)
        }
        "onMouseLeave" | "onPointerLeave" | "onPointerOut" | "onMouseOut" => {
            Some(EventKind::MouseLeave)
        }
        "onPointerDown" => Some(EventKind::PointerDown),
        "onPointerUp" => Some(EventKind::PointerUp),
        "onPointerMove" => Some(EventKind::PointerMove),
        "onPointerCancel" => Some(EventKind::PointerCancel),
        "onMouseMove" => Some(EventKind::MouseMove),
        "onWheel" => Some(EventKind::Wheel),
        "onContextMenu" => Some(EventKind::ContextMenu),
        "onDragStart" => Some(EventKind::DragStart),
        "onDragOver" => Some(EventKind::DragOver),
        "onDrop" => Some(EventKind::Drop),
        "onTouchStart" => Some(EventKind::TouchStart),
        "onTouchMove" => Some(EventKind::TouchMove),
        "onTouchEnd" => Some(EventKind::TouchEnd),
        "onKeyPress" => Some(EventKind::KeyPress),
        "onScroll" => Some(EventKind::Scroll),
        _ => None,
    }
}

fn append_static_class(static_class: &mut Option<String>, cls: &str) {
    let trimmed = cls.trim();
    if trimmed.is_empty() {
        return;
    }
    match static_class {
        Some(existing) if !existing.trim().is_empty() => {
            existing.push(' ');
            existing.push_str(trimmed);
        }
        _ => *static_class = Some(trimmed.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_spread_intrinsic_attr(
    attr_name: String,
    value: ExprIR,
    static_class: &mut Option<String>,
    dynamic_class: &mut Option<ExprIR>,
    static_inline: &mut Vec<(String, String)>,
    dynamic_style: &mut Vec<(String, ExprIR)>,
    id_attr: &mut Option<String>,
    key: &mut Option<ExprIR>,
    attrs: &mut Vec<(String, AttrValue)>,
    events: &mut Vec<EventBinding>,
) {
    if attr_name == "key" {
        *key = Some(value);
        return;
    }
    if attr_name == "className" || attr_name == "class" {
        match value {
            ExprIR::StringLit(s) => append_static_class(static_class, &s),
            other => *dynamic_class = Some(other),
        }
        return;
    }
    if attr_name == "style" {
        if let ExprIR::ObjectLit { fields, .. } = value {
            for f in fields {
                match f.value {
                    ExprIR::StringLit(s) => static_inline.push((f.key, s)),
                    ExprIR::NumberLit(n) => static_inline.push((f.key, format!("{n}"))),
                    other => dynamic_style.push((f.key, other)),
                }
            }
        }
        return;
    }
    if let Some(event_kind) = match_event_kind(&attr_name) {
        events.push(EventBinding {
            event: event_kind,
            handler: value,
        });
        return;
    }
    let attr_val = match value {
        ExprIR::BoolLit(b) => AttrValue::Bool(b),
        ExprIR::StringLit(s) => AttrValue::Static(s),
        other => AttrValue::Dynamic(other),
    };
    if attr_name == "id"
        && let AttrValue::Static(ref s) = attr_val
    {
        *id_attr = Some(s.clone());
    }
    attrs.push((attr_name, attr_val));
}

fn is_unrecognized_event_prop(attr_name: &str) -> bool {
    attr_name
        .strip_prefix("on")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_ascii_uppercase())
}

fn extract_static_string_expr(
    expr: &Expression<'_>,
    css_modules: Option<&HashMap<String, HashMap<String, String>>>,
) -> Option<String> {
    match unwrap_expr(expr) {
        Expression::StringLiteral(s) => Some(s.value.to_string()),
        Expression::StaticMemberExpression(member) => {
            let Expression::Identifier(id) = unwrap_expr(&member.object) else {
                return None;
            };
            css_modules?
                .get(id.name.as_str())?
                .get(member.property.name.as_str())
                .cloned()
        }
        Expression::ComputedMemberExpression(member) => {
            let Expression::Identifier(id) = unwrap_expr(&member.object) else {
                return None;
            };
            let Expression::StringLiteral(key) = unwrap_expr(&member.expression) else {
                return None;
            };
            css_modules?
                .get(id.name.as_str())?
                .get(key.value.as_str())
                .cloned()
        }
        Expression::TemplateLiteral(tpl) => {
            let mut out = String::new();
            for (i, quasi) in tpl.quasis.iter().enumerate() {
                let cooked = quasi
                    .value
                    .cooked
                    .as_ref()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| quasi.value.raw.to_string());
                out.push_str(&cooked);
                if let Some(sub) = tpl.expressions.get(i) {
                    out.push_str(&extract_static_string_expr(sub, css_modules)?);
                }
            }
            Some(out)
        }
        Expression::BinaryExpression(bin)
            if bin.operator == oxc_ast::ast::BinaryOperator::Addition =>
        {
            let l = extract_static_string_expr(&bin.left, css_modules)?;
            let r = extract_static_string_expr(&bin.right, css_modules)?;
            Some(format!("{l}{r}"))
        }
        _ => None,
    }
}

fn substitute_destructured_view(
    node: &mut ViewNodeIR,
    item_var: &str,
    fields: &HashMap<String, String>,
) {
    match node {
        ViewNodeIR::Element(el) => {
            if let Some(dc) = &mut el.dynamic_class {
                substitute_destructured_expr(dc, item_var, fields);
            }
            for (_, v) in &mut el.dynamic_style {
                substitute_destructured_expr(v, item_var, fields);
            }
            if let Some(k) = &mut el.key {
                substitute_destructured_expr(k, item_var, fields);
            }
            for (_, attr) in &mut el.attrs {
                if let AttrValue::Dynamic(e) = attr {
                    substitute_destructured_expr(e, item_var, fields);
                }
            }
            for ev in &mut el.events {
                substitute_destructured_expr(&mut ev.handler, item_var, fields);
            }
            for child in &mut el.children {
                substitute_destructured_view(child, item_var, fields);
            }
        }
        ViewNodeIR::ExprText(e) => substitute_destructured_expr(e, item_var, fields),
        ViewNodeIR::ComponentCall {
            props,
            children,
            key,
            ..
        } => {
            if let Some(k) = key {
                substitute_destructured_expr(k, item_var, fields);
            }
            for (_, v) in props {
                substitute_destructured_expr(v, item_var, fields);
            }
            for child in children {
                substitute_destructured_view(child, item_var, fields);
            }
        }
        ViewNodeIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            substitute_destructured_expr(test, item_var, fields);
            substitute_destructured_view(consequent, item_var, fields);
            if let Some(alt) = alternate {
                substitute_destructured_view(alt, item_var, fields);
            }
        }
        ViewNodeIR::List {
            iterable,
            key_expr,
            item_stmts: _,
            item_view,
            item_var: inner_item,
            index_var: inner_idx,
        } => {
            substitute_destructured_expr(iterable, item_var, fields);
            let mut filtered = fields.clone();
            filtered.remove(inner_item);
            if let Some(idx) = inner_idx {
                filtered.remove(idx);
            }
            if !filtered.is_empty() {
                if let Some(k) = key_expr {
                    substitute_destructured_expr(k, item_var, &filtered);
                }
                substitute_destructured_view(item_view, item_var, &filtered);
            }
        }
        ViewNodeIR::Block { view, .. } => {
            substitute_destructured_view(view, item_var, fields);
        }
        ViewNodeIR::Fragment(children) | ViewNodeIR::Router { children } => {
            for child in children {
                substitute_destructured_view(child, item_var, fields);
            }
        }
        ViewNodeIR::ContextProvider {
            value, children, ..
        } => {
            substitute_destructured_expr(value, item_var, fields);
            for child in children {
                substitute_destructured_view(child, item_var, fields);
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
            substitute_destructured_expr(to, item_var, fields);
            if let Some(dc) = dynamic_class {
                substitute_destructured_expr(dc, item_var, fields);
            }
            for (_, v) in dynamic_style {
                substitute_destructured_expr(v, item_var, fields);
            }
            for child in children {
                substitute_destructured_view(child, item_var, fields);
            }
        }
        ViewNodeIR::Navigate { to, .. } => substitute_destructured_expr(to, item_var, fields),
        ViewNodeIR::Routes { routes } => {
            for r in routes {
                substitute_destructured_view(&mut r.element, item_var, fields);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::EscapeHatch { .. }
        | ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::Empty => {}
    }
}

fn substitute_destructured_expr(
    expr: &mut ExprIR,
    item_var: &str,
    fields: &HashMap<String, String>,
) {
    match expr {
        ExprIR::Ident(name) => {
            if let Some(prop) = fields.get(name.as_str()) {
                *expr = ExprIR::Member {
                    object: Box::new(ExprIR::Ident(item_var.to_string())),
                    property: prop.clone(),
                };
            }
        }
        ExprIR::Member { object, .. }
        | ExprIR::Unary {
            operand: object, ..
        }
        | ExprIR::Await(object) => {
            substitute_destructured_expr(object, item_var, fields);
        }
        ExprIR::Index { object, index } => {
            substitute_destructured_expr(object, item_var, fields);
            substitute_destructured_expr(index, item_var, fields);
        }
        ExprIR::Binary { left, right, .. } => {
            substitute_destructured_expr(left, item_var, fields);
            substitute_destructured_expr(right, item_var, fields);
        }
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            substitute_destructured_expr(test, item_var, fields);
            substitute_destructured_expr(consequent, item_var, fields);
            substitute_destructured_expr(alternate, item_var, fields);
        }
        ExprIR::Template(parts) => {
            for part in parts {
                if let rusty_ir::TemplatePart::Expr(e) = part {
                    substitute_destructured_expr(e, item_var, fields);
                }
            }
        }
        ExprIR::ArrayLit(items) => {
            for item in items {
                match item {
                    rusty_ir::SpreadItem::Item(e) | rusty_ir::SpreadItem::Spread(e) => {
                        substitute_destructured_expr(e, item_var, fields);
                    }
                }
            }
        }
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields: obj_fields,
            computed_fields,
            ..
        } => {
            if let Some(s) = spread {
                substitute_destructured_expr(s, item_var, fields);
            }
            for s in extra_spreads {
                substitute_destructured_expr(s, item_var, fields);
            }
            for f in obj_fields {
                substitute_destructured_expr(&mut f.value, item_var, fields);
            }
            for (k, v) in computed_fields {
                substitute_destructured_expr(k, item_var, fields);
                substitute_destructured_expr(v, item_var, fields);
            }
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            substitute_destructured_expr(callee, item_var, fields);
            for a in args {
                substitute_destructured_expr(a, item_var, fields);
            }
        }
        ExprIR::Spread(inner) | ExprIR::InstanceOf { expr: inner, .. } => {
            substitute_destructured_expr(inner, item_var, fields);
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            substitute_destructured_expr(receiver, item_var, fields);
            for a in args {
                substitute_destructured_expr(a, item_var, fields);
            }
        }
        ExprIR::OptionalChain { object, op } => {
            substitute_destructured_expr(object, item_var, fields);
            match op {
                rusty_ir::OptionalChainOp::Member(_) => {}
                rusty_ir::OptionalChainOp::Index(idx) => {
                    substitute_destructured_expr(idx, item_var, fields);
                }
                rusty_ir::OptionalChainOp::Call(args)
                | rusty_ir::OptionalChainOp::MethodCall { args, .. } => {
                    for a in args {
                        substitute_destructured_expr(a, item_var, fields);
                    }
                }
            }
        }
        ExprIR::ArrowFn { params, body, .. } => {
            let mut filtered = fields.clone();
            for p in params {
                filtered.remove(&p.name);
            }
            if !filtered.is_empty() {
                match body {
                    rusty_ir::ArrowBody::Expr(e) => {
                        substitute_destructured_expr(e, item_var, &filtered);
                    }
                    rusty_ir::ArrowBody::Block(stmts) => {
                        for s in stmts {
                            substitute_destructured_stmt(s, item_var, &mut filtered);
                        }
                    }
                }
            }
        }
        ExprIR::Fetch {
            url, headers, body, ..
        } => {
            substitute_destructured_expr(url, item_var, fields);
            if let Some(h) = headers {
                substitute_destructured_expr(h, item_var, fields);
            }
            if let Some(b) = body {
                substitute_destructured_expr(b, item_var, fields);
            }
        }
        ExprIR::Jsx(view) => substitute_destructured_view(view, item_var, fields),
        ExprIR::Update { target: inner, .. } | ExprIR::Delete(inner) => {
            substitute_destructured_expr(inner, item_var, fields);
        }
        ExprIR::Assign { target, value, .. } => {
            substitute_destructured_expr(target, item_var, fields);
            substitute_destructured_expr(value, item_var, fields);
        }
        ExprIR::SuperCall(args) => {
            for a in args {
                substitute_destructured_expr(a, item_var, fields);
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

fn substitute_destructured_stmt(
    stmt: &mut rusty_ir::StmtIR,
    item_var: &str,
    fields: &mut HashMap<String, String>,
) {
    match stmt {
        rusty_ir::StmtIR::Let { name, init, .. } => {
            substitute_destructured_expr(init, item_var, fields);
            fields.remove(name);
        }
        rusty_ir::StmtIR::Assign { target, value, .. } => {
            substitute_destructured_expr(target, item_var, fields);
            substitute_destructured_expr(value, item_var, fields);
        }
        rusty_ir::StmtIR::Expr(e)
        | rusty_ir::StmtIR::Return(Some(e))
        | rusty_ir::StmtIR::Throw(e) => substitute_destructured_expr(e, item_var, fields),
        rusty_ir::StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            substitute_destructured_expr(test, item_var, fields);
            let mut then_fields = fields.clone();
            for s in consequent {
                substitute_destructured_stmt(s, item_var, &mut then_fields);
            }
            if let Some(alt) = alternate {
                let mut else_fields = fields.clone();
                for s in alt {
                    substitute_destructured_stmt(s, item_var, &mut else_fields);
                }
            }
        }
        rusty_ir::StmtIR::While { test, body } => {
            substitute_destructured_expr(test, item_var, fields);
            let mut inner = fields.clone();
            for s in body {
                substitute_destructured_stmt(s, item_var, &mut inner);
            }
        }
        rusty_ir::StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            let mut inner = fields.clone();
            if let Some(i) = init {
                substitute_destructured_stmt(i, item_var, &mut inner);
            }
            if let Some(t) = test {
                substitute_destructured_expr(t, item_var, &inner);
            }
            if let Some(u) = update {
                substitute_destructured_stmt(u, item_var, &mut inner);
            }
            for s in body {
                substitute_destructured_stmt(s, item_var, &mut inner);
            }
        }
        rusty_ir::StmtIR::ForOf {
            binding,
            iterable,
            body,
        } => {
            substitute_destructured_expr(iterable, item_var, fields);
            let mut inner = fields.clone();
            inner.remove(binding);
            for s in body {
                substitute_destructured_stmt(s, item_var, &mut inner);
            }
        }
        rusty_ir::StmtIR::Switch {
            discriminant,
            cases,
        } => {
            substitute_destructured_expr(discriminant, item_var, fields);
            for c in cases {
                if let Some(t) = &mut c.test {
                    substitute_destructured_expr(t, item_var, fields);
                }
                let mut inner = fields.clone();
                for s in &mut c.body {
                    substitute_destructured_stmt(s, item_var, &mut inner);
                }
            }
        }
        rusty_ir::StmtIR::TryCatch {
            try_body,
            catch_param,
            catch_body,
            finally_body,
        } => {
            let mut inner = fields.clone();
            for s in try_body {
                substitute_destructured_stmt(s, item_var, &mut inner);
            }
            let mut catch_fields = fields.clone();
            if let Some(p) = catch_param {
                catch_fields.remove(p);
            }
            for s in catch_body {
                substitute_destructured_stmt(s, item_var, &mut catch_fields);
            }
            let mut fin_fields = fields.clone();
            for s in finally_body {
                substitute_destructured_stmt(s, item_var, &mut fin_fields);
            }
        }
        rusty_ir::StmtIR::Return(None)
        | rusty_ir::StmtIR::Break
        | rusty_ir::StmtIR::Continue
        | rusty_ir::StmtIR::PreventDefault
        | rusty_ir::StmtIR::NativeRust(_) => {}
    }
}

fn is_component_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

fn is_nullish_expr(expr: &Expression<'_>) -> bool {
    match unwrap_expr(expr) {
        Expression::NullLiteral(_) | Expression::BooleanLiteral(_) => true,
        Expression::Identifier(id) => id.name == "undefined",
        _ => false,
    }
}

/// Normalize JSX text whitespace following React's JSX whitespace rules and decode common HTML entities.
pub fn normalize_jsx_text(raw: &str) -> String {
    if !raw.contains(['\n', '\r']) {
        return decode_html_entities(raw);
    }

    let lines: Vec<&str> = raw.split('\n').collect();
    let last_non_empty = lines.iter().rposition(|line| {
        !line
            .trim_matches(|c: char| c == '\r' || c.is_whitespace())
            .is_empty()
    });

    let Some(last_idx) = last_non_empty else {
        return String::new();
    };

    let mut out = String::new();
    for (i, raw_line) in lines.iter().enumerate() {
        let mut line = raw_line.trim_end_matches('\r');
        let is_first = i == 0;
        let is_last = i == lines.len() - 1;

        if !is_first {
            line = line.trim_start_matches([' ', '\t']);
        }
        if !is_last {
            line = line.trim_end_matches([' ', '\t']);
        }

        if line.is_empty() {
            continue;
        }

        if !out.is_empty() {
            out.push(' ');
        }
        for ch in line.chars() {
            if ch == '\t' {
                out.push(' ');
            } else {
                out.push(ch);
            }
        }

        if i == last_idx {
            break;
        }
    }

    decode_html_entities(&out)
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let matched = [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
            ("&apos;", "'"),
            ("&nbsp;", " "),
        ]
        .into_iter()
        .find(|(entity, _)| after.starts_with(entity));
        if let Some((entity, replacement)) = matched {
            out.push_str(replacement);
            rest = &after[entity.len()..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn is_create_portal_call(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    match unwrap_expr(&call.callee) {
        Expression::Identifier(id) => id.name == "createPortal",
        Expression::StaticMemberExpression(member) => member.property.name == "createPortal",
        _ => false,
    }
}

/// Return `true` if `expr` contains a JSX element or fragment at its view position.
pub fn expr_contains_jsx(expr: &Expression<'_>) -> bool {
    match unwrap_expr(expr) {
        Expression::JSXElement(_) | Expression::JSXFragment(_) => true,
        Expression::ConditionalExpression(cond) => {
            expr_contains_jsx(&cond.consequent) || expr_contains_jsx(&cond.alternate)
        }
        Expression::LogicalExpression(log) => {
            expr_contains_jsx(&log.left) || expr_contains_jsx(&log.right)
        }
        Expression::CallExpression(call) if is_create_portal_call(call) => call
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .is_some_and(expr_contains_jsx),
        _ => false,
    }
}

/// Return the root JSX element name string (e.g. `"div"`, `"TodoItem"`, `"React.Fragment"`).
pub fn jsx_element_name(name: &JSXElementName<'_>) -> String {
    match name {
        JSXElementName::Identifier(id) => id.name.to_string(),
        JSXElementName::IdentifierReference(id) => id.name.to_string(),
        JSXElementName::NamespacedName(ns) => format!("{}:{}", ns.namespace.name, ns.property.name),
        JSXElementName::MemberExpression(member) => {
            format!(
                "{}.{}",
                jsx_member_obj(&member.object),
                member.property.name
            )
        }
        JSXElementName::ThisExpression(_) => "this".to_string(),
    }
}

fn jsx_member_obj(obj: &JSXMemberExpressionObject<'_>) -> String {
    match obj {
        JSXMemberExpressionObject::IdentifierReference(id) => id.name.to_string(),
        JSXMemberExpressionObject::MemberExpression(m) => {
            format!("{}.{}", jsx_member_obj(&m.object), m.property.name)
        }
        JSXMemberExpressionObject::ThisExpression(_) => "this".to_string(),
    }
}

fn jsx_attr_name(name: &JSXAttributeName<'_>) -> String {
    match name {
        JSXAttributeName::Identifier(id) => id.name.to_string(),
        JSXAttributeName::NamespacedName(ns) => {
            format!("{}:{}", ns.namespace.name, ns.property.name)
        }
    }
}

/// Extract the rendered component name from a `createRoot(...).render(<App />)` statement.
pub fn find_rendered_root_component(expr: &Expression<'_>) -> Option<String> {
    let Expression::CallExpression(call) = unwrap_expr(expr) else {
        return None;
    };
    let callee = unwrap_expr(&call.callee);

    let is_render = match callee {
        Expression::StaticMemberExpression(m) => m.property.name == "render",
        _ => false,
    };
    if !is_render {
        return None;
    }

    let first_arg = call.arguments.first()?.as_expression()?;
    extract_root_jsx_component(first_arg)
}

fn extract_root_jsx_component(expr: &Expression<'_>) -> Option<String> {
    let Expression::JSXElement(el) = unwrap_expr(expr) else {
        return None;
    };
    let name = jsx_element_name(&el.opening_element.name);
    if matches!(name.as_str(), "StrictMode" | "React.StrictMode") {
        for child in &el.children {
            if let JSXChild::Element(inner) = child {
                let inner_name = jsx_element_name(&inner.opening_element.name);
                if is_component_name(&inner_name) {
                    return Some(inner_name);
                }
            }
        }
        None
    } else if is_component_name(&name) {
        Some(name)
    } else {
        None
    }
}
