package dev.agentguard.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.ErrorBody;
import dev.agentguard.client.dto.FieldInit;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.LockedResponse;
import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.client.dto.StatsResponse;
import java.net.URI;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/**
 * Contract tests against a live server started with {@code --enable-admin} ({@code make test-integration}).
 * The client uses {@link Json#STRICT}, so any field the server sends that a record lacks fails the test.
 */
@Tag("integration")
class ApiContractTest {

    private static final String ID = "cust-1";

    private final ApiClient client = new ApiClient(
            URI.create(System.getProperty("agentguard.url", ApiClient.DEFAULT_BASE.toString())), Json.STRICT);

    private long incarnation;

    @BeforeEach
    void freshRecord() throws Exception {
        client.reset();
        var fields = new LinkedHashMap<String, FieldInit>();
        fields.put("name", FieldInit.scalar("Ada Lovelace"));
        fields.put("balance", FieldInit.scalar(100));
        fields.put("tier", FieldInit.scalar("gold"));
        fields.put("last_email_draft", FieldInit.scalar(""));
        fields.put("notes", FieldInit.log(List.of()));
        var created = client.create(ID, fields);
        assertEquals(ID, created.id());
        assertEquals(1, created.recordVersion());
        incarnation = created.incarnation();
    }

    private CommitResponse committed(CommitRequest request) throws Exception {
        return assertInstanceOf(CommitResponse.class, client.commit(ID, request));
    }

    private ConflictResponse conflict(CommitRequest request) throws Exception {
        return assertInstanceOf(ConflictResponse.class, client.commit(ID, request));
    }

    private static ErrorBody errorBody(ApiException e) {
        return Json.STRICT.readValue(e.body(), ErrorBody.class);
    }

    @Test
    void healthIsOk() throws Exception {
        assertTrue(client.health());
    }

    @Test
    void getReturnsEveryFieldOfTheCreatedRecord() throws Exception {
        RecordView view = client.get(ID);
        assertEquals(1, view.recordVersion());
        assertEquals(incarnation, view.incarnation());
        assertEquals(List.of("balance", "last_email_draft", "name", "notes", "tier"),
                view.fields().keySet().stream().sorted().toList());
        var balance = view.fields().get("balance");
        assertEquals(Kind.SCALAR, balance.kind());
        assertEquals(100, balance.value().asLong());
        assertEquals(1, balance.version());
        assertEquals("system", balance.updatedBy());
        assertNull(balance.length());
        var notes = view.fields().get("notes");
        assertEquals(Kind.LOG, notes.kind());
        assertEquals(0L, notes.length());
    }

    @Test
    void getWithFieldsAndLogTailReturnsOnlyThoseAndTheTail() throws Exception {
        for (int i = 0; i < 5; i++) {
            committed(CommitRequest.field("notes-0", "notes-0/" + i, incarnation, Map.of(),
                    List.of(Op.append("notes", "note " + i))));
        }
        RecordView view = client.get(ID, List.of("notes"), 2);
        assertEquals(List.of("notes"), List.copyOf(view.fields().keySet()));
        var notes = view.fields().get("notes");
        assertEquals(5L, notes.length());
        assertEquals(2, notes.value().size());
        assertEquals("note 4", notes.value().get(1).stringValue());
    }

    @Test
    void unknownRecordIs404NotFound() {
        var e = assertThrows(ApiException.class, () -> client.get("nobody"));
        assertEquals(404, e.status());
        assertEquals("not_found", e.code());
        assertEquals("not_found", errorBody(e).error());
    }

    @Test
    void duplicateCreateIs409AlreadyExists() {
        var e = assertThrows(ApiException.class, () -> client.create(ID, Map.of()));
        assertEquals(409, e.status());
        assertEquals("already_exists", e.code());
    }

    @Test
    void uncheckedCommitWinsEvenWithAStaleReadSet() throws Exception {
        committed(CommitRequest.unchecked("billing-0", "billing-0/1", incarnation, Map.of(),
                List.of(Op.set("balance", 1, 150))));
        CommitResponse ok = committed(CommitRequest.unchecked("billing-1", "billing-1/1", incarnation,
                Map.of("balance", 1L), List.of(Op.set("balance", 1, 175))));
        assertTrue(ok.committed());
        assertTrue(ok.stale(), "read set had balance at version 1, it was at 2");
        assertEquals(3, ok.recordVersion());
        assertEquals(incarnation, ok.incarnation());
        assertEquals(3L, ok.fieldVersions().get("balance"));
    }

    @Test
    void recordModeCommitsOnceThenConflictsOnTheWholeRecord() throws Exception {
        var request = CommitRequest.record("tier-0", "tier-0/1", incarnation, 1, Map.of(),
                List.of(Op.set("tier", 1, "platinum")));
        assertEquals(2, committed(request).recordVersion());
        ConflictResponse c = conflict(request);
        assertFalse(c.committed());
        assertEquals("version_conflict", c.error());
        assertEquals(2, c.recordVersion());
        ConflictEntry whole = c.conflicts().getFirst();
        assertEquals(ConflictEntry.WHOLE_RECORD, whole.field());
        assertEquals(1, whole.expectedVersion());
        assertEquals(2, whole.currentVersion());
        assertNull(whole.currentValue());
    }

    @Test
    void fieldModeConflictCarriesTheCurrentValue() throws Exception {
        committed(CommitRequest.field("billing-0", "billing-0/1", incarnation, Map.of("balance", 1L),
                List.of(Op.set("balance", 1, 150))));
        ConflictResponse c = conflict(CommitRequest.field("billing-1", "billing-1/1", incarnation,
                Map.of("balance", 1L), List.of(Op.set("balance", 1, 175))));
        assertEquals(1, c.conflicts().size());
        ConflictEntry balance = c.conflicts().getFirst();
        assertEquals("balance", balance.field());
        assertEquals(1, balance.expectedVersion());
        assertEquals(2, balance.currentVersion());
        assertEquals(150, balance.currentValue().asLong());
        assertEquals("billing-0", balance.updatedBy());
    }

    @Test
    void fieldModeChecksTheReadSetNotOnlyTheWrittenFields() throws Exception {
        committed(CommitRequest.field("tier-0", "tier-0/1", incarnation, Map.of(),
                List.of(Op.set("tier", 1, "platinum"))));
        // Writes only last_email_draft (still at version 1), but read tier at version 1.
        ConflictResponse c = conflict(CommitRequest.field("email-0", "email-0/1", incarnation,
                Map.of("tier", 1L, "name", 1L), List.of(Op.set("last_email_draft", 1, "Dear Ada, gold"))));
        assertEquals(List.of("tier"), c.conflicts().stream().map(ConflictEntry::field).toList());
        assertEquals("platinum", c.conflicts().getFirst().currentValue().stringValue());
    }

    @Test
    void fieldModeIgnoresChangesOutsideTheReadSet() throws Exception {
        committed(CommitRequest.field("billing-0", "billing-0/1", incarnation, Map.of(),
                List.of(Op.set("balance", 1, 150))));
        CommitResponse ok = committed(CommitRequest.field("email-0", "email-0/1", incarnation,
                Map.of("tier", 1L, "name", 1L), List.of(Op.set("last_email_draft", 1, "Dear Ada"))));
        assertFalse(ok.stale());
    }

    @Test
    void appendsNeverConflict() throws Exception {
        committed(CommitRequest.field("tier-0", "tier-0/1", incarnation, Map.of(),
                List.of(Op.set("tier", 1, "platinum"))));
        for (int i = 0; i < 3; i++) {
            committed(CommitRequest.field("notes-" + i, "notes-" + i + "/1", incarnation, Map.of(),
                    List.of(Op.append("notes", "from " + i))));
        }
        assertEquals(3L, client.get(ID).fields().get("notes").length());
    }

    @Test
    void anotherIncarnationIs409WithOneIncarnationEntry() throws Exception {
        ConflictResponse c = conflict(CommitRequest.field("tier-0", "tier-0/1", incarnation + 1,
                Map.of("tier", 1L), List.of(Op.set("tier", 1, "platinum"))));
        assertEquals(incarnation, c.incarnation());
        ConflictEntry only = c.conflicts().getFirst();
        assertEquals(1, c.conflicts().size());
        assertEquals(ConflictEntry.INCARNATION, only.field());
        assertEquals(incarnation + 1, only.expectedVersion());
        assertEquals(incarnation, only.currentVersion());
        assertNull(only.currentValue());
    }

    @Test
    void setOnALogIs400KindMismatch() {
        var e = assertThrows(ApiException.class, () -> client.commit(ID, CommitRequest.field("a", "a/1",
                incarnation, Map.of(), List.of(Op.set("notes", 1, "x")))));
        assertEquals(400, e.status());
        assertEquals("kind_mismatch", e.code());
    }

    @Test
    void recordModeWithoutExpectedVersionIs400BadRequest() {
        var request = new CommitRequest("a", "a/1", dev.agentguard.client.dto.Mode.RECORD, incarnation,
                null, null, Map.of(), List.of(Op.append("notes", "x")));
        var e = assertThrows(ApiException.class, () -> client.commit(ID, request));
        assertEquals(400, e.status());
        assertEquals("bad_request", e.code());
        assertFalse(errorBody(e).message().isEmpty());
    }

    @Test
    void oversizedScalarIs413PayloadTooLarge() {
        var e = assertThrows(ApiException.class, () -> client.commit(ID, CommitRequest.field("a", "a/1",
                incarnation, Map.of(), List.of(Op.set("last_email_draft", 1, "x".repeat(17 * 1024))))));
        assertEquals(413, e.status());
        assertEquals("payload_too_large", e.code());
    }

    @Test
    void leaseLifecycleLockedCommitAndRelease() throws Exception {
        long before = System.currentTimeMillis();
        var lease = assertInstanceOf(LeaseResponse.class, client.acquireLease(ID, "billing-0", 60_000));
        assertTrue(lease.leaseId().startsWith("l-"));
        assertTrue(lease.expiresAtMs() >= before + 60_000 - 1000, "expires about 60 s from now");

        var locked = assertInstanceOf(LockedResponse.class, client.acquireLease(ID, "email-0", 60_000));
        assertEquals("locked", locked.error());
        assertEquals("billing-0", locked.heldBy());
        assertTrue(locked.retryAfterMs() >= 1 && locked.retryAfterMs() <= 60_000);
        assertFalse(locked.message().isEmpty());

        var withoutLease = assertThrows(ApiException.class, () -> client.commit(ID, CommitRequest.lease(
                "email-0", "email-0/1", incarnation, lease.leaseId(), Map.of(), List.of(Op.set("tier", 1, "x")))));
        assertEquals(423, withoutLease.status());
        assertEquals("lease_invalid", withoutLease.code());

        CommitResponse ok = committed(CommitRequest.lease("billing-0", "billing-0/1", incarnation,
                lease.leaseId(), Map.of("balance", 1L), List.of(Op.set("balance", 1, 150))));
        assertEquals(2, ok.recordVersion());

        assertTrue(client.releaseLease(ID, lease.leaseId()));
        assertFalse(client.releaseLease(ID, lease.leaseId()), "second release: already gone");
        assertInstanceOf(LeaseResponse.class, client.acquireLease(ID, "email-0", 60_000));
    }

    @Test
    void leaseOnAnUnknownRecordIs404AndBadTtlIs400() {
        assertEquals(404, assertThrows(ApiException.class,
                () -> client.acquireLease("nobody", "a", 1000)).status());
        var e = assertThrows(ApiException.class, () -> client.acquireLease(ID, "a", 0));
        assertEquals(400, e.status());
        assertEquals("bad_request", e.code());
    }

    @Test
    void statsCountEveryModeConflictAndLease() throws Exception {
        committed(CommitRequest.unchecked("a", "a/1", incarnation, Map.of(), List.of(Op.append("notes", "u"))));
        committed(CommitRequest.record("a", "a/2", incarnation, 2, Map.of(), List.of(Op.append("notes", "r"))));
        committed(CommitRequest.field("a", "a/3", incarnation, Map.of(), List.of(Op.set("tier", 1, "silver"))));
        conflict(CommitRequest.field("b", "b/1", incarnation, Map.of("tier", 1L), List.of(Op.set("tier", 1, "x"))));
        conflict(CommitRequest.record("b", "b/2", incarnation, 1, Map.of(), List.of(Op.append("notes", "x"))));
        var lease = assertInstanceOf(LeaseResponse.class, client.acquireLease(ID, "a", 60_000));
        assertInstanceOf(LockedResponse.class, client.acquireLease(ID, "b", 60_000));
        committed(CommitRequest.lease("a", "a/4", incarnation, lease.leaseId(), Map.of(),
                List.of(Op.append("notes", "l"))));

        StatsResponse stats = client.stats();
        assertEquals(new StatsResponse.ModeCounts(1, 1, 1, 1), stats.commitsTotal());
        assertEquals(new StatsResponse.CheckedModeCounts(1, 1), stats.conflictsTotal());
        assertEquals(0, stats.casRetriesTotal(), "one client, no races");
        assertEquals(0, stats.staleCommitsTotal());
        assertEquals(new StatsResponse.LeaseStats(1, 1, 0), stats.leases());
        assertEquals(1, stats.records());
        assertTrue(stats.walBytes() >= 0);
    }

    @Test
    void withTheCacheTheSecondGetOfAnUnchangedRecordIsA304ThatReturnsTheCachedBody() throws Exception {
        var hits = new java.util.ArrayList<Boolean>();
        var cached = new ApiClient(URI.create(System.getProperty("agentguard.url", ApiClient.DEFAULT_BASE.toString())),
                Json.STRICT, Backoff.DEFAULT, 8, (path, hit) -> hits.add(hit));
        RecordView first = cached.get(ID, List.of("tier", "balance"), null);
        RecordView second = cached.get(ID, List.of("tier", "balance"), null);
        assertEquals(first, second);
        assertEquals(List.of(false, true), hits, "miss, then a 304 hit");
        committed(CommitRequest.field("tier-0", "tier-0/1", incarnation, Map.of(), List.of(Op.set("tier", 1, "silver"))));
        RecordView third = cached.get(ID, List.of("tier", "balance"), null);
        assertEquals("silver", third.fields().get("tier").value().stringValue(), "a changed record is a full 200");
        assertEquals(List.of(false, true, false), hits);
        assertEquals(1, cached.cacheHits());
        assertEquals(2, cached.cacheMisses());
    }

    @Test
    void resetClearsRecordsAndCounters() throws Exception {
        committed(CommitRequest.unchecked("a", "a/1", incarnation, Map.of(), List.of(Op.append("notes", "u"))));
        client.reset();
        assertEquals(404, assertThrows(ApiException.class, () -> client.get(ID)).status());
        StatsResponse stats = client.stats();
        assertEquals(0, stats.records());
        assertEquals(new StatsResponse.ModeCounts(0, 0, 0, 0), stats.commitsTotal());
    }
}
