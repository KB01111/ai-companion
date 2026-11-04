CREATE TABLE mcp_connectors (id TEXT PRIMARY KEY, config_json TEXT NOT NULL);
CREATE TABLE local_schedules (id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE, config_json TEXT NOT NULL);
CREATE TABLE schedule_runs (id TEXT PRIMARY KEY, schedule_id TEXT NOT NULL REFERENCES local_schedules(id) ON DELETE CASCADE, conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE, due_at INTEGER NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL, job_id TEXT, UNIQUE(schedule_id,due_at));
