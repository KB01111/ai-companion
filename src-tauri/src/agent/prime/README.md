# Contained Prime adapter

`prime-runtime` selects the vendored `pa-core/embedded-host` build and is enabled
by default on the primary candidate. One Rust dispatcher handles chat, companion,
voice, configured schedules and subagents. Normal Tauri commands prepare the
locked assets at build time; missing or changed installed assets fail closed.
No Python/uv provisioning,
ambient interpreter/shell discovery, automatic package-source resolution,
provider-key forwarding, or PID-based orphan cleanup is compiled into the kernel
startup path of this feature.

The host packaging resolver supplies a package directory and trusted **compiled**
manifest bytes to `VerifiedPrimeAssets::verify`. The manifest is
`{id, primeRevision, pythonVersion, files: {relative: {sha256, size}}}`. All files,
sizes, hashes, ancestors and aliases are checked; extra files fail closed. Handles
deny write/delete sharing until process/pipe drain completes. The host bootstrap
and pinned IOCP adapter additionally match their Rust `include_bytes!` resources.
No installed receipt, prompt text or environment value defines trusted hashes or
filesystem authority. Missing or incompatible assets produce a setup error;
nothing is installed at runtime.

Immutable runtime root/descendant/file leases deny write/delete sharing. Directory
ancestors outside that runtime root and private writable directory leases allow
write sharing so unrelated sibling updates and atomic checkpoint/patch replacement
work on Windows, while delete sharing remains denied to pin directory identity.
Reparse and opened-object checks apply to both. External lifecycle mode also
suppresses the Python runtime's implicit EOF serialization; the host owns the
authorized checkpoint boundary.

The host broker obeys these calling rules:

- Resolve one immutable `PrimeRunContext` from host run/profile/conversation,
  branch/workspace, grant revision, budget identity and cancellation authority.
  Supply host-created private session scratch and optional private checkout.
  Supply the original repository only as a deny boundary; this arbitrary Python
  kernel never gets its original filesystem metadata or contents.
- A context, launcher, manager and process lease belong to one run. Never replace
  their run token or grant revision with a later turn's authority. A child gets a
  distinct host-resolved context with equal or narrower authority. Every child
  SessionEngine must supply the launcher and final authorizer; omitted wiring
  fails before startup or prewarm.
- Register all host handlers, then supply the required
  `KernelHostRequestAuthorizer`. It receives the exact owned process generation
  and nonce, request id, and explicit Python-originating execution id. Unknown or
  stale origins must fail. There is no fallback to the current active cell's id.
  A late reply also keeps the original generation's stdin; it cannot write into a
  restarted kernel. Handler closures must use the same immutable host lease.
- Checkpoint while that run's authority is still valid. Then revoke and await
  `revoke_and_drain` at run termination, cancellation, profile/branch/grant changes,
  application reset/restore/close, and temporary-session cleanup. Revocation
  immediately kills the owned Job, including Python background threads and all
  nested Jobs; it never runs new user serialization. State capture and restoration
  are explicitly included in a newly approved Python operation, since either may
  execute user reducers. Final shutdown runs no user callbacks. Idle release uses
  the last approved capture, hard-stops and drains the exact manager, and requires
  a fresh approved call before restoration. An idle timeout is an upper bound, never an
  extension of an expired run or task approval.
- Restore only in a newly authorized scope. `dill` serialization/restoration
  executes user code; manager requests recheck the immutable lease immediately
  before their write. A new run uses a fresh process and may restore an eligible
  saved checkpoint after authorization. Malformed/oversized framing invalidates
  the affected manager and never automatically replays restore/bootstrap.

The production entry point blocks on a host-owned stdin byte before importing
the kernel. The host releases it only after attaching a noninherited Job with
2 GiB process/job memory, eight processes, kill-on-close and no breakaway. MXC
denies UI/Win32k, capabilities, learning mode, egress, ingress and host loopback.
Runtime files are exact read-only grants with directory enumeration; only the
private checkout/session scratch are writable. The environment is an explicit
allowlist, including the managed native PowerShell and local-only Git paths.

`checkout::prepare` is a separate fixed host operation. Its temporary context can
read only a selected standalone repository's `.git` directory, cannot spawn agent
sessions, and is revoked and fully drained before returning the private checkout.
The ordinary model context never inherits that read grant. Preparation copies
objects and refs with ordinary byte copies, loads no source Git configuration or
hooks, rejects shared object stores, and materializes committed HEAD with the
packaged native Git inside the same offline, bounded MXC launcher. It never reads
uncommitted source working files. Copied objects/refs exist only in disposable
preparation scratch: the returned repository imports a strict pack of objects
reachable from selected HEAD, with detached HEAD and empty refs, so staged,
stashed and unreachable source data is excluded too. Source reads use exact
host-inventoried file grants and directory enumeration; source configuration,
hooks and working files are never granted. On Windows, path-based stat may omit
link counts inside MXC, so the wrapper requires full opened-handle metadata and
still rejects unknown counts and real hardlinks. The initial preparation supports SHA-1 repositories with
ordinary tracked files; linked Git directories, symlinks, submodules, Windows path
collisions and oversized repositories fail with a setup error. Context's Coding
workspace panel prepares this checkout, displays its base, and exposes review and
explicit application of the exact patch. Work starts only after preparation.

The managed Git environment points global configuration at a dedicated immutable
comment-only packaged file. It never uses `NUL`, an ambient user configuration or
a model-writable scratch file as Git configuration. The resource is checked both
against the compiled manifest and the compiled bytes.

Preparation seals a host baseline outside the future kernel's writable checkout.
Patch review compares ordinary file bytes against that sealed manifest, ignores
the checkout's `.git`, and binds current original bytes, proposed bytes, owner and
base revision into its canonical hash. Untracked common build/cache directories
are omitted; tracked files in those directories are retained. Initial review is
bounded and supports ordinary UTF-8 edits, additions and deletions. Original files
that differ from committed HEAD are identified and their actual bytes appear in
the diff. Applying is an explicit host-only action, with exclusive existing-file
handles, pinned parent identities and rechecks before writes. A host-owned journal
precedes mutation; errors attempt rollback, and incomplete journals block further
application pending reconciliation. SQLite owns checkout/run/head associations.
Replacing work retains the previous checkout for inspection. Historical branch
continuation creates an independent checkout from its sealed host filesystem
state; it never changes later files or replays old tool effects. The initial
review supports UTF-8 text, not binary patches or Git publication.

The adapter in `agent/runtime/prime` constructs one owned engine for roots and
bounded children. Every tool carries an explicit call ID into the common broker;
approval hashes use recursive canonical JSON independently of Prime's ordered
JSON feature. Review each action, one-run task grants and Full accept all retain
the explicit host action for source-repository patch application. Profile/project
instructions and memories are prompt data and cannot grant execution authority.

The provider adapter uses Helios credentials and endpoints and shares cancellation,
retry and usage budgets across reasoning, compaction, refinement and children.
Checkpoint identity includes the exact resolved endpoint and a random credential
generation. Credentials and credential hashes never enter the checkpoint registry.
Native audio requires Helios's declaration for that exact route; byte-validated
media hints only guide Prime's planning. Physical requests independently remeasure
all media, and planning annotations never leave Helios as provider content.

SQLite remains authoritative for visible history and checkpoint eligibility. A
failed answer save produces the existing unsaved-answer state. A failed checkpoint
invalidates runtime state while retaining the saved answer. Profile ownership,
workspace, branch, runtime identity and approved memory revisions are rechecked
before reuse. Temporary chats keep no durable namespace or memory state. Legacy
Pi records can be inspected through a bounded read-only IndexedDB reader without
loading its harness or replaying actions.

Streams use bounded 64 KiB bridges, a 256 KiB protocol frame cap, retained stream
caps, and a 512 KiB aggregate retained display budget. At most four host requests
and 512 KiB of admitted host payloads may be pending. JSON serialization itself
has a bounded writer. Stream output keeps draining after retention caps.
Cancellation first requests protocol interruption; a synchronous blocked Python
cell is hard-stopped with the entire Job after the grace window. Pipe cancellation
and host drain have explicit bounds.

Job accounting alone is not a process completion barrier. The host retains bounded
process handles validated against the exact Job and process creation identity,
including a snapshot before every termination request. Before that final snapshot,
it queries current extended Job limits and tightens only `ActiveProcessLimit` to
one: existing processes remain, while a new association from a live parent would
exceed the limit and is rejected before running. Memory, kill-on-close and
no-breakaway settings stay intact. Drain waits for those
handles, the root, zero active Job members and pipe completion. Already signaled
historical handles are released; historical `TotalProcesses` never blocks cleanup.
At most 256 pending process handles and 64 process completion records are retained.
Completion records survive controller release and earlier revocation, without an
Arc cycle, until successful cleanup is acknowledged. An uncertain cleanup returns
an error within the host bound and retains unresolved ownership/asset leases.

`prime-runtime-mxc-tests` is a qualification-only test feature. It embeds the
checked-in package manifest at compile time and validates the test-only package
path `HELIOS_PRIME_MXC_TEST_ROOT`. Its ignored real-MXC test is
run explicitly on a supported Windows host. Fixture tests do not establish real
containment or installed acceptance. Product activation and installed acceptance
remain separate gates.

For a real desktop run after building with the verified bundle configuration:

```powershell
pnpm e2e --prime --debug
```

The launcher owns a disposable data directory and Credential Manager namespace.
It also sets WebView2's [user data folder override](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/webview2-idl)
so IndexedDB and local storage stay inside that test profile.
The WebDriver configuration passes the same folder through
`tauri:options.webviewOptions.userDataFolder`, which tauri-driver maps to
[EdgeDriver's WebView2 options](https://learn.microsoft.com/en-us/microsoft-edge/webdriver/capabilities-edge-options).
The test checks the actual owned browser process and storage directory. Restart
acceptance runs two separate WebDriver launches with the same disposable profile
and credential namespace, and verifies a fresh app process identity. Between
launches the launcher stops only its verified app/driver processes and waits for
the owned WebView2 processes to exit before reusing the data folder.
Prime desktop qualification restricts executable lookup to Windows, Node and the
test drivers, and checks that host Python and Git are unavailable through PATH.
The kernel separately resolves its packaged Python and Git through its explicit
environment allowlist. The launcher verifies the pinned runtime before seeding.
Its fixtures exercise Personal approval/restart/recall, Coding isolation, private
edits and a real contained test command, diff/application, descendant cancellation
and failed-save retry. Provider responses are controlled local fixtures. The
separate native voice/schedule qualification uses synthetic audio devices and a
real HTTP transcription fixture through the voice state machine and schedule
executor; hardware, live services, installer/upgrade and power measurements remain
separate acceptance evidence.

Build local installer qualification packages with a separate application,
registry, shortcut and upgrade identity:

```powershell
node scripts/prime-install-qualification.mjs ABSOLUTE_PREPARED_RUNTIME 0.2.3
pnpm tauri build --debug --config src-tauri/target/prime-install-qualification/config-0.2.3.json
```

The `0.2.4` fixture removes a resource included in `0.2.3` to exercise upgrade
cleanup. These fixture versions do not modify the app's source version. To run
the desktop suite against the installed payload, set
`HELIOS_AI_E2E_APPLICATION` to its absolute `helios-ai.exe` path and run the same
`pnpm e2e --prime --debug` command. The launcher verifies that payload before
using its managed Git, and still owns the disposable data and credential scopes.
Setting `HELIOS_AI_E2E_INSTALLER_ACCEPTANCE=1` adds a damaged-asset setup check.
That destructive fixture requires the isolated qualification install receipt;
it restores the exact original bytes in `finally`, and the launcher verifies
the entire payload before removing its disposable profile. Each phase saves its
own observed UI, provider results and metrics under `target/prime-desktop-evidence`.
The measurement case opens a local vector index with remote sync and embeddings
disabled, keeps graphics enabled, records active kernel memory and a ten-second
idle process sample, and verifies that no background model call occurs. Battery
telemetry records whether AC power or discharging was actually observed.
