# AgentGuard-Sync — High-Level Design

| | |
|---|---|
| Status | **1.1** (2026-11-30: §8 adds the measured single-machine scale, ADR-043). 1.0 (2026-11-28). Review decisions: ADR-020, ADR-021 (draft review), ADR-038 (final review with the owner) |
| Implements | FR-D04, `DESIGN.md §16.6` |
| Detail lives in | `DESIGN.md` (API, algorithms, layouts). This document is the map, not the manual |
| Numbers | Every measured number names the file it comes from (`results/` or `evidence/`). Targets cite their NFR ID. Arithmetic on assumptions is labelled as such |

---

## 1. Context and design principles

AgentGuard is a traditional service inside the agent's loop.
- **Validation is deterministic:** `apply()` is a pure function, so the same snapshot and request always give the same answer.
- **Commit order is not:** whichever compare-and-swap lands first wins, and the other commit is re-validated.

What is new is the clients. Each agent does **GET → LLM for 2–10 s → commit** (`DESIGN.md §1`, latency model §9.3). That multi-second gap between reading and writing is why the project exists.

**The bottleneck is contention, not throughput.** Each agent commits roughly once every few seconds. So the design question is "what happens when two agents changed the same fields during that gap", not "how many requests per second can we handle". Coordination should stay a small part of task time:
- **Server time:** server round trips took **0.16 %** of task time for S5 with 8 agents at time scale 1.0 (target ≤ 1 %, NFR-PERF-02; `results/server_time_share/runs.csv`, `evidence/T3.2.md`).
- **Commit latency:** commit p99 was **1.07 ms** at 16 clients on one hot record (target ≤ 2 ms, NFR-PERF-01; `evidence/T1.9.md`). A full read-modify-write increment, conflict retries included, took 25 ms at p99 there.

**Don't hold locks while the model thinks.** A lease held during a 10-second LLM call blocks every other agent that wants **the same record**, because leases are per record (`DESIGN.md §6`). So the main path is optimistic: versions plus a declared read set.
- **The lease's upside:** S2 wastes no tokens (token cost 0.999–1.000× serial in all 24 runs, `results/ANALYSIS.md` H4).
- **The lease's downside:** on one shared record its speedup stays at 1.01–1.02×, and its p95 time to commit at 16 agents is 330 s, against 91.5 s for serial (`results/SUMMARY.md`).

**A 409 must be useful, because retries cost money.**
- In `field` mode the conflict response lists exactly which fields changed, with their current values and who changed them (FR-S08, `DESIGN.md §3.4`). S5 can then rebase just those fields instead of re-reading and regenerating everything.
- In `record` mode the 409 carries only `"*"`, so S3 must re-read and regenerate.
- What the benchmark found: S5 is the fastest strategy that keeps the invariants (speedup 3.88× at 16 agents on one record, against 2.21× for S4). Under the simulator's token model, though, a rebase costs *more* tokens than regenerating (5.72× vs 2.81× serial), because the rebase prompt re-sends the previous document (H3 refuted, `results/ANALYSIS.md`, ADR-032).

**Workflow, not autonomous agent.** The agent's code decides when to GET and when to commit; the (simulated) model only writes the content. In the terms of Anthropic's *Building effective agents*, that is a workflow. With a real agent, the model itself would call a `commit_record` tool. An MCP server in front of AgentGuard is a possible follow-up, not part of this project.

### 1.1 Requirements in one table

| Area | What | IDs |
|---|---|---|
| Correctness | No lost updates in checked modes; appends and disjoint fields never conflict; stale read sets rejected | FR-S03, FR-S06, FR-S07, NFR-COR-01..05 |
| Useful conflicts | 409 names each changed field with its current value and writer | FR-S08 |
| Durability | JSON-lines commit log; `none` / `async` / `fsync`; acknowledged commits survive `kill -9` in `fsync` | FR-S13, NFR-REL-01..05 |
| Speed | Commit p99 ≤ 2 ms at concurrency 16; coordination ≤ 1 % of task time | NFR-PERF-01, NFR-PERF-02 |
| Measurement | Six strategies on token cost, latency, correctness; reproducible, seeded | FR-C01..07, FR-B01..06, NFR-REP-01..05 |
| Labs | Postgres baseline, conditional GET + client cache, rate limiter, consistent-hash router | FR-B09, FR-S19, FR-A09, FR-S20, FR-R01..05 |
| Out of scope | Replication, consensus, cross-record transactions, auth, UI, real CRMs | NG-01..NG-15 |

---

## 2. Components

```mermaid
flowchart LR
    subgraph AG["Agents — Java 21 (agents/)"]
        direction TB
        AGT["Agent × N<br/>one virtual thread each<br/>role + strategy S0–S5"]
        LLM["SimulatedLlm<br/>seeded latency + tokens"]
        CACHE["VersionedRecordCache<br/>optional LRU by ETag"]
        RUN["Runner · Ledger · InvariantChecker<br/>writes results/"]
    end

    RT["agentguard-router :8080<br/>consistent hash, 128 vnodes<br/>health checks (lab)"]

    subgraph N1["Node 1 :8081 — agentguard-server"]
        direction TB
        API["HTTP API (axum)<br/>size limits · errors · ETag"]
        RL["Rate limiter<br/>token bucket, off by default"]
        ST["Store<br/>index → atomic pointer to Snapshot"]
        AP["apply()<br/>pure validation + next snapshot"]
        LS["Lease table"]
        SS["Stats<br/>atomic counters"]
        WW["WAL writer thread<br/>group commit"]
        WAL[("commits.log")]
        API --> RL --> ST
        ST <--> AP
        API --> LS
        ST --> SS
        ST --> WW --> WAL
    end

    N2["Node 2 :8082<br/>same as node 1"]
    N3["Node 3 :8083<br/>same as node 1"]
    LG["loadgen<br/>Rust load generator"]
    PG[("PostgreSQL 18<br/>baseline lab")]

    AGT --> LLM
    AGT --> CACHE
    AGT -->|"HTTP/JSON (cluster lab)"| RT
    AGT -.->|"HTTP/JSON (benchmark: one node, no router)"| API
    RT --> API
    RT --> N2
    RT --> N3
    LG -.->|"read-modify-write load"| API
    LG -.->|"same workload in SQL"| PG
```

Every box exists in the repo:

| Component | Responsibility | State | Where |
|---|---|---|---|
| Agent | Runs tasks: GET → LLM → commit; the strategy decides lease, mode and what to do on 409 | none shared | `agents/…/strategy/` (`Serial`, `Lww`, `Lease`, `OccRecord`, `OccField`, `OccFieldRebase`, `TaskRun`) |
| SimulatedLlm | Seeded latency and token counts; no network | none | `agents/…/llm/SimulatedLlm.java`, `TokenModel.java` |
| VersionedRecordCache | Optional client cache; returns a cached record only after a 304 | per-client memory | `agents/…/client/VersionedRecordCache.java` |
| Runner, Ledger, InvariantChecker | Start agents, record every committed op, check I1–I4, write CSV and JSONL | run files | `agents/…/bench/` |
| HTTP API | Routes, body limit 256 KiB, error mapping, ETag/304 | none | `server/src/api.rs`, `api/error.rs`, `etag.rs` |
| Rate limiter | Token bucket per `agent_id`, 429 when empty | one packed `u64` per agent | `server/src/ratelimit.rs` |
| Store | Record index + one atomic snapshot pointer per record; the CAS commit loop | **all records (memory)** | `server/src/store/arcswap.rs` (also `mutex.rs` for comparison) |
| `apply()` | Every validation rule; builds the next snapshot | none (pure) | `server/src/apply.rs` |
| Lease table | Exclusive, time-limited leases (pessimistic baseline) | one entry per leased record | `server/src/lease.rs` |
| Stats | Commit, conflict, retry and stale counters | atomics | `server/src/stats.rs` |
| WAL writer | Single owner of `commits.log` on a dedicated OS thread; flush / fsync; contiguous acks | file + buffer | `server/src/wal/` (`writer.rs`, `ack.rs`, `replay.rs`) |
| Router | Owner lookup on a hash ring, health checks, 503 when the owner is down | health table | `server/src/router.rs`, `ring.rs`, `bin/router.rs`; `scripts/cluster.sh` |
| loadgen | Server overhead and the Postgres comparison, without any LLM | none | `server/src/bin/loadgen/`; `bench/pg/compare.sh` |
| PostgreSQL | Baseline database for the four SQL concurrency modes | its own | external; throwaway cluster by `scripts/pg.sh` (ADR-034) |

---

## 3. API (who handles what)

Full request/response bodies: `DESIGN.md §3`.

| Endpoint | Handled by | Notes |
|---|---|---|
| `GET /health` | API | `ok` |
| `POST /records` | API → Store | 201, or 409 `already_exists` |
| `GET /records/{id}` | API → Store | One consistent snapshot; `ETag: "<incarnation>.<record_version>"`; 304 on `If-None-Match` match |
| `POST /records/{id}/commit` | API → Rate limiter → (Lease table) → Store ↔ `apply()` → WAL | 200 / 409 / 400 / 413 / 423 / 429 / 503 |
| `POST /records/{id}/lease` | API → Lease table | 200, or 423 `locked` |
| `DELETE /records/{id}/lease/{lease_id}` | API → Lease table | 204 / 404 |
| `GET /stats` | API → Stats (+ rate limiter count) | Counters |
| `POST /admin/reset` | API → Store, Lease table, Stats, rate limiter, WAL | Only with `--enable-admin` |
| `GET /router/stats` | Router | Node health, request counts, 503 count |
| any record path via the router | Router → owner node | 503 `node_unavailable` if not sent; 502 `upstream_error` if the outcome is unknown (ADR-037) |

---

## 4. Request flows

### 4.1 Inside one commit (any mode)

```mermaid
flowchart TD
    A["POST /records/id/commit"] --> B{"body ≤ 256 KiB<br/>and valid JSON?"}
    B -- no --> E400["400 / 413"]
    B -- yes --> C{"rate limit on<br/>and bucket empty?"}
    C -- yes --> E429["429 rate_limited"]
    C -- no --> S{"commit log<br/>healthy?"}
    S -- no --> E503["503 storage_unavailable"]
    S -- yes --> D{"lease mode?"}
    D -- yes --> L{"valid lease<br/>for this agent?"}
    L -- no --> E423["423 lease_invalid"]
    L -- yes --> F
    D -- no --> F["load current snapshot"]
    F --> G["apply(snapshot, request, incarnation)"]
    G -- "conflict / bad request" --> E409["409 / 400 / 413<br/>(no retry)"]
    G -- ok --> H{"compare-and-swap:<br/>pointer still at the<br/>snapshot we validated?"}
    H -- "no: another commit won" --> F
    H -- yes --> I["count stats · send line to WAL writer"]
    I --> J{"durability = fsync?"}
    J -- yes --> K["wait until this line and all<br/>earlier ones of the record are fsynced"]
    J -- no --> OK["200 committed"]
    K --> OK
```

Losing the compare-and-swap race is **not** a conflict. The commit is re-validated against the newer snapshot and only fails if one of the caller's declared versions really changed (FR-S09). Measured: 128,000 of 128,000 increments arrived under 16-thread stress on both stores, while last-write-wins lost about 117,000–124,000 (`evidence/T1.8.md`).

### 4.2 Two agents, one record: conflict and rebase (S5)

```mermaid
sequenceDiagram
    autonumber
    participant E as Email agent (S5)
    participant S as Server (owner of cust-1)
    participant B as Billing agent
    E->>S: GET /records/cust-1
    S-->>E: 200 (tier v4, balance v9, ...)
    B->>S: GET /records/cust-1
    S-->>B: 200 (balance v9, ...)
    Note over E: LLM writes the email (2-10 s)
    Note over B: LLM decides a billing delta
    B->>S: commit field mode, read_set balance=9, set balance (expected 9)
    S-->>B: 200, record_version 18, balance v10
    E->>S: commit field mode, read_set balance=9, set last_email_draft
    S-->>E: 409, balance expected 9 current 10, value 120, by billing-1
    Note over E: rebase: revise only what depends on balance (no GET, no full regenerate)
    E->>S: commit field mode, read_set balance=10, set last_email_draft
    S-->>E: 200, record_version 19
```

S3 (`record` mode) would get a 409 with only `"*"` at step 10, then GET and regenerate everything. S4 (`field` mode, no rebase) gets the same 409 as S5 but regenerates everything. A 409 with `"@incarnation"` (another incarnation) has nothing to rebase on, so S5 re-reads (ADR-021). Event-log excerpts of each strategy: `evidence/T2.4.md`.

### 4.3 Conditional GET with a cache hit (lab)

```mermaid
sequenceDiagram
    participant A as Agent ApiClient
    participant C as VersionedRecordCache
    participant S as Server
    A->>C: lookup /records/cust-1?fields=...
    C-->>A: cached record, ETag "3.17"
    A->>S: GET /records/cust-1, If-None-Match "3.17"
    alt record unchanged
        S-->>A: 304 Not Modified (no body)
        Note over A: use the cached record (hit)
    else a commit happened
        S-->>A: 200, ETag "3.18", full record
        A->>C: store the new record (miss)
    end
```

**Finding (owner decision: keep it as a lab, ADR-038):** in the benchmark workload the cache got **0 hits**, with 17 misses per run (`evidence/T4.2.md`). Every task commits before the next read of the same record, so each stored ETag is already old. The 304 path works (curl transcript and integration test in the same file). The cache helps only agents that re-read records nobody changed in between, such as read-mostly agents or many records per agent. That case was not measured.

### 4.4 Rate-limited commit (lab)

```mermaid
sequenceDiagram
    participant A as Agent
    participant S as Server API
    participant RL as Rate limiter
    A->>S: POST /records/cust-1/commit (agent_id billing-1)
    S->>RL: take one token for billing-1
    alt bucket has a token
        RL-->>S: allowed
        S-->>A: 200 or 409 (normal commit path)
    else bucket empty
        RL-->>S: limited, retry after N ms
        S-->>A: 429 rate_limited, Retry-After
    end
```

Measured: 16 threads on one agent for 1 s at 100/s with a burst of 10 admitted 110, within the bound of B + R × t + 1 = 111. Other agents were unaffected (`evidence/T4.3.md`). The Java client retries 429/503 with capped exponential backoff and full jitter, honouring `Retry-After` (ADR-022, ADR-029).

### 4.5 Routed request whose owner node is down (lab)

```mermaid
sequenceDiagram
    participant A as Agent
    participant R as Router
    participant N2 as Node 2 (owner)
    A->>R: POST /records/cust-7/commit
    Note over R: owner = ring.owner(hash64("cust-7")) = node 2
    alt node 2 healthy
        R->>N2: forward unchanged
        N2-->>R: 200
        R-->>A: 200
    else node 2 marked down, or the connection is refused
        R-->>A: 503 node_unavailable, Retry-After 1
        Note over R: never sent to another node (that would create a second copy)
    else sent, then timeout or reset
        R-->>A: 502 upstream_error (may or may not be applied: do not retry blindly)
    end
```

### 4.6 Crash and recovery

```mermaid
sequenceDiagram
    participant A as Agent
    participant S as Server
    participant W as WAL writer thread
    participant D as commits.log
    A->>S: commit
    S->>S: compare-and-swap (now visible to readers)
    S->>W: log line (+ ack channel in fsync mode)
    W->>D: write a batch, one fsync (group commit)
    W-->>S: durable up to this record version
    S-->>A: 200
    Note over S: kill -9 — all memory lost
    S->>D: on restart read every line
    Note over S: group by record, sort by version, stop at the first gap
    Note over S: rebuild snapshots, write start line (incarnation = max + 1), fsync
    Note over S: GET /health returns ok; old versions now get 409 @incarnation
```

---

## 5. Data placement

- **Unit of atomicity and placement: one record.** A commit touches one record; there are no cross-record transactions (NG-02).
- **Memory (per node):** a concurrent index from record id to an atomic pointer to the record's current snapshot. A snapshot is an immutable persistent map of fields, and log fields are persistent vectors, so a commit copies only the changed path, not the whole record (ADR-004). Measured: 10,000 records × 20 fields used 66 MiB of RSS (8.3 MiB empty), about 5.9 KiB per record (`evidence/T1.9.md`).
- **Disk (per node):** one JSON-lines `commits.log`. On restart the node replays it: 1,000,001 lines took 3.1 s (target < 10 s, `evidence/T1.7.md`).

| Durability | 200 is sent when | Lost on `kill -9` (measured, `evidence/T1.7.md`) |
|---|---|---|
| `none` | immediately, no log | everything |
| `async` (default) | immediately; flushed every 10 ms | the commits not yet written: 1 of 39,855 normally, 29–65 of ~20,000 under CPU overload; replay = exactly the log on disk (no fixed time bound, ADR-042) |
| `fsync` | the line and all earlier lines of that record are fsynced | 0 acknowledged commits over 3 runs |

- **Which node owns a record (cluster lab):** a stable 64-bit hash of the record id on a ring with 128 virtual points per node. The owner is the first point at or after the hash, and membership is static (`--nodes`).
- **When a node joins (FR-R03, measured on 10,000 keys, `evidence/T4.4.md`):**
  - **Ring:** 26.8 % of keys get a new owner, and all of them go to the new node.
  - **`hash % N`:** 75.5 %.
  - **Balance:** max/mean load is 1.047 on 3 nodes and 1.071 on 4 (target ≤ 1.3).
  - **No data moves (NG-01),** so the node list is changed only on an empty cluster (ADR-020).
- **Client side:** the agent's ledger (every committed op, for invariant checks) and the optional version-validated cache.

---

## 6. Failure modes

| Failure | Expected behaviour | What the client sees | How observed |
|---|---|---|---|
| Node process killed (`kill -9`) | Memory lost; on restart, replay `commits.log` (gap rule), then start a new incarnation (ADR-021) | Connection errors until restart. `fsync`: every acknowledged commit present; `async`: the commits not yet written are lost (normally < 10 ms of them). Every agent re-reads once (409 `@incarnation`) | `make crash-test`: fsync lost 0 of the acknowledged commits over 3 runs; async recovered exactly the log on disk and lost only unwritten commits, also under CPU overload; incarnations `[1, 2]` (`evidence/T1.7.md`) |
| Clean shutdown (SIGTERM) | Stop accepting, drain, flush, fsync | Connection refused afterwards; nothing lost | `sigterm: exit_code=0 committed=50 recovered=50` (`evidence/T1.7.md`) |
| Power loss / OS crash | `fsync` mode uses `F_FULLFSYNC` on macOS, which flushes the drive cache too (`evidence/T1.9.md`); `async` can lose more than its interval | — | Not tested (`kill -9` keeps the OS page cache) |
| Node down, cluster lab | Router marks it down (passively on a refused connection, actively after 3 failed health checks) | 503 `node_unavailable` + `Retry-After: 1` for its records; other records keep working; after restart its records are served again with their data (replay) | Demo: 503 51 ms after `kill -9`, other key 200, served again with `platinum` at version 2 after replay (`evidence/T4.4.md`); test: no copy on another node |
| Router crash | Stateless; restart it | Connection refused; no data lost | Not tested |
| Slow node | A forwarded request that times out (30 s) → 502 `upstream_error`; health checks (200 ms timeout) mark it down after 3 → 503 | 502 for in-flight requests (outcome unknown), then 503 | Not tested |
| Disk full / log write error | Log marked unhealthy until restart; commits refused before validation (ADR-020) | 503 `storage_unavailable` on commits and creates; GETs still work; a commit caught mid-write in `fsync` mode has an unknown outcome | `log_write_error_refuses_commits_but_reads_still_work` (injected failing file, `evidence/T1.7.md`) |
| Network partition router ↔ node | Same as node down (refused or timed out) | 503 (502 for a request caught mid-flight) | Not tested as a partition; the node-down demo covers the refused case |
| Agent dies holding a lease | Lease expires after its TTL (120 s × time scale) | Others get 423 `locked` with `retry_after_ms` until then | `expired_lease_can_be_taken_over` (50 ms TTL, `evidence/T1.5.md`) |
| Commit applied but response lost | No idempotency keys (NG-12). The router reports the ambiguous case as 502, never as retryable 503 (ADR-037) | Agent may count an applied commit as failed | Documented limitation |
| Clock jump | Leases and the rate limiter use monotonic clocks. The limiter also ignores a reading behind its stored timestamp (ADR-036) | No effect | Skew case tested (`ratelimit` unit tests, `evidence/T4.3.md`); a wall-clock jump is not tested |

---

## 7. Consistency and CAP

- **Per record, linearizable on its owner node.** Every commit is validated against the exact snapshot it replaces and installed by one atomic pointer swap. Reads see one whole snapshot, never a mix of two commits (FR-S02).
- **Visibility before durability.** A commit is visible to readers right after the swap, before its log line is fsynced. After a crash, a reader may have seen a commit that is gone; acknowledged commits are never lost in `fsync` mode (`DESIGN.md §7`).
- **Versions are valid only within one incarnation (ADR-021).** Because a commit is visible before it is durable, a crash can erase a commit someone already saw, and its version numbers get reused.
  - Each restart (and reset) starts a new incarnation. Commits that carry an older one are rejected with 409 `@incarnation`, so no client can build on a version that no longer exists.
  - The ETag carries the incarnation too, so a cached record can't be revalidated across a restart.
  - The node is the single source of truth: memory while it runs, `commits.log` after a crash.
- **Across records:** no ordering or transaction guarantees.
- **During a partition or node failure: consistency over availability (CP).** The router returns 503 rather than send a record's request to another node, which would create two diverging copies. The round-robin negative control shows this: its scripted create → get → commit failed with `get 404` (`evidence/T4.4.md`).
- **The checked strategies keep the invariants:** S0 and S2–S5 passed I1–I4 in 120 of 120 benchmark runs. The negative control S1 (last write wins) broke I1 or I3 in 24 of 24 (`results/ANALYSIS.md`, `evidence/T3.2.md`).
- **Known gap:** the lease check runs before the compare-and-swap, not inside it (fencing-token problem, `DESIGN.md §6`). Acceptable for the S2 baseline because the TTL is many orders of magnitude longer than the window.

---

## 8. Capacity estimate

Framed as **agents per node** (owner decision, ADR-038). One agent task makes about one GET and one commit (plus retries), like one `loadgen` increment, so increments/s ≈ tasks/s.

| Quantity | Measured | Source |
|---|---|---|
| Increments/s, one node, `async`, 64 records (spread keys) | 27,187 at concurrency 16; 20,479 at 64 | `results/pg/compare.csv` |
| Increments/s, one node, `fsync`, 64 records | 1,053 at 16; 873 at 64 (each acknowledgement waits for `F_FULLFSYNC`, ~5 ms; group commit batches them) | `results/pg/compare.csv`, `evidence/T1.7.md` (8 commits per fsync) |
| Increments/s, one node, `async`, **one hot record** | 2,822–4,563 at 16 (sessions differ); ~6–7 conflicts per increment | `evidence/T1.9.md`, `evidence/T4.3.md`, `evidence/T4.4.md` |
| Memory | ~5.9 KiB per record of 20 fields | `evidence/T1.9.md` |
| Router added latency | per commit request at concurrency 1: +0.05 ms p50, +0.16 ms p99; per increment (GET + commit) +0.26 ms p99; **+5.2 ms** p99 per increment at 16 workers on one record (target 1 ms missed) | `evidence/T4.4.md` |

**Agents per node.** These are assumptions, not measurements: one commit per agent every ~5 s (0.2 commits/s), taken from the latency model (`DESIGN.md §9.3`).
- **`async`, spread keys:** 20,479 (`results/pg/compare.csv`) ÷ 0.2 ≈ **100,000 agents** per node.
- **`fsync`, spread keys:** 873 (`results/pg/compare.csv`) ÷ 0.2 ≈ **4,400 agents** per node.
- **Memory:** at ~5.9 KiB per record (`evidence/T1.9.md`), 1 GiB holds about 180,000 such records.
- **Caveat:** single machine, client and server sharing 8 cores, closed loop. Treat these as orders of magnitude.

**Measured on one machine (T5.1, ADR-043).** Server and simulated agents together on the 8-core, 8 GiB M1; OCC_FIELD with as many records as agents (`evidence/T5.1.md`).
- **Real time (time scale 1.0):** 10,000, 20,000 and 30,000 agents committed every task with I1–I4 passing; p50 time to commit 4.6 / 5.2 / 7.3 s. At 40,000, each of 3 runs failed 1–2 of 80,000 tasks and p50 rose to 7.2–12.4 s.
- **Flat out (LLM delay squeezed to milliseconds):** 2,700–3,600 tasks/s at 5,000 agents.
- **The client side is the limit, not the server:**
  - At 40,000 agents the agent JVM used up to 5.5 cores; the server used up to ~1 core and at most 165 MB RSS.
  - Before the client capped requests in flight, 15,000 agents could not start at all: one connection per concurrent request ran into macOS's limit of 10,240 files per process.
- **So:** the ~100,000 above is arithmetic for the server alone and was not tested; it needs the agents spread over other machines. One laptop running both sides reached 30,000.

**Where the bottleneck is:**
- **Spread keys:** the node is far from the limit for agent workloads. With `fsync`, the disk flush is the limit, and N nodes multiply it, because each record lives on one node.
- **One hot record:** adding nodes does not help, since all of a record's commits serialize on one pointer swap. The limit is contention. At 16 agents on one record the OCC strategies used up their 6 attempts on 14–47 % of tasks (S5 17.7, S4 28.7, S3 60.3 of 128; `results/ANALYSIS.md`). The answer there is the strategy (field versions, rebase) or splitting the record, not hardware.
- **With the router:** each request pays one more hop. A single router is also a single point of failure, and a ceiling (see §9).

---

## 9. Scaling path (not built)

In priority order (owner decision, ADR-038). None of this is in the repo; NG-01 excludes it from the project.

| # | Step | What breaks today | What it would take | Cost |
|---|---|---|---|---|
| 1 | **Survive a node loss: replication per shard** | A dead node's records are unavailable (503) until it restarts | A consensus group (e.g. Raft, as in etcd) of 3 replicas per shard; the leader runs the same `apply()` + CAS and acks after a quorum appended the log line | 3× storage and memory; a quorum round trip per commit (the 2 ms target becomes network-bound); leader election and fencing |
| 2 | **Grow or shrink the cluster: rebalancing** | Records stay on their old owner (no data movement) | Copy records to their new owners (FR-R03 says ~1/(N+1) of keys), then switch ownership per key range | A migration protocol: a short write pause per range, or double writes |
| 3 | **Remove the router hop: client-side routing** | +0.05–0.16 ms per request (p50–p99, `evidence/T4.4.md`), multiplied by retry loops; one router is a SPOF and a ceiling | Agents use the same `ring.rs` / `Seeds.hash64` ring and talk to owners directly; the router stays for operations and demos (ADR-038) | Clients must learn membership changes; more connections per client |
| 4 | Several routers | One router | Stateless routers behind an L4 load balancer | Ops complexity |
| 5 | Multiple regions | — | Per-region shards with replication (step 1) and region-aware placement | Cross-region latency for shared records |
| 6 | One very hot record | All its commits serialize on one pointer | Split the record (per-field placement) or queue writers | Loses single-record atomicity |
| 7 | Change feed for other systems | Nothing reads the commits today | **Outbox pattern:** a relay tails `commits.log` and publishes to Kafka; key = record id (per-record order), event id = record id + version (consumers dedupe). Documented only (ADR-020) | A broker to run; adds no guarantee to the store |

Already built from the draft's list: **group commit**. The dedicated writer thread fsyncs a whole batch: 320 commits took 40 fsyncs (`evidence/T1.7.md`).

---

## 10. Trade-offs

| Choice | Why | What it costs | Evidence |
|---|---|---|---|
| Optimistic (versions + read set) over locks | No waiting during 2–10 s LLM calls | Wasted tokens on conflicts | On one record at 16 agents: S2 lease 1.00× tokens but 1.01× speedup and p95 330 s; S4 2.81× tokens, 2.21× speedup (`results/SUMMARY.md`) |
| Per-field over per-record versions | Disjoint writers don't conflict | Agents must declare read sets | S4 vs S3 conflicts per task: 1.86 vs 3.49, tokens 2.81× vs 4.03×, per committed task 3.62× vs 7.63× (1 record, 16 agents); equal at 2 agents (`results/ANALYSIS.md` H2, `results/SUMMARY.md`) |
| Rebase over regenerate | Shorter retries (fewer output tokens) | In this token model *more* tokens (5.72× vs S4's 2.81×; per committed task 6.63× vs 3.62×, `results/SUMMARY.md`), because a rebase re-sends the document. The 0.3 output ratio held for a real model only when it outputs just the changed sentences (0.286); a whole-text revision measured 1.003 (`results/calibration/summary.json`, ADR-041) | S5 vs S4: speedup 3.88× vs 2.21×, tokens 5.72× vs 2.81× (H3 refuted, `results/ANALYSIS.md`, ADR-032) |
| In-memory + commit log over a database | Fast commits, no extra process, one rule engine (`apply()`) | One node per record; replay time on restart | One hot record, c=1: AgentGuard `async` 10,284 increments/s vs PostgreSQL `for-update` 9,504, `version` 15,053 (`results/pg/compare.csv`). PostgreSQL's macOS commit doesn't flush the drive cache, unlike our `fsync` mode (204/s): a durability difference (`evidence/T4.1.md`) |
| PostgreSQL modes, compared | `for-update` waits (no retries); `version` is our `record` mode in SQL; `serializable` retries on 40001 | `unsafe` loses updates; `version` / `serializable` retry a lot on a hot row | `unsafe` lost 111,643 updates at c=16; the other three 0; retries per op on 1 row at c=64: `version` 14.8, `serializable` 28.4 (`evidence/T4.1.md`) |
| Atomic snapshot swap over a mutex per record | Readers never block; wins under contention | More allocation per commit; slower single-threaded | Hot record, 64 threads: arcswap 5.00 M vs mutex 1.16 M ops/s (reads), 446 k vs 243 k (writes); 1 thread: mutex ~2× faster (`evidence/T1.8.md`) |
| HTTP/JSON over gRPC | Debuggable with curl; cost negligible next to LLM latency | Larger messages | Server time 0.16 % of task time (`evidence/T3.2.md`); ADR-005 |
| Router as a separate hop | Clients need no ring; health checks in one place | +0.05–0.16 ms per request (p50–p99 at concurrency 1), multiplied by retry loops: +5.2 ms p99 per increment at 16 workers (target missed, accepted: ADR-038) | `evidence/T4.4.md` |

---

## 11. Review decisions

| # | Question | Decision | Record |
|---|---|---|---|
| Q1 | Disk full / log write error | Refuse commits with 503 `storage_unavailable` until restart; reads keep working; a commit caught mid-write in `fsync` mode has an unknown outcome | ADR-020 |
| Q2 | Node list changes move ownership but no data | Accepted lab limit: change the node list only on an empty cluster | ADR-020 |
| Q3 | Single router | Accepted for the lab (stateless, quick restart) | ADR-020 |
| Q4 | One very hot record | Future work; the 1-record benchmark case is the worst case on purpose | ADR-020 |
| Q5 | Lease fencing gap | Stays a documented gap of the S2 baseline | ADR-020 |
| Q6 | Stale reads from another node | Not possible without replication; revisit only with replication | ADR-020 |
| — | Version numbers reused after a crash (found in review) | Incarnation number in every versioned response, ETag and commit | ADR-021 |
| — | Outbox pattern + Kafka | Documented in §9 only. It keeps *other* systems in sync with us; it can't give consistency and availability together (CAP still applies), and the write path stays synchronous so agents get 200/409 at once | ADR-020 |
| F1 | Router overhead misses NFR-PERF-07 (+5.2 ms at 16 workers, `evidence/T4.4.md`) | Accept and explain: per request it is +0.05–0.16 ms, under 0.01 % of a 2–10 s LLM call; the fix is client-side routing (§9 step 3) | ADR-038 |
| F2 | What to scale first | Replication per shard (§9 step 1): a dead node's records being unavailable is the biggest gap for a coordination service | ADR-038 |
| F3 | Capacity framing | Agents per node (§8) | ADR-038 |
| F4 | Client cache with 0 hits | Keep as a lab with the finding and when it would help (§4.3) | ADR-038 |
