package dev.agentguard.strategy;

import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;

/**
 * S1 (FR-C02), the negative control: GET → full LLM → {@code unchecked} commit carrying the read
 * set only for stale accounting. Never retries; expected to break I1 and I3 under contention.
 */
public final class Lww implements Strategy {

    @Override
    public String name() {
        return "LWW";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        var run = new TaskRun(task, ctx);
        var view = run.read(1);
        var request = run.request(Mode.UNCHECKED, view, run.full(1, view), null);
        if (run.commit(1, request) instanceof CommitResponse ok) {
            return run.committed(request, ok);
        }
        return run.failed();
    }
}
