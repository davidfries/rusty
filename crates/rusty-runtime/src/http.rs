use std::collections::HashMap;
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result};
use reqwest::Method;
use serde::de::DeserializeOwned;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to initialize rusty-runtime tokio runtime")
    })
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

/// Spawn an async task onto the runtime's lazily initialized multi-threaded Tokio runtime.
pub fn spawn_async<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(future)
}

/// Options accepted by [`fetch_with`].
#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub method: String,
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        }
    }
}

/// Response returned by [`fetch`] and [`fetch_with`].
#[derive(Debug, Clone, Default)]
pub struct FetchResponse {
    pub status: u16,
    pub ok: bool,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// Web `Response` alias matching [`FetchResponse`].
pub type Response = FetchResponse;

impl FetchResponse {
    pub fn new(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            ok: true,
            url: String::new(),
            headers: HashMap::new(),
            body: body.into(),
        }
    }

    pub fn text(&self) -> &str {
        &self.body
    }

    pub fn array_buffer(&self) -> Vec<u8> {
        self.body.as_bytes().to_vec()
    }

    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).context("failed to deserialize response body as JSON")
    }

    /// JS `response.blob()`: wraps the body bytes in a [`crate::js_web::Blob`],
    /// carrying the `content-type` header when present.
    pub fn blob(&self) -> crate::js_web::Blob {
        let mime = self
            .headers
            .get("content-type")
            .cloned()
            .unwrap_or_default();
        crate::js_web::Blob::from_bytes(self.array_buffer(), mime)
    }
}

/// Perform an HTTP GET request using the shared async `reqwest` client.
pub async fn fetch(url: &str) -> Result<FetchResponse> {
    fetch_with(url, FetchOptions::default()).await
}

/// Perform an HTTP request with custom method, headers, and optional body.
pub async fn fetch_with(url: &str, options: FetchOptions) -> Result<FetchResponse> {
    fetch_inner(url, options, None).await
}

/// Perform an HTTP request with custom options and a per-request timeout in milliseconds.
pub async fn fetch_with_timeout(
    url: &str,
    options: FetchOptions,
    timeout_ms: u64,
) -> Result<FetchResponse> {
    fetch_inner(url, options, Some(Duration::from_millis(timeout_ms))).await
}

async fn fetch_inner(
    url: &str,
    options: FetchOptions,
    timeout: Option<Duration>,
) -> Result<FetchResponse> {
    let method = Method::from_bytes(options.method.trim().to_ascii_uppercase().as_bytes())
        .with_context(|| format!("invalid HTTP method: {}", options.method))?;

    let mut req = client().request(method, url);
    if let Some(dur) = timeout {
        req = req.timeout(dur);
    }
    for (name, value) in options.headers {
        req = req.header(&name, &value);
    }
    if let Some(body) = options.body {
        req = req.body(body);
    }

    let resp = req
        .send()
        .await
        .with_context(|| format!("HTTP request failed for {url}"))?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let mut headers = HashMap::new();
    for (name, value) in resp.headers() {
        if let Ok(val) = value.to_str() {
            headers.insert(name.as_str().to_string(), val.to_string());
        }
    }
    let body = resp
        .text()
        .await
        .with_context(|| format!("failed to read response body from {url}"))?;

    Ok(FetchResponse {
        status: status.as_u16(),
        ok: status.is_success(),
        url: final_url,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct SamplePayload {
        count: u32,
        label: String,
    }

    #[test]
    fn fetch_options_defaults_to_get_with_empty_headers_and_body() {
        let opts = FetchOptions::default();
        assert_eq!(opts.method, "GET");
        assert!(opts.headers.is_empty());
        assert!(opts.body.is_none());
    }

    #[test]
    fn fetch_response_text_and_json_parse_and_report_errors() {
        let resp = FetchResponse {
            status: 200,
            ok: true,
            url: "https://example.invalid/data".to_string(),
            headers: HashMap::new(),
            body: r#"{"count":42,"label":"rusty"}"#.to_string(),
        };
        assert_eq!(resp.text(), r#"{"count":42,"label":"rusty"}"#);
        let parsed: SamplePayload = resp.json().expect("valid JSON should deserialize");
        assert_eq!(
            parsed,
            SamplePayload {
                count: 42,
                label: "rusty".to_string(),
            }
        );

        let bad = FetchResponse {
            body: "not-json".to_string(),
            ..resp
        };
        assert!(bad.json::<SamplePayload>().is_err());
    }

    #[test]
    fn spawn_async_executes_future_and_fetch_with_timeout_rejects_bad_method() {
        let value = runtime().block_on(async {
            let handle = spawn_async(async { 21 * 2 });
            handle.await.expect("spawned task should succeed")
        });
        assert_eq!(value, 42);

        let err = runtime()
            .block_on(fetch_with_timeout(
                "http://127.0.0.1:1/",
                FetchOptions {
                    method: "BAD METHOD".to_string(),
                    ..Default::default()
                },
                50,
            ))
            .expect_err("invalid method should fail before network I/O");
        assert!(err.to_string().contains("invalid HTTP method"));
    }
}
