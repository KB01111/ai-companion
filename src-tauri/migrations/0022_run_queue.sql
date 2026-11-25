-- Durable work queue. Rows are metadata only; payloads are never copied into error text.
-- Queued work is never replayed automatically: a restart or restore turns `running` rows into `interrupted`.
CREATE TABLE run_queue (
  id TEXT PRIMARY KEY,
  dedupe_key TEXT NOT NULL UNIQUE,
  lane_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  priority INTEGER NOT NULL CHECK(priority BETWEEN 0 AND 9),
  payload_json TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('queued','running','done','failed','cancelled','interrupted')),
  attempts INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  error TEXT
);
CREATE INDEX run_queue_active ON run_queue(state, priority, created_at);
