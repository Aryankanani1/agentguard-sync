#!/usr/bin/env bash
# T4.1 (DESIGN.md §16.5): the read-modify-write increment against PostgreSQL in four modes and
# against AgentGuard (`fsync` and `async` durability), × concurrency {1, 16, 64} × records {1, 64},
# 10 s each, closed loop, seeded record choice. Starts the throwaway cluster (scripts/pg.sh) and
# one AgentGuard server per durability on a spare port. Output: results/pg/ (compare.csv, the raw
# EVIDENCE lines, the EXPLAIN plans, versions and settings).
set -euo pipefail
cd "$(dirname "$0")/../.."

out="results/pg"
mkdir -p "$out"
bash scripts/pg.sh up
pg_url="$(bash scripts/pg.sh url)"
cargo build --release --quiet --manifest-path server/Cargo.toml --bins
bin="server/target/release"
port="${COMPARE_PORT:-18600}"
url="http://127.0.0.1:$port"
work="$(mktemp -d)"
server=""
trap '[ -n "$server" ] && kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

raw="$out/compare.log"
{
  echo "== machine: $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m), $(sysctl -n hw.ncpu 2>/dev/null || nproc) cores; $(uptime)"
  echo "== $(postgres --version); tokio-postgres $(grep -A1 'name = "tokio-postgres"' server/Cargo.lock | sed -n 's/version = "\(.*\)"/\1/p')"
  psql "$pg_url" -Atc "SELECT name || '=' || setting FROM pg_settings WHERE name IN
    ('fsync','synchronous_commit','wal_sync_method','full_page_writes','default_transaction_isolation') ORDER BY name"
} > "$raw"

for records in 1 64; do
  for mode in unsafe for-update version serializable; do
    for c in 1 16 64; do
      "$bin/loadgen" --target pg --pg-url "$pg_url" --pg-mode "$mode" --mode rmw --records "$records" \
        --concurrency "$c" --duration-s 10 >"$work/run.txt"
      grep '^EVIDENCE loadgen' "$work/run.txt" >> "$raw"
    done
  done
done
# The read query's plan at the grid's table sizes and at 10,000 rows (each run reseeds + ANALYZEs).
for records in 1 64 10000; do
  "$bin/loadgen" --target pg --pg-url "$pg_url" --pg-mode version --records "$records" --concurrency 1 \
    --duration-s 1 | sed -n '/explain/,/^EVIDENCE loadgen/p' | grep -v '^EVIDENCE loadgen'
done > "$out/explain.txt"

for durability in fsync async; do
  "$bin/agentguard-server" --addr "127.0.0.1:$port" --durability "$durability" \
    --wal-path "$work/$durability.log" >"$work/server.log" 2>&1 &
  server=$!
  scripts/wait_for_server.sh "$url" 30 >/dev/null
  for records in 1 64; do
    for c in 1 16 64; do
      "$bin/loadgen" --target http --url "$url" --mode rmw --records "$records" --concurrency "$c" \
        --duration-s 10 | sed "s/^EVIDENCE loadgen/EVIDENCE loadgen target=agentguard durability=$durability/" >> "$raw"
    done
  done
  kill -TERM "$server"
  wait "$server" || true
  server=""
done
echo "== end: $(uptime)" >> "$raw"

python3 - "$raw" "$out/compare.csv" <<'PY'
import csv, sys
rows = []
for line in open(sys.argv[1]):
    if not line.startswith("EVIDENCE loadgen "):
        continue
    kv = dict(p.split("=", 1) for p in line.split()[2:] if "=" in p)
    pg = kv.get("target") == "pg"
    ops = int(kv["ops"])
    retries = int(kv["retries"] if pg else kv["conflicts"])
    rows.append({
        "system": "postgres" if pg else "agentguard",
        "mode": kv["pg_mode"] if pg else kv["durability"],
        "concurrency": kv["concurrency"], "records": kv["records"], "ops": ops,
        "ops_per_s": kv["ops_per_s"], "op_p50_us": kv["op_p50_us"], "op_p99_us": kv["op_p99_us"],
        "retries": retries, "retries_per_op": f"{retries / max(ops, 1):.3f}",
        "errors": kv["errors"], "lost_updates": kv["lost_updates"],
    })
with open(sys.argv[2], "w", newline="") as f:
    w = csv.DictWriter(f, fieldnames=list(rows[0]), lineterminator="\n")
    w.writeheader()
    w.writerows(rows)
print(f"compare.sh: {len(rows)} rows -> {sys.argv[2]}")
PY
