-- Clean legacy rows that lacked foreign keys. Conversation data has no automatic expiry.
DELETE FROM messages WHERE conversation_id NOT IN (SELECT id FROM conversations);
DELETE FROM runs WHERE conversation_id NOT IN (SELECT id FROM conversations);
DELETE FROM audit_log WHERE run_id IS NOT NULL AND run_id NOT IN (SELECT id FROM runs);
DELETE FROM approvals WHERE conversation_id NOT IN (SELECT id FROM conversations) OR run_id NOT IN (SELECT id FROM runs);
DELETE FROM tool_executions WHERE conversation_id NOT IN (SELECT id FROM conversations) OR run_id NOT IN (SELECT id FROM runs);
CREATE INDEX idx_conversations_cursor ON conversations(archived, updated_at DESC, id ASC);
