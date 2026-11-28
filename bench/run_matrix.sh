#!/usr/bin/env bash
# T3.1: build, start the server with /admin/reset (`make server-admin`), run a benchmark preset,
# stop the server. quick -> results/quick/ (replaced each time); full -> results/ (refuses to
# mix into an existing results/runs.csv). Usage: bench/run_matrix.sh quick|full
set -euo pipefail
cd "$(dirname "$0")/.."

preset="${1:-}"
case "$preset" in
  quick) out="results/quick" ;;
  full) out="results" ;;
  *) echo "usage: bench/run_matrix.sh quick|full" >&2; exit 2 ;;
esac
url="http://127.0.0.1:8080"
if curl -fsS --max-time 1 "$url/health" >/dev/null 2>&1; then
  echo "run_matrix: something already answers on $url; stop it first" >&2
  exit 1
fi
if [[ "$preset" == full && -e results/runs.csv ]]; then
  echo "run_matrix: results/runs.csv exists; move it away to start a new full matrix" >&2
  exit 1
fi
[[ "$preset" == quick ]] && rm -rf "$out"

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

start=$SECONDS
java -jar agents/target/agentguard-agents.jar matrix --preset "$preset" --url "$url" --out "$out"
echo "run_matrix: preset=$preset wall_s=$((SECONDS - start)) out=$out"
