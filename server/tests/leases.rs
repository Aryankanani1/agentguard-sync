//! Lease endpoints and `lease`-mode commits over HTTP (T1.5, FR-S10), via `oneshot`.

use agentguard::api::{AppState, build_router};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const INC: u64 = 5;

async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn seeded() -> Router {
    let app = build_router(AppState::new(Arc::new(ArcSwapStore::new(INC))));
    let body =
        json!({ "id": "cust-1", "fields": { "balance": { "kind": "scalar", "value": 100 } } });
    assert_eq!(
        send(&app, "POST", "/records", Some(body)).await.0,
        StatusCode::CREATED
    );
    app
}

async fn acquire(app: &Router, agent: &str, ttl_ms: u64) -> (StatusCode, Value) {
    send(
        app,
        "POST",
        "/records/cust-1/lease",
        Some(json!({ "agent_id": agent, "ttl_ms": ttl_ms })),
    )
    .await
}

fn lease_commit(agent: &str, lease_id: Value) -> Value {
    json!({ "agent_id": agent, "task_id": format!("{agent}/0"), "mode": "lease", "incarnation": INC,
            "lease_id": lease_id, "ops": [{ "op": "set", "field": "balance", "expected_version": 0, "value": 120 }] })
}

#[tokio::test]
async fn acquire_returns_lease_id_and_expiry() {
    let (status, body) = acquire(&seeded().await, "billing-1", 120_000).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["lease_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("l-"))
    );
    assert!(body["expires_at_ms"].as_u64().is_some_and(|ms| ms > 0));
}

#[tokio::test]
async fn second_acquirer_gets_423_locked_with_holder_and_wait() {
    let app = seeded().await;
    acquire(&app, "email-0", 120_000).await;
    let (status, body) = acquire(&app, "billing-1", 120_000).await;
    assert_eq!(status, StatusCode::LOCKED);
    assert_eq!(
        (body["error"].clone(), body["held_by"].clone()),
        (json!("locked"), json!("email-0"))
    );
    assert!(
        body["retry_after_ms"]
            .as_u64()
            .is_some_and(|ms| ms > 0 && ms <= 120_000)
    );
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[tokio::test]
async fn release_is_204_and_a_wrong_id_is_404() {
    let app = seeded().await;
    let (_, lease) = acquire(&app, "email-0", 120_000).await;
    let id = lease["lease_id"].as_str().unwrap();
    assert_eq!(
        send(&app, "DELETE", "/records/cust-1/lease/l-wrong", None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, "DELETE", &format!("/records/cust-1/lease/{id}"), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(acquire(&app, "billing-1", 120_000).await.0, StatusCode::OK);
}

#[tokio::test]
async fn expired_lease_can_be_taken_over() {
    let app = seeded().await;
    acquire(&app, "email-0", 50).await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(acquire(&app, "billing-1", 120_000).await.0, StatusCode::OK);
}

#[tokio::test]
async fn lease_commit_with_a_valid_lease_is_200() {
    let app = seeded().await;
    let (_, lease) = acquire(&app, "billing-1", 120_000).await;
    let (status, body) = send(
        &app,
        "POST",
        "/records/cust-1/commit",
        Some(lease_commit("billing-1", lease["lease_id"].clone())),
    )
    .await;
    assert_eq!(
        (status, body["record_version"].clone()),
        (StatusCode::OK, json!(2)),
        "{body}"
    );
}

#[tokio::test]
async fn lease_commit_with_missing_foreign_or_expired_lease_is_423_lease_invalid() {
    let app = seeded().await;
    let url = "/records/cust-1/commit";
    let (status, body) = send(
        &app,
        "POST",
        url,
        Some(lease_commit("billing-1", json!("l-nolease"))),
    )
    .await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::LOCKED, json!("lease_invalid")),
        "missing"
    );

    let (_, lease) = acquire(&app, "email-0", 50).await;
    let (status, body) = send(
        &app,
        "POST",
        url,
        Some(lease_commit("billing-1", lease["lease_id"].clone())),
    )
    .await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::LOCKED, json!("lease_invalid")),
        "foreign"
    );

    tokio::time::sleep(Duration::from_millis(80)).await;
    let (status, body) = send(
        &app,
        "POST",
        url,
        Some(lease_commit("email-0", lease["lease_id"].clone())),
    )
    .await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::LOCKED, json!("lease_invalid")),
        "expired"
    );
}

#[tokio::test]
async fn lease_on_unknown_record_is_404_and_zero_ttl_is_400() {
    let app = seeded().await;
    let (status, _) = send(
        &app,
        "POST",
        "/records/nope/lease",
        Some(json!({ "agent_id": "a", "ttl_ms": 1000 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = acquire(&app, "a", 0).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::BAD_REQUEST, json!("bad_request"))
    );
}
