-- Initial schema. Streaming deltas are never persisted: assistant messages are stored as
-- structured content parts and checkpointed at meaningful boundaries (tool results, completion).

CREATE TABLE conversations (
    id                  TEXT PRIMARY KEY NOT NULL,
    title               TEXT NOT NULL DEFAULT 'New chat',
    title_is_custom     INTEGER NOT NULL DEFAULT 0,
    provider            TEXT,
    model               TEXT,
    model_settings_json TEXT NOT NULL DEFAULT '{}',
    workspace_path      TEXT,
    head_message_id     TEXT,
    archived            INTEGER NOT NULL DEFAULT 0,
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL
);
CREATE INDEX idx_conversations_updated ON conversations (archived, updated_at DESC);

CREATE TABLE messages (
    id              TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    parent_id       TEXT,
    role            TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system')),
    content_json    TEXT NOT NULL DEFAULT '[]',
    search_text     TEXT NOT NULL DEFAULT '',
    status          TEXT NOT NULL DEFAULT 'complete'
                    CHECK (status IN ('running', 'complete', 'incomplete', 'error')),
    stop_reason     TEXT,
    provider        TEXT,
    model           TEXT,
    usage_json      TEXT,
    error_text      TEXT,
    created_at      INTEGER NOT NULL
);
CREATE INDEX idx_messages_conversation ON messages (conversation_id, created_at);
CREATE INDEX idx_messages_parent ON messages (parent_id);

CREATE TABLE settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE model_cache (
    provider   TEXT PRIMARY KEY NOT NULL,
    fetched_at INTEGER NOT NULL,
    models_json TEXT NOT NULL
);

-- Recoverable task state: a run left in 'running' at startup was interrupted by a crash or quit.
CREATE TABLE runs (
    id                   TEXT PRIMARY KEY NOT NULL,
    conversation_id      TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    assistant_message_id TEXT NOT NULL,
    provider             TEXT NOT NULL,
    model                TEXT NOT NULL,
    status               TEXT NOT NULL
                         CHECK (status IN ('running', 'completed', 'cancelled', 'failed', 'interrupted')),
    error_text           TEXT,
    started_at           INTEGER NOT NULL,
    finished_at          INTEGER
);
CREATE INDEX idx_runs_status ON runs (status);

CREATE TABLE tool_executions (
    id              TEXT PRIMARY KEY NOT NULL,
    run_id          TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    tool_call_id    TEXT NOT NULL,
    tool_name       TEXT NOT NULL,
    args_summary    TEXT NOT NULL,
    status          TEXT NOT NULL,
    error_text      TEXT,
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER
);
CREATE INDEX idx_tool_executions_run ON tool_executions (run_id);

CREATE TABLE approvals (
    id              TEXT PRIMARY KEY NOT NULL,
    run_id          TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    tool_call_id    TEXT NOT NULL,
    tool_name       TEXT NOT NULL,
    params_hash     TEXT NOT NULL,
    summary         TEXT NOT NULL,
    state           TEXT NOT NULL
                    CHECK (state IN ('pending', 'approved', 'rejected', 'expired', 'consumed', 'cancelled')),
    requested_at    INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL,
    decided_at      INTEGER
);
CREATE INDEX idx_approvals_run ON approvals (run_id);

-- Audit trail. Never contains secrets or file contents: only identifiers, paths and hashes.
CREATE TABLE audit_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    at          INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    run_id      TEXT,
    subject     TEXT,
    detail_json TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX idx_audit_at ON audit_log (at);
