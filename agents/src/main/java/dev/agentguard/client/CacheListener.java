package dev.agentguard.client;

/** Told about every GET while the client cache is on: {@code hit} = the server answered 304. */
@FunctionalInterface
public interface CacheListener {

    CacheListener NONE = (path, hit) -> {};

    void accessed(String path, boolean hit);
}
