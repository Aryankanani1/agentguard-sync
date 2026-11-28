package dev.agentguard.client.dto;

import com.fasterxml.jackson.annotation.JsonInclude;
import java.util.List;

/** One field of {@code POST /records} (§3.2): a scalar's value, or a log's items. */
public record FieldInit(Kind kind, @JsonInclude(JsonInclude.Include.ALWAYS) Object value) {

    public static FieldInit scalar(Object value) {
        return new FieldInit(Kind.SCALAR, value);
    }

    public static FieldInit log(List<String> items) {
        return new FieldInit(Kind.LOG, items);
    }
}
