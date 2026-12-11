# Continuous integration

`.github/workflows/ci.yml` runs the update gateway, harness (including eval and lexical memory benchmark gates), frontend and Rust gates, then the release desktop tests (`pnpm e2e` and default-engine `pnpm e2e:harness`). By default every job runs on GitHub-hosted runners.

If the configured self-hosted runner is offline, select **Use GitHub-hosted runners for this run** in the CI workflow's **Run workflow** menu. This manual run leaves the repository runner labels intact. To validate a specific branch, select it in the menu or run `gh workflow run ci.yml --ref <branch> -F github_hosted=true`.

## Running CI on your own Windows machine

When hosted runners are not available (for example while the account's Actions billing is blocked), the same workflow can run on a self-hosted runner. Two repository variables (Settings > Secrets and variables > Actions > Variables) switch it:

| Variable           | Example                          | Effect                                                                                                                            |
| ------------------ | -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `CI_RUNNER`        | `["self-hosted","helios-local"]` | Runner labels for every CI job, as a JSON array. Delete it to use hosted runners again.                                           |
| `CARGO_BUILD_JOBS` | `8`                              | Parallel Rust compile jobs on the self-hosted machine. Ignored unless `CI_RUNNER` is set: hosted runners always use 2 for memory. |

The machine needs what the hosted images provide for this repository:

- Windows 11 with WebView2;
- Visual Studio C++ build tools and `rustup` (the toolchain in `src-tauri/rust-toolchain.toml` installs itself);
- PowerShell 7 (`pwsh`) and `tauri-driver` (`cargo install tauri-driver --locked`);
- Git for Windows, with `C:\Program Files\Git\bin` ahead of `System32` in the runner's `PATH`. `System32\bash.exe` is WSL, which strips the backslashes from Windows paths, so actions that run `bash` (such as `taiki-e/install-action`) fail. Hosted images put Git Bash first;
- Node.js and pnpm come from the workflow's setup steps.

Set up a runner:

1. Download the Windows x64 runner from [actions/runner releases](https://github.com/actions/runner/releases) and check its SHA-256 against the release notes.
2. Register it with `config.cmd --url https://github.com/KB01111/ai-companion --token <registration token> --labels helios-local --work C:\gh`. A token comes from Settings > Actions > Runners > New runner, or from `gh api -X POST repos/KB01111/ai-companion/actions/runners/registration-token --jq .token`.
3. Start `run.cmd` in your signed-in session, not as a service. The release desktop tests open real app windows. Start it from a shell whose `PATH` has Git Bash first. The runner passes its own environment to every job.

Keep the work folder short (`C:\gh`). WiX uses legacy Windows paths when it opens deeply nested installer resources. For a deep checkout, `HELIOS_PRIME_BUILD_RUNTIME` can point to a shorter verified Prime runtime directory on the same drive as the checkout.

While a CI run executes:

- the release desktop tests need Helios AI closed (a second launch would be handed to the running app);
- they open windows on the desktop, so leave them alone until the job ends (the tests treat outside input as interference).

The runner runs workflow code from pushes and pull requests with the signed-in user's rights. Only use it for this private repository, with collaborators you trust.
