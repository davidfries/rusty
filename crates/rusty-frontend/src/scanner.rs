use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusty_ir::{Diagnostic, SourceSpan, to_snake_case};
use rusty_style::{CssStylesheet, extract_css_variables, parse_css_with_vars};
use walkdir::{DirEntry, WalkDir};

/// Discovered project layout, parsed CSS stylesheet, WGSL shaders, and sorted source files.
#[derive(Debug, Clone)]
pub struct ScannedProject {
    pub name: String,
    pub title: String,
    pub entry_file: String,
    pub source_files: Vec<(String, PathBuf)>,
    pub wgsl_files: Vec<(String, String)>,
    pub stylesheet: CssStylesheet,
    /// Map from CSS Module file path to its original-class -> scoped-class mapping.
    pub module_css: HashMap<PathBuf, HashMap<String, String>>,
    pub diagnostics: Vec<Diagnostic>,
}

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    ".git",
    "target",
    "public",
    "coverage",
    ".next",
    ".vite",
    "out",
    "__tests__",
    "__mocks__",
    "tests",
];
const SOURCE_EXTS: &[&str] = &["tsx", "ts", "jsx", "js"];

fn is_ignored_source_file(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".d.ts")
        || lower.ends_with(".min.js")
        || lower.ends_with(".min.mjs")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".test.jsx")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with(".spec.js")
        || lower.ends_with(".spec.jsx")
        || lower.ends_with(".stories.ts")
        || lower.ends_with(".stories.tsx")
}

/// Scan a React/TypeScript project directory for metadata, stylesheets, and source modules.
pub fn scan_project(project_dir: &Path) -> Result<ScannedProject> {
    let (name, title) = read_package_metadata(project_dir);

    let src_dir = project_dir.join("src");
    let frontend_src_dir = project_dir.join("frontend").join("src");
    let scan_root = if src_dir.is_dir() {
        src_dir.as_path()
    } else if !project_dir.join("package.json").is_file() && frontend_src_dir.is_dir() {
        frontend_src_dir.as_path()
    } else {
        project_dir
    };

    let mut css_files: Vec<(String, PathBuf)> = Vec::new();
    let mut wgsl_paths: Vec<(String, PathBuf)> = Vec::new();
    let mut source_files: Vec<(String, PathBuf)> = Vec::new();

    for entry in WalkDir::new(scan_root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e))
    {
        let entry = entry.with_context(|| format!("walking {}", scan_root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_lower = ext.to_ascii_lowercase();
        let rel = relative_posix(project_dir, path);

        if ext_lower == "css" && !rel.to_ascii_lowercase().ends_with(".min.css") {
            css_files.push((rel, path.to_path_buf()));
        } else if ext_lower == "wgsl" {
            wgsl_paths.push((rel, path.to_path_buf()));
        } else if SOURCE_EXTS.contains(&ext_lower.as_str()) && !is_ignored_source_file(&rel) {
            source_files.push((rel, path.to_path_buf()));
        }
    }

    css_files.sort_by(|a, b| a.0.cmp(&b.0));
    wgsl_paths.sort_by(|a, b| a.0.cmp(&b.0));
    source_files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut stylesheet = CssStylesheet::default();
    let mut module_css: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
    let mut used_module_prefixes: HashSet<String> = HashSet::new();
    let mut diagnostics = Vec::new();

    let mut loaded_css: Vec<(String, PathBuf, String)> = Vec::with_capacity(css_files.len());
    let mut global_vars: BTreeMap<String, String> = BTreeMap::new();
    for (rel, path) in &css_files {
        let css_text = fs::read_to_string(path)
            .with_context(|| format!("reading stylesheet {}", path.display()))?;
        for (var, val) in extract_css_variables(&css_text) {
            global_vars.insert(var, val);
        }
        loaded_css.push((rel.clone(), path.clone(), css_text));
    }

    for (rel, path, css_text) in &loaded_css {
        let mut parsed = parse_css_with_vars(css_text, &global_vars);
        if rel.to_ascii_lowercase().ends_with(".module.css") {
            let prefix = css_module_prefix(rel, &mut used_module_prefixes);
            let class_map = scope_css_module(&mut parsed, &prefix);
            module_css.insert(path.clone(), class_map);
        }
        merge_stylesheet(&mut stylesheet, parsed, rel, &mut diagnostics);
    }

    let mut wgsl_files: Vec<(String, String)> = Vec::with_capacity(wgsl_paths.len());
    for (rel, path) in &wgsl_paths {
        let source = fs::read_to_string(path)
            .with_context(|| format!("reading WGSL shader {}", path.display()))?;
        wgsl_files.push((rel.clone(), source));
    }

    let entry_file = detect_entry_file(&source_files);

    Ok(ScannedProject {
        name,
        title,
        entry_file,
        source_files,
        wgsl_files,
        stylesheet,
        module_css,
        diagnostics,
    })
}

fn is_ignored_dir(entry: &DirEntry) -> bool {
    entry.file_type().is_dir()
        && entry
            .file_name()
            .to_str()
            .is_some_and(|name| IGNORED_DIRS.contains(&name))
}

fn relative_posix(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn css_module_prefix(rel_path: &str, used_prefixes: &mut HashSet<String>) -> String {
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("style.module.css");
    let stem = file_name
        .strip_suffix(".module.css")
        .or_else(|| {
            let lower = file_name.to_ascii_lowercase();
            lower
                .strip_suffix(".module.css")
                .map(|s| &file_name[..s.len()])
        })
        .unwrap_or(file_name);
    let base_snake = to_snake_case(stem);
    let base = if base_snake.is_empty() {
        "style".to_string()
    } else {
        base_snake
    };
    let candidate = format!("{base}_module__");
    if used_prefixes.insert(candidate.clone()) {
        return candidate;
    }

    let full_no_ext = rel_path
        .strip_suffix(".module.css")
        .or_else(|| {
            let lower = rel_path.to_ascii_lowercase();
            lower
                .strip_suffix(".module.css")
                .map(|s| &rel_path[..s.len()])
        })
        .unwrap_or(rel_path);
    let full_snake = to_snake_case(full_no_ext);
    let mut disambiguated = format!("{full_snake}_module__");
    let mut idx = 2usize;
    while !used_prefixes.insert(disambiguated.clone()) {
        disambiguated = format!("{full_snake}_{idx}_module__");
        idx += 1;
    }
    disambiguated
}

fn scope_css_module(parsed: &mut CssStylesheet, prefix: &str) -> HashMap<String, String> {
    let mut class_map = HashMap::new();
    let old_classes = std::mem::take(&mut parsed.classes);
    let mut new_classes = BTreeMap::new();
    for (cls, style) in old_classes {
        let scoped = class_map
            .entry(cls.clone())
            .or_insert_with(|| format!("{prefix}{cls}"))
            .clone();
        new_classes.insert(scoped, style);
    }
    parsed.classes = new_classes;

    for rule in &mut parsed.rules {
        for (part, _) in &mut rule.segments {
            for cls in &mut part.classes {
                let scoped = class_map
                    .entry(cls.clone())
                    .or_insert_with(|| format!("{prefix}{cls}"))
                    .clone();
                *cls = scoped;
            }
        }
    }

    class_map
}

fn merge_stylesheet(
    target: &mut CssStylesheet,
    parsed: CssStylesheet,
    rel_path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (cls, style) in parsed.classes {
        target
            .classes
            .entry(cls)
            .and_modify(|existing| *existing = existing.merge(&style))
            .or_insert(style);
    }
    for (tag, style) in parsed.tags {
        target
            .tags
            .entry(tag)
            .and_modify(|existing| *existing = existing.merge(&style))
            .or_insert(style);
    }
    for (id, style) in parsed.ids {
        target
            .ids
            .entry(id)
            .and_modify(|existing| *existing = existing.merge(&style))
            .or_insert(style);
    }
    target.rules.extend(parsed.rules);
    for (var, val) in parsed.variables {
        target.variables.insert(var, val);
    }
    for warning in parsed.warnings {
        diagnostics.push(
            Diagnostic::warning("RUSTY_CSS", warning.clone()).with_span(SourceSpan {
                file: rel_path.to_string(),
                line: 1,
                column: 1,
                length: 0,
            }),
        );
        target.warnings.push(warning);
    }
}

fn read_package_metadata(project_dir: &Path) -> (String, String) {
    let fallback_name = project_dir
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("rusty-app")
        .to_string();

    let pkg_path = project_dir.join("package.json");
    let name = fs::read_to_string(&pkg_path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|json| json.get("name")?.as_str().map(str::to_string))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(fallback_name);

    let title = humanize_name(&name);
    (name, title)
}

/// Convert a package name such as `"todo-dashboard"` into `"Todo Dashboard"`.
pub fn humanize_name(name: &str) -> String {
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

fn detect_entry_file(source_files: &[(String, PathBuf)]) -> String {
    const CANDIDATES: &[&str] = &[
        "src/main.tsx",
        "src/index.tsx",
        "src/main.jsx",
        "src/index.jsx",
        "src/main.ts",
        "src/index.ts",
        "src/App.tsx",
        "src/App.jsx",
        "main.tsx",
        "index.tsx",
        "App.tsx",
    ];

    for candidate in CANDIDATES {
        if source_files.iter().any(|(rel, _)| rel == candidate) {
            return (*candidate).to_string();
        }
    }

    source_files
        .first()
        .map(|(rel, _)| rel.clone())
        .unwrap_or_default()
}
