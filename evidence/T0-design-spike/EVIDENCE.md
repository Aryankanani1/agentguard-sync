# Evidence: T0 — Design spike

- Date: 2026-11-01
- Commit: n/a (spike ran in a scratch crate before the repo existed; source copied here as `lib.rs` and `Cargo.toml`)
- Covers: DESIGN.md §2 and §4 (commit algorithm), ADR-001, ADR-002, ADR-003, ADR-004
- Machine: cloud Linux container; Rust 1.97.0 (rustc 2d8144b78 2026-07-07), cargo 1.97.0

## Goal

Before writing the spec, prove that:
1. per-field versions + declared read sets + a snapshot compare-and-swap loop compile with current crates,
2. the loop gives zero lost updates under heavy contention,
3. last-write-wins demonstrably loses updates on the same workload (so the tests can detect the bug),
4. appends / disjoint writes never conflict,
5. a stale read set is rejected even when the written field is untouched.

## Crate versions that resolved (2026-11-01)

```
arc-swap = "1.9.3"
axum = "0.8.9"
dashmap = "6.2.1"
imbl = "7.0.2"
serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.154"
thiserror = "2.0.21"
tokio = { version = "1.54.1", features = ["full"] }
criterion = "0.8.2"   # dev
```

## Run 1 — snapshots with `Vec` / `BTreeMap` (clone whole record per commit)

Command:
```bash
cargo test --release -- --nocapture --test-threads=1
```
Output (trimmed to result lines):
```
test tests::disjoint_fields_never_conflict ... EVIDENCE appends: expected=32000 actual=32000 cas_retries=26929
test tests::field_occ_no_lost_updates_under_contention ... EVIDENCE field_occ: expected=128000 actual=128000 conflicts=9880 cas_retries=6093
test tests::stale_read_set_is_rejected ... ok
test tests::unchecked_mode_loses_updates ... EVIDENCE lww: expected=128000 actual=26595 lost=101405
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 36.74s
```
Per-test timing:
```
disjoint_fields_never_conflict: 33.989640230s
field_occ_no_lost_updates: .439681298s
unchecked_mode_loses_updates: .452946835s
```
**Finding:** correctness holds, but appends are O(n²): every commit clones the whole growing log.

## Run 2 — snapshots with `imbl::OrdMap` / `imbl::Vector` (persistent, structurally shared)

Command:
```bash
cargo test --release -- --nocapture --test-threads=1
```
Output (trimmed):
```
test tests::disjoint_fields_never_conflict ... EVIDENCE appends: expected=32000 actual=32000 cas_retries=18070
test tests::field_occ_no_lost_updates_under_contention ... EVIDENCE field_occ: expected=128000 actual=128000 conflicts=9365 cas_retries=5705
test tests::unchecked_mode_loses_updates ... EVIDENCE lww: expected=128000 actual=28076 lost=99924
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.24s
```
Per-test timing:
```
disjoint_fields_never_conflict: .388784622s
field_occ_no_lost_updates: .591093250s
```

## Results

| Check | Result |
|---|---|
| Per-field OCC, 64 threads × 2,000 RMW | 128,000 / 128,000 — **0 lost** (9,365 conflicts retried by clients, 5,705 internal CAS retries) |
| LWW, same workload (negative control) | 28,076 / 128,000 — **99,924 lost** |
| 32 threads × 1,000 appends | 32,000 / 32,000, **0 conflicts**, 18,070 internal CAS retries |
| Stale read set rejected | pass (`phone` expected 1, current 2) |
| Append test time, `Vec` → `imbl` | 33.99 s → 0.39 s |

## Decisions triggered

- ADR-004: use `imbl` persistent collections in the snapshot.
- NFR-PERF-03 target (< 2 s for 32,000 appends) set from Run 2.
- Internal CAS retries are frequent under contention (thousands per run) — confirms FR-S09 matters: they must never surface as 409s.

## Not verified here

- HTTP layer, leases, WAL, Java side (Maven Central was unreachable from this environment; Java versions get pinned at T1.1, see ADR-012).
