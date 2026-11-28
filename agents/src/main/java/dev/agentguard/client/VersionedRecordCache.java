package dev.agentguard.client;

import dev.agentguard.client.dto.RecordView;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.locks.ReentrantLock;

/**
 * A bounded LRU of GET responses keyed by request path (id + query), each with its {@code ETag}
 * (DESIGN.md §16.2, FR-A09). An entry is only ever returned after the server answered 304 to its
 * {@code ETag}, so it is exactly as fresh as a full GET. One {@link ReentrantLock} guards the map,
 * whose access order makes every {@code get} a structural change; no monitor locks (ADR-011).
 */
public final class VersionedRecordCache {

    public record Entry(String etag, RecordView view) {}

    private final ReentrantLock lock = new ReentrantLock();
    private final LinkedHashMap<String, Entry> map;

    public VersionedRecordCache(int capacity) {
        if (capacity < 1) {
            throw new IllegalArgumentException("cache capacity must be >= 1, got " + capacity);
        }
        this.map = new LinkedHashMap<>(16, 0.75f, true) {
            @Override
            protected boolean removeEldestEntry(Map.Entry<String, Entry> eldest) {
                return size() > capacity;
            }
        };
    }

    /** The entry for {@code key}, now the most recently used; {@code null} if absent. */
    public Entry get(String key) {
        lock.lock();
        try {
            return map.get(key);
        } finally {
            lock.unlock();
        }
    }

    public void put(String key, String etag, RecordView view) {
        lock.lock();
        try {
            map.put(key, new Entry(etag, view));
        } finally {
            lock.unlock();
        }
    }

    public int size() {
        lock.lock();
        try {
            return map.size();
        } finally {
            lock.unlock();
        }
    }

    /** Keys from least to most recently used (tests). */
    List<String> keysOldestFirst() {
        lock.lock();
        try {
            return List.copyOf(map.keySet());
        } finally {
            lock.unlock();
        }
    }
}
