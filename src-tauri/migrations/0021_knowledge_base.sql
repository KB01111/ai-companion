-- Documents the user added to the knowledge base. Their passages are generic vector records.
-- Membership here, never a record's own source label, is what makes a passage retrievable:
-- a vector imported from a remote collection cannot promote itself into the knowledge base.
CREATE TABLE knowledge_documents (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    origin TEXT NOT NULL CHECK(origin IN ('file','note')),
    bytes INTEGER NOT NULL CHECK(bytes >= 0),
    created_at INTEGER NOT NULL
);

CREATE TABLE knowledge_chunks (
    vector_id TEXT PRIMARY KEY REFERENCES vector_records(id) ON DELETE CASCADE,
    document_id TEXT NOT NULL REFERENCES knowledge_documents(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal >= 0),
    UNIQUE(document_id, ordinal)
);
