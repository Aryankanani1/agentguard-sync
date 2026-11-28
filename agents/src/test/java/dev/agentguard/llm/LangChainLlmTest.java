package dev.agentguard.llm;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Map;
import org.junit.jupiter.api.Test;

/** The real-LLM client against a fake ChatModel (FR-A06): no network, no key, no cost. */
class LangChainLlmTest {

    private static final CallKey KEY = new CallKey(1, "email-0", 0, 1);

    @Test
    void completeSendsThePromptWithALengthHintAndReportsTheRealTokenCounts() throws Exception {
        var fake = new FakeChatModel(p -> new FakeChatModel.Reply("Dear Ada, ...", 57, 412));
        var budget = new Budget(2.00, 1.00, 5.00);
        Completion c = new LangChainLlm(fake, budget).complete(KEY, "Write an email to Ada.", 500, "ignored");
        assertEquals("Dear Ada, ...", c.text());
        assertEquals(57, c.inputTokens());
        assertEquals(412, c.outputTokens());
        assertTrue(c.latencyMs() >= 0);
        String sent = fake.prompts.getFirst();
        assertTrue(sent.startsWith("Write an email to Ada."), sent);
        assertTrue(sent.contains("about 375 words"), sent);
        assertEquals(LangChainLlm.MAX_OUTPUT_TOKENS, fake.maxOutputTokens.getFirst());
        assertEquals(budget.cost(57, 412), budget.spentUsd(), 1e-12);
    }

    @Test
    void rebaseSendsThePreviousTextAndTheDiffAndAsksForTheWholeRevisedText() throws Exception {
        var fake = new FakeChatModel(p -> new FakeChatModel.Reply("revised", 300, 280));
        var llm = new LangChainLlm(fake, new Budget(2.00, 1.00, 5.00));
        Completion previous = new Completion("Dear Ada, your balance is 1.00.", 50, 400, 0);
        Completion r = llm.rebase(KEY, previous, "balance: 100 -> 2600", "ignored");
        assertEquals(280, r.outputTokens());
        String sent = fake.prompts.getFirst();
        assertTrue(sent.contains("Dear Ada, your balance is 1.00."), sent);
        assertTrue(sent.contains("balance: 100 -> 2600"), sent);
        assertTrue(sent.contains("complete revised text"), sent);
    }

    @Test
    void editsAsksOnlyForTheChangedSentences() throws Exception {
        var fake = new FakeChatModel(p -> new FakeChatModel.Reply("a => b", 300, 40));
        var llm = new LangChainLlm(fake, new Budget(2.00, 1.00, 5.00));
        Completion e = llm.edits(new Completion("old text", 10, 400, 0), "tier: gold -> platinum");
        assertEquals(40, e.outputTokens());
        assertTrue(fake.prompts.getFirst().contains("only the sentences that change"), fake.prompts.getFirst());
    }

    @Test
    void noCallIsMadeOnceTheBudgetCannotCoverOne() {
        var fake = new FakeChatModel(p -> new FakeChatModel.Reply("x", 1, 1));
        var llm = new LangChainLlm(fake, new Budget(0.001, 1.00, 5.00)); // one call's worst case is > 0.005
        assertThrows(Budget.BudgetExceededException.class, () -> llm.complete(KEY, "hi", 100, "x"));
        assertEquals(0, fake.prompts.size());
    }

    @Test
    void aFailingProviderCallIsChargedConservativelyAndRethrown() {
        var budget = new Budget(2.00, 1.00, 5.00);
        var llm = new LangChainLlm(new FakeChatModel(p -> {
            throw new IllegalStateException("provider down");
        }), budget);
        assertThrows(IllegalStateException.class, () -> llm.complete(KEY, "hi", 100, "x"));
        assertTrue(budget.spentUsd() > 0, "the reservation stays spent");
    }

    @Test
    void theKeyComesOnlyFromTheEnvironment() {
        var budget = new Budget(2.00, 1.00, 5.00);
        var e = assertThrows(IllegalStateException.class,
                () -> LangChainLlm.anthropicFromEnvironment(Map.of(), "claude-haiku-4-5-20251001", budget));
        assertTrue(e.getMessage().contains("ANTHROPIC_API_KEY"), e.getMessage());
        assertTrue(!e.getMessage().contains("sk-"), "never echoes a key");
        // With a (fake) key the client is built; nothing is sent until a call is made.
        LangChainLlm.anthropicFromEnvironment(Map.of("ANTHROPIC_API_KEY", "test-key"), "claude-haiku-4-5-20251001", budget);
    }
}
