# Windows installer compatibility

The templates are derived from **Tauri CLI 2.12.4**, matching the installed JavaScript CLI:

- [NSIS source](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.4/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
- [WiX source](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.4/crates/tauri-bundler/src/bundle/windows/msi/main.wxs)

Tauri licenses these under MIT OR Apache-2.0; the MIT notice is included here. Keep the upstream
version and this change list current when updating the CLI. The templates preserve upstream
installer checks, WebView setup, updater mode, shortcut ownership checks and uninstall behavior.

Local changes support the 0.1.0 AI Companion → 0.2.0 Helios AI rename:

- NSIS keeps the `AI Companion` uninstall key and `Software\aicompanion\AI Companion` install
  location key. The visible product name is Helios AI. Previous WiX detection accepts both names
  with the original publisher. Existing shortcuts targeting the old executable are retargeted
  and renamed; shortcuts that the user removed are not recreated during updater mode.
- NSIS checks the old executable for a running process before removing it. It snapshots the
  existing per-user autostart command before an older uninstaller can remove it and retargets
  only recognized commands for that installation. It never creates an absent opt-in or changes
  Task Manager's `StartupApproved` state.
- WiX preserves the old install-location registry key and removes the old named shortcuts when
  writing new Helios shortcuts. Its existing-entry-only autostart components update the original
  Run value in each registered hive without writing `StartupApproved`. The old MSI's uninstall
  deliberately retains shortcuts during an upgrade, hence the explicit old-shortcut cleanup.
- `tauri.conf.json` fixes the original MSI UpgradeCode independently of the new product name.
  The autostart plugin explicitly uses the original Run-value name to preserve its enabled or
  disabled state after installation.
- When "Delete app data" is checked, the NSIS uninstaller warns that the app's Windows Credential
  Manager entries (provider API keys, capability keys and the private update sign-in) are not
  removed, and points to the in-app `Reset app data` with "Also delete saved API keys" before
  uninstalling. The uninstaller never deletes credentials itself; that stays an in-app action.

These templates require real clean-account upgrade/uninstall testing, including disabled
autostart and removed shortcuts. Compilation and generated-table inspection do not establish
installed acceptance. NSIS remains a current-user installer; migration from an elevated
machine-wide autostart registration requires the MSI installer or owner-managed cleanup.

Copilot-key builds add a signed sparse identity resource bundle. NSIS registers/removes
it per user with the shipped `CopilotKey/register.ps1` helper, preserving registration
in updater mode. MSI uses `copilot-key/installer.wxs`, linked only by the identity
configuration, to stage/provision and remove identity machine-wide. Compensating
rollback actions remove a new registration before new files roll back, and restore
the previous package after the previous product/files are restored. Registration
errors surface to the installer. These paths still require installed upgrade,
failure-injection and uninstall acceptance on a trusted Windows test machine.
