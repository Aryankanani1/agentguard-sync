#!/usr/bin/env bash
# T3.2 / NFR-PERF-02: one S5 run at time scale 1.0 (real-time simulated LLM latency), 8 agents,
# 1 record, 8 tasks each, seed 1, against a fresh `make server-admin`; reports server_time_share
# (Σ HTTP round-trip time / Σ task time). Output: results/server_time_share/.
set -euo pipefail
cd "$(dirname "$0")/.."

url="http://127.0.0.1:8080"
out="results/server_time_share"
if curl -fsS --max-time 1 "$url/health" >/dev/null 2>&1; then
  echo "server_time_share: something already answers on $url; stop it first" >&2
  exit 1
fi
rm -rf "$out"
cargo build --release --quiet --manifest-path server/Cargo.toml --bin agentguard-server
mvn -q -f agents/pom.xml package -DskipTests

data_dir="$(mktemp -d)"
set -m # own process group: make, cargo and the server stop together
make -s server-admin WAL_PATH="$data_dir/commits.log" >"$data_dir/server.log" 2>&1 &
group=$!
set +m
stop() {
  kill -TERM -- "-$group" 2>/dev/null || true
  wait "$group" 2>/dev/null || true
  rm -rf "$data_dir"
}
trap stop EXIT
scripts/wait_for_server.sh "$url" 60 || { cat "$data_dir/server.log" >&2; exit 1; }

java -jar agents/target/agentguard-agents.jar run --strategy OCC_FIELD_REBASE --agents 8 --records 1 \
  --tasks-per-agent 8 --seed 1 --time-scale 1.0 --url "$url" --out "$out"
python3 -c "import csv,sys; r=next(csv.DictReader(open(sys.argv[1]))); print('server_time_share=' + r['server_time_share'], 'target<=0.01')" "$out/runs.csv"
