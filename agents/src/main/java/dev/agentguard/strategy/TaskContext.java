package dev.agentguard.strategy;

import dev.agentguard.client.RecordApi;
import dev.agentguard.llm.LlmClient;

/**
 * What every task of a run shares. {@code agents} is the run's agent count (S0's round order);
 * {@code runStartNs} is {@link System#nanoTime()} at the run's start.
 */
public record TaskContext(
        RecordApi api, LlmClient llm, long seed, int agents, double timeScale, RetryPolicy retry, EventSink events,
        long runStartNs) {}
