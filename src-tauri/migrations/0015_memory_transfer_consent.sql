ALTER TABLE agent_profiles ADD COLUMN remote_embedding_destination TEXT;
ALTER TABLE agent_profiles ADD COLUMN sync_destination TEXT;

-- Shared preferences also need consent from the profile that initiates the transfer.
CREATE TABLE memory_transfer_grants (
 profile_id TEXT NOT NULL REFERENCES agent_profiles(id),
 memory_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
 memory_revision INTEGER NOT NULL CHECK(memory_revision > 0),
 kind TEXT NOT NULL CHECK(kind IN ('embedding','sync')),
 destination_hash TEXT NOT NULL CHECK(length(destination_hash)=64),
 record_hash TEXT NOT NULL CHECK(length(record_hash)=64),
 review_hash TEXT NOT NULL CHECK(length(review_hash)=64),
 updated_at INTEGER NOT NULL,
 PRIMARY KEY(profile_id,memory_id,kind)
);
CREATE TRIGGER memory_transfer_content_changed AFTER UPDATE OF revision ON memories
WHEN NEW.revision<>OLD.revision
BEGIN
 DELETE FROM memory_transfer_grants WHERE memory_id=NEW.id;
 UPDATE memories SET remote_embedding_eligible=0,sync_eligible=0 WHERE id=NEW.id;
END;
CREATE TRIGGER memory_transfer_sync_revoked AFTER UPDATE OF sync_eligible ON memories
WHEN NEW.sync_eligible=0
BEGIN
 DELETE FROM vector_outbox WHERE op='upsert' AND json_extract(payload,'$.id') IN
 (SELECT vector_id FROM memory_vector_bindings WHERE memory_id=NEW.id);
END;
