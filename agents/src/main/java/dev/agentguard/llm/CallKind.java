package dev.agentguard.llm;

/** A full generation or a cheaper rebase (DESIGN.md §9.3–9.4); part of every call's seed. */
public enum CallKind {
    FULL("full"),
    REBASE("rebase");

    private final String wire;

    CallKind(String wire) {
        this.wire = wire;
    }

    public String wire() {
        return wire;
    }
}
