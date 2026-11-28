package dev.agentguard.client.dto;

/** What a lease request returns: granted (200), or held by another agent (423 {@code locked}). */
public sealed interface LeaseOutcome permits LeaseResponse, LockedResponse {}
