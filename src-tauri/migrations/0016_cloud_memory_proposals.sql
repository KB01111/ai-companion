CREATE TABLE cloud_memory_imports (
 remote_vector_id TEXT PRIMARY KEY,
 memory_id TEXT REFERENCES memories(id) ON DELETE SET NULL,
 remote_updated_at_ms INTEGER NOT NULL,
 remote_deleted INTEGER NOT NULL CHECK(remote_deleted IN (0,1)),
 suppressed INTEGER NOT NULL DEFAULT 0 CHECK(suppressed IN (0,1)),
 metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json)),
 body_hash TEXT NOT NULL CHECK(length(body_hash)=64)
);
CREATE TABLE cloud_memory_sources (
 memory_id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
 remote_vector_id TEXT NOT NULL REFERENCES cloud_memory_imports(remote_vector_id)
);
CREATE TRIGGER cloud_memory_local_change AFTER UPDATE OF revision,status,body ON memories
WHEN NEW.status IN ('edited','deleted','rejected')
BEGIN
 UPDATE cloud_memory_imports SET suppressed=1 WHERE remote_vector_id IN
 (SELECT remote_vector_id FROM cloud_memory_sources WHERE memory_id=NEW.id);
 UPDATE vector_records SET payload=json_set(payload,'$.deleted',json('true'),'$.text','',
 '$.vector',json((SELECT json_group_array(CASE WHEN CAST(key AS INTEGER)=0 THEN 1.0 ELSE 0.0 END) FROM json_each(payload,'$.vector'))),
 '$.updated_at_ms',max(updated_at_ms+1,NEW.updated_at)),updated_at_ms=max(updated_at_ms+1,NEW.updated_at),dirty=1
 WHERE id IN (SELECT remote_vector_id FROM cloud_memory_sources WHERE memory_id=NEW.id)
 AND json_extract(payload,'$.deleted')=0;
END;
CREATE TRIGGER cloud_memory_local_delete BEFORE DELETE ON memories
BEGIN
 UPDATE cloud_memory_imports SET suppressed=1 WHERE remote_vector_id IN
 (SELECT remote_vector_id FROM cloud_memory_sources WHERE memory_id=OLD.id);
 UPDATE vector_records SET payload=json_set(payload,'$.deleted',json('true'),'$.text','',
 '$.vector',json((SELECT json_group_array(CASE WHEN CAST(key AS INTEGER)=0 THEN 1.0 ELSE 0.0 END) FROM json_each(payload,'$.vector'))),
 '$.updated_at_ms',updated_at_ms+1),updated_at_ms=updated_at_ms+1,dirty=1
 WHERE id IN (SELECT remote_vector_id FROM cloud_memory_sources WHERE memory_id=OLD.id)
 AND json_extract(payload,'$.deleted')=0;
END;
