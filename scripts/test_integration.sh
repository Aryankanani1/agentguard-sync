#!/usr/bin/env bash
# Start the server with /admin/reset (`make server-admin`), run the Java contract tests
# tagged `integration` against it, then stop it (T2.1). Usage: scripts/test_integration.sh
set -euo pipefail
cd "$(dirname "$0")/.."

url="http://127.0.0.1:8080"
if curl -fsS --max-time 1 "$url/health" >/dev/null 2>&1; then
  echo "test-integration: something already answers on $url; stop it first" >&2
  exit 1
fi

# Build first so the health wait below does not include compile time.
cargo build --release --quiet --manifest-path server/Cargo.toml --bin agentguard-server
data_dir="$(mktemp -d)"
log="$data_dir/server.log"

# Job control gives the server its own process group, so make, cargo and the server
# can be stopped together.
set -m
make -s server-admin WAL_PATH="$data_dir/commits.log" >"$log" 2>&1 &
group=$!
set +m
stop() {
  kill -TERM -- "-$group" 2>/dev/null || true
  wait "$group" 2>/dev/null || true
  rm -rf "$data_dir"
}
trap stop EXIT

if ! scripts/wait_for_server.sh "$url" 60; then
  cat "$log" >&2
  exit 1
fi
mvn -f agents/pom.xml test -Dtest.groups=integration -Dtest.excludedGroups= -Dagentguard.url="$url"
