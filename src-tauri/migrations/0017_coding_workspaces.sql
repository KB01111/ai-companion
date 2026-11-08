-- Paths for private content are derived from host-generated UUIDs beneath the
-- application data directory. The source repository is never a model write grant.
CREATE TABLE coding_workspaces (
 id TEXT PRIMARY KEY,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 profile_id TEXT NOT NULL DEFAULT 'coding' CHECK(profile_id='coding'),
 branch_id TEXT NOT NULL,
 anchor_head TEXT NOT NULL,
 current_head TEXT NOT NULL,
 original_path TEXT NOT NULL,
 profile_revision INTEGER NOT NULL CHECK(profile_revision>0),
 runtime_identity TEXT NOT NULL,
 base_revision TEXT,
 baseline_hash TEXT,
 file_count INTEGER NOT NULL DEFAULT 0 CHECK(file_count BETWEEN 0 AND 20000),
 status TEXT NOT NULL CHECK(status IN ('preparing','ready','interrupted','applying','reconciliation','retired')),
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>0),
 error_text TEXT,
 updated_at INTEGER NOT NULL,
 CHECK(status NOT IN ('ready','applying') OR (base_revision IS NOT NULL AND baseline_hash IS NOT NULL))
);
CREATE UNIQUE INDEX coding_workspace_current ON coding_workspaces(conversation_id,current_head,original_path)
 WHERE status IN ('preparing','ready','applying','reconciliation');
CREATE INDEX coding_workspace_owner ON coding_workspaces(conversation_id,updated_at DESC);
CREATE TRIGGER coding_workspace_identity BEFORE UPDATE OF id,conversation_id,profile_id,branch_id,anchor_head,original_path,runtime_identity ON coding_workspaces
 BEGIN SELECT RAISE(ABORT,'Coding checkout ownership is immutable.'); END;

-- A save retry advances this association only; it never replays filesystem work.
CREATE TABLE coding_workspace_runs (
 run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
 workspace_id TEXT NOT NULL REFERENCES coding_workspaces(id) ON DELETE CASCADE,
 workspace_revision INTEGER NOT NULL CHECK(workspace_revision>0),
 previous_head TEXT NOT NULL,
 status TEXT NOT NULL DEFAULT 'running' CHECK(status IN ('running','saved','interrupted'))
);
