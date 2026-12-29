use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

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
