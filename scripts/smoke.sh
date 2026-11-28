#!/usr/bin/env bash
# T2.6 smoke run: every strategy against a fresh `make server-admin` — 4 agents x 4 tasks x
# 1 record, seed 1, time scale 0.01 — S0 twice (determinism). If S1 passes I1 and I3 at
# 4 agents it is rerun with 8 and both rows are kept. After each run /stats is saved for the
# client/server cross-check. Output: results/smoke/. Fails unless bench/smoke_table.py passes.
set -euo pipefail
cd "$(dirname "$0")/.."

url="http://127.0.0.1:8080"
if curl -fsS --max-time 1 "$url/health" >/dev/null 2>&1; then
  echo "smoke: something already answers on $url; stop it first" >&2
  exit 1
fi
cargo build --release --quiet --manifest-path server/Cargo.toml --bin agentguard-server
mvn -q -f agents/pom.xml package -DskipTests

out="results/smoke"
rm -rf "$out"
mkdir -p "$out"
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

n=0
run() { # strategy agents
  java -jar agents/target/agentguard-agents.jar run --strategy "$1" --agents "$2" --records 1 \
    --tasks-per-agent 4 --seed 1 --time-scale 0.01 --url "$url" --out "$out"
  n=$((n + 1))
  curl -fsS "$url/stats" >"$out/stats-$n.json"
}

run SERIAL 4
run SERIAL 4
run LWW 4
if python3 bench/smoke_table.py "$out" --s1-passed >/dev/null; then
  echo "smoke: S1 kept I1 and I3 at 4 agents; rerunning with 8"
  run LWW 8
fi
for s in LEASE OCC_RECORD OCC_FIELD OCC_FIELD_REBASE; do
  run "$s" 4
done
python3 bench/smoke_table.py "$out"
