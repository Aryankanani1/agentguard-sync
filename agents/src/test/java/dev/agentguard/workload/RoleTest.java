package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.List;
import org.junit.jupiter.api.Test;

/** The role table of DESIGN.md §9.1 (FR-A03). */
class RoleTest {

    @Test
    void rolesAreAssignedRoundRobinInTheDesignOrder() {
        var roles = java.util.stream.IntStream.range(0, 7).mapToObj(Role::forAgent).toList();
        assertEquals(List.of(Role.EMAIL, Role.BILLING, Role.TIER, Role.ENRICHMENT, Role.NOTES, Role.EMAIL, Role.BILLING), roles);
        assertEquals("email-0", Role.forAgent(0).agentId(0));
        assertEquals("billing-6", Role.forAgent(6).agentId(6));
    }

    @Test
    void readAndWriteSetsMatchTheTable() {
        assertEquals(List.of("name", "tier", "balance"), Role.EMAIL.readSet());
        assertEquals(List.of("last_email_draft", "notes"), Role.EMAIL.writeSet());
        assertEquals(List.of("tier", "balance", "lifetime_value"), Role.BILLING.readSet());
        assertEquals(List.of("balance", "lifetime_value"), Role.BILLING.writeSet());
        assertEquals(List.of("balance", "lifetime_value"), Role.TIER.readSet());
        assertEquals(List.of("tier"), Role.TIER.writeSet());
        assertEquals(List.of("name", "email", "phone"), Role.ENRICHMENT.readSet());
        assertEquals(List.of("email", "phone"), Role.ENRICHMENT.writeSet());
        assertEquals(List.of("name"), Role.NOTES.readSet());
        assertEquals(List.of("notes"), Role.NOTES.writeSet());
        assertEquals(List.of(500, 150, 150, 200, 200),
                java.util.Arrays.stream(Role.values()).map(Role::baseOutputTokens).toList());
    }

    @Test
    void aGetFetchesTheReadSetAndTheWrittenScalarsButNoLog() {
        assertEquals(List.of("name", "tier", "balance", "last_email_draft"), Role.EMAIL.fieldsToFetch());
        assertEquals(List.of("tier", "balance", "lifetime_value"), Role.BILLING.fieldsToFetch());
        assertEquals(List.of("balance", "lifetime_value", "tier"), Role.TIER.fieldsToFetch());
        assertEquals(List.of("name", "email", "phone"), Role.ENRICHMENT.fieldsToFetch());
        assertEquals(List.of("name"), Role.NOTES.fieldsToFetch());
    }
}
