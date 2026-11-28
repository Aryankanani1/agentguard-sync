package dev.agentguard.llm;

import dev.agentguard.client.Json;
import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.workload.PromptBuilder;
import dev.agentguard.workload.Role;
import dev.agentguard.workload.SeedData;
import dev.agentguard.workload.TaskGenerator;
import dev.agentguard.workload.TaskSpec;
import dev.agentguard.workload.Views;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;

/**
 * FR-B10: measure the rebase-vs-full output token ratio on real calls, without a server. Each task
 * (roles round-robin, seeded) gets a full generation, then a forced conflict on the last field of
 * its read set, then two revisions of the same text: the whole revised text (what S5 stores) and
 * only the changed sentences (the cheapest revision). Ratio = Σ revision output / Σ full output.
 */
public final class Calibration {

    public record Result(int tasks, long fullOut, long rebaseOut, long editsOut, double rebaseRatio,
            double editsRatio, double spentUsd, boolean stoppedByBudget) {}

    private Calibration() {}

    public static Result run(LangChainLlm llm, Budget budget, long seed, int tasks, Path out) throws IOException {
        Files.createDirectories(out);
        var csv = new ArrayList<String>(List.of("task,role,changed_field,full_in,full_out,rebase_in,rebase_out,"
                + "edits_in,edits_out,full_latency_ms,rebase_latency_ms,edits_latency_ms"));
        var samples = new StringBuilder();
        long fullOut = 0;
        long rebaseOut = 0;
        long editsOut = 0;
        int done = 0;
        boolean stopped = false;
        for (int i = 0; i < tasks; i++) {
            TaskSpec task = TaskGenerator.task(seed, i % Role.values().length, i / Role.values().length, 1);
            RecordView view = view(SeedData.customer(seed, 1));
            String field = task.role().readSet().getLast();
            String before = Views.text(view, field);
            Object after = changed(field, view);
            String diff = field + ": " + before + " -> " + after;
            Completion full;
            Completion rebase;
            Completion edits;
            try {
                full = llm.complete(new CallKey(seed, task.agentId(), task.taskIndex(), 1),
                        PromptBuilder.prompt(task, view), task.outputTokens(), "");
                rebase = llm.rebase(new CallKey(seed, task.agentId(), task.taskIndex(), 2), full, diff, "");
                edits = llm.edits(full, diff);
            } catch (Budget.BudgetExceededException e) {
                stopped = true;
                break;
            }
            fullOut += full.outputTokens();
            rebaseOut += rebase.outputTokens();
            editsOut += edits.outputTokens();
            done++;
            csv.add(String.join(",", Integer.toString(i), task.role().wire(), field,
                    Integer.toString(full.inputTokens()), Integer.toString(full.outputTokens()),
                    Integer.toString(rebase.inputTokens()), Integer.toString(rebase.outputTokens()),
                    Integer.toString(edits.inputTokens()), Integer.toString(edits.outputTokens()),
                    String.format("%.0f", full.latencyMs()), String.format("%.0f", rebase.latencyMs()),
                    String.format("%.0f", edits.latencyMs())));
            if (i < 2) {
                samples.append("== task ").append(i).append(" (").append(task.agentId()).append("), conflict: ")
                        .append(diff).append("\n-- full\n").append(full.text()).append("\n-- rebase (whole text)\n")
                        .append(rebase.text()).append("\n-- edits only\n").append(edits.text()).append("\n\n");
            }
        }
        Files.write(out.resolve("calibration.csv"), csv, StandardCharsets.UTF_8);
        Files.writeString(out.resolve("samples.txt"), samples, StandardCharsets.UTF_8);
        return new Result(done, fullOut, rebaseOut, editsOut, fullOut == 0 ? Double.NaN : (double) rebaseOut / fullOut,
                fullOut == 0 ? Double.NaN : (double) editsOut / fullOut, budget.spentUsd(), stopped);
    }

    /** The seeded customer as a GET would return it (every scalar at version 1). */
    private static RecordView view(SeedData.Customer c) {
        var fields = new LinkedHashMap<String, FieldView>();
        c.fields().forEach((name, init) -> {
            if (init.kind() == Kind.SCALAR) {
                fields.put(name, new FieldView(Kind.SCALAR, Json.MAPPER.valueToTree(init.value()), null, 1, "system"));
            }
        });
        return new RecordView(c.id(), 1, 1, fields);
    }

    /** What another agent changed the field to. */
    private static Object changed(String field, RecordView view) {
        return switch (field) {
            case SeedData.BALANCE -> Views.number(view, field) + 2_500;
            case SeedData.LIFETIME_VALUE -> Views.number(view, field) + 20_000;
            case SeedData.TIER -> "platinum".equals(Views.text(view, field)) ? "bronze" : "platinum";
            case SeedData.PHONE -> "+1-555-0199".equals(Views.text(view, field)) ? "+1-555-0198" : "+1-555-0199";
            default -> Views.text(view, field) + " Hale"; // name, email
        };
    }
}
