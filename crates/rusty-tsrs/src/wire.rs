//! Thin transport helpers over `tsrs_api::Session`'s in-process `Handler` boundary.
//!
//! `tsrs_api` speaks JSON-encoded parameter structs from TypeScript 7's native API (`tsc/internal/api`).
//! In-process calls with `binary_responses = false` never touch sockets, MessagePack, or Node: they are
//! ordinary Rust method calls that exchange JSON values through `Session::handle_request`.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tsrs_api::{Handler, Response, Session};

/// Issue one JSON request to the in-process session and decode its JSON response.
pub(crate) fn call_json(session: &Session, method: &str, params: &Value) -> Result<Value> {
    let bytes = serde_json::to_vec(params).context("serialize tsrs request params")?;
    let response = session
        .handle_request(method, &bytes)
        .with_context(|| format!("tsrs request {method} failed"))?;
    match response {
        Response::Json(text) => serde_json::from_str(&text)
            .with_context(|| format!("decode JSON response for tsrs {method}")),
        Response::Binary(data) => bail!(
            "tsrs method {method} returned {} binary bytes; expected JSON (was binary_responses enabled?)",
            data.len()
        ),
    }
}

/// One item of a `batchRequests` response.
#[derive(Debug)]
pub(crate) struct BatchItemResult {
    pub result: Result<Value, String>,
}

/// Run requests through tsrs's `batchRequests` handler, following continuation tokens if paginated.
///
/// Per-item API errors (e.g. a type-property probe that panics inside Go-compatible type kind checks)
/// are reported in `BatchItemResult::result` rather than failing the whole batch.
pub(crate) fn batch_json(session: &Session, requests: &[Value]) -> Result<Vec<BatchItemResult>> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(requests.len());
    let mut params = json!({
        "requests": requests,
        // Default tsrs page limit is 300 MB; keep pages moderate for predictable memory use.
        "maxResponseBytesPerPage": 32 * 1024 * 1024,
    });

    loop {
        let page = call_json(session, "batchRequests", &params)?;
        let responses = page
            .get("responses")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("batchRequests response missing `responses` array: {page}"))?;
        for item in responses {
            let method = item
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("<unknown>");
            let error = item
                .get("error")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let result = match error {
                Some(msg) => Err(format!("{method}: {msg}")),
                None => Ok(item.get("result").cloned().unwrap_or(Value::Null)),
            };
            out.push(BatchItemResult { result });
        }
        match page
            .get("continuationToken")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            Some(token) => {
                params = json!({
                    "continuationToken": token,
                    "maxResponseBytesPerPage": 32 * 1024 * 1024,
                });
            }
            None => break,
        }
    }
    Ok(out)
}

/// Convert a response node handle (`"<index>.<kind>.#<sourceFileID>.<path>"`) to the request node handle
/// form (`"<index>.#<sourceFileID>"`) that `location` parameters accept.
///
/// Passing a raw response handle to `getTypeAtLocation` fails because `parse_node_handle` expects `#`
/// immediately after the first `.`.
pub(crate) fn to_request_node_handle(handle: &str) -> Option<String> {
    let (index, _) = handle.split_once('.')?;
    if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hash_pos = handle.find('#')?;
    let after_hash = &handle[hash_pos + 1..];
    let digits = after_hash.split('.').next()?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id_end = hash_pos + 1 + digits.len();
    Some(format!("{}.{}", index, &handle[hash_pos..id_end]))
}

/// Extract the source file path suffix from a response node handle.
pub(crate) fn file_path_from_node_handle(handle: &str) -> Option<&str> {
    let hash_pos = handle.find('#')?;
    let after_hash = &handle[hash_pos + 1..];
    let dot = after_hash.find('.')?;
    Some(&after_hash[dot + 1..])
}

/// Best-effort declaration file names for a full symbol response (prefers original-case `fileName`
/// from a file-owned symbol reference, then falls back to declaration node handles).
pub(crate) fn declaration_files_of_symbol(symbol: &Value) -> Vec<String> {
    let mut files = Vec::new();
    if let Some(name) = symbol
        .pointer("/reference/file/fileName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        files.push(name.to_string());
    }
    if let Some(decls) = symbol.get("declarations").and_then(Value::as_array) {
        for decl in decls {
            if let Some(path) = decl.as_str().and_then(file_path_from_node_handle) {
                // Node-handle paths use tsrs canonical (lowercased) paths; only add if not already covered
                // by an original-case path from the same file.
                let lower = path.to_ascii_lowercase();
                if !files
                    .iter()
                    .any(|existing| existing.to_ascii_lowercase() == lower)
                {
                    files.push(path.to_string());
                }
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_node_handle_round_trip() {
        let full = "68.266.#438./tmp/MyProject/src/types.ts";
        assert_eq!(to_request_node_handle(full).as_deref(), Some("68.#438"));
        assert_eq!(
            to_request_node_handle("68.#438").as_deref(),
            Some("68.#438")
        );
        assert_eq!(
            file_path_from_node_handle(full),
            Some("/tmp/MyProject/src/types.ts")
        );
    }
}
