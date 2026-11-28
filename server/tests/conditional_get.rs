//! Conditional GET (FR-S19, DESIGN.md §16.1, T4.2): `ETag: "<incarnation>.<record_version>"` on
//! every 200 and `If-None-Match` → 304, through `build_router` with `oneshot`.

use agentguard::api::{AppState, build_router};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

const INC: u64 = 9;

struct Reply {
    status: StatusCode,
    etag: Option<String>,
    body: Vec<u8>,
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    if_none_match: &[&str],
    body: Option<String>,
) -> Reply {
    let mut req = Request::builder().method(method).uri(uri);
    for value in if_none_match {
        req = req.header(header::IF_NONE_MATCH, *value);
    }
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::from(body.unwrap_or_default())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let etag = resp
        .headers()
        .get(header::ETAG)
        .map(|v| v.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply { status, etag, body }
}

/// cust-1 at record version 1.
async fn seeded() -> Router {
    let app = build_router(AppState::new(Arc::new(ArcSwapStore::new(INC))));
    let body = json!({ "id": "cust-1", "fields": {
        "tier": { "kind": "scalar", "value": "gold" },
        "notes": { "kind": "log", "value": ["a"] }
    }});
    let r = send(&app, "POST", "/records", &[], Some(body.to_string())).await;
    assert_eq!(r.status, StatusCode::CREATED);
    app
}

#[tokio::test]
async fn every_200_carries_the_incarnation_and_record_version_etag() {
    let app = seeded().await;
    for uri in [
        "/records/cust-1",
        "/records/cust-1?fields=tier",
        "/records/cust-1?log_tail=0",
    ] {
        let r = send(&app, "GET", uri, &[], None).await;
        assert_eq!(r.status, StatusCode::OK, "{uri}");
        assert_eq!(r.etag.as_deref(), Some("\"9.1\""), "{uri}");
    }
}

#[tokio::test]
async fn exact_list_weak_and_star_matches_are_304_with_the_etag_and_no_body() {
    let app = seeded().await;
    let matching: &[&[&str]] = &[
        &["\"9.1\""],
        &["\"8.4\", \"9.1\""],
        &["W/\"9.1\""],
        &["*"],
        &["\"1.1\"", "\"9.1\""], // two If-None-Match headers
    ];
    for values in matching {
        let r = send(&app, "GET", "/records/cust-1", values, None).await;
        assert_eq!(r.status, StatusCode::NOT_MODIFIED, "{values:?}");
        assert_eq!(r.etag.as_deref(), Some("\"9.1\""), "{values:?}");
        assert!(r.body.is_empty(), "{values:?}");
    }
}

#[tokio::test]
async fn a_non_matching_etag_gets_the_full_200() {
    let app = seeded().await;
    for values in [&["\"9.2\""][..], &["\"8.1\""], &["9.1"], &[""]] {
        let r = send(&app, "GET", "/records/cust-1", values, None).await;
        assert_eq!(r.status, StatusCode::OK, "{values:?}");
        assert!(!r.body.is_empty(), "{values:?}");
    }
}

#[tokio::test]
async fn after_a_commit_the_old_etag_gets_a_200_with_the_new_etag() {
    let app = seeded().await;
    let commit = json!({ "agent_id": "a", "task_id": "a/1", "mode": "field", "incarnation": INC,
        "read_set": {}, "ops": [ { "op": "append", "field": "notes", "value": "b" } ] });
    let c = send(
        &app,
        "POST",
        "/records/cust-1/commit",
        &[],
        Some(commit.to_string()),
    )
    .await;
    assert_eq!(c.status, StatusCode::OK);
    let r = send(&app, "GET", "/records/cust-1", &["\"9.1\""], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.etag.as_deref(), Some("\"9.2\""));
    let again = send(&app, "GET", "/records/cust-1", &["\"9.2\""], None).await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn an_unknown_record_is_still_404_even_with_star() {
    let app = seeded().await;
    let r = send(&app, "GET", "/records/nobody", &["*"], None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.etag.is_none());
}
