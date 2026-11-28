package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;

import dev.agentguard.client.ApiClient;
import dev.agentguard.client.Json;
import dev.agentguard.client.dto.CommitRequest;
import dev.agentguard.client.dto.CommitResponse;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.llm.CallKey;
import dev.agentguard.llm.Completion;
import dev.agentguard.llm.SimulatedLlm;
import dev.agentguard.llm.TokenModel;
import java.net.URI;
import java.util.List;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/** The workload against a live server: seed data is created as generated, and every role's commit is accepted. */
@Tag("integration")
class WorkloadContractTest {

    private final ApiClient client = new ApiClient(
            URI.create(System.getProperty("agentguard.url", ApiClient.DEFAULT_BASE.toString())), Json.STRICT);

    @Test
    void seedDataThenOneFieldModeTaskPerRoleAllCommit() throws Exception {
        client.reset();
        List<SeedData.Customer> customers = SeedData.create(client, 1, 2);
        for (SeedData.Customer c : customers) {
            RecordView view = client.get(c.id());
            assertEquals(c.name(), Views.text(view, SeedData.NAME));
            assertEquals(c.balance(), Views.number(view, SeedData.BALANCE));
            assertEquals(c.tier(), Views.text(view, SeedData.TIER));
        }

        var llm = new SimulatedLlm(TokenModel.DEFAULT, 0);
        long expectedBalance = customers.getFirst().balance();
        for (int agent = 0; agent < 5; agent++) { // one agent per role, all on cust-1
            TaskSpec generated = TaskGenerator.task(1, agent, 0, 1);
            RecordView view = client.get(generated.recordId(), generated.role().fieldsToFetch(), null);
            Completion completion = llm.complete(new CallKey(1, generated.agentId(), 0, 1),
                    PromptBuilder.prompt(generated, view), generated.outputTokens(), PromptBuilder.answer(generated, view));
            var request = CommitRequest.field(generated.agentId(), generated.agentId() + "/0", view.incarnation(),
                    OpsBuilder.readSet(generated.role(), view), OpsBuilder.ops(generated, view, completion));
            assertInstanceOf(CommitResponse.class, client.commit(generated.recordId(), request), generated.toString());
            expectedBalance += generated.billingDelta();
        }

        RecordView after = client.get("cust-1", List.of(), 10);
        assertEquals(1 + 5, after.recordVersion(), "one commit per role");
        assertEquals(expectedBalance, Views.number(after, SeedData.BALANCE));
        assertEquals(2L, after.fields().get(SeedData.NOTES).length(), "email and notes each appended once");
        assertEquals(0, client.stats().staleCommitsTotal());
    }
}
