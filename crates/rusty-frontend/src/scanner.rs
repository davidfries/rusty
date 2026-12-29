use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusty_ir::{Diagnostic, SourceSpan};
use rusty_style::{CssStylesheet, parse_css};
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
    pub diagnostics: Vec<Diagnostic>,
}

const IGNORED_DIRS: &[&str] = &["node_modules", "dist", "build", ".git", "target"];
const SOURCE_EXTS: &[&str] = &["tsx", "ts", "jsx", "js"];

/// Scan a React/TypeScript project directory for metadata, stylesheets, and source modules.
pub fn scan_project(project_dir: &Path) -> Result<ScannedProject> {
    let (name, title) = read_package_metadata(project_dir);

    let src_dir = project_dir.join("src");
    let scan_root = if src_dir.is_dir() {
        src_dir.as_path()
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

        if ext_lower == "css" {
            css_files.push((rel, path.to_path_buf()));
        } else if ext_lower == "wgsl" {
            wgsl_paths.push((rel, path.to_path_buf()));
        } else if SOURCE_EXTS.contains(&ext_lower.as_str())
            && !rel.to_ascii_lowercase().ends_with(".d.ts")
        {
            source_files.push((rel, path.to_path_buf()));
        }
    }

    css_files.sort_by(|a, b| a.0.cmp(&b.0));
    wgsl_paths.sort_by(|a, b| a.0.cmp(&b.0));
    source_files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut stylesheet = CssStylesheet::default();
    let mut diagnostics = Vec::new();

    for (rel, path) in &css_files {
        let css_text = fs::read_to_string(path)
            .with_context(|| format!("reading stylesheet {}", path.display()))?;
        let parsed = parse_css(&css_text);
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
