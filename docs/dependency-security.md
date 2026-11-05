# Dependency security

## Current candidate refresh (2026-11-04)

Production audit is clean after pinning **KaTeX0.18.2** across direct, rehype-katex and micromark-extension-math paths. [GHSA-238p-pmpm-9mq7](https://github.com/advisories/GHSA-238p-pmpm-9mq7) affects earlier versions. Published rehype7.0.1/micromark3.1.0 still request^0.16, so the exact workspace override is explicitly qualified by accessible math/raw-HTML tests, a reproduced inherited-trust javascript-link/remote-image regression, the full380-test frontend suite and production build with bundled local fonts. No advisory exception was added.

The current full audit still has **13 development-only advisories (7high/5moderate/1low)**; those findings below remain open. Rust cargo-deny passes advisories/bans/licenses/sources with patched rmcp1.4.0. Ordinary notices generate714 entries and the3 integrity tests pass; strict public-distribution notices still fail exactly the two attribution provenance gates documented below. These results do not establish live or signed-install acceptance.

Run `pnpm audit --prod` and `cargo deny check` in `src-tauri` against the committed lockfiles.
High and critical production advisories block release. Lower-severity exceptions must record
applicability, mitigation and an expiry date here; there are currently no production advisory exceptions.

## Development-tool findings (2026-11-01)

The **full audit is not clean**: `pnpm audit --json` reports **13 development-only advisories:
7 high, 5 moderate, 1 low**. `pnpm audit --prod --json` reports **zero** at every severity.
These are advisory counts, not affected-package counts. Reproduce with `pnpm audit --json` and
`pnpm audit --prod --json`. Production snapshots from `pnpm list --prod --depth Infinity --json`
were compared before and after the attempted update: recursively collect package `name@version`
from `dependencies` and `optionalDependencies`, include the root, deduplicate and sort, and ignore
machine paths. All **216 pairs matched exactly**. The production graph, both lockfiles and runtime
source are unchanged by this follow-up.

Compatible remediation was checked against installed and registry parent manifests:

- Latest `@hypothesi/tauri-mcp-server@0.13.2` pins `ws` **exactly** to `8.18.3`, not a caret range.
  The audit's fully patched `ws >=8.21.0` cannot satisfy that declaration. It also pins MCP SDK
  `0.6.1` and Zod `3.25.76`. No forced override or removal of the optional MCP feature was made.
- `@puppeteer/browsers@2.13.2` permits `extract-zip ^2.0.1`. However, on 2026-11-01 the direct
  [npm registry metadata](https://registry.npmjs.org/extract-zip) returned HTTP 200 with latest
  `2.0.1` and no `2.0.2`. `pnpm view extract-zip@2.0.2` returned
  `ERR_PNPM_PACKAGE_NOT_FOUND`; `pnpm update extract-zip --depth Infinity` exited successfully
  with `Already up to date` and no lockfile change. The audit's advertised `>=2.0.2` fix is
  unavailable from this registry. An advertised patched range does not prove a published fix exists.

| Development path and locked version                                           | Remaining advisories                                                                                                                                                                                      | Actual use and boundary                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ----------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tauri MCP server → MCP SDK `0.6.1`                                            | High [DNS rebinding](https://github.com/advisories/GHSA-w48q-cv73-mx4w); moderate [redirect disclosure](https://github.com/advisories/GHSA-6prh-2h8m-c8cw)                                                | `.mcp.json` starts `mcp-server-tauri`; installed `dist/index.js`/`server.js` use `StdioServerTransport`, with no SDK HTTP/SSE listener or OAuth client configured by this entry point. This narrows those HTTP-specific paths; it is not a general SDK safety claim.                                                                                                                                                                                                            |
| Tauri MCP server → `ws 8.18.3`                                                | High [memory exhaustion](https://github.com/advisories/GHSA-96hv-2xvq-fx4p); moderate [memory disclosure](https://github.com/advisories/GHSA-58qx-3vcg-4xpx)                                              | Installed `driver/plugin-client.js` creates a WebSocket client. Its default host is `localhost`, but environment and tool parameters can select other hosts. The debug Rust bridge explicitly binds `127.0.0.1`; release builds reject the bridge feature. A hostile selected/local WebSocket endpoint can still supply frames to the vulnerable client; loopback alone does not eliminate this risk. Exploitability of each advisory against this client was not demonstrated. |
| Tauri MCP server/SDK → Zod `3.25.76`                                          | High [collection memory exhaustion](https://github.com/advisories/GHSA-mrhx-c7xc-m3w5)                                                                                                                    | SDK requests and MCP tool arguments use Zod schemas, including arrays/unknown arguments. Inputs from the MCP host are a real developer trust boundary. Exact triggering constrained-collection behavior has not been proved unreachable; do not expose this optional tooling to untrusted hosts or payloads.                                                                                                                                                                    |
| WDIO → Mocha `10.8.2` → `serialize-javascript 6.0.2`                          | High [RCE](https://github.com/advisories/GHSA-5c6j-r48x-rmvq); moderate [CPU exhaustion](https://github.com/advisories/GHSA-qj8w-gfj5-8c6v); low [XSS](https://github.com/advisories/GHSA-m5mm-p8h7-m29v) | Installed Mocha `buffered-worker-pool.js` serializes options for parallel workers (`unsafe: true`, `ignoreFunction: true`). Current WDIO config does not enable Mocha parallel mode; options/specs and loopback fixtures are repository-controlled, with no untrusted serialized options or HTML embedding identified. Malicious test/config objects remain unsafe; a trusted-test assumption is not a package fix.                                                             |
| WDIO → Puppeteer browsers → `extract-zip 2.0.1`                               | Two high archive-write findings: [symlink traversal](https://github.com/advisories/GHSA-jmr9-qjv8-65gv), [arbitrary writes](https://github.com/advisories/GHSA-7pqw-9j4j-h8q3)                            | Puppeteer's browser installer retains this archive extractor. Current external-provider Tauri service downloads EdgeDriver from `https://msedgedriver.microsoft.com` and extracts it with PowerShell `Expand-Archive`, not this package. Other WDIO browser-install paths can reach it; compromised/custom browser archives are a serious development-machine write risk. Do not install untrusted archives or override download endpoints with untrusted sources.              |
| WDIO/Puppeteer → proxy-agent → pac-proxy-agent → get-uri → `basic-ftp 5.3.1`  | High [FTP listing CPU exhaustion](https://github.com/advisories/GHSA-c475-qrg2-pj4r)                                                                                                                      | Installed PAC agent supports FTP PAC URLs; `get-uri` can call `Client.list()` when `lastMod()` is unavailable. This path is configuration-dependent and reachable with an FTP PAC source. The E2E configuration supplies none; inherited machine proxy configuration was not inspected or claimed safe. Use only trusted download/proxy configuration.                                                                                                                          |
| ESLint/WDIO/Mocha/scaffolding → minimatch `3.1.5`, `5.1.9`, `9.0.9`, `10.2.6` | Moderate [pattern amplification](https://github.com/advisories/GHSA-g3hv-75wg-m249)                                                                                                                       | Lint/test discovery and scaffolding consume filesystem patterns. Current repository patterns/spec paths are controlled; do not accept attacker-provided patterns or run untrusted repository configuration in a privileged/signing job.                                                                                                                                                                                                                                         |
| WDIO config → glob `10.5.0`                                                   | Moderate [cancellation bypass](https://github.com/advisories/GHSA-3g3m-2fjr-6pw4)                                                                                                                         | Test discovery traverses repository files using the configured `./specs/**/*.spec.ts` pattern. A cancellation timeout does not reliably bound traversal with this version. Large/untrusted trees remain a developer resource risk.                                                                                                                                                                                                                                              |

**Owner review required before provisioning signing material.** These are open development-tool
issues, not accepted production exceptions or release qualification. Keep optional MCP sessions
limited to trusted hosts/clients and disposable profiles, and keep test/build work isolated from
signing secrets. The reachable WebSocket, schema-validation, archive-write and configurable FTP
paths are not waived. No optional feature was removed or signing material provisioned here.

Follow-up expires **2026-12-01**: the repository owner must re-audit, check for a published compatible
extractor patch and a corrected MCP parent, and either upgrade/test the owning tooling or explicitly
reassess these boundaries before enabling affected workflows with sensitive material. The other
audit fixes require migrations beyond current parent ranges (SDK `1.32+`, Zod `4.6.6+`,
serialize-javascript `7.1.3+`, basic-ftp `6.2.1+`, minimatch `11.0.1+`, glob `14.0.2+`);
no transitive major override was forced. This follow-up does not independently certify those
advertised versions as published or compatible.

## Production remediation and notices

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
Unrecognized or missing cached notices fail generation. The aggregate is ignored build output;
the lockfiles and verified source cache remain versioned. `pnpm build` regenerates it before the
Tauri build hook packages the app. CI validates generation and the source-cache checks, and the
signed release workflow still requires `pnpm notices:release` before bundling and copying the full
notices alongside release distributions. Dependency licences remain separate from this application's MIT licence.

`pnpm test:notices` checks missing text, cache integrity and release qualification. Before public
distribution, `pnpm notices:release` must pass. It currently fails on two explicitly recorded upstream
provenance gates: `react-remove-scroll-bar@2.3.8` has an unreachable published source revision, and
`use-composed-ref@1.4.0` declares MIT without publishing a copyright notice. Internal notice generation
includes pinned permission texts and visibly marks both limitations; it does not claim release qualification.
