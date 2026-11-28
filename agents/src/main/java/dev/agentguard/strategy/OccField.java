package dev.agentguard.strategy;

import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;

/** S4 (FR-C05): {@code field} mode with the read set; on 409 jitter, re-read and regenerate in full. Isolates per-field versioning. */
public final class OccField implements Strategy {

    @Override
    public String name() {
        return "OCC_FIELD";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        return new TaskRun(task, ctx).regenerateUntilCommitted(Mode.FIELD);
    }
}
