package dev.agentguard.strategy;

import dev.agentguard.client.RecordApi;
import dev.agentguard.client.dto.CommitOutcome;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.ConflictEntry;
import dev.agentguard.client.dto.ConflictResponse;
import dev.agentguard.client.dto.LeaseOutcome;
import dev.agentguard.client.dto.LeaseResponse;
import dev.agentguard.client.dto.LockedResponse;
import dev.agentguard.client.dto.Op;
import dev.agentguard.client.dto.RecordView;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.Function;

/**
 * A scripted {@link RecordApi} for strategy tests. GETs return {@code views} in order (the last one
 * repeats); commits return the scripted outcomes in order, then commit. Thread-safe, no locks.
 * {@code active} counts tasks between their GET and their commit, to check S0's mutual exclusion.
 */
final class FakeApi implements RecordApi {

    final AtomicInteger gets = new AtomicInteger();
    final AtomicInteger commits = new AtomicInteger();
    final AtomicInteger acquires = new AtomicInteger();
    final ConcurrentLinkedQueue<String> released = new ConcurrentLinkedQueue<>();
    final ConcurrentLinkedQueue<CommitRequest> requests = new ConcurrentLinkedQueue<>();
    final ConcurrentLinkedQueue<Function<CommitRequest, CommitOutcome>> commitScript = new ConcurrentLinkedQueue<>();
    final ConcurrentLinkedQueue<LeaseOutcome> leaseScript = new ConcurrentLinkedQueue<>();
    final AtomicInteger active = new AtomicInteger();
    final AtomicInteger maxActive = new AtomicInteger();
    private final List<RecordView> views;
    volatile Function<CommitRequest, CommitOutcome> always;
    volatile RuntimeException commitFailure;

    FakeApi(RecordView... views) {
        this.views = List.of(views);
    }

    @Override
    public RecordView get(String id, List<String> fields, Integer logTail) {
        maxActive.accumulateAndGet(active.incrementAndGet(), Math::max);
        int n = gets.getAndIncrement();
        return views.get(Math.min(n, views.size() - 1));
    }

    @Override
    public CommitOutcome commit(String id, CommitRequest request) {
        commits.incrementAndGet();
        requests.add(request);
        active.decrementAndGet();
        if (commitFailure != null) {
            throw commitFailure;
        }
        var scripted = commitScript.poll();
        if (scripted != null) {
            return scripted.apply(request);
        }
        return always != null ? always.apply(request) : ok(request);
    }

    @Override
    public LeaseOutcome acquireLease(String id, String agentId, long ttlMs) {
        acquires.incrementAndGet();
        LeaseOutcome scripted = leaseScript.poll();
        return scripted != null ? scripted : new LeaseResponse("l-" + acquires.get(), System.currentTimeMillis() + ttlMs);
    }

    @Override
    public boolean releaseLease(String id, String leaseId) {
        released.add(leaseId);
        return true;
    }

    static CommitResponse ok(CommitRequest request) {
        var versions = new LinkedHashMap<String, Long>();
        for (Op op : request.ops()) {
            versions.put(op.field(), 99L);
        }
        return new CommitResponse(true, 100, request.incarnation(), versions, false);
    }

    static Function<CommitRequest, CommitOutcome> conflict(ConflictEntry... entries) {
        return request -> new ConflictResponse(false, "version_conflict", 50, request.incarnation(), List.of(entries));
    }

    static LockedResponse locked() {
        return new LockedResponse("locked", "lease held by billing-1", "billing-1", 10);
    }
}
