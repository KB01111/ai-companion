# Contributing

Thanks for contributing. Please keep changes scoped to the issue or task at hand, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Prerequisites

- Node.js 22 (see `engines` in `package.json`) and pnpm 11.15.1, the version pinned by `packageManager` in `package.json` — enable it with Corepack (`corepack enable`) or install the same pnpm version.
- The Rust toolchain pinned in `src-tauri/rust-toolchain.toml` (Rust 1.95.0, with `rustfmt` and `clippy`).
- On Windows, run `./scripts/setup-protoc.ps1` in PowerShell before building, to configure the pinned `protoc` used by LanceDB (see the README setup section).

## Setup

```sh
pnpm install --frozen-lockfile
```

If you need the local agent harness, copy `services/harness/.env.example` to your local `.env` and fill in your own values. Never commit secrets, tokens, or keys (see `.gitignore` and [SECURITY.md](SECURITY.md)).

## Validate your changes

Run the checks that cover what you changed; the main ones are:

```sh
pnpm typecheck
pnpm lint
pnpm format:check
pnpm test
pnpm build
```

`package.json` defines further scripts (for example `pnpm lint:rust`, `pnpm test:rust`, `pnpm test:harness`, `pnpm test:release`, and `pnpm e2e`) — run the ones relevant to your change.

## Pull requests

Open pull requests against `master`. CI runs on GitHub-hosted runners; note that the desktop `installers` job in `.github/workflows/ci.yml` runs only on pushes to `master` and manual dispatch, not on pull requests (see [docs/ci.md](docs/ci.md)). The other CI jobs (update gateway, harness, frontend, Rust) gate pull requests.

Keep the diff minimal and scoped, describe what you changed and how you tested it, and do not commit secrets or machine-specific absolute paths.
