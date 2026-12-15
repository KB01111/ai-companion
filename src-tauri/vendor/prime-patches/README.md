# Prime source provenance

The embedded source export is Prime Agent 0.10.2 at
`74591cddef28d11249c3171112114fc4755375d7`. `../prime/UPSTREAM.json`
records the original SHA-256 of every exported file. The six Rust crates,
their assets and test fixtures, Python runtime, and bundled skill sources are
retained. The MIT license is `../prime/LICENSE`.

Integration patches live here. Helios adapters belong outside the vendor tree.

- `0001-embedded-workspace.patch` removes the unshipped CLI, daemon, TUI and
  performance workspace members and the unused TUI terminal patch. It retains
  the Rust package metadata, workspace dependency versions and lint settings.
- `0002-embedded-lockfile.patch` removes packages no longer reachable from the
  six embedded crates. All retained upstream versions and checksums are unchanged
  (352 original packages, 288 embedded packages).
- `0003-required-kernel-launcher.patch` adds the mandatory owned process/pipe
  interface and threads it through the complete SessionEngine and provisioner.
  The `embedded-host` build excludes standalone Python/uv bootstrap, ambient shell
  resolution, provider-key forwarding, automatic package provisioning and PID orphan
  cleanup. It makes malformed/oversized framing terminal, bounds retained protocol
  and host-request memory, hard-stops blocked cancellation, and requires a final
  originating-execution host-request authorizer. Restore and restart use the same
  launcher and recheck authority. Standalone process creation remains only in the
  non-embedded build.
- `0004-contained-python-lifecycle.patch` incorporates the separately qualified
  `prime-mxc-lifecycle.patch` and `prime-powershell.patch` from
  `tools/prime-compatibility`: external host-Job lifecycle, native PowerShell
  `-NoLogo -NoProfile -NonInteractive -Mta`, and no persistent contained shells.
  It also carries the originating context-variable execution id on host requests;
  detached requests never acquire an id from whichever cell happens to run later.
  In external lifecycle mode EOF never serializes user state implicitly; only the
  authorized host checkpoint path may do so. Standalone EOF snapshots retain their
  existing default behavior, with a real user-reducer regression for both modes.
- `0005-owned-host-provider.patch` requires one execution-owned host provider for
  embedded main, side-question, compaction, branch-summary, refinement and auxiliary
  calls. Embedded SessionEngine ignores independently supplied stream callbacks;
  auxiliary routing cannot discover Prime auth, endpoint or model settings. The
  host provider's bounded stream is also the auxiliary completion boundary, retaining
  live summary deltas and authoritative terminal messages. Prime provider retries
  are disabled in embedded mode because Helios owns retries and accounting.
  Standalone builds retain their registry/routing/retry defaults.
- `0006-explicit-host-resources.patch` keeps embedded session assembly on explicit
  host context and in-memory settings/auth/model metadata. It disables automatic
  ancestor/project/package/prompt discovery, Prime MCP credential handlers, trace
  uploads, automatic refinement and environment-enabled provider logs. Supplied
  profile/custom prompts supplement the required Prime runtime instructions.
  Embedded sessions retain the Python cell time limit even when daemonless.
  Standalone resource discovery remains unchanged.
- `0007-execution-origin-leases.patch` requires opaque host receipts before
  embedded Python provisioning, queueing and execution. It binds the receipt to
  the exact owned process and protocol execution ID, retires it before completion,
  and carries a typed original lease into host handlers for revalidation after
  approval/waits. Bootstrap, snapshot, restore and namespace inspection request
  separate host policy decisions; `internal` does not grant execution. The full
  SessionEngine Python tool remains wired through the host broker callback.
- `0008-preserve-tool-outcomes.patch` carries a returned failure flag through
  the real agent loop while preserving partial text, images and result details.
  Tool cancellation watchers end with their call and cancel only the private
  call token. Standalone `end_turn` retains compatibility with older frames that
  omit an execution ID; embedded requests always require their original ID.
  Preview updates use a bounded queue and may be dropped while the consumer falls
  behind; the complete authoritative result has its own delivery path.
- `0009-export-host-execution-seam.patch` exposes the required Python execution
  callback and schema through the crate facade in embedded builds. The host
  adapter remains outside the vendor tree.
- `0010-host-context-budget.patch` aligns embedded compaction and summary admission
  with Helios's conservative UTF-8 byte budget, including native provider metadata.
  A small or missing billed count cannot hide the physical retained context. The
  standalone character estimates and compaction behavior remain unchanged.
- `0011-python-host-action-scope.patch` passes the host's per-call cancellation
  intersection into the actual Python body, through provisioning and execution.
  Dropping a host request can stop its own pending/running action without
  cancelling its caller's source token or borrowing a later execution's authority.
- `0012-contained-host-commands.patch` adds typed, per-instance host command,
  executable-probe and Git-evidence seams. Embedded shell gates, package probes
  and workspace Git helpers fail closed without a host runner; standalone callers
  retain their existing implementations. Helios's fresh MXC command adapter and
  its exact approvals, shared action budget, bounded pipe draining and teardown
  remain outside the vendored source. Windows workspace export remains unsupported;
  this patch does not enable autonomous goals or publishing.

- `0013-approved-python-state.patch` adds explicit, single-use host state
  operations with original call cancellation, an absolute deadline, exact
  non-pruning requests and an 8 MiB ceiling. Fresh or stopped provisioners can
  restore once before trusted bootstrap; live or unrelated in-flight startups
  cannot be retargeted. Failure, timeout or abandonment kills only the owned
  manager. Ambient state configuration, timers, teardown snapshots, inspection,
  launch/authorizer requirements and standalone defaults stay unchanged. Host
  approval binding, whole-call serialization, artifact integrity and session
  persistence remain in the separate Helios adapters. Regression tests use
  protocol pipes without an ambient interpreter.

- `0014-owned-kernel-drain.patch` exposes a non-graceful stop and bounded wait
  for the exact owned process control, including its whole-tree and pipe cleanup.
  Helios serializes this with execution for idle release; no Python shutdown
  callbacks or ambient snapshot operations run during the stop.

- `0015-host-media-prompt.patch` adds typed native audio and an embedded literal
  prompt seam that preserves the exact user parts. Host prompts bypass standalone
  command/template parsing and retain matching image routing. An inert user-part
  budget annotation lets compaction count media separately from prose; it grants
  no execution or provider authority. Helios independently validates every actual
  media payload, native-audio route and physical request cost. Standalone prompt
  admission and conservative estimates without annotations retain their defaults.
- `0017-unpublished-crates.patch` marks the six embedded crates `publish = false`.
  They are never published from here, and cargo-deny only accepts path
  dependencies (`allow-wildcard-paths`) between unpublished crates. Metadata only;
  no code, dependency or feature changes.

- `0018-hide-git-context-console.patch` spawns the session git-context probes
  (`rev-parse`, `branch`, `remote`, run at every `AgentStart` and `AgentEnd`) with
  `CREATE_NO_WINDOW`. The desktop host has no console, so each bare `git.exe` spawn
  flashed a console window on every prompt. Windows process flags only.

The production MXC adapter, immutable assets/authority, trusted stdin release gate,
and pinned CPython 3.13.17 Event/IOCP adapter live in
`src-tauri/src/agent/prime`, outside upstream. `prime-runtime-preview` opts the
Helios build into `pa-core/embedded-host`; production defaults stay unchanged.

Reproduce and check the export from a checkout of the exact upstream commit:

```powershell
rtk proxy python scripts/vendor-prime.py --check
rtk proxy cargo +1.95.0 check --manifest-path src-tauri/vendor/prime/Cargo.toml -p pa-core -p pa-agent -p pa-ai --locked --offline -j 1 --target-dir src-tauri/target/prime-compile-check
```

The exporter refuses to overwrite an existing vendor tree. It applies recorded
patches to a temporary pristine export when checking; it does not start Prime or
wire any production runtime. Runtime launcher, authority, provider and persistence
adapters are separate integration work. Bundled skills are source resources, and
are not registered or executed by this export.
