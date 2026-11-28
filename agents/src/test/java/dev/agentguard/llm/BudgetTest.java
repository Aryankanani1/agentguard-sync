package dev.agentguard.llm;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.Test;

/** The spend cap of NFR-COST-02 with configurable, illustrative prices (NFR-COST-03). */
class BudgetTest {

    @Test
    void costUsesThePricePerMillionTokens() {
        var b = new Budget(2.00, 1.00, 5.00);
        assertEquals(1.00 + 5.00, b.cost(1_000_000, 1_000_000), 1e-12);
        assertEquals(0.000_105, b.cost(30, 15), 1e-12);
    }

    @Test
    void aCallIsRefusedWhenItsWorstCaseCouldCrossTheCap() {
        var b = new Budget(0.01, 1.00, 5.00); // worst case of one call below: 1000 in + 1000 out = 0.006
        var first = b.reserve(1000, 1000);
        assertThrows(Budget.BudgetExceededException.class, () -> b.reserve(1000, 1000), "0.006 + 0.006 > 0.01");
        b.settle(first, 100, 200); // the call actually used 0.0011
        assertEquals(0.0011, b.spentUsd(), 1e-12);
        b.reserve(1000, 1000); // 0.0011 + 0.006 <= 0.01 now
    }

    @Test
    void aFailedCallKeepsItsWholeReservationAsSpent() {
        var b = new Budget(1.00, 1.00, 5.00);
        var r = b.reserve(1000, 1000);
        b.settleFailed(r);
        assertEquals(0.006, b.spentUsd(), 1e-12, "conservative: we may have been billed");
    }

    @Test
    void sixteenThreadsNeverReserveBeyondTheCap() throws Exception {
        var b = new Budget(0.06, 1.00, 5.00); // room for exactly 10 calls of 0.006
        var granted = new AtomicInteger();
        try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            for (int t = 0; t < 16; t++) {
                executor.submit(() -> {
                    for (int i = 0; i < 5; i++) {
                        try {
                            b.reserve(1000, 1000);
                            granted.incrementAndGet();
                        } catch (Budget.BudgetExceededException e) {
                            // expected once the cap is reached
                        }
                    }
                });
            }
        }
        assertEquals(10, granted.get());
    }

    @Test
    void rejectsImpossibleSettings() {
        assertThrows(IllegalArgumentException.class, () -> new Budget(0, 1, 5));
        assertThrows(IllegalArgumentException.class, () -> new Budget(2, -1, 5));
        assertTrue(new Budget(2, 0, 0).cost(1_000, 1_000) == 0);
    }
}
