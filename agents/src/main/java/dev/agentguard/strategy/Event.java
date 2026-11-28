package dev.agentguard.strategy;

import java.util.Map;

/**
 * One line of a run's event log (DESIGN.md §10: every LLM call and every attempt). {@code tMs} is
 * wall-clock milliseconds since the run started; {@code attempt} is 0 before the first attempt.
 */
public record Event(double tMs, String agent, int task, int attempt, String type, Map<String, Object> data) {}
