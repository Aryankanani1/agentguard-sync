//! HTTP layer (`DESIGN.md §3`): routes, the body limit, and the one place that
//! maps errors to status codes and the `§3.7` JSON bodies. No validation rules
//! live here — they are in `apply.rs`.

use crate::apply::{Rejection, validate_create};
use crate::etag;
use crate::model::{
    CommitRequest, CommitResponse, ConflictResponse, CreateRecordRequest, CreateRecordResponse,
    ErrorBody, ErrorCode, Field, FieldView, LeaseRequest, LeaseResponse, LockedBody, RecordView,
    StatsResponse, Value,
};
use crate::store::{Store, StoreError};
use crate::wal::writer::AckReceiver;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, FromRequest, Path, Query, Request, State};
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
}

impl AppState {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self {
            store,
            admin_enabled: false,
        }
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
    Json(st.store.stats())
}

/// Clears records, leases and counters and starts a new incarnation (FR-S14, ADR-021).
/// Without `--enable-admin` it looks exactly like an unknown route.
async fn admin_reset(State(st): State<AppState>) -> Result<StatusCode, ApiError> {
    if !st.admin_enabled {
        return Err(ApiError::NotFound("no such route".into()));
    }
    st.store.reset();
    Ok(StatusCode::NO_CONTENT)
}

async fn unknown_route() -> ApiError {
    ApiError::NotFound("no such route".into())
}

/// `Json` whose rejections become `§3.7` errors: 413 when the body is over
/// the limit, 400 for anything else (bad JSON, wrong content type, missing field).
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(r) if r.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::PayloadTooLarge(format!(
                    "request body is larger than {MAX_BODY_BYTES} bytes"
                )))
            }
            Err(r) => Err(ApiError::BadRequest(r.body_text())),
        }
    }
}

/// Every error the API can return (`DESIGN.md §3.7`).
#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    KindMismatch(String),
    NotFound(String),
    AlreadyExists(String),
    Conflict(ConflictResponse),
    PayloadTooLarge(String),
    Locked {
        held_by: String,
        retry_after_ms: u64,
        message: String,
    },
    LeaseInvalid(String),
    StorageUnavailable(String),
}

impl ApiError {
    /// `incarnation` goes into the 409 body so clients know which one is current.
    fn from_store(e: StoreError, incarnation: u64) -> Self {
        match e {
            StoreError::NotFound(_) => Self::NotFound(e.to_string()),
            StoreError::AlreadyExists(_) => Self::AlreadyExists(e.to_string()),
            StoreError::Rejected(Rejection::Conflict {
                record_version,
                conflicts,
            }) => Self::Conflict(ConflictResponse {
                committed: false,
                error: ErrorCode::VersionConflict,
                record_version,
                incarnation,
                conflicts,
            }),
            StoreError::Rejected(Rejection::BadRequest(m)) => Self::BadRequest(m),
            StoreError::Rejected(Rejection::KindMismatch(m)) => Self::KindMismatch(m),
            StoreError::Rejected(Rejection::PayloadTooLarge(m)) => Self::PayloadTooLarge(m),
            StoreError::Locked {
                ref held_by,
                retry_after,
            } => Self::Locked {
                held_by: held_by.clone(),
                // Round up so a client that waits this long finds the lease expired.
                retry_after_ms: retry_after.as_nanos().div_ceil(1_000_000).max(1) as u64,
                message: e.to_string(),
            },
            StoreError::LeaseInvalid(m) => Self::LeaseInvalid(m),
            StoreError::LeaseNotFound(m) => Self::NotFound(m),
            StoreError::StorageUnavailable(m) => Self::StorageUnavailable(m),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error, message) = match self {
            Self::Conflict(body) => return (StatusCode::CONFLICT, Json(body)).into_response(),
            Self::Locked {
                held_by,
                retry_after_ms,
                message,
            } => {
                let body = LockedBody {
                    error: ErrorCode::Locked,
                    message,
                    held_by,
                    retry_after_ms,
                };
                return (StatusCode::LOCKED, Json(body)).into_response();
            }
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, ErrorCode::BadRequest, m),
            Self::KindMismatch(m) => (StatusCode::BAD_REQUEST, ErrorCode::KindMismatch, m),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, ErrorCode::NotFound, m),
            Self::AlreadyExists(m) => (StatusCode::CONFLICT, ErrorCode::AlreadyExists, m),
            Self::PayloadTooLarge(m) => {
                (StatusCode::PAYLOAD_TOO_LARGE, ErrorCode::PayloadTooLarge, m)
            }
            Self::LeaseInvalid(m) => (StatusCode::LOCKED, ErrorCode::LeaseInvalid, m),
            Self::StorageUnavailable(m) => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::StorageUnavailable,
                m,
            ),
        };
        (status, Json(ErrorBody { error, message })).into_response()
    }
}
