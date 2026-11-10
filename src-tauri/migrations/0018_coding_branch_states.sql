-- Literal filesystem snapshots are inert host data, never an execution grant.
CREATE TABLE coding_workspace_states (
 workspace_id TEXT NOT NULL REFERENCES coding_workspaces(id) ON DELETE CASCADE,
 history_head TEXT NOT NULL,
 snapshot_id TEXT NOT NULL UNIQUE,
 snapshot_sha256 TEXT NOT NULL CHECK(length(snapshot_sha256)=64),
 snapshot_bytes INTEGER NOT NULL CHECK(snapshot_bytes BETWEEN 1 AND 33554432),
 created_at INTEGER NOT NULL,
 PRIMARY KEY(workspace_id,history_head)
);
CREATE TRIGGER coding_workspace_state_immutable BEFORE UPDATE ON coding_workspace_states
 BEGIN SELECT RAISE(ABORT,'Saved Coding state is immutable.'); END;
-- Older previews did not capture historical files. Preserve them for inspection
-- instead of treating advanced files as a valid earlier branch.
UPDATE coding_workspaces SET status='interrupted',revision=revision+1,
 error_text='This checkout predates filesystem state capture. Inspect retained work and prepare a fresh checkout.'
 WHERE status='ready';
