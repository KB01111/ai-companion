# Pinned notice sources

`sources.json` maps exact package versions to immutable upstream source files and their SHA-256.
Files are named by their content hashes and are checked before inclusion. Rust source revisions
come from the published crate's `.cargo_vcs_info.json`; npm revisions come from release metadata.
Generation reads this committed cache without fetching network content. Updating a source requires
reviewing the version association, original upstream bytes and provenance together.

Twenty-four of the original twenty-six omissions are resolved against exact source revisions or
an explicitly incorporated standard licence. The selectors crate's exact `lib.rs` header incorporates
the Mozilla Public License 2.0; only that header is extracted from the cached source file, followed
by the authoritative Mozilla MPL 2.0 text.

Two production packages retain explicit public-distribution gates:

- `react-remove-scroll-bar@2.3.8`: npm `gitHead` b3b1287aad81def2e2ae707274b74531b61ddbaf
  returns GitHub 422 / raw-source 404, and tags `v2.3.8` and `2.3.8` do not exist. The upstream
  licence was added at commit 7301c160fda44cb8cf2b9fdfde61efad35736196 on 2025-05-21,
  after npm publication in December 2024. That immutable copyright and permission notice is included,
  with the association limitation visible in the generated notices. Upstream must verify release attribution.
- `use-composed-ref@1.4.0`: npm `gitHead` ea2c9d969f2f90a349f4c99338b806423824cea2
  is accessible, but its full tree, three-line README, package manifest, published package and
  upstream `LICENSE` history contain no copyright notice or licence file. The manifest declares MIT.
  The authoritative SPDX MIT permission template is included at its pinned source revision, with its
  placeholders preserved as a template. It is explicitly **not** a supplied package copyright notice.
  Upstream/owner must supply or verify the applicable attribution; no author or year was invented.

`pnpm notices:release` fails on both unresolved associations. Ordinary `pnpm notices` supports
internal development and produces a deterministic inventory with these limits explicitly marked.
No unrecognized package may silently fall back to a template: missing cache entries, changed bytes
and empty notices fail ordinary generation too. All cached Rust build/dev/optional inventory entries
receive the same text validation as shipped dependencies, so there is no exemption hiding missing text.
