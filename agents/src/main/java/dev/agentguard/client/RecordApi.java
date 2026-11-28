package dev.agentguard.client;

import dev.agentguard.client.dto.CommitOutcome;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.LeaseOutcome;
import dev.agentguard.client.dto.RecordView;
import java.io.IOException;
import java.util.List;

/** The calls an agent makes during a task; {@link ApiClient} implements it, tests fake it. */
public interface RecordApi {

    RecordView get(String id, List<String> fields, Integer logTail) throws IOException, InterruptedException;

    CommitOutcome commit(String id, CommitRequest request) throws IOException, InterruptedException;

    LeaseOutcome acquireLease(String id, String agentId, long ttlMs) throws IOException, InterruptedException;

    boolean releaseLease(String id, String leaseId) throws IOException, InterruptedException;
}
