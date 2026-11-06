# Local vector storage

Settings → Data includes a profile-wide saved-note library. Configure an embedding model, save notes explicitly, search them, and add a selected result to the current draft without replacing existing text. Chats, project knowledge, and approved memories are not imported automatically. Embedding requests use the existing provider endpoint and saved key. Connecting Qdrant requires explicit consent to sync all saved notes, including earlier notes.

The backend exposes `vector_configure`, `vector_upsert`, `vector_search`, `vector_delete`, and `vector_sync_status` through generated bindings. Only the local main and companion windows have these permissions. No conversation is automatically embedded or uploaded. No telemetry or model download is included.

Use `vector_configure({ config, remoteApiKey: null })` to initialize an empty library without embedding or uploading a synthetic record. The first upsert can also supply the configuration. Dimension, cosine distance, and embedding provider/model are immutable for that data profile. A local-only store can attach Qdrant later by supplying the same configuration with `remote` filled in; its queued writes are retained. Once attached, the remote collection cannot be replaced. Use a new profile to select a different model or remote collection. Supply precomputed vectors, or omit `vector` to use the configured embedding provider. The existing provider endpoint override and Credential Manager key are reused; an OpenAI-compatible loopback server can serve a local model (save a placeholder provider key if it requires none).

```ts
await commands.vectorUpsert({
  id: crypto.randomUUID(),
  text: "A document to retrieve",
  source: "notes/example.txt",
  vector: null,
  updatedAtMs: null,
  config: {
    dimension: 1536,
    distance: "cosine",
    embedding: { provider: "openai", model: "text-embedding-3-small" },
    remote: {
      endpoint: "https://YOUR-CLUSTER.cloud.qdrant.io:6334",
      collection: "companion_embeddings",
    },
  },
  remoteApiKey: keyFromPasswordField,
});

await commands.vectorSearch({ text: "find the document", vector: null, limit: 10 });
await commands.vectorDelete({ id: documentId, updatedAtMs: null });
await commands.vectorSyncStatus();
```

Subsequent upserts normally pass `config: null` and `remoteApiKey: null`. For a fully local store, use `remote: null`. A Qdrant key supplied later through configuration or an upsert rotates the existing key and clears retry delay. The key goes directly to `SecretStore` under `vector:qdrant:api-key`, never to SQLite, LanceDB, logs, sync state, or responses. Cloud endpoints must be HTTPS origins without credentials, paths, queries, or fragments. Use the gRPC port advertised by Qdrant Cloud, usually 6334.

IDs are canonical UUIDs. Vectors must match the configured dimension and contain finite values with a finite, nonzero Float32 cosine norm. Limits are 1–100 search results, 1 MB of text, and 4 KB of source metadata per record. Omitted write timestamps use the local clock and advance past that record's previous timestamp. Explicit timestamps must be nonnegative, safely representable as JavaScript numbers, and strictly newer to replace an existing local record. When different devices write the same timestamp, Qdrant's first accepted value resolves the tie and backfill converges both devices to it. Sync assumes reasonably synchronized client clocks.

SQLite migration 11 adds `vector_records`, `vector_outbox`, and `vector_sync_state`. A record mutation and its outbox row commit together on a blocking thread. LanceDB's `embeddings` table under the app data directory is a recoverable projection with UUID string IDs, fixed-size Float32 vectors, text, source, and millisecond timestamps. Search uses cosine distance (lower is closer); no index needs training before first use. Failed projection is replayed before the next search. Healthy projections are reused across restarts. Missing caches and restored databases trigger a crash-safe rebuild from SQLite, so backups need only the canonical SQLite records. Migration 12 coalesces the outbox to the newest pending snapshot per record. Replacements get a new queue ID, so acknowledging an older in-flight write cannot delete its replacement. Local-only edits therefore retain one pending snapshot per record rather than its entire history.

The worker checks every two seconds, drains up to 32 ordered rows, and backfills pages of 128 points. It retries failures after 1, 2, 4, … seconds, capped at five minutes, with attempts and retry deadlines persisted across restart. The worker reuses its remote client and validates server version, collection dimension and distance before syncing, caching successful validation for at most 60 seconds. Configuration changes, key rotation and failed syncs invalidate the cached client. Qdrant 1.17 or newer is required: older servers could silently ignore conditional upsert's `update_filter` field. Unrecognized or prerelease versions fail closed. An integer payload index on `updated_at_ms` is created if missing, because [Qdrant Cloud strict mode](https://qdrant.tech/documentation/cloud/configure-cluster/) rejects updates filtered on unindexed fields. Writes wait for completion and atomically reject an older timestamp at the server; server failures leave the row queued. A lost acknowledgement causes an idempotent replay.

Deletes become timestamped tombstones in Qdrant and SQLite, and disappear from LanceDB searches. Retain tombstones while offline peers may return; do not physically delete managed points through another client. All writers to this collection must use this record schema and timestamp protocol. Imports never echo back into the outbox. The scroll cursor commits with the imported page. Full scans restart every minute after completion, which detects updates to existing IDs and avoids losing late-arriving writes behind a timestamp watermark. This favors correctness over cloud read volume; large collections need a server-managed change feed before scaling beyond periodic scans.

Restores pause remote sync and rebuild local search. Resubmit the Qdrant key through Settings or the configuration command to resume intentionally. Reset removes the local vector cache and canonical records; the existing “delete saved API keys” choice also removes the Qdrant credential. Remote collection data is retained. SDK wire logs are filtered alongside existing provider traffic, and sync status contains only fixed, credential-free failure messages.

For native builds, run `./scripts/setup-protoc.ps1` in the same PowerShell session first. The script fetches an exact protobuf compiler package through Cargo; CI uses it for native checks, installers, and signed release preparation. LanceDB is built without hosted adapters, optional inference engines, metrics, or telemetry features. The first native build compiles Lance and DataFusion and can take substantial time; use `-j 2` on machines with limited free memory. CI limits build concurrency and allows extra time for these dependencies.
