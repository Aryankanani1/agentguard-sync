package dev.agentguard.strategy;

import dev.agentguard.client.dto.Mode;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;

/** S3 (FR-C04): {@code record} mode; on 409 jitter, re-read and regenerate in full (like Kubernetes {@code resourceVersion}). */
public final class OccRecord implements Strategy {

    @Override
    public String name() {
        return "OCC_RECORD";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        return new TaskRun(task, ctx).regenerateUntilCommitted(Mode.RECORD);
    }
}
