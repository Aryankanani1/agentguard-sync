package dev.agentguard.llm;

/** One LLM call's result: the text, its token counts, and its latency in simulated milliseconds (before time scaling). */
public record Completion(String text, int inputTokens, int outputTokens, double latencyMs) {}
