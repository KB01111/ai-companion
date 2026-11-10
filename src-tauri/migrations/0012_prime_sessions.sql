-- Checkpoints supplement saved history. They never make an unsaved answer reusable.
CREATE TABLE prime_runtime_sessions (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    prime_session_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    branch_id TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    runtime_id TEXT NOT NULL,
    history_tip_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    workspace_revision TEXT,
    state TEXT NOT NULL CHECK(state IN ('active','ready','invalid')),
    snapshot_id TEXT,
    snapshot_sha256 TEXT,
    snapshot_bytes INTEGER,
    revision INTEGER NOT NULL CHECK(revision > 0),
    error_text TEXT,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((snapshot_id IS NULL AND snapshot_sha256 IS NULL AND snapshot_bytes IS NULL)
        OR (snapshot_id IS NOT NULL AND length(snapshot_id) = 36
            AND snapshot_id NOT GLOB '*[^0-9a-f-]*'
            AND substr(snapshot_id,9,1) = '-' AND substr(snapshot_id,14,1) = '-'
            AND substr(snapshot_id,19,1) = '-' AND substr(snapshot_id,24,1) = '-'
            AND snapshot_sha256 IS NOT NULL AND length(snapshot_sha256) = 64
            AND snapshot_sha256 NOT GLOB '*[^0-9a-f]*'
            AND snapshot_bytes IS NOT NULL AND snapshot_bytes > 0)),
    CHECK(state <> 'ready' OR snapshot_id IS NOT NULL)
);
CREATE INDEX idx_prime_sessions_scope ON prime_runtime_sessions
    (conversation_id,branch_id,profile_id,workspace_id,runtime_id,history_tip_id,state);

CREATE TRIGGER prime_sessions_owner_insert BEFORE INSERT ON prime_runtime_sessions
WHEN NOT EXISTS (
    SELECT 1 FROM runs r JOIN messages m ON m.id = r.assistant_message_id
    WHERE r.id = NEW.run_id AND r.status = 'running' AND r.conversation_id = NEW.conversation_id
      AND m.id = NEW.history_tip_id AND m.conversation_id = NEW.conversation_id AND m.role = 'assistant'
)
BEGIN SELECT RAISE(ABORT, 'Prime session does not own its saved history'); END;

CREATE TRIGGER prime_sessions_identity_update BEFORE UPDATE ON prime_runtime_sessions
WHEN NEW.run_id <> OLD.run_id OR NEW.prime_session_id <> OLD.prime_session_id
  OR NEW.conversation_id <> OLD.conversation_id OR NEW.branch_id <> OLD.branch_id
  OR NEW.profile_id <> OLD.profile_id OR NEW.workspace_id <> OLD.workspace_id
  OR NEW.runtime_id <> OLD.runtime_id OR NEW.history_tip_id <> OLD.history_tip_id
  OR (OLD.state = 'invalid' AND NEW.state <> 'invalid')
  OR (OLD.state = 'ready' AND NEW.state <> 'invalid')
BEGIN SELECT RAISE(ABORT, 'Prime session identity is immutable'); END;

CREATE TRIGGER prime_sessions_ready_insert BEFORE INSERT ON prime_runtime_sessions
WHEN NEW.state = 'ready'
BEGIN SELECT RAISE(ABORT, 'Prime session must begin active'); END;

CREATE TRIGGER prime_sessions_ready_update BEFORE UPDATE ON prime_runtime_sessions
WHEN NEW.state = 'ready' AND NOT EXISTS (
    SELECT 1 FROM runs r JOIN messages m ON m.id = r.assistant_message_id
    WHERE r.id = NEW.run_id AND r.status = 'completed' AND m.status = 'complete'
      AND r.conversation_id = NEW.conversation_id AND m.conversation_id = NEW.conversation_id
      AND m.id = NEW.history_tip_id AND m.role = 'assistant'
)
BEGIN SELECT RAISE(ABORT, 'Prime checkpoint precedes authoritative history'); END;

-- Editing saved history or revising a completed run revokes its projection immediately.
CREATE TRIGGER prime_sessions_history_changed AFTER UPDATE OF
    content_json,role,status,parent_id,conversation_id ON messages
BEGIN
    UPDATE prime_runtime_sessions SET state = 'invalid', revision = revision + 1,
        error_text = 'Saved history changed', updated_at_ms = NEW.created_at
    WHERE (state = 'ready' OR (state = 'active' AND (
        history_tip_id <> NEW.id OR OLD.status <> 'running'
        OR NEW.parent_id IS NOT OLD.parent_id OR NEW.role <> OLD.role
        OR NEW.conversation_id <> OLD.conversation_id
    ))) AND history_tip_id IN (
        WITH RECURSIVE affected(id) AS (
            SELECT NEW.id UNION SELECT m.id FROM messages m JOIN affected a ON m.parent_id = a.id
        ) SELECT id FROM affected
    );
END;
CREATE TRIGGER prime_sessions_history_deleted AFTER DELETE ON messages
BEGIN
    UPDATE prime_runtime_sessions SET state = 'invalid', revision = revision + 1,
        error_text = 'Saved history deleted', updated_at_ms = OLD.created_at
    WHERE state <> 'invalid' AND history_tip_id IN (
        WITH RECURSIVE affected(id) AS (
            SELECT OLD.id UNION SELECT m.id FROM messages m JOIN affected a ON m.parent_id = a.id
        ) SELECT id FROM affected
    );
END;
CREATE TRIGGER prime_sessions_run_changed AFTER UPDATE OF status,assistant_message_id,conversation_id ON runs
WHEN NEW.status <> 'completed' OR NEW.assistant_message_id <> OLD.assistant_message_id
  OR NEW.conversation_id <> OLD.conversation_id
BEGIN
    UPDATE prime_runtime_sessions SET state = 'invalid', revision = revision + 1,
        error_text = 'Saved run changed', updated_at_ms = COALESCE(NEW.finished_at, NEW.started_at)
    WHERE run_id = NEW.id AND state <> 'invalid';
END;
