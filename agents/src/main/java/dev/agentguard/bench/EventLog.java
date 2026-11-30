package dev.agentguard.bench;

import dev.agentguard.client.Json;
import dev.agentguard.strategy.Event;
import dev.agentguard.strategy.EventSink;
import java.io.BufferedOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.locks.ReentrantLock;

/**
 * {@code events/<run-id>.jsonl}: one JSON line per event (NFR-OBS-03), one stream behind a
 * {@link ReentrantLock} (ADR-022 L4). Each event is serialized to UTF-8 bytes before the lock is
 * taken, so the lock only covers a byte copy: with thousands of agents, encoding inside it made
 * them queue (T5.1 profile).
 */
public final class EventLog implements EventSink, AutoCloseable {

    private static final byte[] NEWLINE = {'\n'};

    private final BufferedOutputStream out;
    private final ReentrantLock lock = new ReentrantLock();

    private EventLog(BufferedOutputStream out) {
        this.out = out;
    }

    public static EventLog open(Path file) throws IOException {
        if (file.getParent() != null) {
            Files.createDirectories(file.getParent());
        }
        return new EventLog(new BufferedOutputStream(Files.newOutputStream(file), 64 * 1024));
    }

    @Override
    public void emit(Event event) {
        byte[] line = Json.MAPPER.writeValueAsBytes(event); // serialize and encode outside the lock
        lock.lock();
        try {
            out.write(line);
            out.write(NEWLINE);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        } finally {
            lock.unlock();
        }
    }

    @Override
    public void close() throws IOException {
        lock.lock();
        try {
            out.close();
        } finally {
            lock.unlock();
        }
    }
}
