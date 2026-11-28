package dev.agentguard.workload;

import dev.agentguard.client.dto.RecordView;
import java.util.Locale;

/**
 * The prompt of a task and the simulated model's answer (FR-A03, FR-A07). The prompt lists exactly
 * the role's read set, one {@code "- field: value"} line each; the answer is a deterministic
 * template over those same values, so it changes when a value read changes and only then.
 */
public final class PromptBuilder {

    private PromptBuilder() {}

    public static String prompt(TaskSpec task, RecordView view) {
        var prompt = new StringBuilder()
                .append("You are the ").append(task.role().wire()).append(" agent ")
                .append(task.agentId()).append(", task ").append(task.taskIndex()).append(".\n")
                .append("Customer ").append(task.recordId()).append(":\n");
        for (String field : task.role().readSet()) {
            prompt.append("- ").append(field).append(": ").append(Views.text(view, field)).append('\n');
        }
        return prompt.append(task.role().instruction()).append('\n').toString();
    }

    /** What the simulated model writes; {@code SimulatedLlm} pads it to the task's token count. */
    public static String answer(TaskSpec task, RecordView view) {
        String id = task.agentId() + "/" + task.taskIndex();
        return switch (task.role()) {
            case EMAIL -> "Dear " + Views.text(view, SeedData.NAME) + ", as a " + Views.text(view, SeedData.TIER)
                    + " member your balance is " + money(Views.number(view, SeedData.BALANCE))
                    + ". Thank you for staying with us. (" + id + ")";
            case BILLING -> "Billing " + id + ": tier " + Views.text(view, SeedData.TIER) + ", balance "
                    + money(Views.number(view, SeedData.BALANCE)) + ", lifetime value "
                    + money(Views.number(view, SeedData.LIFETIME_VALUE)) + "; adjust by " + money(task.billingDelta()) + ".";
            case TIER -> {
                long balance = Views.number(view, SeedData.BALANCE);
                long lifetime = Views.number(view, SeedData.LIFETIME_VALUE);
                yield "Tier review " + id + ": balance " + money(balance) + ", lifetime value " + money(lifetime)
                        + " -> " + OpsBuilder.tierFor(balance, lifetime) + ".";
            }
            case ENRICHMENT -> "Contact check " + id + " for " + Views.text(view, SeedData.NAME) + ": email "
                    + Views.text(view, SeedData.EMAIL) + " -> " + OpsBuilder.newEmail(task, view) + "; phone "
                    + Views.text(view, SeedData.PHONE) + " -> " + OpsBuilder.newPhone(task, view) + ".";
            case NOTES -> "Note " + id + " for " + Views.text(view, SeedData.NAME) + ": follow-up call scheduled.";
        };
    }

    /** Cents as {@code [-]units.cc}. */
    static String money(long cents) {
        return (cents < 0 ? "-" : "") + Math.abs(cents) / 100 + "." + String.format(Locale.ROOT, "%02d", Math.abs(cents) % 100);
    }
}
