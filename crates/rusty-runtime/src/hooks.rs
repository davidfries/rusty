use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusty_style::{CssStylesheet, NativeStyle};

use crate::router::{Location, NavigateFn, Params, RouterState, SearchParams};
use crate::style_helpers::style_from_classes_with_id;
use crate::vdom::VNode;

const MAX_STYLE_CACHE_ENTRIES: usize = 2048;

pub type WakeupFn = Box<dyn Fn() + Send + Sync + 'static>;
pub type EffectCleanup = Box<dyn FnOnce() + Send + 'static>;

/// Cloneable thread-safe callback wrapper returned by [`Cx::use_callback`].
pub struct Callback<Arg = (), Ret = ()>(pub Arc<dyn Fn(Arg) -> Ret + Send + Sync + 'static>);

impl<Arg, Ret> Clone for Callback<Arg, Ret> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<Arg, Ret> PartialEq for Callback<Arg, Ret> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<Arg, Ret> std::fmt::Debug for Callback<Arg, Ret> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Callback(..)")
    }
}

impl<Arg: 'static, Ret: Default + 'static> Default for Callback<Arg, Ret> {
    fn default() -> Self {
        Self::new(|_| Ret::default())
    }
}

impl<Arg: 'static, Ret: 'static> Callback<Arg, Ret> {
    pub fn new<F>(f: F) -> Self
    where
        F: Fn(Arg) -> Ret + Send + Sync + 'static,
    {
        Self(Arc::new(f))
    }

    pub fn call(&self, arg: Arg) -> Ret {
        (self.0)(arg)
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

impl<T: Default> Default for RefHandle<T> {
    fn default() -> Self {
        Self {
            slot: Arc::new(Mutex::new(T::default())),
        }
    }
}

impl<T> std::fmt::Debug for RefHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RefHandle(..)")
    }
}

impl<T> PartialEq for RefHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slot, &other.slot)
    }
}

impl<T: Send + Sync + 'static> RefHandle<T> {
    pub fn new(value: T) -> Self {
        Self {
            slot: Arc::new(Mutex::new(value)),
        }
    }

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

impl<Arg, Ret> RefHandle<Callback<Arg, Ret>> {
    /// Generated `refHoldingCallback.call(arg)`: invokes the stored callback.
    pub fn call(&self, arg: Arg) -> Ret {
        let cb = self.slot.lock().expect("ref mutex poisoned").clone();
        (cb.0)(arg)
    }
}

impl<T: RefAsMut> RefHandle<T> {
    /// Mutably borrow the payload inside this ref (`as_mut().unwrap()`).
    ///
    /// For `RefHandle<Option<U>>` this mirrors JavaScript's non-null assertion on
    /// an optional `ref.current` and returns `None` when the ref holds `None`. For
    /// direct payloads such as `RefHandle<serde_json::Value>` it borrows the value
    /// itself. Mutations are written back to the shared slot when the returned
    /// [`RefMut`] guard is dropped (typically at the end of the statement).
    pub fn as_mut(&self) -> Option<RefMut<T>> {
        let target = {
            let guard = self.slot.lock().expect("ref mutex poisoned");
            guard.clone_target()?
        };
        Some(RefMut {
            slot: Arc::clone(&self.slot),
            value: Some(target),
        })
    }
}

/// Inner payload types that can be exposed through [`RefHandle::as_mut`].
pub trait RefAsMut: Clone {
    type Target;

    fn clone_target(&self) -> Option<Self::Target>;
    fn write_target(&mut self, target: Self::Target);
}

impl<T: Clone> RefAsMut for Option<T> {
    type Target = T;

    fn clone_target(&self) -> Option<Self::Target> {
        self.clone()
    }

    fn write_target(&mut self, target: Self::Target) {
        *self = Some(target);
    }
}

impl RefAsMut for serde_json::Value {
    type Target = serde_json::Value;

    fn clone_target(&self) -> Option<Self::Target> {
        Some(self.clone())
    }

    fn write_target(&mut self, target: Self::Target) {
        *self = target;
    }
}

/// Mutable borrow handle returned by [`RefHandle::as_mut`].
///
/// Because `RefHandle` is backed by `Arc<Mutex<_>>`, a plain `&mut T` cannot be
/// returned safely after releasing the lock. `RefMut` snapshots the target value
/// without holding the lock and commits it back on drop. This lets callers mutate
/// fields (`handle.as_mut().unwrap().field = ...`) on `&self` handles — including
/// handles captured by `Fn` callbacks — while avoiding reentrant lock deadlocks
/// when the same statement also reads the ref via `get()`.
pub struct RefMut<T: RefAsMut> {
    slot: Arc<Mutex<T>>,
    value: Option<T::Target>,
}

impl<T: RefAsMut> Deref for RefMut<T> {
    type Target = T::Target;

    fn deref(&self) -> &Self::Target {
        self.value
            .as_ref()
            .expect("RefMut value must be present before drop")
    }
}

impl<T: RefAsMut> DerefMut for RefMut<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.value
            .as_mut()
            .expect("RefMut value must be present before drop")
    }
}

impl<T> std::fmt::Debug for RefMut<T>
where
    T: RefAsMut,
    T::Target: std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RefMut").field(&self.value).finish()
    }
}

impl<T: RefAsMut> Drop for RefMut<T> {
    fn drop(&mut self) {
        if let Some(value) = self.value.take() {
            let mut guard = self.slot.lock().expect("ref mutex poisoned");
            guard.write_target(value);
        }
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
    next_id: usize,
    style_cache: HashMap<(String, Option<String>, String), NativeStyle>,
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
            contexts: Vec::new(),
            outlets: Vec::new(),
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
    contexts: Vec<(String, TypeId, Arc<dyn Any + Send + Sync>)>,
    outlets: Vec<Option<VNode>>,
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

    pub fn use_callback<Arg, Ret, F>(&mut self, f: F) -> Callback<Arg, Ret>
    where
        Arg: 'static,
        Ret: 'static,
        F: Fn(Arg) -> Ret + Send + Sync + 'static,
    {
        Callback::new(f)
    }

    /// Memoize a [`Callback`] across renders, recreating it only when `deps` change.
    pub fn use_callback_deps<D, Arg, Ret, F>(&mut self, deps: D, f: F) -> Callback<Arg, Ret>
    where
        D: PartialEq + Send + Sync + 'static,
        Arg: 'static,
        Ret: 'static,
        F: Fn(Arg) -> Ret + Send + Sync + 'static,
    {
        self.use_memo(deps, || Callback::new(f))
    }

    /// Manage component state via a pure reducer function, returning `(state, dispatch)`.
    pub fn use_reducer<S, A, R>(&mut self, reducer: R, initial: S) -> (S, Callback<A>)
    where
        S: Clone + Send + Sync + 'static,
        A: 'static,
        R: Fn(&S, A) -> S + Send + Sync + 'static,
    {
        let (path, idx) = self.next_slot();
        let slot_arc = {
            let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
            let slots = guard.scopes.entry(path).or_default();
            ensure_slot(slots, idx);
            if let HookSlot::State(boxed) = &slots[idx]
                && let Some(existing) = boxed.downcast_ref::<Arc<Mutex<S>>>()
            {
                Arc::clone(existing)
            } else {
                let arc = Arc::new(Mutex::new(initial));
                slots[idx] = HookSlot::State(Box::new(Arc::clone(&arc)));
                arc
            }
        };

        let value = slot_arc
            .lock()
            .expect("reducer state mutex poisoned")
            .clone();
        let dirty = Arc::clone(&self.store.dirty);
        let wakeup = Arc::clone(&self.store.wakeup);
        let dispatch = Callback::new(move |action: A| {
            {
                let mut guard = slot_arc.lock().expect("reducer state mutex poisoned");
                let next = reducer(&guard, action);
                *guard = next;
            }
            dirty.store(true, Ordering::Release);
            if let Some(cb) = wakeup.lock().expect("wakeup mutex poisoned").as_ref() {
                cb();
            }
        });
        (value, dispatch)
    }

    /// Return a deterministic ID string stable across re-renders for this hook slot.
    pub fn use_id(&mut self) -> String {
        let (path, idx) = self.next_slot();
        let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
        if let Some(slots) = guard.scopes.get(&path)
            && let Some(HookSlot::Memo(memo)) = slots.get(idx)
            && let Some(cached) = memo.value.downcast_ref::<String>()
        {
            return cached.clone();
        }
        let id = format!(":r{}:", guard.next_id);
        guard.next_id += 1;
        let slots = guard.scopes.entry(path).or_default();
        ensure_slot(slots, idx);
        slots[idx] = HookSlot::Memo(MemoSlot {
            deps: Box::new(()),
            value: Box::new(id.clone()),
        });
        id
    }

    /// Schedule a layout effect; currently shares the same flush semantics as [`Cx::use_effect`].
    pub fn use_layout_effect<D, F>(&mut self, deps: D, effect: F)
    where
        D: PartialEq + Send + Sync + 'static,
        F: FnOnce() -> Option<EffectCleanup> + 'static,
    {
        self.use_effect(deps, effect);
    }

    /// Transition hook returning `(is_pending, start_transition)`.
    /// Runs the transition callback immediately in synchronous native rendering.
    pub fn use_transition(&mut self) -> (bool, Callback<Arc<dyn Fn() + Send + Sync>>) {
        (false, Callback::new(|f: Arc<dyn Fn() + Send + Sync>| f()))
    }

    /// Deferred value hook returning `value` unchanged in synchronous native rendering.
    pub fn use_deferred_value<T: Clone>(&self, value: T) -> T {
        value
    }

    /// Provide a scoped context value for `key` while executing `f`.
    pub fn provide_context<T, R>(&mut self, key: &str, value: T, f: impl FnOnce(&mut Cx) -> R) -> R
    where
        T: Clone + Send + Sync + 'static,
    {
        self.contexts
            .push((key.to_string(), TypeId::of::<T>(), Arc::new(value)));
        let result = f(self);
        self.contexts.pop();
        result
    }

    /// Look up the nearest enclosing context value matching `key` and type `T`.
    pub fn use_context<T>(&self, key: &str, default: T) -> T
    where
        T: Clone + Send + Sync + 'static,
    {
        let tid = TypeId::of::<T>();
        for (entry_key, entry_tid, val) in self.contexts.iter().rev() {
            if entry_key == key
                && *entry_tid == tid
                && let Some(found) = val.downcast_ref::<T>()
            {
                return found.clone();
            }
        }
        default
    }

    /// Read current URL query parameters and return a setter that pushes updated `?k=v` onto the
    /// current pathname.
    pub fn use_search_params(&mut self) -> (SearchParams, Callback<HashMap<String, String>>) {
        let loc = self.use_location();
        let params = SearchParams::parse(&loc.search);
        let nav = self.use_navigate();
        let pathname = loc.pathname;
        let setter = Callback::new(move |next: HashMap<String, String>| {
            let qs = SearchParams::from_map(next).to_query_string();
            nav.push(format!("{pathname}{qs}"));
        });
        (params, setter)
    }

    /// Take and return the rendered child route node for the current nested route context.
    pub fn outlet(&mut self) -> VNode {
        self.take_outlet()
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
        self.style_classes_with_id(tag, None, classes)
    }

    /// Resolve and cache element styles for `(tag, id, classes)` against the app stylesheet.
    pub fn style_classes_with_id(&self, tag: &str, id: Option<&str>, classes: &str) -> NativeStyle {
        let key = (tag.to_string(), id.map(str::to_string), classes.to_string());
        if let Some(cached) = self
            .store
            .inner
            .lock()
            .expect("hook store mutex poisoned")
            .style_cache
            .get(&key)
            .cloned()
        {
            return cached;
        }
        let resolved = style_from_classes_with_id(tag, id, classes, &self.store.stylesheet);
        let mut guard = self.store.inner.lock().expect("hook store mutex poisoned");
        if guard.style_cache.len() < MAX_STYLE_CACHE_ENTRIES {
            guard.style_cache.insert(key, resolved.clone());
        }
        resolved
    }

    /// Temporarily set route parameters for the duration of `f`, then restore prior parameters.
    pub(crate) fn with_params<R>(&mut self, params: Params, f: impl FnOnce(&mut Cx) -> R) -> R {
        let prev = std::mem::replace(&mut self.params, params);
        let result = f(self);
        self.params = prev;
        result
    }

    /// Push a nested child route node onto the outlet stack for the duration of `f`.
    pub(crate) fn with_outlet<R>(&mut self, node: VNode, f: impl FnOnce(&mut Cx) -> R) -> R {
        self.outlets.push(Some(node));
        let result = f(self);
        self.outlets.pop();
        result
    }

    /// Take the topmost outlet node, returning [`VNode::Empty`] if none is active or already taken.
    pub(crate) fn take_outlet(&mut self) -> VNode {
        self.outlets
            .last_mut()
            .and_then(Option::take)
            .unwrap_or(VNode::Empty)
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
    fn ref_handle_as_mut_updates_some_and_skips_none() {
        #[derive(Clone, Debug, PartialEq)]
        struct Drag {
            width: f64,
            frame: u32,
        }

        let empty_ref: RefHandle<Option<Drag>> = RefHandle::new(None);
        assert!(empty_ref.as_mut().is_none());
        assert_eq!(empty_ref.get(), None);

        let handle: RefHandle<Option<Drag>> = RefHandle::new(Some(Drag {
            width: 120.0,
            frame: 0,
        }));

        // Field assignment through `as_mut().unwrap()` persists after statement end.
        handle.as_mut().unwrap().width = 240.0;
        assert_eq!(handle.get().as_ref().unwrap().width, 240.0);

        // Reading the same ref inside the mutation RHS must not deadlock.
        handle.as_mut().unwrap().frame = handle.get().as_ref().unwrap().frame + 1;
        assert_eq!(handle.get().as_ref().unwrap().frame, 1);

        // Captured by value inside an `Fn` callback (`&self` method).
        let cb_handle = handle.clone();
        let bump = Callback::new(move |_: ()| {
            cb_handle.as_mut().unwrap().width += 10.0;
        });
        bump.call(());
        bump.call(());
        assert_eq!(handle.get().as_ref().unwrap().width, 260.0);

        // `RefMut` derefs to the payload and commits once on drop.
        {
            let mut guard = handle.as_mut().unwrap();
            guard.width = 300.0;
            guard.frame = 9;
            // Still uncommitted in the slot until the guard drops.
            assert_eq!(handle.get().as_ref().unwrap().width, 260.0);
        }
        assert_eq!(
            handle.get(),
            Some(Drag {
                width: 300.0,
                frame: 9
            })
        );

        // Direct Value payload refs also support `as_mut().unwrap()`.
        let heap: RefHandle<serde_json::Value> = RefHandle::new(serde_json::json!([1, 2, 3]));
        heap.as_mut().unwrap()[1] = serde_json::json!(42);
        assert_eq!(heap.get(), serde_json::json!([1, 42, 3]));
    }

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
