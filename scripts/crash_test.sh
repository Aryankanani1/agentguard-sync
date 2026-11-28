#!/usr/bin/env bash
# T1.7 durability tests against the real release server binary:
#   - kill -9 under load, 3 runs in fsync mode (no acknowledged commit may be lost)
#   - kill -9 under load in async mode (replay = the log file at the kill; loss = acked but not yet written)
#   - SIGTERM: flush the log and exit 0
#   - restart: next incarnation written durably before /health answers (ADR-021)
#   - replay of 1,000,000 generated lines (target < 10 s, NFR-REL-04)
# Each test prints EVIDENCE lines. Note: kill -9 keeps the OS page cache, so this
# proves the acknowledgement logic, not power-loss durability (DESIGN.md §15).
set -euo pipefail
cd "$(dirname "$0")/../server"
cargo test -q --release --test wal -- --ignored --nocapture --test-threads=1 2>&1 \
  | grep -E 'EVIDENCE|^test |test result|panicked|FAILED'
