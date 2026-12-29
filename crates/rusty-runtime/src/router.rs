use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::hooks::WakeupFn;

/// Dynamic route parameters extracted from a matched route pattern (e.g. `/todo/:id`).
pub type Params = HashMap<String, String>;

/// Current browser-style location tracked by [`RouterState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub pathname: String,
    pub search: String,
    pub hash: String,
}

impl Default for Location {
    fn default() -> Self {
        Self {
            pathname: "/".to_string(),
            search: String::new(),
            hash: String::new(),
        }
    }
}

impl Location {
    /// Parse a path string like `"/todo/42?tab=info#notes"` into components.
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        let (without_hash, hash) = match trimmed.find('#') {
            Some(idx) => (&trimmed[..idx], trimmed[idx..].to_string()),
            None => (trimmed, String::new()),
        };
        let (raw_path, search) = match without_hash.find('?') {
            Some(idx) => (&without_hash[..idx], without_hash[idx..].to_string()),
            None => (without_hash, String::new()),
        };

        Self {
            pathname: normalize_pathname(raw_path),
            search,
            hash,
        }
    }

    pub fn full_path(&self) -> String {
        format!("{}{}{}", self.pathname, self.search, self.hash)
    }
}

fn normalize_pathname(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_string();
    }
    let with_leading = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let stripped = with_leading.trim_end_matches('/');
    if stripped.is_empty() {
        "/".to_string()
    } else {
        stripped.to_string()
    }
}

struct RouterInner {
    history: Vec<Location>,
    index: usize,
}

/// Thread-safe navigation history shared across components, event handlers, and async tasks.
#[derive(Clone)]
pub struct RouterState {
    inner: Arc<Mutex<RouterInner>>,
    dirty: Arc<AtomicBool>,
    wakeup: Arc<Mutex<Option<WakeupFn>>>,
}

impl RouterState {
    pub fn new(
        initial_path: impl Into<String>,
        dirty: Arc<AtomicBool>,
        wakeup: Arc<Mutex<Option<WakeupFn>>>,
    ) -> Self {
        let loc = Location::parse(&initial_path.into());
        Self {
            inner: Arc::new(Mutex::new(RouterInner {
                history: vec![loc],
                index: 0,
            })),
            dirty,
            wakeup,
        }
    }

    pub fn location(&self) -> Location {
        let guard = self.inner.lock().expect("router mutex poisoned");
        guard.history.get(guard.index).cloned().unwrap_or_default()
    }

    pub fn current_path(&self) -> String {
        self.location().full_path()
    }

    pub fn push(&self, path: impl Into<String>) {
        let next = Location::parse(&path.into());
        let changed = {
            let mut guard = self.inner.lock().expect("router mutex poisoned");
            if guard.history.get(guard.index) == Some(&next) {
                false
            } else {
                let truncate_len = guard.index + 1;
                guard.history.truncate(truncate_len);
                guard.history.push(next);
                guard.index = guard.history.len() - 1;
                true
            }
        };
        if changed {
            self.notify_dirty();
        }
    }

    pub fn replace(&self, path: impl Into<String>) {
        let next = Location::parse(&path.into());
        let changed = {
            let mut guard = self.inner.lock().expect("router mutex poisoned");
            if guard.history.get(guard.index) == Some(&next) {
                false
            } else {
                let idx = guard.index;
                if let Some(slot) = guard.history.get_mut(idx) {
                    *slot = next;
                } else {
                    guard.history.push(next);
                    guard.index = guard.history.len() - 1;
                }
                true
            }
        };
        if changed {
            self.notify_dirty();
        }
    }

    pub fn back(&self) {
        let changed = {
            let mut guard = self.inner.lock().expect("router mutex poisoned");
            if guard.index > 0 {
                guard.index -= 1;
                true
            } else {
                false
            }
        };
        if changed {
            self.notify_dirty();
        }
    }

    pub fn navigate_fn(&self) -> NavigateFn {
        NavigateFn {
            state: self.clone(),
        }
    }

    fn notify_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
        if let Some(cb) = self.wakeup.lock().expect("wakeup mutex poisoned").as_ref() {
            cb();
        }
    }
}

/// Callable handle returned by [`crate::hooks::Cx::use_navigate`].
#[derive(Clone)]
pub struct NavigateFn {
    state: RouterState,
}

impl NavigateFn {
    pub fn push(&self, path: impl Into<String>) {
        self.state.push(path);
    }

    pub fn call(&self, path: impl Into<String>) {
        self.push(path);
    }

    pub fn replace(&self, path: impl Into<String>) {
        self.state.replace(path);
    }

    pub fn back(&self) {
        self.state.back();
    }
}

/// Match a route pattern against a pathname.
///
/// Supports:
/// - Exact static routes (`"/"`, `"/stats"`)
/// - Dynamic segments (`"/todo/:id"` -> `{"id": "42"}`)
/// - Wildcard fallback (`"*"` or trailing `"/*"`)
pub fn match_route(pattern: &str, pathname: &str) -> Option<Params> {
    let pat = pattern.trim();
    if pat == "*" || pat == "/*" {
        return Some(HashMap::new());
    }

    let norm_pat = normalize_pathname(pat);
    let norm_path = Location::parse(pathname).pathname;

    let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();
    let path_segs: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();

    let mut params = HashMap::new();
    let mut pi = 0usize;
    let mut si = 0usize;

    while pi < pat_segs.len() {
        let p = pat_segs[pi];
        if p == "*" {
            return Some(params);
        }
        let seg = path_segs.get(si)?;
        if let Some(key) = p.strip_prefix(':') {
            if !key.is_empty() {
                params.insert(key.to_string(), (*seg).to_string());
            }
        } else if p != *seg {
            return None;
        }
        pi += 1;
        si += 1;
    }

    (si == path_segs.len()).then_some(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_matching_exact_params_and_wildcard() {
        assert_eq!(match_route("/", "/"), Some(HashMap::new()));
        assert_eq!(match_route("/stats", "/stats/"), Some(HashMap::new()));
        assert_eq!(match_route("/stats", "/other"), None);

        let params = match_route("/todo/:id", "/todo/42").expect("should match");
        assert_eq!(params.get("id").map(String::as_str), Some("42"));

        let multi =
            match_route("/org/:org/item/:id", "/org/acme/item/99").expect("should match multi");
        assert_eq!(multi.get("org").map(String::as_str), Some("acme"));
        assert_eq!(multi.get("id").map(String::as_str), Some("99"));

        assert_eq!(match_route("*", "/anything/here"), Some(HashMap::new()));
        assert_eq!(
            match_route("/files/*", "/files/a/b/c"),
            Some(HashMap::new())
        );
    }

    #[test]
    fn history_push_replace_and_back() {
        let dirty = Arc::new(AtomicBool::new(false));
        let wakeup = Arc::new(Mutex::new(None));
        let router = RouterState::new("/", dirty.clone(), wakeup);
        let nav = router.navigate_fn();

        assert_eq!(router.current_path(), "/");
        nav.push("/stats");
        assert_eq!(router.current_path(), "/stats");
        assert!(dirty.swap(false, Ordering::AcqRel));

        nav.push("/todo/7?tab=detail#top");
        assert_eq!(router.location().pathname, "/todo/7");
        assert_eq!(router.location().search, "?tab=detail");
        assert_eq!(router.location().hash, "#top");

        nav.back();
        assert_eq!(router.current_path(), "/stats");

        nav.replace("/settings");
        assert_eq!(router.current_path(), "/settings");

        nav.back();
        assert_eq!(router.current_path(), "/");
        nav.back();
        assert_eq!(router.current_path(), "/");
    }
}
