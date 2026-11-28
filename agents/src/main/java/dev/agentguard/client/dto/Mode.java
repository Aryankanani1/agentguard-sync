package dev.agentguard.client.dto;

import com.fasterxml.jackson.annotation.JsonValue;

/** How a commit is validated (DESIGN.md §5). */
public enum Mode {
    UNCHECKED("unchecked"),
    RECORD("record"),
    FIELD("field"),
    LEASE("lease");

    private final String wire;

    Mode(String wire) {
        this.wire = wire;
    }

    @JsonValue
    public String wire() {
        return wire;
    }
}
