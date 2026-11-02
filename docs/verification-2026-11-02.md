# Desktop workspace verification — 2026-11-02

Branch: `codex/full-desktop-workspace`, based on remote `master` at
`ad195ea0fd255ff0e4995be9650635ab5c81b69d`. This record covers the two-window workspace
implementation. It does not qualify a signed public release.

## Implemented behavior

- Normal launch/reopen and tray left-click target the main workspace. The global shortcut and
  **Open companion window** tray action target the independent companion. Autostart stays hidden,
  including secondary autostart activation. Closing a window hides only that window.
- Main has persistent conversation navigation, a drawer below 960px, an 800px reading area and
  a dedicated six-section settings view. Companion retains chat, history, model/workspace,
  New conversation, pin, hide and Open in app. Phosphor icons are bundled locally throughout.
- Each window keeps its selection and drafts. History, settings and provider metadata synchronize.
  A second window can observe an active reply, Stop it or resolve its single-use approval without
  issuing another provider request. Same-conversation admission is atomic; separate conversations
  can run concurrently. Unsaved answers and data recovery remain backend-owned.

## Automated checks

| Check                                                   | Result                                                                    |
| ------------------------------------------------------- | ------------------------------------------------------------------------- |
| Frontend tests                                          | 300 passed in 41 files                                                    |
| Frontend typecheck and production build                 | Passed                                                                    |
| ESLint, Prettier and Knip                               | Passed                                                                    |
| Release helper/notice-cache tests                       | 7 passed                                                                  |
| Production JavaScript audit                             | No known vulnerabilities                                                  |
| Rust nextest                                            | 257 passed, 4 opt-in tests skipped                                        |
| Rust formatting and all-target/all-feature Clippy       | Passed with warnings denied                                               |
| Rust documentation tests                                | Passed; no doctests defined                                               |
| Updater signature example                               | 1 passed                                                                  |
| Generated TypeScript bindings and permission invariants | Passed; bindings have no drift                                            |
| Cargo deny                                              | Passed; existing duplicate-version warnings remain                        |
| Dependency notices                                      | Regenerated for the current production dependencies, including Phosphor   |
| Final optimized/debug Tauri builds                      | Both passed through Tauri CLI with the bundled frontend                   |
| Final Windows desktop E2E                               | 9 passed: 8 functional scenarios and the optional acceptance-session hook |

The native suite uses a real release executable, two WebView2 windows and a loopback provider
with public fake credentials. Its launcher owns a temporary profile and credential namespace,
tracks exact process identities, and verifies cleanup. It does not use or reset the default profile.
Unit/integration coverage includes queue/readiness races, run attachment sequences, admission races,
approval ownership, terminal reconciliation, retained-answer failures and recovery protections.

The functional desktop scenarios cover primary/secondary quiet autostart, ordinary reopening,
minimize/maximize/restore, independent closing, main Escape, settings/provider/data controls,
independent drafts, focus restoration, passive streaming handoff with exactly one request,
Stop and persisted cancellation, simultaneous distinct chats, shared theme/history, rejection of
a sensitive-read approval without disclosure, and reduced-motion media handling. The last
acceptance-session hook returns immediately in the ordinary test run; its passing status is not
evidence of tray interaction. Temporary credentials and profile cleanup were verified afterwards.

Task-scoped reviews and an independent final whole-branch review approved spec compliance and
code quality, with no actionable findings. This review covered the native lifecycle, shared-run
ordering, ownership/approvals, synchronization, UI state retention and acceptance isolation.

Final optimized executable SHA256:

```text
8e5bec8e4f7b712191b8c039e77abd2abeafb2f0cbc8b210eec4275fdb8b6552
```

## Window alignment and visual evidence

The reported screenshot contains the desktop fixture's `MAIN_DRAFT` text. The browser driver's
window-rectangle operation was resizing/repositioning the embedded WebView2 child rather than
the native Tauri frame. Client-only screenshots omitted the surrounding frame and missed the
offset. The desktop suite now emulates narrow page viewports without changing child-window
rectangles, and uses the actual app controls to test native maximize/restore. No CSS offset
compensation or broader production permissions were added. Minimized windows are excluded from
placement correction: Windows parks them off-screen, and trying to reposition those placeholder
bounds caused a native move-event loop. Reopening restores the window before fitting its bounds.

The screenshot gallery is [desktop-workspace-2026-11-02](images/desktop-workspace-2026-11-02/).
Browser-driver images exercise empty/populated chat, streaming, code, settings, approvals and
history in both themes and narrow viewports. Native-prefixed images include the actual outer
window frame. Actual native captures on the final executable confirm aligned content at normal
size (1183×803 logical pixels including the frame), maximized (1707×1019) and restored to the
original bounds. The reference display used 150% scaling.

Actual native input also confirmed Alt+Space showing the companion, raising its existing window
from behind main, and hiding it when focused. Main stayed open on Escape. Pin/Unpin affected the
companion, and a pinned companion stayed above main. Enabling hide-on-blur hid only the companion
when main received focus. Dark/light settings and both full native frames were visually inspected.

The following full-frame captures use the final hash above, after the minimize/reopen regression
passed. Earlier dark/maximized/restored gallery images use the preceding candidate with the same
frontend; the last correction changed only native minimized-window placement.

![Main workspace settings, full native frame](images/desktop-workspace-2026-11-02/native-main-current.png)

![Compact companion, full native frame](images/desktop-workspace-2026-11-02/native-companion-current.png)

## Limits

Only the reference Windows host and its active display are available. Mixed-monitor/DPI transitions,
assistive hardware, signed installation/update and real provider credentials are separate qualification
work. Current mock-provider evidence does not establish live-provider reliability. Existing release
gates in [release qualification](release-qualification.md), including upstream notice provenance,
continue to apply.

The available window controller did not expose the Explorer/taskbar surface for actual tray clicks.
The desktop-controller fallback refused full-display capture under its current scope; that scope was
not changed. Exact tray labels and routing were source-reviewed, but live tray interaction and an
induced startup shortcut conflict remain unverified. Two native border-drag attempts did not resize
the window through the controller, so arbitrary edge resizing is not claimed as native acceptance.
Actual maximize/restore, monitor-fit geometry tests and 760px/320px responsive viewport checks passed.
