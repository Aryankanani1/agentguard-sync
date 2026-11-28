//! Store microbenchmark (T1.8: FR-B08, NFR-PERF-05): `ArcSwapStore` vs
//! `MutexStore` at 1/4/16/64 threads, read-heavy (90 % GET) and write-heavy
//! (90 % commit), on one hot record and spread over 64 records. Throughput is
//! operations per second across all threads. Writes are `unchecked` sets of one
//! field (no conflicts, constant size), so this measures how a store installs a
//! new snapshot and serves reads — not conflict retries. No winner is assumed.

use agentguard::model::{CommitRequest, Field, Mode, Op, Value};
use agentguard::store::Store;
use agentguard::store::arcswap::ArcSwapStore;
use agentguard::store::mutex::MutexStore;
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use serde_json::json;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

const THREADS: [usize; 4] = [1, 4, 16, 64];
/// Fields per record, so a snapshot is not trivially small (like the CRM records).
const FIELDS: usize = 10;

#[derive(Clone, Copy)]
enum Mix {
    /// 1 commit per 10 operations.
    ReadHeavy,
    /// 9 commits per 10 operations.
    WriteHeavy,
}

fn seed(store: &dyn Store, records: usize) {
    for r in 0..records {
        let mut fields = imbl::OrdMap::new();
        for f in 0..FIELDS {
            let field = Field {
                value: Value::Scalar(json!(f)),
                version: 1,
                updated_by: "system".into(),
            };
            fields.insert(format!("f{f}"), field);
        }
        store.create(&format!("r{r}"), fields).unwrap();
    }
}

fn write_request(thread: usize, incarnation: u64) -> CommitRequest {
    CommitRequest {
        agent_id: format!("t{thread}"),
        task_id: format!("t{thread}/0"),
        mode: Mode::Unchecked,
        incarnation,
        expected_record_version: None,
        lease_id: None,
        read_set: BTreeMap::new(),
        ops: vec![Op::Set {
            field: "f0".into(),
            expected_version: 0,
            value: json!(thread),
        }],
    }
}

/// Run exactly `ops` operations split over `threads`; time from a common start.
fn run(store: &Arc<dyn Store>, threads: usize, records: usize, mix: Mix, ops: u64) -> Duration {
    let barrier = Arc::new(Barrier::new(threads + 1));
    let handles: Vec<_> = (0..threads)
        .map(|t| {
            let (store, barrier) = (Arc::clone(store), Arc::clone(&barrier));
            let mine = ops / threads as u64 + u64::from((t as u64) < ops % threads as u64);
            std::thread::spawn(move || {
                let req = write_request(t, store.incarnation());
                let ids: Vec<String> = (0..records).map(|r| format!("r{r}")).collect();
                barrier.wait();
                for i in 0..mine {
                    let id = &ids[((t as u64 * 7_919 + i) % records as u64) as usize];
                    let write = match mix {
                        Mix::ReadHeavy => i % 10 == 0,
                        Mix::WriteHeavy => i % 10 != 0,
                    };
                    if write {
                        black_box(store.commit(id, &req).unwrap());
                    } else {
                        black_box(store.get(id));
                    }
                }
            })
        })
        .collect();
    barrier.wait();
    let start = Instant::now();
    handles.into_iter().for_each(|h| h.join().unwrap());
    start.elapsed()
}

fn bench_stores(c: &mut Criterion) {
    for (mix, mix_name) in [(Mix::ReadHeavy, "read90"), (Mix::WriteHeavy, "write90")] {
        for (records, layout) in [(1, "hot1"), (64, "spread64")] {
            let mut group = c.benchmark_group(format!("{mix_name}_{layout}"));
            group.throughput(Throughput::Elements(1)); // one iteration = one operation
            for threads in THREADS {
                let stores: [(&str, Arc<dyn Store>); 2] = [
                    ("arcswap", Arc::new(ArcSwapStore::default())),
                    ("mutex", Arc::new(MutexStore::default())),
                ];
                for (name, store) in stores {
                    seed(&*store, records);
                    group.bench_with_input(
                        BenchmarkId::new(name, threads),
                        &threads,
                        |b, &threads| {
                            b.iter_custom(|ops| run(&store, threads, records, mix, ops));
                        },
                    );
                }
            }
            group.finish();
        }
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    targets = bench_stores
}
criterion_main!(benches);
