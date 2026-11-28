package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.Kind;
import java.util.List;
import org.junit.jupiter.api.Test;

/** Deterministic initial customers (FR-A03, NFR-REP-02). */
class SeedDataTest {

    @Test
    void customersAreDeterministicPerSeedAndIndex() {
        assertEquals(SeedData.customers(1, 4), SeedData.customers(1, 4));
        assertNotEquals(SeedData.customers(1, 4), SeedData.customers(2, 4));
        assertEquals(List.of("cust-1", "cust-2", "cust-3"),
                SeedData.customers(1, 3).stream().map(SeedData.Customer::id).toList());
    }

    @Test
    void valuesAreFictionalAndInRange() {
        for (var c : SeedData.customers(7, 200)) {
            assertTrue(c.email().endsWith("@example.com"), c.email());
            assertTrue(c.phone().matches("\\+1-555-01\\d\\d"), c.phone());
            assertTrue(c.balance() >= 0 && c.balance() < 100_000, c.toString());
            assertTrue(c.lifetimeValue() >= 0 && c.lifetimeValue() < 60_000, c.toString());
            assertEquals(OpsBuilder.tierFor(c.balance(), c.lifetimeValue()), c.tier());
        }
    }

    @Test
    void fieldsHaveTheDesignKindsAndAnEmptyDraftAndLog() {
        var fields = SeedData.customer(1, 1).fields();
        assertEquals(List.of("name", "email", "phone", "tier", "balance", "lifetime_value", "last_email_draft", "notes"),
                List.copyOf(fields.keySet()));
        assertEquals(Kind.LOG, fields.get("notes").kind());
        assertEquals(List.of(), fields.get("notes").value());
        assertEquals("", fields.get("last_email_draft").value());
        assertEquals(Kind.SCALAR, fields.get("balance").kind());
    }
}
