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
