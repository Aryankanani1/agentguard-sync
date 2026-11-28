//! `/stats` and `/admin/reset` over HTTP (T1.6: FR-S11, FR-S12, FR-S14, NFR-SEC-02).

use agentguard::api::{AppState, build_router};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

const INC: u64 = 4;

fn app(admin: bool) -> Router {
    build_router(AppState::new(Arc::new(ArcSwapStore::new(INC))).with_admin(admin))
}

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

async fn create(app: &Router) {
    let body = json!({ "id": "cust-1", "fields": {
        "tier": { "kind": "scalar", "value": "gold" }, "balance": { "kind": "scalar", "value": 100 } } });
    assert_eq!(
        send(app, "POST", "/records", Some(body)).await.0,
        StatusCode::CREATED
    );
}

async fn commit(app: &Router, mut body: Value) -> StatusCode {
    body["agent_id"] = json!(body.get("agent_id").cloned().unwrap_or(json!("a-0")));
    body["task_id"] = json!("a-0/0");
    if body.get("incarnation").is_none() {
        body["incarnation"] = json!(INC);
    }
    send(app, "POST", "/records/cust-1/commit", Some(body))
        .await
        .0
}

fn set(field: &str, expected: u64, value: Value) -> Value {
    json!([{ "op": "set", "field": field, "expected_version": expected, "value": value }])
}

#[tokio::test]
async fn stats_match_a_scripted_sequence_exactly() {
    let app = app(false);
    create(&app).await;
    // unchecked: 2 commits, the second with a stale read set
    assert_eq!(
        commit(
            &app,
            json!({ "mode": "unchecked", "ops": set("tier", 0, json!("silver")) })
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(commit(&app, json!({ "mode": "unchecked", "read_set": { "tier": 1 }, "ops": set("tier", 0, json!("gold")) })).await, StatusCode::OK);
    // record: 1 commit, 1 conflict (record version is 3 here)
    assert_eq!(commit(&app, json!({ "mode": "record", "expected_record_version": 3, "ops": set("tier", 0, json!("x")) })).await, StatusCode::OK);
    assert_eq!(commit(&app, json!({ "mode": "record", "expected_record_version": 1, "ops": set("tier", 0, json!("y")) })).await, StatusCode::CONFLICT);
    // field: 1 commit, 2 conflicts (one stale version, one other incarnation)
    assert_eq!(
        commit(
            &app,
            json!({ "mode": "field", "ops": set("balance", 1, json!(120)) })
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        commit(
            &app,
            json!({ "mode": "field", "ops": set("balance", 1, json!(130)) })
        )
        .await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        commit(
            &app,
            json!({ "mode": "field", "incarnation": INC + 1, "ops": set("balance", 2, json!(140)) })
        )
        .await,
        StatusCode::CONFLICT
    );
    // lease: 1 grant, 1 denial, 1 commit
    let (_, lease) = send(
        &app,
        "POST",
        "/records/cust-1/lease",
        Some(json!({ "agent_id": "a-0", "ttl_ms": 60000 })),
    )
    .await;
    let (denied, _) = send(
        &app,
        "POST",
        "/records/cust-1/lease",
        Some(json!({ "agent_id": "b-0", "ttl_ms": 60000 })),
    )
    .await;
    assert_eq!(denied, StatusCode::LOCKED);
    assert_eq!(commit(&app, json!({ "mode": "lease", "lease_id": lease["lease_id"], "ops": set("tier", 0, json!("z")) })).await, StatusCode::OK);

    let (status, stats) = send(&app, "GET", "/stats", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        stats,
        json!({
            "commits_total": { "unchecked": 2, "record": 1, "field": 1, "lease": 1 },
            "conflicts_total": { "record": 1, "field": 2 },
            "cas_retries_total": 0,
            "stale_commits_total": 1,
            "leases": { "granted": 1, "denied": 1, "expired": 0 },
            "records": 1,
            "wal_bytes": 0,
            "rate_limited_total": 0
        })
    );
}

#[tokio::test]
async fn admin_reset_is_404_without_the_flag() {
    let app = app(false);
    let (status, body) = send(&app, "POST", "/admin/reset", None).await;
    assert_eq!(
        (status, body["error"].clone()),
        (StatusCode::NOT_FOUND, json!("not_found"))
    );
}

#[tokio::test]
async fn admin_reset_clears_records_leases_counters_and_starts_a_new_incarnation() {
    let app = app(true);
    create(&app).await;
    assert_eq!(
        commit(
            &app,
            json!({ "mode": "unchecked", "ops": set("tier", 0, json!("silver")) })
        )
        .await,
        StatusCode::OK
    );
    send(
        &app,
        "POST",
        "/records/cust-1/lease",
        Some(json!({ "agent_id": "a-0", "ttl_ms": 60000 })),
    )
    .await;

    assert_eq!(
        send(&app, "POST", "/admin/reset", None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&app, "GET", "/records/cust-1", None).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, stats) = send(&app, "GET", "/stats", None).await;
    assert_eq!(
        stats["commits_total"],
        json!({ "unchecked": 0, "record": 0, "field": 0, "lease": 0 })
    );
    assert_eq!(
        (stats["records"].clone(), stats["leases"].clone()),
        (json!(0), json!({ "granted": 0, "denied": 0, "expired": 0 }))
    );
    let (_, created) = send(&app, "POST", "/records", Some(json!({ "id": "cust-1" }))).await;
    assert_eq!(created["incarnation"], json!(INC + 1));
}
