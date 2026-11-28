//! HTTP layer (`DESIGN.md §3`): routes, the body limit, and the one place that
//! maps errors to status codes and the `§3.7` JSON bodies. No validation rules
//! live here — they are in `apply.rs`.

use crate::apply::validate_create;
use crate::etag;
use crate::model::{
    CommitRequest, CommitResponse, CreateRecordRequest, CreateRecordResponse, Field, FieldView,
    LeaseRequest, LeaseResponse, RecordView, StatsResponse, Value,
};
use crate::ratelimit::{Decision, RateLimiter};
use crate::store::Store;
use crate::wal::writer::AckReceiver;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tower_http::trace::TraceLayer;
use tracing::Span;
use tracing::field::Empty;

mod error;
pub use error::{ApiError, AppJson};

/// NFR-SEC-03: bodies above this are refused while buffering, before parsing.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
pub const DEFAULT_LOG_TAIL: usize = 20;
pub const MAX_LOG_TAIL: usize = 1000;
/// Longest lease a client may ask for (ADR-024).
pub const MAX_LEASE_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// Shared by every handler. Cloning it clones `Arc`s only.
#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn Store>,
    /// `POST /admin/reset` answers only when this is on (`--enable-admin`, NFR-SEC-02).
    pub admin_enabled: bool,
    /// Per-agent commit rate limit (T4.3); `None` = off, the default.
    pub limiter: Option<Arc<RateLimiter>>,
}

impl AppState {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self {
            store,
            admin_enabled: false,
            limiter: None,
        }
    }

    pub fn with_rate_limit(mut self, limiter: Option<Arc<RateLimiter>>) -> Self {
        self.limiter = limiter;
        self
    }

    pub fn with_admin(mut self, enabled: bool) -> Self {
        self.admin_enabled = enabled;
        self
    }
}

pub fn build_router(state: AppState) -> Router {
    // One span per request (NFR-OBS-01): request id, method, path; handlers add
    // the record id and mode; the response adds the outcome (status code).
    let next_id = Arc::new(AtomicU64::new(1));
    let request_spans = TraceLayer::new_for_http()
        .make_span_with(move |req: &Request<Body>| {
            let request_id = next_id.fetch_add(1, Ordering::Relaxed);
            tracing::info_span!(
                "request",
                request_id,
                method = %req.method(),
                path = %req.uri().path(),
                record_id = Empty,
                mode = Empty,
                outcome = Empty,
            )
        })
        .on_response(|resp: &Response, _latency: Duration, span: &Span| {
            span.record("outcome", resp.status().as_u16());
        });
    Router::new()
        .route("/health", get(health))
        .route("/records", post(create_record))
        .route("/records/{id}", get(get_record))
        .route("/records/{id}/commit", post(commit))
        .route("/records/{id}/lease", post(acquire_lease))
        .route("/records/{id}/lease/{lease_id}", delete(release_lease))
        .route("/stats", get(stats))
        .route("/admin/reset", post(admin_reset))
        .fallback(unknown_route)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(request_spans)
        .with_state(state)
}

async fn health() -> &'static str {
    "ok"
}

async fn create_record(
    State(st): State<AppState>,
    AppJson(req): AppJson<CreateRecordRequest>,
) -> Result<(StatusCode, Json<CreateRecordResponse>), ApiError> {
    let incarnation = st.store.incarnation();
    let fields = validate_create(&req).map_err(|r| ApiError::from_store(r.into(), incarnation))?;
    let created = st
        .store
        .create(&req.id, fields)
        .map_err(|e| ApiError::from_store(e, incarnation))?;
    wait_durable(created.durable).await?;
    let body = CreateRecordResponse {
        id: req.id,
        record_version: created.snapshot.record_version,
        incarnation,
    };
    Ok((StatusCode::CREATED, Json(body)))
}

#[derive(Deserialize)]
struct GetParams {
    /// Comma-separated field names; all fields when absent.
    fields: Option<String>,
    log_tail: Option<usize>,
}

/// `GET /records/{id}`: one snapshot; `ETag` on every 200, `If-None-Match` → 304 (§16.1).
async fn get_record(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    params: Result<Query<GetParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    Span::current().record("record_id", id.as_str());
    let Query(params) = params.map_err(|r| ApiError::BadRequest(r.body_text()))?;
    let log_tail = params.log_tail.unwrap_or(DEFAULT_LOG_TAIL);
    if log_tail > MAX_LOG_TAIL {
        return Err(ApiError::BadRequest(format!(
            "log_tail is {log_tail}; the maximum is {MAX_LOG_TAIL}"
        )));
    }
    // One snapshot for the whole response: never a mix of two commits (FR-S02).
    let snapshot = st
        .store
        .get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("record {id:?} not found")))?;
    let incarnation = st.store.incarnation();
    let tag = etag::etag(incarnation, snapshot.record_version);
    let sent = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok());
    if etag::if_none_match(sent, &tag) {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response());
    }
    let wanted: Option<BTreeSet<&str>> = params.fields.as_deref().map(|list| {
        list.split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect()
    });
    let fields = snapshot
        .fields
        .iter()
        .filter(|(name, _)| wanted.as_ref().is_none_or(|w| w.contains(name.as_str())))
        .map(|(name, field)| (name.clone(), field_view(field, log_tail)))
        .collect();
    let view = RecordView {
        id,
        record_version: snapshot.record_version,
        incarnation,
        fields,
    };
    Ok(([(header::ETAG, tag)], Json(view)).into_response())
}

fn field_view(field: &Field, log_tail: usize) -> FieldView {
    let (value, length) = match &field.value {
        Value::Scalar(v) => (v.clone(), None),
        Value::Log(items) => {
            let tail = items.skip(items.len().saturating_sub(log_tail));
            (tail.into_iter().collect(), Some(items.len() as u64))
        }
    };
    FieldView {
        kind: field.value.kind(),
        value,
        length,
        version: field.version,
        updated_by: field.updated_by.to_string(),
    }
}

async fn commit(
    State(st): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<CommitRequest>,
) -> Result<Json<CommitResponse>, ApiError> {
    let span = Span::current();
    span.record("record_id", id.as_str());
    span.record("mode", req.mode.as_str());
    // After parsing (the key is the body's agent_id), before anything is applied (§16.3).
    if let Some(limiter) = &st.limiter
        && let Decision::Limited { retry_after_ms } = limiter.check(&req.agent_id)
    {
        return Err(ApiError::RateLimited { retry_after_ms });
    }
    let incarnation = st.store.incarnation();
    let done = st
        .store
        .commit(&id, &req)
        .map_err(|e| ApiError::from_store(e, incarnation))?;
    wait_durable(done.durable).await?;
    Ok(Json(CommitResponse {
        committed: true,
        record_version: done.snapshot.record_version,
        incarnation,
        field_versions: done.field_versions,
        stale: done.stale,
    }))
}

/// `fsync` mode: answer only once the change is durable. If the log fails first,
/// the change is visible but not on disk — its outcome is unknown (ADR-020).
async fn wait_durable(durable: Option<AckReceiver>) -> Result<(), ApiError> {
    let Some(ack) = durable else { return Ok(()) };
    match ack.await {
        Ok(Ok(())) => Ok(()),
        _ => Err(ApiError::StorageUnavailable(
            "the commit log failed before this change was durable; its outcome is unknown \
             and the node refuses commits until restart"
                .into(),
        )),
    }
}

async fn acquire_lease(
    State(st): State<AppState>,
    Path(id): Path<String>,
    AppJson(req): AppJson<LeaseRequest>,
) -> Result<Json<LeaseResponse>, ApiError> {
    if req.agent_id.is_empty() {
        return Err(ApiError::BadRequest("agent_id must not be empty".into()));
    }
    if !(1..=MAX_LEASE_TTL_MS).contains(&req.ttl_ms) {
        return Err(ApiError::BadRequest(format!(
            "ttl_ms is {}; it must be 1..={MAX_LEASE_TTL_MS}",
            req.ttl_ms
        )));
    }
    let incarnation = st.store.incarnation();
    let grant = st
        .store
        .acquire_lease(&id, &req.agent_id, Duration::from_millis(req.ttl_ms))
        .map_err(|e| ApiError::from_store(e, incarnation))?;
    // Wall clock for display only; expiry itself uses the monotonic clock.
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    Ok(Json(LeaseResponse {
        lease_id: grant.lease_id,
        expires_at_ms: now_ms + req.ttl_ms,
    }))
}

async fn release_lease(
    State(st): State<AppState>,
    Path((id, lease_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let incarnation = st.store.incarnation();
    st.store
        .release_lease(&id, &lease_id)
        .map_err(|e| ApiError::from_store(e, incarnation))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stats(State(st): State<AppState>) -> Json<StatsResponse> {
    let mut stats = st.store.stats();
    stats.rate_limited_total = st.limiter.as_ref().map_or(0, |l| l.limited_total());
    Json(stats)
}

/// Clears records, leases and counters and starts a new incarnation (FR-S14, ADR-021).
/// Without `--enable-admin` it looks exactly like an unknown route.
async fn admin_reset(State(st): State<AppState>) -> Result<StatusCode, ApiError> {
    if !st.admin_enabled {
        return Err(ApiError::NotFound("no such route".into()));
    }
    st.store.reset();
    if let Some(limiter) = &st.limiter {
        limiter.reset();
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn unknown_route() -> ApiError {
    ApiError::NotFound("no such route".into())
}
