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
licences, authors, source locations and distributed licence/notice texts. Missing packaged texts are
resolved through the committed, checksum-verified [notice-source cache](../scripts/notice-sources/README.md).
Unrecognized or missing cached notices fail generation. Re-run after either lockfile changes and include
the notices alongside release distributions. Dependency licences remain separate from this application's MIT licence.

`pnpm test:notices` checks missing text, cache integrity and release qualification. Before public
distribution, `pnpm notices:release` must pass. It currently fails on two explicitly recorded upstream
provenance gates: `react-remove-scroll-bar@2.3.8` has an unreachable published source revision, and
`use-composed-ref@1.4.0` declares MIT without publishing a copyright notice. Internal notice generation
includes pinned permission texts and visibly marks both limitations; it does not claim release qualification.
