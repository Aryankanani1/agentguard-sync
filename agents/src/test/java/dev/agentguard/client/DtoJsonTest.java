package dev.agentguard.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.CreateRecordRequest;
import dev.agentguard.client.dto.FieldInit;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.LeaseRequest;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.LockedResponse;
import dev.agentguard.client.dto.Mode;
import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.client.dto.StatsResponse;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import tools.jackson.core.JacksonException;
import tools.jackson.databind.JsonNode;

/** The records produce and parse exactly the JSON examples of DESIGN.md §3. */
class DtoJsonTest {

    static JsonNode tree(String json) {
        return Json.MAPPER.readTree(json);
    }

    /** What goes on the wire, parsed back (so 4 compares equal whether it was an int or a long). */
    static JsonNode written(Object value) {
        return tree(Json.MAPPER.writeValueAsString(value));
    }

    @Test
    void createRequestMatchesDesignExample() {
        var fields = new LinkedHashMap<String, FieldInit>();
        fields.put("name", FieldInit.scalar("Ada Lovelace"));
        fields.put("balance", FieldInit.scalar(100));
        fields.put("notes", FieldInit.log(List.of()));
        assertEquals(
                tree("""
                        { "id": "cust-1",
                          "fields": {
                            "name":   { "kind": "scalar", "value": "Ada Lovelace" },
                            "balance":{ "kind": "scalar", "value": 100 },
                            "notes":  { "kind": "log",    "value": [] } } }
                        """),
                written(new CreateRecordRequest("cust-1", fields)));
    }

    @Test
    void commitRequestMatchesDesignExampleWithNullsLeftOut() {
        var readSet = new LinkedHashMap<String, Long>();
        readSet.put("name", 1L);
        readSet.put("tier", 4L);
        readSet.put("balance", 9L);
        var request = CommitRequest.field("email-0", "email-0/3", 3, readSet, List.of(
                Op.set("last_email_draft", 2, "Dear Ada, ..."),
                Op.append("notes", "email drafted (tier=gold)")));
        // §3.4 also shows "expected_record_version": null and "lease_id": null; the server
        // treats a missing optional field the same as null, so nulls are not sent.
        assertEquals(
                tree("""
                        { "agent_id": "email-0", "task_id": "email-0/3", "mode": "field", "incarnation": 3,
                          "read_set": { "name": 1, "tier": 4, "balance": 9 },
                          "ops": [
                            { "op": "set", "field": "last_email_draft", "expected_version": 2, "value": "Dear Ada, ..." },
                            { "op": "append", "field": "notes", "value": "email drafted (tier=gold)" } ] }
                        """),
                written(request));
    }

    @Test
    void modeFactoriesSetOnlyTheirParameter() {
        var ops = List.of(Op.append("notes", "x"));
        assertEquals(tree("""
                { "agent_id": "a", "task_id": "a/1", "mode": "record", "incarnation": 7,
                  "expected_record_version": 5, "read_set": {}, "ops": [ { "op": "append", "field": "notes", "value": "x" } ] }
                """), written(CommitRequest.record("a", "a/1", 7, 5, Map.of(), ops)));
        assertEquals(tree("""
                { "agent_id": "a", "task_id": "a/1", "mode": "lease", "incarnation": 7,
                  "lease_id": "l-1", "read_set": {}, "ops": [ { "op": "append", "field": "notes", "value": "x" } ] }
                """), written(CommitRequest.lease("a", "a/1", 7, "l-1", Map.of(), ops)));
        assertEquals(Mode.UNCHECKED, CommitRequest.unchecked("a", "a/1", 7, Map.of(), ops).mode());
    }

    @Test
    void setOpSendsAnExplicitNullValue() {
        assertEquals(tree("""
                { "op": "set", "field": "tier", "expected_version": 1, "value": null }
                """), written(Op.set("tier", 1, null)));
    }

    @Test
    void enumsUseTheWireNames() {
        assertEquals("\"unchecked\"", Json.MAPPER.writeValueAsString(Mode.UNCHECKED));
        assertEquals("\"lease\"", Json.MAPPER.writeValueAsString(Mode.LEASE));
        assertEquals("\"log\"", Json.MAPPER.writeValueAsString(Kind.LOG));
        assertEquals(Mode.FIELD, Json.MAPPER.readValue("\"field\"", Mode.class));
    }

    @Test
    void leaseRequestMatchesDesignExample() {
        assertEquals(tree("""
                { "agent_id": "billing-1", "ttl_ms": 120000 }
                """), written(new LeaseRequest("billing-1", 120_000)));
    }

    @Test
    void parsesRecordViewStrictly() {
        RecordView view = Json.STRICT.readValue("""
                { "id": "cust-1", "record_version": 17, "incarnation": 3,
                  "fields": {
                    "balance": { "kind": "scalar", "value": 120, "version": 9,  "updated_by": "billing-1" },
                    "notes":   { "kind": "log", "value": ["a", "b"], "length": 31, "version": 31, "updated_by": "notes-4" } } }
                """, RecordView.class);
        assertEquals(17, view.recordVersion());
        assertEquals(3, view.incarnation());
        var balance = view.fields().get("balance");
        assertEquals(Kind.SCALAR, balance.kind());
        assertEquals(120, balance.value().asLong());
        assertNull(balance.length());
        assertEquals("billing-1", balance.updatedBy());
        var notes = view.fields().get("notes");
        assertEquals(Kind.LOG, notes.kind());
        assertEquals(31L, notes.length());
        assertEquals("b", notes.value().get(1).stringValue());
    }

    @Test
    void parsesCommitResponseStrictly() {
        CommitResponse ok = Json.STRICT.readValue("""
                { "committed": true, "record_version": 18, "incarnation": 3,
                  "field_versions": { "last_email_draft": 3, "notes": 32 }, "stale": false }
                """, CommitResponse.class);
        assertTrue(ok.committed());
        assertEquals(Map.of("last_email_draft", 3L, "notes", 32L), ok.fieldVersions());
    }

    @Test
    void parsesConflictResponseStrictly() {
        ConflictResponse conflict = Json.STRICT.readValue("""
                { "committed": false, "error": "version_conflict", "record_version": 18, "incarnation": 3,
                  "conflicts": [
                    { "field": "tier", "expected_version": 4, "current_version": 5,
                      "current_value": "platinum", "updated_by": "tier-0" },
                    { "field": "@incarnation", "expected_version": 2, "current_version": 3 } ] }
                """, ConflictResponse.class);
        assertEquals("version_conflict", conflict.error());
        ConflictEntry tier = conflict.conflicts().get(0);
        assertEquals(5, tier.currentVersion());
        assertEquals("platinum", tier.currentValue().stringValue());
        ConflictEntry incarnation = conflict.conflicts().get(1);
        assertEquals(ConflictEntry.INCARNATION, incarnation.field());
        assertNull(incarnation.currentValue());
        assertNull(incarnation.updatedBy());
    }

    @Test
    void conflictKeepsAPresentJsonNullValue() {
        ConflictEntry entry = Json.STRICT.readValue("""
                { "field": "tier", "expected_version": 1, "current_version": 2, "current_value": null, "updated_by": "t" }
                """, ConflictEntry.class);
        assertTrue(entry.currentValue().isNull());
    }

    @Test
    void parsesLeaseAndLockedResponsesStrictly() {
        LeaseResponse lease = Json.STRICT.readValue("""
                { "lease_id": "l-7f3a", "expires_at_ms": 1767225600123 }
                """, LeaseResponse.class);
        assertEquals(1767225600123L, lease.expiresAtMs());
        LockedResponse locked = Json.STRICT.readValue("""
                { "error": "locked", "message": "held", "held_by": "email-0", "retry_after_ms": 4200 }
                """, LockedResponse.class);
        assertEquals("email-0", locked.heldBy());
        assertEquals(4200, locked.retryAfterMs());
    }

    private static final String STATS = """
            { "commits_total":   { "unchecked": 0, "record": 0, "field": 412, "lease": 0 },
              "conflicts_total": { "record": 0, "field": 37 },
              "cas_retries_total": 95, "stale_commits_total": 0,
              "leases": { "granted": 0, "denied": 0, "expired": 0 },
              "records": 4, "wal_bytes": 183204, "rate_limited_total": 2 }
            """;

    @Test
    void parsesStatsStrictly() {
        StatsResponse stats = Json.STRICT.readValue(STATS, StatsResponse.class);
        assertEquals(412, stats.commitsTotal().field());
        assertEquals(37, stats.conflictsTotal().field());
        assertEquals(95, stats.casRetriesTotal());
        assertEquals(4, stats.records());
        assertEquals(183204, stats.walBytes());
        assertEquals(2, stats.rateLimitedTotal());
    }

    @Test
    void defaultMapperIgnoresFieldsANewerServerAdds() {
        String newer = STATS.replace("\"records\": 4", "\"records\": 4, \"some_future_total\": 2");
        assertEquals(4, Json.MAPPER.readValue(newer, StatsResponse.class).records());
        assertThrows(JacksonException.class, () -> Json.STRICT.readValue(newer, StatsResponse.class));
    }
}
