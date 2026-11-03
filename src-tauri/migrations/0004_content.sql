CREATE TABLE assets (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    project_id TEXT,
    sha256 TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size > 0 AND size <= 33554432),
    filename TEXT NOT NULL,
    provenance TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX assets_owner ON assets(conversation_id);
CREATE INDEX assets_blob ON assets(sha256);
