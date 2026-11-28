package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.CallKey;
import dev.agentguard.llm.Completion;
import dev.agentguard.llm.SimulatedLlm;
import dev.agentguard.llm.TokenModel;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

/** Ops come from the role, the generated output and the values read (FR-A03). */
class OpsBuilderTest {

    private static final SeedData.Customer CUSTOMER = SeedData.customer(1, 1);

    private static List<Op> opsFor(TaskSpec task, RecordView view) throws InterruptedException {
        Completion c = new SimulatedLlm(TokenModel.DEFAULT, 0).complete(
                new CallKey(1, task.agentId(), task.taskIndex(), 1), PromptBuilder.prompt(task, view),
                task.outputTokens(), PromptBuilder.answer(task, view));
        return OpsBuilder.ops(task, view, c);
    }

    @Test
    void everyRolesOpsTouchOnlyItsWriteSetAcrossManyTasks() throws Exception {
        for (TaskSpec task : TaskGenerator.all(1, 10, 20, 4)) {
            RecordView view = TestViews.of(SeedData.customer(1, Integer.parseInt(task.recordId().substring(5))), 4);
            List<Op> ops = opsFor(task, view);
            var fields = new HashSet<String>();
            for (Op op : ops) {
                assertTrue(task.role().writeSet().contains(op.field()), task + " wrote " + op.field());
                assertTrue(fields.add(op.field()), "each field at most once per commit");
                if (op instanceof Op.SetOp set) {
                    assertEquals(4, set.expectedVersion(), "expected version = the version read");
                    if (set.value() instanceof String s) {
                        assertTrue(s.getBytes(java.nio.charset.StandardCharsets.UTF_8).length <= 16 * 1024, "scalar <= 16 KiB");
                    }
                } else {
                    var append = assertInstanceOf(Op.AppendOp.class, op);
                    assertTrue(append.value().getBytes(java.nio.charset.StandardCharsets.UTF_8).length <= 4 * 1024, "log item <= 4 KiB");
                    assertTrue(append.value().contains(task.agentId() + "/" + task.taskIndex()), "appended item is unique per task (I2)");
                }
            }
            assertEquals(task.role().writeSet().size(), ops.size(), task.toString());
        }
    }

    @Test
    void theReadSetIsTheRolesReadFieldsAtTheVersionsRead() {
        RecordView view = TestViews.with(TestViews.of(CUSTOMER, 2), "tier", "gold");
        assertEquals(Map.of("name", 2L, "tier", 3L, "balance", 2L), OpsBuilder.readSet(Role.EMAIL, view));
        assertEquals(List.of("name", "tier", "balance"), List.copyOf(OpsBuilder.readSet(Role.EMAIL, view).keySet()));
    }

    @Test
    void billingAppliesItsDeltaToTheBalanceItRead() throws Exception {
        var task = new TaskSpec(1, "billing-1", Role.BILLING, 0, CUSTOMER.id(), 150, -1_250);
        RecordView view = TestViews.with(TestViews.with(TestViews.of(CUSTOMER, 1), "balance", 10_000L), "lifetime_value", 7_000L);
        assertEquals(List.of(Op.set("balance", 2, 8_750L), Op.set("lifetime_value", 2, 8_250L)), opsFor(task, view));
    }

    @Test
    void tierFollowsLifetimeValueAndDropsOneLevelOnANegativeBalance() {
        assertEquals("bronze", OpsBuilder.tierFor(100, 9_999));
        assertEquals("silver", OpsBuilder.tierFor(100, 10_000));
        assertEquals("gold", OpsBuilder.tierFor(100, 25_000));
        assertEquals("platinum", OpsBuilder.tierFor(100, 50_000));
        assertEquals("gold", OpsBuilder.tierFor(-1, 50_000));
        assertEquals("bronze", OpsBuilder.tierFor(-1, 0));
    }

    @Test
    void emailSetsTheGeneratedDraftAndAppendsANote() throws Exception {
        var task = new TaskSpec(0, "email-0", Role.EMAIL, 2, CUSTOMER.id(), 500, 0);
        RecordView view = TestViews.of(CUSTOMER, 1);
        List<Op> ops = opsFor(task, view);
        var draft = assertInstanceOf(Op.SetOp.class, ops.get(0));
        assertEquals("last_email_draft", draft.field());
        assertTrue(((String) draft.value()).startsWith(PromptBuilder.answer(task, view)));
        assertEquals(Op.append("notes", "email-0/2: email drafted (tier=" + CUSTOMER.tier() + ")"), ops.get(1));
    }

    @Test
    void enrichmentDerivesNewContactsFromTheValuesRead() throws Exception {
        var task = new TaskSpec(3, "enrichment-3", Role.ENRICHMENT, 1, CUSTOMER.id(), 200, 0);
        RecordView view = TestViews.of(CUSTOMER, 1);
        List<Op> ops = opsFor(task, view);
        var email = (String) assertInstanceOf(Op.SetOp.class, ops.get(0)).value();
        var phone = (String) assertInstanceOf(Op.SetOp.class, ops.get(1)).value();
        assertTrue(email.endsWith("+enrichment-3-1@example.com"), email);
        assertTrue(phone.matches("\\+1-555-01\\d\\d"), phone);
        List<Op> otherName = opsFor(task, TestViews.with(view, "name", "Zed Quill"));
        assertNotEquals(email, ((Op.SetOp) otherName.get(0)).value());
    }

    @Test
    void notesAppendsTheGeneratedNote() throws Exception {
        var task = new TaskSpec(4, "notes-4", Role.NOTES, 0, CUSTOMER.id(), 200, 0);
        List<Op> ops = opsFor(task, TestViews.of(CUSTOMER, 1));
        var note = assertInstanceOf(Op.AppendOp.class, ops.getFirst());
        assertEquals("notes", note.field());
        assertEquals(800, note.value().length(), "200 tokens of text");
    }
}
