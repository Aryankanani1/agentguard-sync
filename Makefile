# AgentGuard-Sync — build, test and benchmark entry points (CLAUDE.md "Commands").
# Targets whose code does not exist yet print "TODO <task-id>" and exit 0 (TASKS.md T1.1).

SHELL := /bin/bash

CARGO := cargo
RUST  := --manifest-path server/Cargo.toml
MVN   := mvn -q -f agents/pom.xml

.PHONY: build test test-integration verify stress server server-admin smoke \
        bench-quick bench plots loadgen microbench crash-test \
        pg-up pg-down bench-pg cluster-up cluster-down scale learning-audit clean

build:
	$(CARGO) build --release $(RUST)
	$(MVN) package -DskipTests

test:
	$(CARGO) test $(RUST)
	$(MVN) test

verify:
	$(CARGO) fmt $(RUST) --check
	$(CARGO) clippy $(RUST) --all-targets -- -D warnings
	$(CARGO) test $(RUST)
	$(MVN) verify

learning-audit:
	python3 scripts/learning_audit.py

# Run the server on 127.0.0.1:8080 (in memory until T1.7).
server:
	$(CARGO) run --release $(RUST) --bin agentguard-server -- --addr 127.0.0.1:8080

# Same, plus POST /admin/reset (NFR-SEC-02). WAL_PATH moves the commit log (test-integration).
WAL_PATH ?= data/commits.log
server-admin:
	$(CARGO) run --release $(RUST) --bin agentguard-server -- --addr 127.0.0.1:8080 \
		--enable-admin --wal-path $(WAL_PATH)

# Java contract tests (tag `integration`) against a live server-admin (T2.1).
test-integration:
	bash scripts/test_integration.sh

# Every strategy once (S0 twice), invariants and /stats cross-check; output in results/smoke/ (T2.6).
smoke:
	bash scripts/smoke.sh

# Benchmark presets (DESIGN.md §13, T3.1): quick -> results/quick/ (12 runs), full -> results/ (144 runs).
bench-quick:
	bash bench/run_matrix.sh quick

bench:
	bash bench/run_matrix.sh full

# How many simulated agents this machine sustains, server and agents together (T5.1, ADR-043).
scale:
	bash bench/scale.sh throughput
	bash bench/scale.sh realtime

# Real-LLM calibration of the rebase/full token ratio (T2.7); needs ANTHROPIC_API_KEY or .env; costs money (cap $2).
calibrate:
	bash bench/calibrate.sh

# Charts (PNG + SVG) and SUMMARY.md from results/runs.csv only (T3.3).
plots:
	python3 bench/plot.py results

# Throwaway PostgreSQL 18 cluster in data/pg on 127.0.0.1:55432 (T4.1, ADR-034).
pg-up:
	bash scripts/pg.sh up

pg-down:
	bash scripts/pg.sh down

# 3 nodes (8081-8083, own WAL in data/node-N) behind agentguard-router on 8080 (T4.4).
cluster-up:
	bash scripts/cluster.sh up

cluster-down:
	bash scripts/cluster.sh down

# Postgres modes vs AgentGuard fsync/async, concurrency {1,16,64} x records {1,64} -> results/pg/ (T4.1).
bench-pg:
	bash bench/pg/compare.sh

# Durability: kill -9 under load (fsync x3, async), SIGTERM, restart, replay timing (T1.7).
crash-test:
	bash scripts/crash_test.sh

# Store microbenchmark: arcswap vs mutex (T1.8); summary table from criterion's JSON.
microbench:
	$(CARGO) bench $(RUST) --bench store -- --noplot
	python3 bench/criterion_summary.py server/target/criterion

# Server overhead without an LLM: rmw at 1/16/64, append, populate + RSS (T1.9).
loadgen:
	bash scripts/loadgen.sh

# Concurrency stress tests: 5 rounds, release build, one test at a time (NFR-COR-03).
stress:
	@set -o pipefail; for i in 1 2 3 4 5; do \
	  echo "== stress round $$i/5"; \
	  $(CARGO) test -q --release $(RUST) --test stress -- --nocapture --test-threads=1 2>&1 \
	    | grep -E 'EVIDENCE|test result|panicked|FAILED' || exit 1; \
	done; echo "stress: 5/5 rounds passed"

clean:
	$(CARGO) clean $(RUST)
	$(MVN) clean

# Not built yet: each prints the task that builds it.
