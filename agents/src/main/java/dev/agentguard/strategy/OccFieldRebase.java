package dev.agentguard.strategy;

import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.Completion;
import dev.agentguard.workload.TaskSpec;
import dev.agentguard.workload.Views;
import java.io.IOException;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.StringJoiner;

/**
 * S5 (FR-C06): {@code field} mode; on 409 a rebase LLM call from the 409 body alone (FR-S08): no
 * GET, no full regeneration. The listed fields get their current values and versions in the local
 * view; unlisted fields did not change (the server checked them all), so the read set is current
 * again. A 409 with {@code *} or {@code @incarnation}, or an entry without a value, has nothing to
 * rebase on: that attempt re-reads and regenerates, like S4 (ADR-021).
 */
public final class OccFieldRebase implements Strategy {

    @Override
    public String name() {
        return "OCC_FIELD_REBASE";
    }

    @Override
    public TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException {
        var run = new TaskRun(task, ctx);
        RecordView view = run.read(1);
        Completion completion = run.full(1, view);
        for (int attempt = 1; ; attempt++) {
            var request = run.request(Mode.FIELD, view, completion, null);
            var outcome = run.commit(attempt, request);
            if (outcome instanceof CommitResponse ok) {
                return run.committed(request, ok);
            }
            if (attempt == ctx.retry().maxAttempts()) {
                return run.failed();
            }
            var conflict = (ConflictResponse) outcome;
            if (canRebase(conflict.conflicts())) {
                run.beforeRetry(attempt + 1, "rebase");
                RecordView rebased = apply(view, conflict);
                completion = run.rebase(attempt + 1, completion, rebased, diff(view, conflict.conflicts()));
                view = rebased;
            } else {
                run.beforeRetry(attempt + 1, "regenerate");
                view = run.read(attempt + 1);
                completion = run.full(attempt + 1, view);
            }
        }
    }

    static boolean canRebase(List<ConflictEntry> conflicts) {
        return conflicts.stream().noneMatch(e -> e.field().equals(ConflictEntry.WHOLE_RECORD)
                || e.field().equals(ConflictEntry.INCARNATION) || e.currentValue() == null);
    }

    /** The local view with every listed field at its current value and version. */
    static RecordView apply(RecordView view, ConflictResponse conflict) {
        var fields = new LinkedHashMap<>(view.fields());
        for (ConflictEntry e : conflict.conflicts()) {
            FieldView old = fields.get(e.field());
            Kind kind = old != null ? old.kind() : Kind.SCALAR;
            fields.put(e.field(), new FieldView(kind, e.currentValue(), old != null ? old.length() : null,
                    e.currentVersion(), e.updatedBy()));
        }
        return new RecordView(view.id(), conflict.recordVersion(), conflict.incarnation(), fields);
    }

    /** One {@code "field: old -> new"} line per changed field: the rebase prompt's diff. */
    static String diff(RecordView before, List<ConflictEntry> conflicts) {
        var diff = new StringJoiner("\n");
        for (ConflictEntry e : conflicts) {
            String old = before.fields().containsKey(e.field()) ? Views.text(before, e.field()) : "(absent)";
            String now = e.currentValue().isString() ? e.currentValue().stringValue() : e.currentValue().toString();
            diff.add(e.field() + ": " + old + " -> " + now);
        }
        return diff.toString();
    }
}
