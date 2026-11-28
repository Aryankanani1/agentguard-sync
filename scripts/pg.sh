#!/usr/bin/env bash
# T4.1: a throwaway PostgreSQL cluster for the baseline (DESIGN.md §16.5, ADR-034) — created with
# the local PostgreSQL binaries in data/pg/ (git-ignored), trust auth (no password, NFR-SEC-04),
# TCP on 127.0.0.1:55432 only, so it never touches a PostgreSQL server already on 5432.
# Usage: scripts/pg.sh up|down|url
set -euo pipefail
cd "$(dirname "$0")/.."

dir="data/pg"
port="${PG_PORT:-55432}"
url="postgres://postgres@127.0.0.1:$port/postgres"
if ! command -v initdb >/dev/null || ! command -v pg_ctl >/dev/null; then
  echo "pg.sh: initdb/pg_ctl not on PATH; install PostgreSQL 18 (or add its bin/ to PATH)" >&2
  exit 1
fi

case "${1:-}" in
  up)
    if [[ ! -f "$dir/PG_VERSION" ]]; then
      mkdir -p data
      initdb -D "$dir" -U postgres --auth=trust --encoding=UTF8 --no-locale >/dev/null
    fi
    if ! pg_ctl -D "$dir" status >/dev/null 2>&1; then
      pg_ctl -D "$dir" -l "$dir/server.log" -w \
        -o "-p $port -c listen_addresses=127.0.0.1 -c unix_socket_directories=''" start >/dev/null
    fi
    echo "pg.sh: up — $(postgres --version), $url"
    ;;
  down)
    if pg_ctl -D "$dir" status >/dev/null 2>&1; then
      pg_ctl -D "$dir" -m fast -w stop >/dev/null
    fi
    echo "pg.sh: down"
    ;;
  url)
    echo "$url"
    ;;
  *)
    echo "usage: scripts/pg.sh up|down|url" >&2
    exit 2
    ;;
esac
