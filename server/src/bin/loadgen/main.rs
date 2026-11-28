//! `loadgen` (FR-B07, T1.9): load the server **without any LLM** to measure its
//! own overhead.
//!
//! - `rmw`: each worker increments a counter: GET → `field`-mode commit with
//!   its read set; a 409 means re-read and retry. Reports latency of each
//!   successful increment (retries included) and of each commit request, and
//!   checks at the end that no increment was lost.
//! - `append`: commits that only append to a log field (never conflict).
//! - `populate`: creates N records × 20 fields (for the memory measurement).
//! - `--target pg`: the `rmw` increment against PostgreSQL instead (T4.1, `pg.rs`).
//!
//! An increment picks its record with a seeded RNG (`pick.rs`), the same way for both targets.
//!
//! The loop is closed (a worker sends its next request only after the last one
//! answered), so it would under-report the tail if the server were overloaded
//! (coordinated omission); see `evidence/T1.9.md`.

mod http;
mod pg;
mod pick;
mod report;

use agentguard::model::{CommitRequest, CreateRecordRequest, FieldInit, Kind, Mode, Op};
use clap::{Parser, ValueEnum};
use http::{Client, Error, Outcome};
use report::Percentiles;
use serde_json::json;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Parser)]
#[command(
    name = "loadgen",
    about = "Load the AgentGuard server without an LLM (FR-B07)"
)]
struct Cli {
    /// Server base URL.
    #[arg(long, default_value = "http://127.0.0.1:8080")]
    url: String,
    #[arg(long, value_enum, default_value_t = LoadMode::Rmw)]
    mode: LoadMode,
    /// Concurrent workers (each runs its own closed loop).
    #[arg(long, default_value_t = 16)]
    concurrency: usize,
    /// How long `rmw` / `append` run.
    #[arg(long, default_value_t = 10)]
    duration_s: u64,
    /// Records the workers share; `rmw` picks one per increment with a seeded RNG
    /// (`append`: worker i uses record i % records). 1 = one hot record.
    #[arg(long, default_value_t = 1)]
    records: usize,
    /// Seed of the record choice.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// `http`: the AgentGuard server at `--url`; `pg`: PostgreSQL at `--pg-url` (rmw only).
    #[arg(long, value_enum, default_value_t = Target::Http)]
    target: Target,
    /// PostgreSQL connection URL (`--target pg`; trust auth, no password: NFR-SEC-04).
    #[arg(long, default_value = "postgres://postgres@127.0.0.1:55432/postgres")]
    pg_url: String,
    /// PostgreSQL concurrency mode (`--target pg`).
    #[arg(long, value_enum, default_value_t = pg::PgMode::ForUpdate)]
    pg_mode: pg::PgMode,
    /// Records `populate` creates.
    #[arg(long, default_value_t = 10_000)]
    populate: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Target {
    Http,
    Pg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LoadMode {
    Rmw,
    Append,
    Populate,
}

#[derive(Default)]
pub struct Worker {
    pub done: u64,
    /// 409s (`http`), or version mismatches / SQLSTATE 40001 (`pg`): each one is a retry.
    pub conflicts: u64,
    pub errors: u64,
    /// Successful operation latency in µs (for `rmw`: GET → 200, retries included).
    pub op_us: Vec<u64>,
    /// Every commit request's round trip in µs (200 or 409; `http` only).
    pub commit_us: Vec<u64>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("loadgen: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: &Cli) -> Result<(), Error> {
    if cli.concurrency == 0 || cli.records == 0 {
        return Err("--concurrency and --records must be at least 1".into());
    }
    if cli.target == Target::Pg {
        if cli.mode != LoadMode::Rmw {
            return Err("--target pg supports --mode rmw only".into());
        }
        return pg::run(
            &cli.pg_url,
            cli.pg_mode,
            cli.concurrency,
            cli.records,
            cli.seed,
            cli.duration_s,
        )
        .await;
    }
    let client = Client::new(&cli.url)?;
    let run_id = format!("{:08x}", rand::random::<u32>());
    match cli.mode {
        LoadMode::Populate => populate(&client, cli, &run_id).await,
        LoadMode::Rmw | LoadMode::Append => timed(&client, cli, &run_id).await,
    }
}

fn record(run_id: &str, i: usize) -> String {
    format!("lg-{run_id}-{i}")
}

fn commit_request(
    worker: usize,
    n: u64,
    incarnation: u64,
    mode: Mode,
    read_set: BTreeMap<String, u64>,
    ops: Vec<Op>,
) -> CommitRequest {
    CommitRequest {
        agent_id: format!("lg-{worker}"),
        task_id: format!("lg-{worker}/{n}"),
        mode,
        incarnation,
        expected_record_version: None,
        lease_id: None,
        read_set,
        ops,
    }
}

async fn timed(client: &Client, cli: &Cli, run_id: &str) -> Result<(), Error> {
    let mut incarnation = 0;
    for i in 0..cli.records {
        let mut fields = BTreeMap::new();
        fields.insert(
            "balance".to_string(),
            FieldInit {
                kind: Kind::Scalar,
                value: json!(0),
            },
        );
        fields.insert(
            "notes".to_string(),
            FieldInit {
                kind: Kind::Log,
                value: json!([]),
            },
        );
        let created = client
            .create(&CreateRecordRequest {
                id: record(run_id, i),
                fields,
            })
            .await?;
        incarnation = created.incarnation;
    }
    // Optional: the router (T4.4) has no /stats; then CAS retries are reported as "na".
    let before = client.stats().await.ok();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(cli.duration_s);
    let mut tasks = Vec::new();
    let ids: Arc<Vec<String>> = Arc::new((0..cli.records).map(|i| record(run_id, i)).collect());
    for w in 0..cli.concurrency {
        let (client, ids, mode, seed) = (client.clone(), Arc::clone(&ids), cli.mode, cli.seed);
        tasks.push(tokio::spawn(async move {
            match mode {
                LoadMode::Rmw => rmw_worker(client, ids, seed, w, incarnation, deadline).await,
                _ => {
                    let id = ids[w % ids.len()].clone();
                    append_worker(client, id, w, incarnation, deadline).await
                }
            }
        }));
    }
    let mut all = Worker::default();
    for t in tasks {
        let w = t.await?;
        all.done += w.done;
        all.conflicts += w.conflicts;
        all.errors += w.errors;
        all.op_us.extend(w.op_us);
        all.commit_us.extend(w.commit_us);
    }
    let secs = started.elapsed().as_secs_f64();
    let cas_retries = match (before, client.stats().await.ok()) {
        (Some(b), Some(a)) => a
            .cas_retries_total
            .saturating_sub(b.cas_retries_total)
            .to_string(),
        _ => "na".to_string(),
    };

    // No lost updates: the counters must add up to the acknowledged increments.
    let mut lost = 0i64;
    if cli.mode == LoadMode::Rmw {
        let mut total = 0i64;
        for i in 0..cli.records {
            let view = client.get(&record(run_id, i), "balance").await?;
            total += view.fields["balance"].value.as_i64().unwrap_or_default();
        }
        lost = all.done as i64 - total;
    }
    let op = Percentiles::from(&mut all.op_us).ok_or("no operation completed")?;
    let commit = Percentiles::from(&mut all.commit_us).ok_or("no commit completed")?;
    let mode = format!("{:?}", cli.mode).to_lowercase();
    println!(
        "EVIDENCE loadgen mode={mode} concurrency={} records={} duration_s={secs:.1} ops={} ops_per_s={:.0} \
         op_p50_us={} op_p99_us={} op_p999_us={} op_max_us={} commit_p50_us={} commit_p99_us={} \
         conflicts={} cas_retries={cas_retries} errors={} lost_updates={lost}",
        cli.concurrency,
        cli.records,
        all.done,
        all.done as f64 / secs,
        op.p50,
        op.p99,
        op.p999,
        op.max,
        commit.p50,
        commit.p99,
        all.conflicts,
        all.errors,
    );
    if lost != 0 {
        return Err(format!("{lost} acknowledged increments are missing").into());
    }
    Ok(())
}

async fn rmw_worker(
    client: Client,
    ids: Arc<Vec<String>>,
    seed: u64,
    w: usize,
    incarnation: u64,
    deadline: Instant,
) -> Worker {
    let mut r = Worker::default();
    let mut picker = pick::Picker::new(seed, w);
    'tasks: while Instant::now() < deadline {
        let id = &ids[picker.next(ids.len())];
        let start = Instant::now();
        loop {
            let view = match client.get(id, "balance").await {
                Ok(view) => view,
                Err(_) => {
                    r.errors += 1;
                    continue 'tasks;
                }
            };
            let field = &view.fields["balance"];
            let (value, version) = (field.value.as_i64().unwrap_or_default(), field.version);
            let read_set = BTreeMap::from([("balance".to_string(), version)]);
            let ops = vec![Op::Set {
                field: "balance".into(),
                expected_version: version,
                value: json!(value + 1),
            }];
            let req = commit_request(w, r.done, incarnation, Mode::Field, read_set, ops);
            let sent = Instant::now();
            match client.commit(id, &req).await {
                Ok(Outcome::Committed) => {
                    r.commit_us.push(sent.elapsed().as_micros() as u64);
                    r.op_us.push(start.elapsed().as_micros() as u64);
                    r.done += 1;
                    continue 'tasks;
                }
                Ok(Outcome::Conflict) => {
                    r.commit_us.push(sent.elapsed().as_micros() as u64);
                    r.conflicts += 1;
                    if Instant::now() >= deadline {
                        break 'tasks;
                    }
                }
                Err(_) => {
                    r.errors += 1;
                    continue 'tasks;
                }
            }
        }
    }
    r
}

async fn append_worker(
    client: Client,
    id: String,
    w: usize,
    incarnation: u64,
    deadline: Instant,
) -> Worker {
    let mut r = Worker::default();
    while Instant::now() < deadline {
        let ops = vec![Op::Append {
            field: "notes".into(),
            value: format!("w{w}-{}", r.done),
        }];
        let req = commit_request(w, r.done, incarnation, Mode::Field, BTreeMap::new(), ops);
        let sent = Instant::now();
        match client.commit(&id, &req).await {
            Ok(Outcome::Committed) => {
                let us = sent.elapsed().as_micros() as u64;
                r.commit_us.push(us);
                r.op_us.push(us);
                r.done += 1;
            }
            Ok(Outcome::Conflict) => r.conflicts += 1,
            Err(_) => r.errors += 1,
        }
    }
    r
}

/// Create `--populate` records with 20 scalar fields each (NFR-PERF-04).
async fn populate(client: &Client, cli: &Cli, run_id: &str) -> Result<(), Error> {
    let started = Instant::now();
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for _ in 0..cli.concurrency {
        let (client, next, run_id, total) = (
            client.clone(),
            Arc::clone(&next),
            run_id.to_string(),
            cli.populate,
        );
        tasks.push(tokio::spawn(async move {
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= total {
                    return Ok::<(), Error>(());
                }
                let fields = (0..20)
                    .map(|f| {
                        let value = if f % 2 == 0 {
                            json!(f * 1_000)
                        } else {
                            json!(format!("value of field {f} for record {i}"))
                        };
                        (
                            format!("f{f:02}"),
                            FieldInit {
                                kind: Kind::Scalar,
                                value,
                            },
                        )
                    })
                    .collect();
                client
                    .create(&CreateRecordRequest {
                        id: record(&run_id, i),
                        fields,
                    })
                    .await?;
            }
        }));
    }
    for t in tasks {
        t.await??;
    }
    let secs = started.elapsed().as_secs_f64();
    let stats = client.stats().await?;
    println!(
        "EVIDENCE loadgen mode=populate created={} fields_per_record=20 records_on_server={} seconds={secs:.2} creates_per_s={:.0}",
        cli.populate,
        stats.records,
        cli.populate as f64 / secs
    );
    Ok(())
}
