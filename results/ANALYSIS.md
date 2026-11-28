# Analysis: hypotheses H1–H5 and the CoAgent comparison

Data: `results/runs.csv` (144 runs, the full matrix of `evidence/T3.2.md`: S0–S5 × agents {2, 4, 8, 16} × records {1, 4} × seeds {1, 2, 3}, 8 tasks per agent, time scale 0.05, simulated LLM).
Every number below is a mean over the 3 seeds, printed by `python3 bench/hypotheses.py results/runs.csv`. The script and its full output are at the end. Spread over seeds: `results/SUMMARY.md` and `results/charts/`.

**Verdict rules, fixed before the numbers were read (NG-15).** A hypothesis is *supported* where it holds in every configuration it covers, and *refuted* where it fails. When it holds in some configurations and fails in others, both parts are stated, not merged into one word.
- "Low speedup" (H4) means below every OCC strategy (S3–S5) in the same (records, agents) cell.
- "Fastest" (H5) means the highest speedup in the cell.

## Verdicts

| | Hypothesis (REQUIREMENTS §7) | Verdict | Numbers (mean over seeds) |
|---|---|---|---|
| H1 | S3 token cost ratio vs serial grows with the number of agents | **Supported** | S3 `token_cost_ratio` at 2/4/8/16 agents: 1 record 1.31 → 2.00 → 2.97 → 4.03; 4 records 1.17 → 1.39 → 1.88 → 2.63. It rises at every step in both. |
| H2 | S4 has fewer conflicts and lower token cost than S3 on the mixed CRM workload | **Supported at 4–16 agents; not at 2 agents** (S3 = S4 exactly) | At 4/8/16 agents S4 is lower on both in all 6 cells. On 1 record, conflicts per task S3 1.11/2.26/3.49 vs S4 0.56/1.32/1.86, tokens 2.00/2.97/4.03 vs 1.56/2.25/2.81. On 4 records, conflicts 0.38/0.90/1.70 vs 0.20/0.46/0.74, tokens 1.39/1.88/2.63 vs 1.24/1.52/1.83. At 2 agents the runs are identical run for run (1 record: 0.21 conflicts per task, ratio 1.31; 4 records: 0.10, 1.17). |
| H3 | S5 has lower token cost than S4 at ≥ 4 agents on 1 record | **Refuted** | S5 vs S4 `token_cost_ratio` on 1 record: 4 agents 2.04 vs 1.56, 8 agents 3.98 vs 2.25, 16 agents 5.72 vs 2.81. Per committed task (which charges failed tasks' tokens to the work actually done): 2.06 vs 1.61, 4.29 vs 2.59, 6.63 vs 3.62. S5 is higher in every cell on both measures. |
| H4 | S2 has token cost ≈ 1.0× serial but low speedup, because agents wait for each other's LLM calls | **Token cost: supported. Low speedup: supported on 1 record (4–16 agents); refuted on 4 records (2–8 agents)** | S2 `token_cost_ratio` 0.999–1.000 over all 24 runs. Speedup on 1 record 1.01–1.02; below every OCC strategy at 4, 8 and 16 agents, but not at 2 agents (S3 0.95). On 4 records, speedup 1.39 / 2.12 / 2.92 at 2/4/8 agents, above the lowest OCC strategy (1.12 / 1.55 / 2.11); at 16 agents 3.04 vs 3.06, just below. |
| H5 | S1 is fastest but violates I1/I3 | **Supported** | S1 has the highest speedup in 8/8 cells (1 record: 1.40 / 2.27 / 4.14 / 8.32; 4 records: 1.39 / 2.26 / 4.16 / 8.31). At 4 records and 2 agents the margin is narrow: 1.3933 vs S2's 1.3904. S1 fails I1 or I3 in 24/24 runs (I3 24/24, I1 12/24). |

## Why the results came out this way

- **H3 is refuted by how rebase is priced (ADR-032, owner decision: the model stays as specified).**
  - A rebase sends the previous document back to the model: input = previous output + diff + 100 instruction tokens (an email: ≈ 500 + diff + 100), and output = 30% of the document.
  - A full regeneration's input is only the prompt, which holds just the read-set fields (≈ 40–45 tokens), plus the output.
  - So in this model a rebase costs *more* tokens than regenerating. It costs less *time*, because output dominates latency. That is why S5 is the fastest strategy that keeps I1–I4: speedup on 1 record 1.74 / 2.41 / 3.88 at 4/8/16 agents, vs S4's 1.28 / 1.52 / 2.21. It also fails the fewest tasks (17.7 of 128 at 16 agents on 1 record, vs 28.7 for S4 and 60.3 for S3).
  - Whether rebase saves tokens with a real LLM and realistic prompts (system prompt, history) is not answered here. It depends on the prompt size, which this simulator does not model (FR-B10, the real-LLM calibration, is not done).
- **H2 at 2 agents:** the only agents are email (reads `balance`) and billing (writes `balance`).
  - Billing had **0 conflicts in all 12 two-agent S3/S4 runs** (checked in the event logs), so every conflict was email's real read dependency on `balance`, which both modes detect.
  - In record mode, 0 billing conflicts means no email commit ever landed on billing's record while a billing task was in progress. On 1 record, billing (short tasks) finished all 8 tasks before email's first commit in every seed. On 4 records email committed earlier, but never on the record billing was working on at that moment.
  - So record mode's extra conflicts did not occur, and S3 and S4 made identical runs. For example, `results/events/OCC_RECORD-a2-r1-t8-s1-*.jsonl` and `OCC_FIELD-a2-r1-t8-s1-*.jsonl` show the same 3 email conflicts (`*`+`balance` vs `balance`).
- **H4 on 4 records:** a lease covers one record, so agents working on different records do not wait for each other. That gives speedup 2–3× at 4–8 agents. On one shared record the lease serializes everything (speedup ≈ 1.0), as predicted.

## Other findings (not hypotheses)

- **`token_cost_ratio` understates the cost of failed tasks.** It counts a failed task's tokens but not the work it never finished. Per committed task (`tokens_total / tasks_committed` over S0's; review fix, ADR-042), on 1 record at 16 agents:
  - S3 rises from 4.03 to **7.63** (60.3 of 128 tasks failed);
  - S4 from 2.81 to **3.62**;
  - S5 from 5.72 to **6.63**;
  - S2 stays 1.00, since it has no failures.

  The order and every verdict are unchanged, but record-mode OCC (S3) is far worse than the plain ratio suggests. Both columns are in `results/SUMMARY.md`.

- **Lease tail latency:** on 1 record at 16 agents, S2's p95 time to commit is 330.1 s [275.4–372.8], against 91.5 s for S0 (`results/SUMMARY.md`). Both run one task at a time, but S0 admits tasks in round order (ADR-031), while lease polling is first come, first served, so an unlucky agent keeps losing the race.
- **Failed tasks under contention:** on 1 record at 16 agents, S3, S4 and S5 failed 60.3, 28.7 and 17.7 of 128 tasks (6 attempts each, FR-C07). The invariants still hold, because a failed task commits nothing. Their makespan, speedup and time to commit cover the committed tasks only, so at high contention they describe *less completed work* than S0's. Read the speedups together with the failed-task column.
- **S1 is fast because it never waits or retries.** It loses updates (I1 failed in 12/24 runs: all runs with 8 or 16 agents, where two billing agents write `balance`) and commits stale reads (I3 failed in 24/24).

## Comparison with CoAgent's published ratios

CoAgent's numbers are as reported in `DESIGN.md §14` (CoAgent, arXiv 2606.15376, "contended workloads"). We did not rerun their system; only our numbers are measured here. Ours: 1 shared record (the contended setting), mean over 3 seeds, ratios vs our serial S0.

| Approach | CoAgent paper: tokens vs serial | CoAgent paper: speed vs serial | Ours, 4 / 8 / 16 agents: tokens vs S0 | Ours, 4 / 8 / 16 agents: speedup vs S0 |
|---|---|---|---|---|
| OCC (abort + full redo) | ≈ 1.83× | 0.93× | S3 record mode 2.00 / 2.97 / 4.03; S4 field mode 1.56 / 2.25 / 2.81 | S3 1.12 / 1.40 / 1.97; S4 1.28 / 1.52 / 2.21 |
| Locking (CoAgent: 2PL; ours: per-record lease S2) | ≈ 1.45× | 1.04× | 1.00 / 1.00 / 1.00 | 1.02 / 1.01 / 1.01 |
| Repair instead of redo (CoAgent: advisory notification; ours: S5 abort-at-commit + rebase) | ≈ 1.15× | 1.43× | 2.04 / 3.98 / 5.72 | 1.74 / 2.41 / 3.88 |

The shape matches in one respect: repair is the fastest of the correct approaches. The token result is the opposite: our repair costs more than our OCC. **Differences that make these numbers not directly comparable:**
1. **The LLM is simulated** (`DESIGN.md §9.3`), with a tiny prompt (only the read-set fields). Rebase input re-sends the previous document; the 0.3 rebase output ratio is an assumption (ADR-032). CoAgent uses real LLM agents.
2. **Repair is a different mechanism.** CoAgent notifies agents of conflicting writes and repairs only the affected actions, with pre-ordered serializability and undo. S5 aborts at commit and rebases the whole output from the 409 body.
3. **Locking is different.** S2 holds one lease per record for the whole task (read → LLM → commit), so on one record it is fully serial. Its tokens equal serial because no work is redone. 2PL in CoAgent's setting evidently redoes some work (1.45×).
4. **Workload:** a CRM record with five roles and declared read and write sets (`DESIGN.md §9.1`), 8 tasks per agent, a single hot record. The agent counts, task mix and contention level of CoAgent's workloads are not reproduced.
5. **Failed tasks:** our OCC strategies give up after 6 attempts (17.7–60.3 of 128 tasks at 16 agents), which lowers both their tokens and their makespan. How CoAgent's baselines handle exhaustion is not stated in `DESIGN.md §14`.

## Script and output

`bench/hypotheses.py`:
```python
"""Numbers behind the H1-H5 verdicts and the CoAgent comparison (T3.4), from results/runs.csv only.

Usage: python3 bench/hypotheses.py [results/runs.csv]
Every number is a mean over seeds per (strategy, records, agents).
"""

import sys

import pandas as pd

df = pd.read_csv(sys.argv[1] if len(sys.argv) > 1 else "results/runs.csv")
# Tokens per committed task over S0's: charges failed tasks' tokens to the work actually done.
per = df["tokens_total"] / df["tasks_committed"]
s0 = df.assign(per=per)[df["strategy"] == "SERIAL"].set_index(["seed", "agents", "records"])["per"]
df["cost_per_committed_ratio"] = per / df.set_index(["seed", "agents", "records"]).index.map(s0).to_numpy()
m = df.groupby(["strategy", "records", "agents"])[
    ["token_cost_ratio", "cost_per_committed_ratio", "speedup", "conflicts_per_task", "tasks_failed"]].mean()
CELLS = sorted({(r, a) for _, r, a in m.index})


def v(strategy, records, agents, col):
    return m.loc[(strategy, records, agents), col]


print("H1  S3 token_cost_ratio by agents (rises at every step?)")
for rec in sorted(df["records"].unique()):
    ratios = [v("OCC_RECORD", rec, a, "token_cost_ratio") for a in sorted(df["agents"].unique())]
    rising = all(b > a for a, b in zip(ratios, ratios[1:]))
    print(f"    records={rec}: " + ", ".join(f"{x:.2f}" for x in ratios) + f"  rising={rising}")

print("H2  S4 vs S3: conflicts_per_task and token_cost_ratio (S4 lower on both?)")
for rec, a in CELLS:
    c3, c4 = v("OCC_RECORD", rec, a, "conflicts_per_task"), v("OCC_FIELD", rec, a, "conflicts_per_task")
    t3, t4 = v("OCC_RECORD", rec, a, "token_cost_ratio"), v("OCC_FIELD", rec, a, "token_cost_ratio")
    print(f"    records={rec} agents={a:2d}: conflicts S3 {c3:.2f} S4 {c4:.2f} | tokens S3 {t3:.2f} S4 {t4:.2f}"
          f"  S4 lower on both={c4 < c3 and t4 < t3}")

print("H3  S5 vs S4 token_cost_ratio, 1 record, >= 4 agents (S5 lower?)")
for a in [x for x in sorted(df["agents"].unique()) if x >= 4]:
    t4, t5 = v("OCC_FIELD", 1, a, "token_cost_ratio"), v("OCC_FIELD_REBASE", 1, a, "token_cost_ratio")
    s4, s5 = v("OCC_FIELD", 1, a, "speedup"), v("OCC_FIELD_REBASE", 1, a, "speedup")
    c4, c5 = v("OCC_FIELD", 1, a, "cost_per_committed_ratio"), v("OCC_FIELD_REBASE", 1, a, "cost_per_committed_ratio")
    print(f"    agents={a:2d}: tokens S4 {t4:.2f} S5 {t5:.2f}  S5 lower={t5 < t4} | per committed task S4 {c4:.2f} "
          f"S5 {c5:.2f}  S5 lower={c5 < c4} | speedup S4 {s4:.2f} S5 {s5:.2f}")

print("H4  S2 token_cost_ratio (~1.0?) and speedup below every OCC strategy (S3-S5) in the cell?")
s2 = df[df["strategy"] == "LEASE"]["token_cost_ratio"]
print(f"    S2 token_cost_ratio over all {len(s2)} runs: min {s2.min():.3f} max {s2.max():.3f}")
for rec, a in CELLS:
    sp2 = v("LEASE", rec, a, "speedup")
    occ = min(v(s, rec, a, "speedup") for s in ["OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"])
    print(f"    records={rec} agents={a:2d}: S2 speedup {sp2:.2f}, lowest OCC {occ:.2f}  S2 below all OCC={sp2 < occ}")

print("H5  S1 fastest (highest speedup in the cell?) and violating I1 or I3")
for rec, a in CELLS:
    sp1 = v("LWW", rec, a, "speedup")
    other = max(v(s, rec, a, "speedup") for s in ["LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"])
    print(f"    records={rec} agents={a:2d}: S1 speedup {sp1:.2f}, best other {other:.2f}  S1 fastest={sp1 > other}")
s1 = df[df["strategy"] == "LWW"]
print(f"    S1 runs failing I1: {(s1['i1_balance'] == 'fail').sum()}/{len(s1)}, failing I3: "
      f"{(s1['i3_no_stale'] == 'fail').sum()}/{len(s1)}, failing I1 or I3: "
      f"{((s1['i1_balance'] == 'fail') | (s1['i3_no_stale'] == 'fail')).sum()}/{len(s1)}")

print("CoAgent comparison: ours on 1 shared record (token_cost_ratio / speedup vs S0)")
for a in [4, 8, 16]:
    cells = [f"{s} {v(s, 1, a, 'token_cost_ratio'):.2f}x / {v(s, 1, a, 'speedup'):.2f}x"
             for s in ["LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"]]
    print(f"    agents={a:2d}: " + " | ".join(cells))

print("Token cost per committed task vs S0 (1 record), next to the plain ratio")
for a in sorted(df["agents"].unique()):
    print(f"    agents={a:2d}: " + ", ".join(
        f"{s} {v(s, 1, a, 'token_cost_ratio'):.2f} -> {v(s, 1, a, 'cost_per_committed_ratio'):.2f}"
        for s in ["LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"]))

print("Failed tasks (mean per run; 64 tasks at 8 agents, 128 at 16) on 1 record")
for a in sorted(df["agents"].unique()):
    print(f"    agents={a:2d}: " + ", ".join(f"{s} {v(s, 1, a, 'tasks_failed'):.1f}"
                                         for s in ["OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"]))
```

`python3 bench/hypotheses.py results/runs.csv`:
```
H1  S3 token_cost_ratio by agents (rises at every step?)
    records=1: 1.31, 2.00, 2.97, 4.03  rising=True
    records=4: 1.17, 1.39, 1.88, 2.63  rising=True
H2  S4 vs S3: conflicts_per_task and token_cost_ratio (S4 lower on both?)
    records=1 agents= 2: conflicts S3 0.21 S4 0.21 | tokens S3 1.31 S4 1.31  S4 lower on both=False
    records=1 agents= 4: conflicts S3 1.11 S4 0.56 | tokens S3 2.00 S4 1.56  S4 lower on both=True
    records=1 agents= 8: conflicts S3 2.26 S4 1.32 | tokens S3 2.97 S4 2.25  S4 lower on both=True
    records=1 agents=16: conflicts S3 3.49 S4 1.86 | tokens S3 4.03 S4 2.81  S4 lower on both=True
    records=4 agents= 2: conflicts S3 0.10 S4 0.10 | tokens S3 1.17 S4 1.17  S4 lower on both=False
    records=4 agents= 4: conflicts S3 0.38 S4 0.20 | tokens S3 1.39 S4 1.24  S4 lower on both=True
    records=4 agents= 8: conflicts S3 0.90 S4 0.46 | tokens S3 1.88 S4 1.52  S4 lower on both=True
    records=4 agents=16: conflicts S3 1.70 S4 0.74 | tokens S3 2.63 S4 1.83  S4 lower on both=True
H3  S5 vs S4 token_cost_ratio, 1 record, >= 4 agents (S5 lower?)
    agents= 4: tokens S4 1.56 S5 2.04  S5 lower=False | per committed task S4 1.61 S5 2.06  S5 lower=False | speedup S4 1.28 S5 1.74
    agents= 8: tokens S4 2.25 S5 3.98  S5 lower=False | per committed task S4 2.59 S5 4.29  S5 lower=False | speedup S4 1.52 S5 2.41
    agents=16: tokens S4 2.81 S5 5.72  S5 lower=False | per committed task S4 3.62 S5 6.63  S5 lower=False | speedup S4 2.21 S5 3.88
H4  S2 token_cost_ratio (~1.0?) and speedup below every OCC strategy (S3-S5) in the cell?
    S2 token_cost_ratio over all 24 runs: min 0.999 max 1.000
    records=1 agents= 2: S2 speedup 1.01, lowest OCC 0.95  S2 below all OCC=False
    records=1 agents= 4: S2 speedup 1.02, lowest OCC 1.12  S2 below all OCC=True
    records=1 agents= 8: S2 speedup 1.01, lowest OCC 1.40  S2 below all OCC=True
    records=1 agents=16: S2 speedup 1.01, lowest OCC 1.97  S2 below all OCC=True
    records=4 agents= 2: S2 speedup 1.39, lowest OCC 1.12  S2 below all OCC=False
    records=4 agents= 4: S2 speedup 2.12, lowest OCC 1.55  S2 below all OCC=False
    records=4 agents= 8: S2 speedup 2.92, lowest OCC 2.11  S2 below all OCC=False
    records=4 agents=16: S2 speedup 3.04, lowest OCC 3.06  S2 below all OCC=True
H5  S1 fastest (highest speedup in the cell?) and violating I1 or I3
    records=1 agents= 2: S1 speedup 1.40, best other 1.12  S1 fastest=True
    records=1 agents= 4: S1 speedup 2.27, best other 1.74  S1 fastest=True
    records=1 agents= 8: S1 speedup 4.14, best other 2.41  S1 fastest=True
    records=1 agents=16: S1 speedup 8.32, best other 3.88  S1 fastest=True
    records=4 agents= 2: S1 speedup 1.39, best other 1.39  S1 fastest=True
    records=4 agents= 4: S1 speedup 2.26, best other 2.12  S1 fastest=True
    records=4 agents= 8: S1 speedup 4.16, best other 3.21  S1 fastest=True
    records=4 agents=16: S1 speedup 8.31, best other 5.47  S1 fastest=True
    S1 runs failing I1: 12/24, failing I3: 24/24, failing I1 or I3: 24/24
CoAgent comparison: ours on 1 shared record (token_cost_ratio / speedup vs S0)
    agents= 4: LEASE 1.00x / 1.02x | OCC_RECORD 2.00x / 1.12x | OCC_FIELD 1.56x / 1.28x | OCC_FIELD_REBASE 2.04x / 1.74x
    agents= 8: LEASE 1.00x / 1.01x | OCC_RECORD 2.97x / 1.40x | OCC_FIELD 2.25x / 1.52x | OCC_FIELD_REBASE 3.98x / 2.41x
    agents=16: LEASE 1.00x / 1.01x | OCC_RECORD 4.03x / 1.97x | OCC_FIELD 2.81x / 2.21x | OCC_FIELD_REBASE 5.72x / 3.88x
Token cost per committed task vs S0 (1 record), next to the plain ratio
    agents= 2: LEASE 1.00 -> 1.00, OCC_RECORD 1.31 -> 1.31, OCC_FIELD 1.31 -> 1.31, OCC_FIELD_REBASE 1.74 -> 1.82
    agents= 4: LEASE 1.00 -> 1.00, OCC_RECORD 2.00 -> 2.25, OCC_FIELD 1.56 -> 1.61, OCC_FIELD_REBASE 2.04 -> 2.06
    agents= 8: LEASE 1.00 -> 1.00, OCC_RECORD 2.97 -> 4.04, OCC_FIELD 2.25 -> 2.59, OCC_FIELD_REBASE 3.98 -> 4.29
    agents=16: LEASE 1.00 -> 1.00, OCC_RECORD 4.03 -> 7.63, OCC_FIELD 2.81 -> 3.62, OCC_FIELD_REBASE 5.72 -> 6.63
Failed tasks (mean per run; 64 tasks at 8 agents, 128 at 16) on 1 record
    agents= 2: OCC_RECORD 0.0, OCC_FIELD 0.0, OCC_FIELD_REBASE 0.7
    agents= 4: OCC_RECORD 3.7, OCC_FIELD 1.0, OCC_FIELD_REBASE 0.3
    agents= 8: OCC_RECORD 17.0, OCC_FIELD 8.3, OCC_FIELD_REBASE 4.7
    agents=16: OCC_RECORD 60.3, OCC_FIELD 28.7, OCC_FIELD_REBASE 17.7
```
