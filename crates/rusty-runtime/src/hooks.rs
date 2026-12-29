use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusty_style::{CssStylesheet, NativeStyle};

use crate::router::{Location, NavigateFn, Params, RouterState};
use crate::style_helpers::style_from_classes;
use crate::vdom::VNode;

pub type WakeupFn = Box<dyn Fn() + Send + Sync + 'static>;
pub type EffectCleanup = Box<dyn FnOnce() + Send + 'static>;

/// Cloneable thread-safe callback wrapper returned by [`Cx::use_callback`].
pub struct Callback<Arg = ()>(pub Arc<dyn Fn(Arg) + Send + Sync + 'static>);

impl<Arg> Clone for Callback<Arg> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<Arg: 'static> Callback<Arg> {
    pub fn new<F>(f: F) -> Self
    where
        F: Fn(Arg) + Send + Sync + 'static,
    {
        Self(Arc::new(f))
    }

    pub fn call(&self, arg: Arg) {
        (self.0)(arg);
    }
}

/// Thread-safe handle to update a component's `use_state` slot from any thread.
pub struct StateSetter<T> {
    slot: Arc<Mutex<T>>,
    dirty: Arc<AtomicBool>,
    wakeup: Arc<Mutex<Option<WakeupFn>>>,
}

impl<T> Clone for StateSetter<T> {
    fn clone(&self) -> Self {
        Self {
            slot: Arc::clone(&self.slot),
            dirty: Arc::clone(&self.dirty),
            wakeup: Arc::clone(&self.wakeup),
        }
    }
}

impl<T: Send + Sync + 'static> StateSetter<T> {
    pub fn set(&self, value: T) {
        {
            let mut guard = self.slot.lock().expect("state mutex poisoned");
            *guard = value;
        }
        self.dirty.store(true, Ordering::Release);
        if let Some(cb) = self.wakeup.lock().expect("wakeup mutex poisoned").as_ref() {
            cb();
        }
    }

    pub fn update(&self, f: impl FnOnce(&T) -> T) {
        {
            let mut guard = self.slot.lock().expect("state mutex poisoned");
            let next = f(&guard);
            *guard = next;
        }
        self.dirty.store(true, Ordering::Release);
        if let Some(cb) = self.wakeup.lock().expect("wakeup mutex poisoned").as_ref() {
            cb();
        }
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.slot.lock().expect("state mutex poisoned").clone()
    }
}

/// Thread-safe mutable ref handle returned by [`Cx::use_ref`].
/// Mutating a ref does not mark the UI dirty or trigger a re-render.
pub struct RefHandle<T> {
    slot: Arc<Mutex<T>>,
}

impl<T> Clone for RefHandle<T> {
    fn clone(&self) -> Self {
        Self {
            slot: Arc::clone(&self.slot),
        }
    }
}

impl<T: Send + Sync + 'static> RefHandle<T> {
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.slot.lock().expect("ref mutex poisoned").clone()
    }

    pub fn set(&self, value: T) {
        let mut guard = self.slot.lock().expect("ref mutex poisoned");
        *guard = value;
    }

    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let mut guard = self.slot.lock().expect("ref mutex poisoned");
        f(&mut guard);
    }
}

struct MemoSlot {
    deps: Box<dyn Any + Send + Sync>,
    value: Box<dyn Any + Send + Sync>,
}

struct EffectSlot {
    deps: Option<Box<dyn Any + Send + Sync>>,
    cleanup: Option<EffectCleanup>,
}

enum HookSlot {
    Empty,
    State(Box<dyn Any + Send + Sync>),
    Ref(Box<dyn Any + Send + Sync>),
    Memo(MemoSlot),
    Effect(EffectSlot),
}

fn ensure_slot(slots: &mut Vec<HookSlot>, idx: usize) {
    while slots.len() <= idx {
        slots.push(HookSlot::Empty);
    }
}

pub type FrameCallback = Arc<dyn Fn(f32, f32) + Send + Sync>;

#[derive(Default)]
struct HookStoreInner {
    scopes: HashMap<String, Vec<HookSlot>>,
    elapsed_time: f32,
    frame_callbacks: Vec<FrameCallback>,
}

/// Persistent hook storage keyed by component scope path (e.g. `root/App/TodoItem:1`).
#[derive(Clone)]
pub struct HookStore {
    inner: Arc<Mutex<HookStoreInner>>,
    dirty: Arc<AtomicBool>,
    wakeup: Arc<Mutex<Option<WakeupFn>>>,
    router: RouterState,
    stylesheet: Arc<CssStylesheet>,
}

impl HookStore {
    pub fn new(stylesheet: CssStylesheet) -> Self {
        let dirty = Arc::new(AtomicBool::new(true));
        let wakeup = Arc::new(Mutex::new(None));
        let router = RouterState::new("/", Arc::clone(&dirty), Arc::clone(&wakeup));
        Self {
            inner: Arc::new(Mutex::new(HookStoreInner::default())),
            dirty,
            wakeup,
            router,
            stylesheet: Arc::new(stylesheet),
        }
    }

    pub fn set_wakeup<F>(&self, f: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        *self.wakeup.lock().expect("wakeup mutex poisoned") = Some(Box::new(f));
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }

    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
        if let Some(cb) = self.wakeup.lock().expect("wakeup mutex poisoned").as_ref() {
            cb();
        }
    }

    pub fn router(&self) -> &RouterState {
        &self.router
    }

    pub fn stylesheet(&self) -> &CssStylesheet {
        &self.stylesheet
    }

    pub fn elapsed_time(&self) -> f32 {
        self.inner
            .lock()
            .expect("hook store mutex poisoned")
            .elapsed_time
    }

    pub fn has_frame_callbacks(&self) -> bool {
        !self
            .inner
            .lock()
            .expect("hook store mutex poisoned")
            .frame_callbacks
            .is_empty()
    }

    /// Advance animation clock by `dt_secs` and run all registered `use_frame` callbacks.
    ///
    /// Invoking `use_frame` callbacks does not by itself mark the store dirty. Like React,
    /// frame callbacks are expected to mutate refs or other non-reactive data; a callback
    /// that calls a state setter (`set_state`/`mark_dirty`) marks the store dirty and
    /// schedules a redraw through that setter. GPU-only animations (spinning 3D meshes and
    /// WGSL time uniforms) read `elapsed_time` directly without rebuilding the component
    /// tree or layout.
    pub fn advance_time(&self, dt_secs: f32) {
        let dt = dt_secs.max(0.0);
        let (elapsed, callbacks) = {
            let mut guard = self.inner.lock().expect("hook store mutex poisoned");
            guard.elapsed_time += dt;
            if guard.frame_callbacks.is_empty() {
                return;
            }
            (guard.elapsed_time, guard.frame_callbacks.clone())
        };
        for cb in callbacks {
            cb(dt, elapsed);
        }
    }

    pub fn begin_render(&self) -> Cx {
        self.inner
            .lock()
            .expect("hook store mutex poisoned")
            .frame_callbacks
            .clear();
        let mut visited = HashSet::new();
        visited.insert("root".to_string());
        Cx {
            store: self.clone(),
            scopes: vec![ScopeFrame {
                path: "root".to_string(),
                hook_index: 0,
                child_counts: HashMap::new(),
            }],
            visited_paths: visited,
            pending_effects: Vec::new(),
            params: Params::new(),
        }
    }

    /// Render the root component, execute queued effects, and clean up unmounted scopes.
    pub fn render_and_flush<F>(&self, root: &F) -> VNode
    where
        F: Fn(&mut Cx) -> VNode,
    {
        let mut cx = self.begin_render();
        let tree = root(&mut cx);
        cx.flush_effects();
        tree
    }
}

struct ScopeFrame {
    path: String,
    hook_index: usize,
    child_counts: HashMap<String, usize>,
}

struct PendingEffect {
    path: String,
    index: usize,
    deps: Box<dyn Any + Send + Sync>,
    effect: Box<dyn FnOnce() -> Option<EffectCleanup> + 'static>,
}

/// Per-render hook context passed to every component function.
pub struct Cx {
    store: HookStore,
    scopes: Vec<ScopeFrame>,
    visited_paths: HashSet<String>,
    pending_effects: Vec<PendingEffect>,
    params: Params,
}

impl Cx {
    #[cfg(test)]
    fn current_scope(&self) -> &ScopeFrame {
        self.scopes
            .last()
            .expect("component scope stack must never be empty")
    }

    fn next_slot(&mut self) -> (String, usize) {
        let frame = self
            .scopes
            .last_mut()
            .expect("component scope stack must never be empty");
        let idx = frame.hook_index;
        frame.hook_index += 1;
        (frame.path.clone(), idx)
    }

    /// Render a child component under a scoped hook namespace.
    /// Calling the same `id` multiple times within one parent auto-indexes siblings
    /// (`id`, `id:1`, `id:2`, ...).
    pub fn component<F>(&mut self, id: &str, render: F) -> VNode
    where
        F: FnOnce(&mut Cx) -> VNode,
    {
        let child_path = {
            let parent = self
                .scopes
                .last_mut()
                .expect("component scope stack must never be empty");
            let count = parent.child_counts.entry(id.to_string()).or_insert(0);
            let path = if *count == 0 {
                format!("{}/{}", parent.path, id)
            } else {
                format!("{}/{}:{}", parent.path, id, *count)
            };
            *count += 1;
            path
        };

        self.visited_paths.insert(child_path.clone());
        self.scopes.push(ScopeFrame {
            path: child_path,
            hook_index: 0,
            child_counts: HashMap::new(),
        });
        let node = render(self);
        self.scopes.pop();
        node
    }

    pub fn use_state<T, F>(&mut self, init: F) -> (T, StateSetter<T>)
    where
        T: Clone + Send + Sync + 'static,
        F: FnOnce() -> T,
    {
        let (path, idx) = self.next_slot();
        let slot_arc = {
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let slots = guard.scopes.entry(path).or_default();
            ensure_slot(slots, idx);
            if let HookSlot::State(boxed) = &slots[idx]
                && let Some(existing) = boxed.downcast_ref::<Arc<Mutex<T>>>()
            {
                Arc::clone(existing)
            } else {
                let arc = Arc::new(Mutex::new(init()));
                slots[idx] = HookSlot::State(Box::new(Arc::clone(&arc)));
                arc
            }
        };

        let value = slot_arc.lock().expect("state mutex poisoned").clone();
        let setter = StateSetter {
            slot: slot_arc,
            dirty: Arc::clone(&self.store.dirty),
            wakeup: Arc::clone(&self.store.wakeup),
        };
        (value, setter)
    }

    pub fn use_ref<T, F>(&mut self, init: F) -> RefHandle<T>
    where
        T: Clone + Send + Sync + 'static,
        F: FnOnce() -> T,
    {
        let (path, idx) = self.next_slot();
        let slot_arc = {
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let slots = guard.scopes.entry(path).or_default();
            ensure_slot(slots, idx);
            if let HookSlot::Ref(boxed) = &slots[idx]
                && let Some(existing) = boxed.downcast_ref::<Arc<Mutex<T>>>()
            {
                Arc::clone(existing)
            } else {
                let arc = Arc::new(Mutex::new(init()));
                slots[idx] = HookSlot::Ref(Box::new(Arc::clone(&arc)));
                arc
            }
        };

        RefHandle { slot: slot_arc }
    }

    pub fn use_memo<T, D, F>(&mut self, deps: D, compute: F) -> T
    where
        T: Clone + Send + Sync + 'static,
        D: PartialEq + Send + Sync + 'static,
        F: FnOnce() -> T,
    {
        let (path, idx) = self.next_slot();
        {
            let guard = self.store.inner.lock().expect("hook store mutex poisoned");
            if let Some(slots) = guard.scopes.get(&path)
                && let Some(HookSlot::Memo(memo)) = slots.get(idx)
                && let Some(prev_deps) = memo.deps.downcast_ref::<D>()
                && prev_deps == &deps
                && let Some(cached) = memo.value.downcast_ref::<T>()
            {
                return cached.clone();
            }
        }

        let value = compute();
        let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
        let slots = guard.scopes.entry(path).or_default();
        ensure_slot(slots, idx);
        slots[idx] = HookSlot::Memo(MemoSlot {
            deps: Box::new(deps),
            value: Box::new(value.clone()),
        });
        value
    }

    pub fn use_effect<D, F>(&mut self, deps: D, effect: F)
    where
        D: PartialEq + Send + Sync + 'static,
        F: FnOnce() -> Option<EffectCleanup> + 'static,
    {
        let (path, idx) = self.next_slot();
        let should_run = {
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let slots = guard.scopes.entry(path.clone()).or_default();
            ensure_slot(slots, idx);
            match &slots[idx] {
                HookSlot::Effect(slot) => {
                    match slot.deps.as_ref().and_then(|d| d.downcast_ref::<D>()) {
                        Some(prev) => prev != &deps,
                        None => true,
                    }
                }
                _ => {
                    slots[idx] = HookSlot::Effect(EffectSlot {
                        deps: None,
                        cleanup: None,
                    });
                    true
                }
            }
        };

        if should_run {
            self.pending_effects.push(PendingEffect {
                path,
                index: idx,
                deps: Box::new(deps),
                effect: Box::new(effect),
            });
        }
    }

    pub fn use_callback<Arg, F>(&mut self, f: F) -> Callback<Arg>
    where
        Arg: 'static,
        F: Fn(Arg) + Send + Sync + 'static,
    {
        Callback::new(f)
    }

    /// Register a per-frame animation callback receiving `(dt_secs, elapsed_time)`.
    pub fn use_frame<F>(&mut self, f: F)
    where
        F: Fn(f32, f32) + Send + Sync + 'static,
    {
        self.store
            .inner
            .lock()
            .expect("hook store mutex poisoned")
            .frame_callbacks
            .push(Arc::new(f));
    }

    /// Current accumulated animation time in seconds.
    pub fn elapsed_time(&self) -> f32 {
        self.store.elapsed_time()
    }

    pub fn use_navigate(&mut self) -> NavigateFn {
        self.store.router.navigate_fn()
    }

    pub fn use_params(&mut self) -> Params {
        self.params.clone()
    }

    pub fn use_location(&mut self) -> Location {
        self.store.router.location()
    }

    pub fn stylesheet(&self) -> &CssStylesheet {
        &self.store.stylesheet
    }

    pub fn style_classes(&self, tag: &str, classes: &str) -> NativeStyle {
        style_from_classes(tag, classes, &self.store.stylesheet)
    }

    /// Temporarily set route parameters for the duration of `f`, then restore prior parameters.
    pub(crate) fn with_params<R>(&mut self, params: Params, f: impl FnOnce(&mut Cx) -> R) -> R {
        let prev = std::mem::replace(&mut self.params, params);
        let result = f(self);
        self.params = prev;
        result
    }

    #[cfg(test)]
    pub(crate) fn current_path(&self) -> &str {
        &self.current_scope().path
    }

    /// Run cleanups for unmounted scopes and flush all queued effects from this render pass.
    pub fn flush_effects(&mut self) {
        let unmounted_cleanups: Vec<EffectCleanup> = {
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let unmounted_keys: Vec<String> = guard
                .scopes
                .keys()
                .filter(|k| !self.visited_paths.contains(*k))
                .cloned()
                .collect();
            let mut cleanups = Vec::new();
            for key in unmounted_keys {
                if let Some(slots) = guard.scopes.remove(&key) {
                    for slot in slots {
                        if let HookSlot::Effect(mut eff) = slot
                            && let Some(c) = eff.cleanup.take()
                        {
                            cleanups.push(c);
                        }
                    }
                }
            }
            cleanups
        };

        for cleanup in unmounted_cleanups {
            cleanup();
        }

        let effects = std::mem::take(&mut self.pending_effects);
        for pending in effects {
            let prev_cleanup = {
                let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
                guard
                    .scopes
                    .get_mut(&pending.path)
                    .and_then(|slots| slots.get_mut(pending.index))
                    .and_then(|slot| match slot {
                        HookSlot::Effect(eff) => eff.cleanup.take(),
                        _ => None,
                    })
            };

            if let Some(cleanup) = prev_cleanup {
                cleanup();
            }

            let new_cleanup = (pending.effect)();
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let slots = guard.scopes.entry(pending.path).or_default();
            ensure_slot(slots, pending.index);
            slots[pending.index] = HookSlot::Effect(EffectSlot {
                deps: Some(pending.deps),
                cleanup: new_cleanup,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vdom::{empty, text};

    #[test]
    fn use_state_ref_and_sibling_scoping() {
        let store = HookStore::new(CssStylesheet::default());
        let observed = Arc::new(Mutex::new(Vec::<(String, i32)>::new()));
        let setters = Arc::new(Mutex::new(Vec::<StateSetter<i32>>::new()));

        let render = {
            let observed = Arc::clone(&observed);
            let setters = Arc::clone(&setters);
            move |cx: &mut Cx| {
                observed.lock().unwrap().clear();
                setters.lock().unwrap().clear();
                for init in [10, 20] {
                    let obs = Arc::clone(&observed);
                    let sets = Arc::clone(&setters);
                    cx.component("Item", |cx| {
                        let (val, set_val) = cx.use_state(|| init);
                        let r = cx.use_ref(|| init * 2);
                        r.update(|n| *n += 1);
                        obs.lock()
                            .unwrap()
                            .push((cx.current_path().to_string(), val));
                        sets.lock().unwrap().push(set_val);
                        text(format!("{val}:{}", r.get()))
                    });
                }
                empty()
            }
        };

        store.render_and_flush(&render);
        assert_eq!(
            *observed.lock().unwrap(),
            vec![
                ("root/Item".to_string(), 10),
                ("root/Item:1".to_string(), 20),
            ]
        );

        let second_setter = setters.lock().unwrap()[1].clone();
        second_setter.update(|v| v + 5);
        assert!(store.take_dirty());

        store.render_and_flush(&render);
        assert_eq!(
            *observed.lock().unwrap(),
            vec![
                ("root/Item".to_string(), 10),
                ("root/Item:1".to_string(), 25),
            ]
        );
    }

    #[test]
    fn use_memo_recomputes_only_when_deps_change() {
        let store = HookStore::new(CssStylesheet::default());
        let dep = Arc::new(Mutex::new(1i32));
        let calls = Arc::new(Mutex::new(0usize));

        let render = {
            let dep = Arc::clone(&dep);
            let calls = Arc::clone(&calls);
            move |cx: &mut Cx| {
                let d = *dep.lock().unwrap();
                let val = cx.use_memo(d, || {
                    *calls.lock().unwrap() += 1;
                    d * 10
                });
                text(val.to_string())
            }
        };

        assert_eq!(
            match store.render_and_flush(&render) {
                VNode::Text(t) => t,
                _ => String::new(),
            },
            "10"
        );
        assert_eq!(*calls.lock().unwrap(), 1);

        // Same dep -> cached
        store.render_and_flush(&render);
        assert_eq!(*calls.lock().unwrap(), 1);

        // Changed dep -> recompute
        *dep.lock().unwrap() = 3;
        assert_eq!(
            match store.render_and_flush(&render) {
                VNode::Text(t) => t,
                _ => String::new(),
            },
            "30"
        );
        assert_eq!(*calls.lock().unwrap(), 2);
    }

    #[test]
    fn use_effect_runs_cleanup_on_dep_change_and_unmount() {
        let store = HookStore::new(CssStylesheet::default());
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let dep = Arc::new(Mutex::new(1i32));
        let mounted = Arc::new(Mutex::new(true));

        let render = {
            let log = Arc::clone(&log);
            let dep = Arc::clone(&dep);
            let mounted = Arc::clone(&mounted);
            move |cx: &mut Cx| {
                if !*mounted.lock().unwrap() {
                    return empty();
                }
                let d = *dep.lock().unwrap();
                let log = Arc::clone(&log);
                cx.component("Child", |cx| {
                    cx.use_effect(d, move || {
                        log.lock().unwrap().push(format!("mount:{d}"));
                        Some(Box::new(move || {
                            log.lock().unwrap().push(format!("cleanup:{d}"));
                        }))
                    });
                    empty()
                })
            }
        };

        store.render_and_flush(&render);
        assert_eq!(*log.lock().unwrap(), vec!["mount:1"]);

        // Re-render with same dep -> no rerun
        store.render_and_flush(&render);
        assert_eq!(*log.lock().unwrap(), vec!["mount:1"]);

        // Dep changes -> previous cleanup runs before new effect
        *dep.lock().unwrap() = 2;
        store.render_and_flush(&render);
        assert_eq!(
            *log.lock().unwrap(),
            vec!["mount:1", "cleanup:1", "mount:2"]
        );

        // Unmount -> cleanup runs
        *mounted.lock().unwrap() = false;
        store.render_and_flush(&render);
        assert_eq!(
            *log.lock().unwrap(),
            vec!["mount:1", "cleanup:1", "mount:2", "cleanup:2"]
        );
    }
}
