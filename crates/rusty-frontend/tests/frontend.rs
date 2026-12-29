use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusty_frontend::lower_jsx::normalize_jsx_text;
use rusty_frontend::parse_project;
use rusty_frontend::parse_source_file;
use rusty_frontend::scanner::humanize_name;
use rusty_ir::{
    ArrowBody, BinaryOp, EventKind, ExprIR, GeometryIR, HookIR, MaterialIR, SceneNodeIR, Severity,
    SpreadItem, StmtIR, TypeDef, TypeIR, Vec3IR, ViewNodeIR,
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
    assert_eq!(browser_warnings.len(), 4);
    assert!(browser_warnings[0].span.as_ref().unwrap().line == 4);
    assert!(browser_warnings[0].suggestion.is_some());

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

    assert!(app.diagnostics.iter().any(|d| {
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
    // CSS warning for font-family should be surfaced as RUSTY_CSS warning, not an error.
    assert!(
        app.diagnostics
            .iter()
            .any(|d| d.code == "RUSTY_CSS" && d.severity == Severity::Warning)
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
    assert_eq!(browser_warnings.len(), 2);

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
                        }) if **left == ExprIR::EventTargetValue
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
