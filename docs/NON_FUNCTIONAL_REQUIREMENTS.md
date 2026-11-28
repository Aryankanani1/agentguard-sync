# AgentGuard-Sync — Non-Functional Requirements and Non-Goals

| | |
|---|---|
| Version | 1.1 (1.0: 2026-11-01) |
| Date | 2026-11-19 |
| Companion | `REQUIREMENTS.md` (functional), `DESIGN.md`, `TASKS.md`, `learning/PROTOCOL.md` |

Part A says **how well** the system must work, with a measurable target and the way each target is measured. Part B says **what the project will not do** — so scope stays fixed for the 8-week learning build (ADR-013). v1.1 adds NFR-PERF-07, the learning requirements NFR-LEARN-01..04, and amends NG-01 and NG-10 (ADR-014).

Targets marked *(spike)* were already observed in the design spike (`evidence/T0-design-spike/EVIDENCE.md`); the real implementation must meet or beat them.

---

## Part A — Non-functional requirements

Priority key as in `REQUIREMENTS.md`: MUST / SHOULD / COULD.

### A1. Correctness — `NFR-COR`

| ID | Pri | Requirement | Target | How measured |
|---|---|---|---|---|
| NFR-COR-01 | MUST | No lost updates in checked modes under heavy contention. | 64 threads × 2,000 read-modify-write increments on one field via `field` mode with retry → final value exactly 128,000. *(spike: 128,000 / 128,000)* | Rust stress test in T1.3, release build. |
| NFR-COR-02 | MUST | The test harness can actually detect lost updates (negative control). | Same workload in `unchecked` mode ends **below** 128,000. *(spike: 28,076 — 99,924 lost)* | Same test file; asserts loss > 0. |
| NFR-COR-03 | MUST | Concurrency tests are not flaky. | All concurrency tests pass 5 consecutive runs. | `make stress` loops 5×; evidence shows 5/5. |
| NFR-COR-04 | MUST | Appends and disjoint-field writes never conflict. | 32 threads × 1,000 appends → 32,000 items, zero 409s, `cas_retries > 0`. *(spike: 32,000, 18,070 CAS retries)* | Rust stress test in T1.3. |
| NFR-COR-05 | MUST | Benchmark invariants hold. | S0, S2–S5 pass I1–I4 in 100% of matrix runs. | `runs.csv` invariant columns; T3.2 evidence. |
| NFR-COR-06 | MUST | Pure commit logic is fully unit-tested. | Every branch of `apply()` (each mode × success/conflict, each op × each kind, each validation error) has a test. | `cargo test`; branch list in T1.2 evidence. |

### A2. Performance — `NFR-PERF`

All numbers on the developer's laptop, release builds, localhost. Record the machine (CPU, cores, RAM, OS) with every measurement.

| ID | Pri | Requirement | Target | How measured |
|---|---|---|---|---|
| NFR-PERF-01 | MUST | Server commit latency is negligible next to LLM latency. | Read-modify-write commit on one hot record: p99 ≤ 2 ms at concurrency 16; report p50/p99 and throughput at 1/16/64. | `loadgen` bin (FR-B07), T1.9. |
| NFR-PERF-02 | MUST | Coordination overhead is not the bottleneck in agent runs. | Σ HTTP round-trip time ≤ 1% of Σ task time at time scale 1.0 (default latency model). | `server_time_share` metric (FR-B02) on one S5 run at time scale 1.0, 8 agents. |
| NFR-PERF-03 | MUST | Commit cost does not grow with log-field length. | 32,000 appends to one record (32 threads) complete in < 2 s, release build. *(spike: 0.39 s with persistent collections; 34 s with `Vec` clone-per-write)* | Timed test in T1.3. |
| NFR-PERF-04 | SHOULD | Memory footprint is modest. | 10,000 records × 20 fields resident < 256 MiB RSS. | `loadgen --populate`, RSS from `/proc` or `ps`, T1.9. |
| NFR-PERF-05 | SHOULD | Store microbenchmarks reported honestly. | No target. Report arcswap vs mutex at 1/4/16/64 threads, read-heavy and write-heavy, including cases where mutex wins. | Criterion, T1.8. |
| NFR-PERF-06 | MUST | Benchmarks finish in reasonable time. | `make bench-quick` ≤ 5 min; `make bench` (full matrix) ≤ 45 min at default time scale 0.05. | Wall clock in T3.1/T3.2 evidence. |
| NFR-PERF-07 | SHOULD | The router adds little latency. | Read-modify-write through the router vs direct: added p99 ≤ 1 ms at concurrency 16 (localhost); report 1/16/64. | `loadgen` via `make cluster-up`, T4.4. |

### A3. Reliability and durability — `NFR-REL`

| ID | Pri | Requirement | Target | How measured |
|---|---|---|---|---|
| NFR-REL-01 | MUST | Acknowledged commits survive a crash in `fsync` mode. | `kill -9` during a write load; after restart, every commit that got a 200 is present; state equals client ledger. | `scripts/crash_test.sh`, T1.7. |
| NFR-REL-02 | MUST | `async` mode loss window is bounded and documented. | A crash loses only the acknowledged commits not yet handed to the OS: normally less than one flush interval (default 10 ms), more if the writer thread is not scheduled in time (ADR-042). Replay recovers exactly the commits in the log file. README states this. | Same script with `--durability async`: replay = log file at the kill; loss reported. |
| NFR-REL-03 | MUST | Replay is safe with gaps. | Per record, replay stops at the first missing record version and logs a warning; it never applies a commit on top of a gap. | Unit test with a hand-crafted log containing a gap. |
| NFR-REL-04 | SHOULD | Replay is fast. | 1,000,000 log lines replay in < 10 s. | Timed test with a generated log, T1.7. |
| NFR-REL-05 | MUST | Graceful shutdown. | SIGINT/SIGTERM: stop accepting requests, flush log, exit 0. | Script in T1.7. |

### A4. Reproducibility — `NFR-REP`

| ID | Pri | Requirement | Target | How measured |
|---|---|---|---|---|
| NFR-REP-01 | MUST | All randomness is seeded. | RNG for each LLM call is derived from `(seed, agent_id, task_index, attempt_kind, attempt_no)`. S0 total tokens identical across two runs with the same seed. | Test in T2.2; check in T2.6. |
| NFR-REP-02 | MUST | Strategies see the same workload. | For a given seed, the sequence of tasks (role, record, base output length, billing delta) is identical across S0–S5. | Unit test comparing generated task lists. |
| NFR-REP-03 | MUST | One command reproduces everything. | Fresh clone → `make verify && make bench-quick && make plots` succeeds with no manual steps beyond installing Rust/Java/Python. | T3.6. |
| NFR-REP-04 | MUST | Results are reported with spread. | Every chart point = mean over 3 seeds with min–max or ± std error bars. | `plot.py`. |
| NFR-REP-05 | MUST | Runs are self-describing. | `metadata.json` holds git SHA, dirty flag, config, tool versions, machine info. | FR-B05. |

### A5. Observability — `NFR-OBS`

| ID | Pri | Requirement | Target |
|---|---|---|---|
| NFR-OBS-01 | MUST | Structured server logs via `tracing`, JSON format optional by flag, one span per request with request id, record id, mode, outcome. |
| NFR-OBS-02 | MUST | `/stats` counters (FR-S12) are cheap atomics and never take a lock on the commit path. |
| NFR-OBS-03 | MUST | Client JSONL event log: one event per GET, LLM call, commit attempt, conflict, rebase, lease wait, task end — with timestamps and token counts. |

### A6. Cost — `NFR-COST`

| ID | Pri | Requirement | Target |
|---|---|---|---|
| NFR-COST-01 | MUST | Default runs cost nothing. | Simulated LLM is the default; no network calls to model providers unless `--llm real`. |
| NFR-COST-02 | MUST (if FR-A06 built) | Real-LLM spend is capped. | `--budget-usd` (default 2.00). Runner tracks estimated spend from token counts and configured prices, and aborts the run before exceeding the cap. |
| NFR-COST-03 | MUST | Token pricing used for $ figures is configurable and labelled "illustrative" in outputs. | Default prices in config; README states they are assumptions. |

### A7. Maintainability and code quality — `NFR-MAINT`

| ID | Pri | Requirement |
|---|---|---|
| NFR-MAINT-01 | MUST | Rust: `cargo fmt --check` clean; `cargo clippy --all-targets -- -D warnings` clean. |
| NFR-MAINT-02 | MUST | Rust: no `unwrap()` / `expect()` in non-test server code except at startup/config parsing, each with a comment. Errors via `thiserror`. |
| NFR-MAINT-03 | MUST | Rust: commit logic (`apply`) is a pure function with no I/O or atomics, separate from the store and HTTP layers. |
| NFR-MAINT-04 | MUST | Java: `mvn verify` green; JUnit Jupiter tests (JUnit 5 or 6, version pinned per ADR-012); Java records for DTOs; sealed interface for strategies. |
| NFR-MAINT-05 | MUST | Java virtual threads: no `synchronized` blocks or methods around blocking I/O or sleeps (on Java 21 that pins the carrier thread). Use `ReentrantLock` / `Semaphore`. |
| NFR-MAINT-06 | MUST | Every task ends with `make verify` green and a commit whose message starts with the task ID. |
| NFR-MAINT-07 | SHOULD | Modules stay small: no source file over ~400 lines without a reason noted in `DECISIONS.md`. |

### A8. Portability — `NFR-PORT`

| ID | Pri | Requirement |
|---|---|---|
| NFR-PORT-01 | MUST | Builds and runs on Linux and macOS. Windows: not required (WSL is fine). |
| NFR-PORT-02 | MUST | Rust stable ≥ 1.85 (edition 2024). Spike verified on 1.97.0. |
| NFR-PORT-03 | MUST | Java 21 LTS (Temurin or OpenJDK), Maven 3.9+. |
| NFR-PORT-04 | MUST | Python 3.10+ with `matplotlib` and `pandas` for plots only; listed in `bench/requirements.txt`. |
| NFR-PORT-05 | MUST | Dependency versions pinned (Cargo.lock committed; exact versions in `pom.xml`). |

### A9. Security (local research tool) — `NFR-SEC`

| ID | Pri | Requirement |
|---|---|---|
| NFR-SEC-01 | MUST | Server binds `127.0.0.1` by default; binding elsewhere needs an explicit `--addr`. |
| NFR-SEC-02 | MUST | Admin endpoints are disabled unless `--enable-admin`. |
| NFR-SEC-03 | MUST | Request body limit 256 KiB and per-field limits (FR-S17) enforced before parsing large payloads. |
| NFR-SEC-04 | MUST | No secrets in the repo. API keys only from environment variables; `.env` is git-ignored. |

### A10. Honesty of claims — `NFR-DOC`

| ID | Pri | Requirement |
|---|---|---|
| NFR-DOC-01 | MUST | Banned in README, commits, and résumé text unless backed by a measured result: "millions of requests", "zero latency", "first", "novel", "solves". |
| NFR-DOC-02 | MUST | "Lock-free" is used only for the per-record commit path in the `arcswap` store (atomic pointer CAS). The record index (`DashMap`) uses sharded locks and must be described as such. |
| NFR-DOC-03 | MUST | Prior art (Kung & Robinson 1981, HTTP `If-Match`, Kubernetes `resourceVersion`, Atomix, S-Bus, CoAgent) is cited in the README. |
| NFR-DOC-04 | MUST | Simulator assumptions (latency model, rebase ratio, pricing) are listed in the README's limitations section. |

### A11. Evidence — `NFR-EVID`

| ID | Pri | Requirement |
|---|---|---|
| NFR-EVID-01 | MUST | Every task in `TASKS.md` has `evidence/<TASK-ID>.md` (template in `evidence/README.md`) with the exact commands run, verbatim (trimmed) output, commit SHA, and any deviations. |
| NFR-EVID-02 | MUST | A task checkbox is ticked only after its evidence file exists and its done-when list is satisfied. |
| NFR-EVID-03 | MUST | Evidence output is copied from real runs, never paraphrased, estimated, or invented. Trimmed output is marked with `[...]`. |

### A12. Learning — `NFR-LEARN`

The owner builds this project to learn (ADR-013). These requirements make the learning gates auditable; `scripts/learning_audit.py` (`make learning-audit`) checks them. **Deferred by ADR-018 (2026-11-27):** learning mode is off; NFR-LEARN-01..04 are not part of done until the owner turns it back on.

| ID | Pri | Requirement |
|---|---|---|
| NFR-LEARN-01 | MUST | A task box in `TASKS.md` is ticked only when every curriculum session for that task has a logged gate in `learning/LOG.md` (any result; amended by ADR-017 — gates never block building). |
| NFR-LEARN-02 | MUST | Every link given to the owner comes from `learning/RESOURCES.md` (verified links); each session gives exactly one resource (`learning/PROTOCOL.md` §4). |
| NFR-LEARN-03 | MUST | Every session logs its start and end time and lasts ≤ 180 minutes; an overrun is logged with its reason. |
| NFR-LEARN-04 | MUST | The owner's explanations and answers are saved verbatim in `learning/notes/Snn.md` for every logged session. |

---

## Part B — Non-goals (explicitly out of scope)

These are deliberate. Do not build them, even partially, without a new entry in `DECISIONS.md` approved by the project owner.

| ID | Non-goal | Why | Where it lives instead |
|---|---|---|---|
| NG-01 | Replicated storage; consensus (Raft/Paxos); moving or rebalancing data between nodes; transactions across nodes. *(Amended in v1.1, ADR-014: a stateless router that spreads records over independent single-node servers by consistent hashing — T4.4 — is in scope as a learning lab.)* | Each record still lives on exactly one node; a single node is enough to measure coordination cost. | Limitations section; HLD.md "scaling path"; etcd is the reference for replicated OCC. |
| NG-02 | Transactions spanning more than one record. | Single-record atomicity covers the CRM workload. | Future work. |
| NG-03 | Automatic read-set inference from GET traffic. | That is S-Bus's contribution; we require clients to declare read sets. | Prior-art section. |
| NG-04 | CoAgent's MTPO protocol (pre-ordered serialization, read filtering, undo/inverse operations, notifications). | Much larger scope. Our S5 is a simpler point: abort at commit + cheap repair. | Prior-art section explains the difference. |
| NG-05 | Vector databases, embeddings, retrieval ranking, or semantic contradiction detection. | Different problem (MemClaw, LatticeMind); would dilute the benchmark. | Future work. |
| NG-06 | gRPC / Tonic. | HTTP/JSON is enough; transport cost is negligible next to LLM latency (verified by NFR-PERF-02). | — |
| NG-07 | Authentication, authorization, multi-tenancy, TLS. | Local research tool (NFR-SEC). | — |
| NG-08 | Integration with real CRMs (Salesforce, HubSpot) or real customer data. | Synthetic CRM records only. | — |
| NG-09 | Web UI or live dashboard. | Static charts + markdown summary are the deliverable. | — |
| NG-10 | Docker images of our services, Kubernetes manifests, cloud deployment. *(Amended in v1.1, ADR-014: a `docker-compose.yml` that only starts the local Postgres baseline database — T4.1 — is allowed; a native Postgres install works too.)* | Not needed to reproduce results. | A Dockerfile is a COULD only after all MUSTs. |
| NG-11 | A general agent framework or plugins for LangGraph/CrewAI/AutoGen. | The Java simulator is a load generator, not a product. | — |
| NG-12 | Exactly-once delivery / idempotency keys for retried HTTP requests. | Localhost; client does not retry HTTP-level failures. Documented limitation. | Limitations section. |
| NG-13 | Claims of novelty, or of beating published results. | Positioning is implementation + reproduction (NFR-DOC). | — |
| NG-14 | Long-term memory features (summarization, TTL, forgetting). | Out of scope for concurrency control. | — |
| NG-15 | Tuning the simulator so a preferred strategy wins. | Hypotheses may be refuted; report what the data shows. | README hypotheses section. |
