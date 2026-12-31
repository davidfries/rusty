use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

thread_local! {
    static IDB_STORE: RefCell<HashMap<String, serde_json::Value>> = RefCell::new(HashMap::new());
}

fn idb_key_string<K: serde::Serialize>(key: &K) -> String {
    match serde_json::to_value(key) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(v) => v.to_string(),
        Err(_) => String::new(),
    }
}

fn store() -> &'static Mutex<HashMap<String, String>> {
    static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Retrieve a stored value by key, mirroring `localStorage.getItem`.
pub fn get_item(key: &str) -> Option<String> {
    store()
        .lock()
        .expect("storage mutex poisoned")
        .get(key)
        .cloned()
}

/// Insert or overwrite a stored key-value pair, mirroring `localStorage.setItem`.
pub fn set_item(key: &str, value: &str) {
    store()
        .lock()
        .expect("storage mutex poisoned")
        .insert(key.to_string(), value.to_string());
}

/// Delete a stored entry by key, mirroring `localStorage.removeItem`.
pub fn remove_item(key: &str) {
    store().lock().expect("storage mutex poisoned").remove(key);
}

/// Remove all stored entries, mirroring `localStorage.clear`.
pub fn clear() {
    store().lock().expect("storage mutex poisoned").clear();
}

/// Return the number of stored entries, mirroring `localStorage.length`.
pub fn length() -> usize {
    store().lock().expect("storage mutex poisoned").len()
}

/// Retrieve a stored value by key, mirroring `idb-keyval`'s `get`.
pub async fn idb_get<K: serde::Serialize>(key: K) -> serde_json::Value {
    let k = idb_key_string(&key);
    IDB_STORE.with(|store| {
        store
            .borrow()
            .get(&k)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    })
}

/// Insert or overwrite a stored key-value pair, mirroring `idb-keyval`'s `set`.
pub async fn idb_set<K: serde::Serialize, V: serde::Serialize>(key: K, value: V) {
    let k = idb_key_string(&key);
    let v = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
    IDB_STORE.with(|store| {
        store.borrow_mut().insert(k, v);
    });
}

/// Delete a stored entry by key, mirroring `idb-keyval`'s `del`.
pub async fn idb_del<K: serde::Serialize>(key: K) {
    let k = idb_key_string(&key);
    IDB_STORE.with(|store| {
        store.borrow_mut().remove(&k);
    });
}

/// Return all stored keys, mirroring `idb-keyval`'s `keys`.
pub async fn idb_keys() -> Vec<String> {
    IDB_STORE.with(|store| store.borrow().keys().cloned().collect())
}

/// Remove all stored entries, mirroring `idb-keyval`'s `clear`.
pub async fn idb_clear() {
    IDB_STORE.with(|store| {
        store.borrow_mut().clear();
    });
}
