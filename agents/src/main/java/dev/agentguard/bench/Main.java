package dev.agentguard.bench;

import java.io.IOException;
import java.io.PrintStream;
import java.util.List;

/** Benchmark CLI: {@code run} (one run, T2.5). The {@code matrix} command arrives in T3.1. */
public final class Main {

    static final String USAGE = """
            Usage: java -jar agentguard-agents.jar run --strategy NAME [flags]
                   java -jar agentguard-agents.jar run --help     (all flags and defaults)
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
}
