# Dependency security

Run `pnpm audit --prod` and `cargo deny check` in `src-tauri` against the committed lockfiles.
High and critical production advisories block release. Lower-severity exceptions must record
applicability, mitigation and an expiry date here; there are currently no advisory exceptions.

On 2026-10-31, all five original JavaScript audit findings were removed:

- The CopilotKit dependency tree and its framework agent provider were replaced by local interface
  actions. AG-UI standard wire events, custom `companion.*` payloads and the native Rust transport remain.
- The AG-UI client package depended on Zod 3, whose latest compatible version was still affected by
  [GHSA-mrhx-c7xc-m3w5](https://github.com/advisories/GHSA-mrhx-c7xc-m3w5). The production application
  only consumed the local async stream. It now uses a structural wire contract instead of the unused
  framework superclass and Observable adapter. Application validation remains on patched Zod 4.6.7.
- The Apps SDK UI was used for one shimmer label. Reusing the existing assistant-ui label removed
  the three Lodash advisories and the KaTeX advisory transitively. No incompatible version overrides
  or forced major upgrades were introduced.

`pnpm notices` reproducibly generates `THIRD-PARTY-NOTICES.txt` from the installed production
JavaScript graph and the locked Windows x64 Rust graph with all features. This is a conservative
inventory including Rust build/dev/optional dependencies. It records package versions, declared
licences, authors, source locations and distributed licence/notice texts; omitted upstream standalone
licence files are explicitly marked. Re-run after either lockfile changes and include the notices
alongside release distributions. Dependency licences remain separate from this application's MIT licence.
