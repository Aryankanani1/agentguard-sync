package dev.agentguard.bench;

import dev.agentguard.llm.LlmMode;
import dev.agentguard.llm.TokenModel;
import dev.agentguard.strategy.Strategy;
import java.io.IOException;
import java.io.PrintStream;
import java.net.URI;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * The benchmark matrix (DESIGN.md §13, FR-B04): for every (seed, agents, records), S0 first — the
 * ratios of S1–S5 divide by its row — then S1–S5. Each run resets the server and reseeds.
 */
public final class Matrix {

    public record Preset(String name, List<Integer> agents, List<Integer> records, List<Long> seeds,
            int tasksPerAgent, double timeScale) {}

    static final Preset QUICK = new Preset("quick", List.of(2, 8), List.of(1), List.of(1L), 8, 0.05);
    static final Preset FULL = new Preset("full", List.of(2, 4, 8, 16), List.of(1, 4), List.of(1L, 2L, 3L), 8, 0.05);

    private Matrix() {}

    static Preset preset(String name) {
        return switch (name) {
            case "quick" -> QUICK;
            case "full" -> FULL;
            default -> throw new IllegalArgumentException("--preset must be quick or full, got " + name);
        };
    }

    static List<RunConfig> plan(Preset p, URI url, Path out) {
        var runs = new ArrayList<RunConfig>();
        for (long seed : p.seeds()) {
            for (int agents : p.agents()) {
                for (int records : p.records()) {
                    for (String strategy : Strategy.NAMES) {
                        runs.add(new RunConfig(strategy, agents, records, p.tasksPerAgent(), seed, p.timeScale(),
                                TokenModel.DEFAULT, LlmMode.SIMULATED, url, out, 0, RunConfig.RealLlm.DEFAULT));
                    }
                }
            }
        }
        return runs;
    }

    /** Runs the plan in order, then writes {@code metadata.json} for the whole matrix. */
    static void run(Preset p, URI url, Path out, PrintStream console) throws IOException, InterruptedException {
        List<RunConfig> runs = plan(p, url, out);
        long t0 = System.nanoTime();
        var runIds = new ArrayList<String>();
        for (int i = 0; i < runs.size(); i++) {
            console.printf("[%d/%d] ", i + 1, runs.size());
            runIds.add(Runner.run(runs.get(i), console).runId());
        }
        var about = new LinkedHashMap<String, Object>();
        about.put("preset", p);
        about.put("runs", runIds.size());
        about.put("model", TokenModel.DEFAULT);
        about.put("llm", LlmMode.SIMULATED.flag());
        about.put("url", url.toString());
        about.put("run_ids", runIds);
        Metadata.write(out.resolve("metadata.json"), Map.of("matrix", about));
        console.printf("matrix %s: %d runs in %.1f s%n", p.name(), runIds.size(), (System.nanoTime() - t0) / 1e9);
    }
}
