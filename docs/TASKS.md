# AgentGuard-Sync — Build Plan (evidence-gated)

Rules (from `CLAUDE.md`):
- Order: the first unchecked task whose dependencies are checked; Part 4 runs before T3.5/T3.6. T4.5 (HLD) is done together with the owner (ADR-018).
- A box is ticked **only** when every "Done when" item is true and `evidence/<ID>.md` exists with real command output (template: `evidence/README.md`). Learning gates no longer apply (ADR-018).
- Each task (or slice) ends with `make verify` green and a commit `"<ID>: <summary>"` (slice: `"<ID> (k/n): <summary>"`).
- Requirement IDs (FR-*, NFR-*, NG-*) refer to `REQUIREMENTS.md` and `NON_FUNCTIONAL_REQUIREMENTS.md`.

## Progress

- [x] T0 Design spike (done 2026-11-01 — `evidence/T0-design-spike/EVIDENCE.md`)
- **Part 1 — Rust service** (curriculum S01–S16)
- [x] T1.1 Repo scaffold, Makefile, verify pipeline (done 2026-11-25 — `evidence/T1.1.md`; gate S01 PASS)
- [x] T1.2 Data model + pure `apply()` with full unit tests (done 2026-11-27 — `evidence/T1.2.md`)
- [x] T1.3 Store trait + ArcSwapStore + concurrency stress tests (done 2026-11-27 — `evidence/T1.3.md`)
- [x] T1.4 HTTP API (create/get/commit/health) + error model + limits (done 2026-11-27 — `evidence/T1.4.md`)
- [x] T1.5 Leases + `lease` mode (done 2026-11-27 — `evidence/T1.5.md`)
- [x] T1.6 Stats, stale-commit accounting, tracing (done 2026-11-27 — `evidence/T1.6.md`)
- [x] T1.7 WAL durability, replay, crash test (done 2026-11-27 — `evidence/T1.7.md`)
- [x] T1.8 MutexStore + criterion microbenchmark (done 2026-11-27 — `evidence/T1.8.md`)
- [x] T1.9 Load generator + server overhead + memory (done 2026-11-27 — `evidence/T1.9.md`)
- **Part 2 — Java agents** (S17–S25)
- [x] T2.1 Maven project + ApiClient + contract tests (done 2026-11-27 — `evidence/T2.1.md`)
- [x] T2.2 TokenModel + SimulatedLlm (seeded, time-scaled) (done 2026-11-27 — `evidence/T2.2.md`)
- [x] T2.3 Roles, task generator, prompts, ops builders, seed data (done 2026-11-27 — `evidence/T2.3.md`)
- [x] T2.4 Strategies S0–S5 + retry policy (done 2026-11-27 — `evidence/T2.4.md`)
- [x] T2.5 Runner, ledger, metrics, invariant checker, outputs, CLI (done 2026-11-27 — `evidence/T2.5.md`)
- [x] T2.6 Smoke run of all strategies (done 2026-11-27 — `evidence/T2.6.md`)
- [x] T2.7 (COULD) Real LLM via LangChain4j + calibration — after the 8-week curriculum (done 2026-11-28 — `evidence/T2.7.md`)
- **Part 3 — Benchmark and write-up** (S26–S28, S38–S39)
- [x] T3.1 Matrix runner + presets + metadata (done 2026-11-27 — `evidence/T3.1.md`)
- [x] T3.2 Run full matrix (done 2026-11-28 — `evidence/T3.2.md`)
- [x] T3.3 Charts + summary table (done 2026-11-28 — `evidence/T3.3.md`)
- [x] T3.4 Hypotheses H1–H5 + CoAgent comparison (done 2026-11-28 — `evidence/T3.4.md`)
- [x] T3.5 README (done 2026-11-28 — `evidence/T3.5.md`)
- [x] T3.6 Final verification + claims audit (done 2026-11-28 — `evidence/T3.6.md`; learning audit deferred, ADR-018)
- **Part 4 — Learning labs: database, caching, rate limiting, load balancing, HLD** (S29–S37)
- [x] T4.1 Postgres baseline (isolation, locking, indexes) (done 2026-11-28 — `evidence/T4.1.md`)
- [x] T4.2 Conditional GET + version-validated client cache (done 2026-11-28 — `evidence/T4.2.md`)
- [x] T4.3 Token-bucket rate limiter (done 2026-11-28 — `evidence/T4.3.md`)
- [x] T4.4 Consistent-hash router + health checks + load-balancing lab (done 2026-11-28 — `evidence/T4.4.md`)
- [x] T4.5 High-level design document (`docs/HLD.md`) (done 2026-11-28 — `evidence/T4.5.md`)
- **Part 5 — After completion: single-machine scale** (no curriculum session; ADR-043)
- [x] T5.1 Single-machine agent scale + agent-side profile (done 2026-11-30 — `evidence/T5.1.md`)

---

## T0 — Design spike ✅

Already done. Proved the commit algorithm (`DESIGN.md §4`) compiles and holds invariants under contention, pinned crate versions, and found the O(n²) append problem (fixed with `imbl`). See `evidence/T0-design-spike/EVIDENCE.md`. The spike code is **reference only**; build the real server in `server/`.

---

## Part 1 — Rust service

### T1.1 — Repo scaffold, Makefile, verify pipeline
- **Covers:** NFR-MAINT-01/04/06, NFR-PORT-02..05, NFR-SEC-04
- **Depends on:** —
- **Build:**
  - `git init`; `.gitignore` (target/, agents/target/, data/, results/events/, .env, __pycache__).
  - `server/` cargo package `agentguard` (edition 2024) with `src/main.rs`, `src/lib.rs`; add crates from `DESIGN.md §8`; commit `Cargo.lock`.
  - `agents/` Maven project, Java 21, groupId `dev.agentguard`, artifactId `agentguard-agents`, shaded/fat jar `agents/target/agentguard-agents.jar`, JUnit Jupiter (JUnit 6 is the current line and runs on Java 17+). Pin exact dependency versions (Jackson, JUnit; check what resolves and record it in `DECISIONS.md`, ADR-012).
  - `bench/requirements.txt` (`matplotlib`, `pandas`), `scripts/wait_for_server.sh` (poll `/health`, timeout 30 s).
  - `Makefile` targets: `build`, `test`, `test-integration`, `verify`, `stress`, `server`, `server-admin`, `smoke`, `bench-quick`, `bench`, `plots`, `loadgen`, `microbench`, `crash-test`, `pg-up`, `pg-down`, `bench-pg`, `cluster-up`, `cluster-down`, `learning-audit`, `clean`. Targets whose code doesn't exist yet print `TODO <task-id>` and exit 0. `learning-audit` runs `python3 scripts/learning_audit.py` (already in the kit).
  - Commit the `learning/` folder as it is.
  - `make verify` = `cargo fmt --check` + `cargo clippy --all-targets -- -D warnings` + `cargo test` + `mvn -q -f agents/pom.xml verify`.
- **Done when:**
  - [x] `make build` and `make verify` succeed on an empty skeleton.
  - [x] `cargo run -p agentguard -- --help` prints the CLI (flags may be stubs).
  - [x] Tree matches `CLAUDE.md` repo layout.
- **Evidence:** `tree -L 2 -I target`, output of `make verify`, `rustc --version`, `java -version`, `mvn -v`.

### T1.2 — Data model + pure `apply()`
- **Covers:** FR-S03 (logic), FR-S04, FR-S05, FR-S06, FR-S07, FR-S08 (content), FR-S11 (stale flag), FR-S17 (op-level rules), NFR-COR-06, NFR-MAINT-03
- **Depends on:** T1.1
- **Build:** `model.rs` (types + serde DTOs exactly as `DESIGN.md §2–3`), `apply.rs` implementing `DESIGN.md §4` pseudocode with `imbl` collections. No atomics, no I/O.
- **Done when:**
  - [x] Unit tests for every branch: each mode × {match, mismatch}; read-set mismatch on unwritten field; set on absent field with expected 0; append to absent field; `kind_mismatch` both ways; duplicate field in ops; > 32 ops; invalid field name; oversize scalar/log item; conflict list deduplication; `stale` true only in `unchecked`/`lease` with stale read set; version increments (record +1, each touched field +1); `updated_by` set.
  - [x] JSON round-trip tests for the request/response DTOs against the examples in `DESIGN.md §3.4`.
  - [x] `make verify` green.
- **Evidence:** `cargo test apply -- --nocapture` output; a table in the evidence file mapping each branch above → test name.

### T1.3 — Store trait + ArcSwapStore + stress tests
- **Covers:** FR-S03, FR-S09, NFR-COR-01..04, NFR-PERF-03
- **Depends on:** T1.2
- **Build:** `store/mod.rs` trait `Store { create, get, commit, reset }`; `store/arcswap.rs` with the CAS loop from `DESIGN.md §4`; `cas_retries` counter (temporary atomic; moves to `stats.rs` in T1.6). Port the spike's tests to `tests/stress.rs` and make them generic over `Store`.
- **Done when:**
  - [x] RMW stress: 64 threads × 2,000 → final exactly 128,000 (prints `EVIDENCE` line with conflicts and CAS retries).
  - [x] LWW negative control: same workload in `unchecked` ends < 128,000.
  - [x] Appends: 32 threads × 1,000 → 32,000 items, zero conflicts, CAS retries > 0, wall time < 2 s (release).
  - [x] Stale read-set test passes.
  - [x] `make stress` runs the stress tests 5× in release mode: 5/5 pass.
- **Evidence:** full `make stress` output (EVIDENCE lines from all 5 rounds), timing of the append test.

### T1.4 — HTTP API
- **Covers:** FR-S01, FR-S02, FR-S03, FR-S04 (except lease), FR-S08, FR-S15, FR-S17, FR-S18, FR-S21 (wire format), NFR-SEC-01, NFR-SEC-03, NFR-MAINT-02
- **Depends on:** T1.3
- **Build:** `api.rs` with axum 0.8 routes `GET /health`, `POST /records`, `GET /records/{id}` (with `fields`, `log_tail`), `POST /records/{id}/commit`; error mapping per `DESIGN.md §3.7`; `tower-http` body limit 256 KiB; `main.rs` CLI with `--addr` (default `127.0.0.1:8080`) and `--store`.
- **Done when:**
  - [x] Integration tests (`tests/http_api.rs`, using `tower::ServiceExt::oneshot` on `build_router`) for: create 201 / 409; get 200 / 404 / field filter / log_tail; commit 200 in each non-lease mode; 409 body has all FR-S08 fields; every error code in §3.7 except lease ones.
  - [x] `grep -rn "unwrap()\|expect(" server/src` shows only test code or commented startup uses (NFR-MAINT-02).
  - [x] Create, GET, commit-200 and 409 bodies carry `incarnation` (ADR-021); a commit with another incarnation gets 409 `@incarnation`.
  - [x] Manual check: server running, `curl` transcript showing a create, a successful commit, and a 409 with its body.
  - [x] `make verify` green.
- **Evidence:** test output; curl transcript (commands + responses).

### T1.5 — Leases
- **Covers:** FR-S10, FR-S04 (`lease` mode)
- **Depends on:** T1.4
- **Build:** `lease.rs` per `DESIGN.md §6`; routes `POST /records/{id}/lease`, `DELETE /records/{id}/lease/{lease_id}`; `lease`-mode check in store commit.
- **Done when:**
  - [x] Tests: acquire 200; second acquirer 423 with `held_by` and `retry_after_ms`; release 204; release wrong id 404; expired lease taken over (use short TTL, e.g. 50 ms) and `expired` counter increments; `lease` commit with valid lease 200; missing / foreign / expired lease 423 `lease_invalid`.
  - [x] Concurrency test: 16 threads each do acquire→RMW→release 200 times with `lease` mode → no lost updates.
- **Evidence:** test output including the concurrency test's final value.

### T1.6 — Stats, stale accounting, tracing
- **Covers:** FR-S11, FR-S12, FR-S14, NFR-OBS-01, NFR-OBS-02, NFR-SEC-02
- **Depends on:** T1.5
- **Build:** `stats.rs` (atomics only), `GET /stats` per `DESIGN.md §3.6`, `POST /admin/reset` behind `--enable-admin`, `tracing` spans per request (request id, record id, mode, outcome), `--log-json`.
- **Done when:**
  - [x] Test: after a scripted sequence (k commits per mode, c conflicts, s stale LWW commits), `/stats` matches exactly.
  - [x] Test: `/admin/reset` returns 404 without the flag; with it, clears records, leases, counters, and starts a new incarnation (ADR-021).
  - [x] Sample log lines show request spans.
- **Evidence:** test output; one `/stats` JSON; 3 sample log lines.

### T1.7 — WAL durability, replay, crash test
- **Covers:** FR-S13, NFR-REL-01..05
- **Depends on:** T1.6
- **Build:** `wal.rs` per `DESIGN.md §7`: writer task, `none|async|fsync`, contiguous-ack rule for `fsync`, replay with gap rule, graceful shutdown. `scripts/crash_test.sh`: start server (`fsync`), run loadgen-lite (or curl loop) that records acknowledged commits, `kill -9` mid-load, restart, compare state with acknowledged commits. Repeat with `async` and report loss.
- **Done when:**
  - [x] Unit tests: replay of a valid log rebuilds identical snapshots; log with a gap stops at the gap and warns; out-of-order lines for one record replay correctly.
  - [x] Unit test for contiguous-ack: rv 18 arriving before rv 17 is acked only after 17 is durable.
  - [x] `make crash-test` (fsync): 0 acknowledged commits missing over 3 runs.
  - [x] `async` run: loss reported (count) and ≤ one flush interval of commits.
  - [x] SIGTERM → exit code 0, log flushed.
  - [x] Write-error test (injected failing writer, ADR-020): after a log write error, commits return 503 `storage_unavailable` without changing state, and GET still returns 200.
  - [x] Replay timing for 1,000,000 generated lines recorded (target < 10 s, SHOULD).
  - [x] Restart test: the new incarnation = largest in the log + 1, and its `start` line is fsynced before the server answers `/health` (ADR-021). Writer runs on a dedicated OS thread with one fsync per batch (ADR-022).
- **Evidence:** test output; crash test output for fsync ×3 and async ×1; replay timing.

### T1.8 — MutexStore + microbenchmark
- **Covers:** FR-S16, FR-B08, NFR-PERF-05, NFR-DOC-02
- **Depends on:** T1.3 (can run in parallel with T1.4–T1.7)
- **Build:** `store/mutex.rs`; run the full store test suite against both stores; `benches/store.rs` (criterion) with threads 1/4/16/64 × read-heavy 90/10 and write-heavy 10/90 on 1 hot record and on 64 records.
- **Done when:**
  - [x] Both stores pass all store and stress tests.
  - [x] `make microbench` produces a criterion report; evidence has a summary table (ops/s per config, both stores), including any configs where mutex wins.
- **Evidence:** test output for both stores; summary table; machine info.

### T1.9 — Load generator, server overhead, memory
- **Covers:** FR-B07, NFR-PERF-01, NFR-PERF-04
- **Depends on:** T1.6
- **Build:** `src/bin/loadgen/main.rs` + `http.rs` (reqwest + tokio; a directory so T4.1 can add `pg.rs`): modes `rmw` (GET → field commit with retry on 409), `append`, `populate N` (create N records × 20 fields). Reports throughput, p50/p99 latency, conflicts, CAS retries (from `/stats`).
- **Done when:**
  - [x] `make loadgen` runs `rmw` on 1 hot record at concurrency 1, 16, 64 for 10 s each; p99 at concurrency 16 ≤ 2 ms (or the miss is reported honestly with analysis).
  - [x] `populate 10000`: RSS recorded (target < 256 MiB).
  - [x] Final balance check after `rmw` shows no lost updates.
- **Evidence:** loadgen output table; RSS measurement; machine info.

---

## Part 2 — Java agents

### T2.1 — Maven project + ApiClient + contract tests
- **Covers:** FR-A01, NFR-MAINT-04
- **Depends on:** T1.6
- **Build:** DTO records mirroring `DESIGN.md §3`; `ApiClient` (create, get, commit, acquireLease, releaseLease, stats, reset, health) with `java.net.http.HttpClient`; `ApiException(status, code, body)`; 409 parsed into `ConflictResponse`.
- **Done when:**
  - [x] Contract tests (tagged `integration`, run by `make test-integration` which starts the server via `make server-admin` and `scripts/wait_for_server.sh`) cover every endpoint and every mode, including parsing a real 409 and a real 423.
  - [x] `mvn verify` runs unit tests without a server; integration tests run only under the integration target.
- **Evidence:** test output from both targets.

### T2.2 — TokenModel + SimulatedLlm
- **Covers:** FR-A04, FR-A05, NFR-REP-01, NFR-COST-01
- **Depends on:** T2.1
- **Build:** `TokenModel` and `SimulatedLlm` per `DESIGN.md §9.3–9.4`; per-call seed from `(seed, agent_id, task_index, kind, attempt_no)`; sleep `latency × time_scale` with `Thread.sleep` (virtual-thread friendly).
- **Done when:**
  - [x] `SimulatedLlm` is the default `LlmClient`; no provider network calls without `--llm real` (NFR-COST-01).
  - [x] Tests: same inputs → identical tokens/latency; latency within model bounds over 10,000 draws; rebase tokens < full tokens; ratio configurable; `time_scale` 0.01 sleeps ≈ 1% of latency (tolerance test).
- **Evidence:** test output; a 5-row sample table of (role, full tokens, rebase tokens, latency).

### T2.3 — Workload: roles, task generator, prompts, ops, seed data
- **Covers:** FR-A03, FR-A07, NFR-REP-02
- **Depends on:** T2.2
- **Build:** `Role` enum with read/write sets per `DESIGN.md §9.1`; `TaskGenerator` per §9.2; `PromptBuilder` (only read-set fields go in the prompt); `OpsBuilder` (ops from role + generated output + current values); `SeedData` (creates `--records` customers with deterministic initial values).
- **Done when:**
  - [x] Tests: each role's ops touch only its write set; the prompt contains exactly its read-set fields; task list for a seed is identical across strategies; output text changes when a read value changes.
- **Evidence:** test output; first 10 generated tasks for seed 1 with 8 agents.

### T2.4 — Strategies S0–S5 + retry policy
- **Covers:** FR-C01..FR-C07, FR-S08 (client use)
- **Depends on:** T2.3
- **Build:** sealed `Strategy` interface + six implementations per `DESIGN.md §10`; `RetryPolicy` (max 6 attempts, jitter 0–10 ms scaled).
- **Done when:**
  - [x] Unit tests with a fake `ApiClient`: S3/S4 re-GET and full-regenerate on 409; S5 does **no** GET and **no** full regenerate on 409, only rebase, and resubmits with updated versions — except for a 409 with `*` or `@incarnation`, where it re-GETs and regenerates (ADR-021); `ApiClient` retries 429/503 with exponential backoff and full jitter, honouring `Retry-After` (ADR-022); S2 polls on 423 and always releases (also on exception); S1 never retries; always-409 fake → task fails after 6 attempts; S0 never runs two tasks at once (concurrency assertion).
- **Evidence:** test output; one event-log excerpt per strategy from the fake runs.

### T2.5 — Runner, ledger, metrics, invariants, outputs, CLI
- **Covers:** FR-A02, FR-A08, FR-B01, FR-B02, FR-B03, FR-B05 (single run), NFR-OBS-03, NFR-MAINT-05
- **Depends on:** T2.4
- **Build:** `Runner` (virtual-thread executor, one agent per thread), `Ledger`, `MetricsCollector` (metrics per `DESIGN.md §11`, time in simulated seconds), `InvariantChecker` (I1–I4 per `DESIGN.md §12`), `CsvWriter`, `EventLog` (JSONL), `Main run …` CLI with `--help`.
- **Done when:**
  - [x] `java -jar agents/target/agentguard-agents.jar run --strategy OCC_FIELD_REBASE --agents 4 --records 1 --tasks-per-agent 4 --seed 1 --time-scale 0.01` completes, appends a CSV row, writes a JSONL event log.
  - [x] Grep shows no `synchronized` in `agents/src/main` (NFR-MAINT-05).
  - [x] `--help` lists all flags with defaults.
- **Evidence:** the command + its console output; the CSV header + row; first 10 JSONL events; grep output.

### T2.6 — Smoke run of all strategies
- **Covers:** FR-B03, NFR-COR-05 (early check), NFR-REP-01, FR-S12 (cross-check)
- **Depends on:** T2.5
- **Build:** `make smoke`: server with admin; for each S0–S5: reset, run 4 agents × 4 tasks × 1 record, seed 1, time scale 0.01.
- **Done when:**
  - [x] S0, S2–S5 pass I1–I4.
  - [x] S1 fails I1 or I3 (if it passes, rerun with 8 agents and record both).
  - [x] Two S0 runs with seed 1 have identical `tokens_total`.
  - [x] Server `/stats` commit/conflict counts equal the client counts for each run.
- **Evidence:** smoke output table (strategy, tokens, conflicts, I1–I4, stats match).

### T2.7 — (COULD) Real LLM + calibration
- **Not in the 8-week curriculum** — do it afterwards with the same gate loop (add session S41+ to `learning/CURRICULUM.md`).
- **Covers:** FR-A06, FR-B10, NFR-COST-02, NFR-COST-03
- **Depends on:** T2.6 and all Part 3 MUST tasks
- **Build:** `LangChainLlm` per `DESIGN.md §9.5`; `--llm real --llm-provider … --budget-usd 2.00`; calibration command running ≥ 20 tasks with forced conflicts, measuring rebase/full output token ratio.
- **Done when:**
  - [x] Calibration finishes under budget; measured ratio recorded; `DECISIONS.md` entry on whether to change the default 0.3.
- **Evidence:** run output, spend, measured ratio, LangChain4j version.

---

## Part 3 — Benchmark and write-up

### T3.1 — Matrix runner + presets + metadata
- **Covers:** FR-B04, FR-B05, NFR-REP-05, NFR-PERF-06
- **Depends on:** T2.6
- **Build:** `Main matrix --preset quick|full`: per (seed, agents, records) run S0 first, then S1–S5, admin reset before each run; fill `token_cost_ratio` and `speedup` from the S0 row. `bench/run_matrix.sh <preset>`: build, start server (`--enable-admin`), wait for health, run matrix, stop server. Write `results/metadata.json`.
- **Done when:**
  - [x] `make bench-quick` finishes in ≤ 5 min and writes `runs.csv` (12 rows), events, metadata.
- **Evidence:** wall time; `runs.csv` (12 rows); `metadata.json`.

### T3.2 — Run full matrix
- **Covers:** FR-B04, NFR-COR-05, NFR-PERF-02, NFR-PERF-06
- **Depends on:** T3.1
- **Build:** `make bench`. Also one S5 run at time scale 1.0, 8 agents, 1 record for `server_time_share` (NFR-PERF-02).
- **Done when:**
  - [x] 144 rows; S0, S2–S5 pass I1–I4 in 100% of rows; wall time ≤ 45 min (or reported).
  - [x] `server_time_share` ≤ 1% at time scale 1.0 (or reported honestly).
  - [x] `results/` committed (except large event logs if > 50 MB; then keep a sample + note).
- **Evidence:** wall time; invariant pass counts per strategy; server_time_share run output.

### T3.3 — Charts + summary table
- **Covers:** FR-B06, NFR-REP-04
- **Depends on:** T3.2
- **Build:** `bench/plot.py` reads only `results/runs.csv`; charts per FR-B06 with mean and min–max over seeds; `results/SUMMARY.md` table (strategy × agents × records → token ratio, speedup, p95, conflicts/task, invariants).
- **Done when:**
  - [x] `make plots` regenerates 5 charts (PNG + SVG) and `SUMMARY.md` from CSV alone.
  - [x] Each chart opened and checked (axes labelled with units, legend, error bars).
- **Evidence:** list of files; `SUMMARY.md` content; note confirming each chart was viewed.

### T3.4 — Hypotheses + CoAgent comparison
- **Covers:** FR-D03, REQUIREMENTS §7, NG-15
- **Depends on:** T3.3
- **Build:** `results/ANALYSIS.md`: for H1–H5, verdict (supported / refuted / inconclusive) with the exact numbers and CSV filters used. Table comparing our OCC / lease / rebase ratios with CoAgent's published ratios (`DESIGN.md §14`) and listing workload differences.
- **Done when:**
  - [x] Every verdict cites numbers that can be recomputed from `runs.csv` (include the pandas snippet).
  - [x] Refuted hypotheses are reported as refuted, not reworded.
- **Evidence:** `ANALYSIS.md`; the snippet's output.

### T3.5 — README
- **Covers:** FR-D01, FR-D02, NFR-DOC-01..04
- **Depends on:** T3.4, T4.5
- **Build:** `README.md` sections: Problem · Prior art (links) · Design (diagram, modes, commit algorithm, lock-free scope stated precisely) · Strategies · Results (charts, SUMMARY table, hypotheses) · Learning labs (T4.1–T4.4 results, link to `docs/HLD.md`) · Reproduce (exact commands) · Limitations (`DESIGN.md §15` + simulator assumptions) · Non-goals · License.
- **Done when:**
  - [x] Every number has a source reference (file path) next to it.
  - [x] No banned phrases (NFR-DOC-01): grep result is empty.
- **Evidence:** grep output for banned phrases; list of numbers → sources.

### T3.6 — Final verification + claims audit
- **Covers:** NFR-REP-03, FR-D02, NFR-EVID-01/02/03, NFR-PORT-01, NFR-MAINT-07, NFR-LEARN-01/02/03/04, REQUIREMENTS §8
- **Depends on:** T3.5
- **Build:** fresh clone into a temp dir; run `make verify && make bench-quick && make plots`; run `/verify` command (`.claude/commands/verify.md`).
- **Done when:**
  - [x] Fresh clone run succeeds; OS recorded. If both Linux and macOS are available, run on both; otherwise note which OS was not tested (NFR-PORT-01).
  - [x] Evidence files contain only real output — no placeholders (NFR-EVID-03).
  - [x] Source files over ~400 lines listed, each split or justified in `DECISIONS.md` (NFR-MAINT-07).
  - [x] Every checked task has an evidence file with a commit SHA that exists in `git log`.
  - [x] Requirement coverage table: every MUST FR/NFR → task → evidence file; SHOULDs done or deferred in `DECISIONS.md`.
  - [x] Claims audit: 0 untraced README numbers.
  - [ ] `make learning-audit` passes (deferred, ADR-018); SKIPPED gates, overruns and still-open weak topics are listed in the evidence.
- **Evidence:** fresh-clone transcript; coverage table; claims audit result; learning audit output.

---

## Part 4 — Learning labs (database, caching, rate limiting, load balancing, HLD)

In the curriculum these run between T3.4 and T3.5 (S29–S37). Specs: `DESIGN.md §16`. All are off or absent in the benchmark matrix (ADR-014).

### T4.1 — Postgres baseline
- **Covers:** FR-B09, NFR-SEC-04
- **Depends on:** T1.9
- **Build:** per `DESIGN.md §16.5` — `docker-compose.yml` (or native Postgres 18), `bench/pg/schema.sql`, `src/bin/loadgen/pg.rs` with `--target pg --pg-url --pg-mode unsafe|for-update|version|serializable`, `make pg-up` / `pg-down` / `bench-pg`, `results/pg/compare.csv`. Pin `tokio-postgres`.
- **Done when** (S29 = items 1–3, S31 = items 4–6):
  - [x] 1. Postgres is up and seeded; `EXPLAIN` of the read query shows an index scan on the primary key.
  - [x] 2. `unsafe` at concurrency 16 on 1 record loses updates (count > 0) — negative control.
  - [x] 3. `for-update` loses 0 updates at concurrency 1/16/64.
  - [x] 4. `version` and `serializable` lose 0 updates; retries are counted; `serializable` retries only on SQLSTATE 40001.
  - [x] 5. Comparison table (throughput, p50, p99, retries per op) for the four modes and AgentGuard `fsync`/`async` on the grid concurrency {1, 16, 64} × records {1, 64}, with machine info.
  - [x] 6. Fairness caveats written next to the table (durability settings, connections, round trips).
- **Evidence:** `EXPLAIN` output; lost-update counts per mode; the comparison table; Postgres and `tokio-postgres` versions.

### T4.2 — Conditional GET + version-validated client cache
- **Covers:** FR-S19, FR-A09
- **Depends on:** T2.6
- **Build:** server per `DESIGN.md §16.1` (S32); Java `VersionedRecordCache`, conditional GET in `ApiClient`, `--client-cache-size` per §16.2 (S33).
- **Done when:**
  - [x] Rust tests: `ETag` = `"<incarnation>.<record_version>"` on every 200; exact, list, `W/`-prefixed and `*` matches → 304 with `ETag` and empty body; non-matching → 200; after a commit the old ETag → 200 with the new ETag.
  - [x] curl transcript: 200 → 304 → commit → 200.
  - [x] Java tests: LRU evicts the least recently used entry at capacity; `get` refreshes recency; 16 virtual threads with no lost or corrupt entries; no `synchronized`.
  - [x] Integration test: the second GET of an unchanged record is a 304 and returns the cached body.
  - [x] Smoke: S0 `tokens_total` identical with the cache on and off (same seed); S5 with the cache on passes I1–I4; hit/miss totals reported.
- **Evidence:** test output; curl transcript; smoke comparison table.

### T4.3 — Token-bucket rate limiter
- **Covers:** FR-S20
- **Depends on:** T1.6
- **Build:** `ratelimit.rs` per `DESIGN.md §16.3` (pure `take()` + `AtomicU64` CAS per agent), flags, 429 + `Retry-After`, `rate_limited_total`, Java `RateLimitedException`.
- **Done when:**
  - [x] Pure tests with a fake clock: a burst of B is admitted and request B+1 is limited with the right `retry_after_ms`; after 1/R s one more is admitted; tokens never exceed B; timestamp wrap-around near `u32::MAX` handled.
  - [x] HTTP test: 429 body + `Retry-After` header; other agents are unaffected.
  - [x] Concurrency test: 16 threads on one agent for 1 s with R = 100, B = 10 → admitted ≤ B + R × elapsed + 1.
  - [x] Limiter off by default: `make loadgen` results within noise of the T1.9 evidence (or the difference reported).
- **Evidence:** test output; a 429 curl transcript; admitted counts.

### T4.4 — Consistent-hash router, health checks, load-balancing lab
- **Covers:** FR-R01..FR-R05, NFR-PERF-07
- **Depends on:** T1.7, T1.9
- **Build:** per `DESIGN.md §16.4` — `ring.rs`, `router.rs`, `src/bin/router.rs`, `scripts/cluster.sh`, `make cluster-up` / `cluster-down`. S35 = ring + forwarding + cluster script; S36 = health checks, policies, stats, demos, overhead.
- **Done when:**
  - [x] Ring tests: fixed test vectors (same key → same owner across restarts); 10,000 keys: moved fraction when a 4th node joins 3 is 15–35% for the ring and ≥ 60% for `hash % N`; max/mean node load reported (target ≤ 1.3 at 128 vnodes).
  - [x] Forwarding test: create, get and commit through the router land on the owner node (checked by asking the nodes directly).
  - [x] Failure demo: kill one node → its keys get 503 `node_unavailable` within 2 s while other keys keep working; restart it → WAL replay → its keys are served again (transcript).
  - [x] Round-robin negative control: a scripted create/get/commit sequence fails through `--policy round-robin` (404 or diverging versions) and passes through `hash` (test asserts both).
  - [x] Overhead: loadgen rmw via the router vs direct at concurrency 1/16/64; added p99 reported (NFR-PERF-07: ≤ 1 ms at 16).
- **Evidence:** test output; failure-demo transcript; ring measurements; overhead table.

### T4.5 — High-level design document
- **Covers:** FR-D04
- **Depends on:** T4.1, T4.2, T4.3, T4.4
- **Build:** `docs/HLD.md` with the nine sections in `DESIGN.md §16.6` (Mermaid diagrams; numbers from `results/` and `evidence/`).
- **Done when:**
  - [x] Every number cites a file in `results/` or `evidence/`.
  - [x] Every component named in a diagram exists in the repo (file or binary).
  - [x] Every failure mode states the expected behaviour and how it was observed (test or demo) or "not tested".
- **Evidence:** list of numbers → source files; list of diagram components → repo paths.

---

## Part 5 — After completion: single-machine scale

Added on 2026-11-30, after the owner asked how many agents one machine runs and chose to skip a 100,000-agent test (ADR-043). The benchmark matrix and its results are unchanged: with at most 16 agents, nothing added here comes into play.

### T5.1 — Single-machine agent scale + agent-side profile
- **Covers:** HLD §8 (capacity), NFR-PERF-02 (context only: its target is 8 agents)
- **Depends on:** T3.2, T4.5
- **Build:** `bench/scale.sh` + `make scale` (OCC_FIELD, as many records as agents; a flat-out mode with the LLM delay squeezed to milliseconds and a real-time mode at time scale 1.0); a JFR profile of the agent JVM; change only measured hot spots; name the limits found.
- **Done when:**
  - [x] A JFR profile of a 5,000-agent flat-out run names the agent-side hot spots with their sample shares.
  - [x] Every change has before/after numbers from the same command in the same session with I1–I4 passing; a change that does not help is not kept and is reported.
  - [x] Real-time runs from 10,000 agents upward: the largest count measured that commits every task with I1–I4 passing, and the limit that stopped larger runs (or where scaling bends).
  - [x] HLD §8 and the README cite the measured numbers next to the arithmetic estimate.
  - [x] `make verify` green.
- **Evidence:** profile attribution; `EVIDENCE scale` lines; machine info and load.
