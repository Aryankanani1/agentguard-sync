package dev.agentguard.client.dto;

/** 200 body of a lease request (§3.5). */
public record LeaseResponse(String leaseId, long expiresAtMs) implements LeaseOutcome {}
