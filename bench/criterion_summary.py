#!/usr/bin/env python3
"""Summarise the T1.8 store microbenchmark from criterion's JSON (standard library only).

Reads <criterion dir>/*/*/*/new/{benchmark,estimates}.json and prints a markdown
table: operations per second (mean) for arcswap and mutex, and their ratio.
Usage: python3 bench/criterion_summary.py server/target/criterion
"""
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "server/target/criterion")
rows = {}
for bench in root.glob("*/*/*/new/benchmark.json"):
    meta = json.loads(bench.read_text())
    est = json.loads((bench.parent / "estimates.json").read_text())
    ns_per_op = est["mean"]["point_estimate"]  # one iteration = one operation
    key = (meta["group_id"], int(meta["value_str"]))
    rows.setdefault(key, {})[meta["function_id"]] = 1e9 / ns_per_op

def fmt(x):
    return f"{x / 1e6:.2f} M" if x >= 1e6 else f"{x / 1e3:.0f} k"

print("| workload | threads | arcswap ops/s | mutex ops/s | arcswap / mutex | faster |")
print("|---|---|---|---|---|---|")
for (group, threads) in sorted(rows, key=lambda k: (k[0], k[1])):
    r = rows[(group, threads)]
    a, m = r.get("arcswap"), r.get("mutex")
    if a is None or m is None:
        continue
    print(f"| {group} | {threads} | {fmt(a)} | {fmt(m)} | {a / m:.2f} | {'arcswap' if a > m else 'mutex'} |")
