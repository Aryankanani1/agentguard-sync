//! Rate limiter (FR-S20, DESIGN.md §16.3, T4.3) through `build_router` with `oneshot`, and the
//! concurrency bound on real threads.

use agentguard::api::{AppState, build_router};
use agentguard::ratelimit::{Decision, RateLimiter};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const INC: u64 = 9;

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app
        .clone()
        .oneshot(
            req.body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get(header::RETRY_AFTER)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        retry_after,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn commit(agent: &str, n: u32) -> Value {
    commit_at(agent, n, INC)
}

fn commit_at(agent: &str, n: u32, incarnation: u64) -> Value {
    json!({ "agent_id": agent, "task_id": format!("{agent}/{n}"), "mode": "field", "incarnation": incarnation,
            "read_set": {}, "ops": [ { "op": "append", "field": "notes", "value": format!("{agent}-{n}") } ] })
}

async fn limited_app(rps: u32, burst: u32) -> Router {
    let state = AppState::new(Arc::new(ArcSwapStore::new(INC)))
        .with_rate_limit(Some(Arc::new(RateLimiter::new(rps, burst).unwrap())));
    let app = build_router(state);
    let body = json!({ "id": "cust-1", "fields": { "notes": { "kind": "log", "value": [] } } });
    assert_eq!(
        send(&app, "POST", "/records", Some(body)).await.0,
        StatusCode::CREATED
    );
    app
}

#[tokio::test]
async fn over_the_burst_is_429_with_retry_after_and_other_agents_are_unaffected() {
    let app = limited_app(1, 2).await;
    for n in 0..2 {
        let (status, _, _) =
            send(&app, "POST", "/records/cust-1/commit", Some(commit("a", n))).await;
        assert_eq!(status, StatusCode::OK, "commit {n} is within the burst");
    }
    let (status, retry_after, body) =
        send(&app, "POST", "/records/cust-1/commit", Some(commit("a", 2))).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"], "rate_limited");
    assert!(body["message"].as_str().unwrap().contains("rate"));
    let ms = body["retry_after_ms"].as_u64().unwrap();
    assert!((1..=1000).contains(&ms), "one token at 1/s: {ms} ms");
    assert_eq!(
        retry_after.as_deref(),
        Some("1"),
        "seconds, rounded up, at least 1"
    );

    let (other, _, _) = send(&app, "POST", "/records/cust-1/commit", Some(commit("b", 0))).await;
    assert_eq!(other, StatusCode::OK, "agent b has its own bucket");

    let (_, _, stats) = send(&app, "GET", "/stats", None).await;
    assert_eq!(stats["rate_limited_total"], 1);
    assert_eq!(
        stats["commits_total"]["field"], 3,
        "the limited commit was not applied"
    );
}

#[tokio::test]
async fn the_limiter_is_off_by_default_and_stats_show_zero() {
    let app = build_router(AppState::new(Arc::new(ArcSwapStore::new(INC))));
    let body = json!({ "id": "cust-1", "fields": { "notes": { "kind": "log", "value": [] } } });
    send(&app, "POST", "/records", Some(body)).await;
    for n in 0..50 {
        assert_eq!(
            send(&app, "POST", "/records/cust-1/commit", Some(commit("a", n)))
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        send(&app, "GET", "/stats", None).await.2["rate_limited_total"],
        0
    );
}

#[tokio::test]
async fn admin_reset_refills_the_buckets_and_zeroes_the_counter() {
    let state = AppState::new(Arc::new(ArcSwapStore::new(INC)))
        .with_admin(true)
        .with_rate_limit(Some(Arc::new(RateLimiter::new(1, 1).unwrap())));
    let app = build_router(state);
    let body = json!({ "id": "cust-1", "fields": { "notes": { "kind": "log", "value": [] } } });
    send(&app, "POST", "/records", Some(body.clone())).await;
    send(&app, "POST", "/records/cust-1/commit", Some(commit("a", 0))).await;
    assert_eq!(
        send(&app, "POST", "/records/cust-1/commit", Some(commit("a", 1)))
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        send(&app, "POST", "/admin/reset", None).await.0,
        StatusCode::NO_CONTENT
    );
    // Reset starts a new incarnation (ADR-021): commit with the one the re-create returns.
    let incarnation = send(&app, "POST", "/records", Some(body)).await.2["incarnation"]
        .as_u64()
        .unwrap();
    assert_eq!(
        send(&app, "GET", "/stats", None).await.2["rate_limited_total"],
        0
    );
    assert_eq!(
        send(
            &app,
            "POST",
            "/records/cust-1/commit",
            Some(commit_at("a", 2, incarnation))
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[test]
fn sixteen_threads_on_one_agent_for_one_second_stay_within_burst_plus_rate() {
    let (rps, burst) = (100u32, 10u32);
    let limiter = Arc::new(RateLimiter::new(rps, burst).unwrap());
    let admitted = Arc::new(AtomicU64::new(0));
    let started = Instant::now();
    let deadline = started + Duration::from_secs(1);
    let threads: Vec<_> = (0..16)
        .map(|_| {
            let (limiter, admitted) = (Arc::clone(&limiter), Arc::clone(&admitted));
            std::thread::spawn(move || {
                while Instant::now() < deadline {
                    if limiter.check("agent-1") == Decision::Allowed {
                        admitted.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let elapsed = started.elapsed().as_secs_f64();
    let admitted = admitted.load(Ordering::Relaxed);
    let bound = burst as f64 + rps as f64 * elapsed + 1.0;
    println!(
        "EVIDENCE ratelimit threads=16 rps={rps} burst={burst} elapsed_s={elapsed:.3} admitted={admitted} bound={bound:.1} limited={}",
        limiter.limited_total()
    );
    assert!(
        (admitted as f64) <= bound,
        "admitted {admitted} > bound {bound:.1}"
    );
    assert!(
        admitted as f64 >= 0.5 * rps as f64,
        "the limiter must not starve the agent: {admitted}"
    );
}
