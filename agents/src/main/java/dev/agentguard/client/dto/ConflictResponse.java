package dev.agentguard.client.dto;

import java.util.List;

/** 409 {@code version_conflict} body of a commit (§3.4). */
public record ConflictResponse(
        boolean committed, String error, long recordVersion, long incarnation, List<ConflictEntry> conflicts)
        implements CommitOutcome {}
