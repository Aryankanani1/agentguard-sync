//! `--target pg` (FR-B09, DESIGN.md §16.5): the same read-modify-write increment as `rmw`, against
//! PostgreSQL in four concurrency modes, one `tokio-postgres` connection per worker.
//!
//! - `unsafe`: SELECT, then UPDATE to read + 1 (autocommit, Read Committed): the negative control.
//! - `for-update`: in a transaction, SELECT … FOR UPDATE (row lock: others wait), UPDATE, COMMIT.
//! - `version`: SELECT value, version; UPDATE … WHERE version = <read>; 0 rows → retry.
//! - `serializable`: SERIALIZABLE transaction; SQLSTATE 40001 → retry; any other error is an error.

use crate::Worker;
use crate::pick::Picker;
use crate::report::Percentiles;
use clap::ValueEnum;
use std::time::{Duration, Instant};
use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, IsolationLevel, NoTls, Statement};

const SCHEMA: &str = include_str!("../../../../bench/pg/schema.sql");

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PgMode {
    Unsafe,
    ForUpdate,
    Version,
    Serializable,
}

type Error = Box<dyn std::error::Error + Send + Sync>;

async fn connect(url: &str) -> Result<Client, Error> {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await?;
    tokio::spawn(async move {
        if let Err(e) = connection.await {
            eprintln!("loadgen: postgres connection: {e}");
        }
    });
    Ok(client)
}

fn id(i: usize) -> String {
    format!("r-{i}")
}

/// Creates the table, empties it, seeds `records` rows (value 0, version 1), runs ANALYZE, and
/// returns the server version and the EXPLAIN of the read query.
pub async fn setup(url: &str, records: usize) -> Result<(String, String), Error> {
    let c = connect(url).await?;
    c.batch_execute(SCHEMA).await?;
    c.batch_execute("TRUNCATE counters").await?;
    c.execute(
        "INSERT INTO counters SELECT 'r-' || g, 0, 1 FROM generate_series(0, $1::int - 1) g",
        &[&(records as i32)],
    )
    .await?;
    c.batch_execute("ANALYZE counters").await?;
    let version: String = c.query_one("SHOW server_version", &[]).await?.get(0);
    let plan = c
        .query(
            "EXPLAIN SELECT value FROM counters WHERE record_id = 'r-0'",
            &[],
        )
        .await?
        .iter()
        .map(|row| row.get::<_, String>(0))
        .collect::<Vec<_>>()
        .join("\n");
    Ok((version, plan))
}

/// Σ value over all rows: lost updates = acknowledged increments − this.
pub async fn total(url: &str) -> Result<i64, Error> {
    let c = connect(url).await?;
    Ok(
        c.query_one("SELECT COALESCE(SUM(value), 0)::bigint FROM counters", &[])
            .await?
            .get(0),
    )
}

struct Statements {
    select: Statement,
    select_for_update: Statement,
    select_versioned: Statement,
    update: Statement,
    update_versioned: Statement,
}

/// One worker's closed loop until `deadline`. `conflicts` counts retries (version mismatch or 40001).
pub async fn worker(
    url: &str,
    mode: PgMode,
    records: usize,
    seed: u64,
    w: usize,
    deadline: Instant,
) -> Result<Worker, Error> {
    let mut client = connect(url).await?;
    let s = Statements {
        select: client.prepare("SELECT value FROM counters WHERE record_id = $1").await?,
        select_for_update: client
            .prepare("SELECT value FROM counters WHERE record_id = $1 FOR UPDATE")
            .await?,
        select_versioned: client
            .prepare("SELECT value, version FROM counters WHERE record_id = $1")
            .await?,
        update: client
            .prepare("UPDATE counters SET value = $2 WHERE record_id = $1")
            .await?,
        update_versioned: client
            .prepare(
                "UPDATE counters SET value = $2, version = version + 1 WHERE record_id = $1 AND version = $3",
            )
            .await?,
    };
    let mut picker = Picker::new(seed, w);
    let mut r = Worker::default();
    'ops: while Instant::now() < deadline {
        let rid = id(picker.next(records));
        let start = Instant::now();
        loop {
            match attempt(&mut client, mode, &s, &rid).await {
                Ok(true) => {
                    r.op_us.push(start.elapsed().as_micros() as u64);
                    r.done += 1;
                    continue 'ops;
                }
                Ok(false) => {
                    r.conflicts += 1;
                    if Instant::now() >= deadline {
                        break 'ops;
                    }
                }
                Err(e) => {
                    eprintln!("loadgen: pg worker {w}: {e}");
                    r.errors += 1;
                    continue 'ops;
                }
            }
        }
    }
    Ok(r)
}

/// `Ok(true)`: incremented; `Ok(false)`: lost a race the mode detects, retry.
async fn attempt(
    client: &mut Client,
    mode: PgMode,
    s: &Statements,
    rid: &str,
) -> Result<bool, tokio_postgres::Error> {
    match mode {
        PgMode::Unsafe => {
            let value: i64 = client.query_one(&s.select, &[&rid]).await?.get(0);
            client.execute(&s.update, &[&rid, &(value + 1)]).await?;
            Ok(true)
        }
        PgMode::ForUpdate => {
            let tx = client.transaction().await?;
            let value: i64 = tx.query_one(&s.select_for_update, &[&rid]).await?.get(0);
            tx.execute(&s.update, &[&rid, &(value + 1)]).await?;
            tx.commit().await?;
            Ok(true)
        }
        PgMode::Version => {
            let row = client.query_one(&s.select_versioned, &[&rid]).await?;
            let (value, version): (i64, i64) = (row.get(0), row.get(1));
            let updated = client
                .execute(&s.update_versioned, &[&rid, &(value + 1), &version])
                .await?;
            Ok(updated == 1)
        }
        PgMode::Serializable => {
            let result = async {
                let tx = client
                    .build_transaction()
                    .isolation_level(IsolationLevel::Serializable)
                    .start()
                    .await?;
                let value: i64 = tx.query_one(&s.select, &[&rid]).await?.get(0);
                tx.execute(&s.update, &[&rid, &(value + 1)]).await?;
                tx.commit().await
            }
            .await;
            match result {
                Ok(()) => Ok(true),
                Err(e) if e.code() == Some(&SqlState::T_R_SERIALIZATION_FAILURE) => Ok(false),
                Err(e) => Err(e),
            }
        }
    }
}

/// `--target pg --mode rmw`: seed the table, run the workers, check for lost updates. Lost
/// updates are the expected result of `unsafe` (the negative control); in any other mode they fail
/// the run.
pub async fn run(
    url: &str,
    mode: PgMode,
    concurrency: usize,
    records: usize,
    seed: u64,
    duration_s: u64,
) -> Result<(), Error> {
    let (version, plan) = setup(url, records).await?;
    println!("EVIDENCE pg server_version={version}");
    println!("EVIDENCE pg explain (records={}):\n{plan}", records);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(duration_s);
    let mut tasks = Vec::new();
    for w in 0..concurrency {
        let url = url.to_string();
        tasks.push(tokio::spawn(async move {
            worker(&url, mode, records, seed, w, deadline).await
        }));
    }
    let mut all = Worker::default();
    for t in tasks {
        let w = t.await??;
        all.done += w.done;
        all.conflicts += w.conflicts;
        all.errors += w.errors;
        all.op_us.extend(w.op_us);
    }
    let secs = started.elapsed().as_secs_f64();
    let lost = all.done as i64 - total(url).await?;
    let op = Percentiles::from(&mut all.op_us).ok_or("no operation completed")?;
    let mode_name = mode
        .to_possible_value()
        .map(|v| v.get_name().to_string())
        .unwrap_or_default();
    println!(
        "EVIDENCE loadgen target=pg pg_mode={mode_name} concurrency={} records={} duration_s={secs:.1} ops={} \
         ops_per_s={:.0} op_p50_us={} op_p99_us={} op_p999_us={} op_max_us={} retries={} \
         retries_per_op={:.3} errors={} lost_updates={lost}",
        concurrency,
        records,
        all.done,
        all.done as f64 / secs,
        op.p50,
        op.p99,
        op.p999,
        op.max,
        all.conflicts,
        all.conflicts as f64 / all.done.max(1) as f64,
        all.errors,
    );
    if lost != 0 && mode != PgMode::Unsafe {
        return Err(format!("{lost} acknowledged increments are missing").into());
    }
    Ok(())
}
