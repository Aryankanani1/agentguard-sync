//! `agentguard-router` (DESIGN.md §16.4, T4.4): consistent-hash routing to independent nodes.

use agentguard::router::{Policy, RouterState, build_router};
use clap::Parser;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

/// Stateless consistent-hash router in front of AgentGuard nodes.
#[derive(Debug, Parser)]
#[command(name = "agentguard-router", version, about)]
struct Cli {
    /// Address to bind; loopback by default (NFR-SEC-01).
    #[arg(long, default_value = "127.0.0.1:8080")]
    addr: SocketAddr,
    /// Node base URLs, comma-separated. Static membership: changing it moves no data (NG-01).
    #[arg(long, value_delimiter = ',', required = true)]
    nodes: Vec<String>,
    /// Ring points per node.
    #[arg(long, default_value_t = 128, value_parser = clap::value_parser!(u16).range(1..))]
    vnodes: u16,
    #[arg(long, value_enum, default_value_t = Policy::Hash)]
    policy: Policy,
    /// Active health check period, in milliseconds.
    #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..))]
    health_interval_ms: u64,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let state = match RouterState::new(cli.nodes.clone(), usize::from(cli.vnodes), cli.policy) {
        Ok(state) => state,
        Err(e) => {
            eprintln!("agentguard-router: {e}");
            return ExitCode::FAILURE;
        }
    };
    state.spawn_health_checks(Duration::from_millis(cli.health_interval_ms));
    let listener = match tokio::net::TcpListener::bind(cli.addr).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("agentguard-router: cannot bind {}: {e}", cli.addr);
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "agentguard-router started: addr={} policy={} vnodes={} health_interval_ms={} nodes={}",
        cli.addr,
        cli.policy.as_str(),
        cli.vnodes,
        cli.health_interval_ms,
        cli.nodes.join(",")
    );
    let served = axum::serve(listener, build_router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agentguard-router: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid_and_nodes_split_on_commas() {
        Cli::command().debug_assert();
        let cli = Cli::try_parse_from([
            "r",
            "--nodes",
            "http://a:1,http://b:2",
            "--policy",
            "round-robin",
        ])
        .unwrap();
        assert_eq!(cli.nodes, vec!["http://a:1", "http://b:2"]);
        assert_eq!(cli.policy, Policy::RoundRobin);
        assert_eq!((cli.vnodes, cli.health_interval_ms), (128, 500));
        assert!(Cli::try_parse_from(["r"]).is_err(), "--nodes is required");
    }
}
