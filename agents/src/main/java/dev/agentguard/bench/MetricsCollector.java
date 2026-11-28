package dev.agentguard.bench;

import dev.agentguard.strategy.TaskResult;
import java.util.Arrays;
import java.util.List;

/** Computes {@link RunMetrics} from the task results (DESIGN.md §11). */
public final class MetricsCollector {

    /** S0's numbers for the same configuration: the denominators of the ratios. */
    public record Baseline(long tokensTotal, double makespanS) {}

    private MetricsCollector() {}

    public static RunMetrics collect(List<TaskResult> results, double timeScale, long staleCommits, Baseline s0) {
        int committed = (int) results.stream().filter(TaskResult::committed).count();
        int conflicts = results.stream().mapToInt(TaskResult::conflicts).sum();
        long input = results.stream().mapToLong(TaskResult::inputTokens).sum();
        long output = results.stream().mapToLong(TaskResult::outputTokens).sum();
        long first = results.stream().mapToLong(TaskResult::startNs).min().orElse(0);
        long last = results.stream().mapToLong(TaskResult::endNs).max().orElse(0);
        double makespan = simulatedSeconds(last - first, timeScale);
        double[] ttc = results.stream().filter(TaskResult::committed)
                .mapToDouble(r -> simulatedSeconds(r.endNs() - r.startNs(), timeScale)).toArray();
        long http = results.stream().mapToLong(TaskResult::httpNs).sum();
        long taskTime = results.stream().mapToLong(r -> r.endNs() - r.startNs()).sum();
        long tokens = input + output;
        return new RunMetrics(
                results.size(), committed, results.size() - committed, committed, conflicts,
                results.stream().mapToInt(r -> r.attempts() - 1).sum(),
                results.stream().mapToInt(TaskResult::rebaseCalls).sum(),
                results.stream().mapToInt(r -> Math.max(0, r.fullCalls() - 1)).sum(),
                input, output, tokens,
                s0 == null ? null : (double) tokens / s0.tokensTotal(),
                makespan,
                s0 == null ? null : s0.makespanS() / makespan,
                percentile(ttc, 0.50), percentile(ttc, 0.95), percentile(ttc, 0.99),
                simulatedSeconds(results.stream().mapToLong(TaskResult::leaseWaitNs).sum(), timeScale),
                taskTime == 0 ? 0 : (double) http / taskTime,
                staleCommits,
                results.isEmpty() ? 0 : (double) conflicts / results.size());
    }

    /** Nearest rank: the value at rank ceil(p × n) of the sorted samples; NaN when there are none. */
    static double percentile(double[] samples, double p) {
        if (samples.length == 0) {
            return Double.NaN;
        }
        double[] sorted = samples.clone();
        Arrays.sort(sorted);
        int rank = (int) Math.ceil(p * sorted.length);
        return sorted[Math.max(rank, 1) - 1];
    }

    private static double simulatedSeconds(long wallNs, double timeScale) {
        return wallNs / 1e9 / timeScale;
    }
}
