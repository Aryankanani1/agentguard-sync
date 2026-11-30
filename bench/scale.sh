#!/usr/bin/env bash
# T5.1: how many simulated agents one machine sustains (server and agents on this machine).
#   bench/scale.sh throughput [agents...]  LLM delay squeezed to 2–13 ms (time scale 0.001): the
#                                          task rate the agent side + server sustain flat out
#   bench/scale.sh realtime [agents...]    time scale 1.0 (2–13 s LLM latency), 2 tasks per agent
# OCC_FIELD, as many records as agents. Prints EVIDENCE lines (times in real seconds); extra JVM
# flags via JAVA_OPTS.
set -euo pipefail
cd "$(dirname "$0")/.."

mode="${1:?usage: bench/scale.sh throughput|realtime [agents...]}"
shift
case "$mode" in
  throughput) ts=0.001 tasks=4 default=(1000 5000) ;;
  realtime) ts=1.0 tasks=2 default=(10000) ;;
  *) echo "usage: bench/scale.sh throughput|realtime [agents...]" >&2; exit 2 ;;
esac
counts=("$@")
[[ ${#counts[@]} -eq 0 ]] && counts=("${default[@]}")
port=18090
url="http://127.0.0.1:$port"
cargo build --release --quiet --manifest-path server/Cargo.toml --bin agentguard-server
mvn -q -f agents/pom.xml package -DskipTests
work="$(mktemp -d)"
server/target/release/agentguard-server --addr "127.0.0.1:$port" --enable-admin --durability async \
  --wal-path "$work/commits.log" >"$work/server.log" 2>&1 &
server=$!
trap 'kill $server 2>/dev/null; wait $server 2>/dev/null; rm -rf "$work"' EXIT
scripts/wait_for_server.sh "$url" 30 >/dev/null
# Each pooled connection leaves a TIME_WAIT socket on an ephemeral port when the agents' JVM exits
# (5,000 agents -> 5,000 sockets, 30 s on macOS). Back-to-back runs would run out of ports
# ("Can't assign requested address"), so wait for them to drain first.
time_wait() { netstat -an 2>/dev/null | grep TIME_WAIT | grep -c "[.:]$port " || true; }
wait_ports() {
  for _ in $(seq 60); do [[ $(time_wait) -lt 100 ]] && return; sleep 1; done
}
echo "== machine: $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m), $(sysctl -n hw.ncpu 2>/dev/null || nproc) cores; $(uptime)"
run=0
for n in "${counts[@]}"; do
  run=$((run + 1)) # a fresh directory per run: repeating a count must not reread the first runs.csv
  out="$work/run-$run"
  wait_ports
  start=$SECONDS
  # shellcheck disable=SC2086
  java -Xmx3g ${JAVA_OPTS:-} -jar agents/target/agentguard-agents.jar run --strategy OCC_FIELD --agents "$n" \
    --records "$n" --tasks-per-agent "$tasks" --seed 1 --time-scale "$ts" --url "$url" --out "$out" \
    >"$work/console-$run.txt" 2>&1 || { echo "EVIDENCE scale mode=$mode agents=$n FAILED: $(grep -m1 'failed' "$work/console-$run.txt")"; continue; }
  python3 - "$out/runs.csv" "$mode" "$n" "$ts" "$((SECONDS - start))" "$(( $(ps -o rss= -p $server) / 1024 ))" <<'PY'
import csv, sys
r = next(csv.DictReader(open(sys.argv[1])))
mode, n, ts, wall, rss = sys.argv[2], int(sys.argv[3]), float(sys.argv[4]), sys.argv[5], sys.argv[6]
tasks, committed = int(r["tasks"]), int(r["tasks_committed"])
task_wall = float(r["makespan_s"]) * ts
inv = " ".join(f"{k}={r[k]}" for k in ("i1_balance", "i2_appends", "i3_no_stale", "i4_versions"))
print(f"EVIDENCE scale mode={mode} agents={n} committed={committed}/{tasks} task_phase_s={task_wall:.1f} "
      f"tasks_per_s={tasks / task_wall:.0f} run_wall_s={wall} conflicts={r['conflicts']} "
      f"ttc_p50_s={float(r['time_to_commit_p50_s']) * ts:.1f} ttc_p99_s={float(r['time_to_commit_p99_s']) * ts:.1f} "
      f"server_time_share={float(r['server_time_share']):.4f} server_rss_mb={rss} {inv}")
PY
  echo "   time_wait_sockets_after=$(time_wait)"
done
