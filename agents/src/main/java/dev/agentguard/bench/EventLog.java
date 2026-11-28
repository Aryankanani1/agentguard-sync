package dev.agentguard.bench;

import dev.agentguard.client.Json;
import dev.agentguard.strategy.Event;
import dev.agentguard.strategy.EventSink;
import java.io.BufferedWriter;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.locks.ReentrantLock;

/** {@code events/<run-id>.jsonl}: one JSON line per event (NFR-OBS-03), one writer behind a {@link ReentrantLock} (ADR-022 L4). */
public final class EventLog implements EventSink, AutoCloseable {

    private final BufferedWriter writer;
    private final ReentrantLock lock = new ReentrantLock();

    private EventLog(BufferedWriter writer) {
        this.writer = writer;
    }

    public static EventLog open(Path file) throws IOException {
        if (file.getParent() != null) {
            Files.createDirectories(file.getParent());
        }
        return new EventLog(Files.newBufferedWriter(file, StandardCharsets.UTF_8));
    }

    @Override
    public void emit(Event event) {
        String line = Json.MAPPER.writeValueAsString(event); // serialize outside the lock
        lock.lock();
        try {
            writer.write(line);
            writer.newLine();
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
            writer.close();
        } finally {
            lock.unlock();
        }
    }
}
