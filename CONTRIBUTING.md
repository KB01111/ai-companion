# Contributing

Thanks for contributing. Please keep changes scoped to the issue or task at hand, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Prerequisites

<!-- coderabbit-ai-generated:v1 -->

<!-- coderabbit-ai-generated-section:v1:4a6b1626a0c53739f2489b354e8aba7a2d6b699551f28c493eb36a0c431a32c7 -->

- Node.js 22.19 or newer and pnpm 11.15.1, the version pinned by `packageManager` in `package.json` — enable it with Corepack (`corepack enable`) or install the same pnpm version.
- The Rust toolchain pinned in `src-tauri/rust-toolchain.toml` (Rust 1.95.0, with `rustfmt` and `clippy`).
- On Windows, run `./scripts/setup-protoc.ps1` in PowerShell before building, to configure the pinned `protoc` used by LanceDB (see the README setup section).

<!-- /coderabbit-ai-generated:v1 -->

## Setup

```sh
pnpm install --frozen-lockfile
```

<!-- coderabbit-ai-generated:v1 -->

<!-- coderabbit-ai-generated-section:v1:291110bdb29dfe6f8f12fef15cdfd15c4fda6a4449895774c49e003b88babb3e -->

To run the standalone harness, use Node.js 22.19 or newer. From `services/harness`, install dependencies with `npm ci --ignore-scripts`. Use `.env.example` as a reference and export the variables you need in the same shell before running `npm start`; the start command does not load `.env` automatically. Never commit secrets, tokens, or keys (see `.gitignore` and [SECURITY.md](SECURITY.md)).

<!-- /coderabbit-ai-generated:v1 -->

## Validate your changes

Run the checks that cover what you changed; the main ones are:

```sh
pnpm typecheck
pnpm lint
pnpm format:check
pnpm test
pnpm build
```

<!-- coderabbit-ai-generated:v1 -->

<!-- coderabbit-ai-generated-section:v1:8da72d74cbe5a60b2404094a15ebe7d45b7f022176a01b38044e9a8236193e5f -->

`package.json` defines further scripts (for example `pnpm lint:rust`, `pnpm test:rust`, `pnpm test:harness`, `pnpm test:release`, and `pnpm e2e`) — run the ones relevant to your change.

- Before running `pnpm test:harness`, install the separate harness dependencies from the repository root with `npm --prefix services/harness ci --ignore-scripts`.
- Before running `pnpm test:rust` on a fresh toolchain, [install cargo-nextest](https://nexte.st/docs/installation/pre-built-binaries/).

<!-- /coderabbit-ai-generated:v1 -->

## Pull requests

Open pull requests against `master`. CI runs on GitHub-hosted runners; note that the desktop `installers` job in `.github/workflows/ci.yml` runs only on pushes to `master` and manual dispatch, not on pull requests (see [docs/ci.md](docs/ci.md)). The other CI jobs (update gateway, harness, frontend, Rust) gate pull requests.

Keep the diff minimal and scoped, describe what you changed and how you tested it, and do not commit secrets or machine-specific absolute paths.
