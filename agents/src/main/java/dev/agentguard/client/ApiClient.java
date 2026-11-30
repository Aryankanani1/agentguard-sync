package dev.agentguard.client;

import dev.agentguard.client.dto.CommitOutcome;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.CreateRecordRequest;
import dev.agentguard.client.dto.CreateRecordResponse;
import dev.agentguard.client.dto.FieldInit;
import dev.agentguard.client.dto.LeaseOutcome;
import dev.agentguard.client.dto.LeaseRequest;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.LockedResponse;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.client.dto.StatsResponse;
import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
import java.util.List;
import java.util.Map;
import java.util.StringJoiner;
import java.util.concurrent.Semaphore;
import java.util.concurrent.atomic.AtomicLong;
import tools.jackson.core.JacksonException;
import tools.jackson.databind.JsonNode;
import tools.jackson.databind.json.JsonMapper;

/**
 * Typed client for every endpoint of DESIGN.md §3 (FR-A01) over one shared {@link HttpClient}.
 * Thread-safe; its calls block, which is what virtual threads are for.
 *
 * <p>Expected outcomes are values: a 409 {@code version_conflict} is a {@link ConflictResponse}
 * and a 423 {@code locked} is a {@link LockedResponse}. Any other non-success status throws
 * {@link ApiException}, after 429 and 503 have been retried per {@link Backoff} (ADR-022).
 * Record ids follow §3.2 ({@code [A-Za-z0-9_.:-]}), so they go into the path as they are.
 */
public final class ApiClient implements RecordApi {

    public static final URI DEFAULT_BASE = URI.create("http://127.0.0.1:8080");

    private static final Duration CONNECT_TIMEOUT = Duration.ofSeconds(5);
    private static final Duration REQUEST_TIMEOUT = Duration.ofSeconds(30);

    /**
     * Requests in flight at once; the rest wait for a permit. The JDK client opens one connection
     * per concurrent HTTP/1.1 request and has no per-host cap, so 15,000 agents starting together
     * held 15,000 sockets and hit macOS's 10,240 files per process (T5.1).
     */
    static final int MAX_IN_FLIGHT = 1_000;

    /** How a backoff wait happens; tests record the waits instead. */
    interface Sleeper {
        void sleep(long ms) throws InterruptedException;
    }

    private final HttpClient http;
    private final String base;
    private final JsonMapper json;
    private final Backoff backoff;
    private final Sleeper sleeper;
    private final Semaphore inFlight; // fair: waiting agents go in arrival order
    private final AtomicLong draws = new AtomicLong();
    private final VersionedRecordCache cache; // null when off
    private final CacheListener cacheListener;
    private final AtomicLong cacheHits = new AtomicLong();
    private final AtomicLong cacheMisses = new AtomicLong();

    public ApiClient(URI base) {
        this(base, Json.MAPPER);
    }

    public ApiClient(URI base, JsonMapper json) {
        this(base, json, Backoff.DEFAULT);
    }

    public ApiClient(URI base, JsonMapper json, Backoff backoff) {
        this(base, json, backoff, 0, CacheListener.NONE);
    }

    /** {@code cacheCapacity} 0 = no cache; otherwise GETs are revalidated with {@code If-None-Match} (§16.2). */
    public ApiClient(URI base, JsonMapper json, Backoff backoff, int cacheCapacity, CacheListener cacheListener) {
        this(HttpClient.newBuilder()
                        // The server speaks HTTP/1.1; this skips the h2c upgrade attempt.
                        .version(HttpClient.Version.HTTP_1_1)
                        .connectTimeout(CONNECT_TIMEOUT)
                        .build(),
                base, json, backoff, Thread::sleep, cacheCapacity, cacheListener, MAX_IN_FLIGHT);
    }

    ApiClient(HttpClient http, URI base, JsonMapper json, Backoff backoff, Sleeper sleeper,
            int cacheCapacity, CacheListener cacheListener, int maxInFlight) {
        if (cacheCapacity < 0) {
            throw new IllegalArgumentException("cache capacity must be >= 0, got " + cacheCapacity);
        }
        this.http = http;
        this.base = base.toString().replaceAll("/+$", "");
        this.json = json;
        this.backoff = backoff;
        this.sleeper = sleeper;
        this.inFlight = new Semaphore(maxInFlight, true);
        this.cache = cacheCapacity == 0 ? null : new VersionedRecordCache(cacheCapacity);
        this.cacheListener = cacheListener;
    }

    /** GETs answered 304 from the cache. */
    public long cacheHits() {
        return cacheHits.get();
    }

    /** GETs answered 200 while the cache was on (first read or a changed record). */
    public long cacheMisses() {
        return cacheMisses.get();
    }

    /** {@code GET /health}: true on 200, false when nothing answers. */
    public boolean health() throws InterruptedException {
        try {
            return send("GET", "/health", null).statusCode() == 200;
        } catch (IOException e) {
            return false; // refused or reset: not up (yet)
        }
    }

    /** {@code POST /records} → 201. */
    public CreateRecordResponse create(String id, Map<String, FieldInit> fields)
            throws IOException, InterruptedException {
        return expect(send("POST", "/records", new CreateRecordRequest(id, fields)), 201, CreateRecordResponse.class);
    }

    /** {@code GET /records/{id}}: all fields, the last 20 log items. */
    public RecordView get(String id) throws IOException, InterruptedException {
        return get(id, List.of(), null);
    }

    /** {@code GET /records/{id}?fields=a,b&log_tail=n}; an empty list means all fields, {@code null} the default tail. */
    @Override
    public RecordView get(String id, List<String> fields, Integer logTail) throws IOException, InterruptedException {
        var query = new StringJoiner("&", "?", "").setEmptyValue("");
        if (!fields.isEmpty()) {
            query.add("fields=" + String.join(",", fields));
        }
        if (logTail != null) {
            query.add("log_tail=" + logTail);
        }
        String path = "/records/" + id + query;
        if (cache == null) {
            return expect(send("GET", path, null), 200, RecordView.class);
        }
        VersionedRecordCache.Entry cached = cache.get(path);
        var response = send("GET", path, null, cached == null ? null : cached.etag());
        if (response.statusCode() == 304 && cached != null) {
            cacheHits.incrementAndGet();
            cacheListener.accessed(path, true);
            return cached.view();
        }
        RecordView view = expect(response, 200, RecordView.class);
        response.headers().firstValue("ETag").ifPresent(tag -> cache.put(path, tag, view));
        cacheMisses.incrementAndGet();
        cacheListener.accessed(path, false);
        return view;
    }

    /** {@code POST /records/{id}/commit} → committed (200) or a version conflict (409). */
    @Override
    public CommitOutcome commit(String id, CommitRequest request) throws IOException, InterruptedException {
        var response = send("POST", "/records/" + id + "/commit", request);
        if (response.statusCode() == 200) {
            return read(response, CommitResponse.class);
        }
        if (response.statusCode() == 409 && "version_conflict".equals(errorCode(response))) {
            return read(response, ConflictResponse.class);
        }
        throw error(response);
    }

    /** {@code POST /records/{id}/lease} → granted (200) or held by another agent (423 {@code locked}). */
    @Override
    public LeaseOutcome acquireLease(String id, String agentId, long ttlMs) throws IOException, InterruptedException {
        var response = send("POST", "/records/" + id + "/lease", new LeaseRequest(agentId, ttlMs));
        if (response.statusCode() == 200) {
            return read(response, LeaseResponse.class);
        }
        if (response.statusCode() == 423 && "locked".equals(errorCode(response))) {
            return read(response, LockedResponse.class);
        }
        throw error(response);
    }

    /** {@code DELETE /records/{id}/lease/{leaseId}}: true if released, false if unknown or already expired (404). */
    @Override
    public boolean releaseLease(String id, String leaseId) throws IOException, InterruptedException {
        var response = send("DELETE", "/records/" + id + "/lease/" + leaseId, null);
        return switch (response.statusCode()) {
            case 204 -> true;
            case 404 -> false;
            default -> throw error(response);
        };
    }

    /** {@code GET /stats}. */
    public StatsResponse stats() throws IOException, InterruptedException {
        return expect(send("GET", "/stats", null), 200, StatsResponse.class);
    }

    /** {@code POST /admin/reset} → 204; 404 when the server runs without {@code --enable-admin}. */
    public void reset() throws IOException, InterruptedException {
        var response = send("POST", "/admin/reset", null);
        if (response.statusCode() != 204) {
            throw error(response);
        }
    }

    private HttpResponse<String> send(String method, String path, Object body)
            throws IOException, InterruptedException {
        return send(method, path, body, null);
    }

    private HttpResponse<String> send(String method, String path, Object body, String ifNoneMatch)
            throws IOException, InterruptedException {
        var request = HttpRequest.newBuilder(URI.create(base + path)).timeout(REQUEST_TIMEOUT);
        if (ifNoneMatch != null) {
            request.header("If-None-Match", ifNoneMatch);
        }
        if (body == null) {
            request.method(method, HttpRequest.BodyPublishers.noBody());
        } else {
            request.header("Content-Type", "application/json")
                    .method(method, HttpRequest.BodyPublishers.ofByteArray(json.writeValueAsBytes(body)));
        }
        HttpRequest built = request.build();
        for (int retry = 0; ; retry++) {
            HttpResponse<String> response;
            inFlight.acquire();
            try {
                response = http.send(built, HttpResponse.BodyHandlers.ofString());
            } finally {
                inFlight.release(); // the body is read, so the connection is back in the pool
            }
            int status = response.statusCode();
            if ((status != 429 && status != 503) || retry >= backoff.maxRetries()) {
                return response;
            }
            sleeper.sleep(backoff.delayMs(retry, retryAfterMs(response), backoff.unit(draws.getAndIncrement())));
        }
    }

    /** {@code retry_after_ms} from a 429 body, else the {@code Retry-After} header (seconds), else 0. */
    private long retryAfterMs(HttpResponse<String> response) {
        try {
            JsonNode ms = json.readTree(response.body()).get("retry_after_ms");
            if (ms != null && ms.isIntegralNumber()) {
                return ms.longValue();
            }
        } catch (JacksonException e) {
            // not JSON: fall back to the header
        }
        return response.headers().firstValue("Retry-After").map(s -> {
            try {
                return Long.parseLong(s.trim()) * 1000;
            } catch (NumberFormatException e) {
                return 0L; // an HTTP-date: not sent by this server
            }
        }).orElse(0L);
    }

    private <T> T expect(HttpResponse<String> response, int status, Class<T> type) {
        if (response.statusCode() != status) {
            throw error(response);
        }
        return read(response, type);
    }

    private <T> T read(HttpResponse<String> response, Class<T> type) {
        try {
            return json.readValue(response.body(), type);
        } catch (JacksonException e) {
            throw new ApiException(response.statusCode(), "invalid_response", response.body());
        }
    }

    private ApiException error(HttpResponse<String> response) {
        String code = errorCode(response);
        if (response.statusCode() == 429 && code.equals("rate_limited")) {
            return new RateLimitedException(retryAfterMs(response), response.body());
        }
        return new ApiException(response.statusCode(), code, response.body());
    }

    private String errorCode(HttpResponse<String> response) {
        try {
            JsonNode code = json.readTree(response.body()).get("error");
            return code != null && code.isString() ? code.stringValue() : "unknown";
        } catch (JacksonException e) {
            return "unknown"; // not JSON, e.g. a proxy's HTML page
        }
    }
}
