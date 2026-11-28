"""T2.6 smoke table and checks, from results/smoke/runs.csv and the /stats saved after each run.

Usage: python3 bench/smoke_table.py results/smoke             -> table; exit 1 unless every check holds
       python3 bench/smoke_table.py results/smoke --s1-passed -> exit 0 if the latest S1 row passed I1 and I3
Standard library only.
"""

import csv
import json
import sys
from pathlib import Path


def load(out: Path):
    with open(out / "runs.csv", newline="") as f:
        rows = list(csv.DictReader(f))
    for i, row in enumerate(rows, start=1):
        stats = json.loads((out / f"stats-{i}.json").read_text())
        row["server_commits"] = sum(stats["commits_total"].values())
        row["server_conflicts"] = sum(stats["conflicts_total"].values())
        row["stats_match"] = (row["server_commits"] == int(row["commits"])
                              and row["server_conflicts"] == int(row["conflicts"]))
    return rows


def passes(row, *invariants):
    return all(row[c] == "pass" for c in invariants)


ALL = ("i1_balance", "i2_appends", "i3_no_stale", "i4_versions")


def main() -> int:
    out = Path(sys.argv[1])
    rows = load(out)
    if "--s1-passed" in sys.argv:
        s1 = [r for r in rows if r["strategy"] == "LWW"]
        return 0 if s1 and passes(s1[-1], "i1_balance", "i3_no_stale") else 1

    print("| strategy | agents | tokens_total | conflicts | commits | /stats commits | /stats conflicts | stats match | I1 | I2 | I3 | I4 | stale |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for r in rows:
        print(f"| {r['strategy_id']} {r['strategy']} | {r['agents']} | {r['tokens_total']} | {r['conflicts']} | {r['commits']}"
              f" | {r['server_commits']} | {r['server_conflicts']} | {'yes' if r['stats_match'] else 'NO'}"
              f" | {r['i1_balance']} | {r['i2_appends']} | {r['i3_no_stale']} | {r['i4_versions']} | {r['stale_commits']} |")

    failures = []
    for r in rows:
        if r["strategy"] != "LWW" and not passes(r, *ALL):
            failures.append(f"{r['run_id']}: I1-I4 must pass ({r['invariant_details']})")
        if not r["stats_match"]:
            failures.append(f"{r['run_id']}: /stats differs from the client counts")
    s1 = [r for r in rows if r["strategy"] == "LWW"]
    if not any(not passes(r, "i1_balance", "i3_no_stale") for r in s1):
        failures.append("S1 never failed I1 or I3")
    s0 = [r["tokens_total"] for r in rows if r["strategy"] == "SERIAL"]
    if len(s0) < 2 or len(set(s0)) != 1:
        failures.append(f"S0 tokens_total differ between runs: {s0}")

    print()
    print(f"S0 tokens_total over {len(s0)} runs: {', '.join(s0)} -> {'identical' if len(set(s0)) == 1 else 'DIFFERENT'}")
    for f in failures:
        print("FAIL", f)
    print("smoke: all checks passed" if not failures else f"smoke: {len(failures)} check(s) failed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
