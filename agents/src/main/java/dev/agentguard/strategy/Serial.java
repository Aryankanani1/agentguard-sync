package dev.agentguard.strategy;

import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;
import java.util.concurrent.Semaphore;

/**
 * S0 (FR-C01): one task at a time across all agents, behind a fair semaphore; GET → full LLM →
 * {@code field} commit. Nothing else commits meanwhile, so it never conflicts; if it ever did, it
 * would retry like S4. The baseline for token cost and speed. Task time includes the gate wait.
 */
public final class Serial implements Strategy {

    private final Semaphore gate = new Semaphore(1, true);

    @Override
    public String name() {
        return "SERIAL";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        var run = new TaskRun(task, ctx);
        long t0 = System.nanoTime();
        gate.acquire();
        try {
            run.gateAcquired(System.nanoTime() - t0);
            return run.regenerateUntilCommitted(Mode.FIELD);
        } finally {
            gate.release();
        }
    }
}
