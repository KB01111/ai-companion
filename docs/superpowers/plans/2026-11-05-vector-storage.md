# Local vectors and Qdrant sync

**Goal:** Implement the requested LanceDB store, credential-backed Qdrant sync, embedding adapter and four typed IPC commands.

**Design:** SQLite owns durable vector records (including deletion tombstones), configuration, and the transactional outbox. LanceDB is a recoverable local search projection. A serialized worker projects pending records, drains the ordered outbox with bounded exponential backoff, and scrolls the remote collection. A cursor is committed only with the imported page; completed scans restart from the beginning so updates to existing point IDs cannot be missed. Timestamp comparisons reject stale writes. Remote deletes are tombstone upserts so offline peers learn them. No telemetry or local model downloads.

**Configuration:** The first upsert provides dimension, cosine distance, and embedding model/provider; subsequent requests must match. Optional Qdrant configuration and credentials are supplied through the same narrow upsert request, with the key sent exclusively to SecretStore. Search accepts text or a precomputed vector. Qdrant endpoints are HTTPS only; test-only constructors accept loopback.

## Work

- [x] Add a v11 migration and regression tests for upgrading v10, transaction rollback, outbox constraints, and capability grants.
- [x] Add LanceDB/Arrow and Qdrant dependencies; verify against the pinned toolchain and license policy.
- [x] Implement validated types, immutable persisted configuration, transactional record/outbox writes, tombstones, projection recovery, and cosine search.
- [x] Reuse the provider client's Rig embedding support, endpoint overrides and SecretStore credentials.
- [x] Implement Qdrant schema checks, conditional timestamp writes, scroll/backfill, persisted retry state, and the cancellable background worker.
- [x] Wire commands, application startup/shutdown, permissions, and generated specta bindings.
- [x] Test real LanceDB persistence/search and mocked Qdrant enqueue/drain/retry/backfill using wiremock gRPC responses; run Rust checks, bindings, frontend type checks and cargo-deny.

## Crash and conflict rules

1. Record mutation and outbox enqueue commit in one SQLite transaction on Db::call.
2. Projection is idempotent; dirty records survive crashes and replay before searches and sync.
3. Outbox acknowledgements remove only the exact sent row. Retries preserve ordering and never hold a SQLite transaction over network I/O.
4. Backfill uses the timestamp guard and persists its cursor transactionally with records; it does not enqueue remote echoes. Qdrant's first accepted value resolves equal-timestamp conflicts. Projection acknowledgements compare the entire payload so an intervening remote tie remains dirty.
5. Collection dimension/distance are verified before any remote mutation. Tombstones retain a nonzero vector for the remote collection, but never enter LanceDB search results.
6. SQLite backup/restore includes canonical vector records. LanceDB is rebuilt from those records on first open, so reset/restore cannot retain a stale search projection.

## Verification

- Rust unit suite: 366 passed, 1 ignored (interactive Windows Credential Manager roundtrip). Includes 25 vector tests, v10-to-v11 migration, capability grants, reset/restore, and binding export.
- Clippy: all targets and all features, warnings denied, passed.
- Generated TypeScript bindings and frontend type checks passed.
- Cargo-deny advisories, bans, licenses, and sources passed. Existing dependency versions were retained; 209 packages were added.
- Notices generated for 1,112 dependencies; notice-cache tests passed (3/3). New upstream license provenance is resolved at the published crate revisions.
- Rust formatting, changed Markdown/JSON/YAML formatting, and diff whitespace checks passed.
- The first native test build took about 76 minutes with two build jobs; CI concurrency and timeouts account for Lance/DataFusion compilation.
- Live Qdrant Cloud, the interactive credential vault, and installer/release qualification were not exercised.

## PR size cleanup

The generated notice bundle is no longer tracked. Builds regenerate the complete file from the unchanged lockfiles and checksum-verified license sources before packaging. CI runs generation/cache validation instead of comparing a generated file to Git; signed release provenance gates remain required.
