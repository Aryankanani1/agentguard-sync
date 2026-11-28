package dev.agentguard.bench;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.StringJoiner;

/**
 * {@code runs.csv}: one row per run, header written once. A row whose columns differ from the
 * file's header is refused rather than mixed in. {@code null} and NaN are empty cells; a cell
 * with a comma, quote or newline is quoted (RFC 4180).
 */
public final class CsvWriter {

    private CsvWriter() {}

    public static void append(Path file, Map<String, Object> row) throws IOException {
        String header = String.join(",", row.keySet());
        if (Files.exists(file) && Files.size(file) > 0) {
            String existing = Files.readAllLines(file, StandardCharsets.UTF_8).getFirst();
            if (!existing.equals(header)) {
                throw new IllegalStateException(file + " has other columns; move it away to start a new one");
            }
        } else {
            if (file.getParent() != null) {
                Files.createDirectories(file.getParent());
            }
            Files.writeString(file, header + "\n", StandardCharsets.UTF_8);
        }
        var line = new StringJoiner(",");
        row.values().forEach(v -> line.add(cell(v)));
        Files.writeString(file, line + "\n", StandardCharsets.UTF_8, StandardOpenOption.APPEND);
    }

    public static List<Map<String, String>> read(Path file) throws IOException {
        var rows = new ArrayList<Map<String, String>>();
        if (!Files.exists(file)) {
            return rows;
        }
        List<String> lines = Files.readAllLines(file, StandardCharsets.UTF_8);
        if (lines.isEmpty()) {
            return rows;
        }
        List<String> header = parse(lines.getFirst());
        for (String line : lines.subList(1, lines.size())) {
            List<String> cells = parse(line);
            var row = new LinkedHashMap<String, String>();
            for (int i = 0; i < header.size(); i++) {
                row.put(header.get(i), i < cells.size() ? cells.get(i) : "");
            }
            rows.add(row);
        }
        return rows;
    }

    static String cell(Object value) {
        if (value == null || (value instanceof Double d && d.isNaN())) {
            return "";
        }
        String s = value.toString();
        if (s.contains(",") || s.contains("\"") || s.contains("\n")) {
            return "\"" + s.replace("\"", "\"\"") + "\"";
        }
        return s;
    }

    static List<String> parse(String line) {
        var cells = new ArrayList<String>();
        var cell = new StringBuilder();
        boolean quoted = false;
        for (int i = 0; i < line.length(); i++) {
            char c = line.charAt(i);
            if (quoted) {
                if (c == '"' && i + 1 < line.length() && line.charAt(i + 1) == '"') {
                    cell.append('"');
                    i++;
                } else if (c == '"') {
                    quoted = false;
                } else {
                    cell.append(c);
                }
            } else if (c == '"') {
                quoted = true;
            } else if (c == ',') {
                cells.add(cell.toString());
                cell.setLength(0);
            } else {
                cell.append(c);
            }
        }
        cells.add(cell.toString());
        return cells;
    }
}
