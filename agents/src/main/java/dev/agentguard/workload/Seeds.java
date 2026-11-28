package dev.agentguard.workload;

import java.nio.charset.StandardCharsets;

/**
 * Stable 64-bit seeds for every random draw (NFR-REP-01). {@code hash64} is the DESIGN.md §16.4
 * definition: FNV-1a 64-bit, then the splitmix64 finalizer. Never {@code String.hashCode} or
 * {@code Objects.hash}: 32 bits, and not meant as a seed.
 */
public final class Seeds {

    private static final long FNV_OFFSET = 0xcbf29ce484222325L;
    private static final long FNV_PRIME = 0x100000001b3L;
    private static final String SEPARATOR = "\u001f"; // unit separator: not in ids or numbers

    private Seeds() {}

    public static long hash64(byte[] bytes) {
        long h = FNV_OFFSET;
        for (byte b : bytes) {
            h ^= b & 0xff;
            h *= FNV_PRIME;
        }
        h ^= h >>> 30;
        h *= 0xbf58476d1ce4e5b9L;
        h ^= h >>> 27;
        h *= 0x94d049bb133111ebL;
        h ^= h >>> 31;
        return h;
    }

    /** The seed of a tuple, e.g. {@code of(seed, agentId, taskIndex, kind, attempt)}. */
    public static long of(String... parts) {
        return hash64(String.join(SEPARATOR, parts).getBytes(StandardCharsets.UTF_8));
    }
}
