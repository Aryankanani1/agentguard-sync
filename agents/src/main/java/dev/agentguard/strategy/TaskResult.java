package dev.agentguard.strategy;

import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.workload.TaskSpec;

/**
 * How one task went. Times are {@link System#nanoTime()} values (wall clock; divide by the time
 * scale for simulated time). {@code request}/{@code response} are the committed ones (ledger,
 * FR-A08), {@code null} for a failed task. Tokens include every call, also of failed tasks.
 */
public record TaskResult(
        TaskSpec task,
        boolean committed,
        int attempts,
        int conflicts,
        int fullCalls,
        int rebaseCalls,
        long inputTokens,
        long outputTokens,
        long startNs,
        long endNs,
        long leaseWaitNs,
        long httpNs,
        CommitRequest request,
        CommitResponse response) {}
