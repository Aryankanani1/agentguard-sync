# AgentGuard-Sync — Low-Level Design

| | |
|---|---|
| Status | **Draft 0.2** (2026-11-27) — review decisions in ADR-021, ADR-022 |
| Builds on | `docs/HLD.md` (boxes and flows), `DESIGN.md` (wire formats and algorithms — still the source of truth) |
| Scope | Modules, data structures, storage choice, caching, the threading model in Rust and Java, error handling, tests |
| Built so far | `model.rs`, `apply.rs`, `store/` (T1.1–T1.3). Everything else is the plan and says so. |

---

## 1. Module map (Rust server, `server/src/`)

```mermaid
flowchart TD
    MAIN["main.rs<br/>CLI, runtime, wiring"] --> API
    API["api.rs<br/>axum handlers, limits,<br/>error → HTTP mapping"] --> STORE
    API --> LEASE["lease.rs<br/>lease table"]
    API --> RL["ratelimit.rs<br/>token bucket"]
    API --> STATS["stats.rs<br/>atomic counters"]
    STORE["store/mod.rs<br/>trait Store"] --> ARC["store/arcswap.rs<br/>ArcSwapStore"]
    STORE --> MTX["store/mutex.rs<br/>MutexStore (T1.8)"]
    ARC --> APPLY["apply.rs<br/>pure validation"]
    MTX --> APPLY
    APPLY --> MODEL["model.rs<br/>types + wire format"]
    ARC --> WAL["wal.rs<br/>writer thread, replay"]
    ROUTER["router.rs + ring.rs<br/>cluster lab (T4.4)"] -.-> API
```

| Module | Responsibility | Depends on | Status |
|---|---|---|---|
| `model.rs` | `Kind`, `Value`, `Field`, `Snapshot`; commit request/response DTOs; `ErrorCode` | serde, imbl | **built** (T1.2) |
| `apply.rs` | Every validation rule; builds the next snapshot. Pure: no I/O, atomics or clocks | `model` | **built** (T1.2) |
| `store/` | `Store` trait; `ArcSwapStore` with the compare-and-swap loop | `apply`, arc-swap, dashmap | **built** (T1.3) |
| `api.rs` | Routes, body limit, `Rejection`/`StoreError` → status + JSON body | `store`, `lease`, `stats` | T1.4 |
| `lease.rs` | Acquire / release / check leases | dashmap | T1.5 |
| `stats.rs` | Counters, `/stats` DTO | atomics | T1.6 |
| `wal.rs` | Commit-log writer, contiguous acks, replay | std fs | T1.7 |
| `store/mutex.rs` | `MutexStore` for comparison | `apply`, dashmap | T1.8 |
| `ratelimit.rs`, `ring.rs`, `router.rs` | Labs | — | T4.3, T4.4 |

Rule from `DESIGN.md §4`: **`apply()` is the only place validation lives.** The store decides *when* to install; `apply()` decides *whether* the commit is valid.

---

## 2. Data structures

### 2.1 Record and fields (`server/src/model.rs:23-70`)

```rust
enum Value { Scalar(serde_json::Value), Log(imbl::Vector<String>) }      // the variant decides the kind
struct Field { value: Value, version: u64, updated_by: Arc<str> }       // version: 1 on create, +1 per write
struct Snapshot { record_version: u64, fields: imbl::OrdMap<String, Field> }  // immutable once published
```

| Choice | Why | Cost |
|---|---|---|
| `imbl::OrdMap` / `imbl::Vector` (persistent) | `cur.clone()` shares structure; a commit copies only the path to the changed field. The spike measured 32,000 appends at 33.99 s with `Vec` vs 0.39 s with `imbl` (`evidence/T0-design-spike/EVIDENCE.md`, ADR-004) | More pointer-chasing on reads than a flat `Vec` |
| `Value` as an enum, not `kind` + `value` | A log can't hold a scalar; invalid states can't be built | A `match` wherever the kind matters |
| `Arc<str>` for `updated_by` | One allocation per commit, shared by every field it touches | — |
| `serde_json::Value` for scalars | Agents store strings, numbers, objects; no schema | Size checked by serializing (16 KiB limit) |
| Absent field = version 0 (`Snapshot::version_of`) | "Create with `expected_version: 0`" works with the same check as an update | — |
| Node-wide `incarnation: u64`, passed to `apply()` (ADR-021) | Versions are only valid within one incarnation; keeps `apply()` pure and `Snapshot` unchanged | Every agent re-reads once after a restart |

### 2.2 The record index (`server/src/store/arcswap.rs:21-23`)

```
DashMap<String, Arc<ArcSwap<Snapshot>>>

  shard 0..N (each an RwLock)            per record                      snapshots
 ┌────────────────────────┐      ┌───────────────────────┐      ┌──────────────────────────┐
 │ "cust-1" ──────────────┼────► │ Arc<ArcSwap<Snapshot>>│────► │ Arc<Snapshot> v17        │◄── readers holding v17
 │ "cust-2" ──► …         │      │  (atomic pointer)     │      └──────────────────────────┘
 └────────────────────────┘      └───────────────────────┘ swap ►┌──────────────────────────┐
                                                                  │ Arc<Snapshot> v18 (new)  │◄── new readers
                                                                  └──────────────────────────┘
```

Three layers, three jobs:
1. **`DashMap`** finds the record: sharded `RwLock`s, held only for the lookup.
2. **`Arc<…>`** lets a commit keep the cell after releasing the shard lock (`arcswap.rs:49-55` clones it out first), so no lock is held while committing.
3. **`ArcSwap<Snapshot>`** is the atomic pointer to the current version. Readers `load_full()` an `Arc<Snapshot>` and keep a complete, unchanging version for as long as they hold it (test `a_reader_keeps_its_snapshot_while_commits_happen`). Old versions are freed when the last reader drops them.

### 2.3 Planned structures

| Structure | Type | Task |
|---|---|---|
| Lease table | `DashMap<String, Lease { lease_id: String, agent_id: Arc<str>, expires_at: Instant }>` | T1.5 |
| Stats | `struct Stats { commits: [AtomicU64; 4], conflicts: [AtomicU64; 2], cas_retries, stale, leases… }` | T1.6 |
| WAL queue | `mpsc` of `(line: String, ack: Option<oneshot::Sender<…>>)` | T1.7 |
| Contiguous-ack state | per record: `durable_upto: u64` and pending acks `BTreeMap<rv, Sender>` | T1.7 |
| Rate limiter | `DashMap<Arc<str>, AtomicU64>`, word = `milli_tokens << 32 \| last_ms` | T4.3 |
| Hash ring | sorted `Vec<(u64 point, node index)>`, binary search | T4.4 |

---

## 3. Storage: why in memory + a commit log, not a database

What the store must do on every commit: compare **many** field versions (the read set) against the current record, reject with the current values of every changed field, and install the new version atomically — in about a millisecond (NFR-PERF-01).

| Option | How per-field OCC would work | Verdict |
|---|---|---|
| **In memory + append-only log (chosen)** | `apply()` on an in-memory snapshot; one pointer swap; one log line per commit; replay on restart | Simplest way to get atomic validate-and-write with rich 409s. Costs: data must fit in RAM (10,000 records × 20 fields measured at 66 MiB RSS, target < 256 MiB, `evidence/T1.9.md`), restart time = replay (1,000,001 lines measured at 3.1 s, target < 10 s, `evidence/T1.7.md`), one node |
| PostgreSQL | One row per field with a version column, then `SELECT … FOR UPDATE` on the read set, or `SERIALIZABLE` and retry on SQLSTATE 40001. Record-level OCC is easy: `UPDATE … WHERE version = $v` | Works, but every commit is a network round trip plus a WAL flush, and building the 409 body needs a second query. T4.1 measures the four SQL modes on the simple increment workload |
| Redis `WATCH` / `MULTI` | Watch the whole key → record-level conflicts only, no per-field read sets | Too coarse (S-Bus compared against it) |
| Embedded KV (RocksDB, sled) | Durable map, but we'd still write the CAS validation on top | Adds compaction and tuning for nothing at this size |

What would change the choice: data larger than RAM, or needing to survive a node loss — then a replicated log (Raft, as in etcd) or a database with replication.

---

## 4. Caching

| Where | What | Why |
|---|---|---|
| Server | **No cache.** The current snapshot already *is* in memory; a GET is `load_full()` + serialize | A cache would only add a second copy to keep consistent |
| Client (T4.2, off in benchmarks) | `VersionedRecordCache`: LRU by URL (`LinkedHashMap` in access order + `removeEldestEntry`), guarded by one `ReentrantLock` | Saves the body and its parsing when nothing changed |
| Protocol | Conditional GET: `ETag = "<record_version>"`, `If-None-Match` → `304` | The server confirms freshness on every use |

- **Why it is safe:** a cached record is used only after a 304. And even a stale read could only cause a 409 later, never a lost update, because every commit is validated by the server.
- **What it does *not* save:** the round trip — each GET still asks the server. It saves bytes and parsing.
- **Why not a TTL cache:** it would serve stale data without asking → agents act on old facts → more 409s → more tokens.
- **Push invalidation** (the Kafka change feed in `HLD.md §9`) would let clients skip the round trip; documented only (ADR-020).

---

## 5. Concurrency in the Rust server

### 5.1 Threads and tasks

```mermaid
flowchart LR
    subgraph RT["tokio runtime (one worker thread per core)"]
        H1["request task"]
        H2["request task"]
        H3["request task"]
    end
    H1 -->|"commit: load, apply, CAS (no await inside)"| ST[("store<br/>atomic pointers")]
    H2 --> ST
    H3 --> ST
    H1 -->|"log line (+ ack channel)"| Q["mpsc queue"]
    H2 --> Q
    Q --> W["WAL writer<br/>dedicated OS thread<br/>one fsync per batch (ADR-022)"]
    W --> F[("commits.log")]
    W -.->|"fsync mode: ack when durable"| H1
```

- Each HTTP request runs as a tokio task. The commit path (load → `apply()` → CAS) is plain CPU work with **no `.await` inside**, so nothing is ever held across an await point.
- **One writer owns the log file.** Handlers send lines through a channel; ordering comes from the single writer, so the file needs no lock. In `fsync` mode the handler awaits a one-shot ack.

### 5.2 Shared state and the primitive guarding it

| Shared state | Primitive | Why | Lock-free? |
|---|---|---|---|
| Record index | `DashMap` (sharded `RwLock`) | Lookups are frequent and short; inserts rare | No — say "sharded locks" (NFR-DOC-02) |
| Current snapshot of a record | `ArcSwap` compare-and-swap | Readers never block; writers retry on a lost race | **Yes** (commit path) |
| Leases | `DashMap` entry API | Exclusive per record — pessimistic on purpose | No |
| Counters | `AtomicU64`, `Relaxed` | Independent numbers; nothing else is published through them | Yes |
| Rate-limiter bucket | `AtomicU64` CAS loop on one packed word | All state fits in one word | Yes |
| Commit log | Single owner + channel | No lock on the file | — |

### 5.3 Why the commit loop is correct (`server/src/store/arcswap.rs:49-74`)

1. `cur = cell.load_full()` — a strong reference to the snapshot we will validate.
2. `apply(&cur, req)` reads only `cur` (it is pure), so the decision is about exactly that version.
3. `compare_and_swap(&cur, next)` installs `next` **only if the pointer still equals `cur`**. If another commit got in between, the pointer changed, the swap fails, and we go back to step 1 with the newer snapshot.
4. **ABA can't happen:** we still hold `cur`, so its memory can't be freed and reused for a different snapshot at the same address.
5. **Memory ordering:** `ArcSwap` publishes the new pointer with (at least) release semantics and loads it with (at least) acquire semantics, so a reader that sees `v18` also sees every field written into `v18`. The `cas_retries` counter uses `Relaxed` because it orders nothing else.
6. **Progress:** lock-free (some commit always succeeds) but not wait-free — under heavy contention one thread can keep losing. Measured worst case on purpose: 64 threads on one field, 270,224–621,293 client-side conflicts and 182,403–377,171 internal CAS retries for 128,000 commits (`evidence/T1.3.md`). Agents bound this with at most 6 attempts per task (FR-C07).

---

## 6. Concurrency in the Java agents

| Concern | Choice | Why |
|---|---|---|
| One agent | One **virtual thread** (`Executors.newVirtualThreadPerTaskExecutor()`) | Agents spend almost all their time blocked (HTTP, simulated LLM sleep); a blocked virtual thread frees its carrier thread |
| Locks | `ReentrantLock`, `Semaphore`; **no `synchronized`** around blocking work | On Java 21, blocking inside `synchronized` pins the carrier thread (ADR-011) |
| S0 serial | `new Semaphore(1, true)` (fair) | One task at a time across all agents, in arrival order |
| HTTP | One shared `java.net.http.HttpClient` | Thread-safe, pools connections |
| Randomness | A new `SplittableRandom` per LLM call, seeded from `(seed, agent, task, kind, attempt)` | No shared RNG: no contention, and every strategy gets identical draws (NFR-REP-01/02) |
| Ledger, metrics | `ConcurrentLinkedQueue` / `LongAdder` | Many writers, read once at the end |
| Event log (JSONL) | One `BufferedWriter` behind a `ReentrantLock` (ADR-022) | Simple; lines never interleave |
| Retries of 429 / 503 | Exponential backoff with full jitter, honouring `Retry-After` (ADR-022) | Safe: the server refused before applying anything. Spreads out retry waves |
| Client cache | `LinkedHashMap` + `ReentrantLock` | `LinkedHashMap` in access order mutates on `get`, so even reads need the lock |

---

## 7. Error handling

```
apply.rs: Rejection ──► store: StoreError ──► api.rs: one mapping to status + JSON body (DESIGN §3.7)
```

| Error | Status / code |
|---|---|
| `Rejection::Conflict` | 409 `version_conflict` (`ConflictResponse` body; one `@incarnation` entry if the incarnation differs, ADR-021) |
| `Rejection::BadRequest` | 400 `bad_request` |
| `Rejection::KindMismatch` | 400 `kind_mismatch` |
| `Rejection::PayloadTooLarge` | 413 `payload_too_large` |
| `StoreError::NotFound` / `AlreadyExists` | 404 `not_found` / 409 `already_exists` |
| Lease errors (T1.5) | 423 `locked` / `lease_invalid` |
| Log unhealthy (T1.7, ADR-020) | 503 `storage_unavailable` |

- Errors are `thiserror` enums; only `api.rs` knows about HTTP. No `unwrap()` outside tests and commented startup code (NFR-MAINT-02).
- Java: `ApiException(status, code, body)`; a 409 is parsed into `ConflictResponse`; 429 becomes `RateLimitedException(retryAfterMs)`.

---

## 8. Key algorithms (where to find them)

| Algorithm | Spec | Code |
|---|---|---|
| Validate + build next snapshot | `DESIGN.md §4` | `server/src/apply.rs:45-93` |
| CAS commit loop | `DESIGN.md §4` | `server/src/store/arcswap.rs:49-74` |
| Contiguous ack in `fsync` mode | `DESIGN.md §7` | T1.7 — after each fsync, for each record advance `durable_upto` while the next version is durable, then fire those acks |
| Replay with gap rule | `DESIGN.md §7` | T1.7 |
| Token bucket `take()` | `DESIGN.md §16.3` | T4.3 |
| Ring owner lookup | `DESIGN.md §16.4` | T4.4 |

---

## 9. Tests by layer

| Layer | Kind | Where | Example |
|---|---|---|---|
| `model` | Unit, JSON round trips | `model.rs` tests | `commit_request_round_trips_design_example` |
| `apply` | Unit, one per branch | `apply/tests.rs` | `field_mode_rejects_stale_read_set_on_unwritten_field` |
| `store` | Unit + multithreaded stress with a negative control | `store/arcswap.rs`, `tests/stress.rs` | 128,000 / 128,000 vs LWW losing updates |
| HTTP | Handler tests without sockets (`oneshot`) | `tests/http_api.rs` (T1.4) | every error code |
| Durability | `kill -9` crash test | `scripts/crash_test.sh` (T1.7) | acknowledged commits survive |
| Java | Unit with fake client; contract tests tagged `integration` | `agents/` (T2.x) | S5 never re-GETs on 409 |
| System | Smoke + benchmark with invariants I1–I4 | T2.6, T3.x | S1 fails I1/I3, others pass |

---

## 10. Review decisions (ADR-022)

| # | Question | Decision |
|---|---|---|
| L1 | Where the commit-log writer runs | A dedicated OS thread; one fsync per batch of queued lines (group commit) |
| L2 | Index type | Keep `DashMap`; "lock-free" only for the per-record commit path |
| L3 | Log fields grow forever | Accepted for the benchmark; listed as a limitation (NG-14) |
| L4 | Java event log | One `BufferedWriter` behind a `ReentrantLock` |
| L5 | `MutexStore` granularity | One `Mutex` per record |
| — | Client retries of 429/503 | Exponential backoff with full jitter, honouring `Retry-After` |
| — | Version reuse after a crash (ADR-021) | Incarnation number; `apply(cur, req, incarnation)` |

---

## 11. Hot keys, stampedes and the source of truth

**Hot reads** (many GETs of one record) are cheap: a read takes a reference to the current immutable snapshot — no lock, no copy, never blocks a writer.

**Hot writes** (many agents committing to one record) are the real problem and the benchmark's 1-record case on purpose. A record is the unit of atomicity, so its writes must be ordered in one place — its atomic pointer. We make conflicts cheaper rather than impossible: per-field versions (disjoint writers don't conflict), appends never conflict, rebase instead of regenerate, at most 6 attempts with jitter (FR-C07).

**Spreading keys over nodes:** many keys — yes, the consistent-hash router (T4.4). One key — no: splitting a record over several stores breaks single-record atomicity unless we add distributed transactions or consensus (NG-01, NG-02). The exception is commutative operations: a pure counter can be split into shards (`balance#0..#3`, write to any shard, read = sum) because additions never conflict — the same reason appends never conflict. Our read-modify-write documents need the exact version the agent read, so that does not apply to them.

**Cache stampede:** the classic one (a popular cached item expires and every client hits the database at once) cannot happen: the server has no expiring cache — the in-memory store is the data — and the client cache never expires on a timer; it revalidates with an ETag each time. The cousin we do have is a **retry wave**: one commit lands on a hot record and every other agent gets a 409 at the same moment, or a node restarts and every client returns at once. Defences: random jitter and the 6-attempt cap (FR-C07), `Retry-After` on 429/503 with backoff and full jitter (ADR-022), and rebase making each retry cheaper.

**Who holds the truth:** the record's owner node — its current in-memory snapshot while it runs, `commits.log` after a crash. Agents, the client cache and the ledger hold copies or claims (versions) that the server checks; the router holds no data; there are no replicas. Versions identify which truth a client saw, and the incarnation (ADR-021) makes sure versions from before a crash are never mistaken for current ones.
