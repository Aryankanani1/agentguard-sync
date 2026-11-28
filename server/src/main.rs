//! `agentguard-server` command line and startup (DESIGN.md §8).

use agentguard::api::{AppState, build_router};
use agentguard::ratelimit::RateLimiter;
use agentguard::stats::Stats;
use agentguard::store::Store;
use agentguard::store::arcswap::ArcSwapStore;
use agentguard::store::mutex::MutexStore;
use agentguard::wal::writer::{LogMode, WalWriter, open as wal_open};
use clap::{Parser, ValueEnum};
use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::FmtSpan;

/// Versioned shared-record service for concurrent AI agents.
#[derive(Debug, Parser)]
#[command(name = "agentguard-server", version, about)]
struct Cli {
    /// Address to bind; loopback by default (NFR-SEC-01).
    #[arg(long, default_value = "127.0.0.1:8080")]
    addr: SocketAddr,

    /// Record store implementation.
    #[arg(long, value_enum, default_value_t = StoreKind::Arcswap)]
    store: StoreKind,

    /// When a commit is acknowledged relative to the commit log (DESIGN.md §7).
    #[arg(long, value_enum, default_value_t = Durability::Async)]
    durability: Durability,

    /// Path of the JSON-lines commit log.
    #[arg(long, default_value = "data/commits.log")]
    wal_path: PathBuf,

    /// Flush interval of the `async` durability mode, in milliseconds (≥ 1).
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..))]
    flush_interval_ms: u64,

    /// Enable `POST /admin/reset` (NFR-SEC-02).
    #[arg(long)]
    enable_admin: bool,

    /// Write logs as JSON.
    #[arg(long)]
    log_json: bool,

    /// Commit rate limit per agent_id, tokens per second (with --rate-limit-burst; off by default).
    #[arg(long, requires = "rate_limit_burst", value_parser = clap::value_parser!(u32).range(1..))]
    rate_limit_rps: Option<u32>,

    /// Token bucket size per agent_id, 1..=4,000,000 (with --rate-limit-rps).
    #[arg(long, requires = "rate_limit_rps", value_parser = clap::value_parser!(u32).range(1..=4_000_000))]
    rate_limit_burst: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StoreKind {
    Arcswap,
    Mutex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Durability {
    None,
    Async,
    Fsync,
}

fn describe(cli: &Cli) -> String {
    format!(
        "addr={} store={:?} durability={:?} wal_path={} flush_interval_ms={} enable_admin={} log_json={} rate_limit={}",
        cli.addr,
        cli.store,
        cli.durability,
        cli.wal_path.display(),
        cli.flush_interval_ms,
        cli.enable_admin,
        cli.log_json,
        match (cli.rate_limit_rps, cli.rate_limit_burst) {
            (Some(rps), Some(burst)) => format!("{rps}/s,burst={burst}"),
            _ => "off".to_string(),
        },
    )
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(cli.log_json);
    let (store, writer, incarnation) = match open_store(&cli) {
        Ok(opened) => opened,
        Err(e) => {
            tracing::error!("cannot open the commit log {}: {e}", cli.wal_path.display());
            return ExitCode::FAILURE;
        }
    };
    let limiter = match (cli.rate_limit_rps, cli.rate_limit_burst) {
        (Some(rps), Some(burst)) => match RateLimiter::new(rps, burst) {
            Ok(limiter) => Some(Arc::new(limiter)),
            Err(e) => {
                tracing::error!("{e}");
                return ExitCode::FAILURE;
            }
        },
        _ => None, // clap's `requires` makes "only one given" an argument error
    };
    let state = AppState::new(store)
        .with_admin(cli.enable_admin)
        .with_rate_limit(limiter);
    let listener = match tokio::net::TcpListener::bind(cli.addr).await {
        Ok(listener) => listener,
        Err(e) => {
            tracing::error!("cannot bind {}: {e}", cli.addr);
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(
        "agentguard-server started: {} incarnation={incarnation}",
        describe(&cli)
    );
    let served = axum::serve(listener, build_router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await;
    // NFR-REL-05: no more requests; write, flush and fsync everything queued.
    if let Some(writer) = writer {
        writer.shutdown();
    }
    match served {
        Ok(()) => {
            tracing::info!("agentguard-server stopped cleanly");
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!("server error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Without a log: an empty store with a random 63-bit incarnation (ADR-021).
/// With one: replay it, durably start the next incarnation, then serve (T1.7).
fn open_store(cli: &Cli) -> std::io::Result<(Arc<dyn Store>, Option<WalWriter>, u64)> {
    let mode = match cli.durability {
        Durability::None => {
            let incarnation = rand::random::<u64>() >> 1;
            let store: Arc<dyn Store> = match cli.store {
                StoreKind::Arcswap => Arc::new(ArcSwapStore::new(incarnation)),
                StoreKind::Mutex => Arc::new(MutexStore::new(incarnation)),
            };
            return Ok((store, None, incarnation));
        }
        Durability::Async => LogMode::Async {
            flush_interval: Duration::from_millis(cli.flush_interval_ms),
        },
        Durability::Fsync => LogMode::Fsync,
    };
    let stats = Arc::new(Stats::default());
    let opened = wal_open(&cli.wal_path, mode, Arc::clone(&stats))?;
    for warning in &opened.replayed.warnings {
        tracing::warn!("replay: {warning}");
    }
    tracing::info!(
        lines = opened.replayed.lines,
        records = opened.replayed.records.len(),
        "replayed {}",
        cli.wal_path.display()
    );
    let (incarnation, records, wal) = (
        opened.incarnation,
        opened.replayed.records,
        opened.writer.handle(),
    );
    let store: Arc<dyn Store> = match cli.store {
        StoreKind::Arcswap => Arc::new(ArcSwapStore::with_wal(incarnation, records, wal, stats)),
        StoreKind::Mutex => Arc::new(MutexStore::with_wal(incarnation, records, wal, stats)),
    };
    Ok((store, Some(opened.writer), incarnation))
}

/// SIGINT (Ctrl-C) or SIGTERM: stop accepting connections and finish in-flight requests.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!("shutdown signal received");
}

/// `tracing` to stderr: one line per finished request span (NFR-OBS-01). Level from
/// `RUST_LOG` (default `info`); `--log-json` switches to JSON lines.
fn init_logging(json: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_span_events(FmtSpan::CLOSE)
        .with_target(false)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr);
    // try_init: if a subscriber is already set there is nothing more to do.
    let _ = if json {
        builder.json().try_init()
    } else {
        builder.try_init()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn defaults_bind_loopback_with_arcswap_and_async() {
        let cli = Cli::try_parse_from(["agentguard-server"]).unwrap();
        assert_eq!(cli.addr, "127.0.0.1:8080".parse().unwrap());
        assert_eq!(cli.store, StoreKind::Arcswap);
        assert_eq!(cli.durability, Durability::Async);
        assert_eq!(cli.wal_path, std::path::PathBuf::from("data/commits.log"));
        assert_eq!(cli.flush_interval_ms, 10);
        assert!(!cli.enable_admin);
        assert!(!cli.log_json);
    }

    #[test]
    fn rate_limit_needs_both_flags_in_range() {
        assert!(Cli::try_parse_from(["s", "--rate-limit-rps", "10"]).is_err());
        assert!(Cli::try_parse_from(["s", "--rate-limit-burst", "10"]).is_err());
        assert!(
            Cli::try_parse_from(["s", "--rate-limit-rps", "0", "--rate-limit-burst", "1"]).is_err()
        );
        assert!(
            Cli::try_parse_from([
                "s",
                "--rate-limit-rps",
                "1",
                "--rate-limit-burst",
                "4000001"
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from(["s", "--rate-limit-rps", "100", "--rate-limit-burst", "10"])
            .unwrap();
        assert_eq!(
            (cli.rate_limit_rps, cli.rate_limit_burst),
            (Some(100), Some(10))
        );
        assert_eq!(Cli::try_parse_from(["s"]).unwrap().rate_limit_rps, None);
    }

    #[test]
    fn rejects_unknown_store() {
        assert!(Cli::try_parse_from(["agentguard-server", "--store", "btree"]).is_err());
    }
}
