# Local verification — 2026-11-01

Application revision: `697900b`. These results support code review; they do not qualify a public
production release. The local executable is unsigned and its updater is unconfigured.

## Reviewed and tested

The seven implementation stages received independent reviews. The broad integration review
identified two additional interleavings: exit could miss a newly retained unsaved answer, and
cancellation could discard frontend post-action audit uncertainty. Both were reproduced with
deterministic regressions, fixed, and approved by a scoped re-review. No Critical or Important
code-review findings remain from those reviews.

| Check                                             | Recorded result                                                                        |
| ------------------------------------------------- | -------------------------------------------------------------------------------------- |
| Frontend suite on final application revision      | 266 passed, 35 files                                                                   |
| Rust suite after integration fixes                | 245 passed, 4 opt-in tests skipped                                                     |
| Rust formatting and all-target/all-feature Clippy | Passed, warnings denied                                                                |
| Release-helper tests                              | 7 passed                                                                               |
| Production JavaScript dependency audit            | No known vulnerabilities                                                               |
| Optimized no-bundle Tauri build                   | Passed; rebuilt after integration fixes                                                |
| Desktop E2E on rebuilt executable                 | 6 passed, WebView2 156.0.4314.58                                                       |
| Release executable development-tooling inspection | Passed                                                                                 |
| Strict native process-container policy tests      | 13 passed on the reference host; isolation-session test not run                        |
| Actual isolated Credential Manager roundtrip      | Public fake value written/read/deleted and absence verified; default service untouched |
| Offline updater signature vectors                 | Authentic bytes/version accepted; changed bytes/comment/version rejected               |

The desktop suite exercises first run, model/configuration guidance, sandbox status, recovery
controls, a real loopback-provider stream, native hide/show, draft retention, Stop/disconnect,
saved cancelled text after reload, and a retained sensitive-file approval. Rejecting the owned
synthetic `.env` read completed two provider rounds without sending its marker or changing the
file. The stream made exactly one provider request. These are mock-provider tests, not live-provider
qualification. Generated credential namespaces and temporary profiles were removed afterward.

Native interaction also confirmed Alt+Space reveals the same persistent window from Calculator
and typing reaches the composer. Settings Escape dismisses the dialog before window hiding.
Native backup/save/restore dialogs were exercised on a separate empty test profile: a
110,592-byte SQLite backup restored through an actual restart and retained `pre-restore.sqlite`.
That data-dialog check used the preceding candidate; the final fixes changed cancellation/exit
handling, not data-transfer implementation. No default user data or keys were reset or restored.

Final rebuilt executable SHA256:

```text
3B18015E0ECC0C80F9A94DCAA9B870E984A602D70D1627550E7CEB901BE5B7E3
```

## Panel and idle sample

![Persistent hotkey panel on the reference Windows machine](images/companion-panel.jpg)

Reference host: Windows 11 Pro x64 10.0.26300, Ryzen AI 9 HX 370, 12 cores / 24 logical processors,
33,412,722,688 bytes physical RAM, Radeon 890M driver 32.0.32015.7029, WebView2 156.0.4314.58.
One active display was available. Power, thermal state and other applications were not laboratory
controlled.

The native window was hidden using its registered hotkey, with no provider request active.
Visibility was checked at both ends. Seven app/WebView processes remained stable throughout
60.8058723 seconds. Their combined CPU increase was 0.078125 seconds: **0.00535%** normalized
over 24 logical processors, or **0.12848%** of one core. This is below the 1% hidden-idle target.

| Snapshot                      | Working-set sum | Private-byte sum |
| ----------------------------- | --------------: | ---------------: |
| Native visible, before hiding |     548,986,880 |      290,045,952 |
| Hidden sample end             |     563,998,720 |      304,918,528 |

Working sets can count shared pages more than once; private bytes are committed memory, not
resident memory. These are snapshots, not a leak test, a foreground rendering benchmark, or a
validated before/after CopilotKit memory comparison. No baseline runtime memory delta is claimed.
Raw samples: [native visible](evidence/visible-697900b.json) and [native hidden](evidence/hidden-697900b.json).

Reproduce a passive sample with an owned test app/profile, no active request, PowerShell 7,
and a new output filename:

```powershell
pwsh -NoProfile -File scripts/measure-owned-process.ps1 -RootProcessId <owned-pid> -DurationSeconds 60 -OutputPath <new-report.json>
```

The helper never sends input, stops processes, reads command lines/content/credentials or
overwrites an existing report. Discard CPU comparison when `stableProcessSet` is false.
One-second polling cannot detect every transient process. Peak memory fields cover periodic
samples during the interval, excluding the pre-timer baseline. The measurements do not establish
hotkey p95 or zero compositor frames. Engine tests separately assert zero draws while suspended.

The recorded original build at `172126c` contained 467 asset files totaling 18,302,642 bytes;
the rebuilt frontend contains 3 totaling 1,542,546 bytes. Entry JavaScript changed from
1,513,103 to 1,421,203 bytes. That is approximately 91.6% less total on-disk assets and 6.1% less
entry JavaScript. These sizes do not establish startup, rendering latency or memory savings.

## Remaining release gates

- Full development-tool audit: **13 findings (7 high, 5 moderate, 1 low)** remain; the production
  audit has zero findings. The latest MCP parent exactly pins vulnerable `ws`; the advertised
  compatible `extract-zip` patch is unpublished in the checked npm registry. No dependency or
  runtime source changed. Normalized production name/version graphs before/after match (216
  pairs including the root), so the executable hash and prior 266-test/6-scenario evidence above
  still apply to the same application. A fresh rerun of the unchanged Rust suite had 245 passed,
  4 skipped. See [dependency security](dependency-security.md) for exact applicability and the
  2026-12-01 follow-up expiry. Owner review is required before provisioning signing material.
- Hosted final-source CI: the historical-source retry was blocked before jobs by account billing/spending.
- Two third-party notice provenance failures; the strict public-release notice gate remains enabled.
- Real Authenticode identity and updater signing keys; signed MSI/NSIS and installed-update qualification.
- Live OpenAI Responses, Anthropic, OpenRouter and local-model qualification, including streaming,
  tools, cancellation, authentication errors and throttling. Loopback fixtures are not a substitute.
- Clean-account install/upgrade/uninstall, autostart, notifications, valid/tampered/interrupted updates.
- Hotkey p95, actual compositor frames, mixed DPI/monitor removal/resume and screen-reader/high-contrast acceptance.
- Complete native data-reset/export/workspace acceptance beyond the recorded service tests and backup/restore dialog checks.

Existing Vite chunk-size warnings, upstream WebdriverIO Node DEP0190 warning and Rust duplicate-version
warnings remain disclosed. The Windows-only build also reports the existing macOS identifier-suffix
warning. No clean-warning-output or production-ready claim is made. See
[release qualification](release-qualification.md) for the owner-run gates and signing procedure.
