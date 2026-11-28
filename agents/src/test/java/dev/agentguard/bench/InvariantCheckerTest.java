package dev.agentguard.bench;

import static dev.agentguard.bench.ResultsFixture.billing;
import static dev.agentguard.bench.ResultsFixture.committed;
import static dev.agentguard.bench.ResultsFixture.notes;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.Json;
import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.workload.SeedData;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

/** I1–I4 of REQUIREMENTS.md §6 from the ledger and the final records (DESIGN.md §12). */
class InvariantCheckerTest {

    private static final SeedData.Customer C = SeedData.customer(1, 1);

    /** Two billing commits (+500, −200) and one note, as the server would hold them. */
    private static final List<dev.agentguard.strategy.TaskResult> RESULTS = List.of(
            committed(billing(0, 500), List.of(Op.set("balance", 1, C.balance() + 500), Op.set("lifetime_value", 1, C.lifetimeValue() + 500)), 0, 10, 1, 2),
            committed(billing(1, -200), List.of(Op.set("balance", 2, C.balance() + 300), Op.set("lifetime_value", 2, C.lifetimeValue() + 700)), 10, 20, 1, 3),
            committed(notes(0), List.of(Op.append("notes", "notes-4/0: hi")), 20, 30, 1, 4));

    private static RecordView finalView(long balance, long lifetime, long balanceVersion, List<String> notes, long recordVersion) {
        var fields = new LinkedHashMap<String, FieldView>();
        C.fields().forEach((name, init) -> fields.put(name, new FieldView(init.kind(),
                Json.MAPPER.valueToTree(init.value()), init.kind() == Kind.LOG ? 0L : null, 1, "system")));
        fields.put("balance", new FieldView(Kind.SCALAR, Json.MAPPER.valueToTree(balance), null, balanceVersion, "billing-1"));
        fields.put("lifetime_value", new FieldView(Kind.SCALAR, Json.MAPPER.valueToTree(lifetime), null, 3, "billing-1"));
        fields.put("notes", new FieldView(Kind.LOG, Json.MAPPER.valueToTree(notes), (long) notes.size(), 1 + notes.size(), "notes-4"));
        return new RecordView(C.id(), recordVersion, 3, fields);
    }

    private static Invariants check(RecordView view, long stale) {
        return InvariantChecker.check(List.of(C), Ledger.of(RESULTS), Map.of(C.id(), view), stale);
    }

    @Test
    void aConsistentRunPassesAllFour() {
        Invariants inv = check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 3, List.of("notes-4/0: hi"), 4), 0);
        assertTrue(inv.i1() && inv.i2() && inv.i3() && inv.i4(), inv.details());
        assertEquals(0, inv.balanceDrift());
        assertEquals("", inv.details());
    }

    @Test
    void aLostBillingUpdateFailsI1WithItsDrift() {
        // The second commit was based on a stale balance: +500 got overwritten.
        Invariants inv = check(finalView(C.balance() - 200, C.lifetimeValue() + 700, 3, List.of("notes-4/0: hi"), 4), 0);
        assertFalse(inv.i1());
        assertEquals(500, inv.balanceDrift());
        assertTrue(inv.details().contains("I1 cust-1 balance"), inv.details());
        assertTrue(inv.i2() && inv.i4());
    }

    @Test
    void aMissingOrDuplicatedNoteFailsI2() {
        assertFalse(check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 3, List.of(), 4), 0).i2());
        assertFalse(check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 3,
                List.of("notes-4/0: hi", "notes-4/0: hi"), 4), 0).i2());
    }

    @Test
    void staleCommitsFailI3() {
        Invariants inv = check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 3, List.of("notes-4/0: hi"), 4), 2);
        assertFalse(inv.i3());
        assertTrue(inv.details().contains("I3 stale_commits_total=2"), inv.details());
    }

    @Test
    void wrongVersionsFailI4() {
        assertFalse(check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 3, List.of("notes-4/0: hi"), 5), 0).i4(),
                "record version must be 1 + 3 commits");
        assertFalse(check(finalView(C.balance() + 300, C.lifetimeValue() + 700, 2, List.of("notes-4/0: hi"), 4), 0).i4(),
                "balance version must be 1 + 2 writes");
    }

    @Test
    void theLedgerKeepsEveryCommittedOpWithItsDelta() {
        Ledger ledger = Ledger.of(RESULTS);
        assertEquals(5, ledger.entries().size());
        var first = ledger.entries().getFirst();
        assertEquals("balance", first.field());
        assertEquals("set", first.op());
        assertEquals(500L, first.delta());
        assertEquals(500L, ledger.entries().get(1).delta(), "lifetime value grows by |delta|");
        assertEquals(200L, ledger.entries().get(3).delta());
        var note = ledger.entries().get(4);
        assertEquals("append", note.op());
        assertEquals("notes-4/0: hi", note.value());
        assertEquals("notes-4/0", note.taskId());
    }
}
