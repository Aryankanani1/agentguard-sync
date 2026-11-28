package dev.agentguard.client.dto;

import com.fasterxml.jackson.annotation.JsonValue;

/** A field holds one JSON value or an append-only list of strings (DESIGN.md §2). */
public enum Kind {
    SCALAR("scalar"),
    LOG("log");

    private final String wire;

    Kind(String wire) {
        this.wire = wire;
    }

    @JsonValue
    public String wire() {
        return wire;
    }
}
