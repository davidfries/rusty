use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusty_frontend::lower_jsx::normalize_jsx_text;
use rusty_frontend::parse_project;
use rusty_frontend::parse_source_file;
use rusty_frontend::scanner::humanize_name;
use rusty_ir::{
    ArrowBody, AttrValue, BinaryOp, ComponentBodyItem, EventKind, ExprIR, GeometryIR, HookIR,
    MaterialIR, SceneNodeIR, Severity, SpreadItem, StmtIR, TypeDef, TypeIR, Vec3IR, ViewNodeIR,
};
use rusty_style::{Color, CssStylesheet, Display, FontWeight, parse_css};

#[test]
fn lowers_typescript_types_and_aliases() {
    let source = r#"
export interface Item {
  id: number;
  type: string;
  label?: string;
  tags: Array<string>;
  meta: Record<string, number>;
  parent: Item | null;
  onChange: (value: string) => void;
}

export type Filter = "all" | "active" | "completed";
export type Status = "Idle" | "Loading" | "Done";
export type InlineObj = { count: number; ok: boolean };
export type ItemId = number;
"#;
    let module = parse_source_file("src/types.ts", source, &CssStylesheet::default()).unwrap();
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    );
    assert_eq!(module.types.len(), 5);

    match &module.types[0] {
        TypeDef::Struct {
            name,
            fields,
            exported,
        } => {
            assert_eq!(name, "Item");
            assert!(*exported);
            assert_eq!(fields.len(), 7);
            assert_eq!(fields[1].name, "type");
            assert_eq!(fields[1].rust_name, "type_");
            assert!(fields[2].optional);
            assert_eq!(fields[3].ty, TypeIR::Array(Box::new(TypeIR::String)));
            assert_eq!(
                fields[4].ty,
                TypeIR::Map(Box::new(TypeIR::String), Box::new(TypeIR::Number))
            );
            assert_eq!(
                fields[5].ty,
                TypeIR::Option(Box::new(TypeIR::Named("Item".to_string())))
            );
            assert_eq!(
                fields[6].ty,
                TypeIR::Callback {
                    params: vec![TypeIR::String],
                    ret: Box::new(TypeIR::Void),
                }
            );
        }
        other => panic!("expected struct, got {other:?}"),
    }

    assert_eq!(
        module.types[1],
        TypeDef::Alias {
            name: "Filter".to_string(),
            target: TypeIR::String,
            exported: true,
        }
    );
    assert_eq!(
        module.types[2],
        TypeDef::Enum {
            name: "Status".to_string(),
            variants: vec![
                "Idle".to_string(),
                "Loading".to_string(),
                "Done".to_string()
            ],
            exported: true,
        }
    );
    assert!(matches!(
        &module.types[3],
        TypeDef::Struct { name, fields, exported: true }
            if name == "InlineObj" && fields.len() == 2
    ));
    assert_eq!(
        module.types[4],
        TypeDef::Alias {
            name: "ItemId".to_string(),
            target: TypeIR::Number,
            exported: true,
        }
    );
}

#[test]
fn lowers_hooks_expressions_and_statements() {
    let source = r#"
export const Counter: React.FC<{ initialCount: number }> = ({ initialCount = 0 }) => {
  const [count, setCount] = useState(initialCount);
  const [items, setItems] = useState<string[]>(["a"]);
  const [input, setInput] = useState("");
  const doubled = useMemo(() => count * 2, [count]);
  const bump = useCallback(() => {
    setCount(count + 1);
  }, [count]);
  const loc = useLocation();

  useEffect(() => {
    async function load() {
      const res = await fetch("/api/items", {
        method: "POST",
        body: JSON.stringify({ count }),
      });
      const data = await res.json();
      setItems([...items, data]);
    }
    void load();
  }, [count]);

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const next = { ...{ a: 1 }, b: input };
    const nativeVal = rustyNative("42");
    setInput("");
  };

  return (
    <form onSubmit={handleSubmit}>
      {doubled > 0 && <span>{doubled}</span>}
      <input value={input} onChange={(e) => setInput(e.target.value)} />
      {loc.pathname}
    </form>
  );
};
"#;
    let module = parse_source_file("src/Counter.tsx", source, &CssStylesheet::default()).unwrap();
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    );
    assert_eq!(module.components.len(), 1);

    let comp = &module.components[0];
    assert_eq!(comp.name, "Counter");
    assert_eq!(comp.props.len(), 1);
    assert_eq!(comp.props[0].name, "initialCount");
    assert_eq!(comp.props[0].rust_name, "initial_count");
    assert_eq!(comp.props[0].ty, TypeIR::Number);
    assert!(comp.props[0].optional);
    assert_eq!(comp.props[0].default_value, Some(ExprIR::NumberLit(0.0)));

    assert_eq!(comp.hooks.len(), 7);
    assert!(matches!(
        &comp.hooks[0],
        HookIR::UseState { state_var, setter_var, value_type: TypeIR::Number, .. }
            if state_var == "count" && setter_var == "setCount"
    ));
    assert!(matches!(
        &comp.hooks[3],
        HookIR::UseMemo { var_name, body: ArrowBody::Expr(_), deps, .. }
            if var_name == "doubled" && deps.len() == 1
    ));
    assert!(matches!(
        &comp.hooks[4],
        HookIR::UseCallback { var_name, .. } if var_name == "bump"
    ));
    assert!(matches!(
        &comp.hooks[5],
        HookIR::UseLocation { var_name } if var_name == "loc"
    ));
    match &comp.hooks[6] {
        HookIR::UseEffect {
            body,
            deps,
            is_async,
        } => {
            assert!(*is_async);
            assert_eq!(deps.as_ref().map(|d| d.len()), Some(1));
            assert!(matches!(
                &body[0],
                StmtIR::Let {
                    name,
                    init: ExprIR::Await(inner),
                    ..
                } if name == "res" && matches!(inner.as_ref(), ExprIR::Fetch { method: Some(m), body: Some(_), .. } if m == "POST")
            ));
            assert!(matches!(
                &body[2],
                StmtIR::Expr(ExprIR::Call { args, .. })
                    if matches!(
                        args.first(),
                        Some(ExprIR::ArrayLit(items))
                            if matches!(items.first(), Some(SpreadItem::Spread(_)))
                    )
            ));
        }
        other => panic!("expected UseEffect, got {other:?}"),
    }

    assert_eq!(comp.handlers.len(), 1);
    let submit = &comp.handlers[0];
    assert_eq!(submit.name, "handleSubmit");
    assert_eq!(submit.body[0], StmtIR::PreventDefault);
    assert!(matches!(
        &submit.body[1],
        StmtIR::Let {
            init: ExprIR::ObjectLit { spread: Some(_), fields, .. },
            ..
        } if fields.len() == 1 && fields[0].key == "b"
    ));
    assert!(matches!(
        &submit.body[2],
        StmtIR::Let {
            init: ExprIR::NativeRust(code),
            ..
        } if code == "42"
    ));

    match &comp.body {
        ViewNodeIR::Element(form) => {
            assert_eq!(form.tag, "form");
            assert!(form.events.iter().any(|e| e.event == EventKind::Submit));
            assert!(matches!(
                &form.children[0],
                ViewNodeIR::Conditional {
                    test: ExprIR::Binary {
                        op: BinaryOp::Gt,
                        ..
                    },
                    alternate: None,
                    ..
                }
            ));
            match &form.children[1] {
                ViewNodeIR::Element(input) => {
                    assert_eq!(input.events.len(), 1);
                    assert_eq!(input.events[0].event, EventKind::Change);
                    assert!(matches!(
                        &input.events[0].handler,
                        ExprIR::ArrowFn {
                            body: ArrowBody::Expr(expr),
                            ..
                        } if matches!(expr.as_ref(), ExprIR::Call { args, .. } if args == &[ExprIR::EventTargetValue])
                    ));
                }
                other => panic!("expected input element, got {other:?}"),
            }
        }
        other => panic!("expected form element, got {other:?}"),
    }
}

#[test]
fn detects_browser_apis_escape_hatches_and_parse_errors() {
    let source = r#"
export function StorageWidget() {
  // @rusty-native: use native key-value store
  const a = localStorage.getItem("k");
  const b = sessionStorage.getItem("s");
  const c = document.title;
  const d = navigator.userAgent;
  return <div>{a}{b}{c}{d}</div>;
}
"#;
    let module = parse_source_file("src/Storage.tsx", source, &CssStylesheet::default()).unwrap();
    assert_eq!(module.components.len(), 1);
    assert_eq!(
        module.components[0].native_directives,
        vec!["use native key-value store".to_string()]
    );

    let browser_warnings: Vec<_> = module
        .diagnostics
        .iter()
        .filter(|d| d.code == "RUSTY_BROWSER_API")
        .collect();
    assert_eq!(browser_warnings.len(), 3);
    assert!(browser_warnings[0].span.as_ref().unwrap().line == 5);
    assert!(browser_warnings[0].suggestion.is_some());
    assert!(module.components[0].locals.iter().any(|l| l.name == "a"
        && matches!(&l.init, ExprIR::MethodCall { method, .. } if method == "getItem")));

    let escape_infos: Vec<_> = module
        .diagnostics
        .iter()
        .filter(|d| d.code == "RUSTY_ESCAPE_HATCH")
        .collect();
    assert_eq!(escape_infos.len(), 1);

    let bad = parse_source_file(
        "src/Broken.tsx",
        "export function {",
        &CssStylesheet::default(),
    )
    .unwrap();
    assert!(
        bad.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_PARSE" && d.severity == Severity::Error)
    );
}

#[test]
fn resolves_css_and_tailwind_styles_and_normalizes_jsx_text() {
    let css = parse_css(
        r#"
.card {
  background-color: #1e293b;
  padding: 16px;
}
"#,
    );
    let source = r##"
export function Box() {
  return (
    <>
      <div className="card flex gap-4 unknown-cls" style={{ color: "#38bdf8", fontWeight: 700 }}>
        Hello
        world
      </div>
      <p>Value:{" "}<span>ok</span></p>
    </>
  );
}
"##;
    let module = parse_source_file("src/Box.tsx", source, &css).unwrap();
    let style_warnings: Vec<_> = module
        .diagnostics
        .iter()
        .filter(|d| d.code == "RUSTY_STYLE")
        .collect();
    assert_eq!(style_warnings.len(), 1);

    match &module.components[0].body {
        ViewNodeIR::Fragment(children) => {
            match &children[0] {
                ViewNodeIR::Element(div) => {
                    assert_eq!(div.style.display, Some(Display::Flex));
                    assert_eq!(div.style.background_color, Some(Color::rgb(30, 41, 59)));
                    assert_eq!(div.style.color, Some(Color::rgb(56, 189, 248)));
                    assert_eq!(div.style.font_weight, Some(FontWeight::Bold));
                    assert_eq!(
                        div.children,
                        vec![ViewNodeIR::Text("Hello world".to_string())]
                    );
                }
                other => panic!("expected div, got {other:?}"),
            }
            match &children[1] {
                ViewNodeIR::Element(p) => {
                    assert_eq!(p.children[0], ViewNodeIR::Text("Value:".to_string()));
                    assert_eq!(p.children[1], ViewNodeIR::Text(" ".to_string()));
                }
                other => panic!("expected p, got {other:?}"),
            }
        }
        other => panic!("expected fragment, got {other:?}"),
    }

    assert_eq!(normalize_jsx_text("\n   \n  "), "");
    assert_eq!(normalize_jsx_text("\n    Task #"), "Task #");
    assert_eq!(normalize_jsx_text(" "), " ");
    assert_eq!(humanize_name("todo-dashboard"), "Todo Dashboard");
}

#[test]
fn parses_todo_dashboard_example_project() {
    let project_dir = Path::new("../../examples/todo-dashboard");
    let app = parse_project(project_dir).expect("parse todo-dashboard");

    assert!(
        !app.has_errors(),
        "unexpected errors: {:?}",
        app.diagnostics
    );
    assert_eq!(app.name, "todo-dashboard");
    assert_eq!(app.title, "Todo Dashboard");
    assert_eq!(app.entry_file, "src/main.tsx");
    assert_eq!(app.root_component, "App");

    let mut comp_names: Vec<&str> = app.components.iter().map(|c| c.name.as_str()).collect();
    comp_names.sort();
    assert_eq!(
        comp_names,
        vec![
            "AboutPage",
            "App",
            "DetailPage",
            "HomePage",
            "Navbar",
            "StatsPage",
            "TodoItem",
        ]
    );

    let type_names: Vec<&str> = app
        .types
        .iter()
        .map(|t| match t {
            TypeDef::Struct { name, .. }
            | TypeDef::Enum { name, .. }
            | TypeDef::Alias { name, .. } => name.as_str(),
        })
        .collect();
    for expected in ["Todo", "TodoStats", "TodoItemProps", "RemoteTodo"] {
        assert!(
            type_names.contains(&expected),
            "missing type {expected} in {type_names:?}"
        );
    }

    let const_names: Vec<&str> = app.constants.iter().map(|c| c.name.as_str()).collect();
    for expected in ["INITIAL_TODOS", "SAMPLE_STATS"] {
        assert!(
            const_names.contains(&expected),
            "missing constant {expected} in {const_names:?}"
        );
    }

    let route_paths: Vec<&str> = app.routes.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(route_paths, vec!["/", "/todo/:id", "/stats", "/about"]);

    // Verify cross-file prop resolution on TodoItem.
    let todo_item = app
        .components
        .iter()
        .find(|c| c.name == "TodoItem")
        .unwrap();
    assert_eq!(todo_item.props.len(), 3);
    assert_eq!(todo_item.props[0].name, "todo");
    assert_eq!(todo_item.props[0].ty, TypeIR::Named("Todo".to_string()));
    assert_eq!(todo_item.props[1].rust_name, "on_toggle");
    assert!(matches!(todo_item.props[1].ty, TypeIR::Callback { .. }));

    // Verify HomePage hooks and handlers.
    let home = app
        .components
        .iter()
        .find(|c| c.name == "HomePage")
        .unwrap();
    assert!(
        home.hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseState { state_var, .. } if state_var == "todos"))
    );
    assert!(
        home.hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseRef { var_name, .. } if var_name == "nextId"))
    );
    assert!(home.hooks.iter().any(
        |h| matches!(h, HookIR::UseEffect { is_async: true, deps: Some(d), .. } if d.is_empty())
    ));
    assert!(
        home.hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseMemo { var_name, .. } if var_name == "filteredTodos"))
    );
    assert!(
        home.hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseMemo { var_name, .. } if var_name == "remainingCount"))
    );

    let handler_names: Vec<&str> = home.handlers.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(
        handler_names,
        vec!["handleAdd", "handleToggle", "handleDelete"]
    );

    // Verify DetailPage hooks.
    let detail = app
        .components
        .iter()
        .find(|c| c.name == "DetailPage")
        .unwrap();
    assert!(
        detail
            .hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseParams { var_name } if var_name == "params"))
    );
    assert!(
        detail
            .hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseNavigate { var_name } if var_name == "navigate"))
    );

    // Verify StatsPage browser API warning + escape hatch directive.
    let stats = app
        .components
        .iter()
        .find(|c| c.name == "StatsPage")
        .unwrap();
    assert_eq!(stats.native_directives.len(), 1);
    assert!(stats.native_directives[0].contains("platform preferences store"));

    assert!(!app.diagnostics.iter().any(|d| {
        d.code == "RUSTY_BROWSER_API"
            && d.severity == Severity::Warning
            && d.span
                .as_ref()
                .is_some_and(|s| s.file.ends_with("StatsPage.tsx"))
    }));
    assert!(app.diagnostics.iter().any(|d| {
        d.code == "RUSTY_ESCAPE_HATCH"
            && d.severity == Severity::Info
            && d.span
                .as_ref()
                .is_some_and(|s| s.file.ends_with("StatsPage.tsx"))
    }));
    // font-family is now supported, so App.css parses cleanly without RUSTY_CSS warnings.
    assert!(
        !app.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_CSS" && d.severity == Severity::Warning)
    );
    assert!(
        app.stylesheet
            .tags
            .get("body")
            .and_then(|s| s.font_family.as_ref())
            .is_some()
    );
    // Verify main.tsx boilerplate did not emit a spurious document.getElementById warning.
    assert!(!app.diagnostics.iter().any(|d| {
        d.code == "RUSTY_BROWSER_API"
            && d.span
                .as_ref()
                .is_some_and(|s| s.file.ends_with("main.tsx"))
    }));
    // Verify App renders a Router with 4 Routes.
    let app_comp = app.components.iter().find(|c| c.name == "App").unwrap();
    assert!(matches!(&app_comp.body, ViewNodeIR::Router { .. }));

    // Verify HomePage's async useEffect inlined loadRemoteTodos with Fetch and TryCatch.
    let effect = home
        .hooks
        .iter()
        .find_map(|h| match h {
            HookIR::UseEffect { body, is_async, .. } => Some((body, *is_async)),
            _ => None,
        })
        .unwrap();
    assert!(effect.1);
    assert!(
        effect
            .0
            .iter()
            .any(|s| matches!(s, StmtIR::TryCatch { .. }))
    );

    // Ensure every RUSTY_STYLE diagnostic (e.g. border-b/border-t not yet in rusty-style)
    // is surfaced as a warning with an accurate source span.
    for diag in app.diagnostics.iter().filter(|d| d.code == "RUSTY_STYLE") {
        assert_eq!(diag.severity, Severity::Warning);
        assert!(diag.span.is_some());
    }
}

struct TempProject(PathBuf);

impl TempProject {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("src/shaders")).unwrap();
        fs::create_dir_all(dir.join("src/pages")).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, contents: &str) {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn scans_wgsl_shaders_and_resolves_imports() {
    let proj = TempProject::new("rusty_wgsl_scan");
    proj.write("package.json", r#"{ "name": "shader-demo" }"#);
    let aurora_wgsl = "@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4(0.0); }";
    let plasma_wgsl = "@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4(1.0); }";
    proj.write("src/shaders/aurora.wgsl", aurora_wgsl);
    proj.write("src/shaders/plasmaField.wgsl", plasma_wgsl);
    proj.write(
        "src/pages/ShaderPage.tsx",
        r#"
import auroraShader from "../shaders/aurora.wgsl?raw";
import plasma from "../shaders/plasmaField.wgsl";

export function ShaderPage() {
  const speed = 1.5;
  return (
    <div>
      <WgslCanvas wgsl={auroraShader} uniforms={{ speed }} className="w-full" />
      <WebGPUCanvas
        wgsl={plasma}
        vertexEntry="custom_vs"
        fragmentEntry="custom_fs"
        uniforms={{ intensity: 2.0 }}
      />
    </div>
  );
}
"#,
    );
    proj.write(
        "src/App.tsx",
        r#"
import { ShaderPage } from "./pages/ShaderPage";
export default function App() {
  return <ShaderPage />;
}
"#,
    );

    let app = parse_project(&proj.0).expect("parse shader-demo");
    assert!(
        !app.has_errors(),
        "unexpected errors: {:?}",
        app.diagnostics
    );
    assert_eq!(app.shaders.len(), 2);

    assert_eq!(app.shaders[0].name, "aurora");
    assert_eq!(app.shaders[0].const_name, "SHADER_AURORA");
    assert_eq!(app.shaders[0].source_file, "src/shaders/aurora.wgsl");
    assert_eq!(app.shaders[0].wgsl, aurora_wgsl);

    assert_eq!(app.shaders[1].name, "plasmaField");
    assert_eq!(app.shaders[1].const_name, "SHADER_PLASMA_FIELD");
    assert_eq!(app.shaders[1].source_file, "src/shaders/plasmaField.wgsl");
    assert_eq!(app.shaders[1].wgsl, plasma_wgsl);

    let page = app
        .components
        .iter()
        .find(|c| c.name == "ShaderPage")
        .unwrap();
    match &page.body {
        ViewNodeIR::Element(div) => {
            match &div.children[0] {
                ViewNodeIR::WgslCanvas(canvas) => {
                    assert_eq!(canvas.wgsl, ExprIR::Ident("SHADER_AURORA".to_string()));
                    assert_eq!(canvas.vertex_entry, "vs_main");
                    assert_eq!(canvas.fragment_entry, "fs_main");
                    assert_eq!(
                        canvas.uniforms,
                        vec![("speed".to_string(), ExprIR::Ident("speed".to_string()))]
                    );
                }
                other => panic!("expected WgslCanvas, got {other:?}"),
            }
            match &div.children[1] {
                ViewNodeIR::WgslCanvas(canvas) => {
                    assert_eq!(
                        canvas.wgsl,
                        ExprIR::Ident("SHADER_PLASMA_FIELD".to_string())
                    );
                    assert_eq!(canvas.vertex_entry, "custom_vs");
                    assert_eq!(canvas.fragment_entry, "custom_fs");
                    assert_eq!(
                        canvas.uniforms,
                        vec![("intensity".to_string(), ExprIR::NumberLit(2.0))]
                    );
                }
                other => panic!("expected WebGPUCanvas -> WgslCanvas, got {other:?}"),
            }
        }
        other => panic!("expected div wrapper, got {other:?}"),
    }

    assert_eq!(app.portability_report().portability_score, 100.0);
}

#[test]
fn lowers_r3f_canvas3d_scene_graph() {
    let source = r##"
import customShader from "./shaders/custom.wgsl?raw";

export function SceneView() {
  return (
    <Canvas
      className="flex w-full"
      style={{ backgroundColor: "#020617" }}
      camera={{ position: [0, 2, 5], fov: 45, target: [0, 0, 0] }}
    >
      <color attach="background" args={["#0f172a"]} />
      <OrbitControls />
      <ambientLight intensity={0.4} color="#ffffff" />
      <directionalLight position={[5, 10, 7]} intensity={1.2} />
      <pointLight position={[1, 2, 3]} color="#38bdf8" />
      <mesh position={[0, 1, 0]} rotation={[0, 0.5, 0]} scale={2} spin={[0, 1, 0]}>
        <boxGeometry args={[1, 1, 1]} />
        <meshStandardMaterial color="#f97316" roughness={0.3} metalness={0.8} wireframe />
      </mesh>
      <group position={[2, 0, 0]}>
        <mesh>
          <sphereGeometry args={[0.5, 32, 32]} />
          <meshBasicMaterial color="#22c55e" />
        </mesh>
        <mesh>
          <torusGeometry args={[1, 0.3, 16, 64]} />
          <shaderMaterial wgsl={customShader} uniforms={{ speed: 1.5 }} />
        </mesh>
        <mesh>
          <planeGeometry args={[10, 10]} />
        </mesh>
        <mesh>
          <cylinderGeometry args={[0.5, 0.5, 2]} />
        </mesh>
      </group>
    </Canvas>
  );
}
"##;

    let module = parse_source_file("src/SceneView.tsx", source, &CssStylesheet::default()).unwrap();
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error || d.severity == Severity::Warning),
        "unexpected diagnostics: {:?}",
        module.diagnostics
    );
    assert!(
        module
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_GPU_SCENE" && d.severity == Severity::Info)
    );

    match &module.components[0].body {
        ViewNodeIR::Canvas3D(canvas) => {
            assert_eq!(canvas.style.display, Some(Display::Flex));
            assert_eq!(canvas.background, Some(Color::rgb(15, 23, 42)));
            assert!(canvas.orbit_controls);
            assert_eq!(canvas.camera.fov, Some(ExprIR::NumberLit(45.0)));
            assert_eq!(
                canvas.camera.position,
                Some(Vec3IR {
                    x: ExprIR::NumberLit(0.0),
                    y: ExprIR::NumberLit(2.0),
                    z: ExprIR::NumberLit(5.0),
                })
            );
            assert_eq!(
                canvas.camera.target,
                Some(Vec3IR {
                    x: ExprIR::NumberLit(0.0),
                    y: ExprIR::NumberLit(0.0),
                    z: ExprIR::NumberLit(0.0),
                })
            );
            assert_eq!(canvas.children.len(), 5);
            assert!(matches!(
                &canvas.children[0],
                SceneNodeIR::AmbientLight {
                    intensity: Some(ExprIR::NumberLit(i)),
                    color: Some(ExprIR::StringLit(c)),
                } if (*i - 0.4).abs() < f64::EPSILON && c == "#ffffff"
            ));
            assert!(matches!(
                &canvas.children[1],
                SceneNodeIR::DirectionalLight {
                    position: Some(_),
                    intensity: Some(ExprIR::NumberLit(i)),
                    ..
                } if (*i - 1.2).abs() < f64::EPSILON
            ));
            assert!(matches!(
                &canvas.children[2],
                SceneNodeIR::PointLight {
                    position: Some(_),
                    color: Some(ExprIR::StringLit(c)),
                    ..
                } if c == "#38bdf8"
            ));
            match &canvas.children[3] {
                SceneNodeIR::Mesh {
                    geometry,
                    material,
                    scale,
                    spin,
                    ..
                } => {
                    assert_eq!(
                        geometry,
                        &GeometryIR::Box {
                            args: vec![
                                ExprIR::NumberLit(1.0),
                                ExprIR::NumberLit(1.0),
                                ExprIR::NumberLit(1.0),
                            ]
                        }
                    );
                    assert_eq!(
                        material,
                        &MaterialIR::Standard {
                            color: Some(ExprIR::StringLit("#f97316".to_string())),
                            roughness: Some(ExprIR::NumberLit(0.3)),
                            metalness: Some(ExprIR::NumberLit(0.8)),
                            wireframe: Some(ExprIR::BoolLit(true)),
                        }
                    );
                    assert_eq!(
                        scale,
                        &Some(Vec3IR {
                            x: ExprIR::NumberLit(2.0),
                            y: ExprIR::NumberLit(2.0),
                            z: ExprIR::NumberLit(2.0),
                        })
                    );
                    assert!(spin.is_some());
                }
                other => panic!("expected Mesh, got {other:?}"),
            }
            match &canvas.children[4] {
                SceneNodeIR::Group { children, .. } => {
                    assert_eq!(children.len(), 4);
                    assert!(matches!(
                        &children[0],
                        SceneNodeIR::Mesh {
                            geometry: GeometryIR::Sphere { args },
                            material: MaterialIR::Basic { .. },
                            ..
                        } if args.len() == 3
                    ));
                    assert!(matches!(
                        &children[1],
                        SceneNodeIR::Mesh {
                            geometry: GeometryIR::Torus { args },
                            material: MaterialIR::Shader { wgsl, uniforms },
                            ..
                        } if args.len() == 4
                            && wgsl == &ExprIR::Ident("SHADER_CUSTOM".to_string())
                            && uniforms == &[("speed".to_string(), ExprIR::NumberLit(1.5))]
                    ));
                    assert!(matches!(
                        &children[2],
                        SceneNodeIR::Mesh {
                            geometry: GeometryIR::Plane { args },
                            ..
                        } if args.len() == 2
                    ));
                    assert!(matches!(
                        &children[3],
                        SceneNodeIR::Mesh {
                            geometry: GeometryIR::Cylinder { args },
                            ..
                        } if args.len() == 3
                    ));
                }
                other => panic!("expected Group, got {other:?}"),
            }
        }
        other => panic!("expected Canvas3D, got {other:?}"),
    }
}

#[test]
fn lowers_wgsl_data_attr_canvas_use_frame_and_webgpu_diag() {
    let source = r#"
import auroraShader from "./shaders/aurora.wgsl?raw";

export function Spinner() {
  useFrame((_state, delta) => {
    const step = delta * 2.0;
  });
  useFrame((state, dt) => {
    const t = state.clock.elapsedTime;
  });
  const gpu = navigator.gpu;
  const storage = window.localStorage.getItem("k");
  const title = document.title;
  return (
    <div>
      <canvas data-wgsl={auroraShader} data-uniforms={{ speed: 1.5 }} />
      <canvas className="w-full" />
    </div>
  );
}
"#;

    let module = parse_source_file("src/Spinner.tsx", source, &CssStylesheet::default()).unwrap();
    let comp = &module.components[0];

    assert_eq!(comp.hooks.len(), 2);
    assert!(matches!(
        &comp.hooks[0],
        HookIR::UseFrame {
            delta_var,
            elapsed_var: None,
            body,
        } if delta_var == "delta" && body.len() == 1
    ));
    assert!(matches!(
        &comp.hooks[1],
        HookIR::UseFrame {
            delta_var,
            elapsed_var: Some(elapsed),
            body,
        } if delta_var == "dt" && elapsed == "state" && body.len() == 1
    ));

    let wgpu_infos: Vec<_> = module
        .diagnostics
        .iter()
        .filter(|d| d.code == "RUSTY_WGPU_PORTED")
        .collect();
    assert_eq!(wgpu_infos.len(), 1);
    assert_eq!(wgpu_infos[0].severity, Severity::Info);
    assert_eq!(
        wgpu_infos[0].message,
        "WebGPU `navigator.gpu` maps natively to Rusty's wgpu backend"
    );

    let browser_warnings: Vec<_> = module
        .diagnostics
        .iter()
        .filter(|d| d.code == "RUSTY_BROWSER_API")
        .collect();
    assert_eq!(browser_warnings.len(), 1);

    match &comp.body {
        ViewNodeIR::Element(div) => {
            assert!(matches!(
                &div.children[0],
                ViewNodeIR::WgslCanvas(canvas)
                    if canvas.wgsl == ExprIR::Ident("SHADER_AURORA".to_string())
                        && canvas.vertex_entry == "vs_main"
                        && canvas.fragment_entry == "fs_main"
                        && canvas.uniforms == vec![("speed".to_string(), ExprIR::NumberLit(1.5))]
            ));
            assert!(matches!(
                &div.children[1],
                ViewNodeIR::Element(el) if el.tag == "canvas"
            ));
        }
        other => panic!("expected div wrapper, got {other:?}"),
    }
}

#[test]
fn lowers_react_namespace_hooks_fragment_null_state_and_event_helpers() {
    let source = r#"
import React from "react";

export function Widget() {
  const [selected, setSelected] = React.useState(null);
  const elRef = React.useRef(null);
  const label = React.useMemo(() => "hi", [selected]);
  const cb = React.useCallback((x: string) => {
    setSelected(x);
  }, []);
  React.useEffect(() => {
    setSelected("ready");
  }, []);

  const keys = [{ key: "a" }].map((e) => e.key);

  return (
    <React.Fragment>
      <input
        onChange={(e) => setSelected(e.currentTarget.value)}
        onKeyDown={(evt) => {
          if (evt.key === "Enter") {
            cb(label);
          }
        }}
      />
      <span>{keys.length}</span>
    </React.Fragment>
  );
}
"#;

    let module = parse_source_file("src/Widget.tsx", source, &CssStylesheet::default()).unwrap();
    let comp = &module.components[0];

    assert!(matches!(
        &comp.hooks[0],
        HookIR::UseState {
            state_var,
            value_type: TypeIR::Option(inner),
            ..
        } if state_var == "selected" && **inner == TypeIR::JsonValue
    ));
    assert!(matches!(
        &comp.hooks[1],
        HookIR::UseRef {
            var_name,
            value_type: TypeIR::Option(inner),
            ..
        } if var_name == "elRef" && **inner == TypeIR::JsonValue
    ));
    assert!(matches!(&comp.hooks[2], HookIR::UseMemo { var_name, .. } if var_name == "label"));
    assert!(matches!(&comp.hooks[3], HookIR::UseCallback { var_name, .. } if var_name == "cb"));
    assert!(matches!(&comp.hooks[4], HookIR::UseEffect { .. }));

    // Ensure `items.map((e) => e.key)` was NOT rewritten to EventTargetValue.
    let keys_local = comp.locals.iter().find(|l| l.name == "keys").unwrap();
    assert!(matches!(
        &keys_local.init,
        ExprIR::MethodCall { method, args, .. }
            if method == "map" && matches!(
                args.first(),
                Some(ExprIR::ArrowFn {
                    body: rusty_ir::ArrowBody::Expr(expr),
                    ..
                }) if matches!(expr.as_ref(), ExprIR::Member { property, .. } if property == "key")
            )
    ));

    match &comp.body {
        ViewNodeIR::Fragment(children) => match &children[0] {
            ViewNodeIR::Element(input) => {
                assert_eq!(input.events.len(), 2);
                assert!(matches!(
                    &input.events[0].handler,
                    ExprIR::ArrowFn {
                        body: rusty_ir::ArrowBody::Expr(expr),
                        ..
                    } if matches!(expr.as_ref(), ExprIR::Call { args, .. } if args == &[ExprIR::EventTargetValue])
                ));
                assert!(matches!(
                    &input.events[1].handler,
                    ExprIR::ArrowFn {
                        body: rusty_ir::ArrowBody::Block(stmts),
                        ..
                    } if matches!(
                        stmts.first(),
                        Some(StmtIR::If {
                            test: ExprIR::Binary { left, .. },
                            ..
                        }) if **left == ExprIR::EventKey
                    )
                ));
            }
            other => panic!("expected input element, got {other:?}"),
        },
        other => panic!("expected React.Fragment, got {other:?}"),
    }
}

#[test]
fn lowers_compound_assign_throw_optional_chain_and_html_entities() {
    let source = r#"
export function Demo(user: any, items: string[], fnOpt: any) {
  function run() {
    let n = 2;
    n *= 3;
    n /= 2;
    n %= 4;
    if (n === 0) {
      throw new Error("boom");
    }
    throw "raw";
  }

  const a = user?.name;
  const b = user?.greet("hi");
  const c = items?.[0];
  const d = user?.profile?.city;
  const e = fnOpt?.(1);

  return <div>Tom &amp; Jerry &lt;3&gt; &quot;ok&quot; &#39;a&#39; &apos;b&apos;&nbsp;end &amp;lt;</div>;
}
"#;

    let module = parse_source_file("src/Demo.tsx", source, &CssStylesheet::default()).unwrap();
    let comp = &module.components[0];

    let run = comp.handlers.iter().find(|h| h.name == "run").unwrap();
    assert!(matches!(
        &run.body[1],
        StmtIR::Assign {
            op: rusty_ir::AssignOp::MulAssign,
            ..
        }
    ));
    assert!(matches!(
        &run.body[2],
        StmtIR::Assign {
            op: rusty_ir::AssignOp::DivAssign,
            ..
        }
    ));
    assert!(matches!(
        &run.body[3],
        StmtIR::Assign {
            op: rusty_ir::AssignOp::ModAssign,
            ..
        }
    ));
    assert!(matches!(
        &run.body[4],
        StmtIR::If { consequent, .. }
            if matches!(consequent.first(), Some(StmtIR::Throw(ExprIR::StringLit(s))) if s == "boom")
    ));
    assert!(matches!(
        &run.body[5],
        StmtIR::Throw(ExprIR::StringLit(s)) if s == "raw"
    ));

    let find_local = |name: &str| &comp.locals.iter().find(|l| l.name == name).unwrap().init;
    assert!(matches!(
        find_local("a"),
        ExprIR::OptionalChain { op: rusty_ir::OptionalChainOp::Member(prop), .. } if prop == "name"
    ));
    assert!(matches!(
        find_local("b"),
        ExprIR::OptionalChain { op: rusty_ir::OptionalChainOp::MethodCall { method, args }, .. }
            if method == "greet" && args.len() == 1
    ));
    assert!(matches!(
        find_local("c"),
        ExprIR::OptionalChain {
            op: rusty_ir::OptionalChainOp::Index(_),
            ..
        }
    ));
    assert!(matches!(
        find_local("d"),
        ExprIR::OptionalChain {
            object,
            op: rusty_ir::OptionalChainOp::Member(city),
        } if city == "city" && matches!(
            object.as_ref(),
            ExprIR::OptionalChain { op: rusty_ir::OptionalChainOp::Member(profile), .. } if profile == "profile"
        )
    ));
    assert!(matches!(
        find_local("e"),
        ExprIR::OptionalChain { op: rusty_ir::OptionalChainOp::Call(args), .. } if args.len() == 1
    ));

    match &comp.body {
        ViewNodeIR::Element(div) => {
            assert_eq!(
                div.children,
                vec![ViewNodeIR::Text(
                    "Tom & Jerry <3> \"ok\" 'a' 'b' end &lt;".to_string()
                )]
            );
        }
        other => panic!("expected div element, got {other:?}"),
    }
}

#[test]
fn scanner_skips_dts_and_dynamic_class_preserves_only_static_inline() {
    let dir = std::env::temp_dir().join(format!("rusty-frontend-slice1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("package.json"), r#"{"name": "slice1-test"}"#).unwrap();
    std::fs::write(
        dir.join("src/vite-env.d.ts"),
        "/// <reference types=\"vite/client\" />\ndeclare const X: string;\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/types.ts"),
        "export interface CardProps { title: string; }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/App.tsx"),
        r##"
import type { CardProps } from "./types";
export function App({ title }: CardProps) {
  const cls = "bg-blue-600";
  return <button className={cls} style={{ color: "#38bdf8" }}>{title}</button>;
}
"##,
    )
    .unwrap();

    let app = parse_project(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        !app.source_files.iter().any(|f| f.ends_with(".d.ts")),
        "expected .d.ts files to be skipped, got {:?}",
        app.source_files
    );
    let comp = app.components.iter().find(|c| c.name == "App").unwrap();
    assert_eq!(comp.props.len(), 1);
    assert_eq!(comp.props[0].name, "title");
    assert_eq!(comp.props[0].ty, TypeIR::String);

    match &comp.body {
        ViewNodeIR::Element(btn) => {
            assert_eq!(btn.style.color, Some(rusty_style::Color::rgb(56, 189, 248)));
            assert_eq!(
                btn.style.background_color, None,
                "default button background must not be baked in when dynamic_class is present"
            );
        }
        other => panic!("expected button element, got {other:?}"),
    }
}

#[test]
fn lowers_enums_extends_utility_types_and_tuples() {
    let proj = TempProject::new("rusty_wave2_types");
    proj.write("package.json", r#"{ "name": "wave2-types" }"#);
    proj.write(
        "src/base.ts",
        r#"
export interface BaseEntity {
  id: number;
  createdAt: string;
}
"#,
    );
    proj.write(
        "src/models.ts",
        r#"
export enum Direction {
  Up = "UP",
  Down = "DOWN",
  Left = 0,
}

export interface User extends BaseEntity {
  name: string;
  nickname?: string;
}

export type PartialUser = Partial<User>;
export type RequiredUser = Required<User>;
export type ReadonlyUser = Readonly<User>;
export type UserName = Pick<User, "name">;
export type UserNoNick = Omit<User, "nickname">;
export type AsyncUser = Promise<User>;
export type UserMap = Map<string, User>;
export type TagSet = Set<string>;
export type NonNullName = NonNullable<string>;
export type Pair = [number, string];
export type Node = ReactNode;
"#,
    );
    proj.write(
        "src/App.tsx",
        "export default function App() { return <div />; }\n",
    );

    let app = parse_project(&proj.0).expect("parse wave2 types");
    assert!(!app.has_errors(), "errors: {:?}", app.diagnostics);

    let direction = app.types.iter().find_map(|t| match t {
        TypeDef::Enum {
            name,
            variants,
            exported,
        } if name == "Direction" => Some((variants, *exported)),
        _ => None,
    });
    assert_eq!(
        direction,
        Some((
            &vec!["Up".to_string(), "Down".to_string(), "Left".to_string()],
            true
        ))
    );

    let user = app.types.iter().find_map(|t| match t {
        TypeDef::Struct { name, fields, .. } if name == "User" => Some(fields),
        _ => None,
    });
    let user_fields = user.expect("User struct");
    let field_names: Vec<&str> = user_fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(field_names, vec!["id", "createdAt", "name", "nickname"]);

    let alias_target = |target_name: &str| {
        app.types
            .iter()
            .find_map(|t| match t {
                TypeDef::Alias { name, target, .. } if name == target_name => Some(target.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        alias_target("PartialUser"),
        TypeIR::Named("User".to_string())
    );
    assert_eq!(
        alias_target("RequiredUser"),
        TypeIR::Named("User".to_string())
    );
    assert_eq!(
        alias_target("ReadonlyUser"),
        TypeIR::Named("User".to_string())
    );
    assert_eq!(alias_target("UserName"), TypeIR::Named("User".to_string()));
    assert_eq!(
        alias_target("UserNoNick"),
        TypeIR::Named("User".to_string())
    );
    assert_eq!(alias_target("AsyncUser"), TypeIR::Named("User".to_string()));
    assert_eq!(
        alias_target("UserMap"),
        TypeIR::Map(
            Box::new(TypeIR::String),
            Box::new(TypeIR::Named("User".to_string()))
        )
    );
    assert_eq!(
        alias_target("TagSet"),
        TypeIR::Array(Box::new(TypeIR::String))
    );
    assert_eq!(alias_target("NonNullName"), TypeIR::String);
    assert_eq!(
        alias_target("Pair"),
        TypeIR::Tuple(vec![TypeIR::Number, TypeIR::String])
    );
    assert_eq!(alias_target("Node"), TypeIR::Named("ReactNode".to_string()));
}

#[test]
fn lowers_contexts_helpers_memo_forward_ref_default_exports_and_children() {
    let source = r#"
import React, { createContext, memo, forwardRef } from "react";

export const ThemeContext = createContext<string>("dark");

export function formatPrice(n: number): string {
  return `$${n}`;
}

const doubleIt = (n: number): number => n * 2;

interface CardProps {
  title: string;
  children?: ReactNode;
}

const Card = memo(({ title, children }: CardProps) => {
  const ready = true;
  const { a, b = 1 } = { a: 10, b: 20 };
  const [first, second] = [1, 2];
  if (!ready) return <p>Loading</p>;
  return (
    <div>
      {title}
      {children}
      {a + b + first + second}
    </div>
  );
});

export const FancyInput = forwardRef((props: { label: string }, _ref: any) => {
  return <input placeholder={props.label} />;
});

export default memo(Card);
"#;

    let module = parse_source_file("src/Card.tsx", source, &CssStylesheet::default()).unwrap();
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    );
    assert_eq!(module.contexts.len(), 1);
    assert_eq!(module.contexts[0].name, "ThemeContext");
    assert_eq!(module.contexts[0].value_type, TypeIR::String);

    let helper_names: Vec<&str> = module.helpers.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(helper_names, vec!["formatPrice", "doubleIt"]);

    let card = module.components.iter().find(|c| c.name == "Card").unwrap();
    assert!(card.exported);
    assert!(card.is_default_export);
    assert!(card.has_children);
    assert_eq!(card.props.len(), 1);
    assert_eq!(card.props[0].name, "title");

    let local_names: Vec<&str> = card.locals.iter().map(|l| l.name.as_str()).collect();
    assert!(local_names.contains(&"a"));
    assert!(local_names.contains(&"b"));
    assert!(local_names.contains(&"first"));
    assert!(local_names.contains(&"second"));

    assert!(matches!(
        &card.body,
        ViewNodeIR::Conditional {
            consequent,
            alternate: Some(_),
            ..
        } if matches!(consequent.as_ref(), ViewNodeIR::Element(el) if el.tag == "p")
    ));
    assert!(module.components.iter().any(|c| c.name == "FancyInput"));

    let anon = parse_source_file(
        "src/BannerView.tsx",
        "export default () => <div>Hi</div>;\n",
        &CssStylesheet::default(),
    )
    .unwrap();
    assert_eq!(anon.components.len(), 1);
    assert_eq!(anon.components[0].name, "BannerView");
    assert!(anon.components[0].is_default_export);
}

#[test]
fn lowers_wave2_hooks_events_router_and_styles() {
    let proj = TempProject::new("rusty_wave2_features");
    proj.write("package.json", r#"{ "name": "wave2-features" }"#);
    proj.write(
        "src/a.css",
        r#"
:root { --accent: #38bdf8; }
#hero { padding: 16px; }
"#,
    );
    proj.write(
        "src/b.css",
        r#"
#hero { margin-top: 8px; }
"#,
    );
    proj.write(
        "src/App.tsx",
        r##"
import React, { Fragment, useReducer, useContext, useLayoutEffect, useId, useState, useMemo, useCallback, useEffect } from "react";
import { useSearchParams, Outlet, Navigate, NavLink, Routes, Route } from "react-router-dom";

const ThemeContext = createContext<string>("dark");

export function App() {
  const [count, setCount] = useState(() => 42);
  const [state, dispatch] = useReducer(reducer, 0);
  const theme = useContext(ThemeContext);
  const id = useId();
  const [searchParams, setSearchParams] = useSearchParams();
  const memoVal = useMemo(function () { return count + 1; }, [count]);
  const cb = useCallback(function (x: number) { setCount(x); }, [count]);

  useLayoutEffect(() => {
    const _v = memoVal;
  }, [memoVal]);

  useEffect(() => {
    const t = setTimeout(() => setCount(1), 100);
    return () => { clearTimeout(t); };
  }, []);

  const handleKey = (e: KeyboardEvent) => {
    if (e.key === "Enter") {
      e.stopPropagation();
    }
  };

  const items = [{ id: 1, title: "One" }];
  const fallbackName = "";

  return (
    <Fragment>
      <ThemeContext.Provider value="light">
        <div
          id="hero"
          className={`flex gap-2`}
          style={{ marginTop: -8, width: "100%" }}
          onKeyUp={(e) => { if (e.key === "Escape") cb(0); }}
          onFocus={() => {}}
          onBlur={() => {}}
          onMouseEnter={() => {}}
          onMouseLeave={() => {}}
          onScroll={() => {}}
          onCustom={() => {}}
        >
          <span className={"text-white " + "font-bold"}>{id}{theme}{state}{dispatch}{searchParams}{setSearchParams}</span>
          <input type="checkbox" onChange={(e) => setCount(e.target.checked ? 1 : 0)} />
          <input onKeyDown={handleKey} />
          {fallbackName || <p>Anon</p>}
          {items.map(function ({ id, title }) {
            return <li key={id}>{title}</li>;
          })}
          <NavLink to="/about">About</NavLink>
          <Navigate to="/home" replace />
          <Routes>
            <Route path="/" element={<Outlet />}>
              <Route index element={<p>Home</p>} />
            </Route>
          </Routes>
        </div>
      </ThemeContext.Provider>
    </Fragment>
  );
}
"##,
    );

    let app = parse_project(&proj.0).expect("parse wave2 features");
    assert!(!app.has_errors(), "errors: {:?}", app.diagnostics);
    assert!(app.stylesheet.variables.contains_key("--accent"));
    assert!(app.stylesheet.ids.contains_key("hero"));

    assert!(
        app.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_UNSUPPORTED_EVENT")
    );
    assert!(
        !app.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_BROWSER_API")
    );

    let comp = app.components.iter().find(|c| c.name == "App").unwrap();
    assert!(matches!(
        &comp.hooks[0],
        HookIR::UseState { initial: ExprIR::NumberLit(n), .. } if (*n - 42.0).abs() < f64::EPSILON
    ));
    assert!(matches!(&comp.hooks[1], HookIR::UseReducer { .. }));
    assert!(
        matches!(&comp.hooks[2], HookIR::UseContext { context_name, .. } if context_name == "ThemeContext")
    );
    assert!(matches!(&comp.hooks[3], HookIR::UseId { .. }));
    assert!(matches!(
        &comp.hooks[4],
        HookIR::UseSearchParams {
            setter_var: Some(_),
            ..
        }
    ));
    assert!(matches!(&comp.hooks[5], HookIR::UseMemo { .. }));
    assert!(matches!(&comp.hooks[6], HookIR::UseCallback { .. }));
    assert!(matches!(&comp.hooks[7], HookIR::UseLayoutEffect { .. }));
    assert!(matches!(
        &comp.hooks[8],
        HookIR::UseEffect { body, .. }
            if matches!(body.last(), Some(StmtIR::Return(Some(ExprIR::ArrowFn { .. }))))
    ));

    let handle_key = comp
        .handlers
        .iter()
        .find(|h| h.name == "handleKey")
        .unwrap();
    assert!(matches!(
        &handle_key.body[0],
        StmtIR::If {
            test: ExprIR::Binary { left, .. },
            consequent,
            ..
        } if **left == ExprIR::EventKey && consequent.first() == Some(&StmtIR::Expr(ExprIR::StopPropagation))
    ));

    match &comp.body {
        ViewNodeIR::Fragment(fc) => match &fc[0] {
            ViewNodeIR::ContextProvider {
                context_name,
                children,
                ..
            } => {
                assert_eq!(context_name, "ThemeContext");
                match &children[0] {
                    ViewNodeIR::Element(div) => {
                        assert_eq!(div.id_attr.as_deref(), Some("hero"));
                        assert!(div.style.padding.top.is_some());
                        assert!(div.style.margin.top.is_some());
                        assert!(!div.attrs.iter().any(|(k, _)| k == "onCustom"));
                        let events: Vec<EventKind> = div.events.iter().map(|e| e.event).collect();
                        assert_eq!(
                            events,
                            vec![
                                EventKind::KeyUp,
                                EventKind::Focus,
                                EventKind::Blur,
                                EventKind::MouseEnter,
                                EventKind::MouseLeave,
                                EventKind::Scroll,
                            ]
                        );
                        assert!(matches!(
                            &div.children[4],
                            ViewNodeIR::List { item_var, key_expr: Some(ExprIR::Member { object, property }), .. }
                                if item_var == "__item" && matches!(object.as_ref(), ExprIR::Ident(id) if id == "__item") && property == "id"
                        ));
                        assert!(matches!(&div.children[5], ViewNodeIR::NavLink { .. }));
                        assert!(matches!(
                            &div.children[6],
                            ViewNodeIR::Navigate { replace: true, .. }
                        ));
                        assert!(matches!(
                            &div.children[7],
                            ViewNodeIR::Routes { routes } if routes[0].children.len() == 1 && routes[0].children[0].index
                        ));
                    }
                    other => panic!("expected div, got {other:?}"),
                }
            }
            other => panic!("expected ContextProvider, got {other:?}"),
        },
        other => panic!("expected Fragment, got {other:?}"),
    }
}

#[test]
fn lowers_control_flow_bitwise_logical_assign_fetch_headers_and_timers() {
    let source = r#"
export async function runDemo(items: number[], opt: number | null) {
  const { a, b = 2 } = { a: 1, b: 3 };
  let x = a ** b;
  x = (x & 3) | (1 ^ 2);
  x = (x << 1) >> 1;
  x = x >>> 1;
  x = ~x;
  let y: number | null = opt;
  y ??= 1;
  x ||= 2;
  x &&= 3;

  while (x > 10) {
    if (x === 12) continue;
    break;
  }
  do {
    x = x - 1;
  } while (x > 0);
  for (let i = 0; i < 3; i++) {
    x += i;
  }
  for (const item of items) {
    x += item;
  }
  switch (x) {
    case 1:
      x = 2;
      break;
    default:
      x = 0;
  }

  const res = await fetch("/api", {
    method: "POST",
    headers: { Authorization: "Bearer tok" },
    body: "{}",
  });
  const id = setInterval(() => {}, 1000);
  clearInterval(id);
  return res;
}
"#;

    let module = parse_source_file("src/demo.ts", source, &CssStylesheet::default()).unwrap();
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_BROWSER_API")
    );
    let helper = module.helpers.iter().find(|h| h.name == "runDemo").unwrap();
    assert!(helper.is_async);
    assert!(
        helper
            .body
            .iter()
            .any(|s| matches!(s, StmtIR::While { .. }))
    );
    assert!(helper.body.iter().any(|s| matches!(s, StmtIR::For { .. })));
    assert!(
        helper
            .body
            .iter()
            .any(|s| matches!(s, StmtIR::ForOf { .. }))
    );
    assert!(
        helper
            .body
            .iter()
            .any(|s| matches!(s, StmtIR::Switch { .. }))
    );
    assert!(helper.body.iter().any(|s| matches!(
        s,
        StmtIR::Let { name, init: ExprIR::Await(inner), .. }
            if name == "res" && matches!(inner.as_ref(), ExprIR::Fetch { headers: Some(_), .. })
    )));
}

#[test]
fn parses_wave_b_css_modules_json_assets_barrels_hooks_jsx_props_spreads_and_events() {
    let dir = std::env::temp_dir().join(format!("rusty_frontend_wave_b_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src/components")).unwrap();
    fs::create_dir_all(dir.join("src/assets")).unwrap();

    fs::write(dir.join("package.json"), r#"{ "name": "wave-b-app" }"#).unwrap();
    fs::write(
        dir.join("src/components/Button.module.css"),
        ".card { display: flex; }\n.card .title { font-weight: bold; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/config.json"),
        r#"{ "apiUrl": "https://example.com", "retries": 3, "empty": null }"#,
    )
    .unwrap();
    fs::write(dir.join("src/assets/logo.png"), [0x89, 0x50, 0x4E, 0x47]).unwrap();
    fs::write(
        dir.join("src/components/index.ts"),
        "export { Card } from './Card';\nexport * from './Card';\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/components/Card.tsx"),
        "export function Card({ header }: { header?: React.ReactNode }) { return <div>{header}</div>; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/hooks.ts"),
        r#"
export function useCounter(initial: number): number {
  const [count, setCount] = useState(initial);
  useEffect(() => {
    setCount((prev) => prev + 1);
  }, [initial]);
  return count;
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src/App.tsx"),
        r#"
import styles from "./components/Button.module.css";
import config from "./config.json";
import logo from "./assets/logo.png";
import { Card } from "./components";
import { useCounter } from "./hooks";

export default function App() {
  const [isPending, startTransition] = useTransition();
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const count = useCounter(0);
  const a = { x: 1 };
  const b = { y: 2 };
  const key = "dyn";
  const merged = { ...a, ...b, [key]: 3 };
  const extraProps = { id: "spread-btn", disabled: true };

  return (
    <div
      className={styles.card}
      onDoubleClick={() => startTransition(() => setQuery("go"))}
      onMouseDown={() => {}}
      onMouseUp={() => {}}
      onScroll={(sx, sy) => {}}
    >
      <span className={styles["title"]}>{config}</span>
      <img src={logo} />
      <Card header={<h2>Hi</h2>} {...{ extra: true }} />
      <button {...extraProps} {...{ title: "inline" }}>{count}</button>
      <span>{isPending ? "loading" : deferredQuery}</span>
      <span>{merged}</span>
    </div>
  );
}
"#,
    )
    .unwrap();

    let app = parse_project(&dir).expect("parse wave b project");

    // CSS Module scoping
    assert!(app.stylesheet.classes.contains_key("button_module__card"));
    assert!(app.stylesheet.rules.iter().any(|r| {
        r.segments.iter().any(|(part, _)| {
            part.classes.contains(&"button_module__card".to_string())
                || part.classes.contains(&"button_module__title".to_string())
        })
    }));

    // JSON import -> module constant
    assert!(
        app.constants
            .iter()
            .any(|c| c.name == "config" && c.ty == Some(TypeIR::JsonValue))
    );

    // Asset import -> AppIR::assets
    assert_eq!(app.assets.len(), 1);
    assert_eq!(app.assets[0].relative_dest, "assets/logo.png");

    // Custom hook -> HelperFnIR with takes_cx: true
    let use_counter = app
        .helpers
        .iter()
        .find(|h| h.name == "useCounter")
        .expect("useCounter helper");
    assert!(use_counter.takes_cx);

    // Barrel file produces no components or browser-API warnings
    assert!(
        !app.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_BROWSER_API" || d.code == "RUSTY_JSON_IMPORT")
    );

    let app_comp = app.components.iter().find(|c| c.name == "App").unwrap();
    assert!(
        app_comp
            .hooks
            .iter()
            .any(|h| matches!(h, HookIR::UseTransition { is_pending_var, start_var } if is_pending_var == "isPending" && start_var == "startTransition"))
    );
    assert!(app_comp.hooks.iter().any(
        |h| matches!(h, HookIR::UseDeferredValue { var_name, .. } if var_name == "deferredQuery")
    ));

    // Multi-spread & computed-key object literal
    let merged = app_comp.locals.iter().find(|l| l.name == "merged").unwrap();
    assert!(matches!(
        &merged.init,
        ExprIR::ObjectLit {
            spread: Some(_),
            extra_spreads,
            computed_fields,
            ..
        } if extra_spreads.len() == 1 && computed_fields.len() == 1
    ));

    // Root div: static_class folded from styles.card + new events
    let ViewNodeIR::Element(root_div) = &app_comp.body else {
        panic!("expected root div, got {:?}", app_comp.body);
    };
    assert_eq!(
        root_div.static_class.as_deref(),
        Some("button_module__card")
    );
    let evs: Vec<EventKind> = root_div.events.iter().map(|e| e.event).collect();
    assert_eq!(
        evs,
        vec![
            EventKind::DoubleClick,
            EventKind::MouseDown,
            EventKind::MouseUp,
            EventKind::Scroll,
        ]
    );

    // CSS Module computed access styles["title"] folded to static_class
    let ViewNodeIR::Element(span) = &root_div.children[0] else {
        panic!("expected span");
    };
    assert_eq!(span.static_class.as_deref(), Some("button_module__title"));

    // Static asset import resolved to StringLit("assets/logo.png")
    let ViewNodeIR::Element(img) = &root_div.children[1] else {
        panic!("expected img");
    };
    assert!(img.attrs.iter().any(|(k, v)| {
        k == "src" && *v == AttrValue::Dynamic(ExprIR::StringLit("assets/logo.png".to_string()))
    }));

    // JSX-as-prop + inline component spread
    let ViewNodeIR::ComponentCall { props, .. } = &root_div.children[2] else {
        panic!("expected Card call");
    };
    assert!(
        props
            .iter()
            .any(|(k, v)| k == "header" && matches!(v, ExprIR::Jsx(_)))
    );
    assert!(
        props
            .iter()
            .any(|(k, v)| k == "extra" && *v == ExprIR::BoolLit(true))
    );

    // Local object spread + inline spread on button
    let ViewNodeIR::Element(btn) = &root_div.children[3] else {
        panic!("expected button");
    };
    assert_eq!(btn.id_attr.as_deref(), Some("spread-btn"));
    assert!(
        btn.attrs
            .iter()
            .any(|(k, v)| k == "disabled" && *v == AttrValue::Bool(true))
    );
    assert!(
        btn.attrs
            .iter()
            .any(|(k, v)| k == "title" && *v == AttrValue::Static("inline".to_string()))
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lowers_wave2_js_exprs_super_browser_bridges_inline_vars_and_events() {
    let css = parse_css(":root { --accent: #38bdf8; }");
    let source = r#"
class Base {
  value: number = 0;
  greet() { return "base"; }
}

export class Child extends Base {
  geometryId: number = 0;
  constructor(x: number) {
    super(x);
  }
  nextId() {
    const prev = this.geometryId++;
    const next = ++this.geometryId;
    const parentVal = super.value;
    const greeting = super.greet();
    return prev + next + parentVal;
  }
}

export function scan(s: string, obj: Record<string, number>) {
  const r1 = /\s+/g;
  const r2 = /^\d{10}$/;
  const r3 = /^#[0-9a-f]{6}$/i;
  let m: any = null;
  let i = 0;
  const idx = i++;
  while ((m = r1.exec(s)) !== null) {
    delete obj["tmp"];
  }
  const env = import.meta.env;
  const el = document.createElement("canvas");
  const body = document.body;
  const vis = document.visibilityState;
  const fsEl = document.fullscreenElement;
  const fonts = document.fonts;
  const gpu = navigator.gpu;
  const rawDoc = document;
  const rawNav = navigator;
  const w = new Worker("w.js");
  const img = new Image();
  const enc = new TextEncoder();
  const dec = new TextDecoder();
  const ac = new AbortController();
  const sp = new URLSearchParams("a=1");
  const p = new Path2D();
  return { r1, r2, r3, idx, env, el, body, vis, fsEl, fonts, gpu, rawDoc, rawNav, w, img, enc, dec, ac, sp, p };
}

export function Interactive() {
  return (
    <div
      style={{ color: "var(--accent)" }}
      onPointerDown={() => {}}
      onPointerUp={() => {}}
      onPointerMove={() => {}}
      onPointerCancel={() => {}}
      onPointerEnter={() => {}}
      onPointerLeave={() => {}}
      onPointerOver={() => {}}
      onPointerOut={() => {}}
      onMouseOver={() => {}}
      onMouseOut={() => {}}
      onMouseMove={() => {}}
      onWheel={() => {}}
      onContextMenu={() => {}}
      onDragStart={() => {}}
      onDragOver={() => {}}
      onDrop={() => {}}
      onTouchStart={() => {}}
      onTouchMove={() => {}}
      onTouchEnd={() => {}}
      onKeyPress={() => {}}
      onCustom={() => {}}
    />
  );
}
"#;
    let module = parse_source_file("src/wave2.tsx", source, &css).expect("parse wave2");
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error),
        "unexpected errors: {:?}",
        module.diagnostics
    );
    assert!(
        !module
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_CLASS_EXTENDS"),
        "named extends must not warn RUSTY_CLASS_EXTENDS: {:?}",
        module.diagnostics
    );
    assert!(
        !module.diagnostics.iter().any(|d| d.code == "RUSTY_STYLE"),
        "inline var(--accent) must resolve cleanly: {:?}",
        module.diagnostics
    );
    assert!(
        module
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_UNSUPPORTED_EVENT")
    );
    assert!(
        module
            .diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_WGPU_PORTED" && d.severity == Severity::Info)
    );

    // Class extends + super(...) + super.prop + super.method() + expression UpdateExpression
    let child = module.classes.iter().find(|c| c.name == "Child").unwrap();
    assert_eq!(child.super_class.as_deref(), Some("Base"));
    assert!(matches!(
        &child.constructor_body[0],
        StmtIR::Expr(ExprIR::SuperCall(args)) if args.len() == 1
    ));
    let next_id = child.methods.iter().find(|m| m.name == "nextId").unwrap();
    assert!(matches!(
        &next_id.body[0],
        StmtIR::Let {
            init: ExprIR::Update {
                op: rusty_ir::UpdateOp::Inc,
                prefix: false,
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        &next_id.body[1],
        StmtIR::Let {
            init: ExprIR::Update {
                op: rusty_ir::UpdateOp::Inc,
                prefix: true,
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        &next_id.body[2],
        StmtIR::Let {
            init: ExprIR::SuperMember(prop),
            ..
        } if prop == "value"
    ));
    assert!(matches!(
        &next_id.body[3],
        StmtIR::Let {
            init: ExprIR::MethodCall { receiver, method, .. },
            ..
        } if matches!(receiver.as_ref(), ExprIR::Ident(s) if s == "super") && method == "greet"
    ));

    // RegExp literals, delete, import.meta.env, assignment in while test, bridged browser APIs
    let scan = module.helpers.iter().find(|h| h.name == "scan").unwrap();
    let let_init = |name: &str| {
        scan.body
            .iter()
            .find_map(|s| match s {
                StmtIR::Let { name: n, init, .. } if n == name => Some(init),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing let {name}"))
    };
    assert_eq!(
        let_init("r1"),
        &ExprIR::RegExpLit {
            pattern: r"\s+".to_string(),
            flags: "g".to_string(),
        }
    );
    assert_eq!(
        let_init("r2"),
        &ExprIR::RegExpLit {
            pattern: r"^\d{10}$".to_string(),
            flags: String::new(),
        }
    );
    assert_eq!(
        let_init("r3"),
        &ExprIR::RegExpLit {
            pattern: r"^#[0-9a-f]{6}$".to_string(),
            flags: "i".to_string(),
        }
    );
    assert!(matches!(
        let_init("idx"),
        ExprIR::Update {
            op: rusty_ir::UpdateOp::Inc,
            prefix: false,
            ..
        }
    ));
    assert!(matches!(
        scan.body.iter().find(|s| matches!(s, StmtIR::While { .. })),
        Some(StmtIR::While { test, body })
            if matches!(test, ExprIR::Binary { left, .. } if matches!(left.as_ref(), ExprIR::Assign { .. }))
                && matches!(body.first(), Some(StmtIR::Expr(ExprIR::Delete(_))))
    ));
    assert_eq!(
        let_init("env"),
        &ExprIR::Member {
            object: Box::new(ExprIR::ImportMeta),
            property: "env".to_string(),
        }
    );
    assert!(matches!(
        let_init("el"),
        ExprIR::MethodCall { receiver, method, .. }
            if matches!(receiver.as_ref(), ExprIR::Ident(id) if id == "document")
                && method == "createElement"
    ));
    for name in ["body", "vis", "fsEl", "fonts"] {
        assert!(
            matches!(let_init(name), ExprIR::Member { .. }),
            "expected {name} to lower as Member, got {:?}",
            let_init(name)
        );
    }
    assert!(matches!(
        let_init("gpu"),
        ExprIR::Member { object, property }
            if matches!(object.as_ref(), ExprIR::Ident(id) if id == "navigator") && property == "gpu"
    ));
    assert_eq!(let_init("rawDoc"), &ExprIR::Ident("document".to_string()));
    assert_eq!(let_init("rawNav"), &ExprIR::Ident("navigator".to_string()));

    // Expanded events + inline CSS var color resolution
    let interactive = module
        .components
        .iter()
        .find(|c| c.name == "Interactive")
        .unwrap();
    let ViewNodeIR::Element(div) = &interactive.body else {
        panic!("expected div");
    };
    assert_eq!(div.style.color, Some(Color::rgb(56, 189, 248)));
    let events: Vec<EventKind> = div.events.iter().map(|e| e.event).collect();
    assert_eq!(
        events,
        vec![
            EventKind::PointerDown,
            EventKind::PointerUp,
            EventKind::PointerMove,
            EventKind::PointerCancel,
            EventKind::MouseEnter,
            EventKind::MouseLeave,
            EventKind::MouseEnter,
            EventKind::MouseLeave,
            EventKind::MouseEnter,
            EventKind::MouseLeave,
            EventKind::MouseMove,
            EventKind::Wheel,
            EventKind::ContextMenu,
            EventKind::DragStart,
            EventKind::DragOver,
            EventKind::Drop,
            EventKind::TouchStart,
            EventKind::TouchMove,
            EventKind::TouchEnd,
            EventKind::KeyPress,
        ]
    );
}

#[test]
fn builds_module_ir_graph_with_colliding_names_and_resolution() {
    let proj = TempProject::new("rusty_module_graph");
    proj.write("package.json", r#"{ "name": "module-graph-test" }"#);
    proj.write(
        "src/geo/alpha.ts",
        r#"
const RAD = 0.01745;
const KEY = "alpha";
interface Row { id: number; }
class Cache { size: number = 1; }
export function alphaVal(x: number): number { return x * RAD; }
export default Cache;
"#,
    );
    proj.write(
        "src/geo/beta.ts",
        r#"
const RAD = 57.2957;
const KEY = "beta";
interface Row { label: string; }
class Cache { count: number = 2; }
export function betaVal(x: number): number { return x * RAD; }
"#,
    );
    proj.write(
        "src/geo/index.ts",
        r#"
export { alphaVal } from "./alpha.js";
export * from "./beta";
"#,
    );
    proj.write(
        "src/App.tsx",
        r#"
import AlphaCache, { alphaVal } from "./geo/alpha";
import { betaVal } from "./geo";
import type { Row } from "@/geo/beta";

export function App() {
  return <div>{alphaVal(1) + betaVal(1)}</div>;
}
export default App;
"#,
    );

    let app = parse_project(&proj.0).expect("parse module graph");
    assert!(!app.has_errors(), "errors: {:?}", app.diagnostics);
    assert_eq!(app.modules.len(), 4);

    let alpha = app
        .modules
        .iter()
        .find(|m| m.source_path == "src/geo/alpha.ts")
        .unwrap();
    let beta = app
        .modules
        .iter()
        .find(|m| m.source_path == "src/geo/beta.ts")
        .unwrap();
    let index = app
        .modules
        .iter()
        .find(|m| m.source_path == "src/geo/index.ts")
        .unwrap();
    let entry = app
        .modules
        .iter()
        .find(|m| m.source_path == "src/App.tsx")
        .unwrap();

    assert_eq!(alpha.mod_path, vec!["geo", "alpha"]);
    assert_eq!(beta.mod_path, vec!["geo", "beta"]);
    assert_eq!(index.mod_path, vec!["geo", "index"]);
    assert_eq!(entry.mod_path, vec!["app"]);

    // Both modules preserve their own unmodified private names!
    for (m, expected_key) in [(alpha, "alpha"), (beta, "beta")] {
        assert!(m.constants.iter().any(|c| c.name == "RAD"));
        assert!(
            m.constants
                .iter()
                .any(|c| c.name == "KEY" && c.init == ExprIR::StringLit(expected_key.to_string()))
        );
        assert!(
            m.types
                .iter()
                .any(|t| matches!(t, TypeDef::Struct { name, .. } if name == "Row"))
        );
        assert!(m.classes.iter().any(|c| c.name == "Cache"));
    }
    assert_eq!(alpha.default_export.as_deref(), Some("Cache"));
    assert_eq!(alpha.named_exports, vec!["alphaVal".to_string()]);
    assert_eq!(beta.default_export, None);
    assert_eq!(beta.named_exports, vec!["betaVal".to_string()]);

    // Re-export resolution (.js -> .ts and extensionless)
    assert_eq!(index.re_exports.len(), 2);
    assert_eq!(
        index.re_exports[0].resolved_module.as_deref(),
        Some("src/geo/alpha.ts")
    );
    assert_eq!(
        index.re_exports[0].specifiers,
        vec![("alphaVal".to_string(), "alphaVal".to_string())]
    );
    assert_eq!(
        index.re_exports[1].resolved_module.as_deref(),
        Some("src/geo/beta.ts")
    );
    assert!(index.re_exports[1].specifiers.is_empty());

    // Import resolution (relative extensionless, directory index, @/ alias, type-only)
    assert_eq!(entry.imports.len(), 3);
    assert_eq!(
        entry.imports[0].resolved_module.as_deref(),
        Some("src/geo/alpha.ts")
    );
    assert_eq!(
        entry.imports[1].resolved_module.as_deref(),
        Some("src/geo/index.ts")
    );
    assert_eq!(
        entry.imports[2].resolved_module.as_deref(),
        Some("src/geo/beta.ts")
    );
    assert!(entry.imports[2].specifiers[0].is_type);
    assert_eq!(entry.default_export.as_deref(), Some("App"));
    assert_eq!(entry.named_exports, vec!["App".to_string()]);

    // Collision handling in compute_mod_paths
    let paths = rusty_frontend::compute_mod_paths(&[
        "src/Foo.ts".to_string(),
        "src/foo.tsx".to_string(),
        "src/type.ts".to_string(),
        "frontend/src/utils/bar-baz.ts".to_string(),
    ]);
    assert_eq!(paths["src/Foo.ts"], vec!["foo"]);
    assert_eq!(paths["src/foo.tsx"], vec!["foo_2"]);
    assert_eq!(paths["src/type.ts"], vec!["type_"]);
    assert_eq!(
        paths["frontend/src/utils/bar-baz.ts"],
        vec!["utils", "bar_baz"]
    );

    // frontend/src @/ alias resolution
    let known: std::collections::HashSet<String> = ["frontend/src/lib/util.ts".to_string()]
        .into_iter()
        .collect();
    assert_eq!(
        rusty_frontend::resolve_ts_import("frontend/src/App.tsx", "@/lib/util", &known).as_deref(),
        Some("frontend/src/lib/util.ts")
    );
}

#[test]
fn component_records_body_order_for_locals_hooks_and_handlers() {
    let source = r#"
export function Ordered() {
  const x = useStore((s: any) => s.x);
  const { a, b } = pair;
  useEffect(() => {
    console.log(x, a, b);
  }, [x]);
  function onClick() {
    return x;
  }
  return <button onClick={onClick}>{x}</button>;
}
"#;

    let module = parse_source_file("src/Ordered.tsx", source, &CssStylesheet::default()).unwrap();
    let comp = &module.components[0];

    assert_eq!(
        comp.body_order,
        vec![
            ComponentBodyItem::Local(0),
            ComponentBodyItem::Local(1),
            ComponentBodyItem::Local(2),
            ComponentBodyItem::Hook(0),
            ComponentBodyItem::Handler(0),
        ]
    );
    assert_eq!(comp.locals[0].name, "x");
    assert_eq!(comp.locals[1].name, "a");
    assert_eq!(comp.locals[2].name, "b");
}

#[test]
fn multi_declarator_for_loop_preserves_all_bindings() {
    let source = r#"
export function ring(r: number[]) {
  let acc = 0;
  for (let i = 0, j = r.length - 1; i < r.length; j = i++) {
    acc += r[i] + r[j];
  }
  return acc;
}
"#;

    let module = parse_source_file("src/ring.ts", source, &CssStylesheet::default()).unwrap();
    let body = &module.helpers[0].body;
    assert!(matches!(
        &body[1],
        StmtIR::Let { name, mutable: true, .. } if name == "i"
    ));
    assert!(matches!(
        &body[2],
        StmtIR::For {
            init: Some(init),
            ..
        } if matches!(init.as_ref(), StmtIR::Let { name, mutable: true, .. } if name == "j")
    ));
}

#[test]
fn nested_function_declarations_emit_let_arrow_bindings() {
    let source = r#"
export function probe() {
  function def(name: string, n: number) {
    return n + 1;
  }
  function getVal() {
    return 42;
  }
  function identity<T>(x: T): T {
    const tmp: T[] = [];
    return x;
  }
  return def("a", getVal());
}
"#;

    let module = parse_source_file("src/probe.ts", source, &CssStylesheet::default()).unwrap();
    let body = &module.helpers[0].body;

    assert!(matches!(
        &body[0],
        StmtIR::Let {
            name,
            init: ExprIR::ArrowFn { params, body: ArrowBody::Block(_), is_async: false },
            mutable: false,
            ..
        } if name == "def" && params.len() == 2
    ));
    assert!(matches!(
        &body[1],
        StmtIR::Let {
            name,
            init: ExprIR::ArrowFn { params, body: ArrowBody::Block(_), is_async: false },
            mutable: false,
            ..
        } if name == "getVal" && params.is_empty()
    ));
    match &body[2] {
        StmtIR::Let {
            name,
            init:
                ExprIR::ArrowFn {
                    params,
                    body: ArrowBody::Block(inner),
                    ..
                },
            ..
        } => {
            assert_eq!(name, "identity");
            assert_eq!(params[0].ty, Some(TypeIR::JsonValue));
            assert!(matches!(
                &inner[0],
                StmtIR::Let { name, ty: Some(TypeIR::Array(elem)), .. }
                    if name == "tmp" && **elem == TypeIR::JsonValue
            ));
        }
        other => panic!("expected nested generic fn arrow binding, got {other:?}"),
    }
}

#[test]
fn generic_type_params_erased_in_function_class_and_arrow_bodies() {
    let source = r#"
export function gather<T>(list: T[]): T[] {
  const top: T[] = [];
  const inner = <U>(val: U) => {
    const box: U[] = [val];
    return box;
  };
  return top;
}

export class Holder<T> {
  value: T | null = null;
  constructor(initial: T) {
    const copy: T = initial;
    this.value = copy;
  }
  wrap<U>(x: U): U[] {
    const items: U[] = [x];
    return items;
  }
}
"#;

    let module = parse_source_file("src/gather.ts", source, &CssStylesheet::default()).unwrap();
    let gather = &module.helpers[0];
    assert_eq!(
        gather.params[0].ty,
        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
    );
    assert_eq!(
        gather.return_type,
        Some(TypeIR::Array(Box::new(TypeIR::JsonValue)))
    );
    assert!(matches!(
        &gather.body[0],
        StmtIR::Let { name, ty: Some(TypeIR::Array(elem)), .. }
            if name == "top" && **elem == TypeIR::JsonValue
    ));
    match &gather.body[1] {
        StmtIR::Let {
            init:
                ExprIR::ArrowFn {
                    params,
                    body: ArrowBody::Block(inner_stmts),
                    ..
                },
            ..
        } => {
            assert_eq!(params[0].ty, Some(TypeIR::JsonValue));
            assert!(matches!(
                &inner_stmts[0],
                StmtIR::Let { name, ty: Some(TypeIR::Array(elem)), .. }
                    if name == "box" && **elem == TypeIR::JsonValue
            ));
        }
        other => panic!("expected generic arrow fn, got {other:?}"),
    }

    let holder = &module.classes[0];
    assert!(matches!(
        &holder.constructor_body[0],
        StmtIR::Let { name, ty: Some(TypeIR::JsonValue), .. } if name == "copy"
    ));
    assert!(matches!(
        &holder.methods[0].body[0],
        StmtIR::Let { name, ty: Some(TypeIR::Array(elem)), .. }
            if name == "items" && **elem == TypeIR::JsonValue
    ));
}

#[test]
fn as_const_assertion_does_not_emit_named_const_type() {
    let source = r#"
export function orders() {
  const order = ["a", "b"] as const;
  const nested = ("x" as const);
  return order;
}
"#;

    let module = parse_source_file("src/orders.ts", source, &CssStylesheet::default()).unwrap();
    let body = &module.helpers[0].body;
    assert!(matches!(
        &body[0],
        StmtIR::Let { name, ty: None, .. } if name == "order"
    ));
    assert!(matches!(
        &body[1],
        StmtIR::Let { name, ty: None, .. } if name == "nested"
    ));
}

#[test]
fn preserves_uninitialized_let_declarations_at_all_scopes() {
    let source = r#"
let timerId: number;
let untypedGlobal;
let maybeGlobal: string | null;
let jsonGlobal: object;
let voidGlobal: void;
let nullGlobal: null;

export function run() {
  let count: number;
  let scratch;
  let existingOpt: string | undefined;
  return count;
}

export function Panel() {
  let label: string;
  let raw;
  return <div>{label}{raw}</div>;
}
"#;

    let module = parse_source_file("src/uninit.tsx", source, &CssStylesheet::default()).unwrap();

    let find_const = |name: &str| module.constants.iter().find(|c| c.name == name).unwrap();
    assert_eq!(
        find_const("timerId").ty,
        Some(TypeIR::Option(Box::new(TypeIR::Number)))
    );
    assert_eq!(find_const("timerId").init, ExprIR::NullLit);
    assert_eq!(find_const("untypedGlobal").ty, Some(TypeIR::Any));
    assert_eq!(find_const("untypedGlobal").init, ExprIR::NullLit);
    assert_eq!(
        find_const("maybeGlobal").ty,
        Some(TypeIR::Option(Box::new(TypeIR::String)))
    );
    assert_eq!(find_const("jsonGlobal").ty, Some(TypeIR::JsonValue));
    assert_eq!(find_const("voidGlobal").ty, Some(TypeIR::Void));
    assert_eq!(find_const("nullGlobal").ty, Some(TypeIR::Null));

    let run = module.helpers.iter().find(|h| h.name == "run").unwrap();
    assert!(matches!(
        &run.body[0],
        StmtIR::Let {
            name,
            ty: Some(TypeIR::Option(inner)),
            init: ExprIR::NullLit,
            mutable: true,
        } if name == "count" && **inner == TypeIR::Number
    ));
    assert!(matches!(
        &run.body[1],
        StmtIR::Let {
            name,
            ty: Some(TypeIR::Any),
            init: ExprIR::NullLit,
            mutable: true,
        } if name == "scratch"
    ));
    assert!(matches!(
        &run.body[2],
        StmtIR::Let {
            name,
            ty: Some(TypeIR::Option(inner)),
            init: ExprIR::NullLit,
            mutable: true,
        } if name == "existingOpt" && **inner == TypeIR::String
    ));

    let panel = module
        .components
        .iter()
        .find(|c| c.name == "Panel")
        .unwrap();
    assert_eq!(panel.locals.len(), 2);
    assert_eq!(panel.locals[0].name, "label");
    assert_eq!(
        panel.locals[0].ty,
        Some(TypeIR::Option(Box::new(TypeIR::String)))
    );
    assert_eq!(panel.locals[0].init, ExprIR::NullLit);
    assert_eq!(panel.locals[1].name, "raw");
    assert_eq!(panel.locals[1].ty, Some(TypeIR::Any));
    assert_eq!(panel.locals[1].init, ExprIR::NullLit);
    assert_eq!(
        panel.body_order,
        vec![ComponentBodyItem::Local(0), ComponentBodyItem::Local(1)]
    );
}

#[test]
fn lowers_rest_parameters_in_functions_arrows_methods_components_and_types() {
    let source = r#"
export interface Logger {
  log(level: string, ...args: string[]): void;
}

export type Variadic = (first: number, ...rest: boolean[]) => void;

export function sum(a: number, ...nums: number[]): number {
  return a;
}

export const untypedRest = (...items) => items;
export const nonArrayRest = (...pair: [string, number]) => pair;

export class Emitter {
  emit(event: string, ...payload: string[]) {
    return event;
  }
}

export function Card() {
  const onNotify = (msg: string, ...extra) => {
    console.log(msg, extra);
  };
  function format(tag: string, ...parts: string[]) {
    return tag;
  }
  return <div />;
}
"#;

    let module = parse_source_file("src/rest.tsx", source, &CssStylesheet::default()).unwrap();

    match &module.types[0] {
        TypeDef::Struct { fields, .. } => {
            assert_eq!(
                fields[0].ty,
                TypeIR::Callback {
                    params: vec![TypeIR::String, TypeIR::Array(Box::new(TypeIR::String))],
                    ret: Box::new(TypeIR::Void),
                }
            );
        }
        other => panic!("expected Logger struct, got {other:?}"),
    }
    assert_eq!(
        module.types[1],
        TypeDef::Alias {
            name: "Variadic".to_string(),
            target: TypeIR::Callback {
                params: vec![TypeIR::Number, TypeIR::Array(Box::new(TypeIR::Bool))],
                ret: Box::new(TypeIR::Void),
            },
            exported: true,
        }
    );

    let sum = module.helpers.iter().find(|h| h.name == "sum").unwrap();
    assert_eq!(sum.params.len(), 2);
    assert_eq!(sum.params[1].name, "nums");
    assert_eq!(
        sum.params[1].ty,
        Some(TypeIR::Array(Box::new(TypeIR::Number)))
    );

    let untyped = module
        .helpers
        .iter()
        .find(|h| h.name == "untypedRest")
        .unwrap();
    assert_eq!(untyped.params.len(), 1);
    assert_eq!(untyped.params[0].name, "items");
    assert_eq!(
        untyped.params[0].ty,
        Some(TypeIR::Array(Box::new(TypeIR::Any)))
    );

    let non_arr = module
        .helpers
        .iter()
        .find(|h| h.name == "nonArrayRest")
        .unwrap();
    assert_eq!(
        non_arr.params[0].ty,
        Some(TypeIR::Array(Box::new(TypeIR::Tuple(vec![
            TypeIR::String,
            TypeIR::Number
        ]))))
    );

    let emit_method = &module.classes[0].methods[0];
    assert_eq!(emit_method.params.len(), 2);
    assert_eq!(emit_method.params[1].name, "payload");
    assert_eq!(
        emit_method.params[1].ty,
        Some(TypeIR::Array(Box::new(TypeIR::String)))
    );

    let card = &module.components[0];
    let on_notify = card.handlers.iter().find(|h| h.name == "onNotify").unwrap();
    assert_eq!(on_notify.params.len(), 2);
    assert_eq!(on_notify.params[1].name, "extra");
    assert_eq!(
        on_notify.params[1].ty,
        Some(TypeIR::Array(Box::new(TypeIR::Any)))
    );

    let format_fn = card.handlers.iter().find(|h| h.name == "format").unwrap();
    assert_eq!(format_fn.params.len(), 2);
    assert_eq!(format_fn.params[1].name, "parts");
    assert_eq!(
        format_fn.params[1].ty,
        Some(TypeIR::Array(Box::new(TypeIR::String)))
    );
}

#[test]
fn erases_generic_type_params_on_interfaces_aliases_classes_and_components() {
    let source = r#"
export interface ChoiceRowProps<T> {
  choices: [T, string, string][];
  value: T;
  onChange: (v: T) => void;
}

export type Boxed<T> = { item: T; other: OtherType };
export type Maybe<T> = T | null;

export function ChoiceRow<T>({ choices, value, onChange }: ChoiceRowProps<T>) {
  const [selected, setSelected] = useState<T>(value);
  const copy: T = value;
  const pick = (v: T): T => v;
  return <div>{selected}{copy}</div>;
}

export const InlineGeneric = <T,>({ item }: { item: T }) => {
  const ref = useRef<T>(item);
  return <span data-v={item}>{item}</span>;
};
"#;

    let module = parse_source_file("src/generics.tsx", source, &CssStylesheet::default()).unwrap();

    match &module.types[0] {
        TypeDef::Struct { name, fields, .. } => {
            assert_eq!(name, "ChoiceRowProps");
            assert_eq!(
                fields[0].ty,
                TypeIR::Array(Box::new(TypeIR::Tuple(vec![
                    TypeIR::JsonValue,
                    TypeIR::String,
                    TypeIR::String,
                ])))
            );
            assert_eq!(fields[1].ty, TypeIR::JsonValue);
            assert_eq!(
                fields[2].ty,
                TypeIR::Callback {
                    params: vec![TypeIR::JsonValue],
                    ret: Box::new(TypeIR::Void),
                }
            );
        }
        other => panic!("expected ChoiceRowProps struct, got {other:?}"),
    }

    match &module.types[1] {
        TypeDef::Struct { name, fields, .. } => {
            assert_eq!(name, "Boxed");
            assert_eq!(fields[0].ty, TypeIR::JsonValue);
            assert_eq!(fields[1].ty, TypeIR::Named("OtherType".to_string()));
        }
        other => panic!("expected Boxed struct, got {other:?}"),
    }

    assert_eq!(
        module.types[2],
        TypeDef::Alias {
            name: "Maybe".to_string(),
            target: TypeIR::Option(Box::new(TypeIR::JsonValue)),
            exported: true,
        }
    );

    let choice_row = module
        .components
        .iter()
        .find(|c| c.name == "ChoiceRow")
        .unwrap();
    assert_eq!(choice_row.props[1].ty, TypeIR::JsonValue);
    assert!(matches!(
        &choice_row.hooks[0],
        HookIR::UseState {
            value_type: TypeIR::JsonValue,
            ..
        }
    ));
    assert_eq!(choice_row.locals[0].ty, Some(TypeIR::JsonValue));
    let pick = choice_row
        .handlers
        .iter()
        .find(|h| h.name == "pick")
        .unwrap();
    assert_eq!(pick.params[0].ty, Some(TypeIR::JsonValue));
    assert_eq!(pick.return_type, Some(TypeIR::JsonValue));

    let inline_gen = module
        .components
        .iter()
        .find(|c| c.name == "InlineGeneric")
        .unwrap();
    assert_eq!(inline_gen.props[0].ty, TypeIR::JsonValue);
    assert!(matches!(
        &inline_gen.hooks[0],
        HookIR::UseRef {
            value_type: TypeIR::JsonValue,
            ..
        }
    ));
}

#[test]
fn infers_return_types_for_unannotated_helpers_and_class_methods() {
    let source = r#"
const BASE_TITLE = "Studio";

export function pick(flag: boolean) {
  if (flag) {
    return "a";
  }
  return "b";
}

export function maybeNum(flag: boolean) {
  if (flag) {
    return 1;
  }
  return null;
}

export function mixed(flag: boolean) {
  if (flag) {
    return 1;
  }
  return "x";
}

export function withLocal(x: number) {
  const doubled = x * 2;
  return doubled;
}

export function fromConst() {
  return BASE_TITLE;
}

export function withInnerArrowOnly() {
  const inner = () => {
    return 42;
  };
  inner();
}

export function withSwitch(k: string) {
  switch (k) {
    case "a":
      return true;
    default:
      return false;
  }
}

export function withTry() {
  try {
    return "ok";
  } catch {
    return "err";
  }
}

export function withForOf(items: string[]) {
  for (const item of items) {
    return item;
  }
  return null;
}

export async function asyncLabel() {
  return "hi";
}

export const arrowInc = (x: number) => x + 1;
export const fnExprMaybe = function (flag: boolean) {
  if (flag) {
    return "hi";
  }
  return null;
};

export class Calc {
  constructor(x: number) {
    const _v = x;
  }
  double(n: number) {
    return n * 2;
  }
  maybeTag = (ok: boolean) => {
    if (ok) {
      return "ok";
    }
    return null;
  };
}
"#;

    let module = parse_source_file("src/infer.ts", source, &CssStylesheet::default()).unwrap();
    let ret = |name: &str| {
        module
            .helpers
            .iter()
            .find(|h| h.name == name)
            .unwrap()
            .return_type
            .clone()
    };

    assert_eq!(ret("pick"), Some(TypeIR::String));
    assert_eq!(
        ret("maybeNum"),
        Some(TypeIR::Option(Box::new(TypeIR::Number)))
    );
    assert_eq!(ret("mixed"), Some(TypeIR::Any));
    assert_eq!(ret("withLocal"), Some(TypeIR::Number));
    assert_eq!(ret("fromConst"), Some(TypeIR::String));
    assert_eq!(ret("withInnerArrowOnly"), None);
    assert_eq!(ret("withSwitch"), Some(TypeIR::Bool));
    assert_eq!(ret("withTry"), Some(TypeIR::String));
    assert_eq!(
        ret("withForOf"),
        Some(TypeIR::Option(Box::new(TypeIR::String)))
    );
    let async_fn = module
        .helpers
        .iter()
        .find(|h| h.name == "asyncLabel")
        .unwrap();
    assert!(async_fn.is_async);
    assert_eq!(async_fn.return_type, Some(TypeIR::String));
    assert_eq!(ret("arrowInc"), Some(TypeIR::Number));
    assert_eq!(
        ret("fnExprMaybe"),
        Some(TypeIR::Option(Box::new(TypeIR::String)))
    );

    let calc = &module.classes[0];
    let double = calc.methods.iter().find(|m| m.name == "double").unwrap();
    assert_eq!(double.return_type, Some(TypeIR::Number));
    let maybe_tag = calc.methods.iter().find(|m| m.name == "maybeTag").unwrap();
    assert_eq!(
        maybe_tag.return_type,
        Some(TypeIR::Option(Box::new(TypeIR::String)))
    );
}

#[test]
fn recognizes_and_unwraps_create_portal_components() {
    let source = r#"
export function Modal({ label }: { label: string }) {
  return createPortal(<div>{label}</div>, document.body);
}

export const Overlay = () => ReactDOM.createPortal(<span>hi</span>, document.body);

export function Toast({ show }: { show: boolean }) {
  return show ? createPortal(<p>msg</p>, document.body) : null;
}

export function NotAComponent(x: string) {
  return createPortal(x, document.body);
}
"#;

    let module = parse_source_file("src/portal.tsx", source, &CssStylesheet::default()).unwrap();
    assert_eq!(module.components.len(), 3);
    assert!(module.helpers.iter().any(|h| h.name == "NotAComponent"));

    let modal = module
        .components
        .iter()
        .find(|c| c.name == "Modal")
        .unwrap();
    assert!(matches!(&modal.body, ViewNodeIR::Element(el) if el.tag == "div"));

    let overlay = module
        .components
        .iter()
        .find(|c| c.name == "Overlay")
        .unwrap();
    assert!(matches!(&overlay.body, ViewNodeIR::Element(el) if el.tag == "span"));

    let toast = module
        .components
        .iter()
        .find(|c| c.name == "Toast")
        .unwrap();
    assert!(matches!(
        &toast.body,
        ViewNodeIR::Conditional {
            consequent,
            alternate: Some(alt),
            ..
        } if matches!(consequent.as_ref(), ViewNodeIR::Element(el) if el.tag == "p")
            && matches!(alt.as_ref(), ViewNodeIR::Empty)
    ));
}

#[test]
fn desugars_returned_use_memo_and_use_callback_in_custom_hooks() {
    let source = r#"
export function useComputed(x: number) {
  return useMemo(() => x * 2, [x]);
}

export const useAction = (x: number) => {
  return useCallback(() => {
    console.log(x);
  }, [x]);
};

export const useExprMemo = (x: number) => useMemo(() => x + 1, [x]);
"#;

    let module = parse_source_file("src/hooks.ts", source, &CssStylesheet::default()).unwrap();

    let use_computed = module
        .helpers
        .iter()
        .find(|h| h.name == "useComputed")
        .unwrap();
    assert!(use_computed.takes_cx);
    assert_eq!(use_computed.return_type, Some(TypeIR::Number));
    assert!(matches!(
        &use_computed.body[0],
        StmtIR::Let {
            name,
            ty: Some(TypeIR::Number),
            init: ExprIR::Call { callee, .. },
            mutable: false,
        } if name == "__rusty_hook_0"
            && matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_hook_use_memo")
    ));
    assert_eq!(
        use_computed.body[1],
        StmtIR::Return(Some(ExprIR::Ident("__rusty_hook_0".to_string())))
    );

    let use_action = module
        .helpers
        .iter()
        .find(|h| h.name == "useAction")
        .unwrap();
    assert!(use_action.takes_cx);
    assert!(matches!(
        &use_action.body[0],
        StmtIR::Let {
            name,
            ty: None,
            init: ExprIR::Call { callee, .. },
            mutable: false,
        } if name == "__rusty_hook_0"
            && matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_hook_use_callback")
    ));
    assert_eq!(
        use_action.body[1],
        StmtIR::Return(Some(ExprIR::Ident("__rusty_hook_0".to_string())))
    );

    let use_expr_memo = module
        .helpers
        .iter()
        .find(|h| h.name == "useExprMemo")
        .unwrap();
    assert!(use_expr_memo.takes_cx);
    assert_eq!(use_expr_memo.return_type, Some(TypeIR::Number));
    assert!(matches!(
        &use_expr_memo.body[0],
        StmtIR::Let {
            name,
            init: ExprIR::Call { callee, .. },
            ..
        } if name == "__rusty_hook_0"
            && matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_hook_use_memo")
    ));
}

#[test]
fn resolves_frontend_src_alias_in_monorepo_layout() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("rusty_frontend_alias_{nanos}"));
    fs::create_dir_all(root.join("frontend/src")).unwrap();
    fs::write(root.join("frontend/src/data.json"), r#"{"ok": true}"#).unwrap();
    fs::write(
        root.join("frontend/src/App.tsx"),
        r#"
import data from "@/data.json";
export function App() {
  return <div>{data.ok}</div>;
}
"#,
    )
    .unwrap();

    let app = parse_project(&root).unwrap();
    let _ = fs::remove_dir_all(&root);

    assert!(app.constants.iter().any(|c| c.name == "data"));
}

#[test]
fn emits_json_default_import_constant_per_module() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("rusty_frontend_json_per_mod_{nanos}"));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/catalog.json"), r#"{"items": [1, 2]}"#).unwrap();
    fs::write(
        root.join("src/First.tsx"),
        r#"
import catalog from "./catalog.json";
export function First() {
  return <div>{catalog.items}</div>;
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/Second.tsx"),
        r#"
import catalog from "./catalog.json";
export function Second() {
  return <div>{catalog.items}</div>;
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/App.tsx"),
        r#"
import { First } from "./First";
import { Second } from "./Second";
export function App() {
  return <div><First /><Second /></div>;
}
"#,
    )
    .unwrap();

    let app = parse_project(&root).unwrap();
    let _ = fs::remove_dir_all(&root);

    let first = app
        .modules
        .iter()
        .find(|m| m.source_path.ends_with("First.tsx"))
        .unwrap();
    let second = app
        .modules
        .iter()
        .find(|m| m.source_path.ends_with("Second.tsx"))
        .unwrap();
    assert_eq!(
        first
            .constants
            .iter()
            .filter(|c| c.name == "catalog")
            .count(),
        1
    );
    assert_eq!(
        second
            .constants
            .iter()
            .filter(|c| c.name == "catalog")
            .count(),
        1
    );
}

#[test]
fn lowers_mixed_multi_declarator_hooks_in_custom_hook() {
    let source = r#"
export function useWatcher(view: number, alerts: boolean) {
  const a = useRef(view), b = !alerts, c = useRef(null);
  const [s, setS] = useState(0), r = useRef(null), z = 1;
  return { a, b, c, s, r, z };
}
"#;
    let module = parse_source_file("src/hooks.ts", source, &CssStylesheet::default()).unwrap();
    let hook = module
        .helpers
        .iter()
        .find(|h| h.name == "useWatcher")
        .unwrap();
    assert!(hook.takes_cx);

    let let_binding = |name: &str| {
        hook.body.iter().find_map(|stmt| match stmt {
            StmtIR::Let { name: n, init, .. } if n == name => Some(init),
            _ => None,
        })
    };
    let is_call_to = |expr: &ExprIR, target: &str| {
        matches!(expr, ExprIR::Call { callee, .. } if matches!(callee.as_ref(), ExprIR::Ident(id) if id == target))
    };

    assert!(is_call_to(let_binding("a").unwrap(), "__rusty_hook_use_ref"));
    assert!(matches!(let_binding("b").unwrap(), ExprIR::Unary { .. }));
    assert!(is_call_to(let_binding("c").unwrap(), "__rusty_hook_use_ref"));
    assert!(is_call_to(
        let_binding("__rusty_hook_0").unwrap(),
        "__rusty_hook_use_state"
    ));
    assert!(let_binding("s").is_some());
    assert!(let_binding("setS").is_some());
    assert!(is_call_to(let_binding("r").unwrap(), "__rusty_hook_use_ref"));
    assert_eq!(let_binding("z"), Some(&ExprIR::NumberLit(1.0)));
}

#[test]
fn prepends_param_desugars_in_custom_hooks_and_handlers() {
    let source = r#"
interface Opts {
  enabled: boolean;
  settings: { count?: number };
}

export function useFoo({ enabled, settings }: Opts) {
  const active = useRef(enabled);
  return { active, settings };
}

export const useBar = ({ nested: { a } = {} }: any) => useMemo(() => a, [a]);

export function Panel() {
  const handle = ({ x }: { x: number }) => x + 1;
  return <button onClick={({ target }: any) => target}>{handle({ x: 1 })}</button>;
}
"#;
    let module = parse_source_file("src/Panel.tsx", source, &CssStylesheet::default()).unwrap();

    let use_foo = module.helpers.iter().find(|h| h.name == "useFoo").unwrap();
    assert!(use_foo.takes_cx);
    assert!(matches!(
        &use_foo.body[0],
        StmtIR::Let { name, init: ExprIR::Member { object, property }, .. }
            if name == "enabled"
                && matches!(object.as_ref(), ExprIR::Ident(id) if id == "arg0")
                && property == "enabled"
    ));
    assert!(matches!(
        &use_foo.body[1],
        StmtIR::Let { name, init: ExprIR::Member { object, property }, .. }
            if name == "settings"
                && matches!(object.as_ref(), ExprIR::Ident(id) if id == "arg0")
                && property == "settings"
    ));
    assert!(matches!(
        &use_foo.body[2],
        StmtIR::Let { name, init: ExprIR::Call { callee, .. }, .. }
            if name == "active"
                && matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_hook_use_ref")
    ));

    let use_bar = module.helpers.iter().find(|h| h.name == "useBar").unwrap();
    assert!(matches!(
        &use_bar.body[0],
        StmtIR::Let {
            name,
            init: ExprIR::Binary { op: BinaryOp::NullishCoalesce, .. },
            ..
        } if name == "__destruct_0"
    ));
    assert!(matches!(
        &use_bar.body[1],
        StmtIR::Let {
            name,
            init: ExprIR::Member { object, property },
            ..
        } if name == "a"
            && matches!(object.as_ref(), ExprIR::Ident(id) if id == "__destruct_0")
            && property == "a"
    ));

    let panel = module.components.iter().find(|c| c.name == "Panel").unwrap();
    let handle = panel.handlers.iter().find(|h| h.name == "handle").unwrap();
    assert!(matches!(
        &handle.body[0],
        StmtIR::Let { name, init: ExprIR::Member { property, .. }, .. }
            if name == "x" && property == "x"
    ));
    assert!(matches!(&handle.body[1], StmtIR::Return(Some(_))));

    if let ViewNodeIR::Element(btn) = &panel.body {
        let on_click = btn.events.iter().find(|e| e.event == EventKind::Click).unwrap();
        assert!(matches!(
            &on_click.handler,
            ExprIR::ArrowFn { body: ArrowBody::Block(stmts), .. }
                if matches!(&stmts[0], StmtIR::Let { name, .. } if name == "target")
                    && matches!(&stmts[1], StmtIR::Return(Some(ExprIR::Ident(id))) if id == "target")
        ));
    } else {
        panic!("expected button element");
    }
}

#[test]
fn extracts_default_object_and_rest_props_on_components() {
    let source = r#"
export function HailSection({ compact = false }: { compact?: boolean } = {}) {
  return <div>{compact}</div>;
}

export function Button({ label, ...rest }: { label: string }) {
  return <button data-rest={rest}>{label}</button>;
}

export function CatchAll({ ...all }: Record<string, unknown>) {
  return <div data-all={all} />;
}
"#;
    let module = parse_source_file("src/Props.tsx", source, &CssStylesheet::default()).unwrap();

    let hail = module
        .components
        .iter()
        .find(|c| c.name == "HailSection")
        .unwrap();
    assert_eq!(hail.props.len(), 1);
    assert_eq!(hail.props[0].name, "compact");
    assert_eq!(hail.props[0].ty, TypeIR::Bool);
    assert!(hail.props[0].optional);
    assert_eq!(hail.props[0].default_value, Some(ExprIR::BoolLit(false)));

    let button = module
        .components
        .iter()
        .find(|c| c.name == "Button")
        .unwrap();
    assert_eq!(button.props.len(), 1);
    assert_eq!(button.props[0].name, "label");
    assert_eq!(button.locals[0].name, "__rusty_props_rest");
    assert_eq!(button.locals[0].init, ExprIR::Ident("props".to_string()));
    assert_eq!(button.locals[1].name, "rest");
    assert_eq!(button.locals[1].ty, Some(TypeIR::JsonValue));
    assert!(matches!(
        &button.locals[1].init,
        ExprIR::Call { callee, args }
            if matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_object_omit")
                && matches!(args.first(), Some(ExprIR::Ident(id)) if id == "__rusty_props_rest")
                && matches!(args.get(1), Some(ExprIR::ArrayLit(items))
                    if items == &vec![SpreadItem::Item(ExprIR::StringLit("label".to_string()))])
    ));

    let catch_all = module
        .components
        .iter()
        .find(|c| c.name == "CatchAll")
        .unwrap();
    assert!(catch_all.props.is_empty());
    assert_eq!(catch_all.locals[0].name, "all");
    assert_eq!(catch_all.locals[0].ty, None);
    assert_eq!(catch_all.locals[0].init, ExprIR::Ident("props".to_string()));
}

#[test]
fn lowers_object_and_array_rest_destructuring() {
    let source = r#"
export function splitValues(obj: any, arr: number[]) {
  const { a, b, ...rest } = obj;
  const [first, ...tail] = arr;
  return { a, b, rest, first, tail };
}

export function SplitComp(props: { obj: any; arr: number[] }) {
  const { x, ...others } = props.obj;
  const [head, ...remaining] = props.arr;
  return <div>{x}{others}{head}{remaining}</div>;
}
"#;
    let module = parse_source_file("src/Rest.tsx", source, &CssStylesheet::default()).unwrap();

    let helper = module
        .helpers
        .iter()
        .find(|h| h.name == "splitValues")
        .unwrap();
    assert!(matches!(
        helper.body.iter().find_map(|s| match s {
            StmtIR::Let { name, ty, init, .. } if name == "rest" => Some((ty, init)),
            _ => None,
        }),
        Some((
            Some(TypeIR::JsonValue),
            ExprIR::Call { callee, args }
        )) if matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_object_omit")
            && matches!(args.first(), Some(ExprIR::Ident(id)) if id == "obj")
            && matches!(args.get(1), Some(ExprIR::ArrayLit(items))
                if items == &vec![
                    SpreadItem::Item(ExprIR::StringLit("a".to_string())),
                    SpreadItem::Item(ExprIR::StringLit("b".to_string())),
                ])
    ));
    assert!(matches!(
        helper.body.iter().find_map(|s| match s {
            StmtIR::Let { name, init, .. } if name == "tail" => Some(init),
            _ => None,
        }),
        Some(ExprIR::MethodCall { receiver, method, args })
            if matches!(receiver.as_ref(), ExprIR::Ident(id) if id == "arr")
                && method == "slice"
                && args == &vec![ExprIR::NumberLit(1.0)]
    ));

    let comp = module
        .components
        .iter()
        .find(|c| c.name == "SplitComp")
        .unwrap();
    let others = comp.locals.iter().find(|l| l.name == "others").unwrap();
    assert_eq!(others.ty, Some(TypeIR::JsonValue));
    assert!(matches!(
        &others.init,
        ExprIR::Call { callee, args }
            if matches!(callee.as_ref(), ExprIR::Ident(id) if id == "__rusty_object_omit")
                && matches!(args.get(1), Some(ExprIR::ArrayLit(items))
                    if items == &vec![SpreadItem::Item(ExprIR::StringLit("x".to_string()))])
    ));
    let remaining = comp.locals.iter().find(|l| l.name == "remaining").unwrap();
    assert!(matches!(
        &remaining.init,
        ExprIR::MethodCall { method, args, .. }
            if method == "slice" && args == &vec![ExprIR::NumberLit(1.0)]
    ));
}
