# AgentGuard-Sync — Decision Log

Short architecture decision records. Add a new entry whenever you change a requirement, pick between options, defer a SHOULD, or deviate from `DESIGN.md`. Never edit an accepted entry's decision; supersede it with a new one.

Template:

```
## ADR-NNN — <title>
- Date / Status: YYYY-MM-DD / Proposed | Accepted | Superseded by ADR-MMM
- Context: <what forced the choice>
- Decision: <what we do>
- Consequences: <trade-offs, what it rules out>
- Evidence: <file/test/measurement that supports it>
```

---

## ADR-001 — The server owns the data; check and write are one atomic CAS
- Date / Status: 2026-11-01 / Accepted
- Context: The original idea was a Rust "watcher" that validated version tokens while Java wrote the data separately. That is a check-then-act race: agent A validates v1→v2; before A writes, agent B reads the old data with version 2, validates 2→3, and writes on stale data — a lost update.
- Decision: The Rust service stores the values. `commit` validates against a snapshot and installs the new snapshot with one compare-and-swap. No separate validate endpoint exists.
- Consequences: Clients never write data anywhere else. All correctness lives in one place (`apply` + store commit loop).
- Evidence: `evidence/T0-design-spike` — RMW stress 128,000/128,000.

## ADR-002 — Per-field versions and declared read sets
- Date / Status: 2026-11-01 / Accepted
- Context: A single version per record rejects writes that touch different fields (enrichment vs billing). Checking only the written fields misses stale *inputs* (email draft based on an old tier).
- Decision: Every field has a version; `field`-mode commits validate the declared `read_set` plus each `set` op's expected version. Appends never conflict.
- Consequences: Agents must declare what they read; under-declaring is a documented limitation. Automatic read-set inference (S-Bus) is a non-goal (NG-03).
- Evidence: spike test `stale_read_set_is_rejected`; `disjoint_fields_never_conflict` (32,000 appends, 0 conflicts).

## ADR-003 — Snapshot CAS with `arc-swap`; honest lock-free scope
- Date / Status: 2026-11-01 / Accepted
- Context: The plan wants a lock-free hot path, but an `AtomicU64` can't hold a record, and a concurrent map is not lock-free.
- Decision: Each record is `Arc<ArcSwap<Snapshot>>`; commits build a new immutable snapshot and `compare_and_swap` the pointer. Record index is `DashMap` (sharded locks). A `MutexStore` exists for comparison.
- Consequences: "Lock-free" may only describe the per-record commit path (NFR-DOC-02). Losing a CAS race triggers re-validation, not a 409.
- Evidence: spike — 6,093 internal CAS retries in the RMW test with 0 lost updates.

## ADR-004 — Persistent collections (`imbl`) for snapshots
- Date / Status: 2026-11-01 / Accepted
- Context: Clone-on-write with `Vec`/`BTreeMap` copies the whole record per commit; log fields make appends O(n²).
- Decision: `imbl::OrdMap` for fields, `imbl::Vector` for log values.
- Consequences: Extra dependency; cheap snapshot clones.
- Evidence: spike — 32,000 appends: 33.99 s with `Vec` → 0.39 s with `imbl` (same machine, release build).

## ADR-005 — HTTP/JSON with Axum, not gRPC
- Date / Status: 2026-11-01 / Accepted
- Context: The original plan mentioned gRPC/Tonic. Agent tasks take seconds; transport cost is microseconds.
- Decision: HTTP/JSON (axum 0.8). gRPC is a non-goal (NG-06).
- Consequences: Simpler tooling on both sides (curl-debuggable). NFR-PERF-02 checks the overhead claim.
- Evidence: to be confirmed by T1.9 and T3.2 (`server_time_share`).

## ADR-006 — Simulated LLM by default, seeded per task and attempt
- Date / Status: 2026-11-01 / Accepted
- Context: Real LLM calls for 144 runs would cost money and add noise; strategies must face identical work to compare fairly.
- Decision: `SimulatedLlm` with a latency/token model; RNG seeded by `(seed, agent, task, kind, attempt)`. Real LLM is optional (FR-A06) for calibration.
- Consequences: Results depend on model assumptions (listed in README limitations).
- Evidence: NFR-REP-01/02 tests in T2.2/T2.3.

## ADR-007 — Serial baseline and an ablation strategy
- Date / Status: 2026-11-01 / Accepted
- Context: To claim that per-field versioning *and* rebase each help, their effects must be separated; ratios need a common reference.
- Decision: S0 SERIAL is the reference for token cost and speed. S4 OCC_FIELD (per-field, full regenerate) sits between S3 and S5 as an ablation.
- Consequences: Six strategies instead of four; matrix is 144 runs.
- Evidence: —

## ADR-008 — Single node with WAL and contiguous-ack fsync
- Date / Status: 2026-11-01 / Accepted
- Context: In-memory only loses everything on restart. Commits on one record can reach the WAL channel out of order.
- Decision: JSON-lines WAL; `none|async|fsync`. In `fsync`, ack rv *k* only after all rv < *k* of that record are durable. Replay sorts per record and stops at gaps.
- Consequences: No replication (NG-01). `async` has a bounded loss window.
- Evidence: to be produced by T1.7 crash tests.

## ADR-009 — Headline metric: token cost ratio vs serial
- Date / Status: 2026-11-01 / Accepted
- Context: Raw requests/second measures the wrong thing for LLM agents; CoAgent reports token cost relative to serial execution.
- Decision: `token_cost_ratio = tokens_total / tokens_total(S0)`, plus speedup vs S0 and p95 time-to-commit.
- Consequences: Directly comparable (with caveats) to CoAgent's published ratios.
- Evidence: —

## ADR-010 — Positioning: implementation and reproduction, not novelty
- Date / Status: 2026-11-01 / Accepted
- Context: S-Bus (May 2026) and CoAgent (June 2026) already published HTTP OCC middleware for agents and the OCC-vs-repair token comparison.
- Decision: The README presents the project as an implementation of 2026 research with per-field merging and a reproduction on a CRM workload; prior art cited.
- Consequences: Banned-phrase list (NFR-DOC-01); hypotheses may be refuted and must be reported as such.
- Evidence: prior-art table in `DESIGN.md §14`.

## ADR-011 — No `synchronized` around blocking work in virtual threads
- Date / Status: 2026-11-01 / Accepted
- Context: On Java 21, a virtual thread blocked inside `synchronized` pins its carrier thread (fixed only in later JDKs), which would distort concurrency results.
- Decision: Use `ReentrantLock` / `Semaphore` / concurrent collections; no `synchronized` in `agents/src/main`.
- Consequences: Checked by grep in T2.5.
- Evidence: —

## ADR-012 — Java library versions pinned at T1.1
- Date / Status: 2026-11-01 / Accepted 2026-11-25 (T1.1)
- Context: Maven Central was unreachable from the environment that wrote these docs, so Java versions could not be verified.
- Decision: At T1.1, resolve the latest stable Jackson, JUnit (Jupiter API; JUnit 6 is the current major line and requires Java 17+, so it runs on Java 21 — use it unless a plugin forces JUnit 5), and (at T2.7) LangChain4j 1.x on the developer machine; record exact versions here and mark this ADR Accepted.
- Resolved 2026-11-25 from Maven Central metadata (latest non-alpha/beta/RC), pinned in `agents/pom.xml`:
  - Jackson **3.3.0** (`tools.jackson.core:jackson-databind`). Jackson 3 is the current major line; the latest 2.x was 2.23.0. Jackson 3 uses the `tools.jackson.*` packages and unchecked exceptions; annotations stay in `com.fasterxml.jackson.annotation`.
  - JUnit **6.1.3** (`org.junit:junit-bom`, artifact `junit-jupiter`). No plugin forced JUnit 5.
  - Plugins: clean 3.5.0, resources 3.5.0, compiler 3.16.0 (`release` 21), surefire 3.6.1, jar 3.5.1, shade 3.6.2 (fat jar `agents/target/agentguard-agents.jar`), install 3.2.0.
  - LangChain4j: still open, resolved at T2.7.
- Consequences: If T2.7 adds LangChain4j, it brings Jackson 2.x transitively. The two lines use different packages, so they coexist on the classpath; only the jar grows.
- Evidence: `evidence/T1.1.md`.

## ADR-013 — Learning mode: every session ends with a gate
- Date / Status: 2026-11-19 / Accepted (owner's request); blocking rules superseded by ADR-017; learning mode turned off by ADR-018
- Context: The owner wants to learn — concurrency, databases, caching, load balancing, LLD/HLD, research papers, AI systems — not ship code they can't explain. Claude Code writes the code, so understanding has to be checked explicitly.
- Decision: The build runs as 40 three-hour sessions over 8 weeks (`learning/CURRICULUM.md`, 5 sessions a week). Each session: build one slice → one verified resource from `learning/RESOURCES.md` → the owner explains the code → six questions (3 basic, 2 interview, 1 code). PASS = explain-back ≥ 3/4 and quiz ≥ 5/6; otherwise retry, then OPEN (no new code until a re-gate passes). Tasks are ticked only after their gates pass (NFR-LEARN-01..04). Mock interviews at S10, S20, S30, S40. Rules: `learning/PROTOCOL.md`.
- Consequences: 8 weeks instead of 3; smaller build slices; T2.7 (real LLM), an MCP server and a real-agent study move to after the curriculum. Every link the owner gets is pre-verified, so Claude Code never invents URLs. The owner can skip a gate only with an exact phrase, and every skip is logged and audited.
- Evidence: `make learning-audit` output in T3.6.

## ADR-014 — Part 4 learning labs; NG-01 and NG-10 amended; FR-B09 redefined
- Date / Status: 2026-11-19 / Accepted (owner's request)
- Context: The owner's learning path includes databases, caching, rate limiting, load balancing and HLD. The core benchmark (one node, simulated agents) doesn't exercise them, and NG-01 excluded all multi-node work.
- Decision: Add T4.1–T4.5 (`DESIGN.md §16`): a Postgres baseline in the load generator (FR-B09, redefined from "S3_PG in the agent matrix" to four SQL concurrency modes on the read-modify-write workload), conditional GET + a version-validated client cache (FR-S19, FR-A09), a token-bucket rate limiter (FR-S20), a stateless consistent-hash router over independent nodes with health checks and a round-robin negative control (FR-R01..FR-R05), and `docs/HLD.md` (FR-D04). NG-01 now excludes replication, consensus, data movement and cross-node transactions, but allows the router. NG-10 allows a `docker-compose.yml` that only starts the Postgres baseline. Also fixed: `reqwest` is a normal dependency because the `loadgen` and router binaries use it.
- Consequences: All labs are off or absent in the benchmark matrix, so benchmark results are unaffected. With no replication, a down node's records return 503 until it restarts (consistency over availability) — documented in `DESIGN.md §15` and `HLD.md`. The README gains a "Learning labs" section.
- Evidence: T4.1–T4.5 evidence files.

## ADR-015 — Rust foundation sessions S01A and S01B before S02
- Date / Status: 2026-11-25 / Accepted (owner's request); practice mode superseded by ADR-016; S01B dropped by ADR-017
- Context: S01 (ownership) passed only after a re-gate, TEACH mode and two retries (`learning/LOG.md`, `learning/notes/S01.md`). Rust is the owner's first systems language: they could not yet read the spike's syntax (`let mut`, a last-line expression as the return value, structs, `.clone()`). The curriculum skips Rust Book chapters 3 (common concepts) and 5 (structs), although S02 builds `model.rs`, which is mostly structs. And until now the owner never wrote code: the gates test explaining, while interviews also test writing.
- Decision: Add two **foundation** sessions after S01 — S01A (R01A, Rust Book ch. 3) and S01B (R01B, Rust Book ch. 5). The owner reads first, then writes small exercise programs in `learning/practice/s01a` and `learning/practice/s01b`; Claude Code reviews and gives hints but never writes solution code (`PROTOCOL.md` §3a). Then the normal gate with the same pass marks (explain-back on the owner's own code and spike lines, six questions). No task slice and no product code. Both links were verified on 2026-11-25. `scripts/learning_audit.py` now accepts session and resource ids with a letter suffix: such sessions must be type `foundation`, need exactly one resource, and sit outside the 5-per-week count; S01..S40 are still required exactly once.
- Consequences: 42 sessions. Every later session moves two session days later (the plan ends about two session days after Jan 15, 2027). Week 1 has seven sessions; its outreach still follows S05. The exercises also target S01's open weak topics (the `Copy` rule, the dangling-reference fix, the half-updated record). Practice crates live under `learning/` and are not part of `make verify`.
- Evidence: `make learning-audit` output after this change; S01 rows in `learning/LOG.md`.

## ADR-016 — Foundation practice: Claude Code writes, the owner predicts and reviews
- Date / Status: 2026-11-26 / Accepted (owner's decision, start of S01A)
- Context: ADR-015 had the owner type the foundation exercises. The owner declined: they want to learn by reviewing code, not typing it, and have no time for typing (learning/notes/S01A.md).
- Decision: Supersedes ADR-015's practice mode only. In PRACTICE, Claude Code writes each exercise program (including the deliberately broken versions) in `learning/practice/<session>/`. Before each run, the owner predicts the result in one line (compiles or not; output or error); then Claude Code runs it and shows the real output, and the owner says what they got right or wrong and why. The rest of ADR-015 stands (sessions, resources, gate, audit).
- Consequences: The owner still practises reading code and compiler errors, but not writing Rust; live-coding interviews remain untested by this plan. The explain-back is about code Claude Code wrote, as in build sessions.
- Evidence: learning/notes/S01A.md (owner's words).

## ADR-017 — Build first, learn alongside: gates never block building
- Date / Status: 2026-11-26 / Accepted (owner's decision)
- Context: After S01 and S01A, one task of 26 was built. S01 took about 8 hours across two sittings because an OPEN gate blocked new code (re-gate, TEACH mode, retries), and the foundation sessions build no product code. The owner's intent (verbatim in `learning/notes/S01A.md`, end): "build me and then give me the resource where i can go and read and then you can ask the questions … as you build i will learn". Their goal is to build AgentGuard-Sync and learn along the way, not to learn first.
- Decision: Supersedes ADR-013's blocking rules and drops S01B (ADR-015). Every session keeps its order — BUILD → one resource → explain-back → six questions — and its strict grading and pass marks. But: (1) an OPEN gate never blocks the next build, and there is no re-gate; (2) at most 1 retry per session; (3) failed points go to the Weak-topics queue and come back as Q5 until answered correctly; TEACH mode only on request; (4) a task box is ticked when its evidence is complete and every session of the task has a logged gate, whatever the result (NFR-LEARN-01 amended; `scripts/learning_audit.py` updated). The session after an OPEN gate is the next one in the curriculum.
- Consequences: The product advances one curriculum slice per session regardless of gate results; learning quality is tracked in `learning/LOG.md` (gate results, Weak topics) instead of being enforced by blocking. A ticked task no longer proves the owner passed its gate — the LOG row says. S01A stays in the log as done; R01B is removed from `RESOURCES.md`.
- Evidence: `make learning-audit` after this change.

## ADR-018 — Learning mode off: build now, study at the end
- Date / Status: 2026-11-27 / Accepted (owner's command)
- Context: After S01, S01A and S02, two of 26 tasks were started. The owner (verbatim, `learning/notes/S02.md`): "resime and start building, i am command you remove all the learning rules , i will do it letter at the end of the project on ly need intervenation  while buidling the HLD , high level design, no i need you to do it more quickly i am going to ahead of hte compitions".
- Decision: Learning mode is off. Supersedes ADR-013 and the session/gate parts of ADR-015, ADR-016 and ADR-017. No sessions, clocks, gates, quizzes, mock interviews or outreach; the learning commands are marked paused; NFR-LEARN-01..04 are deferred and not part of done; a task is ticked when its evidence proves every "Done when" item. The task loop otherwise stays: tests first, real evidence, `make verify`, one commit per task, non-goals and invariants unchanged. The owner is involved only for T4.5 (`docs/HLD.md`). `learning/` is kept as the study plan for later.
- Consequences: Faster build. The owner has not yet studied most of the code; `learning/CURRICULUM.md` still maps each task to a resource for later. `make learning-audit` will report FAIL for tasks ticked without gate rows; that is expected while learning mode is off.
- Evidence: this commit.

## ADR-019 — "Appends never conflict" means appends add no conflict entries
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Context: `DESIGN.md §5` and FR-S06 say "appends never conflict, in any mode", but `§4` pseudocode makes `record` mode reject any commit whose `expected_record_version` is stale, and `§9.1` says the notes role "never conflicts in **field** mode" (so it can in record mode). An append-only commit in `record` mode with a stale record version is the case where they disagree.
- Decision: Follow the `§4` pseudocode. An append op never adds a conflict entry and has no expected version, so appends never conflict in `unchecked`, `field` or `lease` mode. `record` mode checks the whole record's version regardless of the ops (it is whole-record OCC, like Kubernetes `resourceVersion`), so an append-only `record`-mode commit with a stale record version gets 409 `"*"`. Test: `record_mode_append_only_commit_still_checks_record_version`.
- Also decided in T1.2: a conflict entry for a log field carries the whole log as a JSON array in `current_value` (FR-S08 "current value"; no role reads a log field, so this case is rare). `server/src/apply/tests.rs` is 451 lines (NFR-MAINT-07): one test per `apply()` branch, kept in one file so the branch → test table in `evidence/T1.2.md` maps to a single file.
- Consequences: S3 (`OCC_RECORD`) notes agents can get 409s; S4/S5 (`field`) notes agents never do (`§9.1`).
- Evidence: `evidence/T1.2.md` (slices 2–3).

## ADR-020 — HLD review decisions: refuse commits when the log can't be written; lab limits accepted; Kafka documented only
- Date / Status: 2026-11-27 / Accepted (owner, HLD review of `docs/HLD.md` draft 0.1)
- Context: The HLD draft found gaps (`docs/HLD.md §11`). The owner also asked whether an outbox pattern with a background relay to Kafka would give both consistency and availability.
- Decision:
  1. **Log write failure (Q1):** a write/flush/fsync error marks the log unhealthy until restart; commits are refused with a new 503 `storage_unavailable` before validation; reads keep working (`DESIGN.md §3.7, §7`). Proven by a new T1.7 test with an injected failing writer.
  2. **Membership change (Q2):** no data movement (NG-01); change the router's node list only on an empty cluster.
  3. **Single router (Q3):** accepted for the lab; stateless, restart is quick.
  4. **Hot single record (Q4):** future work; the 1-record benchmark case is the worst case on purpose.
  5. **Lease fencing gap (Q5):** stays a documented gap of the S2 baseline (`DESIGN.md §6`).
  6. **Stale reads (Q6):** dropped — with no replication no other node has a copy; revisit only with replication.
  7. **Outbox / Kafka:** documentation only (`docs/HLD.md §9`). A change feed (relay tailing `commits.log` → Kafka, key = record id, event id = record id + record version) adds no new guarantees to the store; Kafka as a replicated log would give availability but is replication (NG-01) and would add a broker round trip to every commit. Neither is built.
- Consequences: One new error code (`model.rs` `ErrorCode::StorageUnavailable`, test `error_codes_match_design_section_3_7`). A commit swapped in at the moment of a write error has an unknown outcome in `fsync` mode (same class as NG-12).
- Evidence: `docs/HLD.md` draft 0.2; T1.7 write-error test when built.

## ADR-021 — Incarnation number: versions are valid only within one incarnation
- Date / Status: 2026-11-27 / Accepted (owner chose option A)
- Context: A commit is visible as soon as its CAS succeeds, before its log line is durable (visibility before durability, `DESIGN.md §7`). If the node crashes (or the log can't be written, ADR-020) such a commit is gone after restart, and its record and field **version numbers are reused** by later commits with different values. A client that saw the lost version could then pass validation with a stale read set (e.g. `read_set {balance: 10}` matching a *new* v10), breaking FR-S07; a cached ETag `"18"` could get a wrong 304. Options: (A) an incarnation number that invalidates every client-held version after a restart; (B) readers see only durable snapshots (two pointers per record) — does not cover `async` mode and the 409 body would still leak non-durable values; (C) document only.
- Decision: (A). A node-wide `incarnation: u64` = largest incarnation in the log + 1, written as a `start` line and fsynced before serving; random 63-bit with `--durability none`; reset starts a new one. Create, GET, commit-200 and 409 bodies carry it; commits must send it. In `record`/`field` mode a different incarnation → 409 with exactly one entry `@incarnation` (expected = sent, current = node's), no values. In `unchecked`/`lease` mode it is not checked, but a non-empty read set from another incarnation counts as stale. `apply()` takes the incarnation as an argument and stays pure. ETag = `"<incarnation>.<record_version>"`. S5 re-reads (no rebase) on `@incarnation` or `*`. New FR-S21.
- Consequences: Wire format change (`DESIGN.md §2, §3.2–3.4, §4, §7, §10, §16.1`, same commit). After every restart or reset, each in-flight agent re-reads once. Record/field version arithmetic (invariant I4) is unchanged within an incarnation. The same idea as Kafka's leader epoch or Raft's term.
- Evidence: `apply` tests `old_incarnation_*`; T1.4/T1.6/T1.7 tests when built.

## ADR-022 — LLD review decisions
- Date / Status: 2026-11-27 / Accepted (owner, review of `docs/LLD.md` draft 0.1)
- Decision:
  1. **L1:** the commit-log writer runs on a **dedicated OS thread** (not a tokio task): `write`/`fsync` block; one fsync per batch of queued lines (group commit) before the acks (`DESIGN.md §7`).
  2. **L2:** keep `DashMap` for the record index; the lock-free claim stays limited to the per-record commit path.
  3. **L3:** log fields grow without bound — accepted for the benchmark, listed as a limitation (long-term memory features are NG-14).
  4. **L4:** the Java event log is one `BufferedWriter` behind a `ReentrantLock`.
  5. **L5:** `MutexStore` keeps one `Mutex` per record (fair comparison with `ArcSwapStore`).
  6. **Client retries of 429/503:** the Java `ApiClient` retries them with exponential backoff and full jitter, honouring `Retry-After` — safe because the server refused before applying anything (unlike a lost 200, NG-12).
- Consequences: `DESIGN.md §7` writer text changed; T1.7 and T2.4 "Done when" lists gained the items.
- Evidence: `docs/LLD.md` draft 0.2.

## ADR-023 — HTTP API details settled while building T1.4
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Context: `DESIGN.md §3` leaves a few HTTP details open, and one default of the planned library breaks FR-S18.
- Decision:
  1. **Record ids** are 1..=128 characters from `[A-Za-z0-9_.:-]` (they appear in URL paths; `/` would make a record unreachable). `fields` may be omitted on create.
  2. **Body limit** with axum's `DefaultBodyLimit` (256 KiB) plus an `AppJson` extractor that turns the over-limit rejection into 413 `payload_too_large` with the `§3.7` JSON body. `tower-http`'s `RequestBodyLimitLayer` answers with a plain-text 413, which would break "all errors are JSON" (FR-S18). `tower-http` stays a dependency for request tracing (T1.6).
  3. **Lease mode before T1.5:** every `lease`-mode commit gets 423 `lease_invalid` — without a lease table no lease can be valid. T1.5 replaces this guard with the real check in the store.
  4. **`log_tail` above 1000** → 400 `bad_request` (not silently clamped).
  5. **Unknown routes** → 404 `not_found` JSON; malformed JSON or a missing `application/json` content type → 400 `bad_request`.
  6. **Until T1.7** the server runs in memory only: `--durability` other than `none` prints a warning; the incarnation is a random 63-bit value (ADR-021). `--store mutex` exits with an error until T1.8.
- Consequences: Two test files are over the ~400-line guideline (NFR-MAINT-07): `server/src/apply/tests.rs` (514 lines, one test per `apply()` branch plus the incarnation tests) and `server/tests/http_api.rs` (407 lines, one test per HTTP path and error code). Each keeps one table of cases in one place; production files stay under 400.
- Evidence: `server/tests/http_api.rs`; `evidence/T1.4.md`.

## ADR-024 — Lease details settled while building T1.5
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. The lease table lives inside the store (`ArcSwapStore` owns a `LeaseTable`), so `reset` clears it and the store checks leases in `commit` as `DESIGN.md §4` shows; `Store` gained `acquire_lease`, `release_lease`, `lease_counts`.
  2. `ttl_ms` must be 1..=86,400,000 (24 h) and `agent_id` non-empty, else 400.
  3. The 423 `locked` body carries `message` too (FR-S18: every error has `error` + `message`), plus `held_by` and `retry_after_ms` rounded up to ≥ 1.
  4. Releasing an already-expired lease → 404 (as `§3.5`: "unknown or already expired"). A `lease`-mode commit without `lease_id` → 400 from `apply()`; with a missing, foreign, wrong or expired lease → 423 `lease_invalid`.
  5. The temporary 423 guard of ADR-023 item 3 is replaced by the real check.
  6. Lease functions take `now: Instant` so unit tests control time without sleeping; the store passes `Instant::now()` (monotonic).
- Consequences: The known fencing gap (check before the CAS, `DESIGN.md §6`) is unchanged and documented.
- Evidence: `evidence/T1.5.md`.

## ADR-025 — Commit-log details settled while building T1.7
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **Replay is forgiving, never silent:** an unreadable line (e.g. a torn last line after `kill -9`) is skipped with a warning; a record with no `create` line at version 1 is skipped; a duplicate version keeps the first line; a gap or a kind mismatch stops that record at its last good version (NFR-REL-03). Warnings go to the log at startup.
  2. **Encode before the swap:** the store builds the JSON line after `apply()` and before the compare-and-swap, so an encoding failure returns 503 with nothing changed.
  3. **Creates are durable like commits:** a `create` line is written for version 1 and, in `fsync` mode, the 201 waits for it.
  4. **`async` mode** writes its buffer to the OS every `--flush-interval-ms` (≥ 1, default 10) without `fsync`: `kill -9` loses at most that interval; power loss can lose more (documented limitation).
  5. **New log file:** after the first `start` line, the parent directory is fsynced so the file's directory entry is durable too.
  6. **Writer API:** `wal::writer::open` replays, writes and fsyncs the `start` line, then spawns the dedicated `wal-writer` thread (ADR-022); `WalWriter::shutdown` drains, flushes and fsyncs in both modes; a `LogFile` trait lets tests inject in-memory, slow or failing files.
  7. **Store API:** `Store::create` returns `Created { snapshot, durable }`, `Committed` gained `durable`; the API awaits them in `fsync` mode.
- Evidence: `evidence/T1.7.md`.

## ADR-026 — Java client details settled while building T2.1
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **Expected outcomes are values, the rest throws:** `commit` returns the sealed `CommitOutcome` (`CommitResponse` | `ConflictResponse` for 409 `version_conflict`); `acquireLease` returns the sealed `LeaseOutcome` (`LeaseResponse` | `LockedResponse` for 423 `locked`). Every other non-success status throws `ApiException(status, code, body)`. Its `code` is the `§3.7` `error`: `"unknown"` when the body has none, `"invalid_response"` when a success body can't be parsed. `releaseLease` returns `false` on 404 (unknown or already expired, `§3.5`), so a `finally` release never throws for an expired lease.
  2. **Nulls are not sent:** an optional field that is `null` (`expected_record_version`, `lease_id`, `read_set`) is left out. The server treats a missing optional field like `null` (`serde(default)`); this matters for `read_set`, which must not be JSON `null`. A `set` op's `value` and a create's field `value` are always sent, so a JSON-null scalar stays possible.
  3. **Tolerant reader, strict tests:** `Json.MAPPER` ignores unknown response fields, so fields added later (`rate_limited_total`, T4.3) don't break older agents. The contract tests use `Json.STRICT`, which fails on unknown fields, so every field the server sends must exist in a record.
  4. **Transport:** one `HttpClient` per `ApiClient`, HTTP/1.1 (the server has no HTTP/2), connect timeout 5 s, request timeout 30 s. Calls block; agents run them on virtual threads. Checked `IOException` / `InterruptedException` reach the caller. 429/503 backoff stays with T2.4 (ADR-022).
  5. **Integration tests:** tagged `integration`, excluded by default through the surefire `test.excludedGroups` property, so `mvn verify` needs no server. `make test-integration` (`scripts/test_integration.sh`) builds and starts `make server-admin` with a temporary `WAL_PATH` in its own process group, waits on `/health`, runs only the tagged tests, then stops the group. It refuses to run if something already answers on port 8080.
- Evidence: `evidence/T2.1.md`.

## ADR-027 — Simulated LLM details settled while building T2.2
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **TTFT and TPS are drawn per call, not per task:** `§9.3` seeds every call by `(seed, agent_id, task_index, kind, attempt_no)`; `§9.2` also lists "TTFT and TPS draws" under task generation. The per-call rule is the more specific one and gives every attempt its own draw, identical across strategies. So `TaskGenerator` (T2.3) draws record, base output tokens and billing delta only; `CallKey.rng(kind)` draws TTFT then TPS.
  2. **One seed hash for the whole project:** `workload/Seeds.hash64` is the `§16.4` definition (FNV-1a 64 + splitmix64 finalizer) over the UTF-8 tuple joined with U+001F, feeding `java.util.SplittableRandom`. `Seeds` lives in `workload/` because T2.3's task generator uses it too.
  3. **The simulated answer comes from the workload:** `LlmClient.complete(key, prompt, outputTokens, answer)` / `rebase(key, previous, diff, answer)`. `answer` is the deterministic template over the values read (FR-A07), which T2.3 builds per role; a real model would ignore it. The text is `answer` padded to `4 × tokens` characters, so its size matches its token count; a longer answer is kept whole. A rebase's text keeps the previous document's length, and only its output tokens shrink (`ceil(previous × ratio)`).
  4. **Time scale:** `latency × time_scale` is slept with `Thread.sleep(Duration)` (nanosecond resolution, frees the carrier thread on a virtual thread); `time_scale = 0` does not sleep (unit tests, dry runs). `Completion.latencyMs` is the simulated, unscaled latency.
  5. **`--llm real`:** `LlmMode.DEFAULT = SIMULATED`; `REAL` throws `UnsupportedOperationException` naming FR-A06 until `LangChainLlm` exists. The `llm` package has no network code, and `pom.xml` has no provider dependency (NFR-COST-01).
- Evidence: `evidence/T2.2.md`.

## ADR-028 — Workload details settled while building T2.3
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision (`§9.1–9.2` fix the roles, sets and draws; these are the parts they leave open):
  1. **Task order and seeds:** each task draws from `hash64(seed, agent_index, task_index)`: record, then output tokens (`round(base × U(0.8, 1.2))`), then the billing delta (drawn for every role so the draw order is fixed, but kept only for billing; 0 otherwise). `TaskGenerator.all` lists tasks in round order (task 0 of every agent, then task 1, …). An agent's tasks don't depend on the number of agents.
  2. **Agent ids** are `<role>-<agent index>` (`email-0`, `billing-1`, …, `email-5`), unique per run.
  3. **Seed data:** `cust-1` … `cust-N` from `hash64("customer", seed, index)`. Made-up names (8 × 8 first/last), `example.com` emails, phones in the fictional `+1-555-01xx` range. Balance U[0, 100,000) cents and lifetime value U[0, 60,000) cents, tier from the tier rule, an empty draft and an empty `notes` log. The same seed gives every strategy the same data.
  4. **Decisions each role makes from what it read:** billing sets `balance + delta` and `lifetime_value + |delta|`. The tier rule: lifetime value < 10,000 bronze, < 25,000 silver, < 50,000 gold, else platinum, one level lower while the balance is negative. Enrichment sets `slug(name)+<agent>-<task>@example.com` and a phone derived from `hash64(phone read, agent, task)`. Email sets the generated draft and appends `"<agent>/<task>: email drafted (tier=…)"`. Notes appends the generated note. Every appended item names its task, so it is unique (I2).
  5. **Prompt and answer:** the prompt has one `- field: value` line per read-set field, in role order. The simulated answer (`PromptBuilder.answer`) is a template over exactly those values, so it changes when a value read changes and never otherwise (FR-A07).
  6. **GET field list:** an agent GETs the read set plus the scalars it writes (`Role.fieldsToFetch`), so each `set` can carry the version it was read at. It never GETs the `notes` log, because appends need no version.
- Evidence: `evidence/T2.3.md`.

## ADR-029 — Strategy and client-retry details settled while building T2.4
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **Fake-able API:** strategies call `client.RecordApi` (get, commit, acquire/release lease); `ApiClient` implements it, unit tests fake it.
  2. **429/503 retries (ADR-022) live in `ApiClient`**, for every request: `Backoff(maxRetries 5, base 25 ms, cap 1 s)`. Retry `n` waits `max(retry_after, U(0, min(cap, base × 2^n)))`, where `retry_after` is the 429 body's `retry_after_ms`, else the `Retry-After` header in seconds. Draw `k` of a client is `SplittableRandom(seed + k)` (seeded, NFR-REP-01). This is real time, not scaled: it answers the real server. 409 and 423 are never retried there; they belong to the strategy.
  3. **Retry pause (FR-C07):** before every S3–S5 retry, U(0, 10) simulated ms, seeded by `(seed, agent, task, "jitter", attempt)`, slept × time scale. Max 6 commits per task; then the task is `failed`, with its tokens counted.
  4. **S0** retries like S4 if it ever gets a 409 (nothing else commits while it holds the gate, so it shouldn't). **S1** makes one attempt. **S2** polls a 423 until granted, with no cap: the TTL bounds how long a holder can block. Its release in `finally` never throws on a server or network error, because the lease then expires by its TTL. A task's time includes its wait for the S0 gate or the lease.
  5. **S5** rebases only when every 409 entry has a value and none is `*` / `@incarnation`; otherwise that attempt re-reads and regenerates like S4. It always makes the rebase call (`§10`), even for a write-write conflict on a field the answer doesn't depend on. The diff is one `field: old -> new` line per entry.
  6. **Rebase pricing (amends ADR-027 item 3):** a rebase is priced on the size of the document being revised, `tokens(previous.text())`, so a second rebase of a 500-token email is again 150 output tokens, not 0.3 × 150.
  7. **Errors:** an `ApiException` (anything but 200/409/423 after retries) leaves `Strategy.run`; the runner (T2.5) decides what a run does with it.
  8. **Event log line:** `{t_ms, agent, task, attempt, type, data}`, with `t_ms` = wall ms since the run started. Types: `task_start`, `serial_gate`, `lease_wait`, `get`, `llm` (kind, tokens, simulated latency), `commit` (mode, outcome, conflicting fields), `retry` (next: rebase|regenerate, jitter), `lease_release`, `task_end`.
- Evidence: `evidence/T2.4.md`.

## ADR-030 — Runner, metrics and output details settled while building T2.5
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **CLI without a dependency:** `run` parses `--name value` / `--name=value` itself (picocli is optional in `§9.6`; not added). `--strategy` is required, every other flag has a default shown by `--help`. Exit 0 done, 1 run failed, 2 bad usage.
  2. **A run:** `POST /admin/reset` → seed `--records` customers → one virtual thread per agent running its tasks in order → `/stats` → GET every record (`log_tail=1000`) → I1–I4 → metrics → one CSV row → `metadata.json`. An `IOException` or `ApiException` from any agent aborts the run with exit 1 and **no CSV row**; the event log so far stays.
  3. **Ratios:** `token_cost_ratio` and `speedup` divide by the latest S0 row in `runs.csv` with the same seed, agents, records, tasks per agent and time scale. S0 is 1.0 itself; without a matching row the cells are empty. The matrix runs S0 first (`§13`), so its rows always have one.
  4. **Metrics `§11` leaves open:** `commits` = committed tasks; `retries` = Σ (attempts − 1); `full_regens` = Σ (full calls − 1), the regenerations after a conflict; `conflicts_per_task` over all tasks; time-to-commit percentiles are nearest-rank over committed tasks (same rule as `loadgen`); `server_time_share` = Σ HTTP time / Σ task time over all tasks; `balance_drift` = Σ |balance difference|, while I1 also requires `lifetime_value` to match.
  5. **I4** counts from version 1 for every created field (the server creates fields at version 1, written by `system`).
  6. **Files:** `run_id` = `<STRATEGY>-a<agents>-r<records>-t<tasks>-s<seed>-<UTC start, ms>`. `runs.csv` has a fixed column list; a row whose columns differ from an existing file's header is refused, not mixed in. `metadata.json` describes the latest run; the T3.1 matrix writes its own.
- Evidence: `evidence/T2.5.md`.

## ADR-031 — S0 admits tasks in round order (found by the T2.6 smoke run)
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018: NFR-REP-01 is a MUST)
- Context: the first `make smoke` gave two S0 runs with seed 1 **4,741 and 4,742** tokens, so the NFR-REP-01 check failed. Every LLM draw is seeded, but a prompt embeds the values read, and those depend on which tasks ran before. A fair (FIFO) semaphore admits agents in the order their threads arrive, which differs from run to run, so a balance string, and with it an input-token count, could change.
- Decision: S0's gate is a ticket gate (`ReentrantLock` + `Condition`, no `synchronized`). Task `t` of agent `a` runs when `turn == t × agents + a`, then `turn++`. That is one task at a time, in round order, whatever order the agents arrive in. `TaskContext` gained `agents`. `DESIGN.md §10` and FR-C01 are updated ("global gate … in round order" instead of "fair semaphore").
- Consequences: S0 is fully deterministic: same order, same values read, same tokens. Its time-to-commit includes the wait for its turn, as before. It's the baseline, so its serial order is part of the definition, not a handicap. The LLM-level test of T2.2 (`s0TotalTokensAreIdenticalAcrossTwoRuns`) could not catch this, because it uses fixed prompts. The new `serialAdmitsTasksInRoundOrderWhateverOrderTheAgentsArrive` fails on the old semaphore and passes now.
- Evidence: `evidence/T2.6.md`.

## ADR-032 — Keep the token model; report H3 as the data shows (owner decision)
- Date / Status: 2026-11-27 / Accepted (owner)
- Context: with the `§9.3–9.4` model a rebase costs more tokens than a full call. Rebase input = previous document + diff + 100 instruction tokens, plus 30% output. A full call's input is only the prompt (≈ 40–45 tokens: the read-set fields), plus the output. In the T2.5/T2.6 runs S5 used more tokens than S4, while finishing faster (`evidence/T2.5.md` Notes, `evidence/T2.6.md`).
- Options shown to the owner: (1) keep the model and report; (2) add a priced cost column (input + w × output); (3) give full calls a larger fixed context, rejected because a real rebase would carry the system prompt too and the change would bias the result toward S5.
- Decision: **option 1.** The model is unchanged for T3. H3 is reported as supported, refuted or inconclusive from the data, with the reason: a rebase re-sends the previous document, while the simulated full prompt holds only the read-set fields. S5's effect on latency and makespan is reported next to it. The README limitations list this, along with the 0.3 ratio assumption.

## ADR-033 — Matrix runner details settled while building T3.1
- Date / Status: 2026-11-27 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **Presets** as `DESIGN.md §13`: quick = agents {2, 8} × records {1} × seed {1}; full = agents {2, 4, 8, 16} × records {1, 4} × seeds {1, 2, 3}. Both use 8 tasks per agent, time scale 0.05, the default token model and the simulated LLM. Order: seed → agents → records → S0…S5; each run resets and reseeds (`Runner`), and S1–S5 take their ratios from the S0 row just written.
  2. **Output directories:** quick → `results/quick/`, replaced on every run and git-ignored. Full → `results/`, and `bench/run_matrix.sh full` refuses to start while `results/runs.csv` exists, so two matrices are never mixed. A fresh clone that holds the committed full results can still run `make bench-quick` (NFR-REP-03).
  3. **One JVM per matrix** (`Main matrix --preset`). A failed run aborts the matrix (exit 1). `metadata.json` is written once at the end and describes the matrix: preset, model, run ids, git SHA and dirty flag, tools, machine. `bench/run_matrix.sh` prints the wall time.
- Evidence: `evidence/T3.1.md`.

## ADR-034 — Postgres baseline details settled while building T4.1
- Date / Status: 2026-11-28 / Accepted (decided from the docs, ADR-018)
- Context: on this machine PostgreSQL 18.0 is installed natively and running on 5432, with password auth (the owner's server), and the Docker daemon is not running. `DESIGN.md §16.5` allows "a native install".
- Decision:
  1. **A throwaway native cluster, no Docker:** `scripts/pg.sh up` runs `initdb` into git-ignored `data/pg/` with trust auth (no password anywhere, NFR-SEC-04) and starts it on TCP `127.0.0.1:55432` only, with Unix sockets off. `down` stops it. The owner's server is never touched. No `docker-compose.yml` is added, because it could not be tested here (NG-10 still allows one later).
  2. **Same record choice for both targets:** each increment picks its record with a seeded splitmix64 stream per `(seed, worker)` (`loadgen/pick.rs`). The HTTP `rmw` target used `worker % records`, which gives every worker its own record at 64 records; both now use the seeded pick, so contention is comparable. T1.9 measured only 1 record, where the two rules are identical, so its evidence stands.
  3. **Retry and error accounting:** `version` retries when 0 rows were updated. `serializable` retries only on SQLSTATE 40001 (`T_R_SERIALIZATION_FAILURE`); any other error is counted in `errors` and printed. Lost updates = acknowledged increments − Σ value. They fail the run except in `unsafe`, the negative control.
  4. **The plan is checked after ANALYZE** at the grid's sizes and at 10,000 rows (`results/pg/explain.txt`).
  5. **Versions:** PostgreSQL 18.0 (local binaries), `tokio-postgres` 0.7.18 (pinned in `Cargo.lock`).
- Consequences: fairness caveats are listed next to the comparison table (`evidence/T4.1.md`). In particular, PostgreSQL's default `wal_sync_method=open_datasync` on macOS does not flush the drive cache, while AgentGuard's `fsync` mode uses `F_FULLFSYNC`, which does.
- Evidence: `evidence/T4.1.md`.

## ADR-035 — Conditional GET and client cache details settled while building T4.2
- Date / Status: 2026-11-28 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **Server:**
     - `etag.rs` holds the validator `"<incarnation>.<record_version>"` and a pure `If-None-Match` matcher, unit-tested: comma lists, several headers, `W/` ignored, `*` matches an existing record.
     - `get_record` checks the header after the snapshot is loaded, so a 404 stays a 404 even with `*`.
     - The ETag header is passed as a `String` to axum's header tuple, which would answer 500 on an invalid value. That cannot happen (digits, a dot, quotes), and this avoids an `unwrap`.
  2. **Client:**
     - `ApiClient(…, cacheCapacity, CacheListener)`; capacity 0 (default) = no cache and no conditional header.
     - A 200 replaces the entry, keyed by path + query, with the response's `ETag`. A 304 counts a hit and returns the cached record.
     - `cacheHits()` / `cacheMisses()` are atomic counters.
  3. **Run:**
     - `--client-cache-size N` (default 0). The `runs.csv` columns are unchanged (§16.2); the size goes into `metadata.json` (`config.client_cache_size`) and the console prints the hit/miss totals.
     - Cache events are logged as `cache_hit` / `cache_miss` with `agent: "client"`, `task: -1`, and the path. The client does not know which agent called it.
     - The run's final `/stats` and record reads now happen while the event log is still open (the first cache-on run failed with "Stream closed" because they ran after it was closed).
- Evidence: `evidence/T4.2.md`.

## ADR-036 — Rate limiter details settled while building T4.3
- Date / Status: 2026-11-28 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **The `§16.3` rule, plus one guard:** `take()` treats a clock reading *behind* the stored timestamp (a wrapped difference over 2³¹ ms) as 0 ms elapsed and keeps the stored timestamp.
     - Under `Relaxed` ordering a thread can observe a timestamp stored by another thread whose clock read slightly later.
     - The plain `wrapping_sub` of the pseudocode would read that as ~49 days and refill the bucket.
     - A real wrap near `u32::MAX` still works (tested). An agent idle for more than ~24.8 days sees no refill at its next request (it starts with whatever was left).
  2. **Arithmetic:** the refill uses `saturating_add`, and `elapsed × rps` fits in `u64`. A new agent starts full. `Retry-After` = `max(1, ceil(retry_after_ms / 1000))`.
  3. **Placement:** in the commit handler, after the JSON body is parsed (the key is `agent_id`) and before `store.commit`, so a refused commit changes nothing. `/stats` `rate_limited_total` is set by the API layer, which owns the limiter (0 when off). `POST /admin/reset` empties the buckets and zeroes the counter.
  4. **Flags:** `--rate-limit-rps` (≥ 1) and `--rate-limit-burst` (1..=4,000,000), each requiring the other (clap `requires`); off when absent.
  5. **Java:** a 429 still there after the `Backoff` retries (ADR-029) becomes `RateLimitedException(retryAfterMs)`, a subclass of `ApiException` (no longer `final`). `StatsResponse` gained `rateLimitedTotal`.
  6. **Module size:** `api.rs` had reached 396 lines, so `ApiError` and `AppJson` moved unchanged to `api/error.rs` (re-exported under the same paths) before the limiter was added.
- Evidence: `evidence/T4.3.md`.

## ADR-037 — Router details settled while building T4.4
- Date / Status: 2026-11-28 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **503 vs 502:**
     - **503 `node_unavailable`** (retryable, ADR-022) when the request was certainly not sent: the owner is marked down, or the connection was refused.
     - **502 `upstream_error`** (new in `DESIGN.md §3.7`) when forwarding failed after sending (timeout, reset, broken body). The node may already have applied it, and a blind retry of an append could apply it twice.
     - Both failures count toward marking the node down (passive health).
  2. **Pass-through headers:** request `content-type`, `if-none-match`; response `content-type` (added to `§16.4`'s `etag` and `retry-after`, so JSON clients see JSON). The router buffers bodies up to 256 KiB (413 JSON above) and answers 400 if `POST /records` has no string `id`. Unknown routes → 404 JSON. The router has no `/stats`, so `loadgen` reports CAS retries as `na` through it.
  3. **Health:** nodes start healthy. The active check is `GET /health` with a 200 ms timeout every `--health-interval-ms`; down after 3 consecutive failures, up after 2 successes. Counters are `Relaxed` atomics.
  4. **Ports:** `scripts/cluster.sh` keeps the `§16.4` defaults (router 8080, nodes 8081–8083) and accepts `ROUTER_PORT` / `NODE_PORT_BASE`. On this machine 8081 is taken by an Expo/Metro dev server, so the demo used 18080–18083. It also has `start-node N` / `kill-node N` (kill -9) for the failure demo.
  5. **Tests run real nodes:** each test node gets its own runtime on its own thread, so killing it drops every connection, as a process exit does. Aborting an `axum::serve` task would leave keep-alive connections answering.
- Evidence: `evidence/T4.4.md`.

## ADR-038 — HLD final review with the owner (T4.5)
- Date / Status: 2026-11-28 / Accepted (owner)
- Context: with every lab measured, four HLD questions were put to the owner, each with a recommendation.
- Decision:
  1. **Router overhead (NFR-PERF-07 missed: +5.2 ms increment p99 at 16 workers, `evidence/T4.4.md`): accept and explain.** Per request the hop costs +0.05–0.16 ms (p50–p99 at concurrency 1), under 0.01 % of a 2–10 s LLM call. Retry loops multiply it. The fix, client-side routing on the same ring, goes in the scaling path, not into code.
  2. **Scaling path order: replication per shard first.** A dead node's records being unavailable until restart is the biggest gap for a coordination service. Then rebalancing, client-side routing, more routers, multiple regions.
  3. **Capacity is framed as agents per node:** measured increments/s divided by an assumed 0.2 commits/s per agent (one commit every ~5 s, `DESIGN.md §9.3`), labelled as arithmetic on an assumption.
  4. **The client cache stays in the HLD as a lab with its finding:** 0 hits in the benchmark workload, why, and when it would help.
- Consequences: `docs/HLD.md` 1.0, sections 8, 9 and 11 and §4.3.
- Evidence: `evidence/T4.5.md`.

## ADR-039 — Final audit decisions (T3.6)
- Date / Status: 2026-11-28 / Accepted (decided from the docs, ADR-018)
- Decision:
  1. **NFR-COST-02 and NFR-COST-03 are not applicable until T2.7.** NFR-COST-02 is "MUST (if FR-A06 built)", and FR-A06 (real LLM, COULD) is T2.7, deferred until after the project. NFR-COST-03 concerns pricing for `$` figures: the project outputs none (token cost counts tokens; the README says there is no pricing model). Both become due with T2.7.
  2. **Test files over ~400 lines are kept whole (NFR-MAINT-07):** `server/tests/wal.rs` (627), `server/src/apply/tests.rs` (514), `server/tests/http_api.rs` (407). Each holds one module's cases around shared helpers (server start/kill, `run()` at a fixed incarnation, `send`/`seeded`); splitting them would duplicate the helpers or add a test-support crate. Every production source file is ≤ 400 lines.
  3. **NFR-PORT-01 was checked on macOS only.** No Linux machine was available, so Linux is listed as not tested. The scripts avoid macOS-only tools except `sysctl` for the machine line, and they fall back to `nproc` / `/proc/cpuinfo`.
  4. **The fresh-clone check reused the existing Cargo build directory** (`CARGO_TARGET_DIR`), because the disk had 3.5 GiB free. The clone's own sources were compiled; only already-built dependency crates were reused. Maven and the scripts ran from the clone.
  5. **NFR-LEARN-01..04 stay deferred (ADR-018).** `make learning-audit` reports FAIL for the tasks ticked without gates, as ADR-018 says it will; the list is in `evidence/T3.6.md`.
- Evidence: `evidence/T3.6.md`.

## ADR-040 — Real-LLM mode and calibration details (T2.7)
- Date / Status: 2026-11-28 / Accepted (owner: model, key handling, cap; the rest decided from the docs)
- Decision:
  1. **Owner's choices:** Claude Haiku 4.5 (`claude-haiku-4-5-20251001`) through LangChain4j's Anthropic module. The key goes in `ANTHROPIC_API_KEY`, which the owner puts in the git-ignored `.env` (`bench/calibrate.sh` loads it into the Java process only; nothing prints it). The cap is **$2.00**.
  2. **Version pin (`DESIGN.md §9.5`):** `dev.langchain4j:langchain4j-anthropic` **1.24.1**, the Maven Central release on 2026-11-28. It brings Jackson 2 next to our Jackson 3 (different packages); both use `jackson-annotations` 2.23.
  3. **Budget guard (NFR-COST-02):**
     - Before each call the worst case is reserved: input estimated at chars / 2, an over-estimate, plus the 1,024-token output limit. A call that could cross the cap is refused before anything is sent.
     - Afterwards the provider's real token counts are charged. A failed call keeps its whole reservation, since we may have been billed.
     - Money is counted in integer nano-dollars.
  4. **Prices (NFR-COST-03):** `--price-in-per-mtok` / `--price-out-per-mtok`, default $1.00 / $5.00 for Haiku 4.5. They are labelled illustrative in the help and in the output; the owner should check them against the provider's current price list.
  5. **Real time only:** `--llm real` requires `--time-scale 1`. It uses temperature 0 and no seeding, so a real model's draws are not reproducible the way the simulator's are.
  6. **Calibration measures two revision styles,** because the ratio depends on what the rebase asks for:
     - (a) the whole revised text, which is what S5 stores and what `LangChainLlm.rebase` does;
     - (b) only the changed sentences, the cheapest possible revision.
     No server is needed. Each task (roles round-robin, seeded) forces a conflict on the last field of its read set.
- Evidence: `evidence/T2.7.md`.

## ADR-041 — Keep the default rebase ratio 0.3 after calibration (T2.7)
- Date / Status: 2026-11-28 / Accepted (decided from the data; consistent with the owner's ADR-032)
- Context: `make calibrate` with Claude Haiku 4.5 on 20 tasks (`results/calibration/`):
  - a revision that outputs **only the changed sentences** used 0.286 of the full generation's output tokens (1,378 / 4,819). By role this ranges from 0.09 (email, notes: long texts, one changed fact) to 0.40–0.63 (billing, tier, enrichment: short texts where most sentences mention the changed field);
  - a revision that outputs **the whole revised text** used 1.003 (4,833 / 4,819), between 0.98 and 1.03 on every task.
- Decision:
  - Keep `--rebase-ratio 0.3` as the default and do not rerun the matrix. The measured minimal-revision ratio (0.286) supports 0.3 as a model of an edits-style rebase, and ADR-032 kept the token model for the benchmark.
  - Document the other measurement next to it: `LangChainLlm.rebase` asks for the whole revised text (what S5 stores), and that saves no output tokens. With a real model S5's token cost would rise further above S4's, so H3 stays refuted, and its latency gain would depend on output length (the measured whole-text revisions were still faster than the full calls: median 1.5–3.4 s vs 2.2–5.2 s by role).
- Consequences:
  - `DESIGN.md §9.4`, the README limitations and the `HLD.md` trade-off row cite the measured ratios.
  - Limits: one model, 20 tasks, one seed, temperature 0, illustrative prices.
  - The prompts give the balance in raw cents without a unit, and the model read it as dollars (`results/calibration/samples.txt`). That doesn't affect the token ratio.
- Evidence: `evidence/T2.7.md`.

## ADR-042 — Review fixes after completion
- Date / Status: 2026-11-28 / Accepted (owner chose all three fixes from an external review)
- Decision:
  1. **Token cost per committed task.** `token_cost_ratio` counts the tokens of failed tasks but not the work they never finished, so it flatters strategies that give up. A derived metric, `(tokens_total / tasks_committed)` over S0's for the same seed, agents and records, is computed by `bench/plot.py` and `bench/hypotheses.py` from `runs.csv` (columns unchanged, no rerun). It appears next to the plain ratio in `SUMMARY.md`, the README, `ANALYSIS.md` and `HLD.md`. On 1 record at 16 agents: S3 4.03 → 7.63, S4 2.81 → 3.62, S5 5.72 → 6.63. Every verdict is unchanged; H3 stays refuted on both measures.
  2. **The `async` loss guarantee is worded by mechanism, not time.**
     - The crash test used to allow `throughput × 10 ms + 16` lost commits, which assumes the writer thread runs on schedule. A reviewer saw it fail on a busy 2-core machine (225 lost vs 164 allowed; not reproduced here).
     - The test now checks the mechanism: replay recovers **exactly** the commits in the log file at the kill (parsed before the restart), and the loss equals the acknowledged commits not in that file.
     - It reports the time since the file last grew and the commits acknowledged after it, but asserts no timing bound. Under a 16-process CPU hog the losses (29, 54, 65) exceeded even "acknowledged after the last observed growth" (22, 42, 38): acknowledged lines can wait in the writer's 8 KiB in-process buffer.
     - NFR-REL-02, `DESIGN.md §7` / `§15`, the README and `HLD.md` now say: "the commits not yet handed to the OS, normally less than one 10 ms flush interval, more if the writer thread runs late".
  3. **Linux CI.** `.github/workflows/verify.yml` runs `make verify` on `ubuntu-latest` for every push to `main` and every pull request, with Rust pinned to 1.99.0 (the version the project was built with), Temurin 21 and Maven, using `actions/checkout@v7`, `setup-java@v6` and `cache@v6` (Node 24; tags checked with `gh api`). Its first runs were green, with the same 159 Rust tests as on macOS. This closes ADR-039 item 3 for `make verify`. The benchmark, smoke, crash and lab scripts were run on macOS only.
  4. **The async crash test gets sanity bounds (second review).**
     - A mutation test showed the item 2 test could not fail for the worst bug: a writer that silently drops every commit line in async mode passed it (`on_disk=0 recovered=0 lost_acked=39087`). Replay still matched the empty file, and the loss still equalled the unwritten commits. The "loss = not written" assertion is implied by the exact-replay check.
     - The test now also asserts that the log grew within 500 ms of the kill and that the loss stays under 5 % of acknowledged commits. Both are generous: the worst real runs lost under 1.1 % (65 of 20,093 under a CPU hog here; 225 of ~22,000 on the reviewer's 2-core machine) with the last growth ≤ 15 ms. The mutant now fails ("the log stopped growing 1495 ms before the kill").
     - These bounds catch a broken writer; they are not the guarantee, which stays as in item 2.

## ADR-043 — Single-machine scale: measure it, cap requests in flight (T5.1)
- Date / Status: 2026-11-30 / Accepted (the owner asked how many agents one machine runs, chose to skip a 100,000-agent test, and asked for the remaining work)
- Context: `HLD.md §8` estimated ~100,000 agents per node by arithmetic (20,479 increments/s ÷ 0.2 commits/s per agent). That counts the server only. In every run here the Java agents share the same 8 cores and 8 GiB.
- Decision:
  1. **Measure with `bench/scale.sh` (`make scale`).** OCC_FIELD with as many records as agents, in two modes: flat out (time scale 0.001, 4 tasks per agent) and real time (time scale 1.0, 2 tasks per agent). Between runs the script waits for TIME_WAIT sockets to drain. Each pooled connection leaves one for 30 s on macOS, and back-to-back 5,000-agent runs ran out of the 16,384 ephemeral ports ("Can't assign requested address").
  2. **Two agent-side fixes from a JFR profile** (5,000 agents, flat out):
     - `EventLog.emit` serialized JSON while holding its lock (20.7 % of samples). It now encodes outside the lock.
     - `InvariantChecker.check` scanned the whole ledger once per record (19.2 %, quadratic). It now groups the ledger once.
     - Outputs and tests are unchanged. Task throughput did not change measurably (2,240 / 2,738 / 3,128 → 2,943 / 2,429 / 2,799 tasks/s); the whole run got shorter (17 / 17 / 14 s → 13 / 14 / 13 s).
  3. **`ApiClient` allows at most 1,000 requests in flight** (a fair `Semaphore`, held only around `http.send`, not during backoff sleeps).
     - Why: for HTTP/1.1 the JDK client opens one connection per concurrent request and has no per-host cap. 15,000 real-time agents starting together failed with "Too many open files": macOS allows 10,240 files per process (`kern.maxfilesperproc`).
     - With the cap, 15,000, 20,000 and 30,000 real-time agents commit every task with I1–I4 passing.
     - `server_time_share` now includes time spent waiting for a permit.
  4. **Rejected:**
     - `-Djdk.httpclient.connectionPoolSize=64`. It bounds only idle connections, so the client opened 1,300–2,100 extra connections per run, and 1 of 3 runs failed with a connect timeout.
     - Retrying failed connects in the client. NG-12 says the client retries only 429 and 503.
     - Raising the OS limits (`sudo sysctl`). That changes the owner's machine, and the result would not carry over to other machines.
- Consequences:
  - The benchmark matrix is unaffected. With at most 16 agents, at most 16 requests are ever in flight, so the cap never binds; `results/` was not rerun.
  - Flat out at 5,000 agents, the cap raised throughput (2,727 / 3,099 / 2,808 → 3,140 / 3,310 / 3,606 tasks/s) but conflicts rose from ~2,000–2,300 to ~3,000–3,160, and one run failed 1 task of 20,000. Waiting for a permit lengthens the time between read and commit.
  - Flat out at 10,000 agents, runs failed with connect timeouts before the cap; with it they complete (39,997 and 39,998 of 40,000).
  - In real time at 10,000 agents nothing measurable changed: conflicts 4,613 → 4,626, p50 time-to-commit 5.0 → 4.6 s.
  - At 40,000 real-time agents scaling bends:
    - Each run failed 1–2 of 80,000 tasks (attempts used up), and p50 time-to-commit was 7.2–12.4 s (4.6–5.2 s up to 20,000).
    - The agent JVM used up to 5.5 cores and the server up to ~1 core while every agent started at once.
    - About 60 MB of RAM was free; the JVM's resident set swung from 1 GB to 40 MB, i.e. its pages were being compressed or swapped.
    - So the limit is this laptop's CPU and memory on the client side, not the server.
  - Not found: why 10,000 flat-out agents hit connect timeouts without the cap.
    - The listen queue never filled: at most 3 of its 128 slots in 389 samples.
    - JFR's CPU-load events are unusable on macOS: they report the JVM at ~1 % while `ps` showed ~5 cores.
  - `HLD.md §8` keeps the arithmetic for one server and adds the measured single-machine numbers next to it.
