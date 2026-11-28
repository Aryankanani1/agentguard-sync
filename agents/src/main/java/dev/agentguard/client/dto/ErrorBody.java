package dev.agentguard.client.dto;

/** Body of every error except 409 {@code version_conflict} (§3.7). */
public record ErrorBody(String error, String message) {}
