package dev.agentguard.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.FieldInit;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.LockedResponse;
import dev.agentguard.client.dto.Op;
import com.sun.net.httpserver.HttpServer;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.URI;
import java.net.http.HttpClient;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

/** Status-code handling and request encoding of {@link ApiClient}, against a stub server (no real server needed). */
class ApiClientTest {

    private StubServer stub;
    private ApiClient client;

    @BeforeEach
    void start() throws Exception {
        stub = new StubServer();
        client = new ApiClient(stub.uri(), Json.STRICT, Backoff.NONE);
    }

    @AfterEach
    void stop() {
        stub.close();
    }

    private static CommitRequest commit() {
        return CommitRequest.field("a", "a/1", 3, Map.of("tier", 4L), List.of(Op.set("tier", 4, "gold")));
    }

    @Test
    void sendsSnakeCaseJsonToTheCommitPath() throws Exception {
        stub.reply(200, """
                { "committed": true, "record_version": 2, "incarnation": 3, "field_versions": { "tier": 5 }, "stale": false }
                """);
        var outcome = client.commit("cust-1", commit());
        assertEquals(5L, assertInstanceOf(CommitResponse.class, outcome).fieldVersions().get("tier"));
        var seen = stub.last();
        assertEquals("POST", seen.method());
        assertEquals("/records/cust-1/commit", seen.pathAndQuery());
        assertEquals("application/json", seen.contentType());
        assertEquals(DtoJsonTest.written(commit()), DtoJsonTest.tree(seen.body()));
        assertTrue(seen.body().contains("\"read_set\""));
    }

    @Test
    void versionConflictIsAValueNotAnException() throws Exception {
        stub.reply(409, """
                { "committed": false, "error": "version_conflict", "record_version": 9, "incarnation": 3,
                  "conflicts": [ { "field": "tier", "expected_version": 4, "current_version": 5,
                                   "current_value": "platinum", "updated_by": "tier-0" } ] }
                """);
        var conflict = assertInstanceOf(ConflictResponse.class, client.commit("cust-1", commit()));
        assertEquals("platinum", conflict.conflicts().getFirst().currentValue().stringValue());
    }

    @Test
    void lockedLeaseIsAValueNotAnException() throws Exception {
        stub.reply(423, """
                { "error": "locked", "message": "lease held by email-0", "held_by": "email-0", "retry_after_ms": 4200 }
                """);
        var locked = assertInstanceOf(LockedResponse.class, client.acquireLease("cust-1", "billing-1", 1000));
        assertEquals(4200, locked.retryAfterMs());
        assertEquals("/records/cust-1/lease", stub.last().pathAndQuery());
        assertEquals(Json.MAPPER.readTree("{ \"agent_id\": \"billing-1\", \"ttl_ms\": 1000 }"),
                Json.MAPPER.readTree(stub.last().body()));
    }

    @Test
    void grantedLeaseIsParsed() throws Exception {
        stub.reply(200, "{ \"lease_id\": \"l-1\", \"expires_at_ms\": 42 }");
        var lease = assertInstanceOf(LeaseResponse.class, client.acquireLease("cust-1", "billing-1", 1000));
        assertEquals("l-1", lease.leaseId());
    }

    @Test
    void otherErrorsThrowWithStatusCodeAndBody() {
        String body = "{ \"error\": \"storage_unavailable\", \"message\": \"commit log unhealthy\" }";
        stub.reply(503, body);
        var e = assertThrows(ApiException.class, () -> client.commit("cust-1", commit()));
        assertEquals(503, e.status());
        assertEquals("storage_unavailable", e.code());
        assertEquals(body, e.body());
    }

    @Test
    void aRateLimited429LeftAfterBackoffIsARateLimitedExceptionWithItsRetryAfter() {
        stub.reply(429, "{ \"error\": \"rate_limited\", \"message\": \"slow down\", \"retry_after_ms\": 40 }");
        var e = assertThrows(RateLimitedException.class, () -> client.commit("cust-1", commit()));
        assertEquals(429, e.status());
        assertEquals("rate_limited", e.code());
        assertEquals(40, e.retryAfterMs());
    }

    @Test
    void lockedCodeOnACommitIsAnException() {
        stub.reply(423, "{ \"error\": \"lease_invalid\", \"message\": \"no lease\" }");
        var e = assertThrows(ApiException.class, () -> client.commit("cust-1", commit()));
        assertEquals("lease_invalid", e.code());
    }

    @Test
    void nonJsonErrorBodyHasUnknownCode() {
        stub.reply(502, "<html>bad gateway</html>");
        var e = assertThrows(ApiException.class, () -> client.get("cust-1"));
        assertEquals(502, e.status());
        assertEquals("unknown", e.code());
    }

    @Test
    void malformedSuccessBodyIsAnInvalidResponse() {
        stub.reply(200, "{ not json");
        var e = assertThrows(ApiException.class, client::stats);
        assertEquals("invalid_response", e.code());
    }

    @Test
    void getBuildsTheFieldsAndLogTailQuery() throws Exception {
        stub.reply(200, "{ \"id\": \"c-1\", \"record_version\": 1, \"incarnation\": 3, \"fields\": {} }");
        client.get("c-1", List.of("tier", "notes"), 5);
        assertEquals("/records/c-1?fields=tier,notes&log_tail=5", stub.last().pathAndQuery());
        client.get("c-1");
        assertEquals("/records/c-1", stub.last().pathAndQuery());
    }

    @Test
    void createExpects201() throws Exception {
        stub.reply(201, "{ \"id\": \"c-1\", \"record_version\": 1, \"incarnation\": 3 }");
        assertEquals(3, client.create("c-1", Map.of("tier", FieldInit.scalar("gold"))).incarnation());
        assertEquals("/records", stub.last().pathAndQuery());
    }

    @Test
    void releaseLeaseMaps204And404() throws Exception {
        stub.reply(204, "");
        assertTrue(client.releaseLease("cust-1", "l-1"));
        assertEquals("DELETE", stub.last().method());
        assertEquals("/records/cust-1/lease/l-1", stub.last().pathAndQuery());
        stub.reply(404, "{ \"error\": \"not_found\", \"message\": \"no such lease\" }");
        assertFalse(client.releaseLease("cust-1", "l-1"));
    }

    @Test
    void resetExpects204() throws Exception {
        stub.reply(204, "");
        client.reset();
        assertEquals("/admin/reset", stub.last().pathAndQuery());
        stub.reply(404, "{ \"error\": \"not_found\", \"message\": \"admin disabled\" }");
        assertEquals(404, assertThrows(ApiException.class, client::reset).status());
    }

    @Test
    void healthIsTrueOn200AndFalseWhenNothingListens() throws Exception {
        stub.reply(200, "ok");
        assertTrue(client.health());
        URI gone = stub.uri();
        stub.close();
        assertFalse(new ApiClient(gone).health());
    }

    private static final String STATS = """
            { "commits_total": { "unchecked": 0, "record": 0, "field": 0, "lease": 0 },
              "conflicts_total": { "record": 0, "field": 0 }, "cas_retries_total": 0, "stale_commits_total": 0,
              "leases": { "granted": 0, "denied": 0, "expired": 0 }, "records": 0, "wal_bytes": 0 }
            """;
    private static final String UNAVAILABLE = "{ \"error\": \"storage_unavailable\", \"message\": \"x\" }";

    /** A client that records its backoff sleeps instead of sleeping. */
    private ApiClient backingOff(Backoff backoff, List<Long> sleeps) {
        return new ApiClient(HttpClient.newHttpClient(), stub.uri(), Json.STRICT, backoff, sleeps::add, 0,
                CacheListener.NONE, ApiClient.MAX_IN_FLIGHT);
    }

    @Test
    void retries503WithCappedExponentialFullJitterThenSucceeds() throws Exception {
        stub.then(503, UNAVAILABLE, Map.of());
        stub.then(503, UNAVAILABLE, Map.of());
        stub.reply(200, STATS);
        var sleeps = new ArrayList<Long>();
        assertEquals(0, backingOff(new Backoff(5, 25, 1000, 1), sleeps).stats().records());
        assertEquals(3, stub.requests());
        assertEquals(2, sleeps.size());
        assertTrue(sleeps.get(0) >= 0 && sleeps.get(0) <= 25, sleeps.toString());
        assertTrue(sleeps.get(1) >= 0 && sleeps.get(1) <= 50, sleeps.toString());
    }

    @Test
    void honoursRetryAfterFromTheBodyAndTheHeader() throws Exception {
        stub.then(429, "{ \"error\": \"rate_limited\", \"message\": \"slow down\", \"retry_after_ms\": 40 }", Map.of("Retry-After", "1"));
        stub.then(503, "{ \"error\": \"node_unavailable\", \"message\": \"down\" }", Map.of("Retry-After", "2"));
        stub.reply(200, STATS);
        var sleeps = new ArrayList<Long>();
        backingOff(new Backoff(5, 25, 1000, 1), sleeps).stats();
        assertTrue(sleeps.get(0) >= 40 && sleeps.get(0) <= 40 + 25, "body retry_after_ms wins over the rounded header: " + sleeps);
        assertTrue(sleeps.get(1) >= 2000, "header seconds when the body has none: " + sleeps);
    }

    @Test
    void givesUpAfterMaxRetriesWithTheLastError() {
        stub.reply(503, UNAVAILABLE);
        var sleeps = new ArrayList<Long>();
        var e = assertThrows(ApiException.class, () -> backingOff(new Backoff(5, 25, 100, 1), sleeps).stats());
        assertEquals(503, e.status());
        assertEquals("storage_unavailable", e.code());
        assertEquals(6, stub.requests(), "1 try + 5 retries");
        for (int i = 0; i < sleeps.size(); i++) {
            assertTrue(sleeps.get(i) <= Math.min(100, 25L << i), "retry " + i + ": " + sleeps);
        }
        assertEquals(5, sleeps.size());
    }

    @Test
    void conflictsAndLocksAreNotRetried() throws Exception {
        stub.reply(409, """
                { "committed": false, "error": "version_conflict", "record_version": 9, "incarnation": 3, "conflicts": [] }
                """);
        var sleeps = new ArrayList<Long>();
        assertInstanceOf(ConflictResponse.class, backingOff(Backoff.DEFAULT, sleeps).commit("cust-1", commit()));
        assertEquals(1, stub.requests());
        assertTrue(sleeps.isEmpty());
    }

    private static final String VIEW = "{ \"id\": \"c-1\", \"record_version\": 4, \"incarnation\": 3, \"fields\": {} }";

    @Test
    void withACacheTheSecondGetRevalidatesAndA304ReturnsTheCachedRecord() throws Exception {
        var seen = new ArrayList<Boolean>();
        var cached = new ApiClient(HttpClient.newHttpClient(), stub.uri(), Json.STRICT, Backoff.NONE, ms -> {},
                8, (path, hit) -> seen.add(hit), ApiClient.MAX_IN_FLIGHT);
        stub.then(200, VIEW, Map.of("ETag", "\"3.4\""));
        var first = cached.get("c-1", List.of("tier"), null);
        assertEquals(null, stub.last().ifNoneMatch(), "nothing cached yet");
        stub.then(304, "", Map.of("ETag", "\"3.4\""));
        var second = cached.get("c-1", List.of("tier"), null);
        assertEquals("\"3.4\"", stub.last().ifNoneMatch());
        assertEquals(first, second);
        assertEquals(List.of(false, true), seen);
        assertEquals(1, cached.cacheHits());
        assertEquals(1, cached.cacheMisses());
    }

    @Test
    void aChangedRecordIsA200ThatReplacesTheCachedEntry() throws Exception {
        var cached = new ApiClient(HttpClient.newHttpClient(), stub.uri(), Json.STRICT, Backoff.NONE, ms -> {},
                8, CacheListener.NONE, ApiClient.MAX_IN_FLIGHT);
        stub.then(200, VIEW, Map.of("ETag", "\"3.4\""));
        cached.get("c-1");
        stub.then(200, VIEW.replace("\"record_version\": 4", "\"record_version\": 5"), Map.of("ETag", "\"3.5\""));
        assertEquals(5, cached.get("c-1").recordVersion());
        stub.then(304, "", Map.of("ETag", "\"3.5\""));
        assertEquals(5, cached.get("c-1").recordVersion());
        assertEquals("\"3.5\"", stub.last().ifNoneMatch());
        assertEquals(1, cached.cacheHits());
        assertEquals(2, cached.cacheMisses());
    }

    @Test
    void withoutACacheNoConditionalHeaderIsSent() throws Exception {
        stub.reply(200, VIEW);
        client.get("c-1");
        client.get("c-1");
        assertEquals(null, stub.last().ifNoneMatch());
        assertEquals(0, client.cacheHits() + client.cacheMisses());
    }

    @Test
    void requestsBeyondTheInFlightCapWaitForAPermit() throws Exception {
        var inFlight = new AtomicInteger();
        var peak = new AtomicInteger();
        HttpServer slow = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
        slow.setExecutor(Executors.newVirtualThreadPerTaskExecutor()); // handles requests in parallel
        slow.createContext("/", exchange -> {
            peak.accumulateAndGet(inFlight.incrementAndGet(), Math::max);
            try {
                Thread.sleep(50);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            inFlight.decrementAndGet();
            exchange.sendResponseHeaders(200, -1);
            exchange.close();
        });
        slow.start();
        var capped = new ApiClient(HttpClient.newHttpClient(),
                URI.create("http://127.0.0.1:" + slow.getAddress().getPort()), Json.STRICT, Backoff.NONE, ms -> {},
                0, CacheListener.NONE, 3);
        try (var agents = Executors.newVirtualThreadPerTaskExecutor()) {
            var calls = new ArrayList<Future<Boolean>>();
            for (int i = 0; i < 12; i++) {
                calls.add(agents.submit(capped::health));
            }
            for (var call : calls) {
                assertTrue(call.get());
            }
        } finally {
            slow.stop(0);
        }
        assertEquals(3, peak.get(), "at most 3 in flight, and 3 did run at once");
    }

    @Test
    void backoffDelaysAreFullJitterBelowTheCapAndSeeded() {
        var backoff = new Backoff(5, 25, 1000, 1);
        assertEquals(0, backoff.delayMs(3, 0, 0.0));
        assertEquals(199, backoff.delayMs(3, 0, 0.999), "U(0, 25 x 2^3)");
        assertEquals(999, backoff.delayMs(9, 0, 0.999), "capped at 1000");
        assertEquals(1500, backoff.delayMs(0, 1500, 0.5), "never less than Retry-After");
        assertEquals(backoff.unit(7), backoff.unit(7));
        assertTrue(backoff.unit(7) >= 0 && backoff.unit(7) < 1);
    }
}
