-- A generic or imported vector is never sufficient authority for memory retrieval.
CREATE TABLE memory_vector_bindings (
 vector_id TEXT PRIMARY KEY REFERENCES vector_records(id) ON DELETE CASCADE,
 memory_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
 memory_revision INTEGER NOT NULL CHECK(memory_revision > 0),
 ever_uploaded INTEGER NOT NULL DEFAULT 0 CHECK(ever_uploaded IN (0,1)),
 UNIQUE(memory_id,memory_revision)
);

CREATE TRIGGER memory_vectors_approved_insert BEFORE INSERT ON memory_vector_bindings
WHEN NOT EXISTS (
 SELECT 1 FROM memories m JOIN vector_records v ON v.id=NEW.vector_id
 WHERE m.id=NEW.memory_id AND m.revision=NEW.memory_revision AND m.status='approved'
 AND json_extract(v.payload,'$.deleted')=0 AND json_extract(v.payload,'$.text')=m.body
 AND (m.profile_id IS NOT NULL OR (m.scope='shared' AND m.kind='shared-preference'))
)
BEGIN SELECT RAISE(ABORT,'Memory vector does not match an approved owned revision'); END;

-- Revocation, projection invalidation and cancellation of queued uploads commit with the edit.
-- A possibly uploaded revision retains a newer tombstone until the existing outbox sends it.
CREATE TRIGGER memory_vectors_revision_changed AFTER UPDATE OF
 revision,status,body,profile_id,project_id,workspace_id,kind ON memories
BEGIN
 DELETE FROM vector_outbox WHERE op='upsert' AND json_extract(payload,'$.id') IN (
  SELECT vector_id FROM memory_vector_bindings WHERE memory_id=NEW.id
 );
 UPDATE vector_records SET
  payload=json_set(payload,'$.deleted',json('true'),'$.text','',
    '$.vector',json((SELECT json_group_array(CASE WHEN CAST(key AS INTEGER)=0 THEN 1.0 ELSE 0.0 END) FROM json_each(payload,'$.vector'))),
    '$.updated_at_ms',max(updated_at_ms+1,NEW.updated_at)),
  updated_at_ms=max(updated_at_ms+1,NEW.updated_at),dirty=1
 WHERE id IN (SELECT vector_id FROM memory_vector_bindings WHERE memory_id=NEW.id)
  AND json_extract(payload,'$.deleted')=0;
 INSERT INTO vector_outbox(op,payload,created_ms,attempts)
 SELECT 'delete',v.payload,NEW.updated_at,0 FROM vector_records v
 JOIN memory_vector_bindings b ON b.vector_id=v.id
 WHERE b.memory_id=NEW.id AND b.ever_uploaded=1
 AND NOT EXISTS(SELECT 1 FROM vector_outbox o WHERE o.op='delete' AND o.payload=v.payload);
END;

CREATE TRIGGER memory_vectors_memory_deleted BEFORE DELETE ON memories
BEGIN
 DELETE FROM vector_outbox WHERE op='upsert' AND json_extract(payload,'$.id') IN (
  SELECT vector_id FROM memory_vector_bindings WHERE memory_id=OLD.id
 );
 UPDATE vector_records SET
  payload=json_set(payload,'$.deleted',json('true'),'$.text','',
    '$.vector',json((SELECT json_group_array(CASE WHEN CAST(key AS INTEGER)=0 THEN 1.0 ELSE 0.0 END) FROM json_each(payload,'$.vector'))),
    '$.updated_at_ms',max(updated_at_ms+1,OLD.updated_at+1)),
  updated_at_ms=max(updated_at_ms+1,OLD.updated_at+1),dirty=1
 WHERE id IN (SELECT vector_id FROM memory_vector_bindings WHERE memory_id=OLD.id)
  AND json_extract(payload,'$.deleted')=0;
 INSERT INTO vector_outbox(op,payload,created_ms,attempts)
 SELECT 'delete',v.payload,OLD.updated_at+1,0 FROM vector_records v
 JOIN memory_vector_bindings b ON b.vector_id=v.id
 WHERE b.memory_id=OLD.id AND b.ever_uploaded=1
 AND NOT EXISTS(SELECT 1 FROM vector_outbox o WHERE o.op='delete' AND o.payload=v.payload);
END;
