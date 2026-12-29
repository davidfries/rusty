use std::collections::HashMap;
use std::future::Future;
use std::sync::OnceLock;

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
#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub status: u16,
    pub ok: bool,
    pub url: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl FetchResponse {
    pub fn text(&self) -> &str {
        &self.body
    }

    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).context("failed to deserialize response body as JSON")
    }
}

/// Perform an HTTP GET request using the shared async `reqwest` client.
pub async fn fetch(url: &str) -> Result<FetchResponse> {
    fetch_with(url, FetchOptions::default()).await
}

/// Perform an HTTP request with custom method, headers, and optional body.
pub async fn fetch_with(url: &str, options: FetchOptions) -> Result<FetchResponse> {
    let method = Method::from_bytes(options.method.trim().to_ascii_uppercase().as_bytes())
        .with_context(|| format!("invalid HTTP method: {}", options.method))?;

    let mut req = client().request(method, url);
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
