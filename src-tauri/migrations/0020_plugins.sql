-- Plugin market: installed third-party plugins. Only text (skills, prompt presets) and references to
-- connectors live here; connector configurations stay in mcp_connectors and are managed by
-- the integrations registry. Nothing in these tables is ever executed.
CREATE TABLE plugins (
 id TEXT PRIMARY KEY,
 marketplace_url TEXT NOT NULL,
 marketplace_name TEXT NOT NULL,
 name TEXT NOT NULL,
 version TEXT,
 description TEXT,
 commit_sha TEXT NOT NULL CHECK(length(commit_sha)=40),
 report_hash TEXT NOT NULL,
 report_json TEXT NOT NULL,
 enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
 installed_at INTEGER NOT NULL,
 UNIQUE(marketplace_url,name)
);
CREATE TABLE plugin_skills (
 plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
 name TEXT NOT NULL,
 description TEXT NOT NULL,
 body TEXT NOT NULL,
 PRIMARY KEY(plugin_id,name)
);
CREATE TABLE plugin_presets (
 plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
 name TEXT NOT NULL,
 description TEXT NOT NULL,
 argument_hint TEXT,
 body TEXT NOT NULL,
 PRIMARY KEY(plugin_id,name)
);
CREATE TABLE plugin_connectors (
 plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
 connector_id TEXT NOT NULL,
 PRIMARY KEY(plugin_id,connector_id)
);
