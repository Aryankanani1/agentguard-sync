package dev.agentguard.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.RecordView;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import org.junit.jupiter.api.Test;

/** The LRU of DESIGN.md §16.2 (FR-A09). */
class VersionedRecordCacheTest {

    private static RecordView view(String id, long version) {
        return new RecordView(id, version, 3, Map.of());
    }

    @Test
    void evictsTheLeastRecentlyUsedEntryAtCapacity() {
        var cache = new VersionedRecordCache(2);
        cache.put("/records/a", "\"3.1\"", view("a", 1));
        cache.put("/records/b", "\"3.1\"", view("b", 1));
        cache.put("/records/c", "\"3.1\"", view("c", 1));
        assertNull(cache.get("/records/a"), "a was the eldest");
        assertEquals(List.of("/records/b", "/records/c"), cache.keysOldestFirst());
        assertEquals(2, cache.size());
    }

    @Test
    void getRefreshesRecency() {
        var cache = new VersionedRecordCache(2);
        cache.put("/records/a", "\"3.1\"", view("a", 1));
        cache.put("/records/b", "\"3.1\"", view("b", 1));
        assertEquals("a", cache.get("/records/a").view().id());
        cache.put("/records/c", "\"3.1\"", view("c", 1));
        assertNull(cache.get("/records/b"), "b became the eldest after a was read");
        assertEquals(List.of("/records/a", "/records/c"), cache.keysOldestFirst());
    }

    @Test
    void putReplacesTheEntryForTheSameKey() {
        var cache = new VersionedRecordCache(4);
        cache.put("/records/a", "\"3.1\"", view("a", 1));
        cache.put("/records/a", "\"3.2\"", view("a", 2));
        assertEquals("\"3.2\"", cache.get("/records/a").etag());
        assertEquals(2, cache.get("/records/a").view().recordVersion());
        assertEquals(1, cache.size());
    }

    @Test
    void sixteenVirtualThreadsLoseOrCorruptNothing() throws Exception {
        var cache = new VersionedRecordCache(16 * 200);
        try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            var futures = new ArrayList<Future<?>>();
            for (int t = 0; t < 16; t++) {
                int thread = t;
                futures.add(executor.submit(() -> {
                    for (int i = 0; i < 200; i++) {
                        String id = thread + "-" + i;
                        cache.put("/records/" + id, "\"3." + i + "\"", view(id, i));
                        cache.get("/records/" + thread + "-" + (i / 2)); // reads reorder the list concurrently
                    }
                    return null;
                }));
            }
            for (var f : futures) {
                f.get();
            }
        }
        assertEquals(16 * 200, cache.size());
        for (int t = 0; t < 16; t++) {
            for (int i = 0; i < 200; i++) {
                var e = cache.get("/records/" + t + "-" + i);
                assertEquals(t + "-" + i, e.view().id());
                assertEquals(i, e.view().recordVersion());
                assertEquals("\"3." + i + "\"", e.etag());
            }
        }
    }

    @Test
    void sizeStaysWithinCapacityUnderConcurrentChurn() throws Exception {
        var cache = new VersionedRecordCache(32);
        try (var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            for (int t = 0; t < 16; t++) {
                int thread = t;
                executor.submit(() -> {
                    for (int i = 0; i < 1_000; i++) {
                        cache.put("/records/" + ((thread * 7 + i) % 100), "\"3.1\"", view("x", 1));
                    }
                });
            }
        }
        assertTrue(cache.size() <= 32, "size " + cache.size());
    }

    @Test
    void capacityMustBePositive() {
        assertThrows(IllegalArgumentException.class, () -> new VersionedRecordCache(0));
    }
}
