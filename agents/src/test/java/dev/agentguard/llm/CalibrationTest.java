package dev.agentguard.llm;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** The rebase calibration (FR-B10) against a fake model: forced conflicts, ratios, CSV. */
class CalibrationTest {

    @TempDir
    Path dir;

    @Test
    void measuresBothRebaseStylesAgainstTheFullGenerationOnEveryTask() throws Exception {
        // Full: 400 out; whole-text rebase: 360 out; edits-only rebase: 60 out.
        var fake = new FakeChatModel(p -> p.contains("only the sentences that change") ? new FakeChatModel.Reply("e", 450, 60)
                : p.contains("complete revised text") ? new FakeChatModel.Reply("r", 450, 360)
                : new FakeChatModel.Reply("f", 50, 400));
        var budget = new Budget(2.00, 1.00, 5.00);
        Calibration.Result r = Calibration.run(new LangChainLlm(fake, budget), budget, 1, 10, dir);
        assertEquals(10, r.tasks());
        assertEquals(30, fake.prompts.size(), "3 calls per task");
        assertEquals(0.9, r.rebaseRatio(), 1e-12);
        assertEquals(0.15, r.editsRatio(), 1e-12);
        assertEquals(budget.spentUsd(), r.spentUsd(), 1e-12);
        List<String> lines = Files.readAllLines(dir.resolve("calibration.csv"));
        assertEquals(11, lines.size());
        assertTrue(lines.getFirst().startsWith("task,role,changed_field,full_in,full_out,rebase_in,rebase_out,edits_in,edits_out"), lines.getFirst());
    }

    @Test
    void everyTaskForcesAConflictOnOneOfItsReadFields() throws Exception {
        var fake = new FakeChatModel(p -> new FakeChatModel.Reply("x", 10, 10));
        var budget = new Budget(2.00, 1.00, 5.00);
        Calibration.run(new LangChainLlm(fake, budget), budget, 1, 5, dir);
        // Calls 1, 4, 7, ... are rebases; each names a changed field with old -> new.
        for (int task = 0; task < 5; task++) {
            String rebase = fake.prompts.get(task * 3 + 1);
            assertTrue(rebase.matches("(?s).*\\n[a-z_]+: .+ -> .+\\n.*"), rebase);
        }
    }
}
