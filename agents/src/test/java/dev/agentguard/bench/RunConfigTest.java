package dev.agentguard.bench;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.llm.LlmMode;
import java.util.List;
import org.junit.jupiter.api.Test;

/** `run` flags of FR-B01. */
class RunConfigTest {

    @Test
    void defaultsApplyToEverythingButTheStrategy() {
        RunConfig c = RunConfig.parse(List.of("--strategy", "OCC_FIELD"));
        assertEquals("OCC_FIELD", c.strategy());
        assertEquals(4, c.agents());
        assertEquals(1, c.records());
        assertEquals(8, c.tasksPerAgent());
        assertEquals(1, c.seed());
        assertEquals(0.05, c.timeScale());
        assertEquals(0.3, c.model().rebaseOutputRatio());
        assertEquals(300, c.model().ttftMinMs());
        assertEquals(LlmMode.SIMULATED, c.llm());
        assertEquals("http://127.0.0.1:8080", c.url().toString());
        assertEquals("results", c.out().toString());
        assertEquals(0, c.clientCacheSize(), "cache off by default");
    }

    @Test
    void clientCacheSizeIsParsed() {
        assertEquals(64, RunConfig.parse(List.of("--strategy", "SERIAL", "--client-cache-size", "64")).clientCacheSize());
        assertThrows(IllegalArgumentException.class,
                () -> RunConfig.parse(List.of("--strategy", "SERIAL", "--client-cache-size", "-1")));
    }

    @Test
    void parsesTheDoneWhenCommandLine() {
        RunConfig c = RunConfig.parse(List.of("--strategy", "OCC_FIELD_REBASE", "--agents", "4", "--records", "1",
                "--tasks-per-agent", "4", "--seed", "1", "--time-scale=0.01", "--rebase-ratio", "0.5"));
        assertEquals(4, c.tasksPerAgent());
        assertEquals(0.01, c.timeScale());
        assertEquals(0.5, c.model().rebaseOutputRatio());
    }

    @Test
    void rejectsBadInput() {
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of()), "strategy is required");
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy", "OCC")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy", "LWW", "--agents", "0")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy", "LWW", "--time-scale", "0")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy", "LWW", "--colour", "red")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(List.of("--strategy", "LWW", "--rebase-ratio", "2")));
    }

    @Test
    void realLlmFlagsHaveCheapSafeDefaultsAndNeedRealTime() {
        RunConfig c = RunConfig.parse(List.of("--strategy", "OCC_FIELD_REBASE", "--llm", "real", "--time-scale", "1"));
        assertEquals(LlmMode.REAL, c.llm());
        assertEquals("claude-haiku-4-5-20251001", c.real().model());
        assertEquals(2.00, c.real().budgetUsd());
        assertEquals(1.00, c.real().priceInPerMTok());
        assertEquals(5.00, c.real().priceOutPerMTok());
        assertThrows(IllegalArgumentException.class,
                () -> RunConfig.parse(List.of("--strategy", "LWW", "--llm", "real")), "a real model runs in real time");
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(
                List.of("--strategy", "LWW", "--llm", "real", "--time-scale", "1", "--llm-provider", "openai")));
        assertThrows(IllegalArgumentException.class, () -> RunConfig.parse(
                List.of("--strategy", "LWW", "--llm", "real", "--time-scale", "1", "--budget-usd", "0")));
    }

    @Test
    void helpListsEveryFlagWithItsDefault() {
        String help = RunConfig.help();
        for (String flag : List.of("--strategy", "--agents", "--records", "--tasks-per-agent", "--seed", "--time-scale",
                "--ttft-min-ms", "--ttft-max-ms", "--tps-min", "--tps-max", "--rebase-ratio", "--llm", "--url", "--out",
                "--client-cache-size", "--llm-provider", "--llm-model", "--budget-usd", "--price-in-per-mtok",
                "--price-out-per-mtok")) {
            assertTrue(help.contains(flag), flag);
        }
        assertTrue(help.contains("(default: 0.05)"), help);
        assertTrue(help.contains("(required)"), help);
    }
}
