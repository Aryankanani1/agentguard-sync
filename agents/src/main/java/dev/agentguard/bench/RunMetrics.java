package dev.agentguard.bench;

/**
 * One run's metrics (DESIGN.md §11); times in simulated seconds. Ratios are {@code null} without
 * an S0 row for the same seed, agents, records, tasks and time scale; percentiles are NaN with
 * no committed task.
 */
public record RunMetrics(
        int tasks, int committed, int failed, int commits, int conflicts, int retries, int rebaseCalls, int fullRegens,
        long inputTokens, long outputTokens, long tokensTotal, Double tokenCostRatio, double makespanS, Double speedup,
        double ttcP50S, double ttcP95S, double ttcP99S, double leaseWaitS, double serverTimeShare,
        long staleCommits, double conflictsPerTask) {}
