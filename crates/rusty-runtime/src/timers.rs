use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::http::spawn_async;

static NEXT_TIMER_ID: AtomicU64 = AtomicU64::new(1);
static RNG_SEED_COUNTER: AtomicU64 = AtomicU64::new(1);

fn registry() -> &'static Mutex<HashMap<u64, AbortHandle>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u64, AbortHandle>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rng_state() -> &'static Mutex<u64> {
    static STATE: OnceLock<Mutex<u64>> = OnceLock::new();
    STATE.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        let salt = RNG_SEED_COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let seed = nanos ^ salt;
        Mutex::new(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    })
}

fn sanitize_delay(ms: f64) -> Duration {
    if !ms.is_finite() || ms <= 0.0 {
        return Duration::ZERO;
    }
    let clamped_secs = (ms / 1000.0).min(1.0e9);
    Duration::try_from_secs_f64(clamped_secs).unwrap_or(Duration::from_secs(3600))
}

/// Schedule a one-shot callback to run after `delay_ms` milliseconds on the shared Tokio runtime.
/// Returns a timer ID that can be passed to [`clear_timer`].
pub fn set_timeout<F: FnOnce() + Send + 'static>(f: F, delay_ms: f64) -> u64 {
    let id = NEXT_TIMER_ID.fetch_add(1, Ordering::Relaxed);
    let delay = sanitize_delay(delay_ms);

    let mut reg = registry().lock().expect("timer registry mutex poisoned");
    let handle = spawn_async(async move {
        tokio::time::sleep(delay).await;
        let still_active = registry()
            .lock()
            .expect("timer registry mutex poisoned")
            .remove(&id)
            .is_some();
        if still_active {
            f();
        }
    });
    reg.insert(id, handle.abort_handle());
    id
}

/// Schedule a repeating callback every `interval_ms` milliseconds on the shared Tokio runtime.
/// Returns a timer ID that can be passed to [`clear_timer`].
pub fn set_interval<F: Fn() + Send + Sync + 'static>(f: F, interval_ms: f64) -> u64 {
    let id = NEXT_TIMER_ID.fetch_add(1, Ordering::Relaxed);
    let period = sanitize_delay(interval_ms).max(Duration::from_millis(1));

    let mut reg = registry().lock().expect("timer registry mutex poisoned");
    let handle = spawn_async(async move {
        let mut ticker = tokio::time::interval_at(Instant::now() + period, period);
        loop {
            ticker.tick().await;
            let active = registry()
                .lock()
                .expect("timer registry mutex poisoned")
                .contains_key(&id);
            if !active {
                break;
            }
            f();
        }
    });
    reg.insert(id, handle.abort_handle());
    id
}

/// Cancel a scheduled timeout or interval by ID. No-op if the timer has already fired or been cleared.
pub fn clear_timer(id: u64) {
    if let Some(handle) = registry()
        .lock()
        .expect("timer registry mutex poisoned")
        .remove(&id)
    {
        handle.abort();
    }
}

/// Return current Unix epoch time in milliseconds, mirroring `Date.now()`.
pub fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Return a pseudo-random floating-point number in `[0.0, 1.0)`, mirroring `Math.random()`.
/// Uses a thread-safe xorshift64* generator seeded from `SystemTime` and an atomic counter.
pub fn math_random() -> f64 {
    let mut state = rng_state().lock().expect("rng mutex poisoned");
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    let out = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    ((out >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
}
