-- Canonical records and their outbox entry share one SQLite transaction. LanceDB is a
-- recoverable search projection; tombstones prevent an offline peer resurrecting a delete.
CREATE TABLE vector_records (
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL CHECK(updated_at_ms >= 0),
    dirty INTEGER NOT NULL DEFAULT 1 CHECK(dirty IN (0,1))
);
CREATE INDEX vector_records_dirty ON vector_records(dirty);

CREATE TABLE vector_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    op TEXT NOT NULL CHECK(op IN ('upsert','delete')),
    payload TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts >= 0)
);

CREATE TABLE vector_sync_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
