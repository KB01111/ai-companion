# Continuous integration

`.github/workflows/ci.yml` runs the update gateway, harness (including eval and lexical memory benchmark gates), frontend and Rust gates, then the release desktop tests (`pnpm e2e` and default-engine `pnpm e2e:harness`).

All CI and release jobs run on GitHub-hosted runners: `update-gateway` on `ubuntu-latest`; `harness`, `frontend` and `rust` on `windows-latest`; the `installers` job (in `ci.yml`) and the release `build` job (in `release.yml`) on `windows-2022`. There are no repository runner variables to configure, and `CARGO_BUILD_JOBS` is fixed at `"2"` (Lance/DataFusion code generation is memory-intensive on hosted Windows runners).

To validate a specific branch manually, select it in the workflow's **Run workflow** menu or run `gh workflow run ci.yml --ref <branch>`.

The `installers` job is the slowest and flakiest job (it builds the desktop app and runs the WebView2/tauri-driver e2e suites), so it runs only on pushes to `master` and on manual `workflow_dispatch` — pull requests are not gated on it. PR runs still gate on the update gateway, harness, frontend and Rust jobs.

## Self-hosted runners

No self-hosted runner is used for CI, pull requests or releases. The single exception is `.github/workflows/prepare-release.yml`, the signed-release preparation path: it is manual-dispatch only, stays on its `[self-hosted, Windows, X64, ai-companion-release]` runner, and is gated on the `WINDOWS_CERTIFICATE_THUMBPRINT` and `UPDATER_PUBLIC_KEY` repository variables, so it is skipped until signing is provisioned. That runner (if ever re-registered) must serve **only** that workflow and must never run PR-triggered jobs: a self-hosted runner executes workflow code from pushes and pull requests with the machine owner's rights.

## Automatic releases on merge (.github/workflows/release.yml)

Every merge (push) to `master` releases automatically, with no signing: `.github/workflows/release.yml`

1. **Version.** `scripts/bump-version.mjs resolve --mode auto` reads the four version files (`package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`), which must all agree, and finds the latest `vX.Y.Z` tag. If the files are already above the latest tag — a PR bumped them itself — that version is used as-is and only tagged. Otherwise the latest tag's patch version is bumped (or the files' patch version when no tag exists yet), committed by `github-actions[bot]` as `chore(release): vX.Y.Z`, tagged `vX.Y.Z`, and both are pushed to the pushed branch. A branch that already has the tag fails loudly instead of re-releasing it.
2. **Build.** On the tagged commit (the bot commit, or the merge commit itself in the already-bumped case), an unconditional GitHub-hosted `windows-2022` job runs `pnpm tauri build`, re-checks the four version files against the release version, and runs the same no-dev-tooling marker check as the CI installers job. The NSIS `.exe`, the `.msi` and a `SHA256SUMS.txt` (uppercase hex, two spaces, filename per line) are staged as the release assets; a missing `.exe` or `.msi` fails the run.
3. **Publish.** A GitHub pre-release titled `Helios AI X.Y.Z -- Preview` is created (or, on a re-run, updated with `--clobber` uploads and corrected title/pre-release flags) with the setup `.exe`, the `.msi` and `SHA256SUMS.txt`, plus generated release notes behind an unsigned-build warning naming the source commit.

Manual releases run the same workflow from the Actions tab (`workflow_dispatch` with `bump` = `patch` | `minor` | `major` | `none`): `patch`/`minor`/`major` bump the higher of the file version and the latest tag, `none` releases the file version unchanged (tag only). Dispatching from any branch pushes the bump commit and tag to that branch.

Re-running a workflow run is safe: the resolver recognises a tag already created by the interrupted run (the tag sits on the bot commit whose parent is the re-run's HEAD, or directly on HEAD) and reports `alreadyReleased`, so nothing is bumped or tagged twice; the build and publish steps simply run again against that commit and release.

### Rapid merges and recovery

The `version` job takes about a minute, and the workflow serializes runs (concurrency group `release-master`, never cancelling in progress), so rapid merges queue up behind each other. If a second merge lands on `master` while the version job is running, that job's push of its bump commit can fail non-fast-forward: this is expected noise, not data loss — the branch still has the newer merge, and the pending run queued behind it recovers by resolving from the new branch tip, covering the batch. Only one run is kept pending per concurrency group: a pending run superseded by a newer merge is cancelled, and the surviving run releases the accumulated state in one bump+tag. Do not "recover" a superseded run by re-running it: re-running a finished or cancelled run checks out its original commit, and its version-job push will predictably fail non-fast-forward against whatever the surviving run already pushed (harmless, but not a recovery path — the surviving run is the recovery).

Re-running the surviving run itself is idempotent: the resolver detects a tag the interrupted run already created for the same HEAD (the tag sits on the bot commit whose parent is HEAD, or directly on HEAD), excludes such self tags when computing the latest tag, and reports the version already released, so the build and publish steps simply run again against that commit.

Before using `workflow_dispatch` manually, check the Actions queue first: dispatching while a master run is pending supersedes (cancels) that pending run, and the dispatch resolves from the branch tip at dispatch time — which may already include the queued merge. Likewise, check whether the version files already exceed the latest tag before choosing a bump kind; dispatching `none` from a state whose files are already ahead of the tag is the tag-only path, while a patch dispatch in that state bumps the file version again.

Partial failures recover without surgery: if the bump commit push succeeds but the tag push fails, the next merge's tag-only path (or a manual `workflow_dispatch` with `bump: none` from the branch tip) tags the already-bumped version and publishes the release. A version-job failure before any push changes nothing and the next merge simply re-resolves.

The release build does **not** wait for the CI gates: `release.yml` depends only on its own `version` job, not on the `frontend`, `rust` or `harness` jobs in `ci.yml`, which run on the same merge but independently. Merging broken-but-buildable code therefore publishes a Preview for it even if CI later goes red. Making a release conditional on green CI would need a `workflow_run`-triggered redesign (the release would then run after CI completes, outside the merge push), which this workflow deliberately does not do.

These are unsigned Preview builds: Windows SmartScreen will warn that the app is unrecognized. They are not signed updates and do not replace the signed preparation flow in `.github/workflows/prepare-release.yml`.

Requirements and caveats:

- Settings > Actions > General > Workflow permissions must allow the `GITHUB_TOKEN` read and write access; the workflow grants per-job permissions (`contents: write` to the `version` and `publish` jobs, read-only to `build`). Without write access the version job cannot push the bump commit or tag, and the publish job cannot create the release.
- Pushes made with the `GITHUB_TOKEN` do not trigger other workflows, so the bot bump does not start a second CI or release run — the build happens inside this same run, on the new commit.
- If branch protection is ever enabled on `master`, the `github-actions[bot]` pushes need a bypass (or protection rules that admit the bot), otherwise the bump and tag pushes will be rejected.
