package dev.agentguard.llm;

import java.util.SplittableRandom;

/**
 * The latency and token model of DESIGN.md §9.3–9.4. Pure: draws come from the caller's RNG,
 * TTFT first, then TPS.
 *
 * <pre>
 * input_tokens  = ceil(chars / 4)
 * latency_ms    = ttft_ms + output_tokens / tps * 1000,  ttft ~ U(ttftMin, ttftMax), tps ~ U(tpsMin, tpsMax)
 * rebase input  = previous_output_tokens + ceil(diff_chars / 4) + rebaseInstructionTokens
 * rebase output = ceil(previous_output_tokens * rebaseOutputRatio)
 * </pre>
 *
 * The default ratio 0.3 is an assumption (§9.4), not a measurement.
 */
public record TokenModel(
        double ttftMinMs, double ttftMaxMs, double tpsMin, double tpsMax,
        double rebaseOutputRatio, int rebaseInstructionTokens) {

    public static final TokenModel DEFAULT = new TokenModel(300, 800, 40, 80, 0.3, 100);

    public TokenModel {
        if (!(ttftMinMs >= 0 && ttftMinMs <= ttftMaxMs)) {
            throw new IllegalArgumentException("need 0 <= ttft min <= ttft max, got " + ttftMinMs + ", " + ttftMaxMs);
        }
        if (!(tpsMin > 0 && tpsMin <= tpsMax)) {
            throw new IllegalArgumentException("need 0 < tps min <= tps max, got " + tpsMin + ", " + tpsMax);
        }
        if (!(rebaseOutputRatio > 0 && rebaseOutputRatio <= 1)) {
            throw new IllegalArgumentException("need 0 < rebase output ratio <= 1, got " + rebaseOutputRatio);
        }
        if (rebaseInstructionTokens < 0) {
            throw new IllegalArgumentException("need rebase instruction tokens >= 0, got " + rebaseInstructionTokens);
        }
    }

    public TokenModel withRebaseOutputRatio(double ratio) {
        return new TokenModel(ttftMinMs, ttftMaxMs, tpsMin, tpsMax, ratio, rebaseInstructionTokens);
    }

    /** {@code ceil(chars / 4)}. */
    public static int tokens(String text) {
        return (text.length() + 3) / 4;
    }

    public double latencyMs(SplittableRandom rng, int outputTokens) {
        double ttft = uniform(rng, ttftMinMs, ttftMaxMs);
        double tps = uniform(rng, tpsMin, tpsMax);
        return ttft + outputTokens / tps * 1000;
    }

    public int rebaseInputTokens(int previousOutputTokens, String diff) {
        return previousOutputTokens + tokens(diff) + rebaseInstructionTokens;
    }

    public int rebaseOutputTokens(int previousOutputTokens) {
        // The epsilon keeps 10 x 0.3 = 3.0000000000000004 from rounding up to 4.
        return (int) Math.ceil(previousOutputTokens * rebaseOutputRatio - 1e-9);
    }

    private static double uniform(SplittableRandom rng, double min, double max) {
        return min == max ? min : rng.nextDouble(min, max);
    }
}
