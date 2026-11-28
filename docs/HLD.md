# AgentGuard-Sync — High-Level Design

| | |
|---|---|
| Status | **Draft 0.3** (2026-11-27) — review decisions in ADR-020, ADR-021 |
| Implements | FR-D04, `DESIGN.md §16.6` |
| Detail lives in | `DESIGN.md` (API, algorithms, layouts) — this document is the map, not the manual |
| Numbers | Targets cite their NFR ID. Measured numbers are added only from `results/` or `evidence/` as the tasks that measure them finish (T1.7, T1.9, T3.2, T4.1, T4.4). Anything else says "not measured yet". |

---

## 1. Context and design principles

AgentGuard is a traditional service inside the agent's loop. Validation is fast and deterministic: `apply()` is a pure function, so the same snapshot and request always give the same answer. The *order* of concurrent commits is not deterministic: whichever compare-and-swap lands first wins, and the other is re-validated. What is new is the clients. Each agent does **GET → LLM for 2–10 s → commit** (`DESIGN.md §1`, latency model §9.3). That multi-second gap between reading and writing is the whole reason the project exists.

**The bottleneck is contention, not throughput.** Each agent commits roughly once every few seconds, so the design question is "what happens when two agents changed the same fields during that gap", not "how many requests per second can we handle". The target is that coordination stays a small part of task time: server round trips ≤ 1 % of total task time (NFR-PERF-02, measured by `server_time_share` in T3.2 — not measured yet) and commit p99 ≤ 2 ms at 16 concurrent clients (NFR-PERF-01): measured 1.07 ms on one hot record (`evidence/T1.9.md`; a full read-modify-write increment with its conflict retries took 25 ms at p99 there).

**Don't hold locks while the model thinks.** A lease held during a 10-second LLM call blocks every other agent that wants **the same record** (leases are per record, `DESIGN.md §6`). So the main path is optimistic: versions plus a declared read set. Leases (strategy S2) are not wrong — they waste no tokens (hypothesis H4: ≈ 1.0× serial) — but agents wait for each other. That trade-off is what the benchmark measures.

**A 409 must be useful, because retries cost money.** In `field` mode the conflict response lists exactly which fields changed, with their current values and who changed them (FR-S08, `DESIGN.md §3.4`). That lets S5 rebase just those fields instead of re-reading and regenerating everything. In `record` mode the 409 carries only `"*"` with the versions, so S3 must re-read and regenerate — that contrast is the point of S3 vs S5.

**Workflow, not autonomous agent.** The agent's code decides when to GET and when to commit; the (simulated) model only writes the content. In the terms of Anthropic's *Building effective agents*, that is a workflow. With a real agent, the model itself would call a `commit_record` tool; an MCP server in front of AgentGuard is a possible follow-up after the core project, not part of it.

### 1.1 Requirements in one table

| Area | What | IDs |
|---|---|---|
| Correctness | No lost updates in checked modes; appends and disjoint fields never conflict; stale read sets rejected | FR-S03, FR-S06, FR-S07, NFR-COR-01..05 |
| Useful conflicts | 409 names each changed field with current value and writer | FR-S08 |
| Durability | JSON-lines commit log; `none` / `async` / `fsync`; acknowledged commits survive `kill -9` in `fsync` | FR-S13, NFR-REL-01..05 |
| Speed | Commit p99 ≤ 2 ms at concurrency 16; 32,000 appends < 2 s | NFR-PERF-01, NFR-PERF-03 |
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

    RT["agentguard-router :8080<br/>consistent hash, 128 vnodes<br/>health checks (lab, T4.4)"]

    subgraph N1["Node 1 :8081 — agentguard-server"]
        direction TB
        API["HTTP API (axum)<br/>size limits · errors · ETag"]
        RL["Rate limiter<br/>token bucket, off by default"]
        ST["Store<br/>index → atomic pointer to Snapshot"]
        AP["apply()<br/>pure validation + next snapshot"]
        LS["Lease table"]
        SS["Stats<br/>atomic counters"]
        WW["WAL writer task"]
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
    PG[("PostgreSQL 18<br/>baseline lab, T4.1")]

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

| Component | Responsibility | State | Built in | Status |
|---|---|---|---|---|
| Agent (Java) | Runs tasks: GET → LLM → commit; strategy decides lease / mode / what to do on 409 | none shared | T2.3–T2.5 | planned |
| SimulatedLlm | Seeded latency and token counts; no network | none | T2.2 | planned |
| VersionedRecordCache | Optional client cache; returns a cached record only after a 304 | per-agent memory | T4.2 | planned |
| Runner, Ledger, InvariantChecker | Start agents, record every committed op, check I1–I4, write CSV | run files | T2.5 | planned |
| HTTP API | Routes, body limit 256 KiB, error mapping, ETag/304 | none | T1.4, T4.2 | planned |
| Rate limiter | Token bucket per `agent_id`, 429 when empty | one packed word per agent | T4.3 | planned |
| Store | Record index + one atomic snapshot pointer per record; the CAS commit loop | **all records (memory)** | T1.3 | next |
| `apply()` | Every validation rule; builds the next snapshot | none (pure) | T1.2 | **built** (`server/src/apply.rs`) |
| Data model | Records, fields, versions, wire types | — | T1.2 | **built** (`server/src/model.rs`) |
| Lease table | Exclusive, time-limited leases (pessimistic baseline) | one entry per leased record | T1.5 | planned |
| Stats | Commit/conflict/retry/stale counters | atomics | T1.6 | planned |
| WAL writer | Single owner of `commits.log`; flush / fsync; contiguous acks | file + small buffer | T1.7 | planned |
| Router | Owner lookup on a hash ring, health checks, 503 when owner is down | health table | T4.4 | planned |
| loadgen | Server overhead and Postgres comparison without any LLM | none | T1.9, T4.1 | planned |

---

## 3. API (who handles what)

Full request/response bodies: `DESIGN.md §3`.

| Endpoint | Handled by | Notes |
|---|---|---|
| `GET /health` | API | `ok` |
| `POST /records` | API → Store | 201, or 409 `already_exists` |
| `GET /records/{id}` | API → Store | One consistent snapshot; `ETag` = record version; 304 on match (T4.2) |
| `POST /records/{id}/commit` | API → Rate limiter → (Lease table) → Store ↔ `apply()` → WAL | 200 / 409 / 400 / 413 / 423 / 429 |
| `POST /records/{id}/lease` | API → Lease table | 200, or 423 `locked` |
| `DELETE /records/{id}/lease/{lease_id}` | API → Lease table | 204 / 404 |
| `GET /stats` | API → Stats | Counters |
| `POST /admin/reset` | API → Store, Lease table, Stats, WAL | Only with `--enable-admin` |
| `GET /router/stats` | Router | Node health, request counts, 503 count |

---

## 4. Request flows

### 4.1 Inside one commit (any mode)

```mermaid
flowchart TD
    A["POST /records/id/commit"] --> B{"body ≤ 256 KiB<br/>and valid JSON?"}
    B -- no --> E400["400 / 413"]
    B -- yes --> C{"rate limit on<br/>and bucket empty?"}
    C -- yes --> E429["429 rate_limited"]
    C -- no --> D{"lease mode?"}
    D -- yes --> L{"valid lease<br/>for this agent?"}
    L -- no --> E423["423 lease_invalid"]
    L -- yes --> F
    D -- no --> F["load current snapshot"]
    F --> G["apply(snapshot, request)"]
    G -- "conflict / bad request" --> E409["409 / 400 / 413<br/>(no retry)"]
    G -- ok --> H{"compare-and-swap:<br/>pointer still at the<br/>snapshot we validated?"}
    H -- "no: another commit won" --> F
    H -- yes --> I["count stats · send line to WAL writer"]
    I --> J{"durability = fsync?"}
    J -- yes --> K["wait until this line and all<br/>earlier ones of the record are fsynced"]
    J -- no --> OK["200 committed"]
    K --> OK
```

Losing the compare-and-swap race is **not** a conflict: the commit is re-validated against the newer snapshot and only fails if one of the caller's declared versions really changed (FR-S09).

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

S3 (`record` mode) would get a 409 with only `"*"` at step 10, then GET and regenerate everything. S4 (`field` mode, no rebase) gets the same 409 as S5 but regenerates everything.

### 4.3 Conditional GET with a cache hit (lab, T4.2)

```mermaid
sequenceDiagram
    participant A as Agent ApiClient
    participant C as VersionedRecordCache
    participant S as Server
    A->>C: lookup URL /records/cust-1
    C-->>A: cached record, ETag "17"
    A->>S: GET /records/cust-1, If-None-Match "17"
    alt record unchanged
        S-->>A: 304 Not Modified (no body)
        Note over A: use the cached record (hit)
    else a commit happened
        S-->>A: 200, ETag "18", full record
        A->>C: store the new record (miss)
    end
```

### 4.4 Rate-limited commit (lab, T4.3)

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

### 4.5 Routed request whose owner node is down (lab, T4.4)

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
    else node 2 marked down (3 failed health checks)
        R-->>A: 503 node_unavailable, Retry-After 1
        Note over R: never sent to another node (that would create a second copy)
    end
```

### 4.6 Crash and recovery (T1.7)

```mermaid
sequenceDiagram
    participant A as Agent
    participant S as Server
    participant W as WAL writer
    participant D as commits.log
    A->>S: commit
    S->>S: compare-and-swap (now visible to readers)
    S->>W: log line (+ ack channel in fsync mode)
    W->>D: write, fsync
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
- **Memory (per node):** a concurrent index from record id to an atomic pointer to the record's current snapshot. A snapshot is an immutable persistent map of fields; log fields are persistent vectors, so a commit copies only the changed path, not the whole record (ADR-004).
- **Disk (per node):** one JSON-lines `commits.log`. On restart the node replays it; counters start at 0.

| Durability | 200 is sent when | Lost on crash |
|---|---|---|
| `none` | immediately, no log | everything |
| `async` (default) | immediately; flushed every 10 ms | at most the last flush interval (NFR-REL-02) |
| `fsync` | the line and all earlier lines of that record are fsynced | no acknowledged commit (NFR-REL-01) |

- **Which node owns a record (cluster lab):** a stable 64-bit hash of the record id on a ring with 128 virtual points per node; the owner is the first point at or after the hash. Membership is static (`--nodes`).
- **When a node joins:** about 1/(N+1) of keys get a new owner (target 15–35 % for 3 → 4 nodes, FR-R03 — not measured yet). **No data moves** (NG-01), so the node list is changed only on an empty cluster (ADR-020).
- **Client side:** the agent's ledger (every committed op, for invariant checks) and the optional version-validated cache.

---

## 6. Failure modes

| Failure | Expected behaviour | What the client sees | How observed |
|---|---|---|---|
| Node process killed (`kill -9`) | Memory lost; on restart, replay `commits.log` (gap rule), then start a new incarnation (ADR-021) | Connection errors until restart; `fsync`: every acknowledged commit present; `async`: ≤ 10 ms of commits lost; every agent re-reads once (409 `@incarnation`) | Planned: `scripts/crash_test.sh` (T1.7) |
| Power loss / OS crash | Not covered: `kill -9` keeps the OS page cache | — | Not tested (`DESIGN.md §15`) |
| Node down, cluster lab | Router marks it down after 3 failed health checks (500 ms interval, 200 ms timeout) | 503 `node_unavailable` for its records; other records keep working | Planned: T4.4 demo |
| Router crash | Stateless; restart it | Connection refused; no data lost | Not tested |
| Slow node | Health checks time out → marked down | 503 for its records while down | Not tested |
| Disk full / log write error | Log marked unhealthy until restart; commits refused before validation (ADR-020) | 503 `storage_unavailable` on commits; GETs still work; a commit caught mid-write in `fsync` mode has an unknown outcome | Planned: T1.7 write-error test |
| Network partition router ↔ node | Same as node down | 503 for that node's records | Not tested |
| Agent dies holding a lease | Lease expires after its TTL (120 s × time scale) | Other agents get 423 until then | Planned: lease expiry test (T1.5) |
| Commit applied but response lost | Client does not retry at HTTP level; no idempotency keys (NG-12) | Agent may count it as failed | Documented limitation |
| Wall-clock jump | Leases and the rate limiter use a monotonic clock | No effect | By design, not tested |

---

## 7. Consistency and CAP

- **Per record, linearizable on its owner node.** Every commit is validated against the exact snapshot it replaces, installed by one atomic pointer swap. Reads see one whole snapshot, never a mix of two commits (FR-S02).
- **Visibility before durability.** A commit is visible to readers right after the swap, before the log line is fsynced. After a crash, a reader may have seen a commit that is gone; acknowledged commits are never lost in `fsync` mode (`DESIGN.md §7`).
- **Versions are valid only within one incarnation (ADR-021).** Because a commit is visible before it is durable, a crash can erase a commit someone already saw, and its version numbers get reused. Each restart (and reset) starts a new incarnation; commits that carry an older one are rejected with 409 `@incarnation`, so no client can build on a version that no longer exists. The node itself is the single source of truth: memory while it runs, `commits.log` after a crash.
- **Across records:** no ordering or transaction guarantees.
- **During a partition or node failure: consistency over availability (CP).** The router returns 503 rather than send a record's request to another node, which would create two diverging copies (the round-robin negative control, FR-R04, shows this).
- **Known gap:** the lease check runs before the compare-and-swap, not inside it (fencing-token problem, `DESIGN.md §6`). Acceptable for the S2 baseline because the TTL is many orders of magnitude longer than the window.

---

## 8. Capacity estimate (to be filled from measurements)

| Quantity | Source | Value |
|---|---|---|
| Commits/s per node, p50/p99 at concurrency 1/16/64 | `loadgen` (T1.9), one hot record, async | 7,404 / 2,822 / 937 increments/s; commit p99 0.16 / 1.07 / 3.37 ms; conflict-free appends 35,793 commits/s at 16 (`evidence/T1.9.md`) |
| Memory for 10,000 records × 20 fields | T1.9 (target < 256 MiB, NFR-PERF-04) | 66 MiB RSS (8.3 MiB empty) (`evidence/T1.9.md`) |
| Router added p99 | T4.4 (target ≤ 1 ms at 16, NFR-PERF-07) | not measured yet |
| Load offered by agents | Assumption from the latency model (`DESIGN.md §9.3`): one commit per agent every ~2–10 s | 1,000 agents ≈ 100–500 commits/s (arithmetic on assumptions, not a measurement) |

How to read it once filled: if one node handles far more commits/s than the agents offer, the server is not the bottleneck and the limit is **contention on hot records** — many agents on the same record serialize on one pointer swap and retry. Adding nodes does not help a single hot record.

---

## 9. Scaling path (not built)

| Step | What breaks first | What it would take | Cost |
|---|---|---|---|
| 1 → 3 nodes | Nothing for disjoint records | The router (T4.4) | One extra hop |
| Add / remove nodes | Records stay on the old owner (no data movement) | Rebalancing: copy records to new owners, then switch ownership | Migration protocol, double-writes or a pause |
| Survive a node loss | Its records are unavailable (503) | Replication per shard with consensus (e.g. Raft, as in etcd) | 2–3× storage, a quorum round trip per commit |
| Many clients | Single router | Several stateless routers behind an L4 load balancer, or client-side hashing | Ops complexity |
| One very hot record | All its commits serialize on one pointer | Split the record (per-field placement) or queue writers | Loses single-record atomicity |
| Other systems need to know about changes | Nothing reads the commits today | **Change feed (outbox pattern):** a background relay tails `commits.log` and publishes each line to Kafka; key = record id (per-record order), event id = record id + record version (consumers dedupe). Documented only (ADR-020) | A broker to run; adds no guarantee to the store itself |
| Survive a node loss without consensus code | — | **Kafka as the replicated log:** each node consumes its partition; a standby takes over when the owner dies | Every commit waits for broker acks (breaks the 2 ms target), failover + fencing of a "zombie" owner; this is replication (NG-01) |
| `fsync` throughput | One fsync per acknowledged commit | Group commit: fsync several queued lines at once (the single writer task makes this natural) | Slightly higher latency per commit |

---

## 10. Trade-offs

| Choice | Why | What it costs | Evidence |
|---|---|---|---|
| Optimistic (versions + read set) over locks | No waiting during 2–10 s LLM calls | Wasted tokens on conflicts | Benchmark T3.2 (H1–H5) |
| Per-field over per-record versions | Disjoint writers don't conflict | Agents must declare read sets | ADR-002; S3 vs S4 in T3.2 |
| Rebase over regenerate | Cheaper retry | Assumes a revision costs ~30 % of a full output (assumption, `DESIGN.md §9.4`) | T3.2; real-LLM calibration later |
| In-memory + commit log over a database | Microsecond commits, simple | Single node, replay time on restart | Postgres comparison T4.1 |
| Atomic snapshot swap over a mutex per record | Readers never block | More allocation per commit | Microbenchmark T1.8 |
| HTTP/JSON over gRPC | Debuggable with curl; cost negligible next to LLM latency | Larger messages | ADR-005; NFR-PERF-02 |

---

## 11. Review decisions (ADR-020)

| # | Question | Decision |
|---|---|---|
| Q1 | Disk full / log write error | Refuse commits with 503 `storage_unavailable` until restart; reads keep working; a commit caught mid-write in `fsync` mode has an unknown outcome |
| Q2 | Node list changes move ownership but no data | Accepted lab limit: change the node list only on an empty cluster |
| Q3 | Single router | Accepted for the lab (stateless, quick restart) |
| Q4 | One very hot record | Future work; the 1-record benchmark case is the worst case on purpose |
| Q5 | Lease fencing gap | Stays a documented gap of the S2 baseline |
| Q6 | Stale reads from another node | Not possible without replication; revisit only with replication |
| — | Version numbers reused after a crash (found in review) | Incarnation number in every versioned response and in commits (ADR-021) |
| — | Outbox pattern + Kafka | Documented in §9 only. It keeps *other* systems in sync with us; it cannot give consistency and availability together (CAP still applies), and the write path must stay synchronous so agents get 200/409 at once |
