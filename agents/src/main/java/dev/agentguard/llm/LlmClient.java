package dev.agentguard.llm;

/**
 * The LLM an agent calls (FR-A04, FR-A05). Calls block for the call's latency; agents run them on
 * virtual threads.
 *
 * <p>{@code answer} is what the simulated model writes: the deterministic template over the values
 * the agent read (FR-A07), built by the workload. A real model would ignore it and generate.
 */
public interface LlmClient {

    /** A full generation of about {@code outputTokens} tokens for {@code prompt}. */
    Completion complete(CallKey key, String prompt, int outputTokens, String answer) throws InterruptedException;

    /** A revision of {@code previous} after the fields described by {@code diff} changed (§9.4). */
    Completion rebase(CallKey key, Completion previous, String diff, String answer) throws InterruptedException;
}
