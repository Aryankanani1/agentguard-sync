package dev.agentguard.client.dto;

/** What a commit returns: committed (200), or a version conflict (409) to retry or rebase. */
public sealed interface CommitOutcome permits CommitResponse, ConflictResponse {}
