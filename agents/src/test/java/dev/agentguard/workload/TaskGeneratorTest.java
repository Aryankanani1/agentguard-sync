package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.HashSet;
import org.junit.jupiter.api.Test;

/** Task generation of DESIGN.md §9.2: one seeded RNG per (seed, agent, task) (NFR-REP-02). */
class TaskGeneratorTest {

    @Test
    void theTaskListForASeedIsIdenticalEveryTime() {
        // Generation takes no strategy input, so S0-S5 get this same list.
        assertEquals(TaskGenerator.all(1, 8, 8, 4), TaskGenerator.all(1, 8, 8, 4));
        assertNotEquals(TaskGenerator.all(1, 8, 8, 4), TaskGenerator.all(2, 8, 8, 4));
    }

    @Test
    void anAgentsTasksDoNotDependOnHowManyOtherAgentsRun() {
        assertEquals(TaskGenerator.forAgent(1, 3, 8, 4), TaskGenerator.all(1, 4, 8, 4).stream()
                .filter(t -> t.agentIndex() == 3).toList());
        assertEquals(TaskGenerator.forAgent(1, 3, 8, 4), TaskGenerator.all(1, 16, 8, 4).stream()
                .filter(t -> t.agentIndex() == 3).toList());
    }

    @Test
    void drawsStayInTheirRanges() {
        var records = new HashSet<String>();
        for (TaskSpec t : TaskGenerator.all(1, 16, 50, 4)) {
            records.add(t.recordId());
            int base = t.role().baseOutputTokens();
            assertTrue(t.outputTokens() >= Math.round(base * 0.8) && t.outputTokens() <= Math.round(base * 1.2), t.toString());
            if (t.role() == Role.BILLING) {
                assertTrue(Math.abs(t.billingDelta()) <= 5_000, t.toString());
            } else {
                assertEquals(0, t.billingDelta(), t.toString());
            }
            assertEquals(t.role().agentId(t.agentIndex()), t.agentId());
        }
        assertEquals(java.util.Set.of("cust-1", "cust-2", "cust-3", "cust-4"), records);
        assertTrue(TaskGenerator.all(1, 2, 8, 1).stream().allMatch(t -> t.recordId().equals("cust-1")));
    }

    @Test
    void allIsInRoundOrderAndHasEveryTask() {
        var all = TaskGenerator.all(1, 3, 2, 1);
        assertEquals(6, all.size());
        assertEquals(java.util.List.of(0, 1, 2, 0, 1, 2), all.stream().map(TaskSpec::agentIndex).toList());
        assertEquals(java.util.List.of(0, 0, 0, 1, 1, 1), all.stream().map(TaskSpec::taskIndex).toList());
    }

    @Test
    void rejectsEmptyConfigurations() {
        assertThrows(IllegalArgumentException.class, () -> TaskGenerator.all(1, 0, 8, 1));
        assertThrows(IllegalArgumentException.class, () -> TaskGenerator.all(1, 2, 8, 0));
        assertThrows(IllegalArgumentException.class, () -> TaskGenerator.all(1, 2, -1, 1));
    }

    @Test
    void printsTheFirstTenTasksForSeed1With8Agents() {
        for (TaskSpec t : TaskGenerator.all(1, 8, 8, 4).subList(0, 10)) {
            System.out.printf("EVIDENCE task agent=%s task=%d record=%s output_tokens=%d billing_delta=%d%n",
                    t.agentId(), t.taskIndex(), t.recordId(), t.outputTokens(), t.billingDelta());
        }
    }
}
