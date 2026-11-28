package dev.agentguard.client;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

/**
 * A one-route HTTP server for unit tests: answers with the queued replies in order, then with the
 * default reply; keeps the last request and counts them.
 */
final class StubServer implements AutoCloseable {

    record Seen(String method, String pathAndQuery, String contentType, String body, String ifNoneMatch) {}

    private record Reply(int status, String body, Map<String, String> headers) {}

    private final HttpServer server;
    private final AtomicReference<Reply> reply = new AtomicReference<>(new Reply(200, "", Map.of()));
    private final ConcurrentLinkedQueue<Reply> queued = new ConcurrentLinkedQueue<>();
    private final AtomicInteger requests = new AtomicInteger();
    private final AtomicReference<Seen> seen = new AtomicReference<>();

    StubServer() throws IOException {
        server = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
        server.createContext("/", exchange -> {
            String body = new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
            seen.set(new Seen(exchange.getRequestMethod(), exchange.getRequestURI().toString(),
                    exchange.getRequestHeaders().getFirst("Content-Type"), body,
                    exchange.getRequestHeaders().getFirst("If-None-Match")));
            requests.incrementAndGet();
            Reply next = queued.poll();
            Reply r = next != null ? next : reply.get();
            r.headers().forEach((k, v) -> exchange.getResponseHeaders().set(k, v));
            byte[] out = r.body().getBytes(StandardCharsets.UTF_8);
            exchange.getResponseHeaders().set("Content-Type", "application/json");
            exchange.sendResponseHeaders(r.status(), out.length == 0 ? -1 : out.length);
            try (var os = exchange.getResponseBody()) {
                os.write(out);
            }
        });
        server.start();
    }

    URI uri() {
        return URI.create("http://127.0.0.1:" + server.getAddress().getPort());
    }

    void reply(int status, String body) {
        reply.set(new Reply(status, body, Map.of()));
    }

    /** Queue one reply, answered before the default one. */
    void then(int status, String body, Map<String, String> headers) {
        queued.add(new Reply(status, body, headers));
    }

    int requests() {
        return requests.get();
    }

    Seen last() {
        return seen.get();
    }

    @Override
    public void close() {
        server.stop(0);
    }
}
