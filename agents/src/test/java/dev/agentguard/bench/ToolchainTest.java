package dev.agentguard.bench;

import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

/** Proves the JUnit wiring runs and the build targets Java 21+ (NFR-PORT-03). */
class ToolchainTest {

    @Test
    void runsOnJava21OrNewer() {
        int feature = Runtime.version().feature();
        assertTrue(feature >= 21, "expected Java 21 or newer, got " + feature);
    }
}
