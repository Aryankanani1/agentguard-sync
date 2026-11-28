package dev.agentguard.client.dto;

import java.util.Map;

/** 200 body of a commit (§3.4). {@code stale}: the read set was out of date (FR-S11). */
public record CommitResponse(
        boolean committed, long recordVersion, long incarnation, Map<String, Long> fieldVersions, boolean stale)
        implements CommitOutcome {}
