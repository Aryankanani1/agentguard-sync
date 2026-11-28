package dev.agentguard.llm;

import dev.agentguard.workload.Seeds;
import java.util.SplittableRandom;

/**
 * Identifies one LLM call of one task attempt. Its random draws are seeded by
 * {@code hash64(seed, agentId, taskIndex, kind, attempt)}, so every strategy that makes the same
 * call gets the same draws (NFR-REP-01).
 */
public record CallKey(long seed, String agentId, int taskIndex, int attempt) {

    public SplittableRandom rng(CallKind kind) {
        return new SplittableRandom(Seeds.of(
                Long.toString(seed), agentId, Integer.toString(taskIndex), kind.wire(), Integer.toString(attempt)));
    }
}
