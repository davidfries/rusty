//! Lightweight Zustand runtime shim for AOT-ported React state stores.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Identity selector wrapper mirroring Zustand's `useShallow`.
pub fn use_shallow<F>(selector: F) -> F {
    selector
}

/// Shared JSON-backed state store mirroring Zustand's store API.
#[derive(Clone, Debug, Default)]
pub struct ZustandStore {
    state: Arc<Mutex<Value>>,
}

impl ZustandStore {
    pub fn new(initial: Value) -> Self {
        Self {
            state: Arc::new(Mutex::new(initial)),
        }
    }

    pub fn get_state(&self) -> Value {
        self.state
            .lock()
            .expect("ZustandStore mutex poisoned")
            .clone()
    }

    pub fn set_state(&self, partial: Value) {
        let mut guard = self.state.lock().expect("ZustandStore mutex poisoned");
        match (&mut *guard, partial) {
            (Value::Object(current), Value::Object(updates)) => {
                for (k, v) in updates {
                    current.insert(k, v);
                }
            }
            (_, next) => {
                *guard = next;
            }
        }
    }

    pub fn set_state_fn<F: FnOnce(Value) -> Value>(&self, f: F) {
        let next = f(self.get_state());
        self.set_state(next);
    }

    pub fn subscribe<F: FnMut(Value) + 'static>(&self, _listener: F) -> Box<dyn FnMut()> {
        Box::new(|| {})
    }

    pub fn select<T, F: FnOnce(Value) -> T>(&self, selector: F) -> T {
        selector(self.get_state())
    }
}

impl Serialize for ZustandStore {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.get_state().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ZustandStore {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::new(value))
    }
}

/// Setter handle passed to Zustand store initializer closures.
#[derive(Clone, Debug)]
pub struct ZustandSet {
    store: ZustandStore,
}

impl ZustandSet {
    pub fn call(&self, partial: Value) {
        self.store.set_state(partial);
    }

    pub fn update<F: FnOnce(Value) -> Value>(&self, f: F) {
        let next = f(self.store.get_state());
        self.store.set_state(next);
    }
}

impl Serialize for ZustandSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

/// Getter handle passed to Zustand store initializer closures.
#[derive(Clone, Debug)]
pub struct ZustandGet {
    store: ZustandStore,
}

impl ZustandGet {
    pub fn call(&self) -> Value {
        self.store.get_state()
    }
}

impl Serialize for ZustandGet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

/// Create a [`ZustandStore`] from a 0-argument initializer closure.
pub fn zustand_create_0<R: Serialize, F: FnOnce() -> R>(init: F) -> ZustandStore {
    let initial = serde_json::to_value(init()).unwrap_or(Value::Null);
    ZustandStore::new(initial)
}

/// Create a [`ZustandStore`] from a 1-argument `(set)` initializer closure.
pub fn zustand_create_1<R: Serialize, F: FnOnce(ZustandSet) -> R>(init: F) -> ZustandStore {
    let store = ZustandStore::default();
    let set = ZustandSet {
        store: store.clone(),
    };
    let initial = serde_json::to_value(init(set)).unwrap_or(Value::Null);
    store.set_state(initial);
    store
}

/// Create a [`ZustandStore`] from a 2-argument `(set, get)` initializer closure.
pub fn zustand_create_2<R: Serialize, F: FnOnce(ZustandSet, ZustandGet) -> R>(
    init: F,
) -> ZustandStore {
    let store = ZustandStore::default();
    let set = ZustandSet {
        store: store.clone(),
    };
    let get = ZustandGet {
        store: store.clone(),
    };
    let initial = serde_json::to_value(init(set, get)).unwrap_or(Value::Null);
    store.set_state(initial);
    store
}

/// Fallback store creator when code calls `create(...)` directly.
pub fn create<F>(_init: F) -> ZustandStore {
    ZustandStore::default()
}
