package dev.agentguard.workload;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import dev.agentguard.client.dto.RecordView;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Pattern;
import org.junit.jupiter.api.Test;

/** Prompts carry exactly the read set; answers are templates over the values read (FR-A03, FR-A07). */
class PromptBuilderTest {

    private static final Pattern FIELD_LINE = Pattern.compile("(?m)^- ([a-z_]+): (.*)$");
    private static final SeedData.Customer CUSTOMER = SeedData.customer(1, 1);
    private static final RecordView VIEW = TestViews.of(CUSTOMER, 1);

    private static TaskSpec task(Role role) {
        int agent = role.ordinal();
        return new TaskSpec(agent, role.agentId(agent), role, 3, CUSTOMER.id(), role.baseOutputTokens(),
                role == Role.BILLING ? -1_250 : 0);
    }

    private static Map<String, String> fieldLines(String prompt) {
        var lines = new LinkedHashMap<String, String>();
        FIELD_LINE.matcher(prompt).results().forEach(m -> lines.put(m.group(1), m.group(2)));
        return lines;
    }

    private static Object differentValue(String field) {
        return switch (field) {
            case "balance", "lifetime_value" -> 98_765L;
            case "tier" -> "platinum".equals(CUSTOMER.tier()) ? "bronze" : "platinum";
            default -> "Changed " + field;
        };
    }

    @Test
    void thePromptContainsExactlyTheReadSetFieldsWithTheirValues() {
        for (Role role : Role.values()) {
            var lines = fieldLines(PromptBuilder.prompt(task(role), VIEW));
            assertEquals(role.readSet(), List.copyOf(lines.keySet()), role.toString());
            lines.forEach((field, value) -> assertEquals(Views.text(VIEW, field), value, role + " " + field));
        }
    }

    @Test
    void theAnswerChangesWhenAnyReadValueChanges() {
        for (Role role : Role.values()) {
            String before = PromptBuilder.answer(task(role), VIEW);
            for (String field : role.readSet()) {
                String after = PromptBuilder.answer(task(role), TestViews.with(VIEW, field, differentValue(field)));
                assertNotEquals(before, after, role + " ignores " + field);
            }
        }
    }

    @Test
    void neitherPromptNorAnswerDependsOnFieldsOutsideTheReadSet() {
        for (Role role : Role.values()) {
            for (String field : VIEW.fields().keySet()) {
                if (role.readSet().contains(field)) {
                    continue;
                }
                RecordView changed = TestViews.with(VIEW, field, differentValue(field));
                assertEquals(PromptBuilder.prompt(task(role), VIEW), PromptBuilder.prompt(task(role), changed), role + " " + field);
                assertEquals(PromptBuilder.answer(task(role), VIEW), PromptBuilder.answer(task(role), changed), role + " " + field);
            }
        }
    }

    @Test
    void theEmailDraftStatesTheTierAndBalanceItSaw() {
        RecordView view = TestViews.with(TestViews.with(VIEW, "tier", "gold"), "balance", -4_205L);
        String answer = PromptBuilder.answer(task(Role.EMAIL), view);
        assertTrue(answer.contains("gold member"), answer);
        assertTrue(answer.contains("balance is -42.05"), answer);
        assertTrue(answer.startsWith("Dear " + CUSTOMER.name() + ","), answer);
    }

    @Test
    void moneyFormatsCentsWithTheSign() {
        assertEquals("0.05", PromptBuilder.money(5));
        assertEquals("-0.50", PromptBuilder.money(-50));
        assertEquals("1234.00", PromptBuilder.money(123_400));
    }
}
