package dev.agentguard.client.dto;

import java.util.List;
import java.util.Map;

/**
 * Body of {@code POST /records/{id}/commit} (§3.4). {@code incarnation} comes from the GET (or
 * create) the agent's view came from. {@code null} optional fields are not sent.
 */
public record CommitRequest(
        String agentId,
        String taskId,
        Mode mode,
        long incarnation,
        Long expectedRecordVersion,
        String leaseId,
        Map<String, Long> readSet,
        List<Op> ops) {

    public static CommitRequest unchecked(
            String agentId, String taskId, long incarnation, Map<String, Long> readSet, List<Op> ops) {
        return new CommitRequest(agentId, taskId, Mode.UNCHECKED, incarnation, null, null, readSet, ops);
    }

    public static CommitRequest record(
            String agentId, String taskId, long incarnation, long expectedRecordVersion,
            Map<String, Long> readSet, List<Op> ops) {
        return new CommitRequest(
                agentId, taskId, Mode.RECORD, incarnation, expectedRecordVersion, null, readSet, ops);
    }

    public static CommitRequest field(
            String agentId, String taskId, long incarnation, Map<String, Long> readSet, List<Op> ops) {
        return new CommitRequest(agentId, taskId, Mode.FIELD, incarnation, null, null, readSet, ops);
    }

    public static CommitRequest lease(
            String agentId, String taskId, long incarnation, String leaseId,
            Map<String, Long> readSet, List<Op> ops) {
        return new CommitRequest(agentId, taskId, Mode.LEASE, incarnation, null, leaseId, readSet, ops);
    }
}
