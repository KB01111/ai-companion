ALTER TABLE conversations ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
CREATE INDEX messages_parent ON messages(conversation_id, parent_id);
CREATE INDEX conversations_navigation ON conversations(archived, pinned DESC, updated_at DESC, id);
