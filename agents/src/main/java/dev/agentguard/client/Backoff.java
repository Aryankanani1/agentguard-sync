package dev.agentguard.client;

import java.util.SplittableRandom;

/**
 * Retries of 429 and 503 (ADR-022): safe, because the server refused before applying anything.
 * Retry {@code n} (0-based) waits {@code max(retryAfter, U(0, min(cap, base × 2^n)))} ms: capped
 * exponential backoff with full jitter that never undercuts the server's {@code Retry-After}.
 * Draws are seeded: draw {@code k} of a client comes from {@code SplittableRandom(seed + k)}.
 */
public record Backoff(int maxRetries, long baseMs, long capMs, long seed) {

    public static final Backoff DEFAULT = new Backoff(5, 25, 1_000, 0);

    /** No retries: every 429/503 throws at once. */
    public static final Backoff NONE = new Backoff(0, 0, 0, 0);

    public Backoff {
        if (maxRetries < 0 || baseMs < 0 || capMs < baseMs) {
            throw new IllegalArgumentException("need retries >= 0 and 0 <= base <= cap");
        }
    }

    public long delayMs(int retry, long retryAfterMs, double unit) {
        long ceiling = Math.min(capMs, baseMs * (1L << Math.min(retry, 30)));
        return Math.max(retryAfterMs, (long) (unit * ceiling));
    }

    /** The {@code k}-th uniform draw in [0, 1). */
    public double unit(long k) {
        return new SplittableRandom(seed + k).nextDouble();
    }
}
