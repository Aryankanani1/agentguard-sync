"""Charts and summary table from results/runs.csv alone (FR-B06, NFR-REP-04).

Usage: python3 bench/plot.py [results_dir]   (default: results)
Writes <dir>/charts/*.png and *.svg and <dir>/SUMMARY.md. Every point is the mean over seeds,
with min-max error bars. Never re-runs anything.
"""

import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
matplotlib.rcParams["svg.hashsalt"] = "agentguard"  # stable element ids: reruns give identical SVGs
import matplotlib.pyplot as plt  # noqa: E402
import pandas as pd  # noqa: E402

STRATEGIES = ["SERIAL", "LWW", "LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"]
LABEL = {s: f"S{i} {s}" for i, s in enumerate(STRATEGIES)}
INVARIANTS = [("i1_balance", "I1\nbalance"), ("i2_appends", "I2\nappends"),
              ("i3_no_stale", "I3\nno stale"), ("i4_versions", "I4\nversions")]
DODGE = 0.04  # octaves between neighbouring strategies, so equal values don't hide each other

# (column, file name, y label, title)
LINE_CHARTS = [
    ("token_cost_ratio", "token_cost_ratio", "tokens_total / tokens_total(S0)", "Token cost ratio vs S0"),
    ("time_to_commit_p95_s", "time_to_commit_p95", "p95 time to commit (simulated s)", "p95 time to commit"),
    ("speedup", "speedup", "makespan(S0) / makespan", "Speedup vs serial (S0)"),
    ("conflicts_per_task", "conflicts_per_task", "409 conflicts per task", "Conflicts per task"),
]


def spread(df: pd.DataFrame, column: str) -> pd.DataFrame:
    """Mean, min and max over seeds per (strategy, agents, records)."""
    return (df.groupby(["strategy", "records", "agents"])[column]
              .agg(["mean", "min", "max", "count"]).reset_index())


def save(fig, charts: Path, name: str) -> list[Path]:
    paths = [charts / f"{name}.png", charts / f"{name}.svg"]
    for p in paths:
        # No creation date in the files, so `make plots` on the same CSV changes nothing.
        meta = {"Date": None} if p.suffix == ".svg" else {}
        fig.savefig(p, dpi=150 if p.suffix == ".png" else None, bbox_inches="tight", metadata=meta)
    plt.close(fig)
    return paths


def line_chart(df: pd.DataFrame, column: str, ylabel: str, title: str):
    stats = spread(df, column)
    records = sorted(df["records"].unique())
    fig, axes = plt.subplots(1, len(records), figsize=(6 * len(records), 4.5), sharey=True, squeeze=False)
    for ax, rec in zip(axes[0], records):
        for k, s in enumerate(STRATEGIES):
            d = stats[(stats["strategy"] == s) & (stats["records"] == rec)].sort_values("agents")
            if d.empty or d["mean"].isna().all():
                continue
            yerr = [d["mean"] - d["min"], d["max"] - d["mean"]]
            x = d["agents"] * 2 ** ((k - (len(STRATEGIES) - 1) / 2) * DODGE)
            ax.errorbar(x, d["mean"], yerr=yerr, marker="o", capsize=3, label=LABEL[s])
        ax.set_title(f"{title} — {rec} shared record{'s' if rec > 1 else ''}")
        ax.set_xlabel("agents")
        ax.set_xscale("log", base=2)
        ax.set_xticks(sorted(df["agents"].unique()))
        ax.get_xaxis().set_major_formatter(matplotlib.ticker.ScalarFormatter())
        ax.grid(True, alpha=0.3)
    axes[0][0].set_ylabel(ylabel)
    axes[0][-1].legend(fontsize=8, loc="best")
    seeds = df["seed"].nunique()
    fig.suptitle(f"mean over {seeds} seed{'s' if seeds > 1 else ''}, bars = min–max; "
                 "points nudged sideways per strategy so equal values stay visible", fontsize=9, y=0.01)
    return fig


def invariant_chart(df: pd.DataFrame):
    counts = []
    for s in STRATEGIES:
        d = df[df["strategy"] == s]
        counts.append([(d[c] == "pass").sum() / len(d) if len(d) else float("nan") for c, _ in INVARIANTS])
    fig, ax = plt.subplots(figsize=(9, 4.8))
    im = ax.imshow(counts, cmap="RdYlGn", vmin=0, vmax=1, aspect=0.6)
    ax.set_xticks(range(len(INVARIANTS)), [label for _, label in INVARIANTS])
    ax.set_yticks(range(len(STRATEGIES)), [LABEL[s] for s in STRATEGIES])
    for i, s in enumerate(STRATEGIES):
        d = df[df["strategy"] == s]
        for j, (c, _) in enumerate(INVARIANTS):
            ax.text(j, i, f"{(d[c] == 'pass').sum()}/{len(d)}", ha="center", va="center", fontsize=9)
    ax.set_title("Invariant checks: runs passed / runs")
    fig.colorbar(im, ax=ax, label="fraction of runs passed")
    return fig


def fmt(mean, lo, hi, digits=2):
    if pd.isna(mean):
        return "–"
    if lo == hi:
        return f"{mean:.{digits}f}"
    return f"{mean:.{digits}f} [{lo:.{digits}f}–{hi:.{digits}f}]"


def with_cost_per_committed(df: pd.DataFrame) -> pd.DataFrame:
    """Adds `cost_per_committed_ratio`: (tokens_total / tasks_committed) over S0's for the same seed,
    agents and records. Unlike `token_cost_ratio` it charges the tokens of failed tasks to the work
    that was actually done."""
    df = df.copy()
    per = df["tokens_total"] / df["tasks_committed"].where(df["tasks_committed"] > 0)
    key = ["seed", "agents", "records"]
    s0 = df.assign(per=per)[df["strategy"] == "SERIAL"].set_index(key)["per"]
    df["cost_per_committed_ratio"] = per / df.set_index(key).index.map(s0).to_numpy()
    return df


def summary(df: pd.DataFrame) -> str:
    seeds = sorted(df["seed"].unique())
    lines = [
        "# Benchmark summary",
        "",
        f"Generated by `bench/plot.py` from `runs.csv` ({len(df)} runs, seeds {', '.join(map(str, seeds))}). "
        "Each cell: mean [min–max] over seeds. Times are simulated seconds. "
        "Invariants: runs passing I1 / I2 / I3 / I4 out of runs. "
        "Token cost ratio = tokens_total / S0's; per committed task = (tokens_total / tasks_committed) / S0's, "
        "which also charges the work failed tasks never finished.",
        "",
        "| strategy | records | agents | token cost ratio | per committed task | speedup | p95 time to commit (s) "
        "| conflicts / task | failed tasks | I1 / I2 / I3 / I4 |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for s in STRATEGIES:
        for rec in sorted(df["records"].unique()):
            for agents in sorted(df["agents"].unique()):
                d = df[(df["strategy"] == s) & (df["records"] == rec) & (df["agents"] == agents)]
                if d.empty:
                    continue
                cell = lambda c, digits=2: fmt(d[c].mean(), d[c].min(), d[c].max(), digits)  # noqa: E731
                inv = " / ".join(f"{(d[c] == 'pass').sum()}/{len(d)}" for c, _ in INVARIANTS)
                lines.append(f"| {LABEL[s]} | {rec} | {agents} | {cell('token_cost_ratio')} "
                             f"| {cell('cost_per_committed_ratio')} | {cell('speedup')} "
                             f"| {cell('time_to_commit_p95_s', 1)} | {cell('conflicts_per_task')} "
                             f"| {cell('tasks_failed', 1)} | {inv} |")
    return "\n".join(lines) + "\n"


def main() -> int:
    results = Path(sys.argv[1] if len(sys.argv) > 1 else "results")
    df = with_cost_per_committed(pd.read_csv(results / "runs.csv"))
    charts = results / "charts"
    charts.mkdir(parents=True, exist_ok=True)
    written = []
    for column, name, ylabel, title in LINE_CHARTS:
        written += save(line_chart(df, column, ylabel, title), charts, name)
    written += save(invariant_chart(df), charts, "invariants")
    (results / "SUMMARY.md").write_text(summary(df))
    written.append(results / "SUMMARY.md")
    for p in written:
        print(p)
    return 0


if __name__ == "__main__":
    sys.exit(main())
