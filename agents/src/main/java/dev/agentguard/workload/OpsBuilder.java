package dev.agentguard.workload;

import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.Completion;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * A task's commit: its read set and its ops, from the role, the generated output and the values
 * read (FR-A03). Each {@code set} expects the version it was read at; every appended item names
 * {@code agent/task}, so it is unique (invariant I2).
 */
public final class OpsBuilder {

    private OpsBuilder() {}

    /** The role's read set at the versions in {@code view}. */
    public static Map<String, Long> readSet(Role role, RecordView view) {
        var readSet = new LinkedHashMap<String, Long>();
        for (String field : role.readSet()) {
            readSet.put(field, Views.version(view, field));
        }
        return readSet;
    }

    public static List<Op> ops(TaskSpec task, RecordView view, Completion completion) {
        return switch (task.role()) {
            case EMAIL -> List.of(
                    set(view, SeedData.LAST_EMAIL_DRAFT, completion.text()),
                    Op.append(SeedData.NOTES, task.agentId() + "/" + task.taskIndex()
                            + ": email drafted (tier=" + Views.text(view, SeedData.TIER) + ")"));
            case BILLING -> List.of(
                    set(view, SeedData.BALANCE, Views.number(view, SeedData.BALANCE) + task.billingDelta()),
                    set(view, SeedData.LIFETIME_VALUE,
                            Views.number(view, SeedData.LIFETIME_VALUE) + Math.abs(task.billingDelta())));
            case TIER -> List.of(set(view, SeedData.TIER,
                    tierFor(Views.number(view, SeedData.BALANCE), Views.number(view, SeedData.LIFETIME_VALUE))));
            case ENRICHMENT -> List.of(
                    set(view, SeedData.EMAIL, newEmail(task, view)),
                    set(view, SeedData.PHONE, newPhone(task, view)));
            case NOTES -> List.of(Op.append(SeedData.NOTES, completion.text()));
        };
    }

    /**
     * Lifetime value (cents) below 10,000 → bronze, 25,000 → silver, 50,000 → gold, else platinum;
     * one level lower while the balance is negative.
     */
    public static String tierFor(long balanceCents, long lifetimeValueCents) {
        int level = lifetimeValueCents < 10_000 ? 0 : lifetimeValueCents < 25_000 ? 1 : lifetimeValueCents < 50_000 ? 2 : 3;
        if (balanceCents < 0 && level > 0) {
            level--;
        }
        return List.of("bronze", "silver", "gold", "platinum").get(level);
    }

    /** Enrichment's verified address: the name read, plus-tagged with the task. */
    static String newEmail(TaskSpec task, RecordView view) {
        return SeedData.slug(Views.text(view, SeedData.NAME)) + "+" + task.agentId() + "-" + task.taskIndex() + "@example.com";
    }

    /** Enrichment's verified phone: derived from the phone read and the task. */
    static String newPhone(TaskSpec task, RecordView view) {
        long h = Seeds.of(Views.text(view, SeedData.PHONE), task.agentId(), Integer.toString(task.taskIndex()));
        return SeedData.phone((int) Math.floorMod(h, 100L));
    }

    private static Op set(RecordView view, String field, Object value) {
        return Op.set(field, Views.version(view, field), value);
    }
}
