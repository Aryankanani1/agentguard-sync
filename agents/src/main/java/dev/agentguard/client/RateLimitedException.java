package dev.agentguard.client;

/**
 * A 429 {@code rate_limited} that was still there after the {@link Backoff} retries (§16.3):
 * the server refused the commit before applying anything, so it is safe to retry after
 * {@code retryAfterMs}.
 */
public final class RateLimitedException extends ApiException {

    private final long retryAfterMs;

    public RateLimitedException(long retryAfterMs, String body) {
        super(429, "rate_limited", body);
        this.retryAfterMs = retryAfterMs;
    }

    public long retryAfterMs() {
        return retryAfterMs;
    }
}
