use rusty_ir::{AppIR, ViewNodeIR};

/// Generate the `PORTING_REPORT.md` markdown summary for a ported application.
pub fn emit_porting_report(app: &AppIR) -> String {
    let report = app.portability_report();
    let mut out = String::new();

    out.push_str(&format!("# Porting Report: {}\n\n", app.title));
    out.push_str(&format!("- **App name**: `{}`\n", app.name));
    out.push_str(&format!("- **Entry file**: `{}`\n", app.entry_file));
    out.push_str(&format!("- **Root component**: `{}`\n", app.root_component));
    out.push_str(&format!(
        "- **Portability score**: **{:.1}%**\n\n",
        report.portability_score
    ));

    out.push_str("## Summary\n\n");
    out.push_str("| Metric | Count |\n");
    out.push_str("| --- | ---: |\n");
    out.push_str(&format!("| Source files | {} |\n", report.total_files));
    out.push_str(&format!("| Components | {} |\n", report.total_components));
    out.push_str(&format!("| Routes | {} |\n", report.total_routes));
    out.push_str(&format!("| Hooks | {} |\n", report.total_hooks));
    out.push_str(&format!("| Types | {} |\n", app.types.len()));
    out.push_str(&format!("| Constants | {} |\n", app.constants.len()));
    out.push_str(&format!(
        "| CSS class rules | {} |\n",
        app.stylesheet.classes.len()
    ));
    out.push_str(&format!(
        "| CSS tag rules | {} |\n",
        app.stylesheet.tags.len()
    ));
    if !app.shaders.is_empty() {
        out.push_str(&format!("| GPU Shaders | {} |\n", app.shaders.len()));
    }
    out.push_str(&format!("| Escape hatches | {} |\n", report.escape_hatches));
    out.push_str(&format!("| Errors | {} |\n", report.error_count));
    out.push_str(&format!("| Warnings | {} |\n", report.warning_count));
    out.push_str(&format!("| Info | {} |\n\n", report.info_count));

    out.push_str("## Components\n\n");
    if app.components.is_empty() {
        out.push_str("_No components detected._\n\n");
    } else {
        out.push_str("| Component | Source | Props | Hooks | Handlers | Escape hatches |\n");
        out.push_str("| --- | --- | ---: | ---: | ---: | ---: |\n");
        for comp in &app.components {
            let hatches = comp.body.count_escape_hatches() + comp.native_directives.len();
            out.push_str(&format!(
                "| `{}` | `{}` | {} | {} | {} | {} |\n",
                comp.name,
                comp.source_file,
                comp.props.len(),
                comp.hooks.len(),
                comp.handlers.len(),
                hatches
            ));
        }
        out.push('\n');
    }

    out.push_str("## Routes\n\n");
    if app.routes.is_empty() {
        out.push_str("_No routes detected._\n\n");
    } else {
        out.push_str("| Path | Component |\n");
        out.push_str("| --- | --- |\n");
        for route in &app.routes {
            out.push_str(&format!("| `{}` | `{}` |\n", route.path, route.component));
        }
        out.push('\n');
    }

    out.push_str("## Styles\n\n");
    out.push_str(&format!(
        "- Class selectors: {}\n- Tag selectors: {}\n- CSS warnings: {}\n\n",
        app.stylesheet.classes.len(),
        app.stylesheet.tags.len(),
        app.stylesheet.warnings.len()
    ));
    if !app.stylesheet.warnings.is_empty() {
        for warn in &app.stylesheet.warnings {
            out.push_str(&format!("- `{warn}`\n"));
        }
        out.push('\n');
    }

    if !app.shaders.is_empty() {
        out.push_str("## GPU Shaders\n\n");
        out.push_str("| Constant | Name | Source |\n");
        out.push_str("| --- | --- | --- |\n");
        for shader in &app.shaders {
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` |\n",
                shader.const_name, shader.name, shader.source_file
            ));
        }
        out.push('\n');
    }

    out.push_str("## Escape Hatches & Native Directives\n\n");
    let mut hatches = Vec::new();
    for comp in &app.components {
        for dir in &comp.native_directives {
            hatches.push(format!("- **{}** directive: `{}`", comp.name, dir.trim()));
        }
        collect_escape_hatches(&comp.name, &comp.body, &mut hatches);
    }
    if hatches.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        for h in hatches {
            out.push_str(&h);
            out.push('\n');
        }
        out.push('\n');
    }

    out.push_str("## Diagnostics\n\n");
    if app.diagnostics.is_empty() {
        out.push_str("_No diagnostics._\n");
    } else {
        for diag in &app.diagnostics {
            out.push_str("```\n");
            out.push_str(&diag.to_string());
            out.push_str("\n```\n\n");
        }
    }

    out
}

fn collect_escape_hatches(component: &str, node: &ViewNodeIR, out: &mut Vec<String>) {
    match node {
        ViewNodeIR::EscapeHatch {
            label,
            fallback_note,
            rust_code,
        } => {
            let kind = if rust_code.is_some() {
                "inline Rust"
            } else {
                "fallback"
            };
            out.push(format!(
                "- **{component}** `{label}` ({kind}): {fallback_note}"
            ));
        }
        ViewNodeIR::Element(el) => {
            for child in &el.children {
                collect_escape_hatches(component, child, out);
            }
        }
        ViewNodeIR::ComponentCall { children, .. }
        | ViewNodeIR::Fragment(children)
        | ViewNodeIR::Router { children }
        | ViewNodeIR::Link { children, .. }
        | ViewNodeIR::NavLink { children, .. }
        | ViewNodeIR::ContextProvider { children, .. } => {
            for child in children {
                collect_escape_hatches(component, child, out);
            }
        }
        ViewNodeIR::Conditional {
            consequent,
            alternate,
            ..
        } => {
            collect_escape_hatches(component, consequent, out);
            if let Some(alt) = alternate {
                collect_escape_hatches(component, alt, out);
            }
        }
        ViewNodeIR::List { item_view, .. } => {
            collect_escape_hatches(component, item_view, out);
        }
        ViewNodeIR::Block { view, .. } => {
            collect_escape_hatches(component, view, out);
        }
        ViewNodeIR::Routes { routes } => {
            for route in routes {
                collect_route_escape_hatches(component, route, out);
            }
        }
        ViewNodeIR::Text(_)
        | ViewNodeIR::ExprText(_)
        | ViewNodeIR::Outlet
        | ViewNodeIR::Navigate { .. }
        | ViewNodeIR::Canvas3D(_)
        | ViewNodeIR::WgslCanvas(_)
        | ViewNodeIR::Empty => {}
    }
}

fn collect_route_escape_hatches(
    component: &str,
    route: &rusty_ir::RouteNode,
    out: &mut Vec<String>,
) {
    collect_escape_hatches(component, &route.element, out);
    for child in &route.children {
        collect_route_escape_hatches(component, child, out);
    }
}
