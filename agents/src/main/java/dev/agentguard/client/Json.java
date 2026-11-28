package dev.agentguard.client;

import com.fasterxml.jackson.annotation.JsonInclude;
import tools.jackson.databind.DeserializationFeature;
import tools.jackson.databind.PropertyNamingStrategies;
import tools.jackson.databind.json.JsonMapper;

/** The JSON settings of the wire format (DESIGN.md §3): snake_case names, {@code null} fields not sent. */
public final class Json {

    /** Ignores unknown fields, so fields a newer server adds (e.g. {@code rate_limited_total}, T4.3) don't break agents. */
    public static final JsonMapper MAPPER = mapper(false);

    /** Fails on unknown fields: the contract tests use it to prove the records mirror every field the server sends. */
    public static final JsonMapper STRICT = mapper(true);

    private Json() {}

    private static JsonMapper mapper(boolean failOnUnknown) {
        return JsonMapper.builder()
                .propertyNamingStrategy(PropertyNamingStrategies.SNAKE_CASE)
                .changeDefaultPropertyInclusion(incl -> incl.withValueInclusion(JsonInclude.Include.NON_NULL))
                .configure(DeserializationFeature.FAIL_ON_UNKNOWN_PROPERTIES, failOnUnknown)
                .build();
    }
}
