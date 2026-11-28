package dev.agentguard.strategy;

import dev.agentguard.client.RecordApi;
import dev.agentguard.llm.LlmClient;

/** What every task of a run shares. {@code runStartNs} is {@link System#nanoTime()} at the run's start. */
public record TaskContext(
        RecordApi api, LlmClient llm, long seed, double timeScale, RetryPolicy retry, EventSink events, long runStartNs) {}
