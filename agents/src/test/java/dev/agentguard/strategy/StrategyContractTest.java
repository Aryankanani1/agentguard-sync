package dev.agentguard.strategy;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.ApiClient;
import dev.agentguard.client.Json;
import dev.agentguard.llm.SimulatedLlm;
import dev.agentguard.llm.TokenModel;
import dev.agentguard.workload.Role;
import dev.agentguard.workload.SeedData;
import dev.agentguard.workload.TaskGenerator;
import dev.agentguard.workload.TaskSpec;
import dev.agentguard.workload.Views;
import java.net.URI;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/** Every strategy against a live server: 5 agents (one per role) × 2 tasks on one record, concurrently. */
@Tag("integration")
class StrategyContractTest {

    private final ApiClient client = new ApiClient(
            URI.create(System.getProperty("agentguard.url", ApiClient.DEFAULT_BASE.toString())), Json.STRICT);

    @Test
    void everyStrategyRunsAgainstTheServerAndTheCheckedOnesKeepTheInvariants() throws Exception {
        for (String name : Strategy.NAMES) {
            client.reset();
            SeedData.Customer customer = SeedData.create(client, 1, 1).getFirst();
            var results = run(Strategy.create(name), 5, 2);

            long committedDelta = results.stream().filter(TaskResult::committed)
                    .mapToLong(r -> r.task().billingDelta()).sum();
            long appends = results.stream().filter(TaskResult::committed)
                    .filter(r -> r.task().role() == Role.EMAIL || r.task().role() == Role.NOTES).count();
            var record = client.get(customer.id(), List.of(), 1000);
            long drift = Views.number(record, SeedData.BALANCE) - (customer.balance() + committedDelta);
            long stale = client.stats().staleCommitsTotal();
            long committed = results.stream().filter(TaskResult::committed).count();
            System.out.printf("EVIDENCE live strategy=%s tasks=%d committed=%d conflicts=%d rebases=%d full_calls=%d"
                            + " balance_drift=%d notes=%d appends=%d stale_commits=%d%n",
                    name, results.size(), committed, results.stream().mapToInt(TaskResult::conflicts).sum(),
                    results.stream().mapToInt(TaskResult::rebaseCalls).sum(),
                    results.stream().mapToInt(TaskResult::fullCalls).sum(),
                    drift, record.fields().get(SeedData.NOTES).length(), appends, stale);

            assertEquals(appends, record.fields().get(SeedData.NOTES).length(), name + ": I2 holds for every strategy");
            assertEquals(1 + committed, record.recordVersion(), name + ": I4 record version");
            if (name.equals("SERIAL") || name.equals("LEASE")) {
                assertEquals(10, committed, name + ": never conflicts, so every task commits");
            } else if (!name.equals("LWW")) {
                // FR-C07: under contention an OCC task may exhaust its attempts; it must have used all 6.
                assertTrue(results.stream().allMatch(r -> r.committed() || r.attempts() == 6),
                        name + ": a task either commits or fails after 6 attempts");
            }
            if (!name.equals("LWW")) {
                assertEquals(0, drift, name + ": I1 balance conserved");
                assertEquals(0, stale, name + ": I3 no stale commits");
            }
        }
    }

    private List<TaskResult> run(Strategy strategy, int agents, int tasksPerAgent) throws Exception {
        double timeScale = 0.002; // LLM calls of 2-13 s take 4-27 ms
        var ctx = new TaskContext(client, new SimulatedLlm(TokenModel.DEFAULT, timeScale), 1, agents, timeScale,
                RetryPolicy.DEFAULT, EventSink.NONE, System.nanoTime());
        var results = new ConcurrentLinkedQueue<TaskResult>();
        try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            var futures = new ArrayList<Future<?>>();
            for (int a = 0; a < agents; a++) {
                int agent = a;
                futures.add(executor.submit(() -> {
                    for (TaskSpec t : TaskGenerator.forAgent(1, agent, tasksPerAgent, 1)) {
                        results.add(strategy.run(t, ctx));
                    }
                    return null;
                }));
            }
            for (Future<?> f : futures) {
                f.get();
            }
        }
        assertTrue(results.size() == agents * tasksPerAgent);
        return List.copyOf(results);
    }
}
