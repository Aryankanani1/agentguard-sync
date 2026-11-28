package dev.agentguard.bench;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.strategy.Strategy;
import java.net.URI;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;
import java.util.stream.Collectors;
import org.junit.jupiter.api.Test;

/** The presets of DESIGN.md §13 and their run order (FR-B04). */
class MatrixTest {

    private static List<RunConfig> plan(String preset) {
        return Matrix.plan(Matrix.preset(preset), URI.create("http://127.0.0.1:8080"), Path.of("out"));
    }

    @Test
    void quickIs12RunsOverTwoAgentCounts() {
        List<RunConfig> quick = plan("quick");
        assertEquals(12, quick.size());
        assertEquals(Set.of(2, 8), quick.stream().map(RunConfig::agents).collect(Collectors.toSet()));
        assertTrue(quick.stream().allMatch(c -> c.records() == 1 && c.seed() == 1 && c.tasksPerAgent() == 8
                && c.timeScale() == 0.05));
    }

    @Test
    void fullIs144RunsOverEveryAxis() {
        List<RunConfig> full = plan("full");
        assertEquals(144, full.size());
        assertEquals(Set.of(2, 4, 8, 16), full.stream().map(RunConfig::agents).collect(Collectors.toSet()));
        assertEquals(Set.of(1, 4), full.stream().map(RunConfig::records).collect(Collectors.toSet()));
        assertEquals(Set.of(1L, 2L, 3L), full.stream().map(RunConfig::seed).collect(Collectors.toSet()));
    }

    @Test
    void everyGroupRunsS0FirstThenS1ToS5() {
        List<RunConfig> full = plan("full");
        for (int g = 0; g < full.size(); g += 6) {
            var group = full.subList(g, g + 6);
            assertEquals(Strategy.NAMES, group.stream().map(RunConfig::strategy).toList(), "group at " + g);
            assertEquals(1, group.stream().map(c -> List.of(c.seed(), c.agents(), c.records())).distinct().count());
        }
    }

    @Test
    void unknownPresetIsRejected() {
        assertThrows(IllegalArgumentException.class, () -> Matrix.preset("medium"));
    }
}
