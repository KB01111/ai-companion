CREATE TABLE projects (
 id TEXT PRIMARY KEY, title TEXT NOT NULL, instructions TEXT NOT NULL DEFAULT '',
 library_id TEXT NOT NULL UNIQUE REFERENCES conversations(id), updated_at INTEGER NOT NULL
);
CREATE TABLE presets (
 id TEXT PRIMARY KEY, name TEXT NOT NULL, instructions TEXT NOT NULL,
 tools_json TEXT NOT NULL, provider TEXT, model TEXT, knowledge_json TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE chat_context (
 conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
 project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
 preset_id TEXT REFERENCES presets(id) ON DELETE SET NULL, instructions TEXT NOT NULL DEFAULT '', reasoning TEXT
);
CREATE TABLE memories (
 id TEXT PRIMARY KEY, scope TEXT NOT NULL, scope_id TEXT, body TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('proposed','approved','rejected','edited','deleted')),
 source_conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
 source_message_id TEXT, revision INTEGER NOT NULL DEFAULT 1, updated_at INTEGER NOT NULL
);
CREATE TABLE knowledge (
 id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
 asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE, filename TEXT NOT NULL
);
CREATE VIRTUAL TABLE knowledge_fts USING fts5(knowledge_id UNINDEXED, project_id UNINDEXED, source UNINDEXED, passage);
CREATE TABLE branch_summaries (
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 head_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 message_ids_json TEXT NOT NULL, body TEXT NOT NULL,
 PRIMARY KEY(conversation_id,head_id)
);
CREATE TABLE run_context (
 message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 memory_ids_json TEXT NOT NULL, citations_json TEXT NOT NULL, memory_uses_json TEXT NOT NULL DEFAULT '[]'
);
