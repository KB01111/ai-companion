CREATE TABLE artifact_versions (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK(version BETWEEN 1 AND 4294967295),
    title TEXT NOT NULL,
    asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY(conversation_id,id,version)
);
CREATE INDEX artifact_asset ON artifact_versions(asset_id);
-- Backfill in SQLite without materializing historical transcript bodies in the app.
INSERT OR IGNORE INTO artifact_versions(conversation_id,id,version,title,asset_id,created_at)
SELECT m.conversation_id,json_extract(p.value,'$.artifact.id'),json_extract(p.value,'$.artifact.version'),
       json_extract(p.value,'$.artifact.title'),a.id,m.created_at
FROM messages m,json_each(m.content_json) p JOIN assets a
ON a.id=json_extract(p.value,'$.artifact.asset.id') AND a.conversation_id=m.conversation_id
WHERE json_extract(p.value,'$.type')='artifact'
AND json_type(p.value,'$.artifact.id')='text'
AND json_type(p.value,'$.artifact.title')='text'
AND json_extract(p.value,'$.artifact.version') BETWEEN 1 AND 4294967295;
