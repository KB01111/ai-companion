# Stage 1 report

## Result

Implemented the local interface-action registry, removed CopilotKit and its licensing settings,
removed the unused AG-UI framework client while preserving AG-UI wire events and native streaming,
added MIT licensing and reproducible third-party notices, and eliminated all five production npm
advisories without forced incompatible dependency upgrades.

Commit: the independent stage commit containing this report, subject
`Replace licensed interface framework with local actions and MIT notices`.
The parent handoff records its final Git hash (a commit cannot contain its own hash).

## Implementation

- All five names and return contracts remain: `app_set_theme`, `app_set_window_mode`,
  `app_open_settings`, `app_new_conversation`, `app_rename_conversation`.
- Each registry entry owns its Zod schema and handler. JSON Schema comes from the same schema.
  Strict object validation rejects extra fields, invalid enum values, empty/overlong titles,
  arrays, null and scalar arguments. Unknown names, including inherited object names, are rejected.
- Actions register in the first layout effect. Removed the delayed lazy provider mount.
  Context remains labelled data containing only theme, window mode, title and workspace presence.
- Cancellation is checked before invocation and after completion; pending asynchronous controls
  return a cancellation outcome promptly. Already committed control effects cannot be rolled back.
  Abort listeners are cleaned up and pre-aborted native streams propagate cancellation immediately.
- Removed frontend/Rust license fields and generated bindings. Serde ignores obsolete stored fields
  and old patch fields, and subsequent saves omit them.
- Removed CopilotKit, AG-UI client/core direct dependencies and the unused Observable adapter.
  Production only used `TauriAgent.stream`; AG-UI standard event envelopes and `companion.*`
  payloads remain unchanged. Rust tool validation, approvals, Tauri IPC, SQLite, assistant-ui and
  the existing sandbox behavior remain in place.
- Reused the existing assistant-ui `ShimmerLabel` for the SDK UI's only usage. Removed the Apps SDK
  dependency and dead CSS bridge. This eliminates Lodash/KaTeX transitively instead of overriding
  incompatible dependency versions. Application Zod remains patched 4.6.7; vulnerable Zod 3 is gone.
- Added root MIT LICENSE and JS/Rust MIT metadata. `pnpm notices` creates a sorted, path-independent
  inventory with lockfile hashes, metadata and distributed licence/notice texts. It asserts a
  nonempty, unique inventory and known declared licences.
- Knip now follows CSS imports, recognizing Tailwind and shimmer dependencies without blanket
  ignores. Shell hooks are pinned to LF so Knip does not interpret carriage returns as binary names.
  Prettier accepts platform line endings to avoid mass Windows checkout churn; ignored local
  orchestration files are excluded from formatting.

## RED evidence

- New registry suite against a nonfunctional registry stub: 7 failing behavior assertions,
  covering all action results, handler errors, schemas and context.
- Companion first-mount tests: 4 failures while the old delayed layer remained.
- Rust obsolete-license regression: failed because serialization still contained the old field.
- Pre-aborted stream regression: failed because the interface-action signal was initially live.
- Malformed frontend argument regression: failed because null was coerced to `{}`.
- Pending action cancellation regression: failed with `still pending` after cancellation.
- ToolCard reduced-motion regression: failed before reusing the existing shimmer component.

## GREEN and final verification

- `pnpm test`: 26 suites, 245 tests passed.
- Focused registry suite: 21 tests passed, including all five actions and cancellation.
- `pnpm build`: typechecks app, graphics worker and E2E sources, then builds successfully.
- `pnpm lint`, `pnpm knip`, `pnpm format:check`: passed.
- Rust checks were invoked from this worktree's `src-tauri`, with only the original checkout's
  target directory used as a compilation cache. `cargo fmt --check` passed.
- `cargo test`: 180 passed, 2 pre-existing ignored; settings tests and binding generation passed.
- `cargo deny check`: advisories, bans, licences and sources passed. Existing duplicate-version
  warnings remain informational.
- `pnpm audit --prod`: zero advisories at every severity. Original findings were
  GHSA-r5fr-rjxr-66jc, GHSA-f23m-r3pf-42rh, GHSA-xxjr-mmjv-4gpg,
  GHSA-238p-pmpm-9mq7 and GHSA-mrhx-c7xc-m3w5. No exceptions.
- Two consecutive notice generations were byte-identical: 682 dependency entries.
- `git diff --check` passed; incidental generated-permission line-ending churn was restored.

## Concerns and limits

- Vite retains its existing large-chunk warning (main JS about 1.41 MB / 420 KB gzip). Performance
  qualification belongs to the later release stage.
- Twenty-six upstream packages omit standalone licence texts. Their declared SPDX licences,
  authors where available and source locations are explicitly listed, with omissions marked.
  This includes optional/development crates because the Rust inventory conservatively includes
  every feature. No licence was silently invented and no full unrelated README was copied.
- Production install/build/test coverage does not constitute live provider acceptance, installer
  signing, or release approval. Those remain later stage gates. No telemetry or hosted runtime
  was introduced.
- Dependencies were installed independently in this worktree. Concurrent automatic pnpm installs
  initially left six temporary package directories; those were repaired locally, and subsequent
  installs and all validation completed. No original node_modules was linked or modified.
