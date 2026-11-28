package dev.agentguard.bench;

/** I1–I4 (REQUIREMENTS.md §6). {@code balanceDrift}: Σ |I1 balance difference| over records, cents. */
public record Invariants(boolean i1, boolean i2, boolean i3, boolean i4, long balanceDrift, String details) {}
