package dev.agentguard.client.dto;

/** {@code GET /stats} body (§3.6); {@code rateLimitedTotal} from T4.3, 0 when the limiter is off. */
public record StatsResponse(
        ModeCounts commitsTotal,
        CheckedModeCounts conflictsTotal,
        long casRetriesTotal,
        long staleCommitsTotal,
        LeaseStats leases,
        long records,
        long walBytes,
        long rateLimitedTotal) {

    public record ModeCounts(long unchecked, long record, long field, long lease) {}

    /** Only {@code record} and {@code field} mode can conflict. */
    public record CheckedModeCounts(long record, long field) {}

    public record LeaseStats(long granted, long denied, long expired) {}
}
