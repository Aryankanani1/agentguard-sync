package dev.agentguard.client.dto;

import tools.jackson.databind.JsonNode;

/**
 * One field of a {@link RecordView}: the scalar, or the last {@code log_tail} log items.
 * {@code length} is the full log length, {@code null} for scalars.
 */
public record FieldView(Kind kind, JsonNode value, Long length, long version, String updatedBy) {}
