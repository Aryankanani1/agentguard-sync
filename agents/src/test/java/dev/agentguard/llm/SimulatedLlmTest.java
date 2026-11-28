package dev.agentguard.llm;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.LinkedHashMap;
import java.util.concurrent.atomic.AtomicLong;
import org.junit.jupiter.api.Test;

/** Seeded draws, padding, rebase and time scaling of {@link SimulatedLlm} (FR-A04, FR-A05, NFR-REP-01). */
class SimulatedLlmTest {

    private static final String PROMPT = "Write an email to Ada Lovelace (tier gold, balance 1.00).";

    private static SimulatedLlm llm() {
        return new SimulatedLlm(TokenModel.DEFAULT, 0); // time scale 0: no sleeping
    }

    private static CallKey key(int attempt) {
        return new CallKey(1, "email-0", 3, attempt);
    }

    @Test
    void sameCallGivesIdenticalTokensLatencyAndText() throws Exception {
        Completion a = llm().complete(key(1), PROMPT, 500, "Dear Ada");
        Completion b = llm().complete(key(1), PROMPT, 500, "Dear Ada");
        assertEquals(a, b);
        assertEquals(TokenModel.tokens(PROMPT), a.inputTokens());
        assertEquals(500, a.outputTokens());
    }

    @Test
    void everyPartOfTheCallKeyChangesTheDraw() throws Exception {
        double base = llm().complete(key(1), PROMPT, 500, "x").latencyMs();
        assertNotEquals(base, llm().complete(key(2), PROMPT, 500, "x").latencyMs());
        assertNotEquals(base, llm().complete(new CallKey(2, "email-0", 3, 1), PROMPT, 500, "x").latencyMs());
        assertNotEquals(base, llm().complete(new CallKey(1, "email-1", 3, 1), PROMPT, 500, "x").latencyMs());
        assertNotEquals(base, llm().complete(new CallKey(1, "email-0", 4, 1), PROMPT, 500, "x").latencyMs());
    }

    @Test
    void fullAndRebaseCallsDrawFromDifferentStreams() throws Exception {
        Completion full = llm().complete(key(1), PROMPT, 100, "x");
        Completion rebase = llm().rebase(key(1), new Completion("x".repeat(400), 10, 100, 0), "d", "x");
        // Same output length would give the same latency if the kind were not part of the seed.
        var sameLength = new SimulatedLlm(TokenModel.DEFAULT.withRebaseOutputRatio(1.0), 0)
                .rebase(key(1), new Completion("x".repeat(400), 10, 100, 0), "d", "x");
        assertEquals(100, sameLength.outputTokens());
        assertNotEquals(full.latencyMs(), sameLength.latencyMs());
        assertTrue(rebase.latencyMs() < sameLength.latencyMs());
    }

    @Test
    void textStartsWithTheAnswerAndIsPaddedToTheTokenCount() throws Exception {
        Completion c = llm().complete(key(1), PROMPT, 150, "Dear Ada, as a gold member your balance is 1.00");
        assertTrue(c.text().startsWith("Dear Ada, as a gold member your balance is 1.00"));
        assertEquals(150 * 4, c.text().length());
        assertEquals(c.outputTokens(), TokenModel.tokens(c.text()));
    }

    @Test
    void anAnswerLongerThanTheBudgetIsKeptWhole() throws Exception {
        String longAnswer = "y".repeat(1000);
        assertEquals(longAnswer, llm().complete(key(1), PROMPT, 10, longAnswer).text());
    }

    @Test
    void rebaseIsCheaperAndKeepsTheDocumentLength() throws Exception {
        Completion full = llm().complete(key(1), PROMPT, 500, "Dear Ada, gold");
        Completion rebase = llm().rebase(key(2), full, "tier: gold -> platinum", "Dear Ada, platinum");
        assertEquals(150, rebase.outputTokens());
        assertTrue(rebase.outputTokens() < full.outputTokens());
        assertEquals(500 + TokenModel.tokens("tier: gold -> platinum") + 100, rebase.inputTokens());
        assertTrue(rebase.text().startsWith("Dear Ada, platinum"));
        assertEquals(full.text().length(), rebase.text().length());
    }

    @Test
    void aSecondRebaseIsPricedOnTheDocumentNotOnTheFirstRebase() throws Exception {
        Completion full = llm().complete(key(1), PROMPT, 500, "Dear Ada, gold");
        Completion first = llm().rebase(key(2), full, "d", "Dear Ada, platinum");
        Completion second = llm().rebase(key(3), first, "d", "Dear Ada, silver");
        assertEquals(150, second.outputTokens(), "0.3 x the 500-token document, not 0.3 x 150");
        assertEquals(500 + 1 + 100, second.inputTokens());
        assertEquals(2000, second.text().length());
    }

    @Test
    void s0TotalTokensAreIdenticalAcrossTwoRuns() throws Exception {
        assertEquals(s0Tokens(), s0Tokens());
    }

    /** 8 agents x 8 tasks, one full call each, as S0 does. */
    private static long s0Tokens() throws InterruptedException {
        var llm = llm();
        long total = 0;
        for (int agent = 0; agent < 8; agent++) {
            for (int task = 0; task < 8; task++) {
                var c = llm.complete(new CallKey(7, "agent-" + agent, task, 1), PROMPT + task, 150 + 50 * agent, "a");
                total += c.inputTokens() + c.outputTokens() + Math.round(c.latencyMs());
            }
        }
        return total;
    }

    @Test
    void timeScaleOnePercentSleepsAboutOnePercentOfTheLatencyOnAVirtualThread() throws Exception {
        var llm = new SimulatedLlm(TokenModel.DEFAULT, 0.01);
        var simulatedMs = new AtomicLong();
        var elapsedNs = new AtomicLong();
        Thread t = Thread.ofVirtual().start(() -> {
            try {
                llm().complete(key(99), PROMPT, 500, "x"); // warm-up: class loading, no sleep
                long start = System.nanoTime();
                double sum = 0;
                for (int i = 0; i < 5; i++) { // few long sleeps, so per-sleep timer slack stays small
                    sum += llm.complete(key(i + 1), PROMPT, 500, "x").latencyMs();
                }
                elapsedNs.set(System.nanoTime() - start);
                simulatedMs.set(Math.round(sum));
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        });
        t.join();
        double expectedMs = simulatedMs.get() * 0.01;
        double elapsedMs = elapsedNs.get() / 1e6;
        System.out.printf("EVIDENCE time_scale=0.01 calls=5 simulated_ms=%d expected_sleep_ms=%.1f elapsed_ms=%.1f%n",
                simulatedMs.get(), expectedMs, elapsedMs);
        assertTrue(elapsedMs >= 0.98 * expectedMs, "slept too little: " + elapsedMs + " < " + expectedMs);
        assertTrue(elapsedMs <= 1.1 * expectedMs + 25, "slept too long: " + elapsedMs + " vs " + expectedMs);
    }

    @Test
    void rejectsANegativeTimeScale() {
        assertThrows(IllegalArgumentException.class, () -> new SimulatedLlm(TokenModel.DEFAULT, -0.1));
    }

    @Test
    void printsTheEvidenceSample() throws Exception {
        var bases = new LinkedHashMap<String, Integer>(); // role base output tokens, DESIGN.md §9.1
        bases.put("email", 500);
        bases.put("billing", 150);
        bases.put("tier", 150);
        bases.put("enrichment", 200);
        bases.put("notes", 200);
        var llm = llm();
        for (var role : bases.entrySet()) {
            var k = new CallKey(1, role.getKey() + "-0", 0, 1);
            Completion full = llm.complete(k, PROMPT, role.getValue(), "answer");
            Completion rebase = llm.rebase(new CallKey(1, role.getKey() + "-0", 0, 2), full, "balance: 100 -> 150", "answer");
            assertTrue(rebase.outputTokens() < full.outputTokens());
            System.out.printf("EVIDENCE llm-sample role=%s full_in=%d full_out=%d full_latency_ms=%.0f rebase_in=%d rebase_out=%d rebase_latency_ms=%.0f%n",
                    role.getKey(), full.inputTokens(), full.outputTokens(), full.latencyMs(),
                    rebase.inputTokens(), rebase.outputTokens(), rebase.latencyMs());
        }
    }

    @Test
    void simulatedIsTheDefaultAndRealIsNotBuilt() {
        assertEquals(LlmMode.SIMULATED, LlmMode.DEFAULT);
        assertEquals(LlmMode.SIMULATED, LlmMode.fromFlag("simulated"));
        assertEquals(LlmMode.REAL, LlmMode.fromFlag("real"));
        assertThrows(IllegalArgumentException.class, () -> LlmMode.fromFlag("openai"));
        assertInstanceOf(SimulatedLlm.class, LlmMode.DEFAULT.client(TokenModel.DEFAULT, 0.05));
        var e = assertThrows(UnsupportedOperationException.class, () -> LlmMode.REAL.client(TokenModel.DEFAULT, 0.05));
        assertTrue(e.getMessage().contains("FR-A06"));
    }
}
