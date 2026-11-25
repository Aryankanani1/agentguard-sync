#!/usr/bin/env bash
# Poll GET /health until the server answers 200, or fail after a timeout.
# Usage: scripts/wait_for_server.sh [base_url] [timeout_s]
set -euo pipefail

url="${1:-http://127.0.0.1:8080}"
timeout_s="${2:-30}"
deadline=$((SECONDS + timeout_s))

until curl -fsS --max-time 1 "$url/health" >/dev/null 2>&1; do
  if (( SECONDS >= deadline )); then
    echo "wait_for_server: $url/health not ready after ${timeout_s}s" >&2
    exit 1
  fi
  sleep 0.2
done
echo "wait_for_server: $url is up"
