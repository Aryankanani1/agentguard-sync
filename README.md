# AgentGuard-Sync

[![verify](https://github.com/Aryankanani1/agentguard-sync/actions/workflows/verify.yml/badge.svg)](https://github.com/Aryankanani1/agentguard-sync/actions/workflows/verify.yml)

A Rust service that stores shared records for concurrent AI agents and commits every write as **one atomic compare-and-swap with per-field versions**. It comes with Java 21 agents (simulated LLM) and a benchmark that compares six coordination strategies on correctness, token cost and latency.

This is an **implementation and reproduction** of 2026 research on concurrency control for LLM agents (S-Bus, CoAgent; see [Prior art](#prior-art)), not a new invention.

| | |
|---|---|
| Server | Rust 2024, axum, `arc-swap`, `imbl` persistent maps, JSON-lines commit log (`server/`) |
| Agents and benchmark | Java 21 virtual threads, Jackson, seeded simulated LLM (`agents/`) |
| Results | 144 benchmark runs, charts, hypotheses (`results/`); evidence for every task (`evidence/`) |
| Design | [`docs/HLD.md`](docs/HLD.md) (high-level), [`docs/DESIGN.md`](docs/DESIGN.md) (API, algorithms), [`docs/DECISIONS.md`](docs/DECISIONS.md) (ADRs) |

---

## Problem

Several agents share a record, for example a customer profile. Each one reads it, spends **2–10 s** generating with an LLM (`docs/DESIGN.md §9.3`, a model, not a measurement), then writes back. Without coordination, later writers silently overwrite earlier ones (lost updates), and agents act on facts that changed while they were generating.

The usual options cost something:
- **A lock** held across the LLM call makes the other agents wait.
- **Plain optimistic concurrency** throws the whole generation away on any conflict.

This project stores the record with a version per field and lets each agent declare what it read. A commit is then rejected only when something the agent actually used has changed, and the 409 tells it exactly what changed.

## Prior art

| Work | Idea | Relation |
|---|---|---|
| Kung & Robinson, *On Optimistic Methods for Concurrency Control* (1981), [PDF](https://apps.dtic.mil/dtic/tr/fulltext/u2/a081452.pdf) | Validate at commit; abort and retry | S3 and S4 are this; S5 replaces "retry from scratch" with an LLM rebase |
| HTTP `ETag` / `If-Match` (RFC 9110) | Optimistic concurrency per resource over HTTP | The same idea at record level; we add per-field versions and read sets |
| Kubernetes `resourceVersion` | Object-level OCC, 409 on stale update | S3 is equivalent |
| Atomix (arXiv 2602.14849) | Transactional tool calls with epochs and per-resource frontiers | We don't handle external tool side effects |
| S-Bus ([arXiv 2605.17076](https://arxiv.org/abs/2605.17076)) | HTTP OCC middleware for agents; infers read sets from GET traffic | The closest system. We require **declared** read sets and add per-field merging and rebase |
| CoAgent ([arXiv 2606.15376](https://arxiv.org/abs/2606.15376)) | Advisory concurrency control: notify agents of conflicting writes, repair only affected actions | We reproduce its comparison (OCC vs locking vs repair) on a different workload; table below |

The agents are *workflows* in the sense of Anthropic's [Building effective agents](https://www.anthropic.com/engineering/building-effective-agents): code decides when to read and commit, and the model writes the content.

## Design

```mermaid
flowchart LR
    A["Agents × N<br/>(Java virtual threads,<br/>strategy S0–S5)"] -->|"HTTP/JSON"| API
    subgraph S["agentguard-server (one node)"]
        API["HTTP API<br/>errors · ETag · rate limit"] --> ST["Store: per record an<br/>atomic pointer to an<br/>immutable snapshot"]
        ST <--> AP["apply(): pure validation<br/>+ next snapshot"]
        ST --> W["WAL writer thread<br/>(group commit)"] --> L[("commits.log")]
    end
```

**Data model.** A record has fields, each with a version: a scalar (any JSON value) or an append-only log. The record has a version too, and each node run has an *incarnation* number (ADR-021).

**Commit modes** (`POST /records/{id}/commit`, `docs/DESIGN.md §5`):

| Mode | Rejected (409) when | Used by |
|---|---|---|
| `unchecked` | never (last write wins; a stale read set is only counted) | S1 |
| `record` | the record version changed since the read | S3 |
| `field` | any field in the declared **read set**, or any field being set, changed since the read | S0, S4, S5 |
| `lease` | the agent doesn't hold a valid lease on the record (423) | S2 |

Appends never conflict, in any mode. A `field`-mode 409 lists every changed field with its current value and who wrote it (FR-S08), so an agent can rebase without another GET.

**Commit algorithm** (`server/src/store/arcswap.rs`, `docs/DESIGN.md §4`):

```
loop:
    cur  = record.load()                       # an immutable snapshot
    next = apply(cur, request)?                # pure: every rule; 409/400 end here
    if record.compare_and_swap(cur, next):     # the same snapshot that was validated
        send the log line to the writer; in fsync mode wait for it; return 200
    # lost the race: someone else committed; validate again against the newer snapshot
```

Check and write are one atomic step. Losing a compare-and-swap race is **not** a conflict: the request is re-validated, and it fails only if the caller's declared versions really changed.

**Lock-free scope (stated precisely).** The per-record commit path of `ArcSwapStore` is lock-free: an atomic pointer compare-and-swap, so readers never wait for writers. The record index is a `DashMap`, which uses **sharded locks** for lookup and insert. A second store, `MutexStore`, uses one mutex per record for comparison: it is faster single-threaded and slower under contention (`evidence/T1.8.md`).

**Durability** (`docs/DESIGN.md §7`):

| `--durability` | 200 is sent | Lost on `kill -9` (`evidence/T1.7.md`) |
|---|---|---|
| `none` | at once, no log | everything |
| `async` (default) | at once; the log is flushed every 10 ms | the commits not yet written to the log: 1 of 39,855 in a normal run, 29–65 of ~20,000 with all cores busy; replay recovered exactly what was on disk every time (`evidence/T1.7.md`) |
| `fsync` | after this line and every earlier line of the record are fsynced (group commit: 320 commits, 40 fsyncs) | 0 over 3 runs |

On restart the node replays the log (1,000,001 lines in 3.1 s, `evidence/T1.7.md`) and starts a new incarnation. Versions from an older incarnation get 409 `@incarnation`, so no client builds on a version a crash erased.

## Strategies

The workload is a CRM record shared by five agent roles with declared read and write sets (`docs/DESIGN.md §9.1`). Every random draw is seeded per (seed, agent, task, kind, attempt), so all strategies see identical tasks (NFR-REP-01/02).

| | Strategy | What it does | On conflict |
|---|---|---|---|
| S0 | `SERIAL` | One task at a time, admitted in round order (ADR-031) | — (baseline for ratios) |
| S1 | `LWW` | `unchecked` commit | never retries: the negative control |
| S2 | `LEASE` | lease → read → LLM → `lease` commit → release | waits (polls on 423) |
| S3 | `OCC_RECORD` | `record` mode | re-read + full regeneration |
| S4 | `OCC_FIELD` | `field` mode with a read set | re-read + full regeneration |
| S5 | `OCC_FIELD_REBASE` | `field` mode with a read set | rebase from the 409 body (no GET), re-read only on `*` / `@incarnation` |

At most 6 attempts per task; a task that runs out is counted as failed, with its tokens (FR-C07).

## Results

**Setup:** S0–S5 × agents {2, 4, 8, 16} × shared records {1, 4} × seeds {1, 2, 3}, 8 tasks per agent, time scale 0.05. That is 144 runs in 1,273 s on an Apple M1 (`evidence/T3.2.md`, `results/runs.csv`). Means over 3 seeds; charts show min–max error bars.

**Correctness.** S0 and S2–S5 passed all four invariants (balance conservation, append completeness, no stale commits, version accounting) in **120 of 120** runs. The negative control S1 broke I1 or I3 in **24 of 24** (`results/ANALYSIS.md`, `results/charts/invariants.png`).

![Invariant checks](results/charts/invariants.png)

![Token cost ratio](results/charts/token_cost_ratio.png)

![Speedup vs serial](results/charts/speedup.png)

More charts: `results/charts/time_to_commit_p95.png`, `results/charts/conflicts_per_task.png`.

**16 agents** (mean [min–max] over 3 seeds; `results/SUMMARY.md`):

| Strategy | records | token cost vs S0 | per committed task vs S0 | speedup vs S0 | p95 time to commit (simulated s) | conflicts / task | failed tasks (of 128) |
|---|---|---|---|---|---|---|---|
| S0 SERIAL | 1 | 1.00 | 1.00 | 1.00 | 91.5 | 0.00 | 0.0 |
| S1 LWW | 1 | 1.00 | 1.00 | 8.32 | 10.9 | 0.00 | 0.0 (but loses updates) |
| S2 LEASE | 1 | 1.00 | 1.00 | 1.01 | 330.1 [275.4–372.8] | 0.00 | 0.0 |
| S3 OCC_RECORD | 1 | 4.03 [4.00–4.09] | **7.63** [7.54–7.71] | 1.97 | 28.4 | 3.49 | 60.3 |
| S4 OCC_FIELD | 1 | 2.81 [2.75–2.86] | **3.62** [3.55–3.67] | 2.21 | 23.7 | 1.86 | 28.7 |
| S5 OCC_FIELD_REBASE | 1 | 5.72 [5.55–5.90] | **6.63** [6.57–6.75] | 3.88 | 20.2 | 2.31 | 17.7 |
| S2 LEASE | 4 | 1.00 | 1.00 | 3.04 [2.48–3.35] | 62.1 | 0.00 | 0.0 |
| S4 OCC_FIELD | 4 | 1.83 | 1.89 | 3.26 | 25.5 | 0.74 | 4.0 |
| S5 OCC_FIELD_REBASE | 4 | 2.78 | 2.83 | 5.47 [5.28–5.61] | 15.6 | 0.79 | 2.0 |

Under contention, OCC strategies finish less work in their makespan, because failed tasks stop early. So read speedup next to failed tasks. For the same reason the plain token ratio flatters strategies that fail tasks: "per committed task" divides tokens by the tasks that actually committed (S3 at 16 agents: 4.03 → 7.63; ADR-042).

**Hypotheses** (`docs/REQUIREMENTS.md §7`; verdict rules and the pandas script in `results/ANALYSIS.md`):

| | Hypothesis | Verdict |
|---|---|---|
| H1 | S3's token cost vs serial grows with the number of agents | **Supported:** 1.31 → 2.00 → 2.97 → 4.03 on 1 record |
| H2 | S4 has fewer conflicts and lower token cost than S3 | **Supported at 4–16 agents; not at 2** (identical runs: both agents' only conflict is a real read dependency) |
| H3 | S5 has lower token cost than S4 at ≥ 4 agents on 1 record | **Refuted:** 2.04 / 3.98 / 5.72 vs 1.56 / 2.25 / 2.81. In this token model a rebase re-sends the previous document, so it saves time (fewer output tokens), not tokens (ADR-032) |
| H4 | S2 costs ≈ 1.0× serial tokens but has low speedup | **Tokens: supported** (0.999–1.000). **Low speedup: supported on 1 record, refuted on 4** (a lease covers one record, so agents on different records run in parallel) |
| H5 | S1 is fastest but violates I1/I3 | **Supported:** fastest in 8/8 cells, fails I1 or I3 in 24/24 runs |

**Comparison with CoAgent's published ratios.** CoAgent's numbers are as reported in `docs/DESIGN.md §14`; their system was not rerun. Ours are on 1 shared record at 4 / 8 / 16 agents (`results/ANALYSIS.md`).

| Approach | CoAgent paper: tokens / speed vs serial | Ours: tokens vs S0 | Ours: speedup vs S0 |
|---|---|---|---|
| OCC (abort + redo) | ≈ 1.83× / 0.93× | S4: 1.56 / 2.25 / 2.81 | S4: 1.28 / 1.52 / 2.21 |
| Locking (CoAgent: 2PL; ours: per-record lease) | ≈ 1.45× / 1.04× | S2: 1.00 / 1.00 / 1.00 | S2: 1.02 / 1.01 / 1.01 |
| Repair instead of redo | ≈ 1.15× / 1.43× | S5: 2.04 / 3.98 / 5.72 | S5: 1.74 / 2.41 / 3.88 |

Repair is the fastest correct approach in both. On tokens the result is the opposite. The differences behind that: our LLM is simulated with a small prompt; our repair is abort-at-commit plus rebase, not advisory notification; the workload differs. Details in `results/ANALYSIS.md`.

**Overhead.**
- Server round trips took **0.16 %** of task time (target ≤ 1 %, S5, 8 agents, time scale 1.0; `evidence/T3.2.md`).
- A commit request took **1.07 ms** at p99 with 16 clients on one hot record (target ≤ 2 ms; `evidence/T1.9.md`).
- A full read-modify-write increment, with its conflict retries, took 25 ms at p99 there; that miss is reported with its analysis in `evidence/T1.9.md`.

**How many agents one machine runs** (server and agents together on the 8-core, 8 GiB M1; OCC_FIELD, one record per agent; `evidence/T5.1.md`, ADR-043):
- At time scale 1.0, **30,000 agents** committed every task with I1–I4 passing (p50 time to commit 7.3 s; 4.6 s at 10,000).
- At 40,000, scaling bent: 1–2 of 80,000 tasks failed per run, and p50 rose to 7.2–12.4 s.
- The limit was the client side: the agent JVM used up to 5.5 cores and the server about 1, with the laptop short of memory.
- Getting past 15,000 needed a cap of 1,000 requests in flight in the Java client. Without it, one connection per request ran into macOS's limit of 10,240 open files per process.
- A 100,000-agent test was not run.

## Learning labs

Off or absent in the benchmark; each has its own evidence. Design and failure modes for all of them: [`docs/HLD.md`](docs/HLD.md).

| Lab | Result | Evidence |
|---|---|---|
| PostgreSQL baseline: the same read-modify-write in four SQL modes | `unsafe` lost 111,643 updates at 16 workers on one row; `for-update`, `version` and `serializable` lost 0. One row, 1 worker: PostgreSQL `for-update` 9,504 increments/s, AgentGuard `async` 10,284, AgentGuard `fsync` 204. On macOS PostgreSQL's commit doesn't flush the drive cache, our `fsync` does (caveats in the file) | `evidence/T4.1.md`, `results/pg/compare.csv` |
| Conditional GET + version-validated client cache | `ETag: "<incarnation>.<record_version>"`, `If-None-Match` → 304; S0 tokens identical with the cache on and off. **0 cache hits** in this workload: every task commits before the next read | `evidence/T4.2.md` |
| Token-bucket rate limiter per agent | 16 threads at 100/s with a burst of 10 admitted 110 in 1 s (bound 111); 429 + `Retry-After`; other agents unaffected | `evidence/T4.3.md` |
| Consistent-hash router (3 nodes) | 26.8 % of keys move when a 4th node joins (75.5 % with `hash % N`); max/mean load 1.047. Owner killed → 503 in 51 ms, other keys fine, served again after WAL replay. Router overhead +5.2 ms p99 per increment at 16 workers (target 1 ms, missed) | `evidence/T4.4.md` |

## Reproduce

Requirements: macOS or Linux; Rust stable ≥ 1.85; Java 21 and Maven 3.9+; Python 3.10+ with `pandas` and `matplotlib` (`bench/requirements.txt`) for the charts. The server binds `127.0.0.1` only.

```bash
make verify            # fmt, clippy -D warnings, Rust tests, mvn verify
make test-integration  # Java contract tests against a live server
make smoke             # every strategy once (S0 twice): invariants, determinism, /stats cross-check
make bench-quick       # 12 runs -> results/quick/ (103 s in evidence/T3.1.md)
make plots             # charts + SUMMARY.md from results/runs.csv
make bench             # the full 144-run matrix -> results/ (1,273 s in evidence/T3.2.md; refuses to overwrite results/runs.csv)
```

One run by hand:

```bash
make server-admin      # terminal 1: server on 127.0.0.1:8080 with /admin/reset
java -jar agents/target/agentguard-agents.jar run --strategy OCC_FIELD_REBASE \
  --agents 4 --records 1 --tasks-per-agent 4 --seed 1 --time-scale 0.01
java -jar agents/target/agentguard-agents.jar run --help    # every flag with its default
```

Labs and other measurements:

```bash
make crash-test        # kill -9 under load, SIGTERM, replay timing
make loadgen           # server overhead without an LLM
make microbench        # criterion: arcswap vs mutex store
make scale             # how many agents this machine sustains, flat out and in real time (T5.1)
make pg-up && make bench-pg && make pg-down   # needs a local PostgreSQL 18 (initdb, pg_ctl); uses 127.0.0.1:55432
make cluster-up        # 3 nodes + router (ROUTER_PORT / NODE_PORT_BASE to move ports); make cluster-down
```

## Limitations

- **One node per record, in memory with a commit log; no replication** (NG-01). In the router lab a dead node's records are unavailable (503) until it restarts and replays its log. Changing the node list moves ownership but no data, so change it only on an empty cluster (ADR-020).
- **Read sets are declared by agents.** An agent that under-declares can commit stale work.
- **The simulator is a model, not a measurement** (NFR-DOC-04):
  - LLM latency (TTFT U(300, 800) ms, 40–80 tokens/s) and token counts come from `docs/DESIGN.md §9.3`.
  - The rebase output ratio **0.3** is an assumption (§9.4). One real-LLM calibration (Claude Haiku 4.5, 20 tasks, `results/calibration/`, `evidence/T2.7.md`) measured 0.286 when the model outputs only the changed sentences (0.09–0.63 by role), but **1.003** when it outputs the whole revised text. With whole-text revisions a rebase saves no output tokens at all (ADR-041).
  - Prompts contain only the read-set fields, which makes full regeneration cheap in tokens (ADR-032).
  - There is no pricing model: token cost counts input and output tokens equally.
- **Synthetic workload:** CRM data with 5 fixed roles; one machine; one run per configuration and seed.
- **`async` durability** loses the commits not yet written to the log file at a crash: normally under one 10 ms flush interval, more if the writer thread runs late on an overloaded machine. There is no fixed time bound (ADR-042).
- **The crash test uses `kill -9`,** which kills the process but not the OS. It proves the acknowledgement logic, not power-loss durability.
- **Visibility before durability:** a GET can see a commit that a crash then erases before it is fsynced. Incarnations stop anyone building on it (ADR-021).
- **No idempotency keys** (NG-12). The Java client retries only 429 and 503, which the server refuses before applying anything (ADR-022). The router reports an ambiguous forwarding failure as 502, not 503 (ADR-037). A commit whose response is lost may still have been applied.
- **The lease check is not atomic with the compare-and-swap** (`docs/DESIGN.md §6`); acceptable for the S2 baseline because the TTL is far longer than the window.
- **A full disk or a log I/O error** makes the node refuse commits (503 `storage_unavailable`) until it is restarted.
- **Rate limiter:** single node only; its per-agent map grows with distinct agent ids.
- **Performance numbers** come from one laptop with client and server sharing 8 cores; they vary between sessions (`evidence/T4.3.md` shows ±50 %).

## Non-goals

Replication, consensus and rebalancing (NG-01); transactions across records (NG-02); read-set inference from traffic, which is S-Bus's contribution (NG-03); CoAgent's full protocol (NG-04); semantic memory and embeddings (NG-05); gRPC (NG-06); authentication, multi-tenancy, TLS (NG-07); real CRMs or customer data (NG-08); a UI (NG-09); container images or cloud deployment of our services (NG-10); an agent framework (NG-11); exactly-once delivery (NG-12); claims of beating published results (NG-13); long-term memory features (NG-14); tuning the simulator so a preferred strategy wins (NG-15). Full list with reasons: `docs/NON_FUNCTIONAL_REQUIREMENTS.md`, Part B.

## License

MIT, see [`LICENSE`](LICENSE).
