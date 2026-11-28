package dev.agentguard.strategy;

/** Where strategies send their events; must be safe to call from many virtual threads. */
@FunctionalInterface
public interface EventSink {

    EventSink NONE = event -> {};

    void emit(Event event);
}
