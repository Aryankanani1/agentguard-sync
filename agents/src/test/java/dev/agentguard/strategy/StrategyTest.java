package dev.agentguard.strategy;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.ApiException;
import dev.agentguard.client.Json;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.SimulatedLlm;
import dev.agentguard.llm.TokenModel;
import dev.agentguard.workload.Role;
import dev.agentguard.workload.SeedData;
import dev.agentguard.workload.TaskGenerator;
import dev.agentguard.workload.TaskSpec;
import dev.agentguard.workload.TestViews;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.Executors;
import org.junit.jupiter.api.Test;

/** The strategies of DESIGN.md §10 against a scripted API (FR-C01..FR-C07, FR-S08 client use). */
class StrategyTest {

    private static final SeedData.Customer CUSTOMER = SeedData.customer(1, 1);
    private static final RecordView V1 = TestViews.of(CUSTOMER, 1);
    private static final RecordView V2 = TestViews.with(V1, SeedData.TIER, "platinum");
    private static final TaskSpec EMAIL = new TaskSpec(0, "email-0", Role.EMAIL, 0, CUSTOMER.id(), 500, 0);
    private static final ConflictEntry TIER_CHANGED =
            new ConflictEntry(SeedData.TIER, 1, 2, Json.MAPPER.valueToTree("platinum"), "tier-2");

    private final ConcurrentLinkedQueue<Event> events = new ConcurrentLinkedQueue<>();

    private TaskContext context(FakeApi api, double timeScale, int agents) {
        return new TaskContext(api, new SimulatedLlm(TokenModel.DEFAULT, timeScale), 1, agents, timeScale,
                RetryPolicy.DEFAULT, events::add, System.nanoTime());
    }

    private TaskContext context(FakeApi api, double timeScale) {
        return context(api, timeScale, 1);
    }

    private TaskContext context(FakeApi api) {
        return context(api, 0);
    }

    private long count(String type) {
        return events.stream().filter(e -> e.type().equals(type)).count();
    }

    private long llmCalls(String kind) {
        return events.stream().filter(e -> e.type().equals("llm") && kind.equals(e.data().get("kind"))).count();
    }

    @Test
    void occRecordReReadsAndRegeneratesOnConflict() throws Exception {
        var api = new FakeApi(V1, V2);
        api.commitScript.add(FakeApi.conflict(new ConflictEntry(ConflictEntry.WHOLE_RECORD, 1, 2, null, null)));
        TaskResult r = new OccRecord().run(EMAIL, context(api));
        assertTrue(r.committed());
        assertEquals(2, api.gets.get());
        assertEquals(2, r.fullCalls());
        assertEquals(0, r.rebaseCalls());
        assertEquals(2, r.attempts());
        assertEquals(1, r.conflicts());
        var second = new ArrayList<>(api.requests).get(1);
        assertEquals(Mode.RECORD, second.mode());
        assertEquals(V2.recordVersion(), second.expectedRecordVersion(), "expects the re-read record version");
    }

    @Test
    void occFieldReReadsAndRegeneratesOnConflict() throws Exception {
        var api = new FakeApi(V1, V2);
        api.commitScript.add(FakeApi.conflict(TIER_CHANGED));
        TaskResult r = new OccField().run(EMAIL, context(api));
        assertTrue(r.committed());
        assertEquals(2, api.gets.get());
        assertEquals(2, llmCalls("full"));
        assertEquals(0, llmCalls("rebase"));
        var second = new ArrayList<>(api.requests).get(1);
        assertEquals(Mode.FIELD, second.mode());
        assertEquals(2L, second.readSet().get(SeedData.TIER));
    }

    @Test
    void occFieldRebaseRebasesFromThe409BodyWithoutAGetOrAFullRegeneration() throws Exception {
        var api = new FakeApi(V1);
        api.commitScript.add(FakeApi.conflict(TIER_CHANGED));
        TaskResult r = new OccFieldRebase().run(EMAIL, context(api));
        assertTrue(r.committed());
        assertEquals(1, api.gets.get(), "no GET after the 409");
        assertEquals(1, r.fullCalls(), "no full regeneration");
        assertEquals(1, r.rebaseCalls());
        var second = new ArrayList<>(api.requests).get(1);
        assertEquals(2L, second.readSet().get(SeedData.TIER), "read set updated from the 409 body");
        assertEquals(1L, second.readSet().get(SeedData.BALANCE), "unlisted fields kept their versions");
        var draft = (String) ((Op.SetOp) second.ops().get(0)).value();
        assertTrue(draft.contains("platinum member"), "the rebased draft uses the value from the 409");
        assertEquals(new Op.AppendOp(SeedData.NOTES, "email-0/0: email drafted (tier=platinum)"), second.ops().get(1));
    }

    @Test
    void occFieldRebaseReReadsOnAnIncarnationOrWholeRecordConflict() throws Exception {
        for (String field : List.of(ConflictEntry.INCARNATION, ConflictEntry.WHOLE_RECORD)) {
            events.clear();
            var api = new FakeApi(V1, V2);
            api.commitScript.add(FakeApi.conflict(new ConflictEntry(field, 3, 4, null, null)));
            TaskResult r = new OccFieldRebase().run(EMAIL, context(api));
            assertTrue(r.committed(), field);
            assertEquals(2, api.gets.get(), field + ": nothing to rebase on, so re-read");
            assertEquals(2, r.fullCalls(), field);
            assertEquals(0, r.rebaseCalls(), field);
        }
    }

    @Test
    void occFieldRebaseReReadsWhenAConflictCarriesNoValue() throws Exception {
        var api = new FakeApi(V1, V2);
        api.commitScript.add(FakeApi.conflict(new ConflictEntry(SeedData.TIER, 1, 2, null, null)));
        TaskResult r = new OccFieldRebase().run(EMAIL, context(api));
        assertEquals(2, api.gets.get());
        assertEquals(0, r.rebaseCalls());
    }

    @Test
    void billingRebaseReappliesTheSameDeltaToTheNewBalance() throws Exception {
        var task = new TaskSpec(1, "billing-1", Role.BILLING, 0, CUSTOMER.id(), 150, -1_000);
        var api = new FakeApi(V1);
        api.commitScript.add(FakeApi.conflict(new ConflictEntry(SeedData.BALANCE, 1, 2,
                Json.MAPPER.valueToTree(CUSTOMER.balance() + 500), "billing-6")));
        new OccFieldRebase().run(task, context(api));
        var second = new ArrayList<>(api.requests).get(1);
        assertEquals(new Op.SetOp(SeedData.BALANCE, 2, CUSTOMER.balance() + 500 - 1_000), second.ops().get(0));
    }

    @Test
    void anAlwaysConflictingServerFailsTheTaskAfterSixAttemptsWithItsTokensCounted() throws Exception {
        for (Strategy s : List.of(new OccRecord(), new OccField(), new OccFieldRebase(), new Serial())) {
            events.clear();
            var api = new FakeApi(V1);
            api.always = FakeApi.conflict(TIER_CHANGED);
            TaskResult r = s.run(EMAIL, context(api));
            assertFalse(r.committed(), s.name());
            assertEquals(6, api.commits.get(), s.name());
            assertEquals(6, r.attempts(), s.name());
            assertEquals(6, r.conflicts(), s.name());
            long llmTokens = events.stream().filter(e -> e.type().equals("llm"))
                    .mapToLong(e -> ((Number) e.data().get("input_tokens")).longValue()
                            + ((Number) e.data().get("output_tokens")).longValue()).sum();
            assertEquals(llmTokens, r.inputTokens() + r.outputTokens(), s.name() + ": failed tasks keep their tokens");
            assertEquals(1, count("task_end"), s.name());
        }
    }

    @Test
    void s5AlwaysConflictingRebasesFiveTimesAfterOneFullCall() throws Exception {
        var api = new FakeApi(V1);
        api.always = FakeApi.conflict(TIER_CHANGED);
        TaskResult r = new OccFieldRebase().run(EMAIL, context(api));
        assertEquals(1, api.gets.get());
        assertEquals(1, r.fullCalls());
        assertEquals(5, r.rebaseCalls());
    }

    @Test
    void lwwCommitsUncheckedWithItsReadSetAndNeverRetries() throws Exception {
        var api = new FakeApi(V1);
        TaskResult ok = new Lww().run(EMAIL, context(api));
        assertTrue(ok.committed());
        var request = api.requests.peek();
        assertEquals(Mode.UNCHECKED, request.mode());
        assertEquals(3, request.readSet().size(), "read set sent for stale accounting");

        var conflicting = new FakeApi(V1);
        conflicting.always = FakeApi.conflict(TIER_CHANGED);
        TaskResult r = new Lww().run(EMAIL, context(conflicting));
        assertFalse(r.committed());
        assertEquals(1, conflicting.commits.get());
        assertEquals(1, conflicting.gets.get());
    }

    @Test
    void leasePollsOn423CommitsWithTheLeaseAndReleasesIt() throws Exception {
        var api = new FakeApi(V1);
        api.leaseScript.add(FakeApi.locked());
        api.leaseScript.add(FakeApi.locked());
        TaskResult r = new Lease().run(EMAIL, context(api, 0.001));
        assertTrue(r.committed());
        assertEquals(3, api.acquires.get(), "two 423s, then granted");
        var request = api.requests.peek();
        assertEquals(Mode.LEASE, request.mode());
        assertEquals("l-3", request.leaseId());
        assertEquals(List.of("l-3"), List.copyOf(api.released));
        assertTrue(r.leaseWaitNs() > 0);
        assertEquals(1, count("lease_wait"));
    }

    @Test
    void leaseIsReleasedEvenWhenTheCommitThrows() {
        var api = new FakeApi(V1);
        var failure = new ApiException(423, "lease_invalid", "{}");
        api.commitFailure = failure;
        var thrown = assertThrows(ApiException.class, () -> new Lease().run(EMAIL, context(api)));
        assertSame(failure, thrown);
        assertEquals(List.of("l-1"), List.copyOf(api.released));
    }

    @Test
    void serialNeverRunsTwoTasksAtOnceWhileOccFieldDoes() throws Exception {
        assertEquals(1, maxConcurrentTasks(new Serial()), "S0: one task at a time");
        assertTrue(maxConcurrentTasks(new OccField()) > 1, "control: without the gate tasks overlap");
    }

    /** 8 agents x 3 tasks on virtual threads, LLM latency scaled to ~2-13 ms. */
    private int maxConcurrentTasks(Strategy strategy) throws Exception {
        var api = new FakeApi(V1);
        runAgents(strategy, api, 8, 3, false);
        assertEquals(24, api.commits.get());
        return api.maxActive.get();
    }

    /** Runs {@code agents} agents on virtual threads; {@code reverseStart} starts the last agent first. */
    private void runAgents(Strategy strategy, FakeApi api, int agents, int tasks, boolean reverseStart) throws Exception {
        var ctx = context(api, 0.001, agents);
        try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            var futures = new ArrayList<java.util.concurrent.Future<?>>();
            for (int i = 0; i < agents; i++) {
                int a = reverseStart ? agents - 1 - i : i;
                futures.add(executor.submit(() -> {
                    for (TaskSpec t : TaskGenerator.forAgent(1, a, tasks, 1)) {
                        strategy.run(t, ctx);
                    }
                    return null;
                }));
                if (reverseStart) {
                    Thread.sleep(5); // the later agents really do arrive first
                }
            }
            for (var f : futures) {
                f.get();
            }
        }
    }

    @Test
    void serialAdmitsTasksInRoundOrderWhateverOrderTheAgentsArrive() throws Exception {
        var api = new FakeApi(V1);
        runAgents(new Serial(), api, 4, 3, true);
        var order = api.requests.stream().map(CommitRequest::taskId).toList();
        assertEquals(List.of("email-0/0", "billing-1/0", "tier-2/0", "enrichment-3/0",
                "email-0/1", "billing-1/1", "tier-2/1", "enrichment-3/1",
                "email-0/2", "billing-1/2", "tier-2/2", "enrichment-3/2"), order);
    }

    @Test
    void retryJitterIsSeededAndWithinTenMilliseconds() {
        var policy = RetryPolicy.DEFAULT;
        assertEquals(6, policy.maxAttempts());
        double j = policy.jitterMs(1, EMAIL, 2);
        assertEquals(j, policy.jitterMs(1, EMAIL, 2));
        for (int attempt = 2; attempt <= 6; attempt++) {
            double d = policy.jitterMs(1, EMAIL, attempt);
            assertTrue(d >= 0 && d < 10, Double.toString(d));
        }
    }

    @Test
    void strategiesAreCreatedByName() {
        assertEquals(List.of("SERIAL", "LWW", "LEASE", "OCC_RECORD", "OCC_FIELD", "OCC_FIELD_REBASE"), Strategy.NAMES);
        for (int i = 0; i < Strategy.NAMES.size(); i++) {
            Strategy s = Strategy.create(Strategy.NAMES.get(i));
            assertEquals(Strategy.NAMES.get(i), s.name());
            assertEquals("S" + i, s.id());
        }
        assertThrows(IllegalArgumentException.class, () -> Strategy.create("OCC"));
    }

    @Test
    void printsOneEventLogExcerptPerStrategy() throws Exception {
        for (String name : Strategy.NAMES) {
            events.clear();
            var api = new FakeApi(V1, V2);
            if (name.equals("LEASE")) {
                api.leaseScript.add(FakeApi.locked());
            } else if (name.startsWith("OCC")) {
                api.commitScript.add(FakeApi.conflict(name.equals("OCC_RECORD")
                        ? new ConflictEntry(ConflictEntry.WHOLE_RECORD, 1, 2, null, null) : TIER_CHANGED));
            }
            Strategy.create(name).run(EMAIL, context(api, 0.001));
            for (Event e : events) {
                System.out.println("EVIDENCE event strategy=" + name + " " + Json.MAPPER.writeValueAsString(e));
            }
        }
    }
}
