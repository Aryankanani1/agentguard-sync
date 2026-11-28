//! `agentguard-router` (FR-R01..FR-R05, DESIGN.md §16.4): a stateless consistent-hash router in
//! front of independent nodes. A record lives on exactly one node — its owner on the ring — and a
//! request for it goes there or nowhere: with the owner down the answer is 503, never another node,
//! because a second node accepting writes would create a second, diverging copy (FR-R04).

use crate::api::MAX_BODY_BYTES;
use crate::model::{ErrorBody, ErrorCode};
use crate::ring::Ring;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// Hysteresis of the health table (FR-R02).
const DOWN_AFTER: u32 = 3;
const UP_AFTER: u32 = 2;
const HEALTH_TIMEOUT: Duration = Duration::from_millis(200);
const FORWARD_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Policy {
    /// The owner on the ring (default).
    Hash,
    /// The next healthy node, ownership ignored: the negative control (FR-R04).
    RoundRobin,
}

impl Policy {
    pub fn as_str(self) -> &'static str {
        match self {
            Policy::Hash => "hash",
            Policy::RoundRobin => "round-robin",
        }
    }
}

struct Node {
    url: String,
    healthy: AtomicBool,
    fails: AtomicU32,
    oks: AtomicU32,
    requests: AtomicU64,
}

struct Inner {
    nodes: Vec<Node>,
    ring: Ring,
    policy: Policy,
    client: reqwest::Client,
    next: AtomicUsize,
    unavailable: AtomicU64,
}

/// Shared by every request and health task. All counters are `Relaxed` atomics: each is an
/// independent number, nothing else is published through them.
#[derive(Clone)]
pub struct RouterState(Arc<Inner>);

impl RouterState {
    pub fn new(urls: Vec<String>, vnodes: usize, policy: Policy) -> Result<Self, String> {
        if urls.is_empty() || vnodes == 0 {
            return Err("need at least one node and one vnode".into());
        }
        let client = reqwest::Client::builder()
            .timeout(FORWARD_TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        let ring = Ring::new(&urls, vnodes);
        let nodes = urls
            .into_iter()
            .map(|url| Node {
                url: url.trim_end_matches('/').to_string(),
                healthy: AtomicBool::new(true),
                fails: AtomicU32::new(0),
                oks: AtomicU32::new(0),
                requests: AtomicU64::new(0),
            })
            .collect();
        Ok(Self(Arc::new(Inner {
            nodes,
            ring,
            policy,
            client,
            next: AtomicUsize::new(0),
            unavailable: AtomicU64::new(0),
        })))
    }

    /// One task per node: `GET /health` every `interval` with a 200 ms timeout.
    pub fn spawn_health_checks(&self, interval: Duration) {
        for i in 0..self.0.nodes.len() {
            let state = self.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(interval);
                loop {
                    tick.tick().await;
                    let ok = state
                        .0
                        .client
                        .get(format!("{}/health", state.0.nodes[i].url))
                        .timeout(HEALTH_TIMEOUT)
                        .send()
                        .await
                        .is_ok_and(|r| r.status().is_success());
                    state.record(i, ok);
                }
            });
        }
    }

    /// Down after 3 consecutive failures, up after 2 consecutive successes.
    fn record(&self, i: usize, ok: bool) {
        let n = &self.0.nodes[i];
        if ok {
            n.fails.store(0, Ordering::Relaxed);
            if n.oks.fetch_add(1, Ordering::Relaxed) + 1 >= UP_AFTER {
                n.healthy.store(true, Ordering::Relaxed);
            }
        } else {
            n.oks.store(0, Ordering::Relaxed);
            if n.fails.fetch_add(1, Ordering::Relaxed) + 1 >= DOWN_AFTER {
                n.healthy.store(false, Ordering::Relaxed);
            }
        }
    }

    /// `GET /router/stats`.
    pub fn stats(&self) -> Value {
        let nodes: Vec<Value> = self
            .0
            .nodes
            .iter()
            .map(|n| {
                json!({ "url": n.url, "healthy": n.healthy.load(Ordering::Relaxed),
                        "requests": n.requests.load(Ordering::Relaxed) })
            })
            .collect();
        json!({ "policy": self.0.policy.as_str(), "nodes": nodes,
                "unavailable_total": self.0.unavailable.load(Ordering::Relaxed) })
    }

    /// The node for `key`, or `None` when it (hash) or every node (round-robin) is down.
    fn target(&self, key: &str) -> Option<usize> {
        let nodes = &self.0.nodes;
        match self.0.policy {
            Policy::Hash => {
                let owner = self.0.ring.owner(key);
                nodes[owner]
                    .healthy
                    .load(Ordering::Relaxed)
                    .then_some(owner)
            }
            Policy::RoundRobin => {
                let start = self.0.next.fetch_add(1, Ordering::Relaxed);
                (0..nodes.len())
                    .map(|k| (start + k) % nodes.len())
                    .find(|&i| nodes[i].healthy.load(Ordering::Relaxed))
            }
        }
    }

    fn unavailable(&self, key: &str) -> Response {
        self.0.unavailable.fetch_add(1, Ordering::Relaxed);
        let body = ErrorBody {
            error: ErrorCode::NodeUnavailable,
            message: format!("the node that owns {key:?} is unavailable; not sent anywhere"),
        };
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
            Json(body),
        )
            .into_response()
    }

    /// Sends method, path + query, body, `content-type` and `if-none-match` to the node; returns
    /// its status, body, `content-type`, `etag` and `retry-after` unchanged.
    async fn forward(
        &self,
        key: &str,
        method: Method,
        path: &str,
        headers: &HeaderMap,
        body: Bytes,
    ) -> Response {
        let Some(i) = self.target(key) else {
            return self.unavailable(key);
        };
        let node = &self.0.nodes[i];
        node.requests.fetch_add(1, Ordering::Relaxed);
        let mut req = self
            .0
            .client
            .request(method, format!("{}{path}", node.url))
            .body(body);
        for name in [header::CONTENT_TYPE, header::IF_NONE_MATCH] {
            if let Some(value) = headers.get(&name) {
                req = req.header(name, value.clone());
            }
        }
        let resp = match req.send().await {
            Ok(resp) => resp,
            // Refused: nothing reached the node, so a client may retry the 503 safely.
            Err(e) if e.is_connect() => {
                self.record(i, false);
                return self.unavailable(key);
            }
            Err(e) => {
                self.record(i, false);
                return upstream_error(&node.url, &e.to_string());
            }
        };
        let status = resp.status();
        let mut out = HeaderMap::new();
        for name in [header::CONTENT_TYPE, header::ETAG, header::RETRY_AFTER] {
            if let Some(value) = resp.headers().get(&name) {
                out.insert(name, value.clone());
            }
        }
        match resp.bytes().await {
            Ok(bytes) => (status, out, bytes).into_response(),
            Err(e) => {
                self.record(i, false);
                upstream_error(&node.url, &e.to_string())
            }
        }
    }
}

/// The request may or may not have been applied: 502, which clients must not retry blindly.
fn upstream_error(url: &str, why: &str) -> Response {
    error(
        StatusCode::BAD_GATEWAY,
        ErrorCode::UpstreamError,
        format!("{url}: {why}; the request may or may not have been applied"),
    )
}

fn error(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorBody {
            error: code,
            message: message.into(),
        }),
    )
        .into_response()
}

fn body_error(rejection: BytesRejection) -> Response {
    if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
        error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::PayloadTooLarge,
            format!("request body is larger than {MAX_BODY_BYTES} bytes"),
        )
    } else {
        error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            rejection.body_text(),
        )
    }
}

pub fn build_router(state: RouterState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/router/stats",
            get(|State(st): State<RouterState>| async move { Json(st.stats()) }),
        )
        .route("/admin/reset", post(reset))
        .route("/records", post(create))
        .route("/records/{id}", any(by_id))
        .route("/records/{id}/{*rest}", any(by_id))
        .fallback(|| async {
            error(
                StatusCode::NOT_FOUND,
                ErrorCode::NotFound,
                "no such route on the router",
            )
        })
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

/// `POST /records`: the owner is known only from the body's `id`.
async fn create(
    State(st): State<RouterState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(rejection) => return body_error(rejection),
    };
    let id = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("id")?.as_str().map(str::to_owned));
    match id {
        Some(id) => {
            st.forward(&id, Method::POST, "/records", &headers, body)
                .await
        }
        None => error(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequest,
            "the body must be JSON with a string \"id\": the router routes by it",
        ),
    }
}

/// `/records/{id}` and every sub-path: to the owner of `id`.
async fn by_id(
    State(st): State<RouterState>,
    Path(params): Path<Vec<(String, String)>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(rejection) => return body_error(rejection),
    };
    let id = params
        .into_iter()
        .find(|(k, _)| k == "id")
        .map(|(_, v)| v)
        .unwrap_or_default();
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    st.forward(&id, method, path, &headers, body).await
}

/// `POST /admin/reset` to every node; 204 only if every node answered 204.
async fn reset(State(st): State<RouterState>) -> Response {
    let mut failed = Vec::new();
    for node in &st.0.nodes {
        match st
            .0
            .client
            .post(format!("{}/admin/reset", node.url))
            .send()
            .await
        {
            Ok(r) if r.status() == StatusCode::NO_CONTENT => {}
            Ok(r) => failed.push(format!("{} answered {}", node.url, r.status())),
            Err(e) => failed.push(format!("{}: {e}", node.url)),
        }
    }
    if failed.is_empty() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        error(
            StatusCode::BAD_GATEWAY,
            ErrorCode::UpstreamError,
            format!("reset failed: {}", failed.join("; ")),
        )
    }
}
