//! Router (FR-R01, FR-R02, FR-R04, FR-R05, DESIGN.md §16.4, T4.4) in front of real node servers.
//! Each node runs on its own runtime and thread, so "killing" it drops every connection, as a
//! process exit would.

use agentguard::api::{AppState, build_router};
use agentguard::ring::Ring;
use agentguard::router::{Policy, RouterState, build_router as build_proxy};
use agentguard::store::arcswap::ArcSwapStore;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

struct Node {
    url: String,
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Node {
    fn start(addr: SocketAddr) -> Node {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let listener = rt.block_on(tokio::net::TcpListener::bind(addr)).unwrap();
            ready_tx.send(listener.local_addr().unwrap()).unwrap();
            let app = build_router(AppState::new(Arc::new(ArcSwapStore::new(1))).with_admin(true));
            rt.spawn(async move { axum::serve(listener, app).await.unwrap() });
            let _ = stop_rx.recv();
            rt.shutdown_background(); // every task, every connection: gone
        });
        let bound = ready_rx.recv().unwrap();
        Node {
            url: format!("http://{bound}"),
            stop: Some(stop_tx),
            thread: Some(thread),
        }
    }

    fn addr(&self) -> SocketAddr {
        self.url.trim_start_matches("http://").parse().unwrap()
    }

    fn kill(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
            self.thread.take().unwrap().join().unwrap();
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.kill();
    }
}

fn cluster(n: usize) -> Vec<Node> {
    (0..n)
        .map(|_| Node::start("127.0.0.1:0".parse().unwrap()))
        .collect()
}

fn proxy(nodes: &[Node], policy: Policy, health_ms: u64) -> (Router, RouterState) {
    let urls: Vec<String> = nodes.iter().map(|n| n.url.clone()).collect();
    let state = RouterState::new(urls, 128, policy).unwrap();
    state.spawn_health_checks(Duration::from_millis(health_ms));
    (build_proxy(state.clone()), state)
}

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
    let retry = resp
        .headers()
        .get(header::RETRY_AFTER)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        retry,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn create(id: &str) -> Value {
    json!({ "id": id, "fields": { "tier": { "kind": "scalar", "value": "gold" } } })
}

fn set_tier(incarnation: u64, version: u64, value: &str) -> Value {
    json!({ "agent_id": "t", "task_id": "t/1", "mode": "field", "incarnation": incarnation,
            "read_set": { "tier": version }, "ops": [ { "op": "set", "field": "tier", "expected_version": version, "value": value } ] })
}

async fn direct_status(url: &str, path: &str) -> u16 {
    reqwest::get(format!("{url}{path}"))
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// create → get → commit → get, the way an agent would; Err names the first step that failed.
async fn scripted(app: &Router, id: &str) -> Result<(), String> {
    let (s, _, created) = send(app, "POST", "/records", Some(create(id))).await;
    if s != StatusCode::CREATED {
        return Err(format!("create {s}"));
    }
    let (s, _, view) = send(app, "GET", &format!("/records/{id}"), None).await;
    if s != StatusCode::OK {
        return Err(format!("get {s}"));
    }
    let inc = view["incarnation"].as_u64().unwrap();
    if inc != created["incarnation"].as_u64().unwrap() {
        return Err("get answered by another node (incarnation differs)".into());
    }
    let (s, _, _) = send(
        app,
        "POST",
        &format!("/records/{id}/commit"),
        Some(set_tier(inc, 1, "platinum")),
    )
    .await;
    if s != StatusCode::OK {
        return Err(format!("commit {s}"));
    }
    let (s, _, view) = send(app, "GET", &format!("/records/{id}"), None).await;
    if s != StatusCode::OK
        || view["record_version"] != 2
        || view["fields"]["tier"]["value"] != "platinum"
    {
        return Err(format!("read-back {s} {view}"));
    }
    Ok(())
}

#[tokio::test]
async fn every_request_lands_on_the_owner_node() {
    let nodes = cluster(3);
    let (app, _) = proxy(&nodes, Policy::Hash, 500);
    let urls: Vec<String> = nodes.iter().map(|n| n.url.clone()).collect();
    let ring = Ring::new(&urls, 128);
    for i in 1..=12 {
        let id = format!("cust-{i}");
        scripted(&app, &id).await.unwrap();
        let owner = ring.owner(&id);
        for (n, node) in nodes.iter().enumerate() {
            let expected = if n == owner { 200 } else { 404 };
            assert_eq!(
                direct_status(&node.url, &format!("/records/{id}")).await,
                expected,
                "{id} on node {n}"
            );
        }
    }
    // An ETag and a 304 pass through unchanged.
    let tag = reqwest::get(format!(
        "{}/records/cust-1",
        nodes[ring.owner("cust-1")].url
    ))
    .await
    .unwrap()
    .headers()[header::ETAG]
        .to_str()
        .unwrap()
        .to_string();
    let resp = app
        .clone()
        .oneshot(
            Request::get("/records/cust-1")
                .header(header::IF_NONE_MATCH, &tag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers()[header::ETAG].to_str().unwrap(), tag);
}

#[tokio::test]
async fn round_robin_breaks_the_scripted_sequence_and_hash_does_not() {
    let nodes = cluster(3);
    let (rr, _) = proxy(&nodes, Policy::RoundRobin, 500);
    let failure = scripted(&rr, "cust-rr").await;
    assert!(failure.is_err(), "round-robin must fail the sequence");
    println!("EVIDENCE router policy=round-robin scripted_sequence={failure:?}");
    let (hash, _) = proxy(&nodes, Policy::Hash, 500);
    for i in 0..5 {
        scripted(&hash, &format!("cust-h{i}")).await.unwrap();
    }
    println!("EVIDENCE router policy=hash scripted_sequence=Ok x5");
}

#[tokio::test]
async fn a_dead_owner_gives_503_within_2s_while_other_keys_work_and_it_serves_again_after_restart()
{
    let mut nodes = cluster(3);
    let (app, state) = proxy(&nodes, Policy::Hash, 100);
    let urls: Vec<String> = nodes.iter().map(|n| n.url.clone()).collect();
    let ring = Ring::new(&urls, 128);
    let ids: Vec<String> = (0..30).map(|i| format!("cust-{i}")).collect();
    for id in &ids {
        assert_eq!(
            send(&app, "POST", "/records", Some(create(id))).await.0,
            StatusCode::CREATED
        );
    }
    let victim = ring.owner("cust-0");
    let theirs = ids
        .iter()
        .find(|id| ring.owner(id) == victim)
        .unwrap()
        .clone();
    let other = ids
        .iter()
        .find(|id| ring.owner(id) != victim)
        .unwrap()
        .clone();
    let addr = nodes[victim].addr();

    nodes[victim].kill();
    let killed = Instant::now();
    let (status, retry, body) = loop {
        let r = send(&app, "GET", &format!("/records/{theirs}"), None).await;
        if r.0 == StatusCode::SERVICE_UNAVAILABLE || killed.elapsed() > Duration::from_secs(5) {
            break r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let took = killed.elapsed();
    println!(
        "EVIDENCE router owner_killed 503_after_ms={} body={body}",
        took.as_millis()
    );
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "node_unavailable");
    assert_eq!(retry.as_deref(), Some("1"));
    assert!(took <= Duration::from_secs(2), "{took:?}");
    assert_eq!(
        send(&app, "GET", &format!("/records/{other}"), None)
            .await
            .0,
        StatusCode::OK
    );

    // A write for the dead owner's key is refused, never sent to another node (FR-R02).
    assert_eq!(
        send(&app, "POST", "/records", Some(create(&theirs)))
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    for (n, node) in nodes.iter().enumerate() {
        if n != victim {
            assert_eq!(
                direct_status(&node.url, &format!("/records/{theirs}")).await,
                404,
                "copy on node {n}"
            );
        }
    }

    // Restart on the same address (in memory here: the WAL replay is shown by scripts/cluster.sh).
    nodes[victim] = Node::start(addr);
    let restarted = Instant::now();
    loop {
        let (s, _, _) = send(&app, "POST", "/records", Some(create(&theirs))).await;
        if s == StatusCode::CREATED {
            break;
        }
        assert!(restarted.elapsed() < Duration::from_secs(3), "still {s}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let stats = state.stats();
    println!(
        "EVIDENCE router after_restart_ms={} unavailable_total={}",
        restarted.elapsed().as_millis(),
        stats["unavailable_total"]
    );
    assert!(stats["unavailable_total"].as_u64().unwrap() >= 2);
}

#[tokio::test]
async fn stats_count_requests_per_node_and_reset_fans_out() {
    let nodes = cluster(3);
    let (app, _) = proxy(&nodes, Policy::Hash, 500);
    for i in 0..9 {
        send(&app, "POST", "/records", Some(create(&format!("cust-{i}")))).await;
    }
    let (status, _, stats) = send(&app, "GET", "/router/stats", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stats["policy"], "hash");
    let per_node: Vec<u64> = stats["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["requests"].as_u64().unwrap())
        .collect();
    assert_eq!(per_node.iter().sum::<u64>(), 9);
    assert!(
        stats["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["healthy"] == true)
    );
    assert_eq!(
        send(&app, "POST", "/admin/reset", None).await.0,
        StatusCode::NO_CONTENT
    );
    for node in &nodes {
        let records = reqwest::get(format!("{}/stats", node.url))
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["records"]
            .clone();
        assert_eq!(records, 0);
    }
    assert_eq!(send(&app, "GET", "/health", None).await.0, StatusCode::OK);
    assert_eq!(
        send(&app, "GET", "/nowhere", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, "POST", "/records", Some(json!({ "fields": {} })))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
