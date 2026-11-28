package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;

import org.junit.jupiter.api.Test;

/** hash64 = FNV-1a 64 + splitmix64 finalizer (DESIGN.md §16.4); vectors computed independently in Python. */
class SeedsTest {

    @Test
    void matchesIndependentlyComputedVectors() {
        assertEquals(0xf52a15e9a9b5e89bL, Seeds.hash64(new byte[0]));
        assertEquals(0x02c0bdbf481420f8L, Seeds.hash64("a".getBytes(java.nio.charset.StandardCharsets.UTF_8)));
        // Parts are joined with the unit separator U+001F.
        assertEquals(0x29fe1097f2e73658L, Seeds.of("1", "email-0", "3", "full", "1"));
    }

    @Test
    void partBoundariesMatter() {
        assertNotEquals(Seeds.of("ab", "c"), Seeds.of("a", "bc"));
    }
}
