package dev.agentguard.workload;

import dev.agentguard.client.ApiClient;
import dev.agentguard.client.dto.FieldInit;
import java.io.IOException;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.SplittableRandom;

/**
 * The customer records of a run (DESIGN.md §9.1): {@code cust-1} … {@code cust-N}, with initial
 * values drawn from {@code hash64("customer", seed, index)}. Names are made up, emails use the
 * reserved {@code example.com} domain and phones the fictional 555-01xx range.
 */
public final class SeedData {

    public static final String NAME = "name";
    public static final String EMAIL = "email";
    public static final String PHONE = "phone";
    public static final String TIER = "tier";
    public static final String BALANCE = "balance";
    public static final String LIFETIME_VALUE = "lifetime_value";
    public static final String LAST_EMAIL_DRAFT = "last_email_draft";
    public static final String NOTES = "notes";

    private static final List<String> FIRST = List.of("Ada", "Ben", "Cleo", "Dev", "Eli", "Fay", "Gus", "Hana");
    private static final List<String> LAST =
            List.of("Archer", "Brook", "Castell", "Dorn", "Ember", "Frost", "Garnet", "Hale");

    /** Initial values of one customer; balance and lifetime value in cents. */
    public record Customer(
            String id, String name, String email, String phone, String tier, long balance, long lifetimeValue) {

        /** The {@code POST /records} fields: the scalars, an empty draft and an empty notes log. */
        public Map<String, FieldInit> fields() {
            var fields = new LinkedHashMap<String, FieldInit>();
            fields.put(NAME, FieldInit.scalar(name));
            fields.put(EMAIL, FieldInit.scalar(email));
            fields.put(PHONE, FieldInit.scalar(phone));
            fields.put(TIER, FieldInit.scalar(tier));
            fields.put(BALANCE, FieldInit.scalar(balance));
            fields.put(LIFETIME_VALUE, FieldInit.scalar(lifetimeValue));
            fields.put(LAST_EMAIL_DRAFT, FieldInit.scalar(""));
            fields.put(NOTES, FieldInit.log(List.of()));
            return fields;
        }
    }

    private SeedData() {}

    /** 1-based. */
    public static String recordId(int index) {
        return "cust-" + index;
    }

    public static Customer customer(long seed, int index) {
        var rng = new SplittableRandom(Seeds.of("customer", Long.toString(seed), Integer.toString(index)));
        String first = FIRST.get(rng.nextInt(FIRST.size()));
        String last = LAST.get(rng.nextInt(LAST.size()));
        long balance = rng.nextLong(0, 100_000);
        long lifetimeValue = rng.nextLong(0, 60_000);
        String name = first + " " + last;
        return new Customer(recordId(index), name, slug(name) + "@example.com",
                phone(rng.nextInt(100)), OpsBuilder.tierFor(balance, lifetimeValue), balance, lifetimeValue);
    }

    public static List<Customer> customers(long seed, int records) {
        var customers = new ArrayList<Customer>(records);
        for (int i = 1; i <= records; i++) {
            customers.add(customer(seed, i));
        }
        return customers;
    }

    /** Creates the run's customers on the server (after {@code POST /admin/reset}). */
    public static List<Customer> create(ApiClient client, long seed, int records)
            throws IOException, InterruptedException {
        List<Customer> customers = customers(seed, records);
        for (Customer c : customers) {
            client.create(c.id(), c.fields());
        }
        return customers;
    }

    /** {@code "Ada Archer"} → {@code "ada.archer"}. */
    static String slug(String name) {
        return name.toLowerCase(Locale.ROOT).replaceAll("[^a-z0-9]+", ".").replaceAll("^\\.|\\.$", "");
    }

    static String phone(int lastTwoDigits) {
        return String.format(Locale.ROOT, "+1-555-01%02d", lastTwoDigits);
    }
}
