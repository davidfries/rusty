//! JavaScript standard library polyfills and typed Web/DOM bridge stubs for AOT-ported apps.
//!
//! Standard ES/JS types (`Float32Array`, `Uint8Array`, `ArrayBuffer`, `DataView`, `Blob`, `File`,
//! `JsDate`, `JsSet`, `JsCrypto`, `JsUrl`) provide working pure-Rust implementations.
//!
//! Browser/DOM/Web-Audio types (`HTMLCanvasElement`, `CanvasRenderingContext2D`,
//! `HTMLAudioElement`, `HTMLInputElement`, `ResizeObserver`, `AudioContext`, `MediaStream`,
//! `JsWindow`, `JsNavigator`) provide typed native bridges so ported crates compile cleanly while
//! `rusty check` emits `RUSTY_BROWSER_API` warnings for any browser-only API usage.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::ops::{Index, IndexMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::hooks::Callback;
use crate::timers::{clear_timer, math_random, now_ms, set_interval, set_timeout};

#[path = "js_regexp.rs"]
pub mod js_regexp;
pub use js_regexp::JsRegExp;

// ---------------------------------------------------------------------------
// Typed Arrays: Float32Array & Uint8Array
// ---------------------------------------------------------------------------

/// Pure-Rust `Float32Array` polyfill storing `f64` samples for seamless interop with JS numbers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Float32Array(pub Vec<f64>);

impl Float32Array {
    pub fn new(length: f64) -> Self {
        let len = if length.is_finite() && length > 0.0 {
            length as usize
        } else {
            0
        };
        Self(vec![0.0; len])
    }

    pub fn from_vec(data: Vec<f64>) -> Self {
        Self(data)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn fill(&mut self, value: f64) -> Self {
        self.0.fill(value);
        self.clone()
    }

    pub fn set(&mut self, src: impl AsRef<[f64]>) {
        self.set_at(src, 0.0);
    }

    pub fn set_at(&mut self, src: impl AsRef<[f64]>, offset: f64) {
        let start = if offset.is_finite() && offset > 0.0 {
            offset as usize
        } else {
            0
        };
        let src_slice = src.as_ref();
        for (i, &val) in src_slice.iter().enumerate() {
            if let Some(slot) = self.0.get_mut(start + i) {
                *slot = val;
            } else {
                break;
            }
        }
    }

    pub fn subarray(&self, start: f64, end: f64) -> Self {
        let len = self.0.len();
        let s = clamp_slice_index(start, len);
        let e = clamp_slice_index(end, len).max(s);
        Self(self.0[s..e].to_vec())
    }

    pub fn subarray_from(&self, start: f64) -> Self {
        let len = self.0.len();
        let s = clamp_slice_index(start, len);
        Self(self.0[s..].to_vec())
    }

    pub fn slice(&self, start: f64, end: f64) -> Self {
        self.subarray(start, end)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, f64> {
        self.0.iter()
    }

    pub fn as_slice(&self) -> &[f64] {
        &self.0
    }
}

impl AsRef<[f64]> for Float32Array {
    fn as_ref(&self) -> &[f64] {
        &self.0
    }
}

impl Index<usize> for Float32Array {
    type Output = f64;
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl IndexMut<usize> for Float32Array {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.0[index]
    }
}

impl From<Vec<f64>> for Float32Array {
    fn from(v: Vec<f64>) -> Self {
        Self(v)
    }
}

impl IntoIterator for Float32Array {
    type Item = f64;
    type IntoIter = std::vec::IntoIter<f64>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Pure-Rust `Uint8Array` polyfill storing `f64` values (0..=255) for seamless interop with JS numbers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Uint8Array(pub Vec<f64>);

impl Uint8Array {
    pub fn new(length: f64) -> Self {
        let len = if length.is_finite() && length > 0.0 {
            length as usize
        } else {
            0
        };
        Self(vec![0.0; len])
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.iter().map(|&b| b as f64).collect())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn fill(&mut self, value: f64) -> Self {
        self.0.fill(value.clamp(0.0, 255.0));
        self.clone()
    }

    pub fn set(&mut self, src: impl AsRef<[f64]>) {
        self.set_at(src, 0.0);
    }

    pub fn set_at(&mut self, src: impl AsRef<[f64]>, offset: f64) {
        let start = if offset.is_finite() && offset > 0.0 {
            offset as usize
        } else {
            0
        };
        for (i, &val) in src.as_ref().iter().enumerate() {
            if let Some(slot) = self.0.get_mut(start + i) {
                *slot = val.clamp(0.0, 255.0);
            } else {
                break;
            }
        }
    }

    pub fn subarray(&self, start: f64, end: f64) -> Self {
        let len = self.0.len();
        let s = clamp_slice_index(start, len);
        let e = clamp_slice_index(end, len).max(s);
        Self(self.0[s..e].to_vec())
    }

    pub fn iter(&self) -> std::slice::Iter<'_, f64> {
        self.0.iter()
    }
}

impl AsRef<[f64]> for Uint8Array {
    fn as_ref(&self) -> &[f64] {
        &self.0
    }
}

impl Uint8Array {
    /// Generated typed-array write `bytes.insert(source, offset)`: copies
    /// `source` into this array starting at `offset` (alias of
    /// [`Uint8Array::set_at`]).
    pub fn insert(&mut self, src: impl AsRef<[f64]>, offset: f64) {
        self.set_at(src, offset);
    }
}

impl fmt::Display for Uint8Array {
    /// JS `String(uint8arr)` joins element numbers with commas.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for v in &self.0 {
            if !first {
                f.write_str(",")?;
            }
            first = false;
            if v.fract() == 0.0 && v.is_finite() {
                write!(f, "{}", *v as i64)?;
            } else {
                write!(f, "{v}")?;
            }
        }
        Ok(())
    }
}

impl Index<usize> for Uint8Array {
    type Output = f64;
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl IndexMut<usize> for Uint8Array {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        &mut self.0[index]
    }
}

fn clamp_slice_index(idx: f64, len: usize) -> usize {
    if !idx.is_finite() {
        return 0;
    }
    if idx < 0.0 {
        let abs = (-idx) as usize;
        len.saturating_sub(abs)
    } else {
        (idx as usize).min(len)
    }
}

// ---------------------------------------------------------------------------
// ArrayBuffer & DataView
// ---------------------------------------------------------------------------

/// Shared mutable byte buffer mirroring JavaScript's `ArrayBuffer`.
#[derive(Debug, Clone, Default)]
pub struct ArrayBuffer {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl PartialEq for ArrayBuffer {
    fn eq(&self, other: &Self) -> bool {
        let a = self.bytes.lock().expect("ArrayBuffer mutex poisoned");
        let b = other.bytes.lock().expect("ArrayBuffer mutex poisoned");
        *a == *b
    }
}

impl ArrayBuffer {
    pub fn new(byte_length: f64) -> Self {
        let len = if byte_length.is_finite() && byte_length > 0.0 {
            byte_length as usize
        } else {
            0
        };
        Self {
            bytes: Arc::new(Mutex::new(vec![0u8; len])),
        }
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Arc::new(Mutex::new(bytes)),
        }
    }

    pub fn byte_length(&self) -> f64 {
        self.bytes.lock().expect("ArrayBuffer mutex poisoned").len() as f64
    }

    pub fn len(&self) -> usize {
        self.bytes.lock().expect("ArrayBuffer mutex poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.bytes
            .lock()
            .expect("ArrayBuffer mutex poisoned")
            .clone()
    }
}

/// Binary view over an [`ArrayBuffer`] mirroring JavaScript's `DataView`.
#[derive(Debug, Clone, Default)]
pub struct DataView {
    buffer: ArrayBuffer,
}

impl DataView {
    pub fn new(buffer: ArrayBuffer) -> Self {
        Self { buffer }
    }

    pub fn set_uint8(&self, byte_offset: f64, value: f64) {
        let off = byte_offset.max(0.0) as usize;
        let mut buf = self
            .buffer
            .bytes
            .lock()
            .expect("ArrayBuffer mutex poisoned");
        if off < buf.len() {
            buf[off] = value as i64 as u8;
        }
    }

    pub fn set_uint16(&self, byte_offset: f64, value: f64, little_endian: bool) {
        let off = byte_offset.max(0.0) as usize;
        let raw = value as i64 as u16;
        let bytes = if little_endian {
            raw.to_le_bytes()
        } else {
            raw.to_be_bytes()
        };
        self.write_bytes(off, &bytes);
    }

    pub fn set_int16(&self, byte_offset: f64, value: f64, little_endian: bool) {
        let off = byte_offset.max(0.0) as usize;
        let raw = value.clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let bytes = if little_endian {
            raw.to_le_bytes()
        } else {
            raw.to_be_bytes()
        };
        self.write_bytes(off, &bytes);
    }

    pub fn set_uint32(&self, byte_offset: f64, value: f64, little_endian: bool) {
        let off = byte_offset.max(0.0) as usize;
        let raw = value as i64 as u32;
        let bytes = if little_endian {
            raw.to_le_bytes()
        } else {
            raw.to_be_bytes()
        };
        self.write_bytes(off, &bytes);
    }

    pub fn set_int32(&self, byte_offset: f64, value: f64, little_endian: bool) {
        let off = byte_offset.max(0.0) as usize;
        let raw = value as i32;
        let bytes = if little_endian {
            raw.to_le_bytes()
        } else {
            raw.to_be_bytes()
        };
        self.write_bytes(off, &bytes);
    }

    pub fn set_float32(&self, byte_offset: f64, value: f64, little_endian: bool) {
        let off = byte_offset.max(0.0) as usize;
        let raw = value as f32;
        let bytes = if little_endian {
            raw.to_le_bytes()
        } else {
            raw.to_be_bytes()
        };
        self.write_bytes(off, &bytes);
    }

    pub fn get_uint8(&self, byte_offset: f64) -> f64 {
        let off = byte_offset.max(0.0) as usize;
        let buf = self
            .buffer
            .bytes
            .lock()
            .expect("ArrayBuffer mutex poisoned");
        buf.get(off).copied().unwrap_or(0) as f64
    }

    pub fn get_uint16(&self, byte_offset: f64, little_endian: bool) -> f64 {
        let Some(b) = self.read_bytes::<2>(byte_offset.max(0.0) as usize) else {
            return 0.0;
        };
        let v = if little_endian {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        };
        v as f64
    }

    pub fn get_int16(&self, byte_offset: f64, little_endian: bool) -> f64 {
        let Some(b) = self.read_bytes::<2>(byte_offset.max(0.0) as usize) else {
            return 0.0;
        };
        let v = if little_endian {
            i16::from_le_bytes(b)
        } else {
            i16::from_be_bytes(b)
        };
        v as f64
    }

    pub fn get_uint32(&self, byte_offset: f64, little_endian: bool) -> f64 {
        let Some(b) = self.read_bytes::<4>(byte_offset.max(0.0) as usize) else {
            return 0.0;
        };
        let v = if little_endian {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        };
        v as f64
    }

    fn write_bytes(&self, off: usize, src: &[u8]) {
        let mut buf = self
            .buffer
            .bytes
            .lock()
            .expect("ArrayBuffer mutex poisoned");
        if off + src.len() <= buf.len() {
            buf[off..off + src.len()].copy_from_slice(src);
        }
    }

    fn read_bytes<const N: usize>(&self, off: usize) -> Option<[u8; N]> {
        let buf = self
            .buffer
            .bytes
            .lock()
            .expect("ArrayBuffer mutex poisoned");
        if off + N <= buf.len() {
            let mut arr = [0u8; N];
            arr.copy_from_slice(&buf[off..off + N]);
            Some(arr)
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Blob & File
// ---------------------------------------------------------------------------

/// In-memory binary blob mirroring the Web `Blob` API.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Blob {
    pub bytes: Vec<u8>,
    #[serde(rename = "type")]
    pub r#type: String,
}

impl Blob {
    pub fn new(parts: Vec<ArrayBuffer>, options: serde_json::Value) -> Self {
        let mut bytes = Vec::new();
        for part in parts {
            bytes.extend(part.to_vec());
        }
        let mime = options
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Self {
            bytes,
            r#type: mime,
        }
    }

    pub fn from_bytes(bytes: Vec<u8>, mime_type: impl Into<String>) -> Self {
        Self {
            bytes,
            r#type: mime_type.into(),
        }
    }

    pub fn size(&self) -> f64 {
        self.bytes.len() as f64
    }

    pub async fn array_buffer(&self) -> ArrayBuffer {
        ArrayBuffer::from_bytes(self.bytes.clone())
    }

    pub async fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    /// JS `blob.stream()`: minimal readable-stream stub for the headless
    /// runtime. Transforms piped through the stream are not applied (matching
    /// the unimplemented `DecompressionStream`/`CompressionStream` paths);
    /// readers observe an immediately-completed stream.
    pub fn stream(&self) -> JsBlobStream {
        JsBlobStream {
            blob: self.clone(),
        }
    }
}

/// Readable-stream stub produced by [`Blob::stream`].
#[derive(Debug, Clone)]
pub struct JsBlobStream {
    /// Source blob whose bytes would flow through the stream.
    pub blob: Blob,
}

impl JsBlobStream {
    /// JS `stream.pipeThrough(transform)`: headless passthrough — the
    /// transform (typically an unimplemented compression stream) is ignored.
    pub fn pipe_through<P>(self, _transform: P) -> Self {
        self
    }

    /// JS `stream.getReader()`: reader observing an already-finished stream.
    pub fn get_reader(&self) -> JsBlobStreamReader {
        JsBlobStreamReader
    }
}

impl fmt::Display for JsBlobStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[object Blob]")
    }
}

/// Reader stub returned by [`JsBlobStream::get_reader`]. Reads complete
/// immediately with `done: true` so generated `while` loops terminate.
#[derive(Debug, Clone, Default)]
pub struct JsBlobStreamReader;

impl JsBlobStreamReader {
    /// Next read result: always finished in the headless runtime.
    pub async fn read(&self) -> JsReadResult {
        JsReadResult {
            done: true,
            value: Uint8Array::default(),
        }
    }

    /// JS `reader.cancel()`: no-op completion.
    pub async fn cancel(&self) {}
}

/// `{ done, value }` pair returned by [`JsBlobStreamReader::read`].
#[derive(Debug, Clone, Default)]
pub struct JsReadResult {
    /// Whether the stream is exhausted.
    pub done: bool,
    /// Bytes delivered by this read (empty once done).
    pub value: Uint8Array,
}

/// Named binary file mirroring the Web `File` API.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub size: f64,
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(default)]
    pub bytes: Vec<u8>,
}

impl File {
    pub fn new(name: impl Into<String>, bytes: Vec<u8>, mime_type: impl Into<String>) -> Self {
        let size = bytes.len() as f64;
        Self {
            name: name.into(),
            size,
            r#type: mime_type.into(),
            bytes,
        }
    }

    pub async fn array_buffer(&self) -> ArrayBuffer {
        ArrayBuffer::from_bytes(self.bytes.clone())
    }

    pub async fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

// ---------------------------------------------------------------------------
// JsDate, JsSet, JsCrypto, JsUrl
// ---------------------------------------------------------------------------

/// Pure-Rust `Date` instance polyfill supporting ISO-8601 formatting and timestamps.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct JsDate {
    pub epoch_ms: f64,
}

impl JsDate {
    pub fn new_now() -> Self {
        Self { epoch_ms: now_ms() }
    }

    pub fn from_ms(ms: f64) -> Self {
        Self { epoch_ms: ms }
    }

    pub fn from_str_input(s: impl AsRef<str>) -> Self {
        let text = s.as_ref().trim();
        if let Ok(ms) = text.parse::<f64>() {
            return Self { epoch_ms: ms };
        }
        // Best-effort RFC 3339 parser (`YYYY-MM-DDTHH:MM:SS...`)
        if let Some(ms) = parse_iso_timestamp_ms(text) {
            return Self { epoch_ms: ms };
        }
        Self::new_now()
    }

    pub fn get_time(&self) -> f64 {
        self.epoch_ms
    }

    pub fn to_iso_string(&self) -> String {
        let total_ms = self.epoch_ms.max(0.0) as u64;
        let secs = total_ms / 1000;
        let millis = total_ms % 1000;
        let days = (secs / 86_400) as i64;
        let rem = secs % 86_400;
        let hour = rem / 3600;
        let minute = (rem % 3600) / 60;
        let second = rem % 60;
        let (year, month, day) = civil_from_days(days);
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    }

    pub fn to_locale_time_string(&self, _locales: Vec<String>, _opts: serde_json::Value) -> String {
        let total_secs = (self.epoch_ms.max(0.0) as u64) / 1000;
        let rem = total_secs % 86_400;
        let hour = rem / 3600;
        let minute = (rem % 3600) / 60;
        format!("{hour:02}:{minute:02}")
    }

    /// Calendar helpers shared by the field getters below (UTC-based).
    fn civil_parts(&self) -> (i64, u32, u32) {
        let days = (self.epoch_ms.max(0.0) as u64) / 86_400_000;
        civil_from_days(days as i64)
    }

    /// JS `date.getHours()` — UTC-based in this headless polyfill.
    pub fn get_hours(&self) -> f64 {
        ((self.epoch_ms.max(0.0) as u64) / 3_600_000 % 24) as f64
    }

    /// JS `date.getMinutes()` — UTC-based.
    pub fn get_minutes(&self) -> f64 {
        ((self.epoch_ms.max(0.0) as u64) / 60_000 % 60) as f64
    }

    /// JS `date.getSeconds()` — UTC-based.
    pub fn get_seconds(&self) -> f64 {
        ((self.epoch_ms.max(0.0) as u64) / 1_000 % 60) as f64
    }

    /// JS `date.getFullYear()` — UTC-based.
    pub fn get_full_year(&self) -> f64 {
        self.civil_parts().0 as f64
    }

    /// JS `date.getMonth()` (zero-based) — UTC-based.
    pub fn get_month(&self) -> f64 {
        (self.civil_parts().1 - 1) as f64
    }

    /// JS `date.getDate()` (day of month) — UTC-based.
    pub fn get_date(&self) -> f64 {
        self.civil_parts().2 as f64
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn parse_iso_timestamp_ms(s: &str) -> Option<f64> {
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: u64 = s.get(11..13)?.parse().ok()?;
    let minute: u64 = s.get(14..16)?.parse().ok()?;
    let second: u64 = s.get(17..19)?.parse().ok()?;
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + (hour * 3600 + minute * 60 + second) as i64;
    Some((secs as f64) * 1000.0)
}

/// JavaScript `Set<T>` polyfill backed by a deduplicating insertion-ordered `Vec`
/// and serialized transparently as a JSON array.
///
/// Backing with `Vec` avoids `Eq`/`Hash` bounds on the element type (which `f64` and
/// callback handles do not implement) and supports `.iter()` / iteration / `Extend` /
/// `FromIterator` directly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JsSet<T>(pub Vec<T>);

impl<T> Default for JsSet<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> JsSet<T> {
    pub fn empty() -> Self {
        Self(Vec::new())
    }

    pub fn size(&self) -> f64 {
        self.0.len() as f64
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.0.iter()
    }

    pub fn to_vec(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.0.clone()
    }
}

impl<T: PartialEq> JsSet<T> {
    pub fn new(iter: impl IntoIterator<Item = T>) -> Self {
        let mut out = Self::empty();
        for item in iter {
            out.add(item);
        }
        out
    }

    pub fn has<Q>(&self, val: &Q) -> bool
    where
        Q: ?Sized,
        T: PartialEq<Q>,
    {
        self.0.iter().any(|item| item == val)
    }

    pub fn add(&mut self, val: T) -> bool {
        if self.0.contains(&val) {
            false
        } else {
            self.0.push(val);
            true
        }
    }

    pub fn delete<Q>(&mut self, val: &Q) -> bool
    where
        Q: ?Sized,
        T: PartialEq<Q>,
    {
        if let Some(pos) = self.0.iter().position(|item| item == val) {
            self.0.remove(pos);
            true
        } else {
            false
        }
    }
}

impl<T: PartialEq> FromIterator<T> for JsSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::new(iter)
    }
}

impl<T: PartialEq> Extend<T> for JsSet<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for item in iter {
            self.add(item);
        }
    }
}

impl<T> IntoIterator for JsSet<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a JsSet<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Pure-Rust `crypto` namespace polyfill supporting `randomUUID()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsCrypto;

impl JsCrypto {
    pub fn random_uuid(&self) -> String {
        let mut bytes = [0u8; 16];
        for b in &mut bytes {
            *b = (math_random() * 256.0) as u8;
        }
        // RFC 4122 version 4 & variant bits
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[4],
            bytes[5],
            bytes[6],
            bytes[7],
            bytes[8],
            bytes[9],
            bytes[10],
            bytes[11],
            bytes[12],
            bytes[13],
            bytes[14],
            bytes[15]
        )
    }
}

pub fn js_crypto() -> JsCrypto {
    JsCrypto
}

static OBJECT_URL_COUNTER: AtomicU64 = AtomicU64::new(1);

fn blob_url_registry() -> &'static Mutex<HashMap<String, Blob>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Blob>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// In-memory `URL` parser and blob object-URL registry mirroring the Web `URL` API.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct JsUrl {
    pub href: String,
    pub protocol: String,
    pub host: String,
    pub hostname: String,
    pub port: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
    pub origin: String,
    pub search_params: URLSearchParams,
}

impl fmt::Display for JsUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.href)
    }
}

impl From<JsUrl> for String {
    /// JS `String(url)` shape: the absolute href.
    fn from(url: JsUrl) -> Self {
        url.href
    }
}

/// Pure-Rust `URLSearchParams` preserving insertion order and duplicate keys.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct URLSearchParams {
    entries: Vec<(String, String)>,
}

impl URLSearchParams {
    pub fn new(init: impl AsRef<str>) -> Self {
        let trimmed = init.as_ref().trim();
        let raw = trimmed.strip_prefix('?').unwrap_or(trimmed);
        let mut entries = Vec::new();
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_k, raw_v) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            entries.push((url_percent_decode(raw_k), url_percent_decode(raw_v)));
        }
        Self { entries }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_map(map: &HashMap<String, String>) -> Self {
        let mut entries: Vec<(String, String)> =
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        Self { entries }
    }

    pub fn get(&self, key: impl AsRef<str>) -> Option<String> {
        let k = key.as_ref();
        self.entries
            .iter()
            .find(|(ek, _)| ek == k)
            .map(|(_, v)| v.clone())
    }

    pub fn get_all(&self, key: impl AsRef<str>) -> Vec<String> {
        let k = key.as_ref();
        self.entries
            .iter()
            .filter(|(ek, _)| ek == k)
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub fn has(&self, key: impl AsRef<str>) -> bool {
        let k = key.as_ref();
        self.entries.iter().any(|(ek, _)| ek == k)
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let k = key.into();
        let v = value.into();
        let mut replaced = false;
        self.entries.retain_mut(|(ek, ev)| {
            if *ek == k {
                if !replaced {
                    *ev = v.clone();
                    replaced = true;
                    true
                } else {
                    false
                }
            } else {
                true
            }
        });
        if !replaced {
            self.entries.push((k, v));
        }
    }

    pub fn append(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.entries.push((key.into(), value.into()));
    }

    /// Generated Map-style `params.insert(key, value)`: serializes `value` to
    /// its JavaScript string form and replaces any existing entry (same
    /// semantics as [`URLSearchParams::set`]).
    pub fn insert<K, V>(&mut self, key: K, value: V)
    where
        K: Into<String>,
        V: Serialize,
    {
        let text = serde_json::to_value(&value)
            .map(|v| js_as_string(&v))
            .unwrap_or_default();
        self.set(key, text)
    }

    pub fn delete(&mut self, key: impl AsRef<str>) {
        let k = key.as_ref();
        self.entries.retain(|(ek, _)| ek != k);
    }

    pub fn entries(&self) -> Vec<(String, String)> {
        self.entries.clone()
    }

    pub fn keys(&self) -> Vec<String> {
        self.entries.iter().map(|(k, _)| k.clone()).collect()
    }

    pub fn values(&self) -> Vec<String> {
        self.entries.iter().map(|(_, v)| v.clone()).collect()
    }

    pub fn size(&self) -> f64 {
        self.entries.len() as f64
    }

    pub fn sort(&mut self) {
        self.entries.sort_by(|a, b| a.0.cmp(&b.0));
    }
}

impl fmt::Display for URLSearchParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (k, v) in &self.entries {
            if !first {
                f.write_str("&")?;
            }
            first = false;
            write!(f, "{}={}", url_percent_encode(k), url_percent_encode(v))?;
        }
        Ok(())
    }
}

fn url_percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_percent_encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Helper trait allowing `URL.revokeObjectURL` to accept `&str`, `String`, or `Option<String>`.
pub trait AsOptStr {
    fn as_opt_str(&self) -> Option<&str>;
}

impl AsOptStr for str {
    fn as_opt_str(&self) -> Option<&str> {
        Some(self)
    }
}

impl AsOptStr for &str {
    fn as_opt_str(&self) -> Option<&str> {
        Some(self)
    }
}

impl AsOptStr for String {
    fn as_opt_str(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

impl AsOptStr for &String {
    fn as_opt_str(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

impl AsOptStr for Option<String> {
    fn as_opt_str(&self) -> Option<&str> {
        self.as_deref()
    }
}

impl AsOptStr for &Option<String> {
    fn as_opt_str(&self) -> Option<&str> {
        self.as_deref()
    }
}

impl JsUrl {
    /// Parse an absolute URL string into structured URL components.
    pub fn parse(input: impl AsRef<str>) -> Self {
        let raw = input.as_ref().trim();
        let (without_hash, hash) = match raw.find('#') {
            Some(idx) => (&raw[..idx], raw[idx..].to_string()),
            None => (raw, String::new()),
        };
        let (without_search, search) = match without_hash.find('?') {
            Some(idx) => (&without_hash[..idx], without_hash[idx..].to_string()),
            None => (without_hash, String::new()),
        };

        let (protocol, rest) = if let Some(idx) = without_search.find("://") {
            (
                format!("{}:", without_search[..idx].to_ascii_lowercase()),
                &without_search[idx + 3..],
            )
        } else if let Some(idx) = without_search.find(':') {
            let scheme = &without_search[..idx];
            if !scheme.is_empty()
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            {
                let proto = format!("{}:", scheme.to_ascii_lowercase());
                let pathname = without_search[idx + 1..].to_string();
                let search_params = URLSearchParams::new(&search);
                let href = format!("{proto}{pathname}{search}{hash}");
                return Self {
                    href,
                    protocol: proto,
                    host: String::new(),
                    hostname: String::new(),
                    port: String::new(),
                    pathname,
                    search,
                    hash,
                    origin: "null".to_string(),
                    search_params,
                };
            }
            (String::new(), without_search)
        } else {
            (String::new(), without_search)
        };

        let (authority, path_part) = if protocol.is_empty() {
            ("", rest)
        } else {
            match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            }
        };

        // Strip optional userinfo (`user:pass@host`)
        let host_port = authority
            .rsplit_once('@')
            .map(|(_, hp)| hp)
            .unwrap_or(authority);
        let (hostname, raw_port) = split_host_port(host_port);
        let port = match (protocol.as_str(), raw_port) {
            ("http:", "80") | ("https:", "443") | ("ws:", "80") | ("wss:", "443") => String::new(),
            (_, p) => p.to_string(),
        };
        let host = if port.is_empty() {
            hostname.clone()
        } else {
            format!("{hostname}:{port}")
        };
        let origin = if !protocol.is_empty() && !host.is_empty() {
            format!("{protocol}//{host}")
        } else {
            "null".to_string()
        };
        let pathname = if path_part.is_empty() {
            "/".to_string()
        } else {
            path_part.to_string()
        };
        let search_params = URLSearchParams::new(&search);
        let href = if !protocol.is_empty() {
            format!("{protocol}//{host}{pathname}{search}{hash}")
        } else {
            format!("{pathname}{search}{hash}")
        };

        Self {
            href,
            protocol,
            host,
            hostname,
            port,
            pathname,
            search,
            hash,
            origin,
            search_params,
        }
    }

    /// Parse a possibly-relative URL against a `base` URL string.
    pub fn parse_with_base(input: impl AsRef<str>, base: impl AsRef<str>) -> Self {
        let raw = input.as_ref().trim();
        if raw.contains("://") {
            return Self::parse(raw);
        }
        let base_url = Self::parse(base);
        if raw.is_empty() {
            return base_url;
        }
        if let Some(stripped) = raw.strip_prefix("//") {
            return Self::parse(format!("{}//{stripped}", base_url.protocol));
        }
        let combined = if raw.starts_with('/') {
            format!("{}{raw}", base_url.origin)
        } else if raw.starts_with('?') {
            format!("{}{}{raw}", base_url.origin, base_url.pathname)
        } else if raw.starts_with('#') {
            format!(
                "{}{}{}{raw}",
                base_url.origin, base_url.pathname, base_url.search
            )
        } else {
            let dir = match base_url.pathname.rfind('/') {
                Some(idx) => &base_url.pathname[..=idx],
                None => "/",
            };
            format!("{}{dir}{raw}", base_url.origin)
        };
        Self::parse(combined)
    }

    pub fn create_object_url(&self, blob: Blob) -> String {
        let id = OBJECT_URL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = format!("blob:rusty://{id}");
        blob_url_registry()
            .lock()
            .expect("blob URL registry poisoned")
            .insert(url.clone(), blob);
        url
    }

    pub fn revoke_object_url(&self, url: impl AsOptStr) {
        if let Some(s) = url.as_opt_str() {
            blob_url_registry()
                .lock()
                .expect("blob URL registry poisoned")
                .remove(s);
        }
    }

    pub fn get_blob(&self, url: &str) -> Option<Blob> {
        blob_url_registry()
            .lock()
            .expect("blob URL registry poisoned")
            .get(url)
            .cloned()
    }
}

fn split_host_port(host_port: &str) -> (String, &str) {
    if host_port.starts_with('[')
        && let Some(end) = host_port.find(']')
    {
        let host = host_port[..=end].to_ascii_lowercase();
        let rest = &host_port[end + 1..];
        let port = rest.strip_prefix(':').unwrap_or("");
        return (host, port);
    }
    match host_port.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => (h.to_ascii_lowercase(), p),
        _ => (host_port.to_ascii_lowercase(), ""),
    }
}

pub fn js_url() -> JsUrl {
    JsUrl::default()
}

// ---------------------------------------------------------------------------
// JS Helper Functions
// ---------------------------------------------------------------------------

/// Mirror JavaScript's `str.charCodeAt(index)`.
pub fn js_char_code_at(s: &str, idx: f64) -> f64 {
    if !idx.is_finite() || idx < 0.0 {
        return f64::NAN;
    }
    s.encode_utf16()
        .nth(idx as usize)
        .map(|u| u as f64)
        .unwrap_or(f64::NAN)
}

/// Mirror `new Array(len)` allocated with `0.0` slots.
pub fn js_array_len(len: f64) -> Vec<f64> {
    let n = if len.is_finite() && len > 0.0 {
        len as usize
    } else {
        0
    };
    vec![0.0; n]
}

/// Mirror `new Array(len).fill(val)`.
pub fn js_array_filled<T: Clone>(len: f64, val: T) -> Vec<T> {
    let n = if len.is_finite() && len > 0.0 {
        len as usize
    } else {
        0
    };
    vec![val; n]
}

/// Mirror `num.toString(radix)` for radices 2..=36.
pub fn js_number_to_radix(n: f64, radix: f64) -> String {
    let r = radix as u32;
    if !(2..=36).contains(&r) || !n.is_finite() {
        return format!("{n}");
    }
    let mut val = n.abs().trunc() as u64;
    if val == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut chars = Vec::new();
    while val > 0 {
        chars.push(DIGITS[(val % r as u64) as usize] as char);
        val /= r as u64;
    }
    if n < 0.0 {
        chars.push('-');
    }
    chars.into_iter().rev().collect()
}

/// Mirror JavaScript truthiness on a `serde_json::Value`.
pub fn js_value_truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => true,
    }
}

/// Remove `key` from a JSON object, returning `true` if the key was present and removed.
pub fn js_delete_json_key(val: &mut serde_json::Value, key: &str) -> bool {
    val.as_object_mut()
        .is_some_and(|map| map.remove(key).is_some())
}

/// Dynamically index a `serde_json::Value` using any serializable key (string, number, enum, etc.).
pub fn js_index_value<K: serde::Serialize>(val: &serde_json::Value, key: K) -> serde_json::Value {
    let key_val = serde_json::to_value(key).unwrap_or(serde_json::Value::Null);
    match key_val {
        serde_json::Value::String(s) => val.get(s.as_str()).cloned().unwrap_or(serde_json::Value::Null),
        serde_json::Value::Number(n) => {
            if val.is_array() {
                let idx = n.as_u64().map(|u| u as usize).or_else(|| {
                    n.as_f64()
                        .filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0)
                        .map(|f| f as usize)
                });
                idx.and_then(|i| val.get(i))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            } else {
                val.get(n.to_string())
                    .or_else(|| {
                        n.as_f64()
                            .filter(|f| f.is_finite() && f.fract() == 0.0)
                            .and_then(|f| val.get((f as i64).to_string()))
                    })
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            }
        }
        _ => serde_json::Value::Null,
    }
}

/// Return a slice of elements if `val` is a JSON array, otherwise an empty slice.
pub fn js_iter(val: &serde_json::Value) -> &[serde_json::Value] {
    val.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Return the cloned property value for `key`, or `Value::Null` when absent.
pub fn js_prop(val: &serde_json::Value, key: &str) -> serde_json::Value {
    val.get(key).cloned().unwrap_or(serde_json::Value::Null)
}

/// Convert a JSON value to `f64` using JavaScript `Number(...)` semantics.
pub fn js_as_f64(val: &serde_json::Value) -> f64 {
    match val {
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0),
        serde_json::Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                0.0
            } else {
                trimmed.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        _ => 0.0,
    }
}

/// Convert a JSON value to `String` using JavaScript `String(...)` semantics.
pub fn js_as_string(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Generic JavaScript truthiness coercion for any serializable value (used when static type is unknown).
pub fn js_to_bool<T: Serialize + ?Sized>(val: &T) -> bool {
    match serde_json::to_value(val) {
        Ok(v) => js_value_truthy(&v),
        Err(_) => true,
    }
}

/// Generic nullish (`== null`) check for any serializable value (used when static type is unknown).
pub fn js_is_nullish<T: Serialize + ?Sized>(val: &T) -> bool {
    match serde_json::to_value(val) {
        Ok(v) => v.is_null(),
        Err(_) => false,
    }
}

/// Generic JavaScript numeric coercion for any serializable value (used when static type is unknown).
pub fn js_to_f64<T: Serialize + ?Sized>(val: &T) -> f64 {
    match serde_json::to_value(val) {
        Ok(v) => js_as_f64(&v),
        Err(_) => f64::NAN,
    }
}

/// Return the length of a JSON array, string (Unicode scalar count), or object as `f64`, or `0.0`.
pub fn js_val_len(val: &serde_json::Value) -> f64 {
    match val {
        serde_json::Value::Array(a) => a.len() as f64,
        serde_json::Value::String(s) => s.chars().count() as f64,
        serde_json::Value::Object(m) => m.len() as f64,
        _ => 0.0,
    }
}

/// JavaScript `Array.prototype.slice` / `String.prototype.slice` semantics on a dynamic JSON value.
///
/// Returns a `Value::Array` for JSON arrays and a `Value::String` for strings. Non-sliceable
/// values yield an empty array. Negative indices count from the end like JavaScript.
pub fn js_slice_value(
    val: &serde_json::Value,
    start: f64,
    end: Option<f64>,
) -> serde_json::Value {
    match val {
        serde_json::Value::Array(items) => {
            let len = items.len();
            let s = clamp_slice_index(start, len);
            let e = end
                .map(|x| clamp_slice_index(x, len))
                .unwrap_or(len)
                .max(s);
            serde_json::Value::Array(items[s..e].to_vec())
        }
        serde_json::Value::String(text) => {
            let chars: Vec<char> = text.chars().collect();
            let len = chars.len();
            let s = clamp_slice_index(start, len);
            let e = end
                .map(|x| clamp_slice_index(x, len))
                .unwrap_or(len)
                .max(s);
            serde_json::Value::String(chars[s..e].iter().collect())
        }
        _ => serde_json::Value::Array(Vec::new()),
    }
}

/// JavaScript `Object.keys` over any serializable object, array, or map.
pub fn js_object_keys<T: Serialize + ?Sized>(val: &T) -> Vec<String> {
    match serde_json::to_value(val).unwrap_or(serde_json::Value::Null) {
        serde_json::Value::Object(map) => map.into_iter().map(|(k, _)| k).collect(),
        serde_json::Value::Array(items) => (0..items.len()).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// JavaScript `Object.values` over any serializable object, array, or map.
pub fn js_object_values<T: Serialize + ?Sized>(val: &T) -> Vec<serde_json::Value> {
    match serde_json::to_value(val).unwrap_or(serde_json::Value::Null) {
        serde_json::Value::Object(map) => map.into_iter().map(|(_, v)| v).collect(),
        serde_json::Value::Array(items) => items,
        _ => Vec::new(),
    }
}

/// JavaScript `Object.entries` returning a `Vec` of `[key, value]` JSON pairs.
pub fn js_object_entries<T: Serialize + ?Sized>(val: &T) -> Vec<serde_json::Value> {
    match serde_json::to_value(val).unwrap_or(serde_json::Value::Null) {
        serde_json::Value::Object(map) => map
            .into_iter()
            .map(|(k, v)| serde_json::Value::Array(vec![serde_json::Value::String(k), v]))
            .collect(),
        serde_json::Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                serde_json::Value::Array(vec![serde_json::Value::String(i.to_string()), v])
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// JavaScript `Object.fromEntries` returning a JSON object from `[key, value]` pairs or a map.
pub fn js_object_from_entries<T: Serialize + ?Sized>(val: &T) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    if let serde_json::Value::Array(items) =
        serde_json::to_value(val).unwrap_or(serde_json::Value::Null)
    {
        for item in items {
            let key_val = item.get(0).cloned().unwrap_or(serde_json::Value::Null);
            let key = match &key_val {
                serde_json::Value::String(s) => s.clone(),
                other => js_as_string(other),
            };
            let entry_val = item.get(1).cloned().unwrap_or(serde_json::Value::Null);
            map.insert(key, entry_val);
        }
    }
    serde_json::Value::Object(map)
}

/// Return a copy of `val` (when it is a JSON object) omitting any keys in `omit_keys`.
/// Non-object values return an empty JSON object.
pub fn js_object_omit(val: &serde_json::Value, omit_keys: &[&str]) -> serde_json::Value {
    match val {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if !omit_keys.contains(&k.as_str()) {
                    out.insert(k.clone(), v.clone());
                }
            }
            serde_json::Value::Object(out)
        }
        _ => serde_json::Value::Object(serde_json::Map::new()),
    }
}

/// Mirror JavaScript's `Number.isFinite` / `isFinite` on `f64`.
pub fn js_is_finite(val: f64) -> bool {
    val.is_finite()
}

// ---------------------------------------------------------------------------
// JS Map / Set / iterable method compatibility on standard Rust collections
// ---------------------------------------------------------------------------

/// JavaScript `Map` method compatibility for `std::collections::HashMap`.
pub trait JsMapExt<K, V, S> {
    /// JavaScript `Map.delete(key)`. Accepts an owned key or a reference to a key.
    fn delete<Q>(&mut self, key: Q) -> bool
    where
        Q: Borrow<K>;

    /// JavaScript `Map.has(key)`.
    fn has<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized;
}

impl<K, V, S> JsMapExt<K, V, S> for HashMap<K, V, S>
where
    K: Eq + Hash,
    S: std::hash::BuildHasher,
{
    fn delete<Q>(&mut self, key: Q) -> bool
    where
        Q: Borrow<K>,
    {
        self.remove(key.borrow()).is_some()
    }

    fn has<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.contains_key(key)
    }
}

/// Compatibility for generated `map.keys().iter()` / `map.values().iter()` chains.
///
/// `std::collections::hash_map::Keys` and `Values` are already iterators; calling
/// `.iter()` on them returns a clone of the iterator so downstream `.map(...)`,
/// `.cloned()`, and `for ... in` loops continue to work unchanged.
pub trait JsMapIterExt: Clone {
    fn iter(&self) -> Self {
        self.clone()
    }
}

impl<K, V> JsMapIterExt for std::collections::hash_map::Keys<'_, K, V> {}
impl<K, V> JsMapIterExt for std::collections::hash_map::Values<'_, K, V> {}

/// JavaScript `Array`/`Set`-style helpers on `Vec` that do not exist in `std`.
pub trait JsArrayExt<T> {
    /// JavaScript `Set.has` / `.includes` equivalent emitted as `.has(&value)`.
    fn has<Q: ?Sized>(&self, value: &Q) -> bool
    where
        T: PartialEq<Q>;
}

impl<T> JsArrayExt<T> for Vec<T> {
    fn has<Q: ?Sized>(&self, value: &Q) -> bool
    where
        T: PartialEq<Q>,
    {
        self.iter().any(|item| item == value)
    }
}

/// Key iterator returned by [`JsValueExt::keys`].
///
/// Wraps `serde_json::map::Keys` and adds a clone-returning `.iter()` method so
/// both `keys().cloned().collect()` and `keys().iter()` compile on JSON values.
#[derive(Clone, Debug)]
pub struct JsValueKeys<'a> {
    inner: serde_json::map::Keys<'a>,
}

impl<'a> JsValueKeys<'a> {
    pub fn iter(&self) -> Self {
        self.clone()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.len() == 0
    }
}

impl<'a> Iterator for JsValueKeys<'a> {
    type Item = &'a String;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl DoubleEndedIterator for JsValueKeys<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back()
    }
}

impl ExactSizeIterator for JsValueKeys<'_> {}
impl std::iter::FusedIterator for JsValueKeys<'_> {}

/// Value iterator returned by [`JsValueExt::values`], supporting `.iter()` as well.
#[derive(Clone, Debug)]
pub struct JsValueValues<'a> {
    inner: serde_json::map::Values<'a>,
}

impl<'a> JsValueValues<'a> {
    pub fn iter(&self) -> Self {
        self.clone()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.len() == 0
    }
}

impl<'a> Iterator for JsValueValues<'a> {
    type Item = &'a serde_json::Value;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl DoubleEndedIterator for JsValueValues<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back()
    }
}

impl ExactSizeIterator for JsValueValues<'_> {}
impl std::iter::FusedIterator for JsValueValues<'_> {}

fn empty_json_map() -> &'static serde_json::Map<String, serde_json::Value> {
    static EMPTY: OnceLock<serde_json::Map<String, serde_json::Value>> = OnceLock::new();
    EMPTY.get_or_init(serde_json::Map::new)
}

fn json_param_f64<T: Serialize>(value: T) -> f64 {
    serde_json::to_value(value)
        .map(|v| js_as_f64(&v))
        .unwrap_or(f64::NAN)
}

/// Prelude extension trait adding JavaScript / JSON ergonomic methods to
/// `serde_json::Value` for generated code that holds dynamically typed values.
pub trait JsValueExt {
    /// Non-null view of the value for optional chaining (`null`/`undefined` -> `None`).
    fn as_ref(&self) -> Option<&serde_json::Value>;

    /// Iterate array elements (`slice::Iter`). Non-array values yield an empty iterator.
    ///
    /// Note: JSON objects do not yield `(key, value)` pairs from this method; the
    /// `Object.entries` codegen pattern is handled separately by codegen work.
    fn iter(&self) -> std::slice::Iter<'_, serde_json::Value>;

    /// Object entries as owned `(key, value)` pairs (or array index/value pairs).
    fn entries(&self) -> Vec<(String, serde_json::Value)>;

    /// Length of an array, string (character count), or object key set; `0` otherwise.
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool;

    fn keys(&self) -> JsValueKeys<'_>;

    fn values(&self) -> JsValueValues<'_>;

    /// Convert an array into a `Vec` of elements (empty for non-arrays).
    fn to_vec(&self) -> Vec<serde_json::Value>;

    /// Return the current state snapshot (`self` cloned).
    fn get_state(&self) -> serde_json::Value;

    /// JS `Array.includes` / string substring / `Set` membership check.
    fn contains<T: Serialize + ?Sized>(&self, needle: &T) -> bool;

    /// JS `Set.has` / `Map.has` / key membership on JSON values.
    fn has<T: Serialize + ?Sized>(&self, key: &T) -> bool;

    /// Optional-style presence: `true` when not `null`.
    fn is_some(&self) -> bool;

    /// Optional-style absence: `true` when `null`.
    fn is_none(&self) -> bool;

    fn abs(&self) -> f64;
    fn round(&self) -> f64;
    fn floor(&self) -> f64;
    fn ceil(&self) -> f64;
    fn sqrt(&self) -> f64;
    fn ln(&self) -> f64;
    fn log2(&self) -> f64;
    fn log10(&self) -> f64;
    fn signum(&self) -> f64;
    fn hypot<T: Serialize>(&self, other: T) -> f64;
    fn min<T: Serialize>(&self, other: T) -> f64;
    fn max<T: Serialize>(&self, other: T) -> f64;

    fn trim(&self) -> String;
    fn trim_start(&self) -> String;
    fn trim_end(&self) -> String;
    fn to_lowercase(&self) -> String;
    fn to_uppercase(&self) -> String;
    fn starts_with<P: AsRef<str>>(&self, prefix: P) -> bool;
    fn ends_with<P: AsRef<str>>(&self, suffix: P) -> bool;
    fn join(&self, sep: &str) -> String;
    fn split<'s, 'p>(&'s self, sep: &'p str) -> std::str::Split<'s, &'p str>;
    fn replacen(&self, from: &str, to: &str, count: usize) -> String;
    fn chars(&self) -> std::vec::IntoIter<char>;
    fn close(&self) -> serde_json::Value;
    fn delete<K: Serialize>(&self, key: K) -> bool;
    fn unwrap_or(&self, default: f64) -> f64;

    /// State/store snapshot setters on JSON values. Because generated snapshots are
    /// frequently immutable `let` bindings or temporaries, these take `&self` and
    /// return the merged/updated `Value` snapshot.
    fn set<P: Serialize>(&self, partial: P) -> serde_json::Value;
    fn set_state<P: Serialize>(&self, partial: P) -> serde_json::Value;
    fn patch<P: Serialize>(&self, partial: P) -> serde_json::Value;
    fn update_doc<P: Serialize>(&self, partial: P) -> serde_json::Value;

    /// Set.add / classList.add compatibility: returns an array including `item`.
    fn add<T: Serialize>(&self, item: T) -> serde_json::Value;

    /// Map.insert-shaped statement compatibility on JSON values (no-op on shared
    /// snapshots so it never requires `&mut` bindings in generated closures).
    fn insert<K: Serialize, V: Serialize>(&self, key: K, value: V);

    /// Remove-shaped lookup returning the targeted value (`Null` when absent).
    fn remove<K: Serialize>(&self, key: K) -> serde_json::Value;

    /// Append to a JSON array in place, returning the new length.
    fn push<T: Serialize>(&mut self, item: T) -> usize;

    fn reverse(&mut self);
    fn sort(&mut self);

    // -- Wave 8: promise-style and dynamic-dispatch shims ------------------

    /// JS `promise.catch(handler)`: when the value is `null` (the runtime's
    /// stand-in for a failed/rejected computation) run `handler` and use its
    /// result; otherwise pass the value through unchanged.
    fn catch<F, R>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce() -> R,
        R: Serialize;

    /// JS `promise.then(handler)`: resolved-value semantics — apply `handler`
    /// to a clone of this value and convert the result back into JSON.
    fn then<F, R>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce(serde_json::Value) -> R,
        R: Serialize;

    /// JS `promise.finally(callback)`: run `callback` for its side effects and
    /// return the value unchanged.
    fn finally<F>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce();

    /// `null` yields `thunk()`, anything else clones through — matches the
    /// `value ?? thunk()` / `Option::unwrap_or_else` codegen shapes.
    fn unwrap_or_else<F, R>(&self, thunk: F) -> serde_json::Value
    where
        F: FnOnce() -> R,
        R: Serialize;

    /// Mirror of [`crate::http::FetchResponse::json`] for bodies that reached
    /// dynamic dispatch instead of a typed response handle.
    fn json<T>(&self) -> anyhow::Result<T>
    where
        T: serde::de::DeserializeOwned;

    /// Best-effort `signal.abort()` shim for dynamically typed signals.
    fn abort(&self);

    /// Best-effort `signal.throwIfAborted()` shim for dynamically typed signals.
    fn throw_if_aborted(&self);

    /// Best-effort `target.addEventListener(type, handler)` shim (two-argument
    /// form) for dynamically typed targets.
    fn add_event_listener<E, H>(&self, _event: E, _handler: H);

    /// Best-effort `element.append(child)` shim for dynamically typed nodes.
    fn append<T>(&self, _child: T);

    /// Best-effort `body.arrayBuffer()` shim returning an empty [`ArrayBuffer`].
    fn array_buffer(&self) -> ArrayBuffer;

    /// Best-effort `date.getTime()` shim returning the numeric value or `0.0`.
    fn get_time(&self) -> f64;
}

fn shallow_merge_json(base: &serde_json::Value, partial: serde_json::Value) -> serde_json::Value {
    match (base, partial) {
        (serde_json::Value::Object(current), serde_json::Value::Object(updates)) => {
            let mut merged = current.clone();
            for (k, v) in updates {
                merged.insert(k, v);
            }
            serde_json::Value::Object(merged)
        }
        (_, next) => next,
    }
}

impl JsValueExt for serde_json::Value {
    fn as_ref(&self) -> Option<&serde_json::Value> {
        if self.is_null() { None } else { Some(self) }
    }

    fn iter(&self) -> std::slice::Iter<'_, serde_json::Value> {
        js_iter(self).iter()
    }

    fn entries(&self) -> Vec<(String, serde_json::Value)> {
        match self {
            serde_json::Value::Object(map) => {
                map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            }
            serde_json::Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn len(&self) -> usize {
        match self {
            serde_json::Value::Array(items) => items.len(),
            serde_json::Value::String(s) => s.chars().count(),
            serde_json::Value::Object(map) => map.len(),
            _ => 0,
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            serde_json::Value::Array(items) => items.is_empty(),
            serde_json::Value::String(s) => s.is_empty(),
            serde_json::Value::Object(map) => map.is_empty(),
            serde_json::Value::Null => true,
            _ => false,
        }
    }

    fn keys(&self) -> JsValueKeys<'_> {
        let map: &serde_json::Map<String, serde_json::Value> = match self.as_object() {
            Some(map) => map,
            None => empty_json_map(),
        };
        JsValueKeys { inner: map.keys() }
    }

    fn values(&self) -> JsValueValues<'_> {
        let map: &serde_json::Map<String, serde_json::Value> = match self.as_object() {
            Some(map) => map,
            None => empty_json_map(),
        };
        JsValueValues {
            inner: map.values(),
        }
    }

    fn to_vec(&self) -> Vec<serde_json::Value> {
        self.as_array().cloned().unwrap_or_default()
    }

    fn get_state(&self) -> serde_json::Value {
        self.clone()
    }

    fn contains<T: Serialize + ?Sized>(&self, needle: &T) -> bool {
        let target = serde_json::to_value(needle).unwrap_or(serde_json::Value::Null);
        match self {
            serde_json::Value::Array(items) => items.contains(&target),
            serde_json::Value::String(s) => s.contains(js_as_string(&target).as_str()),
            serde_json::Value::Object(map) => match &target {
                serde_json::Value::String(k) => map.contains_key(k),
                other => map.values().any(|v| v == other),
            },
            _ => false,
        }
    }

    fn has<T: Serialize + ?Sized>(&self, key: &T) -> bool {
        self.contains(key)
    }

    fn is_some(&self) -> bool {
        !self.is_null()
    }

    fn is_none(&self) -> bool {
        self.is_null()
    }

    fn abs(&self) -> f64 {
        js_as_f64(self).abs()
    }

    fn round(&self) -> f64 {
        js_as_f64(self).round()
    }

    fn floor(&self) -> f64 {
        js_as_f64(self).floor()
    }

    fn ceil(&self) -> f64 {
        js_as_f64(self).ceil()
    }

    fn sqrt(&self) -> f64 {
        js_as_f64(self).sqrt()
    }

    fn ln(&self) -> f64 {
        js_as_f64(self).ln()
    }

    fn log2(&self) -> f64 {
        js_as_f64(self).log2()
    }

    fn log10(&self) -> f64 {
        js_as_f64(self).log10()
    }

    fn signum(&self) -> f64 {
        js_as_f64(self).signum()
    }

    fn hypot<T: Serialize>(&self, other: T) -> f64 {
        js_as_f64(self).hypot(json_param_f64(other))
    }

    fn min<T: Serialize>(&self, other: T) -> f64 {
        js_as_f64(self).min(json_param_f64(other))
    }

    fn max<T: Serialize>(&self, other: T) -> f64 {
        js_as_f64(self).max(json_param_f64(other))
    }

    fn trim(&self) -> String {
        js_as_string(self).trim().to_string()
    }

    fn trim_start(&self) -> String {
        js_as_string(self).trim_start().to_string()
    }

    fn trim_end(&self) -> String {
        js_as_string(self).trim_end().to_string()
    }

    fn to_lowercase(&self) -> String {
        js_as_string(self).to_lowercase()
    }

    fn to_uppercase(&self) -> String {
        js_as_string(self).to_uppercase()
    }

    fn starts_with<P: AsRef<str>>(&self, prefix: P) -> bool {
        js_as_string(self).starts_with(prefix.as_ref())
    }

    fn ends_with<P: AsRef<str>>(&self, suffix: P) -> bool {
        js_as_string(self).ends_with(suffix.as_ref())
    }

    fn join(&self, sep: &str) -> String {
        match self {
            serde_json::Value::Array(items) => {
                items.iter().map(js_as_string).collect::<Vec<_>>().join(sep)
            }
            serde_json::Value::String(s) => s.clone(),
            other => js_as_string(other),
        }
    }

    fn split<'s, 'p>(&'s self, sep: &'p str) -> std::str::Split<'s, &'p str> {
        match self.as_str() {
            Some(s) => s.split(sep),
            None => "".split(sep),
        }
    }

    fn replacen(&self, from: &str, to: &str, count: usize) -> String {
        js_as_string(self).replacen(from, to, count)
    }

    fn chars(&self) -> std::vec::IntoIter<char> {
        js_as_string(self).chars().collect::<Vec<_>>().into_iter()
    }

    fn close(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn delete<K: Serialize>(&self, key: K) -> bool {
        let key_str = serde_json::to_value(key)
            .map(|v| js_as_string(&v))
            .unwrap_or_default();
        self.as_object().is_some_and(|m| m.contains_key(&key_str))
    }

    fn unwrap_or(&self, default: f64) -> f64 {
        if self.is_null() {
            default
        } else {
            js_as_f64(self)
        }
    }

    fn set<P: Serialize>(&self, partial: P) -> serde_json::Value {
        self.set_state(partial)
    }

    fn set_state<P: Serialize>(&self, partial: P) -> serde_json::Value {
        let next = serde_json::to_value(partial).unwrap_or(serde_json::Value::Null);
        shallow_merge_json(self, next)
    }

    fn patch<P: Serialize>(&self, partial: P) -> serde_json::Value {
        self.set_state(partial)
    }

    fn update_doc<P: Serialize>(&self, partial: P) -> serde_json::Value {
        let next = serde_json::to_value(partial).unwrap_or(serde_json::Value::Null);
        if let (serde_json::Value::Object(obj), serde_json::Value::Object(updates)) = (self, &next)
            && let Some(serde_json::Value::Object(doc)) = obj.get("doc")
        {
            let mut merged_doc = doc.clone();
            for (k, v) in updates {
                merged_doc.insert(k.clone(), v.clone());
            }
            let mut merged = obj.clone();
            merged.insert("doc".to_string(), serde_json::Value::Object(merged_doc));
            return serde_json::Value::Object(merged);
        }
        shallow_merge_json(self, next)
    }

    fn add<T: Serialize>(&self, item: T) -> serde_json::Value {
        let value = serde_json::to_value(item).unwrap_or(serde_json::Value::Null);
        let mut arr = self.as_array().cloned().unwrap_or_default();
        if !arr.contains(&value) {
            arr.push(value);
        }
        serde_json::Value::Array(arr)
    }

    fn insert<K: Serialize, V: Serialize>(&self, _key: K, _value: V) {}

    fn remove<K: Serialize>(&self, key: K) -> serde_json::Value {
        let key_val = serde_json::to_value(key).unwrap_or(serde_json::Value::Null);
        match self {
            serde_json::Value::Array(items) => {
                if let Some(idx) = key_val.as_u64() {
                    return items
                        .get(idx as usize)
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                }
                let text = js_as_string(&key_val);
                items
                    .iter()
                    .find(|v| js_as_string(v) == text)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            }
            serde_json::Value::Object(map) => map
                .get(js_as_string(&key_val).as_str())
                .cloned()
                .unwrap_or(serde_json::Value::Null),
            _ => serde_json::Value::Null,
        }
    }

    fn push<T: Serialize>(&mut self, item: T) -> usize {
        if self.is_null() {
            *self = serde_json::Value::Array(Vec::new());
        }
        if let Some(arr) = self.as_array_mut() {
            let value = serde_json::to_value(item).unwrap_or(serde_json::Value::Null);
            arr.push(value);
            arr.len()
        } else {
            0
        }
    }

    fn reverse(&mut self) {
        if let Some(arr) = self.as_array_mut() {
            arr.reverse();
        }
    }

    fn sort(&mut self) {
        if let Some(arr) = self.as_array_mut() {
            arr.sort_by(|a, b| match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                _ => js_as_string(a).cmp(&js_as_string(b)),
            });
        }
    }

    fn catch<F, R>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce() -> R,
        R: Serialize,
    {
        if self.is_null() {
            serde_json::to_value(handler()).unwrap_or(serde_json::Value::Null)
        } else {
            self.clone()
        }
    }

    fn then<F, R>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce(serde_json::Value) -> R,
        R: Serialize,
    {
        serde_json::to_value(handler(self.clone())).unwrap_or(serde_json::Value::Null)
    }

    fn finally<F>(&self, handler: F) -> serde_json::Value
    where
        F: FnOnce(),
    {
        handler();
        self.clone()
    }

    fn unwrap_or_else<F, R>(&self, thunk: F) -> serde_json::Value
    where
        F: FnOnce() -> R,
        R: Serialize,
    {
        if self.is_null() {
            serde_json::to_value(thunk()).unwrap_or(serde_json::Value::Null)
        } else {
            self.clone()
        }
    }

    fn json<T>(&self) -> anyhow::Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        serde_json::from_value(self.clone())
            .map_err(|err| anyhow::anyhow!("failed to deserialize response body as JSON: {err}"))
    }

    fn abort(&self) {}

    fn throw_if_aborted(&self) {}

    fn add_event_listener<E, H>(&self, _event: E, _handler: H) {}

    fn append<T>(&self, _child: T) {}

    fn array_buffer(&self) -> ArrayBuffer {
        ArrayBuffer::default()
    }

    fn get_time(&self) -> f64 {
        self.as_f64().unwrap_or(0.0)
    }
}

// ---------------------------------------------------------------------------
// TextDecoder & TextEncoder
// ---------------------------------------------------------------------------

/// Trait converting typed-array, buffer, and JSON byte sources into raw bytes for `TextDecoder`.
pub trait JsByteSlice {
    fn as_js_bytes(&self) -> Vec<u8>;
}

impl JsByteSlice for Uint8Array {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.0.iter().map(|&v| v.clamp(0.0, 255.0) as u8).collect()
    }
}

impl JsByteSlice for &Uint8Array {
    fn as_js_bytes(&self) -> Vec<u8> {
        (*self).as_js_bytes()
    }
}

impl JsByteSlice for ArrayBuffer {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl JsByteSlice for &ArrayBuffer {
    fn as_js_bytes(&self) -> Vec<u8> {
        (*self).as_js_bytes()
    }
}

impl JsByteSlice for Vec<u8> {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.clone()
    }
}

impl JsByteSlice for &[u8] {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
}

impl JsByteSlice for Vec<f64> {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.iter().map(|&v| v.clamp(0.0, 255.0) as u8).collect()
    }
}

impl JsByteSlice for &[f64] {
    fn as_js_bytes(&self) -> Vec<u8> {
        self.iter().map(|&v| v.clamp(0.0, 255.0) as u8).collect()
    }
}

impl JsByteSlice for Float32Array {
    fn as_js_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.0.len() * 4);
        for &v in &self.0 {
            out.extend_from_slice(&(v as f32).to_le_bytes());
        }
        out
    }
}

impl JsByteSlice for &Float32Array {
    fn as_js_bytes(&self) -> Vec<u8> {
        (*self).as_js_bytes()
    }
}

impl JsByteSlice for serde_json::Value {
    fn as_js_bytes(&self) -> Vec<u8> {
        match self {
            serde_json::Value::Array(items) => items
                .iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v.clamp(0.0, 255.0) as u8)
                .collect(),
            serde_json::Value::String(s) => s.as_bytes().to_vec(),
            _ => Vec::new(),
        }
    }
}

impl JsByteSlice for &serde_json::Value {
    fn as_js_bytes(&self) -> Vec<u8> {
        (*self).as_js_bytes()
    }
}

/// Pure-Rust `TextDecoder` supporting UTF-8, ISO-8859-1 / Latin-1, and UTF-16LE.
#[derive(Debug, Clone)]
pub struct TextDecoder {
    pub encoding: String,
}

impl Default for TextDecoder {
    fn default() -> Self {
        Self::default_utf8()
    }
}

impl TextDecoder {
    pub fn new(encoding: impl Into<String>) -> Self {
        Self {
            encoding: encoding.into().trim().to_ascii_lowercase(),
        }
    }

    pub fn default_utf8() -> Self {
        Self {
            encoding: "utf-8".to_string(),
        }
    }

    pub fn decode<T: JsByteSlice>(&self, input: T) -> String {
        let bytes = input.as_js_bytes();
        match self.encoding.as_str() {
            "latin1" | "iso-8859-1" | "iso8859-1" | "windows-1252" | "ascii" => {
                bytes.into_iter().map(|b| b as char).collect()
            }
            "utf-16le" | "utf-16" | "utf16le" => {
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[lo, hi]| u16::from_le_bytes([lo, hi]));
                char::decode_utf16(units)
                    .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            }
            _ => String::from_utf8_lossy(&bytes).into_owned(),
        }
    }
}

/// Pure-Rust UTF-8 `TextEncoder`.
#[derive(Debug, Clone)]
pub struct TextEncoder {
    pub encoding: String,
}

impl Default for TextEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEncoder {
    pub fn new() -> Self {
        Self {
            encoding: "utf-8".to_string(),
        }
    }

    pub fn encode(&self, input: impl AsRef<str>) -> Uint8Array {
        Uint8Array::from_bytes(input.as_ref().as_bytes())
    }
}

// ---------------------------------------------------------------------------
// AbortController & AbortSignal
// ---------------------------------------------------------------------------

type SimpleListener = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
struct AbortSignalInner {
    aborted: bool,
    reason: Option<String>,
    listeners: Vec<SimpleListener>,
}

/// Shared abort signal mirroring the Web `AbortSignal` API.
#[derive(Clone, Default)]
pub struct AbortSignal {
    inner: Arc<Mutex<AbortSignalInner>>,
}

impl PartialEq for AbortSignal {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.aborted() == other.aborted()
    }
}

impl Serialize for AbortSignal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit()
    }
}

impl<'de> Deserialize<'de> for AbortSignal {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer).map(|_| Self::default())
    }
}

impl fmt::Debug for AbortSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.inner.lock().expect("AbortSignal mutex poisoned");
        f.debug_struct("AbortSignal")
            .field("aborted", &inner.aborted)
            .field("reason", &inner.reason)
            .finish()
    }
}

impl AbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn aborted(&self) -> bool {
        self.inner
            .lock()
            .expect("AbortSignal mutex poisoned")
            .aborted
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .lock()
            .expect("AbortSignal mutex poisoned")
            .reason
            .clone()
    }

    pub fn throw_if_aborted(&self) -> anyhow::Result<()> {
        let inner = self.inner.lock().expect("AbortSignal mutex poisoned");
        if inner.aborted {
            let msg = inner.reason.as_deref().unwrap_or("AbortError");
            Err(anyhow::anyhow!("{msg}"))
        } else {
            Ok(())
        }
    }

    pub fn add_event_listener<F: Fn() + Send + Sync + 'static>(
        &self,
        event: impl AsRef<str>,
        cb: F,
    ) {
        if event.as_ref() != "abort" {
            return;
        }
        self.inner
            .lock()
            .expect("AbortSignal mutex poisoned")
            .listeners
            .push(Arc::new(cb));
    }

    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}

    /// Return an already-aborted signal (`AbortSignal.abort()`).
    #[allow(clippy::self_named_constructors)]
    pub fn abort_signal() -> Self {
        let signal = Self::new();
        signal.trigger_abort("AbortError".to_string());
        signal
    }

    /// Alias for [`AbortSignal::abort_signal`] matching `AbortSignal.abort()`.
    pub fn abort() -> Self {
        Self::abort_signal()
    }

    /// Return a combined signal matching `AbortSignal.any(signals)`.
    ///
    /// Headless stub: accepts any element type (e.g. `AbortSignal` or `serde_json::Value`)
    /// and returns a fresh unaborted signal.
    pub fn any<T>(_signals: Vec<T>) -> Self {
        Self::new()
    }

    /// Return a signal that aborts after `ms` milliseconds (`AbortSignal.timeout(ms)`).
    pub fn timeout(ms: f64) -> Self {
        let signal = Self::new();
        let cloned = signal.clone();
        set_timeout(
            move || {
                cloned.trigger_abort("TimeoutError".to_string());
            },
            ms,
        );
        signal
    }

    fn trigger_abort(&self, reason: String) {
        let listeners = {
            let mut inner = self.inner.lock().expect("AbortSignal mutex poisoned");
            if inner.aborted {
                return;
            }
            inner.aborted = true;
            inner.reason = Some(reason);
            std::mem::take(&mut inner.listeners)
        };
        for cb in listeners {
            cb();
        }
    }
}

/// Controller for aborting one or more operations via a shared [`AbortSignal`].
#[derive(Debug, Clone, Default)]
pub struct AbortController {
    pub signal: AbortSignal,
}

impl AbortController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self) {
        self.abort_with_reason("AbortError");
    }

    pub fn abort_with_reason(&self, reason: impl Into<String>) {
        self.signal.trigger_abort(reason.into());
    }
}

// ---------------------------------------------------------------------------
// Intl (DateTimeFormat & NumberFormat)
// ---------------------------------------------------------------------------

/// Input adapter for [`IntlDateTimeFormat::format`] accepting timestamps, `JsDate`, or JSON.
#[derive(Debug, Clone, Copy)]
pub struct JsDateInput(pub f64);

impl From<f64> for JsDateInput {
    fn from(ms: f64) -> Self {
        Self(ms)
    }
}

impl From<JsDate> for JsDateInput {
    fn from(d: JsDate) -> Self {
        Self(d.epoch_ms)
    }
}

impl From<&JsDate> for JsDateInput {
    fn from(d: &JsDate) -> Self {
        Self(d.epoch_ms)
    }
}

impl From<serde_json::Value> for JsDateInput {
    fn from(v: serde_json::Value) -> Self {
        Self::from(&v)
    }
}

impl From<&serde_json::Value> for JsDateInput {
    fn from(v: &serde_json::Value) -> Self {
        let ms = match v {
            serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0),
            serde_json::Value::String(s) => JsDate::from_str_input(s).epoch_ms,
            _ => 0.0,
        };
        Self(ms)
    }
}

const WEEKDAYS_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const WEEKDAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

struct DateTimeParts {
    year: i64,
    month: u32,
    day: u32,
    weekday_idx: usize,
    hour24: u32,
    minute: u32,
    second: u32,
}

fn decompose_epoch_ms(ms: f64) -> DateTimeParts {
    let total_secs = if ms.is_finite() {
        (ms / 1000.0).floor() as i64
    } else {
        0
    };
    let days = total_secs.div_euclid(86_400);
    let rem = total_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let weekday_idx = (days + 4).rem_euclid(7) as usize;
    let hour24 = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let second = (rem % 60) as u32;
    DateTimeParts {
        year,
        month,
        day,
        weekday_idx,
        hour24,
        minute,
        second,
    }
}

/// Pure-Rust `Intl.DateTimeFormat` using Howard Hinnant civil-date calendar decomposition.
#[derive(Debug, Clone)]
pub struct IntlDateTimeFormat {
    pub locale: String,
    pub options: serde_json::Value,
}

impl IntlDateTimeFormat {
    pub fn new(locale: impl Into<String>, options: serde_json::Value) -> Self {
        Self {
            locale: locale.into(),
            options,
        }
    }

    pub fn format(&self, value: impl Into<JsDateInput>) -> String {
        self.format_to_parts(value)
            .into_iter()
            .filter_map(|p| p.get("value").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    }

    pub fn format_to_parts(&self, value: impl Into<JsDateInput>) -> Vec<serde_json::Value> {
        let input = value.into();
        let dt = decompose_epoch_ms(input.0);
        let opt_str = |k: &str| self.options.get(k).and_then(|v| v.as_str());
        let date_style = opt_str("dateStyle");
        let time_style = opt_str("timeStyle");
        let weekday_opt = opt_str("weekday");
        let year_opt = opt_str("year");
        let month_opt = opt_str("month");
        let day_opt = opt_str("day");
        let hour_opt = opt_str("hour");
        let minute_opt = opt_str("minute");
        let second_opt = opt_str("second");
        let tz = opt_str("timeZone").unwrap_or("UTC");
        let hour12 = self
            .options
            .get("hour12")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| self.locale.to_ascii_lowercase().starts_with("en"));

        let mut parts: Vec<serde_json::Value> = Vec::new();
        let push_part = |parts: &mut Vec<serde_json::Value>, kind: &str, val: String| {
            parts.push(serde_json::json!({ "type": kind, "value": val }));
        };

        let has_explicit = date_style.is_some()
            || time_style.is_some()
            || weekday_opt.is_some()
            || year_opt.is_some()
            || month_opt.is_some()
            || day_opt.is_some()
            || hour_opt.is_some()
            || minute_opt.is_some()
            || second_opt.is_some();

        let mut wrote_date = false;
        if let Some(ds) = date_style {
            wrote_date = true;
            match ds {
                "full" => {
                    push_part(
                        &mut parts,
                        "weekday",
                        WEEKDAYS_LONG[dt.weekday_idx].to_string(),
                    );
                    push_part(&mut parts, "literal", ", ".to_string());
                    push_part(
                        &mut parts,
                        "month",
                        MONTHS_LONG[(dt.month - 1) as usize].to_string(),
                    );
                    push_part(&mut parts, "literal", " ".to_string());
                    push_part(&mut parts, "day", dt.day.to_string());
                    push_part(&mut parts, "literal", ", ".to_string());
                    push_part(&mut parts, "year", format!("{:04}", dt.year));
                }
                "long" => {
                    push_part(
                        &mut parts,
                        "month",
                        MONTHS_LONG[(dt.month - 1) as usize].to_string(),
                    );
                    push_part(&mut parts, "literal", " ".to_string());
                    push_part(&mut parts, "day", dt.day.to_string());
                    push_part(&mut parts, "literal", ", ".to_string());
                    push_part(&mut parts, "year", format!("{:04}", dt.year));
                }
                "medium" => {
                    push_part(
                        &mut parts,
                        "month",
                        MONTHS_SHORT[(dt.month - 1) as usize].to_string(),
                    );
                    push_part(&mut parts, "literal", " ".to_string());
                    push_part(&mut parts, "day", dt.day.to_string());
                    push_part(&mut parts, "literal", ", ".to_string());
                    push_part(&mut parts, "year", format!("{:04}", dt.year));
                }
                _ => {
                    push_part(&mut parts, "month", dt.month.to_string());
                    push_part(&mut parts, "literal", "/".to_string());
                    push_part(&mut parts, "day", dt.day.to_string());
                    push_part(&mut parts, "literal", "/".to_string());
                    push_part(
                        &mut parts,
                        "year",
                        format!("{:02}", dt.year.rem_euclid(100)),
                    );
                }
            }
        } else if !has_explicit {
            wrote_date = true;
            push_part(&mut parts, "month", dt.month.to_string());
            push_part(&mut parts, "literal", "/".to_string());
            push_part(&mut parts, "day", dt.day.to_string());
            push_part(&mut parts, "literal", "/".to_string());
            push_part(&mut parts, "year", format!("{:04}", dt.year));
        } else {
            let numeric_slash =
                matches!(month_opt, Some("numeric" | "2-digit")) && weekday_opt.is_none();
            if let Some(wd) = weekday_opt {
                let label = match wd {
                    "long" => WEEKDAYS_LONG[dt.weekday_idx].to_string(),
                    "narrow" => WEEKDAYS_LONG[dt.weekday_idx][..1].to_string(),
                    _ => WEEKDAYS_SHORT[dt.weekday_idx].to_string(),
                };
                push_part(&mut parts, "weekday", label);
                wrote_date = true;
            }
            if numeric_slash {
                if let Some(m) = month_opt {
                    let val = if m == "2-digit" {
                        format!("{:02}", dt.month)
                    } else {
                        dt.month.to_string()
                    };
                    push_part(&mut parts, "month", val);
                    wrote_date = true;
                }
                if let Some(d) = day_opt {
                    if wrote_date {
                        push_part(&mut parts, "literal", "/".to_string());
                    }
                    let val = if d == "2-digit" {
                        format!("{:02}", dt.day)
                    } else {
                        dt.day.to_string()
                    };
                    push_part(&mut parts, "day", val);
                    wrote_date = true;
                }
                if let Some(y) = year_opt {
                    if wrote_date {
                        push_part(&mut parts, "literal", "/".to_string());
                    }
                    let val = if y == "2-digit" {
                        format!("{:02}", dt.year.rem_euclid(100))
                    } else {
                        format!("{:04}", dt.year)
                    };
                    push_part(&mut parts, "year", val);
                    wrote_date = true;
                }
            } else {
                if let Some(m) = month_opt {
                    if wrote_date {
                        push_part(&mut parts, "literal", ", ".to_string());
                    }
                    let label = match m {
                        "long" => MONTHS_LONG[(dt.month - 1) as usize].to_string(),
                        "narrow" => MONTHS_LONG[(dt.month - 1) as usize][..1].to_string(),
                        _ => MONTHS_SHORT[(dt.month - 1) as usize].to_string(),
                    };
                    push_part(&mut parts, "month", label);
                    wrote_date = true;
                }
                if let Some(d) = day_opt {
                    if wrote_date {
                        push_part(&mut parts, "literal", " ".to_string());
                    }
                    let val = if d == "2-digit" {
                        format!("{:02}", dt.day)
                    } else {
                        dt.day.to_string()
                    };
                    push_part(&mut parts, "day", val);
                    wrote_date = true;
                }
                if let Some(y) = year_opt {
                    if wrote_date {
                        push_part(&mut parts, "literal", ", ".to_string());
                    }
                    let val = if y == "2-digit" {
                        format!("{:02}", dt.year.rem_euclid(100))
                    } else {
                        format!("{:04}", dt.year)
                    };
                    push_part(&mut parts, "year", val);
                    wrote_date = true;
                }
            }
        }

        let want_hour = time_style.is_some() || hour_opt.is_some();
        let want_minute = time_style.is_some() || minute_opt.is_some();
        let want_second =
            matches!(time_style, Some("full" | "long" | "medium")) || second_opt.is_some();
        let want_tz = matches!(time_style, Some("full" | "long"));

        if want_hour || want_minute || want_second {
            if wrote_date {
                push_part(&mut parts, "literal", ", ".to_string());
            }
            let (display_hour, period) = if hour12 {
                let p = if dt.hour24 < 12 { "AM" } else { "PM" };
                let h = match dt.hour24 % 12 {
                    0 => 12,
                    other => other,
                };
                (h, Some(p))
            } else {
                (dt.hour24, None)
            };

            let mut wrote_time = false;
            if want_hour {
                let val = if matches!(hour_opt, Some("2-digit")) || !hour12 {
                    format!("{display_hour:02}")
                } else {
                    display_hour.to_string()
                };
                push_part(&mut parts, "hour", val);
                wrote_time = true;
            }
            if want_minute {
                if wrote_time {
                    push_part(&mut parts, "literal", ":".to_string());
                }
                push_part(&mut parts, "minute", format!("{:02}", dt.minute));
                wrote_time = true;
            }
            if want_second {
                if wrote_time {
                    push_part(&mut parts, "literal", ":".to_string());
                }
                push_part(&mut parts, "second", format!("{:02}", dt.second));
            }
            if let Some(p) = period {
                push_part(&mut parts, "literal", " ".to_string());
                push_part(&mut parts, "dayPeriod", p.to_string());
            }
            if want_tz {
                push_part(&mut parts, "literal", " ".to_string());
                push_part(&mut parts, "timeZoneName", tz.to_string());
            }
        }

        parts
    }

    pub fn resolved_options(&self) -> serde_json::Value {
        let tz = self
            .options
            .get("timeZone")
            .and_then(|v| v.as_str())
            .unwrap_or("UTC");
        let hour12 = self
            .options
            .get("hour12")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| self.locale.to_ascii_lowercase().starts_with("en"));
        serde_json::json!({
            "locale": self.locale,
            "calendar": "gregory",
            "numberingSystem": "latn",
            "timeZone": tz,
            "hour12": hour12,
        })
    }
}

/// Pure-Rust `Intl.NumberFormat` supporting decimal, currency, percent, fraction digits, and grouping.
#[derive(Debug, Clone)]
pub struct IntlNumberFormat {
    pub locale: String,
    pub options: serde_json::Value,
}

impl IntlNumberFormat {
    pub fn new(locale: impl Into<String>, options: serde_json::Value) -> Self {
        Self {
            locale: locale.into(),
            options,
        }
    }

    pub fn format(&self, n: f64) -> String {
        if n.is_nan() {
            return "NaN".to_string();
        }
        if n.is_infinite() {
            return if n.is_sign_negative() {
                "-∞".to_string()
            } else {
                "∞".to_string()
            };
        }

        let style = self
            .options
            .get("style")
            .and_then(|v| v.as_str())
            .unwrap_or("decimal");
        let currency = self
            .options
            .get("currency")
            .and_then(|v| v.as_str())
            .unwrap_or("USD");
        let use_grouping = self
            .options
            .get("useGrouping")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let scaled = if style == "percent" { n * 100.0 } else { n };
        let neg = scaled.is_sign_negative() && scaled != 0.0;
        let abs = scaled.abs();

        let (default_min, default_max) = match style {
            "currency" => (2usize, 2usize),
            "percent" => (0usize, 0usize),
            _ => (0usize, 3usize),
        };
        let min_frac = self
            .options
            .get("minimumFractionDigits")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(default_min);
        let max_frac = self
            .options
            .get("maximumFractionDigits")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(default_max)
            .max(min_frac);

        let raw = format!("{abs:.max_frac$}");
        let (int_part, frac_part) = match raw.split_once('.') {
            Some((i, f)) => {
                let mut trimmed = f.trim_end_matches('0').to_string();
                while trimmed.len() < min_frac {
                    trimmed.push('0');
                }
                (i, trimmed)
            }
            None => {
                let zeros = "0".repeat(min_frac);
                (raw.as_str(), zeros)
            }
        };

        let grouped_int = if use_grouping {
            insert_grouping_commas(int_part)
        } else {
            int_part.to_string()
        };

        let num_str = if frac_part.is_empty() {
            grouped_int
        } else {
            format!("{grouped_int}.{frac_part}")
        };

        let sign = if neg { "-" } else { "" };
        match style {
            "currency" => {
                let sym = match currency.to_ascii_uppercase().as_str() {
                    "USD" => "$",
                    "EUR" => "€",
                    "GBP" => "£",
                    "JPY" => "¥",
                    _ => return format!("{sign}{currency} {num_str}"),
                };
                format!("{sign}{sym}{num_str}")
            }
            "percent" => format!("{sign}{num_str}%"),
            _ => format!("{sign}{num_str}"),
        }
    }
}

fn insert_grouping_commas(digits: &str) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Namespace polyfill mirroring JavaScript's `Intl`.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsIntl;

impl JsIntl {
    pub fn date_time_format(
        &self,
        locale: impl Into<String>,
        options: serde_json::Value,
    ) -> IntlDateTimeFormat {
        IntlDateTimeFormat::new(locale, options)
    }

    pub fn number_format(
        &self,
        locale: impl Into<String>,
        options: serde_json::Value,
    ) -> IntlNumberFormat {
        IntlNumberFormat::new(locale, options)
    }
}

pub fn js_intl() -> JsIntl {
    JsIntl
}

// ---------------------------------------------------------------------------
// Typed Browser / DOM / Web Audio Bridge Stubs
// ---------------------------------------------------------------------------

/// Typed DOM `KeyboardEvent` bridge.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct KeyboardEvent {
    pub key: String,
    pub code: String,
    pub ctrl_key: bool,
    pub shift_key: bool,
    pub alt_key: bool,
    pub meta_key: bool,
}

/// Typed `Promise` chain stub returned by methods like `audio.play()`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JsPromiseStub;

impl JsPromiseStub {
    /// Attaches a rejection handler (headless stub: the handler is accepted
    /// and the chain continues). Returns `Self` so `.catch(...)` chains and
    /// `.catch(...).await` keep working.
    pub fn catch<F: FnOnce()>(&self, _handler: F) -> Self {
        Self
    }
    pub fn then<F: FnOnce()>(&self, _handler: F) -> Self {
        Self
    }
    /// JS `promise.finally(cb)`: runs `cb` and keeps the chain alive.
    pub fn finally<F: FnOnce()>(&self, handler: F) -> Self {
        handler();
        Self
    }
    /// Iteration over a promise-shaped value yields no entries in the
    /// headless runtime (resolved promises are plain values elsewhere), which
    /// lets generated iterator chains type-check.
    pub fn iter(&self) -> std::slice::Iter<'static, serde_json::Value> {
        EMPTY_JSON_VALUES.iter()
    }
}

static EMPTY_JSON_VALUES: [serde_json::Value; 0] = [];

impl std::future::Future for JsPromiseStub {
    type Output = serde_json::Value;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::task::Poll::Ready(serde_json::Value::Null)
    }
}

/// Type alias matching TypeScript/Web `Promise`.
pub type Promise = JsPromiseStub;
/// Type alias matching TypeScript/Web `Window`.
pub type Window = JsWindow;
/// Type alias matching Three.js `IUniform`.
pub type IUniform = serde_json::Value;

/// Typed Web `WebSocket` bridge stub.
#[derive(Debug, Clone, Default)]
pub struct WebSocket {
    pub url: String,
    pub ready_state: f64,
}

impl WebSocket {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ready_state: 0.0,
        }
    }

    pub fn send(&self, _data: impl Into<serde_json::Value>) {}
    pub fn close(&self) {}
    pub fn add_event_listener<F>(&self, _event: impl Into<String>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: impl Into<String>, _cb: F) {}
}

/// Typed `CSS` namespace bridge stub (`CSS.escape`, `CSS.supports`).
#[derive(Debug, Clone, Default)]
pub struct JsCss;

impl JsCss {
    pub fn escape(&self, s: impl Into<String>) -> String {
        let input = s.into();
        let mut out = String::with_capacity(input.len());
        for (i, ch) in input.chars().enumerate() {
            if ch == '\0' {
                out.push('\u{FFFD}');
            } else if ch.is_ascii_control()
                || (i == 0 && ch.is_ascii_digit())
                || (i == 1 && input.starts_with('-') && ch.is_ascii_digit())
            {
                out.push_str(&format!("\\{:x} ", ch as u32));
            } else if ch.is_ascii_alphanumeric()
                || ch == '_'
                || (ch == '-' && !(i == 0 && input.len() == 1))
                || !ch.is_ascii()
            {
                out.push(ch);
            } else {
                out.push('\\');
                out.push(ch);
            }
        }
        out
    }

    pub fn supports(&self, _prop: impl Into<String>, _val: impl Into<String>) -> bool {
        true
    }
}

pub fn js_css() -> JsCss {
    JsCss
}

/// Typed `WebAssembly` namespace bridge stub (`WebAssembly.validate`).
#[derive(Debug, Clone, Default)]
pub struct JsWebAssembly;

impl JsWebAssembly {
    pub fn validate(&self, _bytes: &[u8]) -> bool {
        false
    }
}

pub fn js_web_assembly() -> JsWebAssembly {
    JsWebAssembly
}

/// Recorded vector path operation stored inside a [`Path2D`].
#[derive(Debug, Clone, PartialEq)]
pub enum PathCommand {
    Svg(String),
    MoveTo(f64, f64),
    LineTo(f64, f64),
    BezierCurveTo(f64, f64, f64, f64, f64, f64),
    QuadraticCurveTo(f64, f64, f64, f64),
    Arc(f64, f64, f64, f64, f64, bool),
    ArcTo(f64, f64, f64, f64, f64),
    Ellipse(f64, f64, f64, f64, f64, f64, f64),
    Rect(f64, f64, f64, f64),
    RoundRect(f64, f64, f64, f64, Vec<f64>),
    ClosePath,
}

/// Helper trait allowing `round_rect` to accept either a single radius or a slice/vec of radii.
pub trait IntoRadii {
    fn into_radii(self) -> Vec<f64>;
}

impl IntoRadii for f64 {
    fn into_radii(self) -> Vec<f64> {
        vec![self]
    }
}

impl IntoRadii for Vec<f64> {
    fn into_radii(self) -> Vec<f64> {
        self
    }
}

impl IntoRadii for &[f64] {
    fn into_radii(self) -> Vec<f64> {
        self.to_vec()
    }
}

/// Canvas `Path2D` polyfill storing recorded drawing commands with JS reference semantics.
#[derive(Debug, Clone, Default)]
pub struct Path2D {
    commands: Arc<Mutex<Vec<PathCommand>>>,
}

impl Path2D {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_svg(d: impl Into<String>) -> Self {
        let p = Self::new();
        p.commands
            .lock()
            .expect("Path2D mutex poisoned")
            .push(PathCommand::Svg(d.into()));
        p
    }

    pub fn from_path(other: &Path2D) -> Self {
        let snapshot = other.commands();
        Self {
            commands: Arc::new(Mutex::new(snapshot)),
        }
    }

    pub fn move_to(&self, x: f64, y: f64) {
        self.push(PathCommand::MoveTo(x, y));
    }

    pub fn line_to(&self, x: f64, y: f64) {
        self.push(PathCommand::LineTo(x, y));
    }

    pub fn bezier_curve_to(&self, cp1x: f64, cp1y: f64, cp2x: f64, cp2y: f64, x: f64, y: f64) {
        self.push(PathCommand::BezierCurveTo(cp1x, cp1y, cp2x, cp2y, x, y));
    }

    pub fn quadratic_curve_to(&self, cpx: f64, cpy: f64, x: f64, y: f64) {
        self.push(PathCommand::QuadraticCurveTo(cpx, cpy, x, y));
    }

    pub fn arc(&self, x: f64, y: f64, r: f64, start: f64, end: f64) {
        self.arc_ccw(x, y, r, start, end, false);
    }

    pub fn arc_ccw(&self, x: f64, y: f64, r: f64, start: f64, end: f64, ccw: bool) {
        self.push(PathCommand::Arc(x, y, r, start, end, ccw));
    }

    pub fn arc_to(&self, x1: f64, y1: f64, x2: f64, y2: f64, r: f64) {
        self.push(PathCommand::ArcTo(x1, y1, x2, y2, r));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(&self, x: f64, y: f64, rx: f64, ry: f64, rot: f64, start: f64, end: f64) {
        self.push(PathCommand::Ellipse(x, y, rx, ry, rot, start, end));
    }

    pub fn rect(&self, x: f64, y: f64, w: f64, h: f64) {
        self.push(PathCommand::Rect(x, y, w, h));
    }

    pub fn round_rect(&self, x: f64, y: f64, w: f64, h: f64, radii: impl IntoRadii) {
        self.push(PathCommand::RoundRect(x, y, w, h, radii.into_radii()));
    }

    pub fn close_path(&self) {
        self.push(PathCommand::ClosePath);
    }

    pub fn add_path(&self, other: &Path2D) {
        // Snapshot before locking self so self.add_path(&self) cannot deadlock.
        let snapshot = other.commands();
        self.commands
            .lock()
            .expect("Path2D mutex poisoned")
            .extend(snapshot);
    }

    pub fn len(&self) -> usize {
        self.commands.lock().expect("Path2D mutex poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn commands(&self) -> Vec<PathCommand> {
        self.commands.lock().expect("Path2D mutex poisoned").clone()
    }

    fn push(&self, cmd: PathCommand) {
        self.commands
            .lock()
            .expect("Path2D mutex poisoned")
            .push(cmd);
    }
}

/// Text measurement result returned by [`CanvasRenderingContext2D::measure_text`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f64,
}

/// Gradient stub returned by `CanvasRenderingContext2D::create_*_gradient`.
#[derive(Debug, Clone, Default)]
pub struct CanvasGradient {
    stops: Arc<Mutex<Vec<(f64, String)>>>,
}

impl CanvasGradient {
    pub fn add_color_stop(&self, offset: f64, color: impl Into<String>) {
        self.stops
            .lock()
            .expect("CanvasGradient mutex poisoned")
            .push((offset, color.into()));
    }
}

/// Pixel buffer stub mirroring the Web `ImageData` API.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImageData {
    pub width: f64,
    pub height: f64,
    pub data: Uint8Array,
}

impl ImageData {
    pub fn new(width: f64, height: f64) -> Self {
        let len = if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            width * height * 4.0
        } else {
            0.0
        };
        Self {
            width,
            height,
            data: Uint8Array::new(len),
        }
    }
}

/// Typed 2D Canvas rendering context bridge (`CanvasRenderingContext2D`).
#[derive(Debug, Clone)]
pub struct CanvasRenderingContext2D {
    pub fill_style: String,
    pub stroke_style: String,
    pub font: String,
    pub text_align: String,
    pub text_baseline: String,
    pub line_width: f64,
    pub line_cap: String,
    pub line_join: String,
    pub miter_limit: f64,
    pub global_composite_operation: String,
    pub shadow_color: String,
    pub shadow_blur: f64,
    pub shadow_offset_x: f64,
    pub shadow_offset_y: f64,
    pub global_alpha: f64,
    pub image_smoothing_enabled: bool,
}

impl Default for CanvasRenderingContext2D {
    fn default() -> Self {
        Self {
            fill_style: String::new(),
            stroke_style: String::new(),
            font: String::new(),
            text_align: "start".to_string(),
            text_baseline: "alphabetic".to_string(),
            line_width: 0.0,
            line_cap: String::new(),
            line_join: String::new(),
            miter_limit: 10.0,
            global_composite_operation: "source-over".to_string(),
            shadow_color: String::new(),
            shadow_blur: 0.0,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            global_alpha: 0.0,
            image_smoothing_enabled: true,
        }
    }
}

impl CanvasRenderingContext2D {
    pub fn save(&self) {}
    pub fn restore(&self) {}
    pub fn scale(&self, _x: f64, _y: f64) {}
    pub fn rotate(&self, _angle: f64) {}
    pub fn translate(&self, _x: f64, _y: f64) {}
    pub fn set_transform(&self, _a: f64, _b: f64, _c: f64, _d: f64, _e: f64, _f: f64) {}
    pub fn reset_transform(&self) {}
    pub fn clip(&self) {}
    pub fn fill_rect(&self, _x: f64, _y: f64, _w: f64, _h: f64) {}
    pub fn stroke_rect(&self, _x: f64, _y: f64, _w: f64, _h: f64) {}
    pub fn clear_rect(&self, _x: f64, _y: f64, _w: f64, _h: f64) {}
    pub fn begin_path(&self) {}
    pub fn close_path(&self) {}
    pub fn move_to(&self, _x: f64, _y: f64) {}
    pub fn line_to(&self, _x: f64, _y: f64) {}
    pub fn bezier_curve_to(
        &self,
        _cp1x: f64,
        _cp1y: f64,
        _cp2x: f64,
        _cp2y: f64,
        _x: f64,
        _y: f64,
    ) {
    }
    pub fn quadratic_curve_to(&self, _cpx: f64, _cpy: f64, _x: f64, _y: f64) {}
    pub fn arc(&self, _x: f64, _y: f64, _r: f64, _start: f64, _end: f64) {}
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(&self, _x: f64, _y: f64, _rx: f64, _ry: f64, _rot: f64, _start: f64, _end: f64) {
    }
    pub fn rect(&self, _x: f64, _y: f64, _w: f64, _h: f64) {}
    pub fn round_rect(&self, _x: f64, _y: f64, _w: f64, _h: f64, _radii: impl IntoRadii) {}
    pub fn stroke(&self) {}
    pub fn stroke_path(&self, _path: &Path2D) {}
    pub fn fill(&self) {}
    pub fn fill_path(&self, _path: &Path2D) {}
    pub fn fill_text(&self, _text: String, _x: f64, _y: f64) {}
    pub fn stroke_text(&self, _text: String, _x: f64, _y: f64) {}
    pub fn measure_text(&self, text: impl AsRef<str>) -> TextMetrics {
        TextMetrics {
            width: text.as_ref().chars().count() as f64 * 8.0,
        }
    }
    pub fn draw_image<T>(&self, _image: T, _dx: f64, _dy: f64) {}
    pub fn create_linear_gradient(&self, _x0: f64, _y0: f64, _x1: f64, _y1: f64) -> CanvasGradient {
        CanvasGradient::default()
    }
    pub fn create_radial_gradient(
        &self,
        _x0: f64,
        _y0: f64,
        _r0: f64,
        _x1: f64,
        _y1: f64,
        _r1: f64,
    ) -> CanvasGradient {
        CanvasGradient::default()
    }
    pub fn get_image_data(&self, _sx: f64, _sy: f64, sw: f64, sh: f64) -> ImageData {
        ImageData::new(sw, sh)
    }
    pub fn put_image_data(&self, _data: &ImageData, _dx: f64, _dy: f64) {}
    pub fn set_line_dash(&self, _segments: Vec<f64>) {}
}

/// Typed `HTMLCanvasElement` bridge.
#[derive(Debug, Clone)]
pub struct HTMLCanvasElement {
    pub width: f64,
    pub height: f64,
    pub client_width: f64,
    pub client_height: f64,
    pub style: CSSStyleDeclaration,
    pub dataset: serde_json::Value,
}

impl Default for HTMLCanvasElement {
    fn default() -> Self {
        Self {
            width: 720.0,
            height: 220.0,
            client_width: 720.0,
            client_height: 220.0,
            style: CSSStyleDeclaration::default(),
            dataset: serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

impl HTMLCanvasElement {
    pub fn get_context(&self, kind: String) -> Option<CanvasRenderingContext2D> {
        if kind == "2d" {
            Some(CanvasRenderingContext2D::default())
        } else {
            None
        }
    }

    pub fn get_context_webgl2(&self) -> Option<crate::gpu::WebGL2RenderingContext> {
        Some(crate::gpu::WebGL2RenderingContext::new(
            self.width,
            self.height,
        ))
    }

    pub fn get_context_webgpu(&self) -> Option<crate::webgpu::GPUCanvasContext> {
        Some(crate::webgpu::GPUCanvasContext::new(
            self.width,
            self.height,
        ))
    }

    /// JS `canvas.toDataURL(mime_type)`: the headless runtime keeps no pixel
    /// backing store, so this returns a well-formed but empty data URL.
    pub fn to_data_url(&self, mime: impl AsRef<str>) -> String {
        format!("data:{};base64,", mime.as_ref())
    }

    pub fn add_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
}

/// Typed `HTMLAudioElement` bridge.
#[derive(Debug, Clone, Default)]
pub struct HTMLAudioElement {
    pub src: String,
    pub duration: f64,
    pub current_time: f64,
    pub paused: bool,
    pub ended: bool,
}

impl HTMLAudioElement {
    pub fn play(&self) -> JsPromiseStub {
        JsPromiseStub
    }
    pub fn pause(&self) {}
    pub fn add_event_listener<F>(&self, _event: String, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: String, _cb: F) {}
}

/// Typed `HTMLInputElement` bridge.
#[derive(Debug, Clone, Default)]
pub struct HTMLInputElement {
    pub value: String,
    pub files: Option<Vec<File>>,
}

impl HTMLInputElement {
    pub fn click(&self) {}
}

/// Typed React `ChangeEvent<HTMLInputElement>` bridge for handlers accessing `e.target.*`.
#[derive(Debug, Clone, Default)]
pub struct ChangeEvent {
    pub target: HTMLInputElement,
}

impl ChangeEvent {
    pub fn from_value(value: String) -> Self {
        Self {
            target: HTMLInputElement { value, files: None },
        }
    }
}

/// Typed `ResizeObserver` bridge.
#[derive(Debug, Clone, Default)]
pub struct ResizeObserver;

impl ResizeObserver {
    pub fn new<F>(_cb: F) -> Self {
        Self
    }
    pub fn observe<T>(&self, _target: T) {}
    pub fn disconnect(&self) {}
}

/// Typed Web Audio `AudioBuffer` bridge (supports decoding 16-bit PCM WAV buffers natively).
#[derive(Debug, Clone, Default)]
pub struct AudioBuffer {
    pub sample_rate: f64,
    pub number_of_channels: f64,
    pub channels: Vec<Float32Array>,
}

impl AudioBuffer {
    pub fn len(&self) -> usize {
        self.channels.first().map(|c| c.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get_channel_data(&self, channel: f64) -> Float32Array {
        self.channels
            .get(channel.max(0.0) as usize)
            .cloned()
            .unwrap_or_default()
    }
}

/// Typed Web Audio `AudioParam` bridge.
#[derive(Debug, Clone, Default)]
pub struct AudioParam {
    pub value: f64,
}

/// Typed Web Audio `AudioDestinationNode` bridge.
#[derive(Debug, Clone, Default)]
pub struct AudioDestinationNode;

/// Typed Web Audio `GainNode` bridge.
#[derive(Debug, Clone, Default)]
pub struct GainNode {
    pub gain: AudioParam,
}

impl GainNode {
    pub fn connect<T>(&self, _dest: T) {}
    pub fn disconnect(&self) {}
}

/// Typed Web Audio `AnalyserNode` bridge.
#[derive(Debug, Clone)]
pub struct AnalyserNode {
    pub fft_size: f64,
    pub smoothing_time_constant: f64,
    pub frequency_bin_count: f64,
}

impl Default for AnalyserNode {
    fn default() -> Self {
        Self {
            fft_size: 1024.0,
            smoothing_time_constant: 0.8,
            frequency_bin_count: 512.0,
        }
    }
}

impl AnalyserNode {
    pub fn connect<T>(&self, _dest: T) {}
    pub fn disconnect(&self) {}
    pub fn get_byte_frequency_data(&self, _bins: Uint8Array) {}
}

/// Typed Web Audio `AudioProcessingEvent` bridge.
#[derive(Debug, Clone, Default)]
pub struct AudioProcessingEvent {
    pub input_buffer: AudioBuffer,
}

/// Typed Web Audio `ScriptProcessorNode` bridge.
#[derive(Clone, Default)]
pub struct ScriptProcessorNode {
    pub onaudioprocess: Option<Callback<AudioProcessingEvent>>,
}

impl std::fmt::Debug for ScriptProcessorNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptProcessorNode").finish()
    }
}

impl ScriptProcessorNode {
    pub fn connect<T>(&self, _dest: T) {}
    pub fn disconnect(&self) {}
}

/// Typed `MediaStreamTrack` bridge.
#[derive(Debug, Clone, Default)]
pub struct MediaStreamTrack;

impl MediaStreamTrack {
    pub fn stop(&self) {}
}

/// Typed `MediaStream` bridge.
#[derive(Debug, Clone, Default)]
pub struct MediaStream {
    tracks: Vec<MediaStreamTrack>,
}

impl MediaStream {
    pub fn get_tracks(&self) -> Vec<MediaStreamTrack> {
        self.tracks.clone()
    }

    /// JS `stream.getVideoTracks()`: the headless bridge exposes all tracks
    /// uniformly because media kinds are not distinguished.
    pub fn get_video_tracks(&self) -> Vec<MediaStreamTrack> {
        self.get_tracks()
    }

    /// JS `stream.getAudioTracks()`: mirrors [`MediaStream::get_video_tracks`].
    pub fn get_audio_tracks(&self) -> Vec<MediaStreamTrack> {
        self.get_tracks()
    }
}

/// Typed Web Audio `MediaStreamAudioSourceNode` bridge.
#[derive(Debug, Clone, Default)]
pub struct MediaStreamAudioSourceNode;

impl MediaStreamAudioSourceNode {
    pub fn connect<T>(&self, _dest: T) {}
    pub fn disconnect(&self) {}
}

/// Typed Web Audio `AudioContext` bridge.
///
/// Decodes standard PCM WAV buffers natively in `decode_audio_data`; live microphone hardware
/// capture requires a native audio backend (e.g. `cpal`) via `// @rusty-native`.
#[derive(Debug, Clone)]
pub struct AudioContext {
    pub sample_rate: f64,
    pub state: String,
    pub destination: AudioDestinationNode,
}

impl Default for AudioContext {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioContext {
    pub fn new() -> Self {
        Self {
            sample_rate: 44_100.0,
            state: "running".to_string(),
            destination: AudioDestinationNode,
        }
    }

    pub async fn resume(&self) {}

    pub async fn close(&self) {}

    pub async fn decode_audio_data(&self, array_buffer: ArrayBuffer) -> AudioBuffer {
        let bytes = array_buffer.to_vec();
        decode_wav_bytes(&bytes).unwrap_or_else(|| AudioBuffer {
            sample_rate: self.sample_rate,
            number_of_channels: 1.0,
            channels: vec![Float32Array::default()],
        })
    }

    pub fn create_media_stream_source(
        &self,
        _stream: impl Into<Option<MediaStream>>,
    ) -> MediaStreamAudioSourceNode {
        MediaStreamAudioSourceNode
    }

    pub fn create_analyser(&self) -> AnalyserNode {
        AnalyserNode::default()
    }

    pub fn create_script_processor(
        &self,
        _buffer_size: f64,
        _in_channels: f64,
        _out_channels: f64,
    ) -> ScriptProcessorNode {
        ScriptProcessorNode::default()
    }

    pub fn create_gain(&self) -> GainNode {
        GainNode::default()
    }
}

/// Decode standard 16-bit PCM WAV bytes into an [`AudioBuffer`].
fn decode_wav_bytes(bytes: &[u8]) -> Option<AudioBuffer> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as usize;
    let sample_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]) as f64;
    let bits_per_sample = u16::from_le_bytes([bytes[34], bytes[35]]);
    if channels == 0 || bits_per_sample != 16 {
        return None;
    }
    // Locate the "data" chunk.
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        offset += 8;
        if id == b"data" {
            let end = (offset + size).min(bytes.len());
            let data = &bytes[offset..end];
            let frame_bytes = channels * 2;
            let num_frames = data.len() / frame_bytes;
            let mut ch_vecs = vec![Vec::with_capacity(num_frames); channels];
            for f in 0..num_frames {
                for (c, ch_vec) in ch_vecs.iter_mut().enumerate() {
                    let pos = f * frame_bytes + c * 2;
                    let sample = i16::from_le_bytes([data[pos], data[pos + 1]]) as f64 / 32_768.0;
                    ch_vec.push(sample);
                }
            }
            return Some(AudioBuffer {
                sample_rate,
                number_of_channels: channels as f64,
                channels: ch_vecs.into_iter().map(Float32Array).collect(),
            });
        }
        offset = offset.saturating_add(size);
    }
    None
}

/// Typed `navigator.mediaDevices` bridge.
#[derive(Debug, Clone, Default)]
pub struct MediaDevices;

impl MediaDevices {
    pub async fn get_user_media(&self, _constraints: serde_json::Value) -> MediaStream {
        MediaStream::default()
    }
}

/// Typed `navigator` bridge.
#[derive(Debug, Clone)]
pub struct JsNavigator {
    pub media_devices: Option<MediaDevices>,
    pub gpu: Option<crate::webgpu::GPU>,
    pub user_agent: String,
}

impl Default for JsNavigator {
    fn default() -> Self {
        Self {
            media_devices: None,
            gpu: Some(crate::webgpu::GPU::new()),
            user_agent: "RustyNative/1.0".to_string(),
        }
    }
}

pub fn js_navigator() -> JsNavigator {
    JsNavigator::default()
}

/// Typed Web Worker bridge (`Worker`).
#[derive(Clone, Default)]
pub struct JsWorker {
    pub script_url: String,
    pub terminated: Arc<AtomicBool>,
    pub onmessage: Option<Callback<serde_json::Value>>,
    pub onerror: Option<Callback<serde_json::Value>>,
}

impl fmt::Debug for JsWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsWorker")
            .field("script_url", &self.script_url)
            .field("terminated", &self.terminated.load(Ordering::Acquire))
            .finish()
    }
}

impl PartialEq for JsWorker {
    fn eq(&self, other: &Self) -> bool {
        self.script_url == other.script_url && Arc::ptr_eq(&self.terminated, &other.terminated)
    }
}

impl JsWorker {
    pub fn new(script_url: impl Into<String>) -> Self {
        Self {
            script_url: script_url.into(),
            terminated: Arc::new(AtomicBool::new(false)),
            onmessage: None,
            onerror: None,
        }
    }

    pub fn new_with_options(script_url: impl Into<String>, _opts: serde_json::Value) -> Self {
        Self::new(script_url)
    }

    pub fn post_message<T>(&self, _msg: T) {}

    pub fn terminate(&self) {
        self.terminated.store(true, Ordering::Release);
    }

    pub fn add_event_listener<F>(&self, _ev: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _ev: impl AsRef<str>, _cb: F) {}
}

/// Typed `HTMLImageElement` (`Image`) bridge.
#[derive(Clone, PartialEq, Default)]
pub struct HTMLImageElement {
    pub src: String,
    pub width: f64,
    pub height: f64,
    pub natural_width: f64,
    pub natural_height: f64,
    pub complete: bool,
    pub cross_origin: String,
    pub onload: Option<Callback<()>>,
    pub onerror: Option<Callback<()>>,
}

impl fmt::Debug for HTMLImageElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HTMLImageElement")
            .field("src", &self.src)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("complete", &self.complete)
            .finish()
    }
}

impl HTMLImageElement {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_size(w: f64, h: f64) -> Self {
        Self {
            width: w,
            height: h,
            natural_width: w,
            natural_height: h,
            ..Self::default()
        }
    }

    pub fn decode(&self) -> JsPromiseStub {
        JsPromiseStub
    }

    pub fn add_event_listener<F>(&self, _ev: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _ev: impl AsRef<str>, _cb: F) {}
}

/// Typed `DOMRect` geometry bridge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DOMRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

/// Typed `CSSStyleDeclaration` key-value map bridge.
#[derive(Debug, Clone, Default)]
pub struct CSSStyleDeclaration {
    pub width: String,
    pub height: String,
    pub left: String,
    pub top: String,
    pub right: String,
    pub bottom: String,
    pub display: String,
    pub opacity: String,
    pub transform: String,
    pub cursor: String,
    pub css_text: String,
    values: Arc<Mutex<HashMap<String, String>>>,
}

impl CSSStyleDeclaration {
    pub fn set_property(&self, name: impl Into<String>, value: impl Into<String>) {
        self.values
            .lock()
            .expect("CSSStyleDeclaration mutex poisoned")
            .insert(name.into(), value.into());
    }

    pub fn get_property_value(&self, name: impl AsRef<str>) -> String {
        self.values
            .lock()
            .expect("CSSStyleDeclaration mutex poisoned")
            .get(name.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    pub fn remove_property(&self, name: impl AsRef<str>) -> String {
        self.values
            .lock()
            .expect("CSSStyleDeclaration mutex poisoned")
            .remove(name.as_ref())
            .unwrap_or_default()
    }
}

/// React error boundary metadata (`React.ErrorInfo`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub component_stack: Option<String>,
}

/// Typed DOM event bridge for React/Web event handlers.
#[derive(Debug, Clone, Default)]
pub struct DomEvent {
    pub target: HTMLElement,
    pub current_target: HTMLElement,
    pub value: String,
    pub checked: bool,
    pub key: String,
    pub code: String,
    pub client_x: f64,
    pub client_y: f64,
    pub page_x: f64,
    pub page_y: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub button: f64,
    pub buttons: f64,
    pub shift_key: bool,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub meta_key: bool,
    pub delta_x: f64,
    pub delta_y: f64,
    pub delta_z: f64,
    pub pointer_id: f64,
    pub pointer_type: String,
}

impl PartialEq for DomEvent {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
            && self.checked == other.checked
            && self.key == other.key
            && self.code == other.code
            && self.client_x == other.client_x
            && self.client_y == other.client_y
            && self.button == other.button
            && self.buttons == other.buttons
            && self.shift_key == other.shift_key
            && self.ctrl_key == other.ctrl_key
            && self.alt_key == other.alt_key
            && self.meta_key == other.meta_key
            && self.pointer_id == other.pointer_id
    }
}

impl DomEvent {
    pub fn prevent_default(&self) {}
    pub fn stop_propagation(&self) {}
    pub fn stop_immediate_propagation(&self) {}
}

/// Typed `DOMTokenList` bridge (e.g. `element.classList`) with shared interior mutability.
#[derive(Debug, Clone, Default)]
pub struct DOMTokenList {
    tokens: Arc<Mutex<Vec<String>>>,
}

impl PartialEq for DOMTokenList {
    fn eq(&self, other: &Self) -> bool {
        let a = self
            .tokens
            .lock()
            .expect("DOMTokenList mutex poisoned")
            .clone();
        let b = other
            .tokens
            .lock()
            .expect("DOMTokenList mutex poisoned")
            .clone();
        a == b
    }
}

impl DOMTokenList {
    pub fn add(&self, token: impl AsRef<str>) {
        let t = token.as_ref();
        if t.is_empty() {
            return;
        }
        let mut tokens = self.tokens.lock().expect("DOMTokenList mutex poisoned");
        if !tokens.iter().any(|existing| existing == t) {
            tokens.push(t.to_string());
        }
    }

    pub fn remove(&self, token: impl AsRef<str>) {
        let t = token.as_ref();
        self.tokens
            .lock()
            .expect("DOMTokenList mutex poisoned")
            .retain(|existing| existing != t);
    }

    pub fn toggle(&self, token: impl AsRef<str>) -> bool {
        let t = token.as_ref();
        let mut tokens = self.tokens.lock().expect("DOMTokenList mutex poisoned");
        if let Some(pos) = tokens.iter().position(|existing| existing == t) {
            tokens.remove(pos);
            false
        } else if !t.is_empty() {
            tokens.push(t.to_string());
            true
        } else {
            false
        }
    }

    pub fn contains(&self, token: impl AsRef<str>) -> bool {
        let t = token.as_ref();
        self.tokens
            .lock()
            .expect("DOMTokenList mutex poisoned")
            .iter()
            .any(|existing| existing == t)
    }

    pub fn length(&self) -> f64 {
        self.tokens
            .lock()
            .expect("DOMTokenList mutex poisoned")
            .len() as f64
    }
}

/// Typed `HTMLElement` DOM bridge.
#[derive(Debug, Clone)]
pub struct HTMLElement {
    pub tag_name: String,
    pub id: String,
    pub class_name: String,
    pub class_list: DOMTokenList,
    pub inner_html: String,
    pub text_content: String,
    pub style: CSSStyleDeclaration,
    pub dataset: serde_json::Value,
    pub is_connected: bool,
    pub width: f64,
    pub height: f64,
    pub client_width: f64,
    pub client_height: f64,
    pub offset_width: f64,
    pub offset_height: f64,
    pub scroll_top: f64,
    pub scroll_left: f64,
    pub children: Vec<HTMLElement>,
    attributes: Arc<Mutex<HashMap<String, String>>>,
}

impl Default for HTMLElement {
    fn default() -> Self {
        Self {
            tag_name: String::new(),
            id: String::new(),
            class_name: String::new(),
            class_list: DOMTokenList::default(),
            inner_html: String::new(),
            text_content: String::new(),
            style: CSSStyleDeclaration::default(),
            dataset: serde_json::Value::Object(serde_json::Map::new()),
            is_connected: false,
            width: 0.0,
            height: 0.0,
            client_width: 0.0,
            client_height: 0.0,
            offset_width: 0.0,
            offset_height: 0.0,
            scroll_top: 0.0,
            scroll_left: 0.0,
            children: Vec::new(),
            attributes: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

/// Conversion of a single JS-style `append` argument into a headless DOM node.
///
/// Implemented for elements, strings (wrapped in a `<span>` text holder) and
/// JSON values (rendered via [`js_as_string`]) so generated call sites can
/// pass whatever their TypeScript expression produced.
pub trait DomChild {
    /// Build the child node this argument represents.
    fn into_dom_child(self) -> HTMLElement;

    /// Convert into an optional child node (`None` is a no-op in [`HTMLElement::append`]).
    fn into_opt_dom_child(self) -> Option<HTMLElement>
    where
        Self: Sized,
    {
        Some(self.into_dom_child())
    }
}

impl<T: DomChild> DomChild for Option<T> {
    fn into_dom_child(self) -> HTMLElement {
        match self {
            Some(c) => c.into_dom_child(),
            None => HTMLElement::default(),
        }
    }

    fn into_opt_dom_child(self) -> Option<HTMLElement> {
        self.and_then(|c| c.into_opt_dom_child())
    }
}

impl DomChild for HTMLElement {
    fn into_dom_child(self) -> HTMLElement {
        self
    }
}

impl DomChild for &HTMLElement {
    fn into_dom_child(self) -> HTMLElement {
        self.clone()
    }
}

impl DomChild for String {
    fn into_dom_child(self) -> HTMLElement {
        let mut el = HTMLElement::new("span");
        el.text_content = self;
        el
    }
}

impl DomChild for &str {
    fn into_dom_child(self) -> HTMLElement {
        String::from(self).into_dom_child()
    }
}

impl DomChild for serde_json::Value {
    fn into_dom_child(self) -> HTMLElement {
        let mut el = HTMLElement::new("span");
        el.text_content = js_as_string(&self);
        el
    }
}

/// Conversion of a JS-style `replaceChildren(...)` argument list into headless
/// DOM nodes. Mirrors [`DomChild`] for the collection and single-node shapes
/// generated code emits (`Vec<Value>`, `Vec<HTMLElement>`, strings, nodes).
pub trait DomChildren {
    /// Build the replacement child list this argument represents.
    fn into_dom_children(self) -> Vec<HTMLElement>;
}

impl DomChildren for Vec<HTMLElement> {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        self
    }
}

impl DomChildren for Vec<serde_json::Value> {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        self.into_iter().map(|v| v.into_dom_child()).collect()
    }
}

impl DomChildren for Vec<String> {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        self.into_iter().map(|s| s.into_dom_child()).collect()
    }
}

impl DomChildren for HTMLElement {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        vec![self]
    }
}

impl DomChildren for &HTMLElement {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        vec![self.clone()]
    }
}

impl DomChildren for serde_json::Value {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        vec![self.into_dom_child()]
    }
}

impl DomChildren for String {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        vec![self.into_dom_child()]
    }
}

impl DomChildren for &str {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        vec![self.into_dom_child()]
    }
}

impl DomChildren for () {
    fn into_dom_children(self) -> Vec<HTMLElement> {
        Vec::new()
    }
}

impl HTMLElement {
    pub fn new(tag_name: impl Into<String>) -> Self {
        Self {
            tag_name: tag_name.into().to_ascii_uppercase(),
            ..Self::default()
        }
    }

    pub fn append_child(&mut self, child: HTMLElement) -> HTMLElement {
        self.children.push(child.clone());
        child
    }

    /// JS `element.append(node)`: single-node form of the variadic Web API —
    /// converts any [`DomChild`] argument (element, string, JSON value) into a
    /// child node. Variadic multi-node call sites should chain
    /// [`Self::append_child`] instead.
    pub fn append(&mut self, child: impl DomChild) {
        if let Some(node) = child.into_opt_dom_child() {
            self.children.push(node);
        }
    }

    /// JS `element.replaceChildren(nodes)`: clears existing children and
    /// installs the converted [`DomChildren`] list.
    pub fn replace_children(&mut self, children: impl DomChildren) {
        self.children.clear();
        self.children.extend(children.into_dom_children());
    }

    /// JS `element.scrollIntoView(options)`: visual scrolling is a no-op in
    /// the headless runtime; the options argument is accepted and ignored.
    pub fn scroll_into_view<O>(&self, _options: O) {}

    pub fn remove_child(&mut self, child: &HTMLElement) -> Option<HTMLElement> {
        let pos = self.children.iter().position(|c| {
            if !child.id.is_empty() {
                c.id == child.id
            } else {
                c.tag_name == child.tag_name && c.class_name == child.class_name
            }
        })?;
        Some(self.children.remove(pos))
    }

    pub fn remove(&self) {}

    pub fn set_attribute(&self, name: impl Into<String>, value: impl Into<String>) {
        self.attributes
            .lock()
            .expect("HTMLElement attributes mutex poisoned")
            .insert(name.into(), value.into());
    }

    pub fn get_attribute(&self, name: impl AsRef<str>) -> Option<String> {
        self.attributes
            .lock()
            .expect("HTMLElement attributes mutex poisoned")
            .get(name.as_ref())
            .cloned()
    }

    pub fn remove_attribute(&self, name: impl AsRef<str>) {
        self.attributes
            .lock()
            .expect("HTMLElement attributes mutex poisoned")
            .remove(name.as_ref());
    }

    pub fn get_bounding_client_rect(&self) -> DOMRect {
        DOMRect {
            x: 0.0,
            y: 0.0,
            width: self.client_width,
            height: self.client_height,
            top: 0.0,
            right: self.client_width,
            bottom: self.client_height,
            left: 0.0,
        }
    }

    pub fn get_context_webgl2(&self) -> Option<crate::gpu::WebGL2RenderingContext> {
        Some(crate::gpu::WebGL2RenderingContext::new(
            self.width,
            self.height,
        ))
    }

    pub fn get_context_webgpu(&self) -> Option<crate::webgpu::GPUCanvasContext> {
        Some(crate::webgpu::GPUCanvasContext::new(
            self.width,
            self.height,
        ))
    }

    pub fn get_context(&self, kind: String) -> Option<CanvasRenderingContext2D> {
        if kind == "2d" {
            Some(CanvasRenderingContext2D::default())
        } else {
            None
        }
    }

    pub fn add_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn focus(&self) {}
    pub fn blur(&self) {}
    pub fn click(&self) {}
    pub fn select(&self) {}

    pub fn contains(&self, other: &HTMLElement) -> bool {
        Arc::ptr_eq(&self.attributes, &other.attributes)
            || self.children.iter().any(|child| child.contains(other))
    }

    pub fn request_fullscreen(&self) -> JsPromiseStub {
        JsPromiseStub
    }

    pub fn query_selector(&self, _selector: impl AsRef<str>) -> Option<HTMLElement> {
        None
    }

    pub fn query_selector_all(&self, _selector: impl AsRef<str>) -> Vec<HTMLElement> {
        Vec::new()
    }

    pub fn clone_node(&self, deep: bool) -> HTMLElement {
        let mut cloned = self.clone();
        cloned.class_list = DOMTokenList {
            tokens: Arc::new(Mutex::new(
                self.class_list
                    .tokens
                    .lock()
                    .expect("DOMTokenList mutex poisoned")
                    .clone(),
            )),
        };
        cloned.attributes = Arc::new(Mutex::new(
            self.attributes
                .lock()
                .expect("HTMLElement attributes mutex poisoned")
                .clone(),
        ));
        if !deep {
            cloned.children.clear();
        }
        cloned
    }
}

/// Typed CSS `FontFace` bridge.
#[derive(Debug, Clone, Default)]
pub struct FontFace {
    pub family: String,
    pub source: String,
    pub status: String,
}

impl FontFace {
    pub fn new(family: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            family: family.into(),
            source: source.into(),
            status: "loaded".to_string(),
        }
    }

    pub fn load(&self) -> JsPromiseStub {
        JsPromiseStub
    }
}

/// Typed `document.fonts` (`FontFaceSet`) bridge.
#[derive(Debug, Clone)]
pub struct FontFaceSet {
    pub status: String,
    pub ready: JsPromiseStub,
    faces: Arc<Mutex<Vec<FontFace>>>,
}

impl Default for FontFaceSet {
    fn default() -> Self {
        Self {
            status: "loaded".to_string(),
            ready: JsPromiseStub,
            faces: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl FontFaceSet {
    pub fn load(&self, _font: impl AsRef<str>) -> JsPromiseStub {
        JsPromiseStub
    }

    pub fn check(&self, _font: impl AsRef<str>) -> bool {
        true
    }

    pub fn add(&self, face: FontFace) {
        self.faces
            .lock()
            .expect("FontFaceSet mutex poisoned")
            .push(face);
    }
}

/// Typed `document` DOM bridge.
#[derive(Debug, Clone)]
pub struct JsDocument {
    pub body: HTMLElement,
    pub head: HTMLElement,
    pub document_element: HTMLElement,
    pub visibility_state: String,
    pub hidden: bool,
    pub fullscreen_element: Option<HTMLElement>,
    pub fonts: FontFaceSet,
    pub title: String,
}

impl Default for JsDocument {
    fn default() -> Self {
        Self {
            body: HTMLElement::new("BODY"),
            head: HTMLElement::new("HEAD"),
            document_element: HTMLElement::new("HTML"),
            visibility_state: "visible".to_string(),
            hidden: false,
            fullscreen_element: None,
            fonts: FontFaceSet::default(),
            title: String::new(),
        }
    }
}

impl JsDocument {
    pub fn create_element(&self, tag: impl Into<String>) -> HTMLElement {
        HTMLElement::new(tag)
    }

    pub fn create_element_canvas(&self) -> HTMLCanvasElement {
        HTMLCanvasElement::default()
    }

    pub fn create_element_ns(&self, _ns: impl Into<String>, tag: impl Into<String>) -> HTMLElement {
        HTMLElement::new(tag)
    }

    pub fn get_element_by_id(&self, _id: impl AsRef<str>) -> Option<HTMLElement> {
        None
    }

    pub fn query_selector(&self, _selector: impl AsRef<str>) -> Option<HTMLElement> {
        None
    }

    pub fn query_selector_all(&self, _selector: impl AsRef<str>) -> Vec<HTMLElement> {
        Vec::new()
    }

    pub fn exit_fullscreen(&self) -> JsPromiseStub {
        JsPromiseStub
    }

    /// JS `document.execCommand(command)`: legacy editing API — always reports
    /// failure in the headless runtime.
    pub fn exec_command(&self, _command: impl AsRef<str>) -> bool {
        false
    }

    pub fn add_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}

    pub fn has_focus(&self) -> bool {
        true
    }
}

pub fn js_document() -> JsDocument {
    JsDocument::default()
}

/// Typed `import.meta` bridge seeded with Vite-compatible defaults and process env vars.
#[derive(Debug, Clone)]
pub struct JsImportMeta {
    pub url: String,
    pub env: HashMap<String, String>,
    pub hot: Option<serde_json::Value>,
}

impl Default for JsImportMeta {
    fn default() -> Self {
        let mut env = HashMap::new();
        env.insert("MODE".to_string(), "production".to_string());
        env.insert("PROD".to_string(), "true".to_string());
        env.insert("DEV".to_string(), "false".to_string());
        env.insert("BASE_URL".to_string(), "/".to_string());
        for (k, v) in std::env::vars() {
            env.insert(k, v);
        }
        Self {
            url: String::new(),
            env,
            hot: None,
        }
    }
}

pub fn js_import_meta() -> JsImportMeta {
    JsImportMeta::default()
}

/// Typed `EventTarget` bridge supporting live listener registration and dispatch.
#[derive(Clone, Default)]
pub struct JsEventTarget {
    listeners: Arc<Mutex<HashMap<String, Vec<SimpleListener>>>>,
}

impl PartialEq for JsEventTarget {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.listeners, &other.listeners)
    }
}

impl fmt::Debug for JsEventTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self
            .listeners
            .lock()
            .expect("JsEventTarget mutex poisoned")
            .values()
            .map(Vec::len)
            .sum::<usize>();
        f.debug_struct("JsEventTarget")
            .field("listener_count", &count)
            .finish()
    }
}

impl JsEventTarget {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_event_listener<F: Fn() + Send + Sync + 'static>(
        &self,
        event: impl AsRef<str>,
        cb: F,
    ) {
        self.listeners
            .lock()
            .expect("JsEventTarget mutex poisoned")
            .entry(event.as_ref().to_string())
            .or_default()
            .push(Arc::new(cb));
    }

    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}

    pub fn dispatch_event(&self, event: impl AsRef<str>) -> bool {
        let callbacks = self
            .listeners
            .lock()
            .expect("JsEventTarget mutex poisoned")
            .get(event.as_ref())
            .cloned()
            .unwrap_or_default();
        for cb in callbacks {
            cb();
        }
        true
    }
}

fn perf_start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Typed `MediaQueryList` bridge returned by `matchMedia(query)`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaQueryList {
    pub matches: bool,
    pub media: String,
}

impl MediaQueryList {
    pub fn add_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: impl AsRef<str>, _cb: F) {}
    pub fn add_listener<F>(&self, _cb: F) {}
    pub fn remove_listener<F>(&self, _cb: F) {}
}

/// Typed Web `Storage` bridge (`localStorage` / `sessionStorage`).
#[derive(Debug, Clone, Copy, Default)]
pub struct JsStorage {
    session: bool,
}

impl JsStorage {
    pub fn local() -> Self {
        Self { session: false }
    }

    pub fn session() -> Self {
        Self { session: true }
    }

    fn session_store() -> &'static Mutex<HashMap<String, String>> {
        static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        STORE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub fn get_item(&self, key: impl AsRef<str>) -> Option<String> {
        if self.session {
            Self::session_store()
                .lock()
                .expect("session storage mutex poisoned")
                .get(key.as_ref())
                .cloned()
        } else {
            crate::storage::get_item(key.as_ref())
        }
    }

    pub fn set_item(&self, key: impl AsRef<str>, value: impl AsRef<str>) {
        if self.session {
            Self::session_store()
                .lock()
                .expect("session storage mutex poisoned")
                .insert(key.as_ref().to_string(), value.as_ref().to_string());
        } else {
            crate::storage::set_item(key.as_ref(), value.as_ref());
        }
    }

    pub fn remove_item(&self, key: impl AsRef<str>) {
        if self.session {
            Self::session_store()
                .lock()
                .expect("session storage mutex poisoned")
                .remove(key.as_ref());
        } else {
            crate::storage::remove_item(key.as_ref());
        }
    }

    pub fn clear(&self) {
        if self.session {
            Self::session_store()
                .lock()
                .expect("session storage mutex poisoned")
                .clear();
        } else {
            crate::storage::clear();
        }
    }

    pub fn length(&self) -> f64 {
        if self.session {
            Self::session_store()
                .lock()
                .expect("session storage mutex poisoned")
                .len() as f64
        } else {
            crate::storage::length() as f64
        }
    }
}

/// Typed `window` bridge.
#[derive(Debug, Clone)]
pub struct JsWindow {
    pub device_pixel_ratio: f64,
    pub inner_width: f64,
    pub inner_height: f64,
    pub location: JsUrl,
    pub navigator: JsNavigator,
    pub document: JsDocument,
    pub local_storage: JsStorage,
    pub session_storage: JsStorage,
    pub fetch: serde_json::Value,
}

impl Default for JsWindow {
    fn default() -> Self {
        Self {
            device_pixel_ratio: 1.0,
            inner_width: 1100.0,
            inner_height: 760.0,
            location: JsUrl::parse("http://localhost/"),
            navigator: JsNavigator::default(),
            document: JsDocument::default(),
            local_storage: JsStorage::local(),
            session_storage: JsStorage::session(),
            fetch: serde_json::Value::Null,
        }
    }
}

impl JsWindow {
    pub fn set_interval<F: Fn() + Send + Sync + 'static>(&self, f: F, ms: f64) -> f64 {
        set_interval(f, ms) as f64
    }

    pub fn clear_interval(&self, id: f64) {
        clear_timer(id as u64);
    }

    pub fn set_timeout<F: FnOnce() + Send + 'static>(&self, f: F, ms: f64) -> f64 {
        set_timeout(f, ms) as f64
    }

    pub fn clear_timeout(&self, id: f64) {
        clear_timer(id as u64);
    }

    pub fn performance_now(&self) -> f64 {
        perf_start().elapsed().as_secs_f64() * 1000.0
    }

    pub fn match_media(&self, query: impl Into<String>) -> MediaQueryList {
        MediaQueryList {
            matches: false,
            media: query.into(),
        }
    }

    pub fn add_event_listener<F>(&self, _event: String, _cb: F) {}
    pub fn remove_event_listener<F>(&self, _event: String, _cb: F) {}
}

pub fn js_window() -> JsWindow {
    JsWindow::default()
}

/// Bridge for global `matchMedia(query)`.
pub fn match_media(query: impl Into<String>) -> MediaQueryList {
    MediaQueryList {
        matches: false,
        media: query.into(),
    }
}

/// Bridge for global `addEventListener(event, cb)`.
pub fn add_event_listener<F>(_event: impl Into<String>, _cb: F) {}

/// Bridge for global `removeEventListener(event, cb)`.
pub fn remove_event_listener<F>(_event: impl Into<String>, _cb: F) {}

/// Bridge for `requestAnimationFrame(cb)` returning a numeric handle.
pub fn request_animation_frame<F>(_cb: F) -> f64 {
    static RAF_ID: AtomicU64 = AtomicU64::new(1);
    RAF_ID.fetch_add(1, Ordering::Relaxed) as f64
}

/// Bridge for `cancelAnimationFrame(id)`.
pub fn cancel_animation_frame(_id: f64) {}

/// Return current epoch time in milliseconds (alias helper for `SystemTime`).
pub fn js_epoch_now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Typed `performance` global bridge (`performance.now()`, marks, measures, entries).
#[derive(Debug, Clone)]
pub struct JsPerformance {
    pub time_origin: f64,
}

impl Default for JsPerformance {
    fn default() -> Self {
        Self {
            time_origin: js_epoch_now_ms(),
        }
    }
}

impl JsPerformance {
    pub fn now(&self) -> f64 {
        perf_start().elapsed().as_secs_f64() * 1000.0
    }

    pub fn mark(&self, _name: impl Into<String>) {}

    pub fn measure(
        &self,
        _name: impl Into<String>,
        _start: impl Into<String>,
        _end: impl Into<String>,
    ) {
    }

    pub fn clear_marks(&self) {}
    pub fn clear_measures(&self) {}

    pub fn get_entries(&self) -> Vec<serde_json::Value> {
        Vec::new()
    }

    pub fn get_entries_by_type(&self, _entry_type: impl AsRef<str>) -> Vec<serde_json::Value> {
        Vec::new()
    }

    pub fn get_entries_by_name(&self, _name: impl AsRef<str>) -> Vec<serde_json::Value> {
        Vec::new()
    }
}

pub fn js_performance() -> JsPerformance {
    JsPerformance::default()
}

/// Typed `location` global bridge (`location.href`, `.search`, `.pathname`, `.assign()`, etc.).
#[derive(Debug, Clone)]
pub struct JsLocation {
    pub href: String,
    pub origin: String,
    pub protocol: String,
    pub host: String,
    pub hostname: String,
    pub port: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
}

impl Default for JsLocation {
    fn default() -> Self {
        Self {
            href: "http://localhost/".to_string(),
            origin: "http://localhost".to_string(),
            protocol: "http:".to_string(),
            host: "localhost".to_string(),
            hostname: "localhost".to_string(),
            port: String::new(),
            pathname: "/".to_string(),
            search: String::new(),
            hash: String::new(),
        }
    }
}

impl JsLocation {
    pub fn assign(&self, _url: impl Into<String>) {}
    pub fn replace(&self, _url: impl Into<String>) {}
    pub fn reload(&self) {}
}

pub fn js_location() -> JsLocation {
    JsLocation::default()
}

fn is_uri_component_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
        )
}

fn is_uri_unreserved(b: u8) -> bool {
    is_uri_component_unreserved(b)
        || matches!(
            b,
            b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#'
        )
}

fn percent_encode(s: &str, keep: fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Pure-Rust `encodeURIComponent(s)`.
pub fn js_encode_uri_component(s: &str) -> String {
    percent_encode(s, is_uri_component_unreserved)
}

/// Pure-Rust `decodeURIComponent(s)`.
pub fn js_decode_uri_component(s: &str) -> String {
    percent_decode(s)
}

/// Pure-Rust `encodeURI(s)`.
pub fn js_encode_uri(s: &str) -> String {
    percent_encode(s, is_uri_unreserved)
}

/// Pure-Rust `decodeURI(s)`.
pub fn js_decode_uri(s: &str) -> String {
    percent_decode(s)
}

/// Pure-Rust `btoa(s)` (standard base64 encoding).
pub fn js_btoa(s: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

/// Pure-Rust `atob(s)` (standard base64 decoding).
pub fn js_atob(s: &str) -> String {
    use base64::Engine as _;
    let cleaned: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// Bridge for `queueMicrotask(cb)` (executes callback immediately).
pub fn js_queue_microtask<F: FnOnce()>(cb: F) {
    cb();
}

/// Bridge for `getComputedStyle(el)`.
pub fn js_get_computed_style<T>(_el: &T) -> CSSStyleDeclaration {
    CSSStyleDeclaration::default()
}

/// Async helper for `await Promise.all(items)`.
pub async fn js_promise_all<T>(items: Vec<T>) -> Vec<T> {
    items
}

/// Async helper for `await Promise.allSettled(items)`.
pub async fn js_promise_all_settled<T: serde::Serialize>(items: Vec<T>) -> Vec<serde_json::Value> {
    items
        .into_iter()
        .map(|v| {
            let mut map = serde_json::Map::with_capacity(2);
            map.insert(
                "status".to_string(),
                serde_json::Value::String("fulfilled".to_string()),
            );
            map.insert(
                "value".to_string(),
                serde_json::to_value(v).unwrap_or(serde_json::Value::Null),
            );
            serde_json::Value::Object(map)
        })
        .collect()
}

/// Async helper for `await Promise.race(items)`.
pub async fn js_promise_race<T: Default>(items: Vec<T>) -> T {
    items.into_iter().next().unwrap_or_default()
}

fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;

    if exp == 0xff {
        if mant == 0 {
            return sign | 0x7c00;
        }
        return sign | 0x7e00 | ((mant >> 13) as u16);
    }

    let half_exp = exp - 127 + 15;
    if half_exp >= 31 {
        return sign | 0x7c00;
    }
    if half_exp <= 0 {
        if half_exp < -10 {
            return sign;
        }
        let mant_with_hidden = mant | 0x0080_0000;
        let shift = (14 - half_exp) as u32;
        let half_mant = mant_with_hidden >> shift;
        let rem = mant_with_hidden & ((1u32 << shift) - 1);
        let midway = 1u32 << (shift - 1);
        let round_up = rem > midway || (rem == midway && (half_mant & 1) != 0);
        return sign | (half_mant + u32::from(round_up)) as u16;
    }

    let half_mant = mant >> 13;
    let rem = mant & 0x1fff;
    let round_up = rem > 0x1000 || (rem == 0x1000 && (half_mant & 1) != 0);
    let rounded = ((half_exp as u32) << 10) + half_mant + u32::from(round_up);
    sign | (rounded as u16)
}

fn f16_bits_to_f32(half: u16) -> f32 {
    let sign = ((half & 0x8000) as u32) << 16;
    let exp = ((half >> 10) & 0x1f) as u32;
    let mant = (half & 0x03ff) as u32;

    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut e = -14i32;
            let mut m = mant;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            let f32_exp = ((e + 127) as u32) << 23;
            sign | f32_exp | (m << 13)
        }
    } else if exp == 0x1f {
        if mant == 0 {
            sign | 0x7f80_0000
        } else {
            sign | 0x7fc0_0000 | (mant << 13)
        }
    } else {
        let f32_exp = (exp + (127 - 15)) << 23;
        sign | f32_exp | (mant << 13)
    };

    f32::from_bits(bits)
}

/// Pure-Rust `THREE.DataUtils` bridge (IEEE 754 binary16 conversions).
#[derive(Clone, Debug, Default)]
pub struct ThreeDataUtils;

impl ThreeDataUtils {
    pub fn to_half_float(&self, val: f64) -> f64 {
        f32_to_f16_bits(val as f32) as f64
    }

    pub fn from_half_float(&self, val: f64) -> f64 {
        f16_bits_to_f32(val as i64 as u16) as f64
    }
}

/// Namespace marker for `import * as THREE from 'three'`.
#[derive(Clone, Debug, Default)]
pub struct ThreeNamespace {
    pub data_utils: ThreeDataUtils,
}

/// Returns a [`ThreeNamespace`] handle for namespace references to `three`.
pub fn js_three() -> ThreeNamespace {
    ThreeNamespace::default()
}

/// Stub bridge for `React.lazy(loader)`.
pub fn js_lazy<F>(_loader: F) -> serde_json::Value {
    serde_json::Value::Null
}

/// Stub bridge for CommonJS `require(module)`.
pub fn js_require(_module: impl Into<String>) -> serde_json::Value {
    serde_json::Value::Null
}

/// Stub bridge for `ReactDOM.createPortal(children, container)`.
pub fn create_portal<C, T>(children: C, _container: T) -> C {
    children
}

/// Stub bridge for `React.useSyncExternalStore(subscribe, getSnapshot)`.
pub fn use_sync_external_store<S, G, R>(_subscribe: S, get_snapshot: G) -> R
where
    G: FnOnce() -> R,
{
    get_snapshot()
}

/// Stub bridge for 3-arg `React.useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot)`.
pub fn use_sync_external_store_3<S, G, H, R>(
    _subscribe: S,
    get_snapshot: G,
    _get_server_snapshot: H,
) -> R
where
    G: FnOnce() -> R,
{
    get_snapshot()
}

/// Headless stub bridge for `createImageBitmap(source)`.
pub async fn create_image_bitmap<T>(_src: T) -> serde_json::Value {
    serde_json::Value::Null
}
