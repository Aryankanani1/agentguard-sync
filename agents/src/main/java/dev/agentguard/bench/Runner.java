package dev.agentguard.bench;

import dev.agentguard.client.ApiClient;
import dev.agentguard.client.Backoff;
import dev.agentguard.client.Json;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.client.dto.StatsResponse;
import dev.agentguard.strategy.RetryPolicy;
import dev.agentguard.strategy.Strategy;
import dev.agentguard.strategy.TaskContext;
import dev.agentguard.strategy.TaskResult;
import dev.agentguard.workload.SeedData;
import dev.agentguard.workload.TaskGenerator;
import dev.agentguard.workload.TaskSpec;
import java.io.IOException;
import java.io.PrintStream;
import java.nio.file.Path;
import java.time.Instant;
import java.time.ZoneOffset;
import java.time.format.DateTimeFormatter;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

/**
 * One benchmark run: reset the server, seed the records, run every agent on its own virtual
 * thread (FR-A02), then check I1–I4, compute the metrics and append the CSV row. An unexpected
 * server answer aborts the run: no row is written.
 */
public final class Runner {

    public record Outcome(String runId, RunMetrics metrics, Invariants invariants, Path csv, Path events) {}

    private static final DateTimeFormatter STAMP =
            DateTimeFormatter.ofPattern("yyyyMMdd'T'HHmmss.SSS'Z'").withZone(ZoneOffset.UTC);

    private Runner() {}

    public static Outcome run(RunConfig cfg, PrintStream console) throws IOException, InterruptedException {
        Instant started = Instant.now();
        String runId = cfg.strategy() + "-a" + cfg.agents() + "-r" + cfg.records() + "-t" + cfg.tasksPerAgent()
                + "-s" + cfg.seed() + "-" + STAMP.format(started);
        console.println("run " + runId + " " + Json.MAPPER.writeValueAsString(cfg.describe()));

        var client = new ApiClient(cfg.url(), Json.MAPPER, new Backoff(5, 25, 1_000, cfg.seed()));
        client.reset();
        List<SeedData.Customer> customers = SeedData.create(client, cfg.seed(), cfg.records());
        Strategy strategy = Strategy.create(cfg.strategy());
        Path eventsFile = cfg.out().resolve("events").resolve(runId + ".jsonl");
        var results = new ConcurrentLinkedQueue<TaskResult>();
        try (var events = EventLog.open(eventsFile)) {
            var ctx = new TaskContext(client, cfg.llm().client(cfg.model(), cfg.timeScale()), cfg.seed(),
                    cfg.agents(), cfg.timeScale(), RetryPolicy.DEFAULT, events, System.nanoTime());
            var futures = new ArrayList<Future<?>>();
            try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
                for (int agent = 0; agent < cfg.agents(); agent++) {
                    List<TaskSpec> tasks = TaskGenerator.forAgent(cfg.seed(), agent, cfg.tasksPerAgent(), cfg.records());
                    futures.add(executor.submit(() -> {
                        for (TaskSpec task : tasks) {
                            results.add(strategy.run(task, ctx));
                        }
                        return null;
                    }));
                }
            } // waits for every agent
            for (Future<?> f : futures) {
                rethrowFailure(f);
            }
        }

        StatsResponse stats = client.stats();
        var finals = new LinkedHashMap<String, RecordView>();
        for (SeedData.Customer c : customers) {
            finals.put(c.id(), client.get(c.id(), List.of(), 1000));
        }
        List<TaskResult> done = results.stream().sorted(Comparator.comparingLong(TaskResult::endNs)).toList();
        Invariants invariants = InvariantChecker.check(customers, Ledger.of(done), finals, stats.staleCommitsTotal());
        Path csv = cfg.out().resolve("runs.csv");
        RunMetrics metrics = MetricsCollector.collect(done, cfg.timeScale(), stats.staleCommitsTotal(), baseline(csv, cfg));
        if (cfg.strategy().equals("SERIAL")) { // S0 is its own baseline
            metrics = MetricsCollector.collect(done, cfg.timeScale(), stats.staleCommitsTotal(),
                    new MetricsCollector.Baseline(metrics.tokensTotal(), metrics.makespanS()));
        }
        CsvWriter.append(csv, row(runId, started, cfg, strategy, metrics, invariants));
        Metadata.write(cfg.out().resolve("metadata.json"), runId, cfg);
        console.printf("done %s: %d/%d tasks committed, %d conflicts, %d rebases, %d tokens, makespan %.1f s,"
                        + " I1 %s I2 %s I3 %s I4 %s%s%n",
                runId, metrics.committed(), metrics.tasks(), metrics.conflicts(), metrics.rebaseCalls(),
                metrics.tokensTotal(), metrics.makespanS(), pass(invariants.i1()), pass(invariants.i2()),
                pass(invariants.i3()), pass(invariants.i4()),
                invariants.details().isEmpty() ? "" : " (" + invariants.details() + ")");
        console.println("wrote " + csv + " and " + eventsFile);
        return new Outcome(runId, metrics, invariants, csv, eventsFile);
    }

    /** S0's row for the same seed, agents, records, tasks and time scale in {@code runs.csv}, if any. */
    static MetricsCollector.Baseline baseline(Path csv, RunConfig cfg) throws IOException {
        if (cfg.strategy().equals("SERIAL")) {
            return null;
        }
        MetricsCollector.Baseline found = null;
        for (Map<String, String> r : CsvWriter.read(csv)) {
            if (r.get("strategy").equals("SERIAL") && Long.parseLong(r.get("seed")) == cfg.seed()
                    && Integer.parseInt(r.get("agents")) == cfg.agents() && Integer.parseInt(r.get("records")) == cfg.records()
                    && Integer.parseInt(r.get("tasks_per_agent")) == cfg.tasksPerAgent()
                    && Double.parseDouble(r.get("time_scale")) == cfg.timeScale()) {
                found = new MetricsCollector.Baseline(Long.parseLong(r.get("tokens_total")),
                        Double.parseDouble(r.get("makespan_s"))); // the latest matching row wins
            }
        }
        return found;
    }

    private static Map<String, Object> row(String runId, Instant started, RunConfig cfg, Strategy strategy,
            RunMetrics m, Invariants inv) {
        var row = new LinkedHashMap<String, Object>();
        row.put("run_id", runId);
        row.put("timestamp", started.toString());
        row.put("strategy", cfg.strategy());
        row.put("strategy_id", strategy.id());
        row.put("seed", cfg.seed());
        row.put("agents", cfg.agents());
        row.put("records", cfg.records());
        row.put("tasks_per_agent", cfg.tasksPerAgent());
        row.put("time_scale", cfg.timeScale());
        row.put("rebase_ratio", cfg.model().rebaseOutputRatio());
        row.put("llm", cfg.llm().flag());
        row.put("tasks", m.tasks());
        row.put("tasks_committed", m.committed());
        row.put("tasks_failed", m.failed());
        row.put("commits", m.commits());
        row.put("conflicts", m.conflicts());
        row.put("retries", m.retries());
        row.put("rebase_calls", m.rebaseCalls());
        row.put("full_regens", m.fullRegens());
        row.put("input_tokens", m.inputTokens());
        row.put("output_tokens", m.outputTokens());
        row.put("tokens_total", m.tokensTotal());
        row.put("token_cost_ratio", m.tokenCostRatio());
        row.put("makespan_s", m.makespanS());
        row.put("speedup", m.speedup());
        row.put("time_to_commit_p50_s", m.ttcP50S());
        row.put("time_to_commit_p95_s", m.ttcP95S());
        row.put("time_to_commit_p99_s", m.ttcP99S());
        row.put("lease_wait_s", m.leaseWaitS());
        row.put("server_time_share", m.serverTimeShare());
        row.put("stale_commits", m.staleCommits());
        row.put("balance_drift", inv.balanceDrift());
        row.put("conflicts_per_task", m.conflictsPerTask());
        row.put("i1_balance", pass(inv.i1()));
        row.put("i2_appends", pass(inv.i2()));
        row.put("i3_no_stale", pass(inv.i3()));
        row.put("i4_versions", pass(inv.i4()));
        row.put("invariant_details", inv.details());
        return row;
    }

    private static String pass(boolean ok) {
        return ok ? "pass" : "fail";
    }

    private static void rethrowFailure(Future<?> f) throws IOException, InterruptedException {
        try {
            f.get();
        } catch (ExecutionException e) {
            switch (e.getCause()) {
                case IOException io -> throw io;
                case InterruptedException ie -> throw ie;
                case RuntimeException re -> throw re;
                case Error err -> throw err;
                default -> throw new IllegalStateException(e.getCause());
            }
        }
    }
}
