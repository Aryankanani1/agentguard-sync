package dev.agentguard.bench;

import dev.agentguard.client.dto.Op;
import dev.agentguard.strategy.TaskResult;
import dev.agentguard.workload.SeedData;
import java.util.ArrayList;
import java.util.List;

/**
 * Every op of every committed task, from the 200 responses (FR-A08): the input of I1, I2 and I4.
 * {@code delta} is set for billing's ops (balance: the delta, lifetime value: |delta|).
 */
public record Ledger(List<Entry> entries) {

    public record Entry(String recordId, String field, String op, Long delta, String value,
            String agentId, String taskId, long recordVersion, long endNs) {}

    public static Ledger of(List<TaskResult> results) {
        var entries = new ArrayList<Entry>();
        for (TaskResult r : results) {
            if (!r.committed()) {
                continue;
            }
            for (Op op : r.request().ops()) {
                long d = r.task().billingDelta();
                Long delta = switch (op.field()) {
                    case SeedData.BALANCE -> d;
                    case SeedData.LIFETIME_VALUE -> Math.abs(d);
                    default -> null;
                };
                String value = switch (op) {
                    case Op.SetOp set -> String.valueOf(set.value());
                    case Op.AppendOp append -> append.value();
                };
                entries.add(new Entry(r.task().recordId(), op.field(), op instanceof Op.SetOp ? "set" : "append",
                        delta, value, r.task().agentId(), r.request().taskId(), r.response().recordVersion(), r.endNs()));
            }
        }
        return new Ledger(List.copyOf(entries));
    }
}
