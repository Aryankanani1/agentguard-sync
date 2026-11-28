package dev.agentguard.llm;

import dev.langchain4j.data.message.UserMessage;
import dev.langchain4j.model.anthropic.AnthropicChatModel;
import dev.langchain4j.model.chat.ChatModel;
import dev.langchain4j.model.chat.request.ChatRequest;
import dev.langchain4j.model.chat.response.ChatResponse;
import java.time.Duration;
import java.util.Map;

/**
 * A real model through LangChain4j's {@link ChatModel} (FR-A06, DESIGN.md §9.5). Token counts are
 * the provider's, from the response; latency is measured. Every call is covered by the
 * {@link Budget} first. The API key is read from the environment only and never logged.
 * {@code CallKey} and {@code answer} are not used: a real model is not seeded and writes its own
 * text.
 */
public final class LangChainLlm implements LlmClient {

    /** Output limit per call: tasks ask for at most ~600 tokens (DESIGN.md §9.1, × 1.2). */
    public static final int MAX_OUTPUT_TOKENS = 1024;

    private final ChatModel model;
    private final Budget budget;

    public LangChainLlm(ChatModel model, Budget budget) {
        this.model = model;
        this.budget = budget;
    }

    /** Anthropic, with the key from {@code ANTHROPIC_API_KEY}; temperature 0 for repeatability. */
    public static LangChainLlm anthropicFromEnvironment(Map<String, String> env, String modelName, Budget budget) {
        String key = env.get("ANTHROPIC_API_KEY");
        if (key == null || key.isBlank()) {
            throw new IllegalStateException("--llm real needs ANTHROPIC_API_KEY in the environment (e.g. from .env)");
        }
        ChatModel chat = AnthropicChatModel.builder()
                .apiKey(key)
                .modelName(modelName)
                .maxTokens(MAX_OUTPUT_TOKENS)
                .temperature(0.0)
                .timeout(Duration.ofSeconds(60))
                .maxRetries(2)
                .build();
        return new LangChainLlm(chat, budget);
    }

    @Override
    public Completion complete(CallKey key, String prompt, int outputTokens, String answer) {
        return call(prompt + "\nWrite the answer in about " + outputTokens * 3 / 4
                + " words. Output only the answer.");
    }

    /** Asks for the whole revised text: what an agent stores after a rebase (strategy S5). */
    @Override
    public Completion rebase(CallKey key, Completion previous, String diff, String answer) {
        return call(revision(previous, diff) + "Revise the text for these changes and keep everything else. "
                + "Output only the complete revised text.");
    }

    /** Asks only for the changed sentences: the cheapest possible revision (calibration only, FR-B10). */
    public Completion edits(Completion previous, String diff) {
        return call(revision(previous, diff) + "Output only the sentences that change, one per line, as "
                + "\"old sentence => new sentence\". Output nothing else.");
    }

    private static String revision(Completion previous, String diff) {
        return "Here is a text you wrote earlier:\n<<<\n" + previous.text() + "\n>>>\nSince then these facts changed:\n"
                + diff + "\n";
    }

    private Completion call(String prompt) {
        // chars / 2 over-estimates the input tokens (~4 chars each), so the reservation is on the safe side.
        Budget.Reservation reservation = budget.reserve(prompt.length() / 2 + 16, MAX_OUTPUT_TOKENS);
        long t0 = System.nanoTime();
        ChatResponse response;
        try {
            response = model.chat(ChatRequest.builder()
                    .messages(UserMessage.from(prompt))
                    .maxOutputTokens(MAX_OUTPUT_TOKENS)
                    .build());
        } catch (RuntimeException e) {
            budget.settleFailed(reservation);
            throw e;
        }
        double latencyMs = (System.nanoTime() - t0) / 1e6;
        int in = response.tokenUsage().inputTokenCount();
        int out = response.tokenUsage().outputTokenCount();
        budget.settle(reservation, in, out);
        return new Completion(response.aiMessage().text(), in, out, latencyMs);
    }
}
