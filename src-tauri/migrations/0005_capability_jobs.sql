CREATE TABLE capability_jobs (
    id TEXT PRIMARY KEY,
    conversation_id TEXT REFERENCES conversations(id) ON DELETE CASCADE,
    state_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX capability_jobs_updated ON capability_jobs(updated_at DESC);
