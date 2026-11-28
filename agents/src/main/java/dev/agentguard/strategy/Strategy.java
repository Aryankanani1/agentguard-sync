package dev.agentguard.strategy;

import dev.agentguard.workload.TaskSpec;
import java.io.IOException;
import java.util.List;

/**
 * A coordination strategy (DESIGN.md §10). One instance serves every agent of a run, so
 * implementations are thread-safe. An unexpected server answer ({@code ApiException}) ends the
 * task with that exception; 409s and 423s are part of the strategy.
 */
public sealed interface Strategy permits Serial, Lww, Lease, OccRecord, OccField, OccFieldRebase {

    /** In S0–S5 order. */
    List<String> NAMES = List.of("SERIAL", "LWW", "LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE");

    /** {@code --strategy} name, e.g. {@code OCC_FIELD_REBASE}. */
    String name();

    /** {@code S0} … {@code S5}. */
    default String id() {
        return "S" + NAMES.indexOf(name());
    }

    TaskResult run(TaskSpec task, TaskContext ctx) throws IOException, InterruptedException;

    /** A new instance per run (S0's gate must not be shared between runs). */
    static Strategy create(String name) {
        return switch (name) {
            case "SERIAL" -> new Serial();
            case "LWW" -> new Lww();
            case "LEASE" -> new Lease();
            case "OCC_RECORD" -> new OccRecord();
            case "OCC_FIELD" -> new OccField();
            case "OCC_FIELD_REBASE" -> new OccFieldRebase();
            default -> throw new IllegalArgumentException("--strategy must be one of " + NAMES + ", got " + name);
        };
    }
}
