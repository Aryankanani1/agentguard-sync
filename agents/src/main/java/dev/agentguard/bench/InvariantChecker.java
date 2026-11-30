package dev.agentguard.bench;

import dev.agentguard.client.dto.FieldView;
import dev.agentguard.client.dto.RecordView;
import dev.agentguard.workload.SeedData;
import dev.agentguard.workload.Views;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.StringJoiner;
import java.util.stream.Collectors;

/**
 * DESIGN.md §12: compare the final records (GET with {@code log_tail=1000}) and {@code /stats} with
 * the ledger. Every field starts at version 1; notes start empty.
 */
public final class InvariantChecker {

    private InvariantChecker() {}

    public static Invariants check(List<SeedData.Customer> initial, Ledger ledger, Map<String, RecordView> finals,
            long staleCommits) {
        var details = new StringJoiner("; ");
        boolean i1 = true;
        boolean i2 = true;
        boolean i4 = true;
        long drift = 0;
        // Group once: scanning the whole ledger per record was quadratic (T5.1 profile).
        Map<String, List<Ledger.Entry>> byRecord = ledger.entries().stream()
                .collect(Collectors.groupingBy(Ledger.Entry::recordId));
        for (SeedData.Customer c : initial) {
            RecordView view = finals.get(c.id());
            List<Ledger.Entry> mine = byRecord.getOrDefault(c.id(), List.of());

            long balance = Views.number(view, SeedData.BALANCE);
            long expectedBalance = c.balance() + sum(mine, SeedData.BALANCE);
            long lifetime = Views.number(view, SeedData.LIFETIME_VALUE);
            long expectedLifetime = c.lifetimeValue() + sum(mine, SeedData.LIFETIME_VALUE);
            drift += Math.abs(balance - expectedBalance);
            if (balance != expectedBalance || lifetime != expectedLifetime) {
                i1 = false;
                details.add("I1 " + c.id() + " balance " + balance + " expected " + expectedBalance
                        + ", lifetime_value " + lifetime + " expected " + expectedLifetime);
            }

            FieldView notes = view.fields().get(SeedData.NOTES);
            List<String> appended = mine.stream().filter(e -> e.op().equals("append")).map(Ledger.Entry::value).sorted().toList();
            var items = new ArrayList<String>();
            notes.value().forEach(item -> items.add(item.stringValue()));
            items.sort(null);
            if (notes.length() != appended.size() || !items.equals(appended)) {
                i2 = false;
                details.add("I2 " + c.id() + " notes " + notes.length() + " expected " + appended.size()
                        + (items.equals(appended) ? "" : ", items differ"));
            }

            long commits = mine.stream().map(Ledger.Entry::taskId).distinct().count();
            if (view.recordVersion() != 1 + commits) {
                i4 = false;
                details.add("I4 " + c.id() + " record_version " + view.recordVersion() + " expected " + (1 + commits));
            }
            for (var field : view.fields().entrySet()) {
                long writes = mine.stream().filter(e -> e.field().equals(field.getKey())).count();
                if (field.getValue().version() != 1 + writes) {
                    i4 = false;
                    details.add("I4 " + c.id() + "." + field.getKey() + " version " + field.getValue().version()
                            + " expected " + (1 + writes));
                }
            }
        }
        boolean i3 = staleCommits == 0;
        if (!i3) {
            details.add("I3 stale_commits_total=" + staleCommits);
        }
        return new Invariants(i1, i2, i3, i4, drift, details.toString());
    }

    private static long sum(List<Ledger.Entry> entries, String field) {
        return entries.stream().filter(e -> e.field().equals(field) && e.delta() != null).mapToLong(Ledger.Entry::delta).sum();
    }
}
