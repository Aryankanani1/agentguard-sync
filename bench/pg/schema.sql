-- Postgres baseline (DESIGN.md §16.5, T4.1): one counter per record; `version` for the `version` mode.
CREATE TABLE IF NOT EXISTS counters (
    record_id text PRIMARY KEY,
    value bigint NOT NULL,
    version bigint NOT NULL
);
