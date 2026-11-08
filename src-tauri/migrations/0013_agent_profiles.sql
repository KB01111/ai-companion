-- Agent profiles are independent from the application's filesystem/data profiles.
CREATE TABLE agent_profiles (
 id TEXT PRIMARY KEY CHECK(id IN ('coding','personal')),
 name TEXT NOT NULL,
 instructions TEXT NOT NULL DEFAULT '',
 tools_json TEXT NOT NULL DEFAULT 'null' CHECK(json_valid(tools_json) AND json_type(tools_json) IN ('null','array')),
 approval_mode TEXT NOT NULL CHECK(approval_mode IN ('review-each-action','task-approval','full-accept')),
 provider TEXT, model TEXT,
 remote_embeddings_enabled INTEGER NOT NULL DEFAULT 0 CHECK(remote_embeddings_enabled IN (0,1)),
 sync_enabled INTEGER NOT NULL DEFAULT 0 CHECK(sync_enabled IN (0,1)),
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0), updated_at INTEGER NOT NULL DEFAULT 0,
 CHECK((provider IS NULL AND model IS NULL) OR (provider IS NOT NULL AND model IS NOT NULL))
);
INSERT INTO agent_profiles(id,name,instructions,approval_mode) VALUES
 ('coding','Coding','Help with software projects. Work in the private checkout, make focused changes, and report actual diffs and test results. Follow the host tool grants and approval decisions.','full-accept'),
 ('personal','Personal','Help with planning, writing, learning, and everyday tasks. Keep personal context separate from coding work. Save preferences only through explicit memory review. Follow the host tool grants and approval decisions.','review-each-action');

ALTER TABLE conversations ADD COLUMN profile_id TEXT NOT NULL DEFAULT 'personal' CHECK(profile_id IN ('coding','personal'));
UPDATE conversations SET profile_id='coding' WHERE
 (workspace_path IS NOT NULL AND length(trim(workspace_path)) > 0)
 OR EXISTS(SELECT 1 FROM chat_context WHERE conversation_id=conversations.id AND project_id IS NOT NULL)
 OR EXISTS(SELECT 1 FROM projects WHERE library_id=conversations.id);
CREATE INDEX idx_conversations_profile_updated ON conversations(profile_id,updated_at DESC);

-- Scope remains compatible with legacy records. A NULL owner is visible for
-- assignment but is never sufficient authority for automatic memory retrieval.
ALTER TABLE memories ADD COLUMN profile_id TEXT REFERENCES agent_profiles(id);
ALTER TABLE memories ADD COLUMN project_id TEXT REFERENCES projects(id) ON DELETE SET NULL;
ALTER TABLE memories ADD COLUMN workspace_id TEXT;
ALTER TABLE memories ADD COLUMN kind TEXT NOT NULL DEFAULT 'fact'
 CHECK(kind IN ('fact','preference','project','workflow','shared-preference','legacy'));
ALTER TABLE memories ADD COLUMN source_ids_json TEXT NOT NULL DEFAULT '[]'
 CHECK(json_valid(source_ids_json) AND json_type(source_ids_json)='array');
ALTER TABLE memories ADD COLUMN remote_embedding_eligible INTEGER NOT NULL DEFAULT 0 CHECK(remote_embedding_eligible IN (0,1));
ALTER TABLE memories ADD COLUMN sync_eligible INTEGER NOT NULL DEFAULT 0 CHECK(sync_eligible IN (0,1));
UPDATE memories SET source_ids_json=json_array(source_message_id) WHERE source_message_id IS NOT NULL;
UPDATE memories SET project_id=scope_id WHERE scope='project' AND EXISTS(SELECT 1 FROM projects WHERE id=scope_id);
UPDATE memories SET profile_id=(SELECT profile_id FROM conversations WHERE id=memories.scope_id)
 WHERE scope='chat' AND EXISTS(SELECT 1 FROM conversations WHERE id=memories.scope_id)
 AND (source_conversation_id IS NULL OR
      (SELECT profile_id FROM conversations WHERE id=source_conversation_id)=
      (SELECT profile_id FROM conversations WHERE id=memories.scope_id));
UPDATE memories SET profile_id='coding' WHERE scope='project' AND project_id IS NOT NULL
 AND (source_conversation_id IS NULL OR
      (SELECT profile_id FROM conversations WHERE id=source_conversation_id)='coding');
UPDATE memories SET kind='legacy' WHERE profile_id IS NULL;
CREATE INDEX idx_memories_profile_scope ON memories(profile_id,status,scope,scope_id,updated_at DESC);

ALTER TABLE branch_summaries ADD COLUMN profile_id TEXT NOT NULL DEFAULT 'personal' CHECK(profile_id IN ('coding','personal'));
UPDATE branch_summaries SET profile_id=(SELECT profile_id FROM conversations WHERE id=conversation_id);

-- Retain the saved choice explicitly while Prime remains gated. Activation will
-- apply this transition; migration never starts or imports the old harness.
CREATE TABLE engine_preference_migrations (
 preference_key TEXT PRIMARY KEY, legacy_engine TEXT NOT NULL,
 target_engine TEXT NOT NULL CHECK(target_engine='prime'),
 state TEXT NOT NULL CHECK(state IN ('pending','applied')),
 source_updated_at INTEGER NOT NULL, applied_at INTEGER
);
INSERT INTO engine_preference_migrations(preference_key,legacy_engine,target_engine,state,source_updated_at)
 SELECT 'appSettings.agentHarness',json_extract(value_json,'$.agentHarness'),'prime','pending',updated_at
 FROM settings WHERE key='appSettings' AND json_valid(value_json)
 AND json_type(value_json,'$.agentHarness')='text';

-- A selector changes conversations; it must not retarget a saved conversation.
CREATE TRIGGER conversation_profile_immutable BEFORE UPDATE OF profile_id ON conversations
 WHEN OLD.profile_id != NEW.profile_id
 BEGIN SELECT RAISE(ABORT,'A conversation retains its profile; select or create another conversation.'); END;
CREATE TRIGGER builtin_agent_profile_delete BEFORE DELETE ON agent_profiles
 BEGIN SELECT RAISE(ABORT,'Built-in agent profiles cannot be deleted.'); END;
CREATE TRIGGER builtin_agent_profile_identity BEFORE UPDATE OF id ON agent_profiles
 WHEN OLD.id != NEW.id
 BEGIN SELECT RAISE(ABORT,'Built-in agent profile identities cannot change.'); END;
