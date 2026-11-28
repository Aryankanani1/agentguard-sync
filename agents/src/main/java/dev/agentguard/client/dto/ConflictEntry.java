package dev.agentguard.client.dto;

import tools.jackson.databind.JsonNode;

/**
 * One mismatched version in a 409. {@code currentValue} is {@code null} when the server sent none
 * ({@link #WHOLE_RECORD}, {@link #INCARNATION}, a missing field) and a JSON-null node for a null scalar.
 */
public record ConflictEntry(
        String field, long expectedVersion, long currentVersion, JsonNode currentValue, String updatedBy) {

    /** {@code record} mode: the record version changed. */
    public static final String WHOLE_RECORD = "*";

    /** The versions came from another incarnation: re-read, there is nothing to rebase on (ADR-021). */
    public static final String INCARNATION = "@incarnation";
}
