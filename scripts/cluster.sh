#!/usr/bin/env bash
# T4.4 (DESIGN.md §16.4): 3 AgentGuard nodes on 127.0.0.1:8081..8083 (each with its own commit log
# in data/node-N/, admin on) behind agentguard-router on 127.0.0.1:8080. PID files and logs in
# data/cluster/. Ports: ROUTER_PORT (default 8080) and NODE_PORT_BASE (default 8081; node N listens
# on NODE_PORT_BASE + N - 1) — e.g. when 8081 is taken by another dev server.
# Usage: scripts/cluster.sh up|down|start-node N|kill-node N   (kill-node is kill -9: a crash)
set -euo pipefail
cd "$(dirname "$0")/.."

bin="server/target/release"
dir="data/cluster"
router_port="${ROUTER_PORT:-8080}"
base="${NODE_PORT_BASE:-8081}"
port() { echo $((base + $1 - 1)); }
nodes="http://127.0.0.1:$(port 1),http://127.0.0.1:$(port 2),http://127.0.0.1:$(port 3)"
mkdir -p "$dir"

start_node() {
  local n="$1"
  mkdir -p "data/node-$n"
  "$bin/agentguard-server" --addr "127.0.0.1:$(port "$n")" --wal-path "data/node-$n/commits.log" \
    --enable-admin >>"$dir/node-$n.log" 2>&1 &
  echo $! >"$dir/node-$n.pid"
  scripts/wait_for_server.sh "http://127.0.0.1:$(port "$n")" 30 >/dev/null
  echo "cluster: node $n up on 127.0.0.1:$(port "$n") (pid $(cat "$dir/node-$n.pid"))"
}

stop() { # name signal
  local pidfile="$dir/$1.pid"
  if [[ -f "$pidfile" ]]; then
    kill "-$2" "$(cat "$pidfile")" 2>/dev/null || true
    rm -f "$pidfile"
  fi
}

case "${1:-}" in
  up)
    for p in "$router_port" "$(port 1)" "$(port 2)" "$(port 3)"; do
      if curl -sS --max-time 1 "http://127.0.0.1:$p/" >/dev/null 2>&1; then
        echo "cluster: something already listens on 127.0.0.1:$p; stop it or set ROUTER_PORT/NODE_PORT_BASE" >&2
        exit 1
      fi
    done
    cargo build --release --quiet --manifest-path server/Cargo.toml --bins
    for n in 1 2 3; do start_node "$n"; done
    "$bin/agentguard-router" --addr "127.0.0.1:$router_port" --nodes "$nodes" >>"$dir/router.log" 2>&1 &
    echo $! >"$dir/router.pid"
    scripts/wait_for_server.sh "http://127.0.0.1:$router_port" 30 >/dev/null
    echo "cluster: router up on 127.0.0.1:$router_port -> $nodes"
    ;;
  down)
    stop router TERM
    for n in 1 2 3; do stop "node-$n" TERM; done
    echo "cluster: down"
    ;;
  start-node)
    start_node "${2:?node number}"
    ;;
  kill-node)
    stop "node-${2:?node number}" KILL
    echo "cluster: node $2 killed (kill -9)"
    ;;
  *)
    echo "usage: scripts/cluster.sh up|down|start-node N|kill-node N" >&2
    exit 2
    ;;
esac
