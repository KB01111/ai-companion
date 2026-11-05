CREATE TABLE asset_context (
  asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
  observation TEXT NOT NULL
);
