package dev.agentguard.client.dto;

import com.fasterxml.jackson.annotation.JsonInclude;
import com.fasterxml.jackson.annotation.JsonSubTypes;
import com.fasterxml.jackson.annotation.JsonTypeInfo;

/** One operation of a commit (§3.4), tagged by {@code "op"}. */
@JsonTypeInfo(use = JsonTypeInfo.Id.NAME, include = JsonTypeInfo.As.PROPERTY, property = "op")
@JsonSubTypes({
    @JsonSubTypes.Type(value = Op.SetOp.class, name = "set"),
    @JsonSubTypes.Type(value = Op.AppendOp.class, name = "append")
})
public sealed interface Op permits Op.SetOp, Op.AppendOp {

    String field();

    /** Replace a scalar; {@code expectedVersion} is checked in {@code field} mode only. */
    record SetOp(String field, long expectedVersion, @JsonInclude(JsonInclude.Include.ALWAYS) Object value)
            implements Op {}

    /** Add one item to a log. Appends never conflict, in any mode. */
    record AppendOp(String field, String value) implements Op {}

    static Op set(String field, long expectedVersion, Object value) {
        return new SetOp(field, expectedVersion, value);
    }

    static Op append(String field, String value) {
        return new AppendOp(field, value);
    }
}
