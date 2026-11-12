# Plugin market (v1 design)

Status: v1, implemented in `src-tauri/src/plugins/`. The page is Settings > Plugins: `src/features/settings/PluginSettings.tsx`
and `src/features/plugins/`.

The market imports third-party plugin marketplaces (Claude Code and Codex formats) and installs only the parts
that map onto things Helios already runs safely. Everything else is reported, never installed.

## Formats (checked against current docs, 2026-11)

|                   | Claude Code                                                  | Codex                                                                                                              |
| ----------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------ |
| Marketplace       | `.claude-plugin/marketplace.json`                            | `.agents/plugins/marketplace.json` (also reads `.claude-plugin/marketplace.json`)                                  |
| Plugin manifest   | `.claude-plugin/plugin.json`                                 | root `plugin.json` (portable), or `.codex-plugin/plugin.json` overlay                                              |
| Skills            | `skills/<n>/SKILL.md`                                        | `skills/<n>/SKILL.md`                                                                                              |
| MCP               | `.mcp.json` (`mcpServers`, `type` http/sse/stdio, `command`) | `mcp.json` / `.mcp.json`, entries need `type` (`streamable-http`) + `url`; auth under `extensions.com.openai.auth` |
| Commands / agents | `commands/*.md`, `agents/*.md`                               | not part of the format (reported if present)                                                                       |
| Hooks             | `hooks/hooks.json`                                           | `hooks/hooks.json`                                                                                                 |
| Plugin source     | relative path, `github`, `url`, `git-subdir`, `npm`          | `local` (path), `url`, `git-subdir`, `npm`                                                                         |

The importer reads all of these locations. Codex differs mainly in the manifest locations, the `policy`/`category`
entry fields and the MCP auth extension; Helios ignores `policy` (it never auto-installs).

## Fetching and pinning

- Rust only (the webview CSP forbids network). Only `https://github.com/<owner>/<repo>` URLs in v1; other hosts are
  refused with a message rather than guessed at.
- The ref (default branch unless the user gives one) is resolved to a full 40-hex commit SHA through
  `api.github.com`, then the archive is downloaded from `codeload.github.com` **by SHA**. Hosts are fixed; redirects
  off these hosts are refused. Size caps: 40 MiB archive, 20 000 entries, 256 KiB per file read.
- The archive is read in memory; nothing is extracted to disk and no file is ever executed.
- Install re-fetches the exact SHA the user reviewed and recomputes the report; install is refused if the report hash
  differs from the one that was shown. The SHA is stored with the plugin. There is no auto-update in v1.
- Plugin entries whose `source` points to another repository (`github`, `url`, `git-subdir`, `npm`) are listed but
  reported as "external source, not importable in v1". Relative sources are resolved inside the pinned archive; `..`
  and absolute paths are refused.

## What is shown before install

For each plugin: name, version, description, marketplace URL + pinned SHA, and a list of components, each marked
**Installs** or **Skipped** with the reason, plus warnings. MCP servers show their exact HTTPS endpoint host.
Skills show name, description and size. Commands show name and the exact prompt text length. Nothing is installed
until the user presses Install on that report.

## What installs

| Component                                       | Result                                                                                            | Skipped when                                                                                                                         |
| ----------------------------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Remote MCP server (`https://`, streamable HTTP) | A normal connector through `integrations::Registry::configure`, then a best-effort tool discovery | `sse`, stdio (any `command`, incl. `npx`/`uvx`), non-HTTPS, custom headers other than `authorization`/`x-api-key`/`api-key`, bad URL |
| `SKILL.md`                                      | Row in `plugin_skills` (text only, ≤ 32 KiB)                                                      | missing name/body; bundled scripts/references are _not_ installed and the report says so                                             |
| `commands/*.md`                                 | Row in `plugin_presets` (prompt text only)                                                        | body contains shell injection (`` !`cmd` ``)                                                                                         |
| `agents/*.md`                                   | not installed                                                                                     | always                                                                                                                               |
| `hooks/`                                        | not installed                                                                                     | always (arbitrary shell)                                                                                                             |
| bundled executables / other files               | not installed                                                                                     | always                                                                                                                               |

Caps: 16 skills, 32 commands, 8 MCP servers per plugin.

## Approval and trust defaults

- Connector tools are discovered **disabled**; the existing per-tool toggle and per-call exact-argument approval
  apply unchanged. The install panel has an opt-in checkbox "enable discovered tools" (off by default); even when on,
  every call still goes through approval.
- Credentials from a plugin are never stored: plugin-supplied header values are discarded. The user enters the key
  (or runs the existing OAuth flow) under Connectors on the same page; the connector shows `credentialRequired` until then.
- Skills are offered to the model as a clearly labelled block in the system prompt: third-party reference
  instructions, untrusted, unable to grant permissions, change approvals or override the user. They are never written
  into the hash-verified Prime runtime directory. Total size in a prompt is capped (24 KiB); skills over budget are
  listed by name and description only. Skills can be disabled per plugin.
- Presets are inserted into the composer as editable text; they never run by themselves.
- Disabling a plugin hides its skills/presets and disables its connectors (which clears their saved credentials, as
  "Revoke" already does). Uninstall removes the rows and deletes the connectors.

## Storage

Migration `0020_plugins.sql`: `plugins`, `plugin_skills`, `plugin_presets`, `plugin_connectors`
(connector ids; connector configs themselves stay in `mcp_connectors`).

## Out of scope for v1

External plugin sources, non-GitHub hosts, updates/re-pinning, stdio servers, hooks, agents, skill-bundled files,
`!`-injection commands, a skill-reading native tool (skills are inlined with a budget instead).

## Verification notes (2026-11-11)

- Real marketplace: `https://github.com/anthropics/claude-plugins-official` (commit `43fd1f9d…`) imports with 200 entries.
  22 are stored inside the repository and importable (skills, commands, remote MCP servers such as `github` and
  `gitlab`); 178 point at other repositories (`github`, `url`, `git-subdir`) and are reported as external. Agents, hooks,
  bundled scripts, `!`-injection commands (`commit`), over-size prompts (`modernize-uplift`) and stdio servers
  (`discord`) are listed as skipped with their reason.
  The biggest follow-up for coverage is resolving GitHub-hosted external sources to their own pinned SHA.
- `cargo test live_marketplace -- --ignored --nocapture` prints the report for any marketplace
  (`PLUGIN_MARKET_URL=...`). `cargo test live_install -- --ignored --nocapture` installs a synthetic plugin (skill +
  the public DeepWiki MCP server), discovers 3 tools, enables them and confirms they are offered to the agent as
  approval-gated tools.
- Install runs directly in the command (not as a capability job); discovery is bounded to 30 s per server.
