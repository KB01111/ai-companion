# Parallel agent platform: run lanes, branch-per-thread, external harnesses, mission control

Draft plan, 2026-11-24. Status: proposal, not approved. Built from the seven-gap analysis plus four code audits (concurrency, git/review, harness/delegation, context/security/quality). Audit findings were checked against the code; corrections to the original analysis are in section 1.

## Product stance

Agent-first, worktree-second: mission control, diffs, approvals and a terminal. No editor to maintain. Keep the existing contract: **harness owns control flow, Rust owns trust.** Every tool call from any harness passes prepare -> approval -> execute in Rust, and no harness sees a key. Existing constraints from [native-prime-profiles](2026-11-06-native-prime-profiles.md) stay in force: MXC containment, no host-execution fallback, SQLite authoritative, push/publication and apply-to-source always explicit user actions.

## 1. Verified state and corrections

| Gap                 | Verdict                     | What the code actually shows                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ------------------- | --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1 Concurrency       | Confirmed, with corrections | Admission is per conversation and atomic (`agent/runtime/jobs.rs:294-316`, `runtime/mod.rs:1426`). Global caps **do** exist: 16 runs+pending (`mod.rs:1457`), 16 jobs (`jobs.rs:298`), 16 connector sessions, and a per-provider breaker with 60 req/min and 2M tok/min (`providers/guard.rs:45-60`). Missing: any queue (full means reject), CPU/memory/process caps, restart re-queue (in-flight jobs become `Interrupted`, `jobs.rs:223-237`).               |
| 2 Git               | Confirmed, with corrections | No `git2`/`gix`; it shells out to a packaged `git.exe` inside an MXC job (`prime/checkout_prepare.py`). **A base snapshot exists** (sealed baseline with SHA-256 blobs, `checkout_patch.rs:155-188`, plus per-message captures in `checkout_state.rs`). Conflict check is partial (divergence flag, apply-time recheck, no merge). No commit/push/PR/CI, SHA-1 only, no submodules/symlinks, 20k files / 512 MiB / 50 s limits. The patch path is Windows-only. |
| 3 Harness protocol  | Confirmed, stronger         | `AgentHarness`, the Rig loop and `PiDurable` are `#[cfg(test)]` and compiled out of shipping builds. The contract is in-process Rust (`runtime/external.rs`: `start_harness_run`, `harness_turn`, `harness_tool`, `harness_finish`), not IPC. `harness_tool` ignores `_args`. `ToolSpec.name` is `&'static str`, so tools cannot be registered dynamically. `docs/architecture.md` still describes a shipping Pi harness.                                       |
| 4 Review UX         | Confirmed                   | Raw unified diff in a `<pre>` (`CodingWorkspacePanel.tsx:218`); apply takes only checkout id, revision and hash. The colored `DiffView.tsx` is used only for tool-call approvals.                                                                                                                                                                                                                                                                               |
| 5 Tasks/delegation  | Confirmed                   | Children are in-memory only (`prime/children.rs`: max 2 concurrent, depth 2, no durable record except audit row `prime.child_requested`), share the parent's budget, and messaging is one-way child -> parent. Frontend shows a flat "Subagents" list.                                                                                                                                                                                                          |
| 6 Terminal/watchers | Confirmed                   | One-shot MXC runs: 30 s default, 120 s max, 32 KiB output, stdin closed, per-call approval. No PTY crate. Schedules are time-only (`schedules/executor.rs`); no file/PR/CI watcher and no inbox table.                                                                                                                                                                                                                                                          |
| 7 Agent identity    | Partial                     | Profiles are SQLite rows with editable instructions, tools and approval mode, but the ID is a closed enum (`Coding \| Personal`). **AGENTS.md is already read** from the checkout (`checkout_patch.rs:254-260`). CLAUDE.md and `.claude/skills` are not read. The plugin market already accepts both Claude Code and Codex marketplaces, GitHub-only, with hooks/stdio servers reported but never installed.                                                    |
| Context/cost        | Confirmed                   | Byte-estimate request trimming only; compaction is Prime's with no user trigger (`compact_requested` has no caller); no repo map, symbol index, @-mentions; token usage is recorded but there are no cost or token ceilings and no model routing/fallback.                                                                                                                                                                                                      |

## 2. Additional shortcomings found by the audits

Ranked by risk. IDs are referenced in the phases below.

**Reliability (fix first; these affect any parallel design)**

- **X1** One bad schedule row silences all schedules for up to 15 min with no log (`schedules.rs:33-38`, `executor.rs:107,121`).
- **X2** Schedule run stuck in `claimed` after an error blocks all future claims until restart (`executor.rs:74`, `schedules.rs:83`); status errors swallowed with `let _ =` (`executor.rs:28,136`); a missed start leaves no run record or notice.
- **X3** Unsaved answers hold run capacity app-wide with no expiry, so 16 of them block every new run (`runtime/mod.rs:1457`).
- **X4** One damaged `capability_jobs` row can fail `mark_interrupted` and propagate `?` out of setup (`jobs.rs:223-237`, `lib.rs:505`). App may not start.
- **X5** No total deadline for runs (only 120 s idle per chunk, 8 steps) or capability jobs (none).
- **X6** Single DB mutex used synchronously from async code; connector `sessions` mutex held across `connect().await` and a 2 s close, serializing all connectors (`integrations/client.rs:50,96`).
- **X7** Early-cancel queue caps at 64 entries / 60 s, so a Stop can be silently dropped (`runtime/mod.rs:1269`).

**Data safety (coding workspace)**

- **X8** Apply overwrites uncommitted user edits whole-file; there is no 3-way merge and no check of base vs. original HEAD (`checkout_patch.rs:297-303,541-543`).
- **X9** Silent exclusion of `dist`, `target`, `node_modules`, `.venv`, `.next` and any nested `.git` from review and apply (`checkout_patch.rs:33,123,129-136`).
- **X10** Review is all-or-nothing: one binary/non-UTF-8 file, more than 256 files, or more than 2 MiB fails the whole review. File modes are not recorded.
- **X11** Exclusive `share_mode(0)` handles on apply cause "busy" failures with editors/AV; apply-journal blocks at 1024 entries with no archival.
- **X12** `retired` checkout state is never written; superseded checkouts persist (up to ~512 MiB + 2 GiB each) until conversation delete; cleanup is Windows-only; `remove_dir_all(...)?` masks the original error; git stderr is discarded; all errors map to `InvalidInput`.
- **X13** 220-char path cap and no long-path handling (unverified at runtime).

**Security and trust**

- **X14** `FullAccept` mode and task grants skip per-action review for contained tools; only an `approval.acceptedByPolicy` audit row remains.
- **X15** Audit log has no UI, no export, is not tamper-evident, and is deleted with the conversation (`storage/conversations.rs:216`).
- **X16** Prompt injection is labelling only; no detection or tool-call anomaly gating.
- **X17** CLIProxyAPI client key written to a config file (`accounts/mod.rs:484-491`); verify it is not plaintext.
- **X18** Isolation-session sandbox backend has open network (disclosed).

**Operability and maintenance**

- **X19** Logging is stdout-only, with `rmcp`/`reqwest`/`hyper` filtered out (`lib.rs:246-260`); no crash reporting; no log files.
- **X20** `pre-upgrade.sqlite` uses a fixed name, so a later upgrade likely overwrites the earlier backup (unverified).
- **X21** Installers unsigned, updater disabled in CI.
- **X22** Test-only contract tests exercise code the shipped binary does not contain (`tests/harness_runtime.rs`).
- **X23** Monoliths: `runtime/mod.rs` 2,974 lines, `lib.rs` 1,112, `prime/provider.rs` 1,084, `tool-fallback.aui.tsx` 1,328. Mixed state layer (custom Store plus one zustand file).
- **X24** Doc drift: README says 0.2.0 vs `package.json` 0.3.8; `docs/perf-baseline.md` cites a nonexistent `.kilo/plans/`; architecture doc describes Pi; naming split across `ai-companion` / `helios-ai` / `dev.aicompanion.app`.
- **X25** No i18n; only 4 `aria-live` regions for a streaming UI; KaTeX and a 533 kB chunk are eager; no aggregated view of concurrent runs.
- **X26** Windows-only: non-Windows builds cannot run agents.
- **X27** Vendored, patched Prime fork is a maintenance risk (needs the patch ledger the earlier plan called for).

## 3. Key design decisions

**D1. Isolation model for git: keep the private clone as the boundary; do not use `git worktree`.** The earlier plan requires an owned checkout with no hardlinks and no shared Git metadata, so a contained agent cannot reach the user's `.git`. `git worktree` shares the object store and refs, which breaks that. Instead: keep one private clone per thread, give it a **real branch** (`helios/<thread>`) with agent commits, and publish from the **host** side. Credentials stay in Rust (Credential Manager) and the contained git never sees them. Publication is `git bundle`/patch-series fetched into the user's repo or a host-side push, always after explicit user review. Open question Q1 below if you want true worktrees instead.

**D2. Lanes are a scheduler over existing admission, not a rewrite.** Add a `run_lanes` layer that sits in front of `start_run_inner` and `start_capability_job`. A lane = one conversation/thread. The scheduler admits when per-lane and global caps allow, otherwise it **queues** in SQLite.

**D3. External harnesses run as MXC-contained child processes**, speaking NDJSON over stdio. A harness is a versioned, installable artifact with a manifest. Tools it requests go through the existing broker; its own shell/file tools are disabled or mapped onto broker tools. Never embed a CLI inside the app's trust boundary.

**D4. Tasks are rows, not in-memory objects.** Delegation, children, external-harness runs and watcher wake-ups all create `tasks`; mission control is a view over them.

## 4. Phases

Sizes are rough engineering estimates assuming one experienced developer who knows the codebase.

### P-1. Hardening prerequisites (about 1 week; blocks P0)

Fixes X1-X5, X7, X19, X20, X24 (and X22 decision in P2). Each is small and independently shippable.

- Schedules: per-row error isolation, log and mark bad rows `invalid`, release `claimed` on error, write a `missed` run record with reason, surface a toast.
- Startup tolerance: damaged job rows are quarantined, not fatal.
- Unsaved answers expire from the capacity count after a TTL or are counted separately from active runs.
- Job and run total deadlines with configurable defaults.
- Rolling log file with retention; stop filtering network targets at `warn`+; fixed-name backup becomes timestamped.
- Doc drift fixes.
- **Exit:** tests for each failure mode (poisoned schedule row, claimed-stuck, damaged job row, 16 unsaved answers) all pass; app starts with a corrupted job row.

**P-1 status (2026-11-24): implemented, uncommitted, `cargo clippy --lib -D warnings` clean, 732 lib tests pass.**

- Done: X1 (lenient `schedules::list`, test), X2 (post-claim failures set `failedInspect`; status/list/start errors logged), X4 (damaged job rows skipped and logged in `mark_interrupted`/`list`, never swept by retention; tests), X19 (reqwest/hyper/rmcp warnings no longer filtered), X20 (previous `pre-upgrade.sqlite` rotated to `pre-upgrade-<ms>.sqlite`, 3 kept, deleted by reset; tests), X24 (README, perf-baseline, architecture Pi section, data-recovery).
- Audit corrections: **X3 is deliberate** (an existing test, `retained_answer_capacity_refuses_new_runs_without_evicting_answers`, pins that unsaved answers share the 16 cap because they hold bytes in memory), so it was left as is. **X7 was wrong**: the early-cancel buffer already evicts the oldest entry; only a warning log was added.
- Deferred: X5 total deadlines (belong in P0 per-kind lane policy; a blanket timeout would kill long voice/automation jobs), rolling log file (needs a new dependency), X6 and the rest of `docs/architecture.md` still describing Rig as the run loop.
- A providers test (`an_account_proxy_lists_every_vendor_s_models_and_checks_its_client_key`) failed once under full parallel load and passed alone and on re-run; treat as pre-existing flakiness.

### P0. Run lanes (about 2-3 weeks)

**Goal:** several agents run at once, bounded, with a queue that survives restart.

- Migration `0022_run_lanes`: `run_lanes(thread_id, state, priority, created_at)`, `run_queue(id, thread_id, kind, payload_json, state, attempt, lease_until, not_before)`.
- `RunScheduler` (new module under `agent/runtime/`) owning: per-lane admission (keeps the "one operation per conversation" rule inside a lane), **global caps** (concurrent runs, concurrent contained processes, memory soft limit, provider requests via the existing `guard.rs`), fair ordering across lanes, backoff.
- Queue semantics: `Queued -> Admitted -> Running -> Done|Failed|Cancelled|Interrupted`. On restart, `Queued` re-admits; `Running` becomes `Interrupted` as today, with an explicit "resume" action; no automatic effect replay (matches earlier plan).
- Replace "full means reject" at `runtime/mod.rs:1457` and `jobs.rs:298` with enqueue; return queue position to the UI.
- Fix X6 (async-safe DB access in the scheduler path; move connector locks off I/O) and X7 (early-cancel as a durable tombstone).
- Resource accounting for the lane view: per-lane tokens, wall-clock, MXC process count.
- Frontend: lane strip showing every active/queued run and its state. Reuses `conversationRuns` keyed per conversation.
- **Tests:** property/loom-style tests on admission (no double admit, caps never exceeded), restart tests (kill during Queued/Running), cancellation while queued, fairness across 5 lanes.
- **Exit:** 5 conversations run concurrently under caps; killing the app mid-queue restores the queue; Stop works at every state.

**P0.1 status (2026-11-24): scheduler core, durable queue and schedule integration implemented, uncommitted; 756 lib tests pass, clippy clean.**

- `agent/runtime/lanes.rs`: pure `LaneScheduler` (running cap, one item per lane, per-lane order, priority classes, round-robin fairness with bounded history) plus backoff/give-up policy.
- Migration `0022_run_queue.sql` and `storage/run_queue.rs`: dedupe keys, queued cap, restart recovery (running -> interrupted, never replayed), retention pruning; a restored backup clears the queue (consent).
- Scheduled work now goes through the queue: due occurrences enqueue once, the scheduler admits them under a cap of 4 concurrent scheduled starts, busy chats back off (15 s doubling to 15 min, 8 attempts), and a start that never succeeds becomes the existing explicit catch-up with a toast instead of retrying silently forever.
- Not done in P0.1: interactive runs and capability jobs still use the old reject-when-busy admission; queue state is not exposed to the UI (no lane strip yet); per-kind deadlines (X5), resource caps beyond run counts, and the 16-slot runtime cap reservation for interactive work are still open; the drain loop itself is covered by unit tests of its parts, not by an end-to-end test (it needs a live `AppHandle`).

### P1. Branch-per-thread git (about 3-4 weeks; parallel with P2 after P0)

**Goal:** safe parallel writes, commits, base-aware review, and publication, within D1.

- Real branch per thread in the private clone; agent work lands as commits (the existing per-message state captures become commit boundaries).
- Base snapshot: record `base_commit` plus current original HEAD at creation; on review, compute and show **three-way status** (base / thread / original-now). Add a **conflict pre-check** (dry merge in a scratch clone, report conflicting files before apply). Fixes X8 by refusing to overwrite dirty original files without an explicit per-file choice.
- Fix X9, X10, X11, X12, X13: show excluded paths explicitly with a toggle, per-file review failure instead of whole-review failure, record file modes, shared-read handles with retry, write `retired` and run a disk-budget GC, preserve git stderr, typed errors, long-path (`\\?\`) support.
- Publication pipeline (host-side, user-triggered): `commit` (message editor), `push`, `create PR`. Add a minimal GitHub client (OAuth device flow, token in Credential Manager) alongside the origin-locked client in `plugins/fetch.rs`. Link PR to thread; poll check-runs for a CI status chip.
- SHA-256 repos and submodules: out of scope for v1; detect and show a clear unsupported state instead of failing mid-prepare.
- **Tests:** property tests on patch/review round-trip; conflict fixtures (dirty original, diverged HEAD, rename/delete); Windows path-length fixtures; end-to-end commit -> push -> PR against a local bare remote and a mocked GitHub API.
- **Exit:** two threads on the same repo edit overlapping files, each commits, conflict pre-check reports it, and neither can corrupt the original.

### P2. External harness protocol (about 2-3 weeks)

**Goal:** a "personal harness" is a process, not Rust.

- Un-gate and rewrite the contract. Delete or keep behind `#[cfg(test)]` only what tests still need; resolve X22 by moving contract tests to the real adapter.
- Wire protocol (NDJSON over stdio inside MXC; local socket later), version-negotiated:
  - `harness.hello` -> `{protocol, name, version, capabilities, tools, models, permissions}`
  - `run.start` -> `{thread, workspace, branch, budget, resume_token?}`
  - `turn.request` / `turn.delta` / `turn.finish` -> `{status, usage}`
  - `tool.request` -> mediated prepare -> approval -> execute -> `tool.result` (args are **honored**, unlike today's `_args`)
  - `session.resume`, `run.cancel`, deterministic teardown (whole process tree, as Prime's launcher already does).
- Dynamic tool registry (change `ToolSpec.name` from `&'static str`), per-harness tool allowlist, harness manifests stored as installable versioned artifacts.
- Permission bridge: harness-native permission prompts map onto the existing approval card; harnesses cannot self-approve.
- Reference adapters: one built-in (a minimal echo/test harness) and one real (Claude Code or Codex CLI, via a thin adapter that translates its stream into the protocol). Decide in Q2.
- Harness process gets no keys; provider calls proxy through Rust (the "Rust streams deltas" model).
- **Tests:** protocol conformance suite (any adapter must pass), malformed/oversized frame termination, hostile-harness tests (tries unapproved tool, tries env/key read, escapes cwd, ignores cancel).
- **Exit:** the conformance suite passes for two adapters; a hostile harness cannot act without approval.

### P3. Mission control, tasks, review surface (about 3-4 weeks; needs P0, P1)

- Migration for `tasks`, `task_events`, `artifacts` (extend `artifact_versions`), `delegation_briefs`, per-task budgets and parent/child links. Prime children write rows too (today in-memory only), and gain parent<->child messaging and per-child budgets (replacing "share the parent's budget").
- Mission-control view: thread tree, agent roster, lane states, queue, budgets used/remaining, pending approvals.
- Review surface replacing the `<pre>` diff: hunk-level accept/reject, per-file apply, "apply N of M", inline comments (stored on the task, fed back to the agent as a re-run brief), diff-vs-base toggle, check results panel. Selected hunks fold into `review_hash` so approval stays bound to exactly what is applied.
- Accessibility: `aria-live` for run status, keyboard navigation of hunks.
- **Exit:** user can run 3 delegated tasks, review each at hunk level, apply a subset, and re-run one with comments.

### P4. Terminal, watchers, approval inbox (about 3 weeks; needs P0)

- **Interactive PTY** (ConPTY) inside MXC with policy tiers: read-only, workspace-write, networked; each tier an explicit grant. Output ring buffer, resize, detach/reattach, hard timeouts, kill-tree on lane cancel. Agent gets the terminal only through the broker.
- **Watchers:** new `watchers` table and executor reusing the schedule claim pattern. Sources: file events (`notify`), PR/CI status polling, thread completion. Events land in an **inbox** (`inbox_items`); policy decides wake-agent vs. notify-only. Rate-limited with dedup so a flapping CI cannot loop an agent.
- Approval inbox: one place for pending approvals across lanes, with batch approve for identical low-risk actions, and visible `acceptedByPolicy` history (addresses X14).
- Autonomy limits: a watcher-woken run uses fresh authority from current grants, never borrowed (consistent with the earlier plan's "delayed work must not borrow later authority").
- **Exit:** a failing CI check wakes the owning agent exactly once, with its approvals routed to the inbox.

### P5. Personal agent definitions and distribution (about 2-3 weeks)

- Open the profile ID: replace the closed enum with a string ID plus built-in defaults.
- Portable definition file (markdown + frontmatter): prompt, model, tools, permissions, budgets, optional harness. Stored in app data and optionally in a repo (`.helios/agents/`).
- Importers: `AGENTS.md` (already read), `CLAUDE.md`, `.claude/skills`, Claude Code agent files. Imports are **proposals** shown for review; permissions never widen on import.
- Distribute through the existing plugin market (it already ingests Claude Code and Codex formats); version-pin and show a permission diff on update. Hooks and stdio servers stay report-only until separately designed.
- **Exit:** import a Claude Code agent file, see a permission summary, run it with narrower-than-declared authority by default.

### P6. Context and cost (about 2-3 weeks; can start after P0)

- Per-lane token and cost budgets with model price table; hard stop and "ask to continue" at thresholds.
- User-facing compaction control (wire `compact_requested`), context meter in the lane strip.
- Repo map + symbol index (tree-sitter or ctags, local, incremental) and @-mentions for files/symbols/threads, injected as untrusted-labelled context.
- Model routing rules per profile/lane (cheap model for summarization/children, fallback on breaker-open).

### Cross-cutting (spread across phases)

- **Security:** X15 audit viewer/export plus append-only hash chain, retained after conversation delete under a setting; X16 tool-call anomaly gate for untrusted-content-driven calls; X17 verify and fix key storage; X14 make FullAccept scope visible and time-boxed.
- **Release:** X21 provision signing key and enable updater before shipping P0; X27 patch ledger for the Prime fork.
- **Refactor, opportunistic:** split `runtime/mod.rs` as P0 touches admission (scheduler module extraction first), not as a separate project.
- **UX debt:** X25 lazy-load KaTeX/heavy chunks, `aria-live`, start i18n scaffolding only if there is a target locale.
- **Cross-platform (X26):** explicitly out of scope; record as a decision.

## 5. Critical path and sequencing

```
P-1 hardening ──> P0 run lanes ──┬──> P1 git/branches ──┐
                                 ├──> P2 harness proto ─┼──> P3 mission control/review ──> P5 agent defs
                                 ├──> P4 terminal/watchers (needs P1 for PR/CI watchers)
                                 └──> P6 context/cost
```

P1 and P2 are independent after P0 and can run in parallel. P3 needs P0 and P1; P4's PR/CI watchers need P1's GitHub client. Estimated total with two developers about 12-14 weeks; with one, about 5-6 months.

## 6. Risks

- **R1 Contained-process scale:** MXC job creation cost may cap useful parallelism below 16. Measure in P0 before choosing default caps.
- **R2 Git on Windows:** long paths, file locking and AV interference are likely the main source of apply bugs. Budget a test pass on a real machine.
- **R3 Harness security surface:** third-party CLIs are large attack surfaces. Mitigation is the contained process, the broker, and the conformance/hostile test suite; do not ship an adapter without it.
- **R4 Scope creep into an IDE:** hold the line on "no editor"; diff and terminal only.
- **R5 Prime fork drift:** lanes and tasks touch session code that is vendored; keep changes in Helios-owned modules and log every vendor patch.

## 7. Open questions

- **Q1.** Is the earlier "no shared Git metadata" rule firm? If you want true `git worktree` (faster, shares objects), P1 changes significantly and needs a different containment story.
- **Q2.** Which external harness first: Claude Code CLI or Codex CLI?
- **Q3.** GitHub only, or also GitLab/Azure DevOps for PR/CI?
- **Q4.** Target global concurrency default (proposal: 4 running, 16 queued) and whether cost budgets are denominated in tokens only or also USD.
- **Q5.** Do watcher-woken runs need an approval-before-wake setting (always ask, or only for write tiers)?

## 8. Definition of done for the whole program

Five agents run on one repo in parallel, each on its own branch, bounded by caps, with a restart-safe queue; the user reviews hunk by hunk, resolves flagged conflicts, commits and opens a PR; CI results return to the owning thread; a user-authored agent or an external harness can run in the same pipeline; every action passed the approval gate, and the audit log can prove it.
