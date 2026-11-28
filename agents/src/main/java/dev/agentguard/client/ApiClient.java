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
import tools.jackson.core.JacksonException;
import tools.jackson.databind.JsonNode;
import tools.jackson.databind.json.JsonMapper;

/**
 * Typed client for every endpoint of DESIGN.md §3 (FR-A01) over one shared {@link HttpClient}.
 * Thread-safe; its calls block, which is what virtual threads are for.
 *
 * <p>Expected outcomes are values: a 409 {@code version_conflict} is a {@link ConflictResponse}
 * and a 423 {@code locked} is a {@link LockedResponse}. Any other non-success status throws
 * {@link ApiException}. Backing off on 429/503 is the caller's job (ADR-022, T2.4).
 * Record ids follow §3.2 ({@code [A-Za-z0-9_.:-]}), so they go into the path as they are.
 */
public final class ApiClient {

    public static final URI DEFAULT_BASE = URI.create("http://127.0.0.1:8080");

    private static final Duration CONNECT_TIMEOUT = Duration.ofSeconds(5);
    private static final Duration REQUEST_TIMEOUT = Duration.ofSeconds(30);

    private final HttpClient http;
    private final String base;
    private final JsonMapper json;

    public ApiClient(URI base) {
        this(base, Json.MAPPER);
    }

    public ApiClient(URI base, JsonMapper json) {
        this(HttpClient.newBuilder()
                        // The server speaks HTTP/1.1; this skips the h2c upgrade attempt.
                        .version(HttpClient.Version.HTTP_1_1)
                        .connectTimeout(CONNECT_TIMEOUT)
                        .build(),
                base, json);
    }

    public ApiClient(HttpClient http, URI base, JsonMapper json) {
        this.http = http;
        this.base = base.toString().replaceAll("/+$", "");
        this.json = json;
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
    public RecordView get(String id, List<String> fields, Integer logTail) throws IOException, InterruptedException {
        var query = new StringJoiner("&", "?", "").setEmptyValue("");
        if (!fields.isEmpty()) {
            query.add("fields=" + String.join(",", fields));
        }
        if (logTail != null) {
            query.add("log_tail=" + logTail);
        }
        return expect(send("GET", "/records/" + id + query, null), 200, RecordView.class);
    }

    /** {@code POST /records/{id}/commit} → committed (200) or a version conflict (409). */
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
        var request = HttpRequest.newBuilder(URI.create(base + path)).timeout(REQUEST_TIMEOUT);
        if (body == null) {
            request.method(method, HttpRequest.BodyPublishers.noBody());
        } else {
            request.header("Content-Type", "application/json")
                    .method(method, HttpRequest.BodyPublishers.ofByteArray(json.writeValueAsBytes(body)));
        }
        return http.send(request.build(), HttpResponse.BodyHandlers.ofString());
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
        return new ApiException(response.statusCode(), errorCode(response), response.body());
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
