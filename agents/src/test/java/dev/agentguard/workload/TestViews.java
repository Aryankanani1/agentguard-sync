package dev.agentguard.workload;

import dev.agentguard.client.Json;
import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.Kind;
import dev.agentguard.client.dto.RecordView;
import java.util.LinkedHashMap;

/** Builds {@link RecordView}s for unit tests, as a GET would return them. */
public final class TestViews {

    private TestViews() {}

    /** A view of {@code customer} with every scalar at version {@code version}. */
    public static RecordView of(SeedData.Customer customer, long version) {
        var fields = new LinkedHashMap<String, FieldView>();
        customer.fields().forEach((name, init) -> {
            if (init.kind() == Kind.SCALAR) {
                fields.put(name, new FieldView(Kind.SCALAR, Json.MAPPER.valueToTree(init.value()), null, version, "system"));
            }
        });
        return new RecordView(customer.id(), 1, 3, fields);
    }

    /** {@code view} with one scalar replaced (new value, version + 1). */
    public static RecordView with(RecordView view, String field, Object value) {
        var fields = new LinkedHashMap<>(view.fields());
        FieldView old = fields.get(field);
        fields.put(field, new FieldView(Kind.SCALAR, Json.MAPPER.valueToTree(value), null, old.version() + 1, "other"));
        return new RecordView(view.id(), view.recordVersion() + 1, view.incarnation(), fields);
    }
}
