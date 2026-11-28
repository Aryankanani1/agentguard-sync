# AgentGuard-Sync — Design and API Specification

| | |
|---|---|
| Version | 1.1 (1.0: 2026-11-01) — adds §16 learning labs, error codes 429/503, limitation notes (ADR-014) |
| Date | 2026-11-19 |
| Implements | `REQUIREMENTS.md`, `NON_FUNCTIONAL_REQUIREMENTS.md` |
| Validated by | `evidence/T0-design-spike/` (core commit algorithm compiled and stress-tested) |

---

## 1. Architecture

```
┌──────────────────────── Java 21 (agents/) ────────────────────────┐
│ Runner ── starts N agents on virtual threads, one role each       │
│   Agent loop per task:  GET record ─► LLM (simulated) ─► commit    │
│   Strategy S0..S5 decides: lease? which mode? what to do on 409?  │
│   Ledger + MetricsCollector + InvariantChecker ─► results/*.csv    │
└───────────────┬───────────────────────────────────────────────────┘
                │ HTTP/JSON (localhost)
┌───────────────▼──────────────── Rust (server/) ───────────────────┐
│ Axum router ─► handlers ─► Store trait                            │
│                              ├─ ArcSwapStore (default)            │
│                              │    DashMap<id, Arc<ArcSwap<Snap>>> │
│                              └─ MutexStore (comparison)           │
│               apply(snapshot, mode, ops) ─ pure validation+apply  │
│               LeaseTable (pessimistic baseline)                   │
│               Stats (atomics)      WAL writer thread ─► commits.log│
└───────────────────────────────────────────────────────────────────┘
```

**Key rule:** the server owns the data. Version check and write are **one** compare-and-swap inside the store. There is no "validate now, write later" path anywhere.

Part 4 learning labs — conditional GET + client cache, rate limiter, consistent-hash router, Postgres baseline — are specified in §16. They are off or absent in the benchmark matrix (§13).

## 2. Data model

```rust
enum Kind { Scalar, Log }

enum Value {                       // JSON on the wire
    Scalar(serde_json::Value),     // string | number | bool | null | object
    Log(imbl::Vector<String>),     // persistent vector: O(log n) append, cheap clone
}

struct Field {
    value: Value,
    version: u64,                  // 1 on create; +1 per committed write
    updated_by: Arc<str>,          // agent_id of last writer ("system" on create)
}

struct Snapshot {                  // immutable once published
    record_version: u64,           // 1 on create; +1 per commit
    fields: imbl::OrdMap<String, Field>,   // persistent map: cheap clone-and-modify
}
```

Why persistent collections (`imbl`): every commit builds a new snapshot from the old one. With `Vec`/`BTreeMap` that copies the whole record each time, so appends become O(n²). The spike measured 32,000 appends at **34 s with `Vec` vs 0.39 s with `imbl`** (ADR-004).

An absent field has version 0. A `set` with `expected_version: 0` creates a scalar field; an `append` to an absent field creates a log field.

**Incarnation (ADR-021).** A node-wide `u64` that changes every time the node starts and on `POST /admin/reset`. Versions are meaningful only within one incarnation: after a crash, commits that were visible but not yet in the log disappear and their version numbers get reused, so a client holding versions from an earlier incarnation must re-read. With a log, the new incarnation is the largest incarnation in the log + 1, written as a `start` line and fsynced before the node serves (§7); with `--durability none` it is a random 63-bit value. It is not part of `Snapshot`: `apply()` receives it as an argument.

## 3. HTTP API

Base URL `http://127.0.0.1:8080`. All bodies JSON. All errors use §3.7.

### 3.1 `GET /health` → `200 ok` (text)

### 3.2 `POST /records` — create

```json
{
  "id": "cust-1",
  "fields": {
    "name":   { "kind": "scalar", "value": "Ada Lovelace" },
    "balance":{ "kind": "scalar", "value": 100 },
    "notes":  { "kind": "log",    "value": [] }
  }
}
```

- `201` → `{ "id": "cust-1", "record_version": 1, "incarnation": 3 }`
- `409 already_exists`, `400 bad_request`
- `id`: 1..=128 characters from `[A-Za-z0-9_.:-]`; `fields` may be omitted (a record with no fields yet). Field names, kinds and sizes follow the commit rules (FR-S17, ADR-023).

### 3.3 `GET /records/{id}?fields=a,b&log_tail=20`

```json
{
  "id": "cust-1",
  "record_version": 17,
  "incarnation": 3,
  "fields": {
    "balance": { "kind": "scalar", "value": 120, "version": 9,  "updated_by": "billing-1" },
    "notes":   { "kind": "log", "value": ["...last 20..."], "length": 31, "version": 31, "updated_by": "notes-4" }
  }
}
```

- `fields` omitted → all fields. `log_tail` default 20, max 1000 (larger → 400 `bad_request`, ADR-023); `length` is the full log length.
- All values come from **one** snapshot (`load_full()` once per request).
- `404 not_found`
- `incarnation`: the node's current incarnation (§2). Send it back with commits.
- From T4.2: every 200 carries `ETag: "<incarnation>.<record_version>"`; a matching `If-None-Match` returns `304 Not Modified` with no body (§16.1).

### 3.4 `POST /records/{id}/commit`

```json
{
  "agent_id": "email-0",
  "task_id": "email-0/3",
  "mode": "field",
  "incarnation": 3,
  "expected_record_version": null,
  "lease_id": null,
  "read_set": { "name": 1, "tier": 4, "balance": 9 },
  "ops": [
    { "op": "set",    "field": "last_email_draft", "expected_version": 2, "value": "Dear Ada, ..." },
    { "op": "append", "field": "notes", "value": "email drafted (tier=gold)" }
  ]
}
```

| Field | Required | Notes |
|---|---|---|
| `agent_id`, `task_id` | yes | Recorded in `updated_by`, WAL, and logs. |
| `mode` | yes | `unchecked` \| `record` \| `field` \| `lease` (§5). |
| `incarnation` | yes | From the GET (or create) the agent's view came from. In `record` and `field` mode it must equal the node's current incarnation, else 409 with one `@incarnation` entry. Not checked in `unchecked`/`lease` mode, but a read set from another incarnation counts as stale (FR-S11). |
| `expected_record_version` | `record` mode | Ignored otherwise. |
| `lease_id` | `lease` mode | Ignored otherwise. |
| `read_set` | optional | Validated in `field` mode; used for stale accounting in every mode (FR-S11). |
| `ops` | yes, 1..32 | Each field at most once per commit. `set` needs `expected_version` (used in `field` mode; ignored in others). |

**200 committed**
```json
{ "committed": true, "record_version": 18, "incarnation": 3,
  "field_versions": { "last_email_draft": 3, "notes": 32 },
  "stale": false }
```

**409 version_conflict**
```json
{ "committed": false, "error": "version_conflict", "record_version": 18, "incarnation": 3,
  "conflicts": [
    { "field": "tier", "expected_version": 4, "current_version": 5,
      "current_value": "platinum", "updated_by": "tier-0" }
  ] }
```
- `field` mode: one entry per mismatched field from `read_set` ∪ `set` ops (deduplicated). Appends never appear.
- Incarnation mismatch (`record` or `field` mode): exactly one entry `{ "field": "@incarnation", "expected_version": <sent incarnation>, "current_version": <current incarnation> }`, no value — the client must re-read (ADR-021).
- `record` mode: one entry `{ "field": "*", "expected_version": <sent>, "current_version": <current> }`, plus entries for any `read_set` fields whose version changed (if a read set was sent).

**Other responses:** `404 not_found`, `400 bad_request` / `kind_mismatch`, `413 payload_too_large`, `423 lease_invalid`, and `429 rate_limited` only when rate limiting is enabled (§16.3).

### 3.5 Leases

`POST /records/{id}/lease` `{ "agent_id": "billing-1", "ttl_ms": 120000 }`
- `200` → `{ "lease_id": "l-7f3a…", "expires_at_ms": 1767225600123 }`
- `423 locked` → `{ "error": "locked", "message": "...", "held_by": "email-0", "retry_after_ms": 4200 }` (`retry_after_ms` rounded up, ≥ 1)
- `400 bad_request` if `agent_id` is empty or `ttl_ms` is outside 1..=86,400,000 (ADR-024)
- `404 not_found`

`DELETE /records/{id}/lease/{lease_id}` → `204` | `404 not_found` (unknown or already expired).

### 3.6 Stats and admin

`GET /stats`
```json
{
  "commits_total":   { "unchecked": 0, "record": 0, "field": 412, "lease": 0 },
  "conflicts_total": { "record": 0, "field": 37 },
  "cas_retries_total": 95,
  "stale_commits_total": 0,
  "leases": { "granted": 0, "denied": 0, "expired": 0 },
  "records": 4,
  "wal_bytes": 183204
}
```

From T4.3, `/stats` also has `"rate_limited_total": <n>` (0 when the limiter is off).

`POST /admin/reset` (only with `--enable-admin`, else 404) → `204`. Clears records, leases, counters; truncates the WAL.

### 3.7 Error model

`{ "error": "<code>", "message": "<human text naming the rule>" }`

| Code | Status | When |
|---|---|---|
| `bad_request` | 400 | Malformed JSON, missing field, invalid name, duplicate field in ops, too many ops, mode missing its parameter |
| `kind_mismatch` | 400 | `set` on log field, `append` on scalar field |
| `not_found` | 404 | Unknown record, unknown lease, admin disabled |
| `already_exists` | 409 | Create with existing id |
| `version_conflict` | 409 | §3.4 |
| `payload_too_large` | 413 | Body > 256 KiB, scalar > 16 KiB, log item > 4 KiB |
| `locked` | 423 | Lease held by another agent |
| `lease_invalid` | 423 | `lease`-mode commit without a valid lease owned by `agent_id` |
| `rate_limited` | 429 | Rate limiting on (§16.3) and the agent's bucket is empty. Body adds `retry_after_ms`; header `Retry-After` (seconds, rounded up, ≥ 1) |
| `node_unavailable` | 503 | Router only (§16.4): the record's owner node is marked down. Header `Retry-After: 1` |
| `storage_unavailable` | 503 | The commit log can't be written (disk full, I/O error); commits are refused until restart, reads keep working (§7, ADR-020) |
| `upstream_error` | 502 | Router only (§16.4): forwarding failed after the request may have reached the node (timeout, reset). Unlike 503, the request may or may not have been applied: do not retry blindly (ADR-037) |

`304 Not Modified` (conditional GET, §16.1) is not an error: it has no body, only the `ETag` header.

Unknown paths return 404 `not_found`; a body over 256 KiB returns 413 `payload_too_large` and malformed JSON or a missing JSON content type returns 400 `bad_request` — all with the JSON body above (ADR-023).

## 4. Commit algorithm

`apply` is **pure** (no I/O, no atomics). It is the only place validation rules live.

```
fn apply(cur: &Snapshot, req: &CommitRequest, incarnation: u64) -> Result<Applied, Rejection>
    // Rejection = Conflict(Vec<ConflictEntry>) | BadRequest | KindMismatch | PayloadTooLarge
    check request limits (FR-S17)                                 else BadRequest / PayloadTooLarge
    if mode in {record, field} and req.incarnation != incarnation: return Conflict(["@incarnation"])   // ADR-021
    check kinds: set→scalar-or-absent, append→log-or-absent      else KindMismatch
    conflicts = []
    match req.mode:
      unchecked: —
      lease:     —                       (lease checked by the store before apply)
      record:    if req.expected_record_version != cur.record_version: conflicts.push("*")
                 + read_set fields whose version changed (informational)
      field:     for (f, v) in read_set:           if ver(cur, f) != v: conflicts.push(f)
                 for set op on f (not already listed): if ver(cur, f) != op.expected_version: conflicts.push(f)
    if conflicts non-empty: return Conflict(conflicts with current values)
    stale = read_set non-empty and (req.incarnation != incarnation or read_set.any(|(f,v)| ver(cur,f) != v))   // only true in unchecked/lease
    next = cur.clone()                                     // O(1)-ish with imbl
    next.record_version += 1
    for op in ops: apply set/append, field.version += 1, updated_by = agent_id
    return Applied { next, stale, field_versions }
```

Store commit (ArcSwap implementation):

```
fn commit(id, req) -> Result<Committed, Rejection>
    cell = index.get(id)?.clone()                 // Arc<ArcSwap<Snapshot>>; brief shard read lock
    if req.mode == lease: leases.check(id, req.lease_id, req.agent_id)?   // 423 if invalid
    loop:
        cur  = cell.load_full()
        out  = apply(&cur, req)?                  // Conflict → 409, no retry
        next = Arc::new(out.next)
        prev = cell.compare_and_swap(&cur, next.clone())
        if Arc::ptr_eq(&prev, &cur):              // we won the race
            stats.commit(mode, out.stale); wal.submit(id, &next, req, out)   // §7
            return Committed { next, out }
        stats.cas_retry()                         // lost the race: someone committed first
        // loop: re-validate against the NEW snapshot. A conflict is reported only
        // if the caller's declared versions changed (FR-S09).
```

This is exactly the loop the spike verified (`evidence/T0-design-spike/lib.rs`, `Store::commit`).

**Why this is correct:** `apply` reads only `cur`. The swap succeeds only if the cell still points at `cur`, so the validated snapshot is exactly the one being replaced. No commit can slip in between validation and install.

**Lock-free scope (say it precisely):** the per-record validate-and-install path is lock-free (atomic pointer CAS; some thread always makes progress). The record **index** is a `DashMap`, which uses sharded `RwLock`s for lookup/insert. Leases use the `DashMap` entry API (locks) — they are the pessimistic baseline by design.

**MutexStore (comparison):** `DashMap<String, Arc<Mutex<Snapshot>>>`; lock, `apply`, replace, unlock. Same `apply`, same tests.

## 5. Commit modes

| Mode | Validation | On mismatch | Used by |
|---|---|---|---|
| `unchecked` | none | — (commits anyway; `stale: true` if read set was stale) | S1 LWW |
| `record` | `expected_record_version == record_version` | 409 `"*"` | S3 |
| `field` | every `read_set` field + every `set` field's `expected_version` matches | 409 listing mismatched fields | S0, S4, S5 |
| `lease` | valid lease owned by `agent_id` (no version checks) | 423 `lease_invalid` | S2 |

Appends never cause a conflict in any mode.

## 6. Leases

- `LeaseTable = DashMap<RecordId, Lease { lease_id, agent_id, expires_at: Instant }>`.
- Acquire: entry API — vacant or expired → insert new (count `expired` if taking over) → 200; else 423 with `retry_after_ms = expires_at − now`.
- Release: remove only if `lease_id` matches.
- Commit check: exists, `lease_id` matches, `agent_id` matches, not expired. Expiry is checked lazily (no background reaper needed).
- `lease_id`: random 128-bit hex (`rand` crate) prefixed `l-`.
- Monotonic clock (`Instant`) for expiry; `expires_at_ms` in responses is wall-clock for display only.
- **Known gap (kept on purpose, curriculum S09):** the lease check runs before the CAS loop, so it is not atomic with the write. A lease that expires in the microseconds between check and CAS — after which another agent acquires it and commits — would let one late commit through. This is Kleppmann's fencing problem. It is acceptable for the S2 baseline because the TTL (120 s × time scale) is many orders of magnitude longer than the check-to-CAS window. The fix, if ever needed: store a lease epoch (fencing token) in the snapshot and validate it inside `apply()` (needs an ADR).

## 7. Durability (WAL)

**Format:** JSON lines in `--wal-path` (default `data/commits.log`).

```json
{"t":"start","incarnation":3}
{"t":"create","rid":"cust-1","rv":1,"fields":{"name":{"kind":"scalar","value":"Ada","version":1}, "...":{}}}
{"t":"commit","rid":"cust-1","rv":18,"agent":"email-0","task":"email-0/3",
 "changes":[{"f":"last_email_draft","k":"set","v":"Dear Ada...","fv":3},
            {"f":"notes","k":"append","v":"email drafted","fv":32}]}
```

**Writer (ADR-022):** one dedicated OS thread owns the file — `write` and `fsync` are blocking system calls and must not stall a tokio worker. Commit handlers send `(line, Option<oneshot::Sender>)` over a channel after a successful CAS; the thread takes every queued line, writes them, and in `fsync` mode does one `fsync` for the whole batch (group commit) before sending the acks.

| `--durability` | Ack (HTTP 200) when | Loss on crash |
|---|---|---|
| `none` | immediately; no WAL | everything |
| `async` (default) | immediately; writer flushes every `--flush-interval-ms` (10) | the commits not yet handed to the OS: normally < one flush interval, more if the writer thread is starved (ADR-042) |
| `fsync` | after the line is written **and** `fsync`ed **and** all lower `rv` for that record are durable (contiguous-ack rule) | none for acknowledged commits |

**Contiguous-ack rule (fsync):** two commits on one record can reach the channel out of order (rv 18 before rv 17), because sending happens after the CAS. The writer writes lines in arrival order, but acknowledges rv *k* for a record only when every rv < *k* for that record is already fsynced. So a crash can never leave an acknowledged commit that depends on a missing one.

**Visibility before durability:** the CAS makes a commit visible to readers immediately; the WAL write happens after. So a GET can observe a commit that is not yet durable, and after a crash that commit can be gone. Acknowledged commits are never lost in `fsync` mode, and the contiguous-ack rule ensures no acknowledged commit depends on a lost one — but a reader may have acted on data that disappeared. This is a deliberate trade-off (no extra latency on reads); it is listed in §15 and discussed in curriculum S12.

**Details (ADR-025):** log lines are encoded before the compare-and-swap, so an encoding failure changes nothing. Creates are logged like commits and, in `fsync` mode, answered only once durable. In `async` mode the writer hands its buffer to the OS (`write`, no `fsync`) every flush interval, and whenever its 8 KiB buffer fills: `kill -9` loses the acknowledged lines still in that buffer or in the writer's queue. That is normally less than one interval, but it has no fixed time bound when the writer thread is scheduled late (ADR-042). A power loss can also lose whatever the OS had not written yet. A newly created log file also gets its directory fsynced.

**Incarnation lines (ADR-021):** on startup, after replay, the node writes `{"t":"start","incarnation":<max in log + 1>}` (1 for an empty log) and fsyncs it before it serves. `POST /admin/reset` truncates the log and writes a `start` line with the next incarnation.

**Replay on startup (unreadable lines — e.g. a torn last line — are skipped with a warning; a record without a `create` line is skipped; a duplicate version keeps the first line; ADR-025):** read all lines; group by `rid`; sort by `rv`; apply in order starting from `create`. If rv *k+1* is missing, stop that record at *k* and log a warning (NFR-REL-03). Rebuild versions and `updated_by` exactly. Counters start at 0 after restart.

**Write errors (ADR-020):** if a write, flush or fsync of the log fails (e.g. disk full), the writer marks the log unhealthy (an atomic flag) and stays unhealthy until the node restarts. While unhealthy, every commit is refused with 503 `storage_unavailable` **before** validation, so nothing changes in memory; GETs keep working. A commit that was already swapped in when the error hit: in `fsync` mode its waiting client gets 503 `storage_unavailable` and the outcome is unknown (the change is visible in memory but is not on disk, so a restart drops it) — the same class as a lost response (NG-12); in `async` mode it was already acknowledged and falls in the documented loss window. Recovery: free space, restart, replay. `none` mode has no log and is unaffected.

**Shutdown:** on SIGINT/SIGTERM, stop accepting connections (`axum::serve(...).with_graceful_shutdown`), drain the channel, flush + fsync, exit 0.

## 8. Rust crate layout (`server/`)

```
server/
├── Cargo.toml            # package "agentguard"; bins: agentguard-server, loadgen, agentguard-router
├── src/
│   ├── lib.rs            # re-exports; build_router(state) for tests
│   ├── main.rs           # CLI (clap), tracing init, store selection, serve
│   ├── model.rs          # Kind, Value, Field, Snapshot, CommitRequest, Op, DTOs (serde)
│   ├── apply.rs          # pure apply(): ALL validation rules. Heavily unit-tested.
│   ├── store/mod.rs      # trait Store { create, get, commit, reset }
│   ├── store/arcswap.rs  # ArcSwapStore (default)
│   ├── store/mutex.rs    # MutexStore
│   ├── lease.rs          # LeaseTable
│   ├── wal.rs            # writer task, contiguous-ack, replay
│   ├── stats.rs          # atomic counters, /stats DTO
│   ├── api.rs            # axum handlers, error mapping (§3.7), limits, ETag (T4.2)
│   ├── ratelimit.rs      # T4.3: pure take() + AtomicU64 CAS per agent (§16.3)
│   ├── ring.rs           # T4.4: hash64 + consistent-hash ring (§16.4), pure
│   ├── router.rs         # T4.4: proxy handlers, health checker, policies (§16.4)
│   └── bin/
│       ├── loadgen/      # FR-B07: main.rs + http.rs (T1.9); pg.rs (T4.1, §16.5)
│       └── router.rs     # T4.4: agentguard-router CLI
├── tests/                # integration tests: http_api.rs, leases.rs, stress.rs, wal.rs, router.rs
└── benches/store.rs      # criterion: arcswap vs mutex (FR-B08)
```

**CLI:** `agentguard-server --addr 127.0.0.1:8080 --store arcswap|mutex --durability none|async|fsync --wal-path data/commits.log --flush-interval-ms 10 --enable-admin --log-json` (+ `--rate-limit-rps R --rate-limit-burst B` from T4.3). Router CLI: §16.4.

**Crates (verified to resolve on 2026-11-01 with Rust 1.97.0):** `axum 0.8`, `tokio 1` (full), `serde 1` + `serde_json 1`, `arc-swap 1.9`, `dashmap 6`, `imbl 7`, `thiserror 2`, `tracing` + `tracing-subscriber`, `clap 4` (derive), `rand`, `tower-http` (body limit, trace), `reqwest` (json) — a normal dependency because the `loadgen` and `agentguard-router` binaries use it (binaries cannot use dev-dependencies). From T4.1: `tokio-postgres` (pin the version that resolves; record it in the T4.1 evidence). Dev: `criterion 0.8`, `tower` (`ServiceExt::oneshot` for handler tests). Let `cargo add` pick exact patch versions and commit `Cargo.lock`.

## 9. Java simulator (`agents/`)

### 9.1 Roles (CRM workload)

Seed record fields: `name` (scalar, static), `email`, `phone`, `tier` (`bronze|silver|gold|platinum`), `balance` (int, cents), `lifetime_value` (int), `last_email_draft` (scalar), `notes` (log).

Roles are assigned round-robin in this order: **email, billing, tier, enrichment, notes** (so 2 agents already conflict: email reads `balance`, billing writes it).

| Role | Read set (in prompt) | Writes | Ops | Base output tokens |
|---|---|---|---|---|
| `email` | name, tier, balance | last_email_draft, notes | set + append | 500 |
| `billing` | tier, balance, lifetime_value | balance, lifetime_value | set, set (read-modify-write with delta) | 150 |
| `tier` | balance, lifetime_value | tier | set | 150 |
| `enrichment` | name, email, phone | email, phone | set, set | 200 |
| `notes` | name | notes | append | 200 |

Expected conflict structure (what per-field versioning should exploit):
- `enrichment` vs `billing`: disjoint → conflict in `record` mode only.
- `email` vs `billing`/`tier`: real read-set dependency → conflict in both modes.
- `notes`: never conflicts in `field` mode (reads only static `name`, only appends).

Billing deltas: seeded draw in [−5,000, +5,000] cents; `lifetime_value += |delta|`. The delta is the LLM's "decision"; on rebase it is kept and re-applied to the new balance.

### 9.2 Task generation

For each `(seed, agent_index, task_index)`: record = uniform over `--records`, base output tokens = role base × U(0.8, 1.2), billing delta, TTFT and TPS draws. Generated up front from a `SplittableRandom` seeded by a hash of the tuple, so **every strategy gets the identical task list** (NFR-REP-02).

### 9.3 Simulated LLM — latency and tokens

```
input_tokens  = ceil(prompt_chars / 4)
output_tokens = task.base_output_tokens                 (full generation)
ttft_ms       ~ U(300, 800)                             (seeded per call)
tps           ~ U(40, 80) tokens/s                      (seeded per call)
latency_ms    = ttft_ms + output_tokens / tps * 1000    → ~2 s (150 tok) to ~10 s (500 tok)
sleep         = latency_ms * time_scale                 (virtual thread sleep)
```

Per-call RNG seed = hash(seed, agent_id, task_index, kind ∈ {full, rebase}, attempt_no). Output text is a deterministic template over the values read (FR-A07), e.g.
`"Dear {name}, as a {tier} member your balance is {balance/100}…"` padded to the token count.

### 9.4 Rebase model

```
rebase_input_tokens  = previous_output_tokens + ceil(diff_chars / 4) + 100   (instruction)
rebase_output_tokens = ceil(previous_output_tokens * rebase_output_ratio)   (default 0.3)
latency              = same formula with rebase_output_tokens
```

The 0.3 ratio is an **assumption**, listed in the README limitations. Calibrated with Claude Haiku 4.5 on 20 tasks (T2.7, `results/calibration/`): a revision that outputs only the changed sentences measured **0.286** (0.09–0.63 by role); one that outputs the whole revised text measured **1.003**. The default stays 0.3 as a model of the minimal revision (ADR-041).

### 9.5 Real LLM (COULD)

`LangChainLlm implements LlmClient` using LangChain4j `ChatModel` (1.x API; provider chosen by `--llm-provider`, key from env). Uses real token counts from the response metadata. Budget guard per NFR-COST-02. Pin the LangChain4j version that resolves at T2.7 time and record it in `DECISIONS.md`.

### 9.6 Java package layout

```
agents/src/main/java/dev/agentguard/
├── client/    ApiClient, dto/* (records), ApiException(status, code, body),
│              VersionedRecordCache (T4.2), RateLimitedException (T4.3)
├── llm/       LlmClient, Completion, SimulatedLlm, TokenModel, LangChainLlm (optional)
├── workload/  Role (enum), TaskSpec (record), TaskGenerator, PromptBuilder, OpsBuilder, SeedData
├── strategy/  Strategy (sealed), Serial, Lww, Lease, OccRecord, OccField, OccFieldRebase, RetryPolicy
└── bench/     Main (CLI), RunConfig, Runner, Ledger, MetricsCollector, InvariantChecker, CsvWriter, EventLog
```

Dependencies: Jackson databind, JUnit Jupiter (JUnit 6 is the current line; ADR-012), (optional) picocli, (optional) LangChain4j. Pin exact versions in `pom.xml` at T2.1.

## 10. Strategies (state machines)

All strategies record every LLM call's tokens and every attempt in the event log.

```
SERIAL (S0):   gate.await(turn == task × agents + agent)  →  GET → full LLM → commit(field) → turn++
                (one task at a time, in round order, so every run is identical — ADR-031)
LWW (S1):      GET → full LLM → commit(unchecked, read_set for accounting)            (never retries)
LEASE (S2):    loop acquire lease (423 → sleep 50ms*ts) → GET → full LLM → commit(lease) → DELETE lease
               (release in finally; lease wait time recorded)
OCC_RECORD (S3):        attempt: GET → full LLM → commit(record, expected_record_version)
                        409 → jitter → next attempt (GET + full LLM again)
OCC_FIELD (S4):         attempt: GET → full LLM → commit(field, read_set, expected versions)
                        409 → jitter → next attempt (GET + full LLM again)
OCC_FIELD_REBASE (S5):  first: GET → full LLM → commit(field, ...)
                        409 → rebase LLM with the 409 conflicts (no GET) → update the conflicting
                              fields' values+versions in the local view → rebuild ops → commit again
                        409 containing "@incarnation" (or "*") → no values to rebase on:
                              GET + full LLM, like S4 (ADR-021)
Max 6 attempts per task (S3–S5). Exhausted → task failed.
```

Rebase correctness: fields **not** listed in the 409 did not change versions (the server checked them all), so updating only the listed fields gives an up-to-date read set.

## 11. Metrics (exact definitions)

| Metric | Definition |
|---|---|
| `tokens_total` | Σ (input + output) over all LLM calls in the run (full + rebase), including failed tasks |
| `token_cost_ratio` | `tokens_total(strategy) / tokens_total(S0)` for the same seed, agents, records (**headline metric**, comparable to CoAgent) |
| cost per committed task | `(tokens_total / tasks_committed)` over S0's, derived from `runs.csv` by `bench/plot.py` and `bench/hypotheses.py`. Charges failed tasks' tokens to the work actually done; S0 commits every task (review fix, ADR-042) |
| `makespan_s` | (last task end − first task start) / time_scale → simulated seconds |
| `speedup` | `makespan(S0) / makespan(strategy)` |
| `time_to_commit` | per task: commit time − task start (includes lease waits, retries), in simulated seconds; report p50/p95/p99 |
| `conflicts_per_task` | 409 count / tasks |
| `rebase_calls`, `full_regens` | counts |
| `failed_tasks` | tasks that exhausted attempts |
| `lease_wait_s` | Σ time spent polling for leases (simulated s) |
| `server_time_share` | Σ HTTP round-trip time / Σ task time (both wall clock) |
| `stale_commits` | from server `/stats` at run end |
| `balance_drift` | I1 difference, summed over records (absolute cents) |

S0 runs once per (seed, agents, records); ratios for other strategies divide by it.

## 12. Invariant checker

After each run: GET every record with `log_tail=1000`, read `/stats`, compare with the ledger:
- I1: balance and lifetime_value per record vs initial + Σ ledger deltas.
- I2: notes length and item multiset vs ledger appends.
- I3: `stale_commits_total == 0` (expected to fail only for S1).
- I4: record_version and each field version vs ledger commit counts.

Write pass/fail per invariant and details into the CSV row.

## 13. Benchmark matrix and outputs

- Full: S0–S5 × agents {2,4,8,16} × records {1,4} × seeds {1,2,3}; 8 tasks per agent; time scale 0.05 → 144 runs.
- Quick: S0–S5 × agents {2,8} × records {1} × seed {1} → 12 runs.
- Runner order per (seed, agents, records): S0 first (needed for ratios), then S1–S5. `POST /admin/reset` + reseed before each run.
- Outputs: `results/runs.csv`, `results/events/<run-id>.jsonl`, `results/metadata.json`, `results/charts/*.{png,svg}`, `results/SUMMARY.md`.

## 14. Prior art and positioning

| Work | Year | Idea | Relation to this project |
|---|---|---|---|
| Kung & Robinson, *On Optimistic Methods for Concurrency Control* | 1981 | Validate at commit, abort and retry | Our S3/S4 are this; S5 replaces "retry from scratch" with an LLM rebase |
| HTTP `ETag` / `If-Match` (RFC 2616 → RFC 9110) | 1999 | Per-resource OCC over HTTP | Same idea at record level; we add per-field versions + read sets |
| Kubernetes `resourceVersion` | 2014+ | Object-level OCC, 409 on stale update | S3 is equivalent |
| Atomix (arXiv 2602.14849, ICLR 2026) | Feb 2026 | Transactional tool calls with epochs and per-resource frontiers | We don't handle external tool side effects |
| S-Bus (arXiv 2605.17076) | May 2026 | HTTP OCC middleware for agents; reconstructs read sets from GET traffic; compared with Postgres SERIALIZABLE and Redis WATCH | Closest system. We require **declared** read sets (NG-03) and add per-field merging + rebase |
| CoAgent (arXiv 2606.15376) | Jun 2026 | Advisory concurrency control: notify agents of conflicting writes; agent repairs only affected actions; pre-ordered serializability with undo | Reported on contended workloads: OCC ≈ 1.83× serial tokens and 0.93× speed; 2PL ≈ 1.45× tokens, 1.04× speed; CoAgent ≈ 1.15× tokens, 1.43× speed. Our S5 is a simpler point (abort at commit + cheap repair). We **reproduce the comparison** on a different workload (NG-04) |
| MemClaw, LatticeMind | Jun–Aug 2026 | Semantic contradictions in shared agent memory | Out of scope (NG-05); future work |

## 15. Known limitations (must appear in README)

- Single node, in-memory with WAL; no replication (NG-01).
- Read sets are declared by agents; an agent that under-declares can commit stale work.
- LLM latency, token counts, and the rebase ratio are **modelled**, not measured, unless FR-B10 is done.
- Workload is synthetic CRM data with 5 fixed roles.
- `async` durability loses the commits not yet written to the log at a crash: normally under one 10 ms flush interval, more on an overloaded machine where the writer thread runs late (ADR-042).
- No idempotency keys: an HTTP-level retry after a lost response could double-apply (client does not retry at HTTP level; NG-12).
- Visibility before durability: a GET can see a commit that is lost in a crash before it is fsynced (§7).
- The crash test uses `kill -9`, which kills the process but not the OS: data already handed to the kernel survives it even without `fsync`. It proves the acknowledgement logic, not power-loss durability (that would need a VM hard reset or a fault-injecting filesystem; not done).
- The lease check is not atomic with the CAS (§6); acceptable for the S2 baseline because TTL ≫ the check-to-CAS window.
- Router (§16.4): no replication, so a down node's records are unavailable (503) until it restarts and replays its WAL; changing the node list moves ownership but no data, so change it only on an empty cluster (ADR-020).
- A full disk or log I/O error makes the node refuse commits (503 `storage_unavailable`) until it is restarted (§7, ADR-020).
- Rate limiter (§16.3): single node only; the per-agent map grows with distinct agent ids.

## 16. Learning extensions (Part 4: T4.1–T4.5)

These labs put the core service inside a wider system so the owner can learn caching, rate limiting, load balancing, consistent hashing, database isolation, and high-level design on real code (curriculum S29–S37). They are **off or absent in the benchmark matrix** (§13), so they cannot change benchmark results. ADR-014.

### 16.1 Conditional GET (FR-S19, T4.2)

- Every 200 from `GET /records/{id}` carries `ETag: "<incarnation>.<record_version>"` — a strong validator, e.g. `"3.17"` (ADR-021).
- `If-None-Match`: split on commas, trim, strip an optional `W/` prefix (weak comparison, which is what `If-None-Match` uses), and `*` matches any existing record. Match → `304 Not Modified`, empty body, same `ETag` header. No match → the normal 200.
- Why incarnation + `record_version` is enough: within one incarnation every commit increments `record_version`, and the incarnation changes whenever version numbers could be reused (restart, reset); caches key by URL (path + query). The same URL at the same record version always has the same body: `fields`/`log_tail` pick the representation and `imbl::OrdMap` gives a deterministic field order.
- Unknown id → 404 as before. `If-Match` → 412 on commits is **not** added: the commit body already carries versions (HTTP `If-Match` is listed as prior art in §14).

### 16.2 Version-validated client cache (FR-A09, T4.2)

- `client/VersionedRecordCache`: `LinkedHashMap<String, Entry>` with access order on and `removeEldestEntry` when `size() > capacity`. Key = request URL (id + query); entry = (etag, parsed record). One `ReentrantLock` guards it (ADR-011: no `synchronized`).
- `ApiClient.get` with the cache on: cached entry → send `If-None-Match: <etag>`; 304 → return the cached record (hit); 200 → store and return (miss). Event log gets `cache_hit` / `cache_miss`; the run prints totals. CSV columns are unchanged.
- Why it is safe: a cached record is returned only after the server confirmed with a 304 that it is current — exactly as fresh as a full GET. And because every commit is validated by the server, even a stale read can only cost a 409 (more tokens), never a lost update. A TTL cache without revalidation would serve stale reads to save requests; it is not built (discussed in `HLD.md`).
- Off by default (`--client-cache-size 0`); benchmark runs don't use it.

### 16.3 Rate limiter (FR-S20, T4.3)

- On only when both `--rate-limit-rps R` (≥ 1) and `--rate-limit-burst B` (1..=4,000,000) are given. Applies to `POST /records/{id}/commit`, keyed by the body's `agent_id`, checked after parsing and before `store.commit`.
- Pure core, unit-tested with a fake clock (same idea as `apply()`):

```
fn take(state: u64, now_ms: u32, rps: u32, burst: u32) -> (u64 /* next state */, Decision)
  // state = (milli_tokens as u64) << 32 | last_ms        (milli_tokens ≤ burst × 1000)
  // elapsed = now_ms.wrapping_sub(last_ms)                (ms since server start; wraps after ~49.7 days)
  // tokens  = min(burst × 1000, milli_tokens + elapsed × rps)     -- u64 arithmetic; R tokens/s = R milli-tokens/ms
  // tokens ≥ 1000 → Allowed, tokens −= 1000
  // else          → Limited { retry_after_ms: ceil((1000 − tokens) / rps) }
  // next = (tokens << 32) | now_ms
```

- Shared state: `DashMap<Arc<str>, AtomicU64>`; a new agent starts with a full bucket. Each request runs a `compare_exchange_weak` loop on its agent's `AtomicU64`: load → `take` → CAS → retry on failure. `Relaxed` ordering is enough because the packed word is the only shared data and nothing else is published through it — the code comment must say so (curriculum S15).
- Over the limit: 429 `{"error":"rate_limited","message":…,"retry_after_ms":N}` with `Retry-After: max(1, ceil(N / 1000))`. `/stats` gains `rate_limited_total`.
- Java: `ApiClient` maps 429 to `RateLimitedException(retryAfterMs)`. Strategies are unchanged because the limiter is off in benchmarks.

### 16.4 Router (FR-R01..FR-R05, T4.4)

```
                ┌────────────── agentguard-router :8080 ──────────────┐
 agents ──────► │ owner = ring.owner(hash64(id)) · health table        │
                └──────┬────────────────────┬───────────────────┬─────┘
                       ▼                    ▼                   ▼
                 node 1 :8081         node 2 :8082        node 3 :8083
                 own WAL              own WAL             own WAL
```

- **Hash:** `hash64(bytes)` = FNV-1a 64-bit (offset basis `0xcbf29ce484222325`, prime `0x100000001b3`) followed by the splitmix64 finalizer (`z ^= z >> 30; z *= 0xbf58476d1ce4e5b9; z ^= z >> 27; z *= 0x94d049bb133111eb; z ^= z >> 31`, wrapping multiplies). About 15 lines in `ring.rs`, no dependency. Never `DefaultHasher` or `RandomState` — they are not guaranteed stable across Rust releases, and `RandomState` is seeded randomly per process.
- **Ring:** for each node URL and `v in 0..vnodes` (default 128), a point at `hash64("{url}#{v}")`; sorted `Vec<(u64, node_index)>`. `owner(key)` = the first point with hash ≥ `hash64(key)`, found by binary search, wrapping to the first point.
- **Routing:** `/records/{id}` and every sub-path go to the owner of `id`. `POST /records`: the router buffers the body (≤ 256 KiB), reads `id`, and forwards to its owner. One shared `reqwest::Client` (connection pooling) forwards method, path, query, body, `content-type` and `if-none-match`; status, body, `etag` and `retry-after` come back unchanged.
- **Health:** one tokio task per node: `GET /health` every `--health-interval-ms` (500) with a 200 ms timeout; down after 3 consecutive failures, up after 2 consecutive successes; a connection error on a forwarded request also counts as a failure. Owner down → 503 `node_unavailable` + `Retry-After: 1`; a refused connection also answers 503 (nothing was sent). A failure after sending (timeout, reset) answers 502 `upstream_error`, because the node may have applied it (ADR-037). The request is **never** sent to another node: a second node accepting writes for the same record would create two diverging copies — exactly what FR-R04 demonstrates.
- **Policies:** `--policy hash` (default) | `round-robin` (negative control: next healthy node, ownership ignored).
- **Router endpoints:** `GET /health` → `ok`; `GET /router/stats` → `{"policy":…, "nodes":[{"url":…, "healthy":true, "requests":N}], "unavailable_total":N}`; `POST /admin/reset` → sent to every node, 204 only if all return 204.
- **CLI:** `agentguard-router --addr 127.0.0.1:8080 --nodes http://127.0.0.1:8081,http://127.0.0.1:8082,http://127.0.0.1:8083 --vnodes 128 --policy hash --health-interval-ms 500`.
- **Cluster script:** `scripts/cluster.sh up|down|start-node N|kill-node N` starts 3 nodes (`--addr 127.0.0.1:8081..8083`, `--wal-path data/node-N/commits.log`, `--enable-admin`) and the router on 8080, with PID files in `data/cluster/`; `ROUTER_PORT` / `NODE_PORT_BASE` move the ports (ADR-037). Makefile: `cluster-up`, `cluster-down`.
- **Membership is static.** Changing `--nodes` moves key ownership but no data (NG-01). FR-R03 only measures how many keys *would* move.

### 16.5 Postgres baseline (FR-B09, T4.1)

- **Database:** a throwaway PostgreSQL 18 cluster made with the local binaries by `scripts/pg.sh` (`initdb` into git-ignored `data/pg/`, trust auth, TCP `127.0.0.1:55432` only, no Unix socket), so it never touches a server already on 5432 (ADR-034). No passwords in the repo (NFR-SEC-04). Makefile: `pg-up`, `pg-down`, `bench-pg`.
- **Schema** (`bench/pg/schema.sql`): `CREATE TABLE counters (record_id text PRIMARY KEY, value bigint NOT NULL, version bigint NOT NULL);`, seeded with `--records N` rows (`value = 0`, `version = 1`).
- **Workload:** `loadgen --target pg --pg-url postgres://postgres@127.0.0.1:55432/postgres --pg-mode <mode> --records N --concurrency C --duration-s 10`, one `tokio-postgres` connection per worker. Each operation increments one seeded-random record by 1 — the HTTP `rmw` target picks its record the same way (`pick.rs`, ADR-034):

| Mode | Statements | On conflict |
|---|---|---|
| `unsafe` | `SELECT value …`, then `UPDATE … SET value = <read> + 1` (autocommit, Read Committed) | nothing — negative control, loses updates |
| `for-update` | `BEGIN; SELECT value … FOR UPDATE; UPDATE … SET value = <read> + 1; COMMIT` | row lock: others wait |
| `version` | `SELECT value, version …`, then `UPDATE … SET value = <v> + 1, version = version + 1 WHERE record_id = $1 AND version = <ver>` | 0 rows updated → retry (same idea as our `record` mode) |
| `serializable` | `BEGIN ISOLATION LEVEL SERIALIZABLE; SELECT …; UPDATE …; COMMIT` | SQLSTATE `40001` → retry |

- **Measured:** successful increments, retries, throughput, p50/p99 per successful increment (retries included); at the end, lost updates = successes − Σ(value). Plus the `EXPLAIN` of the `SELECT`.
- **Comparison** (`make bench-pg` → `results/pg/compare.csv`): the four modes and AgentGuard `loadgen --target http` rmw with `--durability fsync` and `async`, × concurrency {1, 16, 64} × records {1, 64}. Record the fairness caveats: Postgres flushes its WAL on commit by default while AgentGuard `async` does not; connection counts; round trips per attempt.

### 16.6 High-level design document (FR-D04, T4.5)

`docs/HLD.md` has these sections; every number cites a file in `results/` or `evidence/`:

1. Context and requirements (summary with IDs).
2. Component diagram (Mermaid): agents, router, nodes (store, WAL, limiter), Postgres baseline as a side lab.
3. Request flows (Mermaid sequence diagrams): field-mode commit with a conflict and a rebase; conditional GET with a cache hit; rate-limited commit; routed request whose owner is down.
4. Data placement: ring, virtual nodes, what moves when a node joins (FR-R03 numbers).
5. Failure modes: node crash, `kill -9` under load, router crash, slow node, disk full, partition between router and a node, clock jump — expected behaviour and how it was observed (test or demo) or "not tested".
6. Consistency and CAP: per-record commits are linearizable on the owner node; during a partition the router returns 503 (consistency over availability); visibility before durability (§7).
7. Capacity estimate: commits/s per node and memory per record from the T1.9 and T4.4 evidence; what N nodes would handle; where the bottleneck moves.
8. Scaling path (not built): replication with consensus, rebalancing, multiple regions — what each would cost.
9. Trade-offs: OCC vs lease vs the Postgres modes (T4.1 numbers).
