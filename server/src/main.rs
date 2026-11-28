//! `agentguard-server` command line and startup (DESIGN.md §8).

use agentguard::api::{AppState, build_router};
use agentguard::store::arcswap::ArcSwapStore;
use clap::{Parser, ValueEnum};
use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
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

    /// Flush interval of the `async` durability mode, in milliseconds.
    #[arg(long, default_value_t = 10)]
    flush_interval_ms: u64,

    /// Enable `POST /admin/reset` (NFR-SEC-02).
    #[arg(long)]
    enable_admin: bool,

    /// Write logs as JSON.
    #[arg(long)]
    log_json: bool,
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
        "addr={} store={:?} durability={:?} wal_path={} flush_interval_ms={} enable_admin={} log_json={}",
        cli.addr,
        cli.store,
        cli.durability,
        cli.wal_path.display(),
        cli.flush_interval_ms,
        cli.enable_admin,
        cli.log_json,
    )
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(cli.log_json);
    if cli.store == StoreKind::Mutex {
        tracing::error!("--store mutex arrives in T1.8");
        return ExitCode::FAILURE;
    }
    if cli.durability != Durability::None {
        tracing::warn!("the commit log arrives in T1.7; running in memory only");
    }
    // ADR-021: without a log there is no previous incarnation to continue from,
    // so pick a random 63-bit one; it differs on every start.
    let incarnation = rand::random::<u64>() >> 1;
    let state =
        AppState::new(Arc::new(ArcSwapStore::new(incarnation))).with_admin(cli.enable_admin);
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
    match axum::serve(listener, build_router(state)).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("server error: {e}");
            ExitCode::FAILURE
        }
    }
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
    fn rejects_unknown_store() {
        assert!(Cli::try_parse_from(["agentguard-server", "--store", "btree"]).is_err());
    }
}
