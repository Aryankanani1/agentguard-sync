package dev.agentguard.workload;

import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.RecordView;
import tools.jackson.databind.JsonNode;

/** Typed access to the scalars of a {@link RecordView}. */
public final class Views {

    private Views() {}

    public static FieldView field(RecordView view, String name) {
        FieldView field = view.fields().get(name);
        if (field == null) {
            throw new IllegalArgumentException("the view of " + view.id() + " has no field " + name);
        }
        return field;
    }

    /** A string as itself, anything else as its JSON text. */
    public static String text(RecordView view, String name) {
        JsonNode value = field(view, name).value();
        return value.isString() ? value.stringValue() : value.toString();
    }

    public static long number(RecordView view, String name) {
        JsonNode value = field(view, name).value();
        if (!value.isIntegralNumber()) {
            throw new IllegalArgumentException(view.id() + "." + name + " is not an integer: " + value);
        }
        return value.longValue();
    }

    public static long version(RecordView view, String name) {
        return field(view, name).version();
    }
}
