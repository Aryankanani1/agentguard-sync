package dev.agentguard.client.dto;

/** Body of {@code POST /records/{id}/lease} (§3.5). */
public record LeaseRequest(String agentId, long ttlMs) {}
