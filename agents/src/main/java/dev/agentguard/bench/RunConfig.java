package dev.agentguard.bench;

import dev.agentguard.llm.LlmMode;
import dev.agentguard.llm.TokenModel;
import dev.agentguard.strategy.Strategy;
import java.net.URI;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** The flags of {@code run} (FR-B01): {@code --name value} or {@code --name=value}. */
public record RunConfig(
        String strategy, int agents, int records, int tasksPerAgent, long seed, double timeScale,
        TokenModel model, LlmMode llm, URI url, Path out, int clientCacheSize, RealLlm real) {

    /** `--llm real` (FR-A06, T2.7): provider, model, spend cap and illustrative prices (NFR-COST-02/03). */
    public record RealLlm(String provider, String model, double budgetUsd, double priceInPerMTok, double priceOutPerMTok) {
        public static final RealLlm DEFAULT = new RealLlm("anthropic", "claude-haiku-4-5-20251001", 2.00, 1.00, 5.00);
    }

    private record Flag(String defaultValue, String help) {}

    private static final Map<String, Flag> FLAGS = new LinkedHashMap<>();

    static {
        FLAGS.put("--strategy", new Flag(null, String.join("|", Strategy.NAMES)));
        FLAGS.put("--agents", new Flag("4", "agents, one virtual thread each; roles round-robin"));
        FLAGS.put("--records", new Flag("1", "shared customer records"));
        FLAGS.put("--tasks-per-agent", new Flag("8", "tasks each agent runs, one after another"));
        FLAGS.put("--seed", new Flag("1", "seed of every random draw"));
        FLAGS.put("--time-scale", new Flag("0.05", "wall time = simulated time x this (> 0)"));
        FLAGS.put("--ttft-min-ms", new Flag("300", "simulated time to first token, lower bound"));
        FLAGS.put("--ttft-max-ms", new Flag("800", "simulated time to first token, upper bound"));
        FLAGS.put("--tps-min", new Flag("40", "simulated output tokens per second, lower bound"));
        FLAGS.put("--tps-max", new Flag("80", "simulated output tokens per second, upper bound"));
        FLAGS.put("--rebase-ratio", new Flag("0.3", "rebase output tokens / previous output (an assumption)"));
        FLAGS.put("--llm", new Flag("simulated", "simulated|real (real is not built: FR-A06)"));
        FLAGS.put("--url", new Flag("http://127.0.0.1:8080", "server base URL; the run resets it"));
        FLAGS.put("--out", new Flag("results", "output dir: runs.csv, events/<run-id>.jsonl, metadata.json"));
        FLAGS.put("--client-cache-size", new Flag("0", "GET cache entries, revalidated by ETag (0 = off, FR-A09)"));
        FLAGS.put("--llm-provider", new Flag("anthropic", "--llm real: provider (only anthropic is built)"));
        FLAGS.put("--llm-model", new Flag("claude-haiku-4-5-20251001", "--llm real: model id"));
        FLAGS.put("--budget-usd", new Flag("2.00", "--llm real: spend cap; calls that could exceed it are refused"));
        FLAGS.put("--price-in-per-mtok", new Flag("1.00", "--llm real: USD per million input tokens (illustrative)"));
        FLAGS.put("--price-out-per-mtok", new Flag("5.00", "--llm real: USD per million output tokens (illustrative)"));
    }

    public static RunConfig parse(List<String> args) {
        var values = new HashMap<String, String>();
        for (int i = 0; i < args.size(); i++) {
            String arg = args.get(i);
            String name = arg.contains("=") ? arg.substring(0, arg.indexOf('=')) : arg;
            if (!FLAGS.containsKey(name)) {
                throw new IllegalArgumentException("unknown flag " + arg + " (see --help)");
            }
            if (arg.contains("=")) {
                values.put(name, arg.substring(arg.indexOf('=') + 1));
            } else if (i + 1 < args.size()) {
                values.put(name, args.get(++i));
            } else {
                throw new IllegalArgumentException(name + " needs a value");
            }
        }
        FLAGS.forEach((name, flag) -> {
            if (flag.defaultValue() != null) {
                values.putIfAbsent(name, flag.defaultValue());
            }
        });
        String strategy = values.get("--strategy");
        if (strategy == null || !Strategy.NAMES.contains(strategy)) {
            throw new IllegalArgumentException("--strategy must be one of " + Strategy.NAMES + ", got " + strategy);
        }
        double timeScale = number(values, "--time-scale");
        if (!(timeScale > 0)) {
            throw new IllegalArgumentException("--time-scale must be > 0, got " + timeScale);
        }
        var model = new TokenModel(number(values, "--ttft-min-ms"), number(values, "--ttft-max-ms"),
                number(values, "--tps-min"), number(values, "--tps-max"), number(values, "--rebase-ratio"),
                TokenModel.DEFAULT.rebaseInstructionTokens());
        LlmMode llm = LlmMode.fromFlag(values.get("--llm"));
        var real = new RealLlm(values.get("--llm-provider"), values.get("--llm-model"), number(values, "--budget-usd"),
                number(values, "--price-in-per-mtok"), number(values, "--price-out-per-mtok"));
        if (llm == LlmMode.REAL) {
            if (timeScale != 1.0) {
                throw new IllegalArgumentException("--llm real runs in real time: use --time-scale 1");
            }
            if (!real.provider().equals("anthropic")) {
                throw new IllegalArgumentException("--llm-provider: only anthropic is built, got " + real.provider());
            }
            new dev.agentguard.llm.Budget(real.budgetUsd(), real.priceInPerMTok(), real.priceOutPerMTok()); // validates
        }
        return new RunConfig(strategy, positive(values, "--agents"), positive(values, "--records"),
                positive(values, "--tasks-per-agent"), Long.parseLong(values.get("--seed")), timeScale, model,
                llm, URI.create(values.get("--url")), Path.of(values.get("--out")),
                nonNegative(values, "--client-cache-size"), real);
    }

    public static String help() {
        var help = new StringBuilder("Usage: java -jar agentguard-agents.jar run --strategy NAME [flags]\n\n");
        FLAGS.forEach((name, flag) -> help.append(String.format("  %-18s %s %s%n", name, flag.help(),
                flag.defaultValue() == null ? "(required)" : "(default: " + flag.defaultValue() + ")")));
        return help.toString();
    }

    /** The config as written to metadata.json and echoed at the start of a run. */
    public Map<String, Object> describe() {
        var map = new LinkedHashMap<String, Object>();
        map.put("strategy", strategy);
        map.put("agents", agents);
        map.put("records", records);
        map.put("tasks_per_agent", tasksPerAgent);
        map.put("seed", seed);
        map.put("time_scale", timeScale);
        map.put("model", model);
        map.put("llm", llm.flag());
        map.put("url", url.toString());
        map.put("out", out.toString());
        map.put("client_cache_size", clientCacheSize);
        if (llm == LlmMode.REAL) {
            map.put("real_llm", real);
        }
        return map;
    }

    private static double number(Map<String, String> values, String name) {
        try {
            return Double.parseDouble(values.get(name));
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException(name + " must be a number, got " + values.get(name));
        }
    }

    private static int nonNegative(Map<String, String> values, String name) {
        int n;
        try {
            n = Integer.parseInt(values.get(name));
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException(name + " must be an integer, got " + values.get(name));
        }
        if (n < 0) {
            throw new IllegalArgumentException(name + " must be >= 0, got " + n);
        }
        return n;
    }

    private static int positive(Map<String, String> values, String name) {
        int n;
        try {
            n = Integer.parseInt(values.get(name));
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException(name + " must be an integer, got " + values.get(name));
        }
        if (n < 1) {
            throw new IllegalArgumentException(name + " must be >= 1, got " + n);
        }
        return n;
    }
}
