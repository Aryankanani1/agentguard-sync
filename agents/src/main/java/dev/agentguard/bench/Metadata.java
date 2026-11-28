package dev.agentguard.bench;

import dev.agentguard.client.Json;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.TimeUnit;

/**
 * {@code metadata.json} (FR-B05, NFR-REP-05): git SHA and dirty flag, tools, machine, and what ran
 * (one run's config, or the whole matrix).
 */
final class Metadata {

    private Metadata() {}

    static void write(Path file, String runId, RunConfig cfg) throws IOException {
        var about = new LinkedHashMap<String, Object>();
        about.put("run_id", runId);
        about.put("config", cfg.describe());
        write(file, about);
    }

    /** The environment, then {@code about}. */
    static void write(Path file, Map<String, Object> about) throws IOException {
        var m = new LinkedHashMap<String, Object>();
        m.put("written_at", Instant.now().toString());
        m.put("git_sha", command("git", "rev-parse", "HEAD"));
        // results/ is this program's own output: a run must not mark its own checkout dirty.
        String status = command("git", "status", "--porcelain", "--", ".", ":(exclude)results");
        m.put("git_dirty", status == null ? null : !status.isEmpty());
        m.put("os", System.getProperty("os.name") + " " + System.getProperty("os.version") + " " + System.getProperty("os.arch"));
        m.put("cpu", cpu());
        m.put("cores", Runtime.getRuntime().availableProcessors());
        m.put("java", Runtime.version().toString());
        m.put("rustc", command("rustc", "--version"));
        m.putAll(about);
        Files.createDirectories(file.toAbsolutePath().getParent());
        Files.writeString(file, Json.MAPPER.writerWithDefaultPrettyPrinter().writeValueAsString(m) + "\n",
                StandardCharsets.UTF_8);
    }

    private static String cpu() throws IOException {
        Path cpuinfo = Path.of("/proc/cpuinfo");
        if (Files.isReadable(cpuinfo)) {
            return Files.readAllLines(cpuinfo).stream().filter(l -> l.startsWith("model name"))
                    .map(l -> l.substring(l.indexOf(':') + 1).trim()).findFirst().orElse(null);
        }
        return command("sysctl", "-n", "machdep.cpu.brand_string"); // macOS
    }

    /** Trimmed stdout, or {@code null} if the tool is missing, fails or takes over 5 s. */
    private static String command(String... cmd) {
        try {
            Process p = new ProcessBuilder(cmd).redirectError(ProcessBuilder.Redirect.DISCARD).start();
            String out = new String(p.getInputStream().readAllBytes(), StandardCharsets.UTF_8).trim();
            return p.waitFor(5, TimeUnit.SECONDS) && p.exitValue() == 0 ? out : null;
        } catch (IOException e) {
            return null;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return null;
        }
    }
}
