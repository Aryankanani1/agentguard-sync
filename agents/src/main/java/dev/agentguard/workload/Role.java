package dev.agentguard.workload;

import java.util.LinkedHashSet;
import java.util.List;

/**
 * The five CRM roles of DESIGN.md §9.1 (FR-A03), assigned round-robin in this order, so two
 * agents already conflict: email reads {@code balance}, billing writes it.
 */
public enum Role {
    EMAIL("email",
            List.of(SeedData.NAME, SeedData.TIER, SeedData.BALANCE),
            List.of(SeedData.LAST_EMAIL_DRAFT, SeedData.NOTES), 500,
            "Draft a short email to the customer that states their tier and balance."),
    BILLING("billing",
            List.of(SeedData.TIER, SeedData.BALANCE, SeedData.LIFETIME_VALUE),
            List.of(SeedData.BALANCE, SeedData.LIFETIME_VALUE), 150,
            "Decide this cycle's balance adjustment in cents."),
    TIER("tier",
            List.of(SeedData.BALANCE, SeedData.LIFETIME_VALUE),
            List.of(SeedData.TIER), 150,
            "Assign the loyalty tier (bronze, silver, gold, platinum) from the balance and lifetime value."),
    ENRICHMENT("enrichment",
            List.of(SeedData.NAME, SeedData.EMAIL, SeedData.PHONE),
            List.of(SeedData.EMAIL, SeedData.PHONE), 200,
            "Verify and normalise the contact details."),
    NOTES("notes",
            List.of(SeedData.NAME),
            List.of(SeedData.NOTES), 200,
            "Write a short follow-up note for the account.");

    private final String wire;
    private final List<String> readSet;
    private final List<String> writeSet;
    private final int baseOutputTokens;
    private final String instruction;

    Role(String wire, List<String> readSet, List<String> writeSet, int baseOutputTokens, String instruction) {
        this.wire = wire;
        this.readSet = readSet;
        this.writeSet = writeSet;
        this.baseOutputTokens = baseOutputTokens;
        this.instruction = instruction;
    }

    public static Role forAgent(int agentIndex) {
        return values()[agentIndex % values().length];
    }

    /** {@code "<role>-<agent index>"}, e.g. {@code email-0}, {@code billing-6}. */
    public String agentId(int agentIndex) {
        return wire + "-" + agentIndex;
    }

    public String wire() {
        return wire;
    }

    /** The fields in the prompt; sent as the commit's {@code read_set}. */
    public List<String> readSet() {
        return readSet;
    }

    public List<String> writeSet() {
        return writeSet;
    }

    public int baseOutputTokens() {
        return baseOutputTokens;
    }

    public String instruction() {
        return instruction;
    }

    /** What a GET asks for: the read set, then the written scalars (for their versions); never the log. */
    public List<String> fieldsToFetch() {
        var fields = new LinkedHashSet<>(readSet);
        fields.addAll(writeSet);
        fields.remove(SeedData.NOTES);
        return List.copyOf(fields);
    }
}
