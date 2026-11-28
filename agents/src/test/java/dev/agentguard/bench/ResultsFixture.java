package dev.agentguard.bench;

import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.Op;
import dev.agentguard.strategy.TaskResult;
import dev.agentguard.workload.Role;
import dev.agentguard.workload.TaskSpec;
import java.util.List;
import java.util.Map;

/** Hand-made {@link TaskResult}s for bench unit tests. Times in ms of wall clock. */
final class ResultsFixture {

    private ResultsFixture() {}

    static final long MS = 1_000_000;

    static TaskResult committed(TaskSpec task, List<Op> ops, long startMs, long endMs, int attempts, long recordVersion) {
        var request = CommitRequest.field(task.agentId(), task.agentId() + "/" + task.taskIndex(), 3, Map.of(), ops);
        var response = new CommitResponse(true, recordVersion, 3, Map.of(), false);
        return new TaskResult(task, true, attempts, attempts - 1, attempts, 0, 100, 50,
                startMs * MS, endMs * MS, 0, (endMs - startMs) * MS / 10, request, response);
    }

    static TaskResult failed(TaskSpec task, long startMs, long endMs) {
        return new TaskResult(task, false, 6, 6, 6, 0, 600, 300, startMs * MS, endMs * MS, 0, 0, null, null);
    }

    static TaskSpec billing(int task, long delta) {
        return new TaskSpec(1, "billing-1", Role.BILLING, task, "cust-1", 150, delta);
    }

    static TaskSpec notes(int task) {
        return new TaskSpec(4, "notes-4", Role.NOTES, task, "cust-1", 200, 0);
    }
}
