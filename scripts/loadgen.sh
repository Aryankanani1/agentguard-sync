#!/usr/bin/env bash
# T1.9: server overhead without an LLM (FR-B07, NFR-PERF-01, NFR-PERF-04).
#   1. rmw on one hot record at concurrency 1, 16 and 64 for 10 s each, with the
#      default durability (async) and then with fsync for comparison
#   2. append at concurrency 16 for 10 s (async)
#   3. populate 10,000 records x 20 fields and record the server's RSS
# Prints EVIDENCE lines. Server and loadgen share this machine (localhost).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q --release --manifest-path server/Cargo.toml --bins
BIN=server/target/release
PORT=${LOADGEN_PORT:-18500}
URL=http://127.0.0.1:$PORT
WORK=$(mktemp -d)
SERVER=
trap '[ -n "$SERVER" ] && kill "$SERVER" 2>/dev/null; rm -rf "$WORK"' EXIT

start() {
  "$BIN/agentguard-server" --addr "127.0.0.1:$PORT" "$@" > "$WORK/server.log" 2>&1 &
  SERVER=$!
  scripts/wait_for_server.sh "$URL" 30 > /dev/null
}
stop() {
  kill -TERM "$SERVER"
  wait "$SERVER" || true
  SERVER=
}
rss_kb() { ps -o rss= -p "$SERVER" | tr -d ' '; }

echo "== machine: $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m), $(sysctl -n hw.ncpu 2>/dev/null || nproc) cores; $(uptime)"
for durability in async fsync; do
  start --durability "$durability" --wal-path "$WORK/$durability.log"
  for c in 1 16 64; do
    "$BIN/loadgen" --url "$URL" --mode rmw --concurrency "$c" --duration-s 10 --records 1 \
      | sed "s/^EVIDENCE loadgen/EVIDENCE loadgen durability=$durability/"
  done
  if [ "$durability" = async ]; then
    "$BIN/loadgen" --url "$URL" --mode append --concurrency 16 --duration-s 10 \
      | sed "s/^EVIDENCE loadgen/EVIDENCE loadgen durability=$durability/"
  fi
  stop
done
start --durability async --wal-path "$WORK/populate.log"
echo "EVIDENCE rss before_populate_kb=$(rss_kb)"
"$BIN/loadgen" --url "$URL" --mode populate --populate 10000 --concurrency 16
echo "EVIDENCE rss after_populate_kb=$(rss_kb) target_kb=$((256 * 1024))"
stop
echo "== done: $(uptime)"
