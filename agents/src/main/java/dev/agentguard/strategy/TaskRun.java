package dev.agentguard.strategy;

import dev.agentguard.client.ApiException;
import dev.agentguard.client.dto.CommitOutcome;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.LeaseOutcome;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.CallKey;
import dev.agentguard.llm.Completion;
import dev.agentguard.workload.OpsBuilder;
import dev.agentguard.workload.PromptBuilder;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;
import java.time.Duration;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * One task in progress: the steps every strategy is built from (GET, LLM call, commit, retry
 * pause), each timed, counted and written to the event log. Used by one virtual thread only.
 */
final class TaskRun {

    private final TaskSpec task;
    private final TaskContext ctx;
    private final long startNs = System.nanoTime();
    private int attempts;
    private int conflicts;
    private int fullCalls;
    private int rebaseCalls;
    private long inputTokens;
    private long outputTokens;
    private long leaseWaitNs;
    private long httpNs;

    TaskRun(TaskSpec task, TaskContext ctx) {
        this.task = task;
        this.ctx = ctx;
        emit(0, "task_start", data("record", task.recordId(), "role", task.role().wire(),
                "output_tokens", task.outputTokens(), "billing_delta", task.billingDelta()));
    }

    RecordView read(int attempt) throws IOException, InterruptedException {
        long t0 = System.nanoTime();
        RecordView view = ctx.api().get(task.recordId(), task.role().fieldsToFetch(), null);
        long rtt = http(t0);
        emit(attempt, "get", data("record_version", view.recordVersion(), "incarnation", view.incarnation(), "rtt_ms", ms(rtt)));
        return view;
    }

    Completion full(int attempt, RecordView view) throws InterruptedException {
        Completion c = ctx.llm().complete(key(attempt), PromptBuilder.prompt(task, view), task.outputTokens(),
                PromptBuilder.answer(task, view));
        fullCalls++;
        return counted(attempt, "full", c);
    }

    Completion rebase(int attempt, Completion previous, RecordView view, String diff) throws InterruptedException {
        Completion c = ctx.llm().rebase(key(attempt), previous, diff, PromptBuilder.answer(task, view));
        rebaseCalls++;
        return counted(attempt, "rebase", c);
    }

    CommitRequest request(Mode mode, RecordView view, Completion completion, String leaseId) {
        String taskId = task.agentId() + "/" + task.taskIndex();
        var readSet = OpsBuilder.readSet(task.role(), view);
        var ops = OpsBuilder.ops(task, view, completion);
        return switch (mode) {
            case UNCHECKED -> CommitRequest.unchecked(task.agentId(), taskId, view.incarnation(), readSet, ops);
            case RECORD -> CommitRequest.record(task.agentId(), taskId, view.incarnation(), view.recordVersion(), readSet, ops);
            case FIELD -> CommitRequest.field(task.agentId(), taskId, view.incarnation(), readSet, ops);
            case LEASE -> CommitRequest.lease(task.agentId(), taskId, view.incarnation(), leaseId, readSet, ops);
        };
    }

    CommitOutcome commit(int attempt, CommitRequest request) throws IOException, InterruptedException {
        attempts = attempt;
        long t0 = System.nanoTime();
        CommitOutcome outcome = ctx.api().commit(task.recordId(), request);
        long rtt = http(t0);
        switch (outcome) {
            case CommitResponse ok -> emit(attempt, "commit", data("mode", request.mode().wire(), "outcome", "committed",
                    "record_version", ok.recordVersion(), "stale", ok.stale(), "rtt_ms", ms(rtt)));
            case ConflictResponse conflict -> {
                conflicts++;
                emit(attempt, "commit", data("mode", request.mode().wire(), "outcome", "conflict",
                        "record_version", conflict.recordVersion(),
                        "conflicts", conflict.conflicts().stream().map(ConflictEntry::field).toList(), "rtt_ms", ms(rtt)));
            }
        }
        return outcome;
    }

    /** The OCC pause before {@code attempt}: seeded jitter, scaled (FR-C07). */
    void beforeRetry(int attempt, String next) throws InterruptedException {
        double jitter = ctx.retry().jitterMs(ctx.seed(), task, attempt);
        emit(attempt, "retry", data("next", next, "jitter_ms", jitter));
        sleepSimulated(jitter);
    }

    /** S0, S3, S4 (and S5 when it can't rebase): GET + full generation for every attempt. */
    TaskResult regenerateUntilCommitted(Mode mode) throws IOException, InterruptedException {
        for (int attempt = 1; ; attempt++) {
            RecordView view = read(attempt);
            CommitRequest request = request(mode, view, full(attempt, view), null);
            if (commit(attempt, request) instanceof CommitResponse ok) {
                return committed(request, ok);
            }
            if (attempt == ctx.retry().maxAttempts()) {
                return failed();
            }
            beforeRetry(attempt + 1, "regenerate");
        }
    }

    LeaseOutcome acquireLease(long ttlMs) throws IOException, InterruptedException {
        long t0 = System.nanoTime();
        LeaseOutcome outcome = ctx.api().acquireLease(task.recordId(), task.agentId(), ttlMs);
        http(t0);
        return outcome;
    }

    void leaseGranted(long waitNs, int polls, String leaseId) {
        leaseWaitNs += waitNs;
        emit(1, "lease_wait", data("lease_id", leaseId, "polls", polls, "wait_ms", ms(waitNs)));
    }

    /** Never throws for a server or network error: an unreleased lease expires by its TTL. */
    void releaseLease(String leaseId) throws InterruptedException {
        long t0 = System.nanoTime();
        try {
            boolean released = ctx.api().releaseLease(task.recordId(), leaseId);
            emit(attempts, "lease_release", data("lease_id", leaseId, "released", released));
        } catch (IOException | ApiException e) {
            emit(attempts, "lease_release", data("lease_id", leaseId, "released", false, "error", e.toString()));
        } finally {
            http(t0);
        }
    }

    void gateAcquired(long waitNs) {
        emit(0, "serial_gate", data("wait_ms", ms(waitNs)));
    }

    void sleepSimulated(double simulatedMs) throws InterruptedException {
        long nanos = Math.round(simulatedMs * ctx.timeScale() * 1_000_000);
        if (nanos > 0) {
            Thread.sleep(Duration.ofNanos(nanos));
        }
    }

    TaskResult committed(CommitRequest request, CommitResponse response) {
        return end(true, request, response);
    }

    TaskResult failed() {
        return end(false, null, null);
    }

    private TaskResult end(boolean committed, CommitRequest request, CommitResponse response) {
        long endNs = System.nanoTime();
        emit(attempts, "task_end", data("status", committed ? "committed" : "failed", "attempts", attempts,
                "conflicts", conflicts, "input_tokens", inputTokens, "output_tokens", outputTokens));
        return new TaskResult(task, committed, attempts, conflicts, fullCalls, rebaseCalls, inputTokens, outputTokens,
                startNs, endNs, leaseWaitNs, httpNs, request, response);
    }

    private Completion counted(int attempt, String kind, Completion c) {
        inputTokens += c.inputTokens();
        outputTokens += c.outputTokens();
        emit(attempt, "llm", data("kind", kind, "input_tokens", c.inputTokens(), "output_tokens", c.outputTokens(),
                "latency_ms", c.latencyMs()));
        return c;
    }

    private CallKey key(int attempt) {
        return new CallKey(ctx.seed(), task.agentId(), task.taskIndex(), attempt);
    }

    private long http(long t0) {
        long rtt = System.nanoTime() - t0;
        httpNs += rtt;
        return rtt;
    }

    private void emit(int attempt, String type, Map<String, Object> data) {
        double tMs = (System.nanoTime() - ctx.runStartNs()) / 1e6;
        ctx.events().emit(new Event(tMs, task.agentId(), task.taskIndex(), attempt, type, data));
    }

    private static double ms(long nanos) {
        return nanos / 1e6;
    }

    private static Map<String, Object> data(Object... keysAndValues) {
        var map = new LinkedHashMap<String, Object>();
        for (int i = 0; i < keysAndValues.length; i += 2) {
            map.put((String) keysAndValues[i], keysAndValues[i + 1]);
        }
        return map;
    }
}
