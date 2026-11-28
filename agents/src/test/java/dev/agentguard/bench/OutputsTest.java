package dev.agentguard.bench;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.Json;
import dev.agentguard.strategy.Event;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executors;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/** runs.csv and the JSONL event log (FR-B05, NFR-OBS-03). */
class OutputsTest {

    @TempDir
    Path dir;

    private static Map<String, Object> row(Object... kv) {
        var m = new LinkedHashMap<String, Object>();
        for (int i = 0; i < kv.length; i += 2) {
            m.put((String) kv[i], kv[i + 1]);
        }
        return m;
    }

    @Test
    void csvWritesTheHeaderOnceQuotesWhenNeededAndReadsBack() throws Exception {
        Path csv = dir.resolve("runs.csv");
        CsvWriter.append(csv, row("run_id", "a", "tokens", 10, "ratio", null, "details", "I1 x, \"y\""));
        CsvWriter.append(csv, row("run_id", "b", "tokens", 2.5, "ratio", Double.NaN, "details", ""));
        assertEquals(List.of("run_id,tokens,ratio,details", "a,10,,\"I1 x, \"\"y\"\"\"", "b,2.5,,"), Files.readAllLines(csv));
        var rows = CsvWriter.read(csv);
        assertEquals("I1 x, \"y\"", rows.get(0).get("details"));
        assertEquals("2.5", rows.get(1).get("tokens"));
    }

    @Test
    void csvRefusesARowWithDifferentColumns() throws Exception {
        Path csv = dir.resolve("runs.csv");
        CsvWriter.append(csv, row("run_id", "a"));
        assertThrows(IllegalStateException.class, () -> CsvWriter.append(csv, row("run_id", "b", "extra", 1)));
    }

    @Test
    void eventLogLinesStayWholeUnder16VirtualThreads() throws Exception {
        Path file = dir.resolve("events/run.jsonl");
        try (var log = EventLog.open(file); var executor = Executors.newVirtualThreadPerTaskExecutor()) {
            for (int t = 0; t < 16; t++) {
                int thread = t;
                executor.submit(() -> {
                    for (int i = 0; i < 500; i++) {
                        log.emit(new Event(i, "agent-" + thread, i, 1, "llm", Map.of("text", "x".repeat(200))));
                    }
                });
            }
        }
        List<String> lines = Files.readAllLines(file);
        assertEquals(16 * 500, lines.size());
        var seen = new HashSet<String>();
        for (String line : lines) {
            Event e = Json.STRICT.readValue(line, Event.class);
            assertTrue(seen.add(e.agent() + "/" + e.task()), "each event once");
        }
    }
}
