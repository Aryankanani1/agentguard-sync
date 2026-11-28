package dev.agentguard.bench;

import static dev.agentguard.bench.ResultsFixture.billing;
import static dev.agentguard.bench.ResultsFixture.committed;
import static dev.agentguard.bench.ResultsFixture.failed;
import static dev.agentguard.bench.ResultsFixture.notes;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

import dev.agentguard.client.dto.Op;
import java.util.List;
import org.junit.jupiter.api.Test;

/** The metric definitions of DESIGN.md §11. */
class MetricsCollectorTest {

    private static final List<Op> OPS = List.of(Op.append("notes", "x"));
    // Wall ms: tasks of 100, 200 (2 attempts) and 400 ms, and one failed task; first start 0, last end 500.
    private static final List<dev.agentguard.strategy.TaskResult> RESULTS = List.of(
            committed(notes(0), OPS, 0, 100, 1, 2),
            committed(notes(1), OPS, 100, 300, 2, 3),
            committed(billing(0, 10), OPS, 50, 450, 1, 4),
            failed(billing(1, 10), 0, 500));

    @Test
    void countsTokensRetriesAndTimesInSimulatedSeconds() {
        RunMetrics m = MetricsCollector.collect(RESULTS, 0.1, 0, null);
        assertEquals(4, m.tasks());
        assertEquals(3, m.committed());
        assertEquals(1, m.failed());
        assertEquals(3, m.commits());
        assertEquals(1 + 6, m.conflicts());
        assertEquals(1 + 5, m.retries(), "attempts - 1, failed task included");
        assertEquals(1 + 5, m.fullRegens(), "full calls beyond each task's first");
        assertEquals(3 * 100 + 600, m.inputTokens());
        assertEquals(3 * 50 + 300, m.outputTokens());
        assertEquals(1350, m.tokensTotal());
        assertEquals(5.0, m.makespanS(), 1e-9, "500 ms wall / time scale 0.1");
        assertEquals(2.0, m.ttcP50S(), 1e-9, "nearest rank: ceil(0.5 x 3) = 2nd of 1, 2, 4 s");
        assertEquals(4.0, m.ttcP95S(), 1e-9);
        assertEquals(4.0, m.ttcP99S(), 1e-9);
        assertEquals(7 / 4.0, m.conflictsPerTask(), 1e-9);
        assertEquals((10 + 20 + 40) / 1200.0, m.serverTimeShare(), 1e-9, "http / task time, wall");
        assertNull(m.tokenCostRatio(), "no S0 baseline");
        assertNull(m.speedup());
    }

    @Test
    void ratiosUseTheS0Baseline() {
        RunMetrics m = MetricsCollector.collect(RESULTS, 0.1, 0, new MetricsCollector.Baseline(900, 10.0));
        assertEquals(1350 / 900.0, m.tokenCostRatio(), 1e-9);
        assertEquals(10.0 / 5.0, m.speedup(), 1e-9);
    }

    @Test
    void nearestRankPercentiles() {
        double[] v = new double[100];
        for (int i = 0; i < 100; i++) {
            v[i] = 100 - i;
        }
        assertEquals(50, MetricsCollector.percentile(v, 0.50));
        assertEquals(95, MetricsCollector.percentile(v, 0.95));
        assertEquals(100, MetricsCollector.percentile(v, 1.0));
        assertEquals(Double.NaN, MetricsCollector.percentile(new double[0], 0.5));
    }
}
