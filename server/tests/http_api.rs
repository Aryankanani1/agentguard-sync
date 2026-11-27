//! HTTP handler tests without a socket: `tower::ServiceExt::oneshot` on `build_router` (T1.4).
//! What they don't test: the real TCP listener — see the curl transcript in `evidence/T1.4.md`.

use agentguard::api::{AppState, build_router};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

const INC: u64 = 9;

fn app() -> Router {
    build_router(AppState::new(Arc::new(ArcSwapStore::new(INC))))
}

async fn send_raw(
    app: &Router,
    method: &str,
    uri: &str,
    content_type: Option<&str>,
    body: String,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(ct) = content_type {
        req = req.header(header::CONTENT_TYPE, ct);
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, value)
}

async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    match body {
        Some(b) => send_raw(app, method, uri, Some("application/json"), b.to_string()).await,
        None => send_raw(app, method, uri, None, String::new()).await,
    }
}

/// cust-1 at record version 1 with 25 notes.
async fn seeded() -> Router {
    let app = app();
    let notes: Vec<String> = (0..25).map(|i| format!("n{i}")).collect();
    let body = json!({ "id": "cust-1", "fields": {
        "name": { "kind": "scalar", "value": "Ada" },
        "tier": { "kind": "scalar", "value": "gold" },
        "balance": { "kind": "scalar", "value": 100 },
        "notes": { "kind": "log", "value": notes }
    }});
    let (status, _) = send(&app, "POST", "/records", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    app
}

fn commit_body(mode: &str, inc: u64, read_set: Value, ops: Value) -> Value {
    json!({ "agent_id": "email-0", "task_id": "email-0/3", "mode": mode, "incarnation": inc,
            "read_set": read_set, "ops": ops })
}

/// A non-409 error must be exactly `{ "error": code, "message": non-empty }` (FR-S18).
fn assert_error(resp: (StatusCode, Value), status: StatusCode, code: &str) {
    assert_eq!(resp.0, status, "body: {}", resp.1);
    assert_eq!(resp.1["error"], json!(code), "body: {}", resp.1);
    assert!(
        resp.1["message"].as_str().is_some_and(|m| !m.is_empty()),
        "body: {}",
        resp.1
    );
    assert_eq!(
        resp.1.as_object().map(|o| o.len()),
        Some(2),
        "body: {}",
        resp.1
    );
}

#[tokio::test]
async fn health_is_ok() {
    assert_eq!(
        send(&app(), "GET", "/health", None).await,
        (StatusCode::OK, json!("ok"))
    );
}

#[tokio::test]
async fn create_returns_201_with_version_1_and_incarnation() {
    let (status, body) = send(
        &app(),
        "POST",
        "/records",
        Some(json!({ "id": "c9", "fields": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        body,
        json!({ "id": "c9", "record_version": 1, "incarnation": INC })
    );
}

#[tokio::test]
async fn create_existing_id_is_409_already_exists() {
    let app = seeded().await;
    let resp = send(
        &app,
        "POST",
        "/records",
        Some(json!({ "id": "cust-1", "fields": {} })),
    )
    .await;
    assert_error(resp, StatusCode::CONFLICT, "already_exists");
}

#[tokio::test]
async fn get_returns_every_field_with_versions_and_the_last_20_notes() {
    let (status, body) = send(&seeded().await, "GET", "/records/cust-1", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (body["record_version"].clone(), body["incarnation"].clone()),
        (json!(1), json!(INC))
    );
    assert_eq!(
        body["fields"]["balance"],
        json!({ "kind": "scalar", "value": 100, "version": 1, "updated_by": "system" })
    );
    let notes = &body["fields"]["notes"];
    assert_eq!(
        (notes["kind"].clone(), notes["length"].clone()),
        (json!("log"), json!(25))
    );
    let expected: Vec<String> = (5..25).map(|i| format!("n{i}")).collect();
    assert_eq!(notes["value"], json!(expected));
}

#[tokio::test]
async fn get_unknown_record_is_404() {
    assert_error(
        send(&app(), "GET", "/records/nope", None).await,
        StatusCode::NOT_FOUND,
        "not_found",
    );
}

#[tokio::test]
async fn get_field_filter_returns_only_those_fields() {
    let (status, body) = send(
        &seeded().await,
        "GET",
        "/records/cust-1?fields=tier,balance",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&String> = body["fields"].as_object().unwrap().keys().collect();
    assert_eq!(names, vec!["balance", "tier"]);
}

#[tokio::test]
async fn get_log_tail_limits_the_log_but_keeps_its_length() {
    let app = seeded().await;
    let (_, body) = send(&app, "GET", "/records/cust-1?log_tail=3", None).await;
    assert_eq!(
        body["fields"]["notes"]["value"],
        json!(["n22", "n23", "n24"])
    );
    assert_eq!(body["fields"]["notes"]["length"], json!(25));
    assert_error(
        send(&app, "GET", "/records/cust-1?log_tail=1001", None).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
    assert_error(
        send(&app, "GET", "/records/cust-1?log_tail=abc", None).await,
        StatusCode::BAD_REQUEST,
        "bad_request",
    );
}

#[tokio::test]
async fn commit_succeeds_in_each_non_lease_mode() {
    let app = seeded().await;
    let set_tier =
        json!([{ "op": "set", "field": "tier", "expected_version": 1, "value": "platinum" }]);
    let (s1, b1) = send(
        &app,
        "POST",
        "/records/cust-1/commit",
        Some(commit_body("unchecked", INC, json!({}), set_tier.clone())),
    )
    .await;
    assert_eq!(s1, StatusCode::OK, "{b1}");
    assert_eq!(
        b1,
        json!({ "committed": true, "record_version": 2, "incarnation": INC, "field_versions": { "tier": 2 }, "stale": false })
    );

    let mut record = commit_body(
        "record",
        INC,
        json!({}),
        json!([{ "op": "append", "field": "notes", "value": "hi" }]),
    );
    record["expected_record_version"] = json!(2);
    let (s2, b2) = send(&app, "POST", "/records/cust-1/commit", Some(record)).await;
    assert_eq!(
        (
            s2,
            b2["record_version"].clone(),
            b2["field_versions"]["notes"].clone()
        ),
        (StatusCode::OK, json!(3), json!(2))
    );

    let field = commit_body(
        "field",
        INC,
        json!({ "tier": 2, "balance": 1 }),
        json!([{ "op": "set", "field": "last_email_draft", "expected_version": 0, "value": "Dear Ada" }]),
    );
    let (s3, b3) = send(&app, "POST", "/records/cust-1/commit", Some(field)).await;
    assert_eq!(
        (s3, b3["record_version"].clone(), b3["stale"].clone()),
        (StatusCode::OK, json!(4), json!(false))
    );
}

#[tokio::test]
async fn unchecked_commit_with_a_stale_read_set_is_flagged_stale() {
    let app = seeded().await;
    let body = commit_body(
        "unchecked",
        INC,
        json!({ "tier": 0 }),
        json!([{ "op": "append", "field": "notes", "value": "x" }]),
    );
    let (status, resp) = send(&app, "POST", "/records/cust-1/commit", Some(body)).await;
    assert_eq!(
        (status, resp["stale"].clone()),
        (StatusCode::OK, json!(true))
    );
}

#[tokio::test]
async fn conflict_409_body_has_every_fr_s08_field() {
    let app = seeded().await;
    let body = commit_body(
        "field",
        INC,
        json!({}),
        json!([{ "op": "set", "field": "tier", "expected_version": 0, "value": "x" }]),
    );
    let (status, resp) = send(&app, "POST", "/records/cust-1/commit", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        resp,
        json!({ "committed": false, "error": "version_conflict", "record_version": 1, "incarnation": INC,
        "conflicts": [{ "field": "tier", "expected_version": 0, "current_version": 1, "current_value": "gold", "updated_by": "system" }] })
    );
}

#[tokio::test]
async fn commit_from_another_incarnation_is_409_at_incarnation() {
    let app = seeded().await;
    let body = commit_body(
        "field",
        INC - 1,
        json!({ "tier": 1 }),
        json!([{ "op": "append", "field": "notes", "value": "x" }]),
    );
    let (status, resp) = send(&app, "POST", "/records/cust-1/commit", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        resp["conflicts"],
        json!([{ "field": "@incarnation", "expected_version": INC - 1, "current_version": INC }])
    );
}

#[tokio::test]
async fn bad_requests_are_400_bad_request() {
    let app = seeded().await;
    let url = "/records/cust-1/commit";
    let ops33: Vec<Value> = (0..33)
        .map(|i| json!({ "op": "append", "field": format!("l{i}"), "value": "x" }))
        .collect();
    let cases = vec![
        ("malformed JSON", send_raw(&app, "POST", url, Some("application/json"), "{not json".into()).await),
        ("no content type", send_raw(&app, "POST", url, None, commit_body("field", INC, json!({}), json!([])).to_string()).await),
        ("missing ops", send(&app, "POST", url, Some(json!({ "agent_id": "a", "task_id": "a/0", "mode": "field", "incarnation": INC }))).await),
        ("unknown mode", send(&app, "POST", url, Some(commit_body("optimistic", INC, json!({}), json!([])))).await),
        ("invalid field name", send(&app, "POST", url, Some(commit_body("field", INC, json!({}), json!([{ "op": "append", "field": "Notes", "value": "x" }])))).await),
        ("duplicate field", send(&app, "POST", url, Some(commit_body("unchecked", INC, json!({}), json!([
            { "op": "append", "field": "notes", "value": "x" }, { "op": "append", "field": "notes", "value": "y" }])))).await),
        ("33 ops", send(&app, "POST", url, Some(commit_body("unchecked", INC, json!({}), json!(ops33)))).await),
        ("record mode without expected_record_version", send(&app, "POST", url, Some(commit_body("record", INC, json!({}), json!([{ "op": "append", "field": "notes", "value": "x" }])))).await),
        ("invalid record id on create", send(&app, "POST", "/records", Some(json!({ "id": "a/b", "fields": {} }))).await),
        ("log value not an array on create", send(&app, "POST", "/records", Some(json!({ "id": "c2", "fields": { "notes": { "kind": "log", "value": "x" } } }))).await),
    ];
    for (name, resp) in cases {
        println!("case: {name}");
        assert_error(resp, StatusCode::BAD_REQUEST, "bad_request");
    }
}

#[tokio::test]
async fn kind_mismatch_is_400_kind_mismatch() {
    let app = seeded().await;
    let body = commit_body(
        "unchecked",
        INC,
        json!({}),
        json!([{ "op": "set", "field": "notes", "expected_version": 1, "value": "x" }]),
    );
    assert_error(
        send(&app, "POST", "/records/cust-1/commit", Some(body)).await,
        StatusCode::BAD_REQUEST,
        "kind_mismatch",
    );
}

#[tokio::test]
async fn unknown_record_and_unknown_route_are_404_not_found() {
    let app = seeded().await;
    let body = commit_body(
        "unchecked",
        INC,
        json!({}),
        json!([{ "op": "append", "field": "notes", "value": "x" }]),
    );
    assert_error(
        send(&app, "POST", "/records/nope/commit", Some(body)).await,
        StatusCode::NOT_FOUND,
        "not_found",
    );
    assert_error(
        send(&app, "GET", "/no/such/route", None).await,
        StatusCode::NOT_FOUND,
        "not_found",
    );
}

#[tokio::test]
async fn oversize_body_scalar_and_log_item_are_413_payload_too_large() {
    let app = seeded().await;
    let url = "/records/cust-1/commit";
    let huge = commit_body(
        "unchecked",
        INC,
        json!({}),
        json!([{ "op": "set", "field": "blob", "expected_version": 0, "value": "x".repeat(300 * 1024) }]),
    );
    assert_error(
        send(&app, "POST", url, Some(huge)).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );
    let scalar = commit_body(
        "unchecked",
        INC,
        json!({}),
        json!([{ "op": "set", "field": "blob", "expected_version": 0, "value": "x".repeat(17 * 1024) }]),
    );
    assert_error(
        send(&app, "POST", url, Some(scalar)).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );
    let item = commit_body(
        "unchecked",
        INC,
        json!({}),
        json!([{ "op": "append", "field": "notes", "value": "x".repeat(5 * 1024) }]),
    );
    assert_error(
        send(&app, "POST", url, Some(item)).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
    );
}

#[tokio::test]
async fn lease_mode_without_a_held_lease_is_423_lease_invalid() {
    // No lease was acquired, so "l-1" can't be valid (full lease tests: tests/leases.rs).
    let app = seeded().await;
    let mut body = commit_body(
        "lease",
        INC,
        json!({}),
        json!([{ "op": "append", "field": "notes", "value": "x" }]),
    );
    body["lease_id"] = json!("l-1");
    assert_error(
        send(&app, "POST", "/records/cust-1/commit", Some(body)).await,
        StatusCode::LOCKED,
        "lease_invalid",
    );
}
