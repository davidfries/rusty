use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::hooks::WakeupFn;

/// Dynamic route parameters extracted from a matched route pattern (e.g. `/todo/:id`).
pub type Params = HashMap<String, String>;

/// Parsed URL query string parameters (`?a=1&b=hello+world`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchParams {
    params: HashMap<String, String>,
}

impl SearchParams {
    /// Parse a query string (with or without leading `?`). Decodes `+` as space and `%XX` escapes.
    pub fn parse(search: &str) -> Self {
        let trimmed = search.trim();
        let raw = trimmed.strip_prefix('?').unwrap_or(trimmed);
        let mut params = HashMap::new();
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_k, raw_v) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            let key = percent_decode_query(raw_k);
            if !key.is_empty() {
                params.insert(key, percent_decode_query(raw_v));
            }
        }
        Self { params }
    }

    pub(crate) fn from_map(params: HashMap<String, String>) -> Self {
        Self { params }
    }

    pub fn get(&self, key: impl AsRef<str>) -> Option<String> {
        self.params.get(key.as_ref()).cloned()
    }

    pub fn has(&self, key: impl AsRef<str>) -> bool {
        self.params.contains_key(key.as_ref())
    }

    pub fn entries(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn to_query_string(&self) -> String {
        let entries = self.entries();
        if entries.is_empty() {
            return String::new();
        }
        let joined = entries
            .into_iter()
            .map(|(k, v)| format!("{}={}", percent_encode_query(&k), percent_encode_query(&v)))
            .collect::<Vec<_>>()
            .join("&");
        format!("?{joined}")
    }
}

impl fmt::Display for SearchParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_query_string())
    }
}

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
    if trimmed.is_empty() {
        return "/".to_string();
    }
    let segments: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

fn percent_decode_inner(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if plus_as_space && bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_decode(input: &str) -> String {
    percent_decode_inner(input, false)
}

fn percent_decode_query(input: &str) -> String {
    percent_decode_inner(input, true)
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0F));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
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

    /// Construct a standalone [`RouterState`] initialized at `path`.
    pub fn with_initial_path(path: impl Into<String>) -> Self {
        Self::new(
            path,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
        )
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
        self.go(-1);
    }

    pub fn forward(&self) {
        self.go(1);
    }

    pub fn go(&self, delta: isize) {
        if delta == 0 {
            return;
        }
        let changed = {
            let mut guard = self.inner.lock().expect("router mutex poisoned");
            if guard.history.is_empty() {
                return;
            }
            let max_idx = guard.history.len() - 1;
            let target = (guard.index as i128 + delta as i128).clamp(0, max_idx as i128) as usize;
            if target != guard.index {
                guard.index = target;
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

    pub fn forward(&self) {
        self.state.forward();
    }

    pub fn go(&self, delta: isize) {
        self.state.go(delta);
    }
}

/// Match a route pattern against a pathname.
///
/// Supports:
/// - Exact static routes (`"/"`, `"/stats"`)
/// - Dynamic segments (`"/todo/:id"` -> `{"id": "42"}`)
/// - Single-segment mid-pattern wildcards (`"/files/*/view"` -> `{"*": "docs"}`)
/// - Trailing splat wildcards (`"*"`, `"/*"`, `"/files/*"`) capturing remaining path into `params["*"]`
pub fn match_route(pattern: &str, pathname: &str) -> Option<Params> {
    let pat = pattern.trim();
    let norm_path = Location::parse(pathname).pathname;
    let path_segs: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();

    if pat == "*" || pat == "/*" {
        let rest = path_segs
            .iter()
            .map(|s| percent_decode(s))
            .collect::<Vec<_>>()
            .join("/");
        let mut params = HashMap::new();
        params.insert("*".to_string(), rest);
        return Some(params);
    }

    let norm_pat = normalize_pathname(pat);
    let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();

    let mut params = HashMap::new();
    let mut pi = 0usize;
    let mut si = 0usize;

    while pi < pat_segs.len() {
        let p = pat_segs[pi];
        if p == "*" {
            if pi + 1 == pat_segs.len() {
                let rest = path_segs[si..]
                    .iter()
                    .map(|s| percent_decode(s))
                    .collect::<Vec<_>>()
                    .join("/");
                params.insert("*".to_string(), rest);
                return Some(params);
            }
            let seg = path_segs.get(si)?;
            params.insert("*".to_string(), percent_decode(seg));
            pi += 1;
            si += 1;
            continue;
        }
        let seg = path_segs.get(si)?;
        if let Some(key) = p.strip_prefix(':') {
            if !key.is_empty() {
                params.insert(key.to_string(), percent_decode(seg));
            }
        } else if p != *seg {
            return None;
        }
        pi += 1;
        si += 1;
    }

    (si == path_segs.len()).then_some(params)
}

/// Match a route pattern as a segment-aligned prefix of `pathname` for nested routes.
/// Returns the extracted parameters together with the normalized remaining child pathname.
pub fn match_route_prefix(pattern: &str, pathname: &str) -> Option<(Params, String)> {
    let pat = pattern.trim();
    let norm_path = Location::parse(pathname).pathname;
    let path_segs: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();

    if pat == "*" || pat == "/*" {
        let rest = path_segs
            .iter()
            .map(|s| percent_decode(s))
            .collect::<Vec<_>>()
            .join("/");
        let mut params = HashMap::new();
        params.insert("*".to_string(), rest.clone());
        let remaining = if rest.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", path_segs.join("/"))
        };
        return Some((params, remaining));
    }

    let norm_pat = normalize_pathname(pat);
    let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();

    let mut params = HashMap::new();
    let mut pi = 0usize;
    let mut si = 0usize;

    while pi < pat_segs.len() {
        let p = pat_segs[pi];
        if p == "*" {
            if pi + 1 == pat_segs.len() {
                let rest = path_segs[si..]
                    .iter()
                    .map(|s| percent_decode(s))
                    .collect::<Vec<_>>()
                    .join("/");
                let remaining = if si == path_segs.len() {
                    "/".to_string()
                } else {
                    format!("/{}", path_segs[si..].join("/"))
                };
                params.insert("*".to_string(), rest);
                return Some((params, remaining));
            }
            let seg = path_segs.get(si)?;
            params.insert("*".to_string(), percent_decode(seg));
            pi += 1;
            si += 1;
            continue;
        }
        let seg = path_segs.get(si)?;
        if let Some(key) = p.strip_prefix(':') {
            if !key.is_empty() {
                params.insert(key.to_string(), percent_decode(seg));
            }
        } else if p != *seg {
            return None;
        }
        pi += 1;
        si += 1;
    }

    let remaining = if si == path_segs.len() {
        "/".to_string()
    } else {
        format!("/{}", path_segs[si..].join("/"))
    };
    Some((params, remaining))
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

        assert_eq!(
            match_route("*", "/anything/here"),
            Some(HashMap::from([(
                "*".to_string(),
                "anything/here".to_string()
            )]))
        );
        assert_eq!(
            match_route("/files/*", "/files/a/b/c"),
            Some(HashMap::from([("*".to_string(), "a/b/c".to_string())]))
        );
        assert_eq!(
            match_route("/files/*", "/files"),
            Some(HashMap::from([("*".to_string(), String::new())]))
        );
        assert_eq!(
            match_route("/files/*/view", "/files/docs/view"),
            Some(HashMap::from([("*".to_string(), "docs".to_string())]))
        );
        assert_eq!(match_route("/files/*/view", "/files/a/b/view"), None);
        assert_eq!(match_route("/files/*/view", "/files/view"), None);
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

    #[test]
    fn history_forward_go_percent_decode_and_slash_normalization() {
        let dirty = Arc::new(AtomicBool::new(false));
        let wakeup = Arc::new(Mutex::new(None));
        let router = RouterState::new("///home//", dirty.clone(), wakeup);
        let nav = router.navigate_fn();

        assert_eq!(router.current_path(), "/home");
        nav.push("//a///b/");
        assert_eq!(router.current_path(), "/a/b");
        nav.push("/c");
        nav.push("/d");
        assert_eq!(router.current_path(), "/d");

        nav.go(-2);
        assert_eq!(router.current_path(), "/a/b");
        nav.forward();
        assert_eq!(router.current_path(), "/c");
        nav.go(99);
        assert_eq!(router.current_path(), "/d");
        nav.go(-99);
        assert_eq!(router.current_path(), "/home");

        let params = match_route("/user/:name/:tag", "/user/Jane%20Doe/caf%C3%A9").unwrap();
        assert_eq!(params.get("name").map(String::as_str), Some("Jane Doe"));
        assert_eq!(params.get("tag").map(String::as_str), Some("café"));

        let invalid = match_route("/raw/:val", "/raw/100%ZZ").unwrap();
        assert_eq!(invalid.get("val").map(String::as_str), Some("100%ZZ"));

        assert_eq!(Location::parse("///").pathname, "/");
        assert_eq!(Location::parse("a//b/").pathname, "/a/b");
    }
}
