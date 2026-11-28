package dev.agentguard.bench;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.junit.jupiter.api.Test;

/** CLI dispatch and exit codes, without a server. */
class MainTest {

    private final ByteArrayOutputStream out = new ByteArrayOutputStream();
    private final ByteArrayOutputStream err = new ByteArrayOutputStream();

    private int main(String... args) {
        return Main.run(List.of(args), new PrintStream(out, true, StandardCharsets.UTF_8),
                new PrintStream(err, true, StandardCharsets.UTF_8));
    }

    @Test
    void runHelpPrintsEveryFlagAndExits0() {
        assertEquals(0, main("run", "--help"));
        assertEquals(RunConfig.help(), out.toString(StandardCharsets.UTF_8));
    }

    @Test
    void badUsageExits2WithAMessage() {
        assertEquals(2, main());
        assertEquals(2, main("bench"));
        assertEquals(2, main("run", "--strategy", "OCC_FIELD", "--agents", "zero"));
        assertTrue(err.toString(StandardCharsets.UTF_8).contains("--agents must be an integer"), err.toString());
    }

    @Test
    void matrixHelpAndBadPreset() {
        assertEquals(0, main("matrix", "--help"));
        assertTrue(out.toString(StandardCharsets.UTF_8).contains("--preset"), out.toString());
        assertEquals(2, main("matrix", "--preset", "medium"));
        assertEquals(2, main("matrix"));
    }

    @Test
    void calibrateHelpAndBadFlagsNeverReachTheProvider() {
        assertEquals(0, main("calibrate", "--help"));
        assertTrue(out.toString(StandardCharsets.UTF_8).contains("ANTHROPIC_API_KEY"));
        assertEquals(2, main("calibrate", "--tasks", "0"));
        assertEquals(2, main("calibrate", "--budget-usd", "0"));
        assertEquals(2, main("calibrate", "--colour", "red"));
        assertEquals(2, main("calibrate", "--tasks"));
    }

    @Test
    void anUnreachableServerFailsTheRunWithExit1() {
        assertEquals(1, main("run", "--strategy", "LWW", "--url", "http://127.0.0.1:9", "--out", "target/main-test"));
        assertTrue(err.toString(StandardCharsets.UTF_8).startsWith("run failed:"), err.toString());
    }
}
