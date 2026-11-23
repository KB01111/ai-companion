# Performance baseline and measurement protocol

Evidence collected while implementing the Windows-integration and performance plan (`.kilo/plans/1795367224039-windows-integration-perf-plan.md`). Numbers below are **measured** unless marked _pending live run_. Re-measure after each optimization lands and keep this file updated: no runtime change should merge without a number before and after.

## Bundle weight (measured, `pnpm exec vite build`, same code before/after)

Frontend was a single 2,505.62 kB (gzip 737.96) chunk. After Vite/Rolldown group-based code splitting (`vite.config.ts`, no lazy-loading, load order unchanged):

| Chunk                                             | Raw (kB)                      | Gzip (kB) |
| ------------------------------------------------- | ----------------------------- | --------- |
| app (index)                                       | 533.26                        | 153.39    |
| assistant-ui                                      | 697.44                        | 204.27    |
| markdown pipeline (remark/rehype/katex/highlight) | 604.10                        | 184.46    |
| vendor (zod, phosphor, tauri, …)                  | 388.66                        | 98.03     |
| react island                                      | 218.75                        | 68.27     |
| radix + cmdk                                      | 64.02                         | 19.23     |
| CSS                                               | 186.70 + 29.73 (katex) + 0.96 | —         |

`chunkSizeWarningLimit` is now 700 so assistant-ui growth stays visible. Known next step (recommended, not implemented): defer ~300 kB of katex + 30 kB CSS behind a `<MarkdownText math>` variant loaded only when a message contains math delimiters — requires a separate renderer variant to keep the memoized plugin arrays stable.

## Developer-loop cost (measured)

`pnpm build` used to regenerate the full 6.8 MB third-party notice bundle on every build (also inside every `pnpm tauri build` via `beforeBuildCommand`). With the input-hash cache (`scripts/notices-cache.mjs`, artifact `.notices-cache.json`, git-ignored):

- cached run: **0.76 s** (prints `notices unchanged (cached)`)
- full regeneration: 2.9–15 s
- `--force` output is byte-identical (SHA-256 verified); `pnpm notices:release` never reads or writes the cache and still fails on the two documented provenance gates.

## Startup instrumentation (committed; numbers pending live run)

- Rust: per-phase tracing marks (`src-tauri/src/lib.rs` setup) — **`storage-open`**, **`interrupted-reconcile`**, **`state-wiring`**, **`setup-complete`** — plus a process-start clock reported at first main reveal as **`startup complete: main window revealed`** (launch→reveal total; absent on quiet `--autostart` launches). Pre-reveal maintenance (retention, prime lifecycle, assets, sandbox purges) now runs post-reveal in a spawned task and only warns on failure.
- Frontend performance marks (visible in the WebView2 console):
  - `helios:boot:native-runtime` — `initializeNativeRuntime()`
  - `helios:boot:first-render` — render to presented frame
  - `helios:boot:app-data` — settings + conversation load
  - `helios:boot:app-ready` — reveal IPC round trip

**Protocol (cold start):** start `pnpm tauri dev` (and later a release build) from a stopped state, record the four webview marks plus the Rust phase lines above and the process-start→reveal wall time for both windows. Record three runs.

## Idle footprint (changes committed; before/after numbers pending live run)

Known wake sources addressed:

- Schedule executor no longer sleeps a fixed 15 s: wait anchors to the earliest `next_at` (floor 15 s, ceiling 15 min; clock-jump catch-up preserved) — `src-tauri/src/schedules/executor.rs`, `next_wait` with unit tests.
- Window-state disk writes on every hide are throttled — `src-tauri/src/windows/companion.rs`.
- UIA `Observe` no longer walks the element tree twice per step — `src-tauri/src/automation/native.rs`.

**Protocol:** with the app tray-resident and both windows hidden for 10 minutes, record CPU time delta and private working set in Task Manager; compare against a build before this plan. Expected: fewer timer wakeups and less disk churn.

## Streaming / long conversations (findings + regression locks)

The chat path was already insulated at three levels (library memo on text, part identity, shallow id-array selector). A regression test now locks the guarantee: a settled message is parsed/sanitized exactly once while a streaming sibling re-parses per batch (`src/components/markdown-text.test.tsx` — spies `rehype-sanitize`). The one real selector violation was fixed (`src/components/chat/ContentData.tsx` returned a fresh `[]` from a selector).

Off-screen messages already skip layout/paint via `content-visibility: auto` (`MessageBubble.tsx`). Virtualization is **not** implemented; if profiling at several hundred messages shows jank, adopt assistant-ui's `unstable_useThreadMessageIds` + `Unstable_MessageById` behind the existing `PassiveMessages` seam.

## fast-anything scan (tooling ready; scan pending live workload)

`fast-anything` v0.7.0 is installed globally (`fast-anything doctor` passes; MCP + skill registered for Kilo). To profile the TS hot paths on a real workload:

```sh
fast-anything scan -- node <workload-script>.ts
fast-anything port <id>     # records up to 500 real calls
fast-anything verify <id>    # must pass before enable
fast-anything bench          # interleaved runs, original vs Rust
```

Only port functions above 2% of run time; never enable an unverified port; undo with `disable` or `FAST_ANYTHING_DISABLE=1`. The scan needs a representative script exercising the streaming/markdown path — write it against the dev runtime before running.
