use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::json;

/// List of relative paths created by [`scaffold_project`].
pub const SCAFFOLD_FILES: &[&str] = &[
    "package.json",
    "tsconfig.json",
    "index.html",
    "vite.config.ts",
    "src/main.tsx",
    "src/App.tsx",
    "src/App.css",
];

/// Summary of a newly scaffolded React + TypeScript starter project.
#[derive(Debug, Clone)]
pub struct ScaffoldResult {
    pub name: String,
    pub files: Vec<&'static str>,
}

/// Create a clean starter React + TypeScript + Tailwind + React Router app in `dir`.
pub fn scaffold_project(dir: &Path, name_override: Option<&str>) -> Result<ScaffoldResult> {
    let raw_name = match name_override {
        Some(name) if !name.trim().is_empty() => name.trim().to_string(),
        _ => dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("rusty-starter")
            .to_string(),
    };

    let package_name = sanitize_package_name(&raw_name);
    let title = escape_jsx_text(&humanize_name(&package_name));

    for rel in SCAFFOLD_FILES {
        let dest = dir.join(rel);
        if dest.exists() {
            bail!(
                "refusing to overwrite existing file {}; choose an empty directory",
                dest.display()
            );
        }
    }

    let package_json = serde_json::to_string_pretty(&json!({
        "name": package_name,
        "version": "0.1.0",
        "private": true,
        "type": "module",
        "scripts": {
            "dev": "vite",
            "build": "vite build"
        },
        "dependencies": {
            "react": "^18.3.1",
            "react-dom": "^18.3.1",
            "react-router-dom": "^6.28.0"
        },
        "devDependencies": {
            "@types/react": "^18.3.12",
            "@types/react-dom": "^18.3.1",
            "tailwindcss": "^3.4.14",
            "typescript": "^5.6.3",
            "vite": "^5.4.10"
        }
    }))
    .context("serializing package.json")?;

    let entries: &[(&str, String)] = &[
        ("package.json", format!("{package_json}\n")),
        ("tsconfig.json", TSCONFIG_JSON.to_string()),
        ("index.html", render_index_html(&title)),
        ("vite.config.ts", VITE_CONFIG_TS.to_string()),
        ("src/main.tsx", MAIN_TSX.to_string()),
        ("src/App.tsx", render_app_tsx(&title)),
        ("src/App.css", APP_CSS.to_string()),
    ];

    for (rel, content) in entries {
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating directory {}", parent.display()))?;
        }
        fs::write(&dest, content).with_context(|| format!("writing {}", dest.display()))?;
    }

    Ok(ScaffoldResult {
        name: package_name,
        files: SCAFFOLD_FILES.to_vec(),
    })
}

fn sanitize_package_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;

    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | ' ' | '/') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }

    if out.is_empty() {
        "rusty-starter".to_string()
    } else {
        out
    }
}

fn humanize_name(name: &str) -> String {
    let words: Vec<String> = name
        .split(['-', '_', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut word = String::new();
                    for upper in first.to_uppercase() {
                        word.push(upper);
                    }
                    word.push_str(chars.as_str());
                    word
                }
                None => String::new(),
            }
        })
        .collect();

    if words.is_empty() {
        "Rusty App".to_string()
    } else {
        words.join(" ")
    }
}

fn escape_jsx_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('{', "&#123;")
        .replace('}', "&#125;")
}

fn render_index_html(title: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>{title}</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
"#
    )
}

const VITE_CONFIG_TS: &str = r#"import { defineConfig } from "vite";

export default defineConfig({
  server: {
    port: 5173,
  },
});
"#;

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "target": "ES2020",
    "lib": ["ES2020", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "skipLibCheck": true,
    "moduleResolution": "bundler",
    "allowImportingTsExtensions": true,
    "isolatedModules": true,
    "moduleDetection": "force",
    "noEmit": true,
    "jsx": "react-jsx",
    "strict": true
  },
  "include": ["src"]
}
"#;

const MAIN_TSX: &str = r#"import { createRoot } from "react-dom/client";
import App from "./App";

createRoot(document.getElementById("root")!).render(<App />);
"#;

fn render_app_tsx(title: &str) -> String {
    format!(
        r#"import "./App.css";
import {{ useState }} from "react";
import {{ BrowserRouter, Link, Route, Routes }} from "react-router-dom";

function HomePage() {{
  const [count, setCount] = useState(0);

  return (
    <section className="card flex flex-col gap-4">
      <h1 className="text-2xl font-bold text-white">{title}</h1>
      <p className="text-slate-300">
        Starter React + TypeScript + Tailwind app ready to port with rusty.
      </p>
      <div className="flex items-center gap-3">
        <button
          type="button"
          className="btn-primary"
          onClick={{() => setCount(count + 1)}}
        >
          Increment
        </button>
        <span className="text-lg font-semibold text-white">Count: {{count}}</span>
      </div>
    </section>
  );
}}

function AboutPage() {{
  return (
    <section className="card flex flex-col gap-3">
      <h1 className="text-2xl font-bold text-white">About</h1>
      <p className="text-slate-300">
        Built with React Router and ported to a native Rust desktop app via rusty.
      </p>
      <Link to="/" className="nav-link">
        Back to Home
      </Link>
    </section>
  );
}}

export default function App() {{
  return (
    <BrowserRouter>
      <div className="app-shell">
        <nav className="flex items-center justify-between px-6 py-4 bg-slate-900 border-b border-slate-700">
          <Link to="/" className="text-lg font-bold text-white no-underline">
            {title}
          </Link>
          <div className="flex items-center gap-2">
            <Link to="/" className="nav-link">
              Home
            </Link>
            <Link to="/about" className="nav-link">
              About
            </Link>
          </div>
        </nav>
        <main className="p-6 max-w-4xl mx-auto w-full">
          <Routes>
            <Route path="/" element={{<HomePage />}} />
            <Route path="/about" element={{<AboutPage />}} />
          </Routes>
        </main>
      </div>
    </BrowserRouter>
  );
}}
"#
    )
}

const APP_CSS: &str = r#"body {
  margin: 0;
  background-color: #0f172a;
  color: #f8fafc;
  font-size: 16px;
}

.app-shell {
  display: flex;
  flex-direction: column;
  min-height: 100vh;
}

.card {
  background-color: #1e293b;
  border: 1px solid #334155;
  border-radius: 12px;
  padding: 24px;
}

.btn-primary {
  background-color: #3b82f6;
  color: #ffffff;
  border: none;
  border-radius: 8px;
  padding: 10px 16px;
  font-weight: 600;
}

.nav-link {
  color: #cbd5e1;
  padding: 8px 12px;
  border-radius: 6px;
  font-weight: 500;
  text-decoration: none;
}
"#;
