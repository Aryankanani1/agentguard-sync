package dev.agentguard.strategy;

import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;

/**
 * S2 (FR-C03): acquire the record's lease (on 423 poll every 50 ms, scaled) → GET → full LLM →
 * {@code lease} commit → release, in {@code finally}. TTL 120 s, scaled.
 */
public final class Lease implements Strategy {

    static final double TTL_MS = 120_000;
    static final double POLL_MS = 50;

    @Override
    public String name() {
        return "LEASE";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        var run = new TaskRun(task, ctx);
        long ttlMs = Math.max(1, Math.round(TTL_MS * ctx.timeScale()));
        long t0 = System.nanoTime();
        int polls = 0;
        while (!(run.acquireLease(ttlMs) instanceof LeaseResponse lease)) {
            polls++;
            run.sleepSimulated(POLL_MS);
        }
        run.leaseGranted(System.nanoTime() - t0, polls, lease.leaseId());
        try {
            var view = run.read(1);
            var request = run.request(Mode.LEASE, view, run.full(1, view), lease.leaseId());
            if (run.commit(1, request) instanceof CommitResponse ok) {
                return run.committed(request, ok);
            }
            return run.failed(); // a lease-mode commit is never a version conflict
        } finally {
            run.releaseLease(lease.leaseId());
        }
    }
}
