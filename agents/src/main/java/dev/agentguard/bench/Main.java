package dev.agentguard.bench;

import dev.agentguard.client.ApiClient;
import dev.agentguard.client.Json;
import dev.agentguard.llm.Budget;
import dev.agentguard.llm.Calibration;
import dev.agentguard.llm.LangChainLlm;
import java.io.IOException;
import java.io.PrintStream;
import java.net.URI;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Benchmark CLI: {@code run} (one run, T2.5), {@code matrix} (a preset, T3.1), {@code calibrate} (real LLM, T2.7). */
public final class Main {

    static final String USAGE = """
            Usage: java -jar agentguard-agents.jar run --strategy NAME [flags]
                   java -jar agentguard-agents.jar run --help     (all flags and defaults)
                   java -jar agentguard-agents.jar matrix --preset quick|full [--url URL] [--out DIR]
                   java -jar agentguard-agents.jar calibrate [flags]   (real LLM; calibrate --help)
            """;

    static final String CALIBRATE_HELP = """
            Usage: java -jar agentguard-agents.jar calibrate [flags]

            Real LLM (FR-B10): per task a full generation, a forced conflict on one read field, then
            the whole revised text and the changed sentences only; prints the output-token ratios.
            Needs ANTHROPIC_API_KEY in the environment (bench/calibrate.sh loads .env). No server.

              --tasks               tasks, roles round-robin (default: 20)
              --seed                seed of the tasks and customer (default: 1)
              --llm-model           model id (default: claude-haiku-4-5-20251001)
              --budget-usd          spend cap; a call that could exceed it is refused (default: 2.00)
              --price-in-per-mtok   USD per million input tokens, illustrative (default: 1.00)
              --price-out-per-mtok  USD per million output tokens, illustrative (default: 5.00)
              --out                 output dir (default: results/calibration)
            """;

    static final String MATRIX_HELP = """
            Usage: java -jar agentguard-agents.jar matrix --preset quick|full [flags]

              --preset  quick: S0-S5 x agents {2, 8} x records {1} x seed {1} = 12 runs (required)
                        full:  S0-S5 x agents {2, 4, 8, 16} x records {1, 4} x seeds {1, 2, 3} = 144 runs
                        both: 8 tasks per agent, time scale 0.05, default token model
              --url     server base URL; every run resets it (default: http://127.0.0.1:8080)
              --out     output dir (default: results/quick for quick, results for full)
            """;

    private Main() {}

    public static void main(String[] args) {
        System.exit(run(List.of(args), System.out, System.err));
    }

    /** Exit code: 0 done, 1 the run failed, 2 bad usage. */
    static int run(List<String> args, PrintStream out, PrintStream err) {
        if (args.isEmpty() || args.getFirst().equals("--help") || args.getFirst().equals("-h")) {
            (args.isEmpty() ? err : out).print(USAGE);
            return args.isEmpty() ? 2 : 0;
        }
        if (args.getFirst().equals("matrix")) {
            return matrix(args.subList(1, args.size()), out, err);
        }
        if (args.getFirst().equals("calibrate")) {
            return calibrate(args.subList(1, args.size()), out, err);
        }
        if (!args.getFirst().equals("run")) {
            err.print("unknown command " + args.getFirst() + "\n" + USAGE);
            return 2;
        }
        List<String> flags = args.subList(1, args.size());
        if (flags.contains("--help") || flags.contains("-h")) {
            out.print(RunConfig.help());
            return 0;
        }
        RunConfig cfg;
        try {
            cfg = RunConfig.parse(flags);
        } catch (IllegalArgumentException e) {
            err.println("error: " + e.getMessage());
            return 2;
        }
        try {
            Runner.run(cfg, out);
            return 0;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            err.println("run interrupted");
            return 1;
        } catch (IOException | RuntimeException e) {
            err.println("run failed: " + e);
            return 1;
        }
    }

    private static int calibrate(List<String> flags, PrintStream out, PrintStream err) {
        if (flags.contains("--help") || flags.contains("-h")) {
            out.print(CALIBRATE_HELP);
            return 0;
        }
        var v = new HashMap<>(Map.of("--tasks", "20", "--seed", "1", "--llm-model", "claude-haiku-4-5-20251001",
                "--budget-usd", "2.00", "--price-in-per-mtok", "1.00", "--price-out-per-mtok", "5.00",
                "--out", "results/calibration"));
        Budget budget;
        int tasks;
        long seed;
        try {
            if (flags.size() % 2 != 0) {
                throw new IllegalArgumentException("every flag needs a value (see calibrate --help)");
            }
            for (int i = 0; i < flags.size(); i += 2) {
                if (!v.containsKey(flags.get(i))) {
                    throw new IllegalArgumentException("unknown flag " + flags.get(i) + " (see calibrate --help)");
                }
                v.put(flags.get(i), flags.get(i + 1));
            }
            tasks = Integer.parseInt(v.get("--tasks"));
            seed = Long.parseLong(v.get("--seed"));
            if (tasks < 1) {
                throw new IllegalArgumentException("--tasks must be >= 1");
            }
            budget = new Budget(Double.parseDouble(v.get("--budget-usd")), Double.parseDouble(v.get("--price-in-per-mtok")),
                    Double.parseDouble(v.get("--price-out-per-mtok")));
        } catch (IllegalArgumentException e) { // NumberFormatException is one
            err.println("error: " + e.getMessage());
            return 2;
        }
        try {
            var llm = LangChainLlm.anthropicFromEnvironment(System.getenv(), v.get("--llm-model"), budget);
            Path dir = Path.of(v.get("--out"));
            out.printf("calibrate: model=%s langchain4j=%s tasks=%d seed=%d budget=$%.2f prices=$%s/$%s per MTok (illustrative)%n",
                    v.get("--llm-model"), langchain4jVersion(), tasks, seed, budget.capUsd(), v.get("--price-in-per-mtok"),
                    v.get("--price-out-per-mtok"));
            Calibration.Result r = Calibration.run(llm, budget, seed, tasks, dir);
            out.printf("calibrate: tasks=%d full_out=%d rebase_out=%d edits_out=%d rebase_ratio=%.3f edits_ratio=%.3f "
                            + "spent_usd=%.4f stopped_by_budget=%s%n",
                    r.tasks(), r.fullOut(), r.rebaseOut(), r.editsOut(), r.rebaseRatio(), r.editsRatio(), r.spentUsd(),
                    r.stoppedByBudget());
            var summary = new LinkedHashMap<String, Object>();
            summary.put("model", v.get("--llm-model"));
            summary.put("langchain4j", langchain4jVersion());
            summary.put("seed", seed);
            summary.put("prices_usd_per_mtok_illustrative", Map.of("input", v.get("--price-in-per-mtok"),
                    "output", v.get("--price-out-per-mtok")));
            summary.put("budget_usd", budget.capUsd());
            summary.put("result", r);
            Files.writeString(dir.resolve("summary.json"),
                    Json.MAPPER.writerWithDefaultPrettyPrinter().writeValueAsString(summary) + "\n");
            out.println("wrote " + dir.resolve("calibration.csv") + ", samples.txt, summary.json");
            return 0;
        } catch (IOException | RuntimeException e) {
            err.println("calibrate failed: " + e.getMessage());
            return 1;
        }
    }

    /** The LangChain4j version inside the jar (its Maven metadata), or "unknown" outside one. */
    private static String langchain4jVersion() {
        try (var in = Main.class.getResourceAsStream("/META-INF/maven/dev.langchain4j/langchain4j-core/pom.properties")) {
            if (in == null) {
                return "unknown";
            }
            var props = new java.util.Properties();
            props.load(in);
            return props.getProperty("version", "unknown");
        } catch (IOException e) {
            return "unknown";
        }
    }

    private static int matrix(List<String> flags, PrintStream out, PrintStream err) {
        if (flags.contains("--help") || flags.contains("-h")) {
            out.print(MATRIX_HELP);
            return 0;
        }
        Matrix.Preset preset;
        URI url = ApiClient.DEFAULT_BASE;
        Path dir = null;
        try {
            var values = new HashMap<String, String>();
            for (int i = 0; i + 1 < flags.size(); i += 2) {
                values.put(flags.get(i), flags.get(i + 1));
            }
            if (flags.size() % 2 != 0 || !List.of("--preset", "--url", "--out").containsAll(values.keySet())) {
                throw new IllegalArgumentException("flags are --preset, --url, --out, each with a value");
            }
            preset = Matrix.preset(String.valueOf(values.get("--preset")));
            if (values.containsKey("--url")) {
                url = URI.create(values.get("--url"));
            }
            dir = Path.of(values.getOrDefault("--out", preset.name().equals("quick") ? "results/quick" : "results"));
        } catch (IllegalArgumentException e) {
            err.println("error: " + e.getMessage());
            return 2;
        }
        try {
            Matrix.run(preset, url, dir, out);
            return 0;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            err.println("matrix interrupted");
            return 1;
        } catch (IOException | RuntimeException e) {
            err.println("matrix failed: " + e);
            return 1;
        }
    }
}
