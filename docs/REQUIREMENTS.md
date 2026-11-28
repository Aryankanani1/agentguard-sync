# AgentGuard-Sync — Functional Requirements

| | |
|---|---|
| Version | 1.1 (1.0: 2026-11-01) |
| Date | 2026-11-19 |
| Status | Baseline for build (changes go through `docs/DECISIONS.md`). v1.1 adds the Part 4 learning labs (FR-S19, FR-S20, FR-A09, FR-R01..FR-R05, FR-D04; FR-B09 redefined) — ADR-013, ADR-014 |
| Companion docs | `NON_FUNCTIONAL_REQUIREMENTS.md` (quality targets + non-goals), `DESIGN.md` (API + algorithms), `TASKS.md` (build plan) |

---

## 1. Purpose

AgentGuard-Sync is a versioned shared-memory service for concurrent AI agents, plus a benchmark that measures what each conflict-handling strategy costs.

When several agents share a record (for example a customer profile), each one reads it, spends seconds to minutes generating with an LLM, then writes back. Without coordination, later writers silently overwrite earlier ones (*lost updates*) and agents act on outdated facts. The project:

1. Provides a Rust service that **owns** the shared records and commits every write as **one atomic compare-and-swap** of value + version, with **per-field versions** and **declared read sets**.
2. Provides Java 21 agents (virtual threads) with a **simulated LLM** that generate realistic concurrent load.
3. Compares six strategies — serial, last-write-wins, lease (lock held during generation), whole-record OCC, per-field OCC, and per-field OCC with **rebase** retries — on correctness, token cost, and latency.
4. Adds learning labs that put the same service in a wider system (Part 4, ADR-014): a PostgreSQL baseline, HTTP conditional GET with a version-validated client cache, a token-bucket rate limiter, a consistent-hash router over independent nodes, and a high-level design document. They are off or absent in the benchmark matrix.

This is an **implementation and reproduction** of 2026 research (S-Bus, CoAgent; see `DESIGN.md §14`), not a claim of novelty.

## 2. Glossary

| Term | Meaning |
|---|---|
| **Record** | A named document (e.g. `cust-1`) made of fields. Unit of atomicity. |
| **Field** | A named value in a record. Kind is `scalar` (replaced by `set`) or `log` (grown by `append`). |
| **Field version** | Counter per field; +1 on every committed write to that field. Absent field = version 0. |
| **Record version** | Counter per record; +1 on every committed commit to that record. Starts at 1 on create. |
| **Read set** | Map `field → version` the agent *used* to produce its output (e.g. the fields in its prompt). |
| **Write set** | Fields the commit's ops modify. |
| **Commit** | One request that applies 1..N ops to one record, all-or-nothing. |
| **Conflict** | Commit rejected (HTTP 409) because a declared version no longer matches. |
| **CAS retry** | Server-internal: the atomic pointer swap lost a race to another commit, so the server re-validates against the newer snapshot. **Not** a conflict. |
| **Rebase** | Client-side recovery: on conflict, ask the LLM to *revise* its existing output given only what changed, instead of regenerating from scratch. |
| **Strategy** | One of S0–S5 (§5.3): how an agent coordinates with others. |
| **Stale commit** | A commit that was *accepted* although its declared read set was out of date. Only possible in last-write-wins mode; it is how lost updates are counted. |
| **Serial baseline** | S0: agents run one at a time. Reference point for token cost and speed. |
| **Time scale** | Factor applied to simulated LLM latency so benchmarks finish faster (e.g. 0.05). Reported metrics are converted back to simulated seconds. |

## 3. Actors

| Actor | Description |
|---|---|
| **Agent** | A Java virtual thread playing one role (§5.2) against the service. |
| **Benchmark runner** | Java program that launches agents for one configuration, collects metrics, checks invariants. |
| **Developer / operator** | Runs builds, tests, benchmarks; reads results. |

## 4. Priority key

- **MUST** — required for the project to be considered done.
- **SHOULD** — expected; may be cut only with a recorded decision in `DECISIONS.md`.
- **COULD** — stretch; do only after all MUST items are done and verified.

Every requirement has an ID. Tasks in `TASKS.md` reference these IDs, and evidence files prove them.

---

## 5. Requirements

### 5.1 Record service (Rust) — `FR-S`

| ID | Pri | Requirement | Acceptance criteria |
|---|---|---|---|
| FR-S01 | MUST | **Create record.** `POST /records` creates a record with initial fields (each with a kind and value). | Returns 201 with `record_version = 1`; every initial field has version 1. Creating an existing id returns 409 `already_exists`. |
| FR-S02 | MUST | **Read record.** `GET /records/{id}` returns all fields with value, kind, version, `updated_by`, and the record version. Supports `?fields=a,b` and `?log_tail=N` (default 20) to limit the response. | Unknown id → 404. Returned versions are from one consistent snapshot (never a mix of two commits). |
| FR-S03 | MUST | **Atomic commit.** `POST /records/{id}/commit` validates and applies all ops as **one atomic step**: the new snapshot is built from the current snapshot and installed with a single compare-and-swap. There is no separate "validate" call. | A commit's ops are either all visible or none visible. Concurrency stress test (NFR-COR-01) shows zero lost updates. |
| FR-S04 | MUST | **Commit modes.** The request selects a mode: `unchecked` (last-write-wins), `record` (expected record version), `field` (per-field expected versions + read set), `lease` (caller must hold a valid lease). | Each mode behaves exactly as specified in `DESIGN.md §5`; unit tests cover every mode × outcome. |
| FR-S05 | MUST | **Versioning.** Maintain a version per field and per record as defined in the glossary. | After N commits to a record: `record_version = 1 + N`; each field version = initial + number of committed writes touching it (invariant I4). |
| FR-S06 | MUST | **Field kinds and ops.** `set` replaces a scalar (with `expected_version`); `append` adds an item to a log field. **Appends never conflict.** | `set` on a log field or `append` on a scalar → 400 `kind_mismatch`. 32 threads appending to one record never get a 409 (NFR-COR-04). |
| FR-S07 | MUST | **Read-set validation.** In `field` mode, the commit is rejected if any field in `read_set` has a different current version, even if that field is not being written. | Test: agent reads `phone@1`, another agent sets phone → first agent's commit writing only `draft` with `read_set {phone:1}` returns 409 naming `phone`. |
| FR-S08 | MUST | **Useful conflict response.** A 409 lists every conflicting field with expected version, current version, current value, and `updated_by`, plus the current record version. | A client can rebase using only the 409 body, with no extra GET (verified in T2.4 tests). |
| FR-S09 | MUST | **CAS retries are invisible.** If the compare-and-swap loses a race, the server re-validates against the new snapshot and retries internally; it returns 409 only if the caller's declared versions actually changed. | Disjoint-field writers under contention get zero 409s; `cas_retries_total` counter > 0 proves the race happened. |
| FR-S10 | MUST | **Leases (pessimistic baseline).** `POST /records/{id}/lease` grants an exclusive, time-limited lease; `DELETE /records/{id}/lease/{lease_id}` releases it. `lease`-mode commits require a valid, unexpired lease held by the same `agent_id`. | Second acquirer gets 423 `locked` with `held_by` and `retry_after_ms`. Expired lease can be taken over. Commit with a missing/expired/foreign lease → 423 `lease_invalid`. |
| FR-S11 | MUST | **Stale-commit accounting.** In every mode, if a request carries a `read_set` and the commit is accepted although the read set was out of date, the response sets `"stale": true` and `stale_commits_total` increments. | In the LWW stress test, `stale_commits_total > 0`; in all checked modes it stays 0 (invariant I3). |
| FR-S12 | MUST | **Stats.** `GET /stats` returns counters: commits and conflicts per mode, CAS retries, stale commits, leases granted/denied/expired, record count, log bytes written. | Counters match client-side counts within the same run (checked in T2.6 smoke). |
| FR-S13 | MUST | **Durability.** Committed changes are appended to a JSON-lines commit log. On startup the server replays the log. Durability mode `none` / `async` / `fsync` is configurable. | Recovery test (T1.7): state after restart equals state before shutdown. `fsync`: every acknowledged commit survives `kill -9`. |
| FR-S14 | MUST | **Admin reset.** `POST /admin/reset` clears all records and counters (and truncates the log). Only enabled with `--enable-admin`. | Without the flag → 404. Benchmark runner uses it between runs. |
| FR-S15 | MUST | **Health.** `GET /health` → 200 `ok`. | Used by scripts to wait for startup. |
| FR-S16 | SHOULD | **Pluggable store.** The record store is behind a trait with two implementations: `arcswap` (default, lock-free per-record commit path) and `mutex` (one `Mutex` per record) selected by `--store`. | Both pass the same test suite; microbenchmark compares them (FR-B08). |
| FR-S17 | MUST | **Input limits and validation.** Reject malformed or oversized requests: ≤ 32 ops per commit; each field at most once per commit; field names `^[a-z][a-z0-9_]{0,63}$`; scalar ≤ 16 KiB; log item ≤ 4 KiB; body ≤ 256 KiB. | 400 `bad_request` / 413 `payload_too_large` with a message naming the rule. |
| FR-S18 | MUST | **Error format.** All errors are JSON `{"error": "<code>", "message": "..."}` with codes listed in `DESIGN.md §3.7`. | Integration tests assert code + status for each error path. |
| FR-S19 | SHOULD | **Conditional GET.** `GET /records/{id}` returns `ETag: "<incarnation>.<record_version>"` (ADR-021). A request whose `If-None-Match` matches the current ETag gets `304 Not Modified` with no body (`DESIGN.md §16.1`). | Tests: ETag on every 200; exact, list, `W/`-prefixed and `*` matches → 304 with ETag and empty body; after a commit the old ETag → 200 with the new ETag. |
| FR-S20 | SHOULD | **Rate limiting.** Optional token bucket per `agent_id` on commits (`--rate-limit-rps`, `--rate-limit-burst`; off by default). Over the limit → 429 `rate_limited` with `Retry-After` and `retry_after_ms`; `/stats` counts `rate_limited_total` (`DESIGN.md §16.3`). | Pure-function tests with a fake clock (burst, refill, cap, timestamp wrap); HTTP 429 test; 16 threads on one agent for 1 s admit ≤ burst + rate × elapsed + 1; with the limiter off, loadgen results match T1.9 within noise. |
| FR-S21 | MUST | **Incarnation.** Every response that carries versions (create, GET, commit 200 and 409) also carries the node's `incarnation`, which changes on every start and on `/admin/reset`. Commits send it back; in `record`/`field` mode a commit from another incarnation gets 409 with one `@incarnation` entry (ADR-021). | Tests: old incarnation → 409 `@incarnation` in both checked modes; accepted and `stale` in `unchecked`/`lease` with a read set; reset changes it (T1.6); a restart uses the logged maximum + 1, written before serving (T1.7). |

### 5.2 Agent simulator (Java 21) — `FR-A`

| ID | Pri | Requirement | Acceptance criteria |
|---|---|---|---|
| FR-A01 | MUST | **Typed API client** for every endpoint in §5.1, using `java.net.http.HttpClient` and Jackson, with request/response DTOs as Java records. | Contract test against a live server covers create, get, all commit modes, 409 body parsing, leases, stats. |
| FR-A02 | MUST | **One virtual thread per agent** via `Executors.newVirtualThreadPerTaskExecutor()`. | Runner can start 16 agents; thread dump/log shows virtual threads. |
| FR-A03 | MUST | **Five CRM roles** with declared read and write sets: `email`, `billing`, `tier`, `enrichment`, `notes` (table in `DESIGN.md §9.1`). Roles are assigned round-robin in that order. | Unit test: each role's ops only touch its declared write set; its read set equals the fields used in its prompt. |
| FR-A04 | MUST | **LLM interface + simulated implementation.** `LlmClient.complete(prompt)` returns text, input/output token counts, and latency. `SimulatedLlm` uses the latency/token model in `DESIGN.md §9.3`, sleeps `latency × time_scale`, and is seeded per `(seed, agent, task, attempt)` so every strategy sees identical draws. | Same seed → identical token counts for S0 across runs. Unit tests for the model's ranges. |
| FR-A05 | MUST | **Rebase call.** `LlmClient.rebase(previousOutput, changedFields)` models a cheaper revision (`DESIGN.md §9.4`); output tokens = full output × `rebase_output_ratio` (default 0.3). | Unit test: rebase tokens < full tokens for same task; ratio configurable. |
| FR-A06 | COULD | **Real LLM mode** via LangChain4j (`ChatModel`), API key from environment, with a hard budget cap (NFR-COST-02). | Calibration run (FR-B10) completes under the cap and records measured tokens. |
| FR-A07 | MUST | **Deterministic templated outputs** that embed the values read (e.g. the email draft contains the tier and balance it saw). | Unit test: output text changes when an input field value changes. |
| FR-A08 | MUST | **Ledger.** Every committed op (from 200 responses) is recorded client-side: record, field, op, delta/value, agent, task, timestamps. | Ledger is the input to invariant checks I1, I2, I4. |
| FR-A09 | SHOULD | **Version-validated client cache.** Optional LRU cache in `ApiClient` (`--client-cache-size N`, default 0 = off): GETs send `If-None-Match`; 304 → cached body; 200 → replace. Hits and misses go to the event log and the run summary (`DESIGN.md §16.2`). | LRU unit tests (eviction order, recency on get, 16 virtual threads, no `synchronized`); integration test of the 304 path; S0 smoke `tokens_total` identical with cache on and off; S5 smoke with cache on passes I1–I4. |

### 5.3 Strategies — `FR-C`

Every strategy runs the same per-task loop: read → generate → commit, and differs only in coordination and conflict recovery. Details in `DESIGN.md §10`.

| ID | Pri | Strategy | Behaviour |
|---|---|---|---|
| FR-C01 | MUST | **S0 `SERIAL`** | A global gate lets one agent task run at a time across all agents, in round order (task 0 of every agent, then task 1, …; ADR-031). Commits use `field` mode (never conflict). Baseline for token cost and speed. |
| FR-C02 | MUST | **S1 `LWW`** | `unchecked` mode, sends its read set for stale accounting only. Never retries. Expected to break invariants (negative control). |
| FR-C03 | MUST | **S2 `LEASE`** | Acquire lease → read → generate → commit (`lease` mode) → release. Poll on 423 every 50 ms (scaled). Lease TTL 120 s (scaled). |
| FR-C04 | MUST | **S3 `OCC_RECORD`** | `record` mode. On 409: re-read, **full regenerate**, resubmit. (Equivalent to Kubernetes `resourceVersion`.) |
| FR-C05 | MUST | **S4 `OCC_FIELD`** | `field` mode with read set. On 409: re-read, **full regenerate**, resubmit. Ablation: isolates the effect of per-field versioning. |
| FR-C06 | MUST | **S5 `OCC_FIELD_REBASE`** | `field` mode with read set. On 409: **rebase** using the 409 body (no full regenerate, no GET), update versions of the conflicting fields, resubmit. |
| FR-C07 | MUST | **Retry policy.** Max 6 attempts per task (1 + 5 retries). OCC retries add 0–10 ms jitter (scaled). A task that exhausts attempts is recorded as `failed` with its tokens counted. | Failed tasks appear in metrics; no task loops forever (unit test with an always-409 fake). |

### 5.4 Benchmark harness — `FR-B`

| ID | Pri | Requirement | Acceptance criteria |
|---|---|---|---|
| FR-B01 | MUST | **Run configuration** via CLI flags: strategy, agents, records, tasks per agent, seed, time scale, latency/token model parameters, rebase ratio, server URL, output dir. | `--help` lists all flags with defaults; config is echoed into run metadata. |
| FR-B02 | MUST | **Per-run metrics** (definitions in `DESIGN.md §11`): tasks completed/failed, commits, conflicts, retries, rebase calls, full regenerations, input/output/total tokens, token cost ratio vs S0, makespan, speedup vs S0, time-to-commit p50/p95/p99, lease wait time, server time share, stale commits, balance drift. | One CSV row per run with all columns; JSONL event log per run. |
| FR-B03 | MUST | **Invariant checks per run** — I1–I4 from §6 — with pass/fail and details in the CSV row. | S1 fails I1 or I3 at ≥ 4 agents on 1 record; S0, S2–S5 pass all. |
| FR-B04 | MUST | **Matrix runner.** Strategies S0–S5 × agents {2, 4, 8, 16} × shared records {1, 4} × seeds {1, 2, 3}, tasks per agent 8. Also a `quick` matrix (agents {2, 8}, records {1}, seed {1}). | `make bench` / `make bench-quick` produce `results/` from a clean server state each run (admin reset). |
| FR-B05 | MUST | **Outputs:** `results/runs.csv`, `results/events/<run-id>.jsonl`, `results/metadata.json` (git SHA, timestamp, OS, CPU, Rust/Java versions, full config). | Files present after `make bench-quick`; metadata includes git SHA. |
| FR-B06 | MUST | **Charts** (PNG + SVG) from `runs.csv`: (1) token cost ratio vs agents, per strategy; (2) p95 time-to-commit vs agents; (3) speedup vs serial; (4) conflicts per task; (5) invariant pass/fail matrix. Plus a generated markdown summary table. | `make plots` regenerates all charts from CSV only. |
| FR-B07 | MUST | **Server overhead measurement** without any LLM: a Rust load generator doing read-modify-write commits at concurrency 1/16/64 reports throughput and latency p50/p99. | Numbers recorded in evidence; used to support NFR-PERF-01/02. |
| FR-B08 | SHOULD | **Store microbenchmark** (criterion): `arcswap` vs `mutex` store, threads 1/4/16/64, read-heavy (90/10) and write-heavy (10/90). | Criterion report + summary table in evidence. No predetermined winner. |
| FR-B09 | SHOULD | **Postgres baseline** (redefined in v1.1, ADR-014): `loadgen --target pg` runs the FR-B07 read-modify-write workload directly against PostgreSQL in four modes — `unsafe` (read then write, no lock: negative control), `for-update` (row lock), `version` (`UPDATE … WHERE version = $v`, retry on 0 rows), `serializable` (retry on SQLSTATE 40001) — and compares them with AgentGuard (`fsync` and `async`) on the same grid (`DESIGN.md §16.5`). | `unsafe` loses updates; the other three lose none; `EXPLAIN` shows a primary-key index scan; comparison table (throughput, p50, p99, retries per op) with fairness caveats. Not part of the agent matrix. |
| FR-B10 | COULD | **Calibration:** with real LLM mode, measure actual rebase-vs-full output token ratio on ≥ 20 tasks; record it and optionally rerun the matrix with the measured ratio. | Evidence shows measured ratio and cost. |

### 5.5 Documentation — `FR-D`

| ID | Pri | Requirement | Acceptance criteria |
|---|---|---|---|
| FR-D01 | MUST | **README** covering: problem, prior art (with links), design summary, how to build/run/reproduce, results (charts + table), hypotheses H1–H5 and which held, limitations, non-goals. | Reviewed in T3.5; reproduction steps work on a fresh clone (T3.6). |
| FR-D02 | MUST | **Traceable numbers.** Every number in the README comes from a file in `results/` or `evidence/`, referenced next to it. | Claims audit in T3.6 lists each number → source; zero untraced numbers. |
| FR-D03 | SHOULD | **CoAgent comparison table:** our measured token-cost and speedup ratios for OCC / lease / repair-style strategies next to CoAgent's published ratios, with workload differences stated. | Table present in README; differences explained, not hidden. |
| FR-D04 | SHOULD | **High-level design document** `docs/HLD.md` (`DESIGN.md §16.6`): components, request flows, data placement, failure modes, CAP placement, a capacity estimate from our measured numbers, and the scaling path. | Every number cites a file in `results/` or `evidence/`; every failure mode says how it was observed or "not tested". |

### 5.6 Router (learning lab) — `FR-R`

A stateless router that spreads records over independent single-node servers (ADR-014). No replication, no data migration (NG-01).

| ID | Pri | Requirement | Acceptance criteria |
|---|---|---|---|
| FR-R01 | SHOULD | **Consistent-hash routing.** `agentguard-router --nodes … --vnodes 128` forwards every `/records/{id}…` request (and `POST /records` by its body `id`) to the owner node on a hash ring with virtual nodes and a hash that is stable across restarts (`DESIGN.md §16.4`). | Same key → same owner across restarts (fixed test vectors); requests via the router land on the owner node. |
| FR-R02 | SHOULD | **Health checks.** Active `GET /health` checks with hysteresis (down after 3 failures, up after 2 successes) plus passive marking on connection errors. If a key's owner is down, the router returns 503 `node_unavailable` with `Retry-After` and **never** sends the request to another node. | Kill one node: its keys get 503 within 2 s, other keys keep working; restart it: WAL replay, keys served again. |
| FR-R03 | SHOULD | **Ring properties measured.** For 10,000 keys: fraction of keys that move when a 4th node joins 3 (ring vs `hash % N`), and max/mean node load. | Ring moves 15–35% of keys, modulo ≥ 60%; max/mean reported (target ≤ 1.3 at 128 vnodes). |
| FR-R04 | SHOULD | **Round-robin negative control.** `--policy round-robin` ignores ownership; a scripted create/get/commit sequence through it must fail (404 or diverging versions across nodes), while `hash` passes the same sequence. | Test asserts the failure for round-robin and success for hash. |
| FR-R05 | SHOULD | **Router overhead and stats.** `GET /router/stats` (per-node health and request counts, 503 count); `POST /admin/reset` fans out to every node; loadgen `rmw` through the router vs direct at concurrency 1/16/64. | Added p99 reported (NFR-PERF-07). |

---

## 6. Correctness invariants

Checked automatically after every benchmark run (FR-B03) unless noted.

| ID | Invariant | Expected |
|---|---|---|
| **I1** | **Balance conservation:** for each record, `final balance = initial balance + Σ committed billing deltas` (from ledger); same for `lifetime_value`. `balance_drift` = difference. | Holds for S0, S2–S5. S1 is expected to violate it under contention. |
| **I2** | **Append completeness:** for each record, `notes` length = initial + number of committed appends; every appended item appears exactly once. | Holds for **all** strategies (server-side append is atomic even in LWW). |
| **I3** | **No stale commits:** server `stale_commits_total = 0`. | Holds for S0, S2–S5. S1 expected > 0 under contention. |
| **I4** | **Version accounting:** `record_version = 1 + commits on that record`; each field version = initial + committed writes touching that field. | Holds for all strategies. |
| **I5** | **Recovery:** state rebuilt from the log equals the pre-shutdown state for all acknowledged commits (`fsync` mode). | Checked by the recovery test (T1.7), not per run. |

## 7. Hypotheses the benchmark tests

These are predictions, not requirements. The README must report each as supported, refuted, or inconclusive, with the data.

- **H1** Whole-record OCC (S3) token cost ratio vs serial grows with the number of agents.
- **H2** Per-field OCC (S4) has fewer conflicts and lower token cost than S3 on the mixed CRM workload.
- **H3** Rebase (S5) has lower token cost than S4 at ≥ 4 agents on 1 record.
- **H4** Lease (S2) has token cost close to serial (≈ 1.0×) but low speedup, because agents wait for each other's LLM calls.
- **H5** LWW (S1) is fastest but violates I1/I3.

## 8. Definition of done (project)

- [ ] All MUST requirements implemented, each with an evidence file referenced from `TASKS.md`.
- [ ] `make verify` passes on a fresh clone.
- [ ] `make bench` completes; charts and summary regenerate from `results/runs.csv`.
- [ ] Invariants: S0, S2–S5 pass I1–I4 in every run; S1 demonstrably fails at high contention.
- [ ] README complete; claims audit shows zero untraced numbers.
- [ ] Every SHOULD item either done or deferred with a reason in `DECISIONS.md`.
- [ ] ~~Learning audit passes~~ — deferred by ADR-018 (learning mode off).
