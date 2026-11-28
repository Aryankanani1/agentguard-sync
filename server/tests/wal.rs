//! Commit-log durability (T1.7: FR-S13, NFR-REL-01..05, ADR-020/021/022).
//! Fast tests run with `make test`. The `#[ignore]` ones start the real server
//! binary, `kill -9` it under load and restart it; `scripts/crash_test.sh`
//! runs them in release mode.

use agentguard::api::{AppState, build_router};
use agentguard::model::{CommitRequest, Field, Mode, Op, Value};
use agentguard::stats::Stats;
use agentguard::store::Store;
use agentguard::store::arcswap::ArcSwapStore;
use agentguard::store::mutex::MutexStore;
use agentguard::wal::replay::{replay_file, replay_lines};
use agentguard::wal::writer::{LogFile, LogMode, WalHandle, WalWriter};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

// ---- in-memory and failing log files -------------------------------------------

#[derive(Clone, Default)]
struct MemFile {
    buf: Arc<Mutex<Vec<u8>>>,
    fail: Arc<AtomicBool>,
}

impl Write for MemFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(io::Error::other("disk full (injected)"));
        }
        self.buf.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl LogFile for MemFile {
    fn sync(&mut self) -> io::Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(io::Error::other("disk full (injected)"));
        }
        Ok(())
    }
    fn truncate(&mut self) -> io::Result<()> {
        self.buf.lock().unwrap().clear();
        Ok(())
    }
}

fn scalar(v: Json) -> Field {
    Field {
        value: Value::Scalar(v),
        version: 1,
        updated_by: "system".into(),
    }
}

fn req(agent: &str, mode: Mode, ops: Vec<Op>) -> CommitRequest {
    CommitRequest {
        agent_id: agent.into(),
        task_id: format!("{agent}/0"),
        mode,
        incarnation: 1,
        expected_record_version: None,
        lease_id: None,
        read_set: BTreeMap::new(),
        ops,
    }
}

type MakeStore = fn(WalHandle, Arc<Stats>) -> Box<dyn Store>;

#[test]
fn replay_rebuilds_the_same_snapshots_the_store_has() {
    replay_matches("arcswap", |wal, stats| {
        Box::new(ArcSwapStore::with_wal(1, vec![], wal, stats))
    });
    replay_matches("mutex", |wal, stats| {
        Box::new(MutexStore::with_wal(1, vec![], wal, stats))
    });
}

fn replay_matches(name: &str, make: MakeStore) {
    let file = MemFile::default();
    let stats = Arc::new(Stats::default());
    let writer = WalWriter::spawn(
        Box::new(file.clone()),
        LogMode::Fsync,
        Arc::clone(&stats),
        vec![],
    )
    .unwrap();
    let store = make(writer.handle(), Arc::clone(&stats));
    let wait = |d: Option<agentguard::wal::writer::AckReceiver>| {
        d.unwrap().blocking_recv().unwrap().unwrap()
    };

    let mut f = imbl::OrdMap::new();
    f.insert("tier".to_string(), scalar(json!("gold")));
    f.insert(
        "notes".to_string(),
        Field {
            value: Value::Log(imbl::vector!["n0".to_string()]),
            version: 1,
            updated_by: "system".into(),
        },
    );
    wait(store.create("c1", f).unwrap().durable);
    wait(store.create("c2", imbl::OrdMap::new()).unwrap().durable);
    for i in 0..20u64 {
        let ops = vec![
            Op::Set {
                field: "tier".into(),
                expected_version: 0,
                value: json!(format!("t{i}")),
            },
            Op::Append {
                field: "notes".into(),
                value: format!("n{}", i + 1),
            },
        ];
        wait(
            store
                .commit("c1", &req("billing-1", Mode::Unchecked, ops))
                .unwrap()
                .durable,
        );
        let ops = vec![Op::Append {
            field: "log".into(),
            value: format!("x{i}"),
        }];
        wait(
            store
                .commit("c2", &req("notes-4", Mode::Field, ops))
                .unwrap()
                .durable,
        );
    }
    writer.shutdown();

    let bytes = file.buf.lock().unwrap().clone();
    assert_eq!(
        stats.view(Default::default(), 0).wal_bytes,
        bytes.len() as u64
    );
    let text = String::from_utf8(bytes).unwrap();
    let replayed = replay_lines(text.lines().map(str::to_string));
    assert!(replayed.warnings.is_empty(), "{:?}", replayed.warnings);
    assert_eq!(replayed.records.len(), 2);
    for (id, snapshot) in &replayed.records {
        assert_eq!(*snapshot, *store.get(id).unwrap(), "{name} record {id}");
    }
    println!(
        "EVIDENCE replay_identical {name}: records=2 lines={} c1_version={}",
        replayed.lines, replayed.records[0].1.record_version
    );
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Json>,
) -> (StatusCode, Json) {
    let mut r = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(b) => {
            r = r.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(r.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Json::Null))
}

/// ADR-022: with 16 threads committing at once, the writer fsyncs once per
/// batch, so there are far fewer fsyncs than commits.
#[test]
fn fsync_mode_groups_commits_into_fewer_fsyncs() {
    #[derive(Clone, Default)]
    struct SlowSync {
        syncs: Arc<AtomicU64>,
    }
    impl Write for SlowSync {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl LogFile for SlowSync {
        fn sync(&mut self) -> io::Result<()> {
            self.syncs.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2)); // a disk flush takes time
            Ok(())
        }
        fn truncate(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let file = SlowSync::default();
    let stats = Arc::new(Stats::default());
    let writer = WalWriter::spawn(
        Box::new(file.clone()),
        LogMode::Fsync,
        Arc::clone(&stats),
        vec![],
    )
    .unwrap();
    let store = Arc::new(ArcSwapStore::with_wal(1, vec![], writer.handle(), stats));
    let (threads, per_thread) = (16u64, 20u64);
    for t in 0..threads {
        let created = store.create(&format!("c{t}"), imbl::OrdMap::new()).unwrap();
        created.durable.unwrap().blocking_recv().unwrap().unwrap();
    }
    let before = file.syncs.load(Ordering::SeqCst);
    let handles: Vec<_> = (0..threads)
        .map(|t| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                for i in 0..per_thread {
                    let ops = vec![Op::Append {
                        field: "log".into(),
                        value: format!("{t}-{i}"),
                    }];
                    let done = store
                        .commit(&format!("c{t}"), &req("w", Mode::Field, ops))
                        .unwrap();
                    done.durable.unwrap().blocking_recv().unwrap().unwrap(); // wait like a handler
                }
            })
        })
        .collect();
    handles.into_iter().for_each(|h| h.join().unwrap());
    let syncs = file.syncs.load(Ordering::SeqCst) - before;
    let commits = threads * per_thread;
    println!(
        "EVIDENCE group_commit: commits={commits} fsyncs={syncs} commits_per_fsync={:.1}",
        commits as f64 / syncs as f64
    );
    assert!(
        syncs < commits / 2,
        "{syncs} fsyncs for {commits} commits: no grouping"
    );
    writer.shutdown();
}

#[tokio::test]
async fn log_write_error_refuses_commits_but_reads_still_work() {
    let file = MemFile::default();
    let stats = Arc::new(Stats::default());
    let writer = WalWriter::spawn(
        Box::new(file.clone()),
        LogMode::Fsync,
        Arc::clone(&stats),
        vec![],
    )
    .unwrap();
    let store = Arc::new(ArcSwapStore::with_wal(1, vec![], writer.handle(), stats));
    let app = build_router(AppState::new(store));
    let commit = |v: u64| {
        json!({ "agent_id": "a", "task_id": "a/0", "mode": "unchecked", "incarnation": 1,
        "ops": [{ "op": "set", "field": "n", "expected_version": 0, "value": v }] })
    };

    assert_eq!(
        call(&app, "POST", "/records", Some(json!({ "id": "c1" })))
            .await
            .0,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&app, "POST", "/records/c1/commit", Some(commit(1)))
            .await
            .0,
        StatusCode::OK
    );

    file.fail.store(true, Ordering::SeqCst); // the disk is now full
    // Caught mid-write: visible in memory but not durable → 503, outcome unknown (ADR-020).
    let (status, body) = call(&app, "POST", "/records/c1/commit", Some(commit(2))).await;
    assert_eq!(
        (status, body["error"].clone()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            json!("storage_unavailable")
        )
    );
    let (_, before) = call(&app, "GET", "/records/c1", None).await;
    // Every later commit is refused before validation: nothing changes.
    let (status, body) = call(&app, "POST", "/records/c1/commit", Some(commit(3))).await;
    assert_eq!(
        (status, body["error"].clone()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            json!("storage_unavailable")
        )
    );
    let (status, after) = call(&app, "GET", "/records/c1", None).await;
    assert_eq!(status, StatusCode::OK, "reads keep working");
    assert_eq!(after["record_version"], before["record_version"]);
    let (status, _) = call(&app, "POST", "/records", Some(json!({ "id": "c2" }))).await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "creates are refused too"
    );
    writer.shutdown();
}

// ---- real-server tests (ignored by default; scripts/crash_test.sh) ----------------

const SERVER: &str = env!("CARGO_BIN_EXE_agentguard-server");
const WORKERS: usize = 16;

fn temp_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("agentguard-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn start(port: u16, args: &[&str]) -> Child {
    let mut child = Command::new(SERVER)
        .args(["--addr", &format!("127.0.0.1:{port}")])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let client = reqwest::Client::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(r) = client
            .get(format!("http://127.0.0.1:{port}/health"))
            .send()
            .await
            && r.status().is_success()
        {
            return child;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("server on {port} did not become healthy");
}

fn base(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

async fn create_counters(client: &reqwest::Client, port: u16) -> u64 {
    let mut inc = 0;
    for i in 0..WORKERS {
        let body =
            json!({ "id": format!("r{i}"), "fields": { "n": { "kind": "scalar", "value": 0 } } });
        let r: Json = client
            .post(format!("{}/records", base(port)))
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        inc = r["incarnation"].as_u64().unwrap();
    }
    inc
}

async fn read_counter(client: &reqwest::Client, port: u16, i: usize) -> (u64, u64, u64) {
    let r: Json = client
        .get(format!("{}/records/r{i}", base(port)))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let n = &r["fields"]["n"];
    (
        n["value"].as_u64().unwrap(),
        n["version"].as_u64().unwrap(),
        r["incarnation"].as_u64().unwrap(),
    )
}

/// What a crash run saw, per worker counter record `r{i}`.
struct Crash {
    /// Last value acknowledged with a 200.
    acked: Vec<u64>,
    /// Value of the last complete commit line in the log file right after the kill.
    on_disk: Vec<u64>,
    /// Value after the restart (replay).
    recovered: Vec<u64>,
    secs: f64,
    /// Time from the last observed growth of the log file to the kill (1 ms polling).
    last_growth_ms: f64,
    /// Commits acknowledged after that last observed growth (client clock).
    acked_after_last_growth: u64,
}

/// `r{i}`'s value in each complete commit line of `wal` (rv − 1: created at rv 1 with n = 0).
fn values_on_disk(wal: &std::path::Path) -> Vec<u64> {
    let mut v = vec![0; WORKERS];
    for line in std::fs::read_to_string(wal).unwrap_or_default().lines() {
        let Ok(j) = serde_json::from_str::<Json>(line) else {
            continue;
        }; // a torn last line
        if j["t"] == "commit" {
            if let Some(i) = j["rid"]
                .as_str()
                .and_then(|r| r.strip_prefix('r'))
                .and_then(|i| i.parse::<usize>().ok())
            {
                v[i] = v[i].max(j["rv"].as_u64().unwrap() - 1);
            }
        }
    }
    v
}

/// 16 workers each increment their own record (GET → commit) until the server is
/// killed with SIGKILL; then restart and compare with what was acknowledged and with
/// what the log file held at the kill.
async fn crash_run(mode: &str, port: u16, load: Duration) -> Crash {
    let dir = temp_dir(&format!("crash-{mode}"));
    let wal = dir.join("commits.log");
    let args = ["--durability", mode, "--wal-path", wal.to_str().unwrap()];
    let mut server = start(port, &args).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let inc = create_counters(&client, port).await;
    let acked: Vec<Arc<AtomicU64>> = (0..WORKERS).map(|_| Arc::new(AtomicU64::new(0))).collect();
    let started = Instant::now();
    // Poll the log file's size: bytes the OS has, which survive SIGKILL (the server's
    // BufWriter does not). Remember when it last grew.
    let killed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let poller = {
        let (wal, killed) = (wal.clone(), Arc::clone(&killed));
        tokio::spawn(async move {
            let (mut size, mut grew) = (0, Instant::now());
            while !killed.load(Ordering::SeqCst) {
                let now = std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
                if now > size {
                    (size, grew) = (now, Instant::now());
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            grew
        })
    };
    let mut tasks = Vec::new();
    for (i, acked_i) in acked.iter().enumerate() {
        let (client, acked_i) = (client.clone(), Arc::clone(acked_i));
        tasks.push(tokio::spawn(async move {
            let mut ack_times = Vec::new();
            loop {
                let Ok(resp) = client.get(format!("{}/records/r{i}", base(port))).send().await else { break };
                let Ok(r) = resp.json::<Json>().await else { break };
                let (n, v) = (r["fields"]["n"]["value"].as_u64().unwrap_or(0), r["fields"]["n"]["version"].as_u64().unwrap_or(0));
                let body = json!({ "agent_id": format!("w{i}"), "task_id": format!("w{i}/{n}"), "mode": "field", "incarnation": inc,
                    "ops": [{ "op": "set", "field": "n", "expected_version": v, "value": n + 1 }] });
                match client.post(format!("{}/records/r{i}/commit", base(port))).json(&body).send().await {
                    Ok(resp) if resp.status() == reqwest::StatusCode::OK => {
                        acked_i.store(n + 1, Ordering::SeqCst);
                        ack_times.push(Instant::now());
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            ack_times
        }));
    }
    tokio::time::sleep(load).await;
    server.kill().unwrap(); // SIGKILL: no flush, no shutdown hook
    let kill_at = Instant::now();
    server.wait().unwrap();
    killed.store(true, Ordering::SeqCst);
    let secs = started.elapsed().as_secs_f64();
    let last_growth = poller.await.unwrap();
    let mut acked_after_last_growth = 0;
    for t in tasks {
        let times = t.await.unwrap_or_default();
        acked_after_last_growth += times.iter().filter(|&&at| at > last_growth).count() as u64;
    }
    let on_disk = values_on_disk(&wal); // before the restart appends its start line
    let mut server = start(port, &args).await;
    let mut recovered = Vec::new();
    for i in 0..WORKERS {
        recovered.push(read_counter(&client, port, i).await.0);
    }
    server.kill().unwrap();
    server.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Crash {
        acked: acked.iter().map(|a| a.load(Ordering::SeqCst)).collect(),
        on_disk,
        recovered,
        secs,
        last_growth_ms: kill_at.saturating_duration_since(last_growth).as_secs_f64() * 1000.0,
        acked_after_last_growth,
    }
}

impl Crash {
    fn total(v: &[u64]) -> u64 {
        v.iter().sum()
    }
    /// Acknowledged commits that the restarted server does not have.
    fn lost_acked(&self) -> u64 {
        self.acked
            .iter()
            .zip(&self.recovered)
            .map(|(a, r)| a.saturating_sub(*r))
            .sum()
    }
    /// Commits the restarted server has that never got a 200 (in flight at the kill).
    fn durable_but_unacked(&self) -> u64 {
        self.recovered
            .iter()
            .zip(&self.acked)
            .map(|(r, a)| r.saturating_sub(*a))
            .sum()
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn crash_fsync_loses_no_acknowledged_commit_3_runs() {
    for run in 1..=3 {
        let c = crash_run("fsync", 18300 + run, Duration::from_millis(1500)).await;
        let (acked, missing, extra) = (
            Crash::total(&c.acked),
            c.lost_acked(),
            c.durable_but_unacked(),
        );
        println!(
            "EVIDENCE crash fsync run={run}: acked={acked} recovered={} missing_acked={missing} durable_but_unacked={extra} load_s={:.2}",
            Crash::total(&c.recovered),
            c.secs
        );
        assert_eq!(missing, 0, "fsync lost acknowledged commits");
        for i in 0..WORKERS {
            assert!(
                c.recovered[i] <= c.acked[i] + 1,
                "r{i}: more than one commit in flight"
            );
        }
        assert!(acked > 0, "the load made no progress");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
/// `async` acknowledges before writing, so a crash loses the acknowledged commits that
/// the writer had not yet handed to the OS: normally under one 10 ms flush interval, more
/// if its thread was not scheduled in time (ADR-042). The test checks the mechanism, not
/// a timing bound: replay recovers exactly the commits in the log file at the kill, and
/// what is lost is exactly what was acknowledged but not in that file.
async fn crash_async_loses_only_commits_not_yet_written() {
    let c = crash_run("async", 18310, Duration::from_millis(1500)).await;
    let not_written: u64 = c
        .acked
        .iter()
        .zip(&c.on_disk)
        .map(|(a, d)| a.saturating_sub(*d))
        .sum();
    println!(
        "EVIDENCE crash async: acked={} on_disk={} recovered={} lost_acked={} acked_but_not_on_disk={not_written} durable_but_unacked={} load_s={:.2} last_log_growth_before_kill_ms={:.1} acked_after_last_growth={}",
        Crash::total(&c.acked),
        Crash::total(&c.on_disk),
        Crash::total(&c.recovered),
        c.lost_acked(),
        c.durable_but_unacked(),
        c.secs,
        c.last_growth_ms,
        c.acked_after_last_growth
    );
    for i in 0..WORKERS {
        assert_eq!(
            c.recovered[i], c.on_disk[i],
            "r{i}: replay must recover exactly what was on disk"
        );
        assert!(
            c.on_disk[i] <= c.acked[i] + 1,
            "r{i}: more than one commit in flight"
        );
    }
    assert_eq!(
        c.lost_acked(),
        not_written,
        "only commits not yet written may be lost"
    );
    assert!(Crash::total(&c.acked) > 0, "the load made no progress");
    // Sanity bounds against a broken writer: the checks above all still hold when nothing is
    // written (a mutant that drops every commit line passed them). Generous on purpose, not the
    // guarantee: a healthy writer grows the file every ~10 ms, and the worst runs so far lost
    // under 1.1 % (ADR-042).
    assert!(
        c.last_growth_ms < 500.0,
        "the log stopped growing {:.0} ms before the kill",
        c.last_growth_ms
    );
    assert!(
        c.lost_acked() * 20 < Crash::total(&c.acked),
        "async lost {} of {} acknowledged commits, more than 5 %",
        c.lost_acked(),
        Crash::total(&c.acked)
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sigterm_flushes_the_log_and_exits_0() {
    let dir = temp_dir("sigterm");
    let wal = dir.join("commits.log");
    // A 60 s flush interval: acknowledged lines sit in the buffer until shutdown flushes them.
    let args = [
        "--durability",
        "async",
        "--flush-interval-ms",
        "60000",
        "--wal-path",
        wal.to_str().unwrap(),
    ];
    let port = 18320;
    let mut server = start(port, &args).await;
    let client = reqwest::Client::new();
    let inc = create_counters(&client, port).await;
    for k in 0..50u64 {
        let body = json!({ "agent_id": "w0", "task_id": format!("w0/{k}"), "mode": "field", "incarnation": inc,
            "ops": [{ "op": "set", "field": "n", "expected_version": k + 1, "value": k + 1 }] });
        assert!(
            client
                .post(format!("{}/records/r0/commit", base(port)))
                .json(&body)
                .send()
                .await
                .unwrap()
                .status()
                .is_success()
        );
    }
    let status = Command::new("kill")
        .args(["-TERM", &server.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let exit = server.wait().unwrap();
    assert_eq!(exit.code(), Some(0), "SIGTERM must exit 0");
    let mut server = start(port, &args).await;
    let (n, version, _) = read_counter(&client, port, 0).await;
    println!("EVIDENCE sigterm: exit_code=0 committed=50 recovered={n} field_version={version}");
    assert_eq!(n, 50);
    server.kill().unwrap();
    server.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

fn start_lines(wal: &Path) -> Vec<u64> {
    std::fs::read_to_string(wal)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Json>(l).ok())
        .filter(|l| l["t"] == "start")
        .map(|l| l["incarnation"].as_u64().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn restart_starts_the_next_incarnation_before_serving() {
    let dir = temp_dir("incarnation");
    let wal = dir.join("commits.log");
    let args = ["--durability", "fsync", "--wal-path", wal.to_str().unwrap()];
    let port = 18330;
    let mut server = start(port, &args).await;
    let client = reqwest::Client::new();
    let first = create_counters(&client, port).await;
    server.kill().unwrap();
    server.wait().unwrap();
    let mut server = start(port, &args).await;
    // /health answered, so the new start line must already be on disk.
    let on_disk = start_lines(&wal);
    let (_, _, served) = read_counter(&client, port, 0).await;
    println!("EVIDENCE incarnation: first={first} start_lines={on_disk:?} after_restart={served}");
    assert_eq!(first, 1, "a fresh log starts at incarnation 1");
    assert_eq!(on_disk, vec![1, 2]);
    assert_eq!(served, 2);
    server.kill().unwrap();
    server.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn replay_one_million_lines() {
    let dir = temp_dir("replay");
    let wal = dir.join("commits.log");
    let (records, per_record) = (1_000u64, 1_000u64);
    {
        let mut out = io::BufWriter::new(std::fs::File::create(&wal).unwrap());
        writeln!(out, r#"{{"t":"start","incarnation":1}}"#).unwrap();
        for r in 0..records {
            writeln!(out, r#"{{"t":"create","rid":"r{r}","rv":1,"fields":{{"n":{{"kind":"scalar","value":0,"version":1}},"notes":{{"kind":"log","value":[],"version":1}}}}}}"#).unwrap();
            for rv in 2..=per_record {
                if rv % 2 == 0 {
                    writeln!(out, r#"{{"t":"commit","rid":"r{r}","rv":{rv},"agent":"w","task":"w/{rv}","changes":[{{"f":"n","k":"set","v":{rv},"fv":{}}}]}}"#, rv / 2 + 1).unwrap();
                } else {
                    writeln!(out, r#"{{"t":"commit","rid":"r{r}","rv":{rv},"agent":"w","task":"w/{rv}","changes":[{{"f":"notes","k":"append","v":"e{rv}","fv":{}}}]}}"#, rv / 2 + 1).unwrap();
                }
            }
        }
    }
    let size = std::fs::metadata(&wal).unwrap().len();
    let started = Instant::now();
    let replayed = replay_file(&wal).unwrap();
    let elapsed = started.elapsed();
    println!(
        "EVIDENCE replay: lines={} records={} bytes={size} elapsed_s={:.3} release={}",
        replayed.lines,
        replayed.records.len(),
        elapsed.as_secs_f64(),
        !cfg!(debug_assertions)
    );
    assert_eq!(replayed.lines as u64, 1 + records * per_record);
    assert!(
        replayed
            .records
            .iter()
            .all(|(_, s)| s.record_version == per_record)
    );
    assert!(replayed.warnings.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        elapsed < Duration::from_secs(10),
        "NFR-REL-04: replay took {elapsed:?}"
    );
}
