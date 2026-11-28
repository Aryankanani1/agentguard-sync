package dev.agentguard.bench;

import dev.agentguard.client.ApiClient;
import java.io.IOException;
import java.io.PrintStream;
import java.net.URI;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.List;

/** Benchmark CLI: {@code run} (one run, T2.5) and {@code matrix} (a preset, T3.1). */
public final class Main {

    static final String USAGE = """
            Usage: java -jar agentguard-agents.jar run --strategy NAME [flags]
                   java -jar agentguard-agents.jar run --help     (all flags and defaults)
                   java -jar agentguard-agents.jar matrix --preset quick|full [--url URL] [--out DIR]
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
