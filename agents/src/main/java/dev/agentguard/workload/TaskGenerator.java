package dev.agentguard.workload;

import java.util.ArrayList;
import java.util.List;
import java.util.SplittableRandom;

/**
 * Generates every task up front (DESIGN.md §9.2). Each {@code (seed, agent_index, task_index)} has
 * its own {@link SplittableRandom}, drawn in this order: record (uniform over {@code records}),
 * output tokens (role base × U(0.8, 1.2)), billing delta (uniform in [−5,000, +5,000] cents).
 * Nothing depends on the strategy, so S0–S5 get the identical task list (NFR-REP-02).
 */
public final class TaskGenerator {

    public static final long MAX_BILLING_DELTA_CENTS = 5_000;

    private TaskGenerator() {}

    public static TaskSpec task(long seed, int agentIndex, int taskIndex, int records) {
        var rng = new SplittableRandom(
                Seeds.of(Long.toString(seed), Integer.toString(agentIndex), Integer.toString(taskIndex)));
        Role role = Role.forAgent(agentIndex);
        String recordId = SeedData.recordId(1 + rng.nextInt(records));
        int outputTokens = (int) Math.round(role.baseOutputTokens() * rng.nextDouble(0.8, 1.2));
        long delta = rng.nextLong(-MAX_BILLING_DELTA_CENTS, MAX_BILLING_DELTA_CENTS + 1);
        return new TaskSpec(agentIndex, role.agentId(agentIndex), role, taskIndex, recordId, outputTokens,
                role == Role.BILLING ? delta : 0);
    }

    /** One agent's tasks, in order. */
    public static List<TaskSpec> forAgent(long seed, int agentIndex, int tasksPerAgent, int records) {
        check(1, tasksPerAgent, records);
        var tasks = new ArrayList<TaskSpec>(tasksPerAgent);
        for (int t = 0; t < tasksPerAgent; t++) {
            tasks.add(task(seed, agentIndex, t, records));
        }
        return tasks;
    }

    /** Every task in round order: task 0 of every agent, then task 1, and so on. */
    public static List<TaskSpec> all(long seed, int agents, int tasksPerAgent, int records) {
        check(agents, tasksPerAgent, records);
        var tasks = new ArrayList<TaskSpec>(agents * tasksPerAgent);
        for (int t = 0; t < tasksPerAgent; t++) {
            for (int a = 0; a < agents; a++) {
                tasks.add(task(seed, a, t, records));
            }
        }
        return tasks;
    }

    private static void check(int agents, int tasksPerAgent, int records) {
        if (agents < 1 || tasksPerAgent < 0 || records < 1) {
            throw new IllegalArgumentException("need agents >= 1, tasks per agent >= 0, records >= 1; got "
                    + agents + ", " + tasksPerAgent + ", " + records);
        }
    }
}
