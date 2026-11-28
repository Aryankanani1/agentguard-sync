package dev.agentguard.client.dto;

/** 423 {@code locked} body (§3.5): who holds the lease and when to try again. */
public record LockedResponse(String error, String message, String heldBy, long retryAfterMs)
        implements LeaseOutcome {}
