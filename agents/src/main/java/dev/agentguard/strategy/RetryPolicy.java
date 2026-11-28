package dev.agentguard.strategy;

import dev.agentguard.workload.Seeds;
import dev.agentguard.workload.TaskSpec;
import java.util.SplittableRandom;

/**
 * FR-C07: at most {@code maxAttempts} commits per task (1 + 5 retries); before each OCC retry a
 * jitter of U(0, {@code jitterMaxMs}) simulated ms, seeded by {@code (seed, agent, task, "jitter", attempt)}.
 */
public record RetryPolicy(int maxAttempts, double jitterMaxMs) {

    public static final RetryPolicy DEFAULT = new RetryPolicy(6, 10);

    public RetryPolicy {
        if (maxAttempts < 1 || jitterMaxMs < 0) {
            throw new IllegalArgumentException("need max attempts >= 1 and jitter >= 0");
        }
    }

    /** Simulated milliseconds to wait before {@code attempt}. */
    public double jitterMs(long seed, TaskSpec task, int attempt) {
        if (jitterMaxMs == 0) {
            return 0;
        }
        var rng = new SplittableRandom(Seeds.of(Long.toString(seed), task.agentId(),
                Integer.toString(task.taskIndex()), "jitter", Integer.toString(attempt)));
        return rng.nextDouble(0, jitterMaxMs);
    }
}
