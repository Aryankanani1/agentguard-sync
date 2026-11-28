package dev.agentguard.strategy;

import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;
import java.util.concurrent.locks.Condition;
import java.util.concurrent.locks.ReentrantLock;

/**
 * S0 (FR-C01): one task at a time across all agents; GET → full LLM → {@code field} commit. The
 * gate admits tasks in round order — task 0 of agents 0…n−1, then task 1, … — whatever order the
 * agents arrive in, so every run reads the same values and spends the same tokens (NFR-REP-01; a
 * FIFO semaphore admits in arrival order, which varies). Nothing else commits meanwhile, so it
 * never conflicts; if it ever did, it would retry like S4. Task time includes the wait.
 */
public final class Serial implements Strategy {

    private final ReentrantLock lock = new ReentrantLock();
    private final Condition turnChanged = lock.newCondition();
    private long turn; // guarded by lock: the ticket allowed to run

    @Override
    public String name() {
        return "SERIAL";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        var run = new TaskRun(task, ctx);
        long ticket = (long) task.taskIndex() * ctx.agents() + task.agentIndex();
        long t0 = System.nanoTime();
        lock.lock();
        try {
            while (turn != ticket) {
                turnChanged.await();
            }
        } finally {
            lock.unlock();
        }
        try {
            run.gateAcquired(System.nanoTime() - t0);
            return run.regenerateUntilCommitted(Mode.FIELD);
        } finally {
            lock.lock();
            try {
                turn++;
                turnChanged.signalAll();
            } finally {
                lock.unlock();
            }
        }
    }
}
