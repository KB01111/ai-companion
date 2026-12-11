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

`pnpm notices:release` fails on any unresolved licence or version association in the production
dependency graph. Ordinary `pnpm notices` produces a deterministic inventory for internal development.
No unrecognized package may silently fall back to a template: missing cache entries, changed bytes
and empty notices fail ordinary generation too. All cached Rust build/dev/optional inventory entries
receive the same text validation as shipped dependencies, so there is no exemption hiding missing text.
