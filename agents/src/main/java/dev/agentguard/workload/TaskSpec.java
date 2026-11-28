package dev.agentguard.workload;

/**
 * One task of one agent (DESIGN.md §9.2). {@code billingDelta} is the billing role's "decision"
 * in cents (0 for other roles); on a rebase it is kept and re-applied to the new balance.
 */
public record TaskSpec(
        int agentIndex, String agentId, Role role, int taskIndex, String recordId, int outputTokens, long billingDelta) {}
