package dev.agentguard.llm;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.SplittableRandom;
import org.junit.jupiter.api.Test;

/** The latency and token formulas of DESIGN.md §9.3–9.4. */
class TokenModelTest {

    private final TokenModel model = TokenModel.DEFAULT;

    @Test
    void inputTokensAreCharsOverFourRoundedUp() {
        assertEquals(0, TokenModel.tokens(""));
        assertEquals(1, TokenModel.tokens("abc"));
        assertEquals(1, TokenModel.tokens("abcd"));
        assertEquals(2, TokenModel.tokens("abcde"));
    }

    @Test
    void latencyStaysWithinTheModelBoundsOver10000Draws() {
        for (int tokens : new int[] {150, 500}) {
            double lo = 300 + tokens / 80.0 * 1000; // fastest TTFT, fastest TPS
            double hi = 800 + tokens / 40.0 * 1000; // slowest TTFT, slowest TPS
            var rng = new SplittableRandom(tokens);
            double min = Double.MAX_VALUE;
            double max = 0;
            for (int i = 0; i < 10_000; i++) {
                double latency = model.latencyMs(rng, tokens);
                min = Math.min(min, latency);
                max = Math.max(max, latency);
            }
            assertTrue(min >= lo && max <= hi, tokens + " tokens: [" + min + ", " + max + "] not in [" + lo + ", " + hi + "]");
            // The draws really span the range, not one corner of it.
            assertTrue(min < lo + 0.1 * (hi - lo) && max > hi - 0.1 * (hi - lo), "[" + min + ", " + max + "]");
            System.out.printf("EVIDENCE latency tokens=%d draws=10000 min_ms=%.1f max_ms=%.1f bound_lo_ms=%.1f bound_hi_ms=%.1f%n",
                    tokens, min, max, lo, hi);
        }
    }

    @Test
    void rebaseOutputIsFewerTokensThanTheFullOutput() {
        for (int full = 120; full <= 600; full++) { // role base 150..500 x U(0.8, 1.2)
            int rebase = model.rebaseOutputTokens(full);
            assertTrue(rebase < full, full + " -> " + rebase);
            assertEquals((full * 3 + 9) / 10, rebase); // ceil(full x 0.3) in exact integer math
        }
    }

    @Test
    void rebaseRatioIsConfigurable() {
        var half = model.withRebaseOutputRatio(0.5);
        assertEquals(250, half.rebaseOutputTokens(500));
        assertEquals(150, model.rebaseOutputTokens(500));
    }

    @Test
    void rebaseInputIsPreviousOutputPlusDiffPlusInstruction() {
        String diff = "tier: gold -> platinum"; // 22 chars -> 6 tokens
        assertEquals(22, diff.length());
        assertEquals(500 + 6 + 100, model.rebaseInputTokens(500, diff));
    }

    @Test
    void rejectsImpossibleParameters() {
        assertThrows(IllegalArgumentException.class, () -> model.withRebaseOutputRatio(0));
        assertThrows(IllegalArgumentException.class, () -> model.withRebaseOutputRatio(1.5));
        assertThrows(IllegalArgumentException.class, () -> new TokenModel(800, 300, 40, 80, 0.3, 100));
        assertThrows(IllegalArgumentException.class, () -> new TokenModel(300, 800, 0, 80, 0.3, 100));
        assertThrows(IllegalArgumentException.class, () -> new TokenModel(300, 800, 40, 80, 0.3, -1));
    }

    @Test
    void equalBoundsMeanAFixedDraw() {
        var fixed = new TokenModel(500, 500, 50, 50, 0.3, 100);
        assertEquals(500 + 100 / 50.0 * 1000, fixed.latencyMs(new SplittableRandom(1), 100));
    }
}
