# Native Prime runtime and Coding/Personal profiles

Approved implementation plan, 2026-11-06. Deliver runtime integration and profiles/memory/migration as two separate PRs. Do not activate Prime before real Windows containment and installed acceptance pass.

User-approved amendment: use native PowerShell for Windows commands, retaining Prime Rust/Python and strict MXC. The real stock Git Bash probe failed in MSYS startup at NtCreateDirectoryObject with access denied. Do not package or require Git Bash; adapt the Windows shell helper and runtime prompts instead.

## Global constraints

- Vendor Prime workspace 0.10.2 at 74591cddef28d11249c3171112114fc4755375d7. Helios owns credentials, permissions, memory, history, UI; Prime owns reasoning, sessions, compaction and children; MXC owns executable containment.
- Preserve local 0.2.3 version changes. Use the existing checkout on codex/native-prime-runtime, not master. Retain Rust 1.95 unless an actual compilation failure proves an upgrade necessary.
- Package dedicated locked CPython (initial candidate 3.13.17), Prime Python dependencies including dill, managed native PowerShell and native Git assets. Build-time preparation only. No ambient runtimes, runtime package installation, host execution fallback, or weakened MXC policies. PowerShell replaces Git Bash under the user-approved amendment above.
- Coding defaults to Full accept inside granted workspace/tools; Personal defaults to Review each action. Also provide Task approval. Applying to the source repository, push/publication, approving memories and grant expansion always require explicit user actions.
- Conversations retain their profile. Profile switching selects/creates another conversation. General chat/companion/voice default to Personal; existing conversations/schedules retain ownership.
- SQLite remains authoritative. Preserve branches, temporary chats, cancellation, unsaved answers, recovery, backups, restore/reset and lifecycle drain.
- Child agents: at most two concurrent, recursion depth two, parent-shared budgets and equal/narrower authority. Lazy kernels, five-minute idle snapshot/release, no shell surviving task/session teardown, no automatic personal check-ins.
- New memories default to local storage with remote embeddings and cloud sync independently off. Never automatically retrieve legacy unassigned data or approve cloud imports.

## Task 1: merged baseline and Windows compatibility gate

Verify current merged master baseline on task branch, regenerate bindings and run relevant existing frontend/native checks. Vendor the reviewed source and separately document patches. Establish a reproducible real MXC probe using packaged runtime assets: required imports, JSONL protocol v3 handshake, variable preserved across two executions, managed PowerShell child execution, whole-tree cancellation, snapshot and restore. Include environment/network/filesystem denial and native job limits before model code. Investigate ctypes/OLE and nested-job failures rather than relaxing containment. Gate failure blocks expansion and activation; record reproducible evidence and exact artifact/source identities.

## Task 2: mandatory contained Prime runtime

Patch a required KernelProcessLauncher/process-control interface below every creation/recovery/prewarm/child path; implement MxcKernelLauncher with persistent stdin/stdout/stderr, bounded draining, startup/exit, interruption, whole-tree termination, restart/restore and explicit allowlisted environment. Assets read-only; private checkout/scratch writable; kernel network denied by default; credentials stay in Rust. Host-owned Windows limits precede model code. Oversized/malformed frames terminate the affected session. Do not merely replace the Python tool. No Prime CLI/daemon/auth/scheduler bypasses. Maintain an upstream patch ledger.

## Task 3: provider, tool, session and subagent integration (PR 1)

Introduce immutable RunContext carrying run/profile/conversation/branch/workspace/cancel/grants/budget. Extract the engine-independent tool broker with explicit call_id, prepared canonical parameters, policy/approval, precondition recheck, execution and audit. Implement recursively canonical JSON hashing despite serde_json preserve_order. Add mandatory final host-request authorization after registrations, bound to the originating execution/run lease; delayed work must not borrow later authority.

Inject Helios provider policy into main/compaction/refinement/auxiliary calls. Preserve endpoint/credential/guard/retry/cancellation/usage behavior. Supply contained gate runner including Git snapshots and executable setup/skill probes. Use the full SessionEngine. Translate events into existing run IDs/sequence/authoritative terminal parts and add scoped task/subagent/memory status. Implement bounded RlmSubagentHost.

Use one Rust dispatcher for all entrypoints. Maintain Prime session/checkpoint registry keyed to conversation branch, profile, workspace and runtime identity; refresh authority/context each turn; no tool replay on branch/recovery. SQLite finalization governs saved completion; surface checkpoint failures and unsaved answers. Temporary sessions have no durable memories/index/journals/snapshots after close. Lifecycle operations revoke/drain. Keep behind internal preview gate and leave production default unchanged. Review/test and create first implementation PR.

## Task 4: profiles, memory boundaries and migration (PR 2)

Persist built-in coding/personal profiles (instructions/tools/memory/approval/optional model), conversation ownership and per-window profile conversation selection. Existing conversation model takes precedence over profile default. Provide selector beside model in both windows and all three approval modes. Task grant expires at termination; Full accept uses existing grants without task prompt; grant changes revoke stale authority. Retain explicit approval for exceptional operations and all memory approval.

Add profile/project/workspace/kind/source/revision/sync eligibility to memory/vector metadata. Filter before nearest-neighbor and revalidate canonical current approved records afterwards. Shared preferences require explicit approval. Separate summaries/caches/snapshots too. Combine bounded literal and optional semantic retrieval, record IDs/revisions used, and index approved revisions only. Editing/forgetting removes stale projections/queued uploads; previously uploaded deletions become tombstones. Independent remote-embedding/sync controls with eligible-record preview, no automatic remote model setup, cloud imports stay proposals. Extend existing context/settings UI with categories/source/edit/forget/relevant memory and runtime/subagent state; preserve Prime runtime contract in prompt composition.

Migrate project/repository chats to Coding and others to Personal. Inherit unambiguous chat/project memory ownership, stage global memories/unscoped vectors for assignment. Explicitly migrate persisted engine settings. Inspect Pi IndexedDB without instantiating its runtime; preserve interrupted history and uncertainty, fresh Prime continuation never replays effects. Preserve backup/reset/restore behavior.

## Task 5: minimal private-checkout coding workflow

Clone selected committed HEAD to an owned private checkout, without hardlinks/shared Git metadata; show base revision and exclusion of uncommitted source changes. Load approved project instructions; permit edits/build/test through configured policy and MXC; display actual results/files/diffs. Apply an exact reviewed patch to original only after current-file/base revalidation; reject conflicts and require refreshed review. Full Git publishing workflow stays outside this milestone.

## Task 6: installed qualification and Prime-only activation

Run meaningful tests for all new trust/lifecycle paths plus existing suites, generated bindings, dependencies/notices and packaging. Required tests: explicit IDs/hash order/replay/revocation/stale requests/all approval modes; cancellation/retries/auxiliary billing/child limits; branch/startup/pipe/output/checkpoint/unsaved/temp/reset/restore; profile leakage/stale memory/queued upload/unapproved import. Test every launch path cannot use raw host fallback.

Installed Windows acceptance without user-installed Python/Git Bash: coding private edit/test/diff and reviewed apply; cancel and verify descendants stop; approve Personal preference/restart/recall and Coding denial; voice/schedules use Prime; failed save surfaces unsaved; integrity/installation/upgrade/cleanup/interruption recovery. Measure startup/idle CPU/kernel memory/battery with graphics and vectors. Only after passing activate Prime, remove selectable Pi/Rig agent loops and fallback routing and unused dependencies; retain unrelated provider libraries as needed. Missing/incompatible assets show setup state. Create second implementation PR. Record unperformed live/installed checks honestly; do not claim activation qualified without evidence.
