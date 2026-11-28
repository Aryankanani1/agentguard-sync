package dev.agentguard.client.dto;

/** 201 body of {@code POST /records} (§3.2). */
public record CreateRecordResponse(String id, long recordVersion, long incarnation) {}
