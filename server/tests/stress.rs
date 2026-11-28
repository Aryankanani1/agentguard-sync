//! Concurrency stress tests (T1.3, NFR-COR-01..04, NFR-PERF-03), generic over `Store`
//! so T1.8 can run the same workloads against `MutexStore`. Each prints one EVIDENCE line.
//! Run in release with `make stress` (5 rounds); `make test` runs them in debug too.

use agentguard::apply::Rejection;
use agentguard::model::{CommitRequest, Field, Mode, Op, Snapshot, Value};
use agentguard::store::arcswap::ArcSwapStore;
use agentguard::store::mutex::MutexStore;
use agentguard::store::{Store, StoreError};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const LEASE_THREADS: u64 = 16;
const LEASE_PER_THREAD: u64 = 200;
const LEASE_TTL: Duration = Duration::from_secs(10);

const RMW_THREADS: u64 = 64;
const RMW_PER_THREAD: u64 = 2_000;
const APPEND_THREADS: u64 = 32;
const APPENDS_PER_THREAD: u64 = 1_000;
/// NFR-PERF-03, checked in release builds only (debug builds are several times slower).
const APPEND_TIME_LIMIT: Duration = Duration::from_secs(2);

fn scalar(v: serde_json::Value) -> Field {
    Field {
        value: Value::Scalar(v),
        version: 1,
        updated_by: "system".into(),
    }
}

fn seed(store: &dyn Store) {
    let mut f = imbl::OrdMap::new();
    f.insert("balance".to_string(), scalar(json!(0)));
    f.insert("phone".to_string(), scalar(json!("000")));
    f.insert(
        "notes".to_string(),
        Field {
            value: Value::Log(imbl::Vector::new()),
            version: 1,
            updated_by: "system".into(),
        },
    );
    store.create("c1", f).unwrap();
}

fn request(
    inc: u64,
    agent: u64,
    mode: Mode,
    read_set: &[(&str, u64)],
    ops: Vec<Op>,
) -> CommitRequest {
    CommitRequest {
        agent_id: format!("agent-{agent}"),
        task_id: format!("agent-{agent}/0"),
        mode,
        incarnation: inc,
        expected_record_version: None,
        lease_id: None,
        read_set: read_set
            .iter()
            .map(|(f, v)| (f.to_string(), *v))
            .collect::<BTreeMap<_, _>>(),
        ops,
    }
}

fn balance(snap: &Snapshot) -> (i64, u64) {
    match &snap.fields["balance"] {
        Field {
            value: Value::Scalar(v),
            version,
            ..
        } => (v.as_i64().unwrap(), *version),
        other => panic!("balance is not a scalar: {other:?}"),
    }
}

fn run_threads(n: u64, body: impl Fn(u64) + Send + Sync + 'static) {
    let body = Arc::new(body);
    let handles: Vec<_> = (0..n)
        .map(|t| {
            let body = Arc::clone(&body);
            thread::spawn(move || body(t))
        })
        .collect();
    handles.into_iter().for_each(|h| h.join().unwrap());
}

/// Read-modify-write increments in `field` mode, retrying on 409: no update may be lost.
fn field_mode_rmw_loses_no_updates(name: &str, store: Arc<dyn Store>) {
    seed(&*store);
    let conflicts = Arc::new(AtomicU64::new(0));
    let (s, c) = (Arc::clone(&store), Arc::clone(&conflicts));
    run_threads(RMW_THREADS, move |t| {
        for _ in 0..RMW_PER_THREAD {
            loop {
                let (bal, ver) = balance(&s.get("c1").unwrap());
                let op = Op::Set {
                    field: "balance".into(),
                    expected_version: ver,
                    value: json!(bal + 1),
                };
                match s.commit(
                    "c1",
                    &request(
                        s.incarnation(),
                        t,
                        Mode::Field,
                        &[("balance", ver)],
                        vec![op],
                    ),
                ) {
                    Ok(_) => break,
                    Err(StoreError::Rejected(Rejection::Conflict { .. })) => {
                        c.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => panic!("{e:?}"),
                }
            }
        }
    });
    let (bal, _) = balance(&store.get("c1").unwrap());
    let expected = (RMW_THREADS * RMW_PER_THREAD) as i64;
    println!(
        "EVIDENCE {name} field_rmw: expected={expected} actual={bal} conflicts={} cas_retries={}",
        conflicts.load(Ordering::Relaxed),
        store.stats().cas_retries_total
    );
    assert_eq!(bal, expected);
}

/// Negative control: the same workload with last-write-wins must lose updates,
/// which proves the test above can detect the bug.
fn unchecked_mode_loses_updates(name: &str, store: Arc<dyn Store>) {
    seed(&*store);
    let s = Arc::clone(&store);
    run_threads(RMW_THREADS, move |t| {
        for _ in 0..RMW_PER_THREAD {
            let (bal, _) = balance(&s.get("c1").unwrap());
            let op = Op::Set {
                field: "balance".into(),
                expected_version: 0,
                value: json!(bal + 1),
            };
            s.commit(
                "c1",
                &request(s.incarnation(), t, Mode::Unchecked, &[], vec![op]),
            )
            .unwrap();
        }
    });
    let (bal, _) = balance(&store.get("c1").unwrap());
    let expected = (RMW_THREADS * RMW_PER_THREAD) as i64;
    println!(
        "EVIDENCE {name} lww: expected={expected} actual={bal} lost={}",
        expected - bal
    );
    assert!(
        bal < expected,
        "last-write-wins should lose updates under contention"
    );
}

/// Appends never conflict; lost CAS races are retried inside the store (FR-S09).
fn appends_never_conflict(name: &str, store: Arc<dyn Store>, uses_cas: bool) {
    seed(&*store);
    let s = Arc::clone(&store);
    let start = Instant::now();
    run_threads(APPEND_THREADS, move |t| {
        for i in 0..APPENDS_PER_THREAD {
            let op = Op::Append {
                field: "notes".into(),
                value: format!("{t}-{i}"),
            };
            s.commit(
                "c1",
                &request(s.incarnation(), t, Mode::Field, &[], vec![op]),
            )
            .expect("appends must not conflict");
        }
    });
    let elapsed = start.elapsed();
    let snap = store.get("c1").unwrap();
    let items = match &snap.fields["notes"].value {
        Value::Log(v) => v.len() as u64,
        Value::Scalar(_) => panic!("notes is not a log"),
    };
    let expected = APPEND_THREADS * APPENDS_PER_THREAD;
    println!(
        "EVIDENCE {name} appends: expected={expected} actual={items} conflicts=0 cas_retries={} elapsed_s={:.3} release={}",
        store.stats().cas_retries_total,
        elapsed.as_secs_f64(),
        !cfg!(debug_assertions)
    );
    assert_eq!(items, expected);
    if uses_cas {
        // The CAS store must show that races happened and were retried inside
        // (FR-S09); the mutex store prevents them with its lock instead.
        assert!(
            store.stats().cas_retries_total > 0,
            "32 threads on one record should lose some CAS races"
        );
    }
    if !cfg!(debug_assertions) {
        assert!(
            elapsed < APPEND_TIME_LIMIT,
            "32,000 appends took {elapsed:?}"
        );
    }
}

/// FR-S07 at store level: a stale read set is rejected even if the read field is not written.
fn stale_read_set_is_rejected(name: &str, store: Arc<dyn Store>) {
    seed(&*store);
    let change_phone = Op::Set {
        field: "phone".into(),
        expected_version: 1,
        value: json!("111"),
    };
    store
        .commit(
            "c1",
            &request(store.incarnation(), 1, Mode::Field, &[], vec![change_phone]),
        )
        .unwrap();
    let draft = Op::Set {
        field: "last_email_draft".into(),
        expected_version: 0,
        value: json!("hi"),
    };
    match store.commit(
        "c1",
        &request(
            store.incarnation(),
            2,
            Mode::Field,
            &[("phone", 1)],
            vec![draft],
        ),
    ) {
        Err(StoreError::Rejected(Rejection::Conflict { conflicts, .. })) => {
            assert_eq!(conflicts.len(), 1);
            assert_eq!(
                (
                    conflicts[0].field.as_str(),
                    conflicts[0].expected_version,
                    conflicts[0].current_version
                ),
                ("phone", 1, 2)
            );
        }
        other => panic!("expected a conflict on phone, got {other:?}"),
    }
    println!("EVIDENCE {name} stale_read_set: rejected field=phone expected=1 current=2");
}

/// T1.5: acquire → read-modify-write in `lease` mode → release. The lease is the
/// only protection (no version checks), so mutual exclusion must hold.
fn lease_rmw_loses_no_updates(name: &str, store: Arc<dyn Store>) {
    seed(&*store);
    let denied = Arc::new(AtomicU64::new(0));
    let (s, d) = (Arc::clone(&store), Arc::clone(&denied));
    run_threads(LEASE_THREADS, move |t| {
        let agent = format!("agent-{t}");
        for _ in 0..LEASE_PER_THREAD {
            let lease = loop {
                match s.acquire_lease("c1", &agent, LEASE_TTL) {
                    Ok(lease) => break lease,
                    Err(StoreError::Locked { .. }) => {
                        d.fetch_add(1, Ordering::Relaxed);
                        thread::yield_now();
                    }
                    Err(e) => panic!("{e:?}"),
                }
            };
            let (bal, _) = balance(&s.get("c1").unwrap());
            let op = Op::Set {
                field: "balance".into(),
                expected_version: 0,
                value: json!(bal + 1),
            };
            let mut req = request(s.incarnation(), t, Mode::Lease, &[], vec![op]);
            req.lease_id = Some(lease.lease_id.clone());
            s.commit("c1", &req).unwrap();
            s.release_lease("c1", &lease.lease_id).unwrap();
        }
    });
    let (bal, _) = balance(&store.get("c1").unwrap());
    let expected = (LEASE_THREADS * LEASE_PER_THREAD) as i64;
    println!(
        "EVIDENCE {name} lease_rmw: expected={expected} actual={bal} denied={}",
        denied.load(Ordering::Relaxed)
    );
    assert_eq!(bal, expected);
}

#[test]
fn arcswap_lease_rmw_loses_no_updates() {
    lease_rmw_loses_no_updates("arcswap", Arc::new(ArcSwapStore::default()));
}

#[test]
fn arcswap_field_mode_rmw_loses_no_updates() {
    field_mode_rmw_loses_no_updates("arcswap", Arc::new(ArcSwapStore::default()));
}

#[test]
fn arcswap_unchecked_mode_loses_updates() {
    unchecked_mode_loses_updates("arcswap", Arc::new(ArcSwapStore::default()));
}

#[test]
fn arcswap_appends_never_conflict() {
    appends_never_conflict("arcswap", Arc::new(ArcSwapStore::default()), true);
}

#[test]
fn arcswap_stale_read_set_is_rejected() {
    stale_read_set_is_rejected("arcswap", Arc::new(ArcSwapStore::default()));
}

#[test]
fn mutex_lease_rmw_loses_no_updates() {
    lease_rmw_loses_no_updates("mutex", Arc::new(MutexStore::default()));
}

#[test]
fn mutex_field_mode_rmw_loses_no_updates() {
    field_mode_rmw_loses_no_updates("mutex", Arc::new(MutexStore::default()));
}

#[test]
fn mutex_unchecked_mode_loses_updates() {
    unchecked_mode_loses_updates("mutex", Arc::new(MutexStore::default()));
}

#[test]
fn mutex_appends_never_conflict() {
    appends_never_conflict("mutex", Arc::new(MutexStore::default()), false);
}

#[test]
fn mutex_stale_read_set_is_rejected() {
    stale_read_set_is_rejected("mutex", Arc::new(MutexStore::default()));
}
