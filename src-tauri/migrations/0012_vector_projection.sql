-- Keep only the latest unsent revision per UUID. Replacing a row allocates a new id,
-- so an acknowledgement for an in-flight older revision cannot delete its replacement.
ALTER TABLE vector_outbox ADD COLUMN record_id TEXT;
UPDATE vector_outbox SET record_id=json_extract(payload,'$.id');
DELETE FROM vector_outbox WHERE id NOT IN (SELECT max(id) FROM vector_outbox GROUP BY record_id);
CREATE UNIQUE INDEX vector_outbox_record ON vector_outbox(record_id);
INSERT INTO vector_sync_state(key,value) VALUES('projection_rebuild','1')
ON CONFLICT(key) DO UPDATE SET value='1';
