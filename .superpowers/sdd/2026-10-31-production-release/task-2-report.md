# Stage 2 report

## Result

Implemented durable run finalization, retained unsaved answers and persistence-only recovery,
fail-closed action auditing, serialized settings writes, shortcut rollback, cancellation expiry,
incomplete status restoration, and protection against superseded runs moving the conversation head.

Commit: the independent stage commit containing this report, subject
`Preserve unsaved answers and fail closed on persistence errors`.
The parent handoff records the final hash.

## Implementation

- Final assistant content, current conversation head/activity/title and run state commit in one
  SQLite transaction. A superseded run saves its own result but cannot reclaim the head or title.
  Ordinary terminal completion and its notification occur only after that transaction commits.
- A failed final save emits terminal `run.unsaved`, retaining the authoritative message, usage,
  status and stop reason in Rust memory. New starts in that conversation are refused until an
  explicit save retry or discard. Retry invokes only the final persistence transaction.
- Narrow list/retry/discard commands have generated bindings and individual Tauri permissions.
  The global recovery panel discovers pending results on mount and while running, survives thread
  navigation, offers Retry save / Copy answer / Discard answer, and preserves failed retries.
  Loading history overlays retained content; resolving the active thread imports committed history
  without resetting the composer. Context7 documentation confirmed the repository import API.
- At most sixteen active or retained results are admitted together. Starts reserve capacity before
  provider execution; retained results are never silently evicted. Deleting conversations with an
  active or unsaved result is refused under the same lifecycle lock.
- Explicit and tray quit share the backend exit guard. It seals starts, cancels active runs, waits
  for their finalization, then refuses exit if any result is unsaved or still running. Updater
  installation uses the same guard; failed installation reopens starts.
- Text checkpoints are throttled to two seconds; tool boundaries checkpoint explicitly. Failures
  stop subsequent dispatch and are surfaced as persistence errors. Native execution intent and
  frontend action intent must be durable before dispatch. Failed post-action recording reports
  that the action may have completed, stops the loop and never retries the action.
- Approval decisions and their audit entry commit together while the approval binding is locked,
  before the waiting tool is awakened. A failed decision save cancels the run with a failure latch;
  even a selective approval-log failure cannot authorize execution.
- A Tokio mutex covers the complete settings read/modify/write/cache update. Frontend settings,
  shortcut and presentation mutations share an ordered queue. Shortcut changes retain the previous
  OS registration until settings save succeeds; failure unregisters the staged shortcut and restores
  the previous published status. Concurrent shortcut changes are serialized.
- Expired or unrelated early cancellations cannot cancel a new run. Length, max-step, filtering,
  cancellation and interruption reasons restore as incomplete, including older incorrectly complete
  database rows.

## RED evidence

- Inherited concurrent-settings test failed because `hide_on_blur` was lost.
- Inherited final-save SQL trigger test failed: terminal event was `run.completed` rather than
  `run.unsaved`, demonstrating a false success after failed finalization.
- Inherited execution-audit trigger test failed because `denied.txt` was created despite a failed
  durable execution intent.
- Frontend mutation serialization test failed because both backend mutations were invoked at once.
- Incomplete-history test failed because a length-limited saved answer restored as complete.
- Recovery component test initially failed to resolve the new component before it was implemented.
- The parent identified the approval wake-before-audit race. A selective trigger rejecting only
  `approval.approved` audit entries reproduced it: `resolve_approval` returned an error but the file
  was nevertheless written. The test passes after moving commit before wakeup.

## GREEN and final verification

All Rust commands ran from this worktree's `src-tauri` with
`CARGO_TARGET_DIR=D:/D-Projekt/KB-LLM/src-tauri/target`; the original checkout supplied only the cache.
All shell commands used the required `rtk` prefix.

- `cargo test -q`: 190 passed, zero failed, two pre-existing ignored. This includes 132 library,
  7 provider, 35 runtime, 13 native sandbox and 3 SQL scanner tests. Binding generation passed.
- Final `cargo test --test runtime -q` after the last cancellation-dispatch guard: all 35 passed.
- `cargo check --features updater`: passed, including the guarded updater installation path.
- `cargo fmt --check`: passed.
- `pnpm test`: 27 suites / 252 tests passed. Recovery tests cover failed retry retention, remount,
  successful reconciliation, explicit discard, copying, and unsaved terminal stream translation.
- `pnpm build`: passed app, worker and E2E typechecks and production build. The final build was
  repeated after the layout-effect lint correction.
- `pnpm lint`: passed after correcting the new ref synchronization to a layout effect.
- `pnpm knip`, `pnpm format:check`, `git diff --check`: passed.
- Restored tracked generated-permission newline churn after verifying no substantive difference;
  the three genuinely new command permission files remain included.

Additional injected SQL coverage verifies final transaction rollback, failed retry retention,
successful persistence-only retry without another provider request, failed settings save retaining
cache/disk consistency, pre-action audit refusal, post-action uncertainty without replay, text
checkpoint failure, checkpoint throttling, superseded-result retry preserving the newer head, and
capacity refusal without silent answer loss.

## Concerns and limits

- Unsaved final results intentionally live in backend memory when SQLite cannot accept writes.
  Explicit quit/update is guarded, but forced process termination or power loss can still lose the
  retained tail; the UI tells the user to keep the app open and offers copying.
- Live provider acceptance, installer acceptance, interactive tray behavior, actual updater
  installation and OS shortcut fault injection were not exercised in this stage. Native sandbox
  integration tests did run. Windows Credential Manager and the slow isolation-session test remain
  the two existing ignored tests.
- One intermediate concurrent frontend/Rust run caused Windows error 1224 while the binding file
  was mapped by frontend tooling. Subsequent binding generation and the full Rust suite passed
  when generation ran before frontend checks. No workaround changed product behavior.
- Vite retains its existing large-chunk warning (main JS approximately 1.42 MB / 421 KB gzip).
  No new dependencies, telemetry, hosted runtime or schema migration were introduced.
- The parent-owned release ledger was preserved. No later release stage was started.

## Independent review fixes

Addressed all three findings from `task-2-review.md` in the follow-up commit with subject
`Retain native tool work through cancellation and close admission races`.

- Native dispatch now creates its activity guard synchronously and records an owned Tokio task
  before returning the receiving future to Rig. Rig owns only a oneshot receiver. Dropping its
  stream can no longer drop native preparation, blocking side effects, result auditing or the
  boundary checkpoint. Finalization cancels additional dispatch/approvals, drains every owned
  task, then reads the durability failure latch and writes the terminal result. A task panic is
  treated as an uncertain action outcome. The active run remains registered throughout draining,
  so quit cannot report drained work while a blocking write still owns an effect.
- Shortcut commit, rollback and equivalent-change detection compare parsed OS shortcut identity.
  Equivalent case, modifier aliases and modifier ordering cannot unregister the active key.
  A registration seam test verifies equivalent changes preserve registration and a distinct
  change releases only the old key.
- Final SQLite persistence and unsaved-result publication now share the lifecycle admission lock.
  A queued follow-up cannot pass admission between a failed transaction and publication of the
  authoritative unsaved result. Superseded-head transaction behavior remains unchanged.

Review-fix RED evidence:

- A deterministic real blocking-worker test paused an approved write, cancelled the run and
  requested quit. Before the fix it failed `cancel must retain ownership of the in-flight side
  effect`: the runtime had already removed the run. The worker is always released even on RED.
- Equivalent `Alt+Space` -> `alt+space` failed the registration seam test: the registration list
  became empty. The GREEN test also covers `Ctrl+Shift+Space` -> `Shift+Control+Space`.
- A DB barrier held finalization's SQLite operation while a follow-up was queued. Before the fix
  it failed `final save and publication must exclude admission while SQLite is blocked`.

Review-fix GREEN verification:

- All three focused regressions passed after their fixes.
- Added a second deterministic cancellation test paused specifically at post-action audit: the
  real side effect completes, SQLite is held, cancellation occurs, then the selective audit
  trigger fails. The runtime retains the pending recording continuation, emits an uncertain
  failure after draining, and never makes another provider request.
- `cargo test -q`: 194 passed, zero failed, two existing ignored (134 library, 7 provider,
  37 runtime, 13 native sandbox and 3 SQL tests). Binding generation passed.
- `cargo check --features updater`, `cargo fmt --check` and `git diff --check`: passed.
- No frontend behavior, dependencies, schema or IPC shape changed in this fix, so the previously
  passing frontend suite/build were not repeated. Native OS/tray/updater acceptance limitations
  remain those listed above. The parent-owned ledger remains untouched.
