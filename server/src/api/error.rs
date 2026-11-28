//! The one place that maps errors to status codes and the `§3.7` JSON bodies, plus the JSON
//! extractor whose rejections become those errors.

use super::MAX_BODY_BYTES;
use crate::apply::Rejection;
use crate::model::{ConflictResponse, ErrorBody, ErrorCode, LockedBody, RateLimitedBody};
use crate::store::StoreError;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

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
    RateLimited {
        retry_after_ms: u64,
    },
}

impl ApiError {
    /// `incarnation` goes into the 409 body so clients know which one is current.
    pub(super) fn from_store(e: StoreError, incarnation: u64) -> Self {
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
            Self::RateLimited { retry_after_ms } => {
                let body = RateLimitedBody {
                    error: ErrorCode::RateLimited,
                    message: format!("commit rate limit reached; retry in {retry_after_ms} ms"),
                    retry_after_ms,
                };
                // Retry-After is in whole seconds, rounded up, at least 1 (§3.7).
                let seconds = retry_after_ms.div_ceil(1000).max(1).to_string();
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    [(header::RETRY_AFTER, seconds)],
                    Json(body),
                )
                    .into_response();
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
