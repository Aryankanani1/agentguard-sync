package dev.agentguard.client.dto;

import java.util.Map;

/** 200 body of {@code GET /records/{id}} (§3.3): every value comes from one snapshot. */
public record RecordView(String id, long recordVersion, long incarnation, Map<String, FieldView> fields) {}
