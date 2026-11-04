# Helios AI 0.2.0 verification — 2026-11-04

## Final local results

Unsigned debug packaging completed successfully without installation or application launch. Read-only MSI tables confirm **UpgradeCode6906263a-1465-5ece-9ee2-904b8e8e12c4**, Helios AI0.2.0, helios-ai.exe, retained legacy install/autostart keys and conditional migration. Default-feature binary tooling-marker inspection passes; Authenticode status is **NotSigned**. This does not qualify an optimized release or signed update/install.

| Local debug artifact                    |      Bytes | SHA256                                                             |
| --------------------------------------- | ---------: | ------------------------------------------------------------------ |
| helios-ai.exe (after NSIS bundle stamp) | 58,300,928 | `df9d17a1c77815424e5f5522a04d15453b2b087c036977ef6b7b5133ad5b5424` |
| Helios AI_0.2.0_x64_en-US.msi           | 20,021,248 | `368721aad45f0fd4fa3eb4eeb05d2ea6b30f773b726df82ae7e2a7cfaf8ebfd2` |
| Helios AI_0.2.0_x64-setup.exe           | 13,963,666 | `19e0f3763695c60c49e2c8126504b979eaa25b85b37f18038c0484e8a8c3eb12` |

- Full native suite: **401/401 pass,5 explicit live/qualification skips**,12 binaries,14.704s execution. Later narrow automation/lifecycle/schema/OAuth/preset amendments pass29/29; final transport/capacity/value-fingerprint covering results and package inspection are retained in the task report. No unchanged full suite was rerun.
- Patched frontend: **60 files/380 tests pass**,51.61s. Covering automation/markdown tests3/3 pass. Typecheck (all3 projects), ESLint, Prettier, Knip and production build pass. The inherited >900KiB chunk advisory remains; current main JS2,208.51KB/gzip650.48KB, CSS144.44KB/gzip27.27KB, analysis-notices chunk430.05KB.
- Production JavaScript audit: **zero known advisories**, with exact KaTeX0.18.2 override across all paths after a reproduced semantic regression. Full audit:13 development-only advisories (7high/5moderate/1low); see [dependency security](dependency-security.md). cargo-deny passes all4 gates. Ordinary notices714 entries and notice integrity3/3 pass; **strict release notices fail exactly the two existing provenance gates**.
- Release helpers11/11 pass. All-feature/all-target Clippy and Rust formatting pass; later final-source checks are recorded in the task report. Bindings/permission manifest parity and relevant SQL/temp/recovery/streaming behavior pass in native coverage.
- Managed browser pin: official157.0.8103.38 win64 archive,210,600,182 bytes, SHA256 `ae0deef27d449e1d7529df7705d609bab102de48464da13567ed3dd2ee1a0586`,305 actual payload file hashes. ZIP member CRCs and Google's MD5/size metadata independently agree. Download/hash only; no browser launch.
- Owned debug/local SQLite history sample:5,000 messages/5,120,000 text bytes;50 queries,50messages and63,096JSON bytes per page; **p50=22.716ms,p95=27.667ms**. No baseline/native-render claim. Real Rig incremental-stream/restart persistence regression passed (.103s test duration); no live-service/UI latency is inferred.

Actual browser/UIA/native capture, current desktop/E2E/visual/hardware/startup/hotkey/idle, signed installation/update and live-service gates remain **unverified**. Full six-package Python execution remains **KNOWN FAILED and disabled**.

Scope: accepted Tasks1–9 on `codex/helios-ai`, preserving the existing two-window design and compatibility identities. Task9 starts at7d28f5c. Detailed incremental commands and exact later source commit are retained in `.superpowers/sdd/2026-11-02-helios-ai/task-9-report.md`. This record supersedes earlier snapshots for feature claims; earlier timings and installed/native results remain historical evidence on their original source only.

The current instruction explicitly skips computer use. No browser, driver, UIA helper, desktop QA app, installed package or signing operation was launched in Task9. Owned loopback/WebSocket/provider/pixel tests do not confer that acceptance.

## Implemented and locally checked

Rig0.44/Rust1.95/windows0.62 retained; patched rmcp1.4.0. Typed automation IPC, generated bindings, command manifest/capability grants and facade are wired together. Runtime/helper constructors are inert. Registered capability jobs own starts, cancellation and actual drain; temporary close, conversation deletion, reset/restore/profile replacement and exit revoke targets. Normal native Rig preset filtering, schema budgets and approval/admission remain authoritative. Exact direct previews share the one-use approval manager and target/observation binding.

Focused initial native3/3 → expanded11/11 and UI1/1 pass. Expanded coverage includes selected-session CDP WebSocket messages, real1×1 PNG pixels, protected-page screenshot denial, document invalidation, current grant/target/revision, direct exact decision/replay/wrong hash/other-owner denial, zero effects on stale/revoked/cancelled work, provider drain, and local-only screenshots excluded from tool results. Typecheck and binding export pass. Final local results are recorded above; fixture passes do not establish live or installed acceptance.

The optional official Chrome-for-Testing157.0.8103.38 archive and installed payload are frozen in `src-tauri/browser-runtime.lock.json` with actual archive and per-file SHA256. No runtime launch was used to develop the pin. Installation checks the archive and each payload, rejects extra files/reparse points, and never falls back to a personal browser. Browser downloads are denied. Native capture is selected-window client rendering with no desktop fallback; actual platform capture remains unverified.

## Required distinctions

| Area                                                                          | Status / meaning                                                                                                                                                                                           |
| ----------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Full six-package Python sandbox execution                                     | **KNOWN FAILED; disabled.** pandas/_ctypes/OLE incompatibility under required MXC policy. All six import before user code.                                                                                 |
| Native analysis enforcement                                                   | Task7 actually qualified2GiB/single-process/no-network/runtime-write denial/output promotion, exact5,343-file namespace and506 enumerate-only directories. This does not qualify the failed package stack. |
| Provider/capability/MCP/OAuth                                                 | Protocol/ownership fixtures pass in prior tasks; actual configured services, paid-model availability, device capture/playback and IdP registration remain owner acceptance.                                |
| Browser/UIA                                                                   | Typed transport/provider/pixel fixtures only; no real browser/helper/desktop launch. Actual sandboxed-browser startup and protected-surface behavior remain unverified.                                    |
| Startup, global hotkey and idle CPU/memory                                    | No current launch/sample; no before/after baseline claimed. Historical two-window timings apply only to the cited old artifacts.                                                                           |
| History and streaming                                                         | Noninteractive bounded-history/streaming regressions can be rerun; their durations are test timings, not native/UI latency measurements.                                                                   |
| Themes, companion/workspace sizes, DPI, keyboard/accessibility, visual motion | Preserved source design; current visual/hardware acceptance unverified.                                                                                                                                    |
| Installed MSI/NSIS upgrade/rollback                                           | Compatibility IDs/source checks retained; current installation/uninstallation not run.                                                                                                                     |
| Authenticode/updater                                                          | No real keys supplied; signed artifact/update acceptance unverified. Existing workflow fails closed and never publishes.                                                                                   |
| Public-distribution notices                                                   | **BLOCKED** by react-remove-scroll-bar2.3.8 and use-composed-ref1.4.0 attribution provenance. Ordinary notice generation is a separate gate.                                                               |
| Hosted current branch CI                                                      | Not established by local tests. Controller must fetch current remote status after review/push.                                                                                                             |
| Whole-branch final review                                                     | Separate controller gate after Task9 review; no implementer publication.                                                                                                                                   |

## Owner qualification sequence

Resolve the failed analysis compatibility without weakening policy or continue clearly shipping it disabled. Resolve the two notice provenance gates. On an isolated Windows account, qualify current managed-browser/UIA runtime, Stop/revoke/target-change behavior, protected prompts and local screenshot privacy; exercise both windows/themes/sizes, actual devices/services, startup/hotkey/idle/history/streaming performance, then signed install/upgrade/rollback and valid/tampered/interrupted updates. Record exact source and artifact hashes. Passing local fixtures or unsigned packaging does not replace any step.
