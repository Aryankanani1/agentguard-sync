package dev.agentguard.client;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicReference;

/** A one-route HTTP server for unit tests: answers every request with a canned reply and keeps the last request. */
final class StubServer implements AutoCloseable {

    record Seen(String method, String pathAndQuery, String contentType, String body) {}

    private record Reply(int status, String body) {}

    private final HttpServer server;
    private final AtomicReference<Reply> reply = new AtomicReference<>(new Reply(200, ""));
    private final AtomicReference<Seen> seen = new AtomicReference<>();

    StubServer() throws IOException {
        server = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
        server.createContext("/", exchange -> {
            String body = new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
            seen.set(new Seen(exchange.getRequestMethod(), exchange.getRequestURI().toString(),
                    exchange.getRequestHeaders().getFirst("Content-Type"), body));
            Reply r = reply.get();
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
        reply.set(new Reply(status, body));
    }

    Seen last() {
        return seen.get();
    }

    @Override
    public void close() {
        server.stop(0);
    }
}
