package dev.agentguard.llm;

import java.time.Duration;

/**
 * The default {@link LlmClient} (NFR-COST-01): no network, draws from {@link TokenModel} seeded per
 * call, and sleeps {@code latency x timeScale} with {@link Thread#sleep}, which on a virtual thread
 * frees the carrier thread. Time scale 0 does not sleep.
 *
 * <p>The text is the {@code answer} padded with filler to {@code 4 x tokens} characters, so its
 * size matches its token count. A rebase revises the previous document: it is priced on that
 * document's size ({@code tokens(previous.text())}, also after an earlier rebase), keeps its length,
 * and generates only {@code rebaseOutputRatio} of it.
 */
public final class SimulatedLlm implements LlmClient {

    private static final String FILLER = " The quick brown fox jumps over the lazy dog.";

    private final TokenModel model;
    private final double timeScale;

    public SimulatedLlm(TokenModel model, double timeScale) {
        if (!(timeScale >= 0 && Double.isFinite(timeScale))) {
            throw new IllegalArgumentException("need a finite time scale >= 0, got " + timeScale);
        }
        this.model = model;
        this.timeScale = timeScale;
    }

    @Override
    public Completion complete(CallKey key, String prompt, int outputTokens, String answer)
            throws InterruptedException {
        double latency = model.latencyMs(key.rng(CallKind.FULL), outputTokens);
        sleep(latency);
        return new Completion(pad(answer, outputTokens), TokenModel.tokens(prompt), outputTokens, latency);
    }

    @Override
    public Completion rebase(CallKey key, Completion previous, String diff, String answer)
            throws InterruptedException {
        int document = TokenModel.tokens(previous.text());
        int outputTokens = model.rebaseOutputTokens(document);
        double latency = model.latencyMs(key.rng(CallKind.REBASE), outputTokens);
        sleep(latency);
        return new Completion(pad(answer, document), model.rebaseInputTokens(document, diff), outputTokens, latency);
    }

    private void sleep(double latencyMs) throws InterruptedException {
        long nanos = Math.round(latencyMs * timeScale * 1_000_000);
        if (nanos > 0) {
            Thread.sleep(Duration.ofNanos(nanos));
        }
    }

    private static String pad(String answer, int tokens) {
        int chars = tokens * 4;
        if (answer.length() >= chars) {
            return answer;
        }
        var text = new StringBuilder(chars).append(answer);
        while (text.length() < chars) {
            text.append(FILLER);
        }
        text.setLength(chars);
        return text.toString();
    }
}
