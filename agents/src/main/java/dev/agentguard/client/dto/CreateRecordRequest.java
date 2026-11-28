package dev.agentguard.client.dto;

import java.util.Map;

/** Body of {@code POST /records} (§3.2). */
public record CreateRecordRequest(String id, Map<String, FieldInit> fields) {}
