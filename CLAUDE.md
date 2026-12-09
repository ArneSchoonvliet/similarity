## Project Goal

`similarity-ts` finds duplicated code in TypeScript/JavaScript projects: similar functions,
code blocks pasted into otherwise different functions, types (interfaces, type aliases, inline
object types) and classes. This repository contains
only the TypeScript/JavaScript tool (one crate, `crates/similarity-ts`).

## Layout

```
crates/similarity-ts/
  src/main.rs          CLI (clap); type and class reports
  src/check.rs         function and code block reports (groups, filters, --print)
  src/types_report.rs  grouped type report
  src/engine.rs        file discovery, one parse per file, function search
  src/syntax_tree.rs   per-function syntax trees, unit naming, statement/JSX lists (oxc Visit)
  src/ted.rs           Zhang–Shasha tree edit distance and the lower bounds
  src/candidates.rs    weighted prefix-filtering inverted index (exact candidates)
  src/blocks.rs        duplicate code blocks (structure-hashed runs of statements/JSX)
  src/groups.rs        groups of mutually similar items (no transitive chains)
  src/type_*.rs, unified_type_comparator.rs, structure_comparator.rs,
  typescript_structure_adapter.rs   type extraction and comparison
  src/class_*.rs       class extraction and comparison (--classes)
  examples/eval_quality.rs   recall / background-match measurement on a real repository
  examples/sample_pairs.rs   random reported pairs in a similarity band, for manual review
docs/typescript-similarity.md   how the function metric, search and defaults work
examples/                       small inputs for trying the CLI
install.sh, install.ps1         install the release binary (Linux/macOS, Windows)
flake.nix                       Nix package (built from source), overlay and dev shell
.github/workflows/release.yaml  builds, tests and publishes release binaries for `v*` tags
```

## Function similarity: rules

- The metric is `1 - tree_edit_distance / max(size)` on full syntax trees (`ted.rs`). Do not
  add size penalties; missing or added code already costs its size.
- The search must stay exact: every pruning step (`candidates.rs`, the bounds in `ted.rs`) may
  only skip pairs that provably cannot reach the threshold.
- When changing the distance, costs or bounds, keep the tests in `ted.rs` and
  `candidates.rs` passing (agreement with the reference implementation, bounds never exceed
  the true similarity, no missed candidate pairs) and re-check recall and the background
  match rate with
  `cargo run --release -p similarity-ts --example eval_quality -- <repo>`.

## Development

- Rust, cargo workspace with a single member. oxc_parser for parsing, rayon for parallelism,
  clap for the CLI.
- With Nix, `nix develop` provides cargo, clippy and rustfmt. The flake builds from
  `Cargo.lock` with no extra hashes; `nix flake check` builds it and runs the tests.
- Before pushing, run what `.github/workflows/rust.yaml` runs:

  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings \
    -A clippy::uninlined-format-args -A clippy::only-used-in-recursion
  cargo test --workspace
  cargo build --workspace --release
  ```

## Releasing

1. Set the version in `crates/similarity-ts/Cargo.toml` (run `cargo check` to update
   `Cargo.lock`) and move the `[Unreleased]` entries in `CHANGELOG.md` under
   `## [X.Y.Z] - <date>`; the release notes are taken from that section. Merge to `main`.
2. Tag the merge commit and push the tag: `git tag vX.Y.Z && git push <remote> vX.Y.Z`.
3. The Release workflow builds the five targets, runs each binary and both install scripts,
   publishes the GitHub Release with `SHA256SUMS.txt`, then installs it once more on Linux,
   macOS and Windows. It refuses a tag that does not match the crate version. Tags with a `-`
   (`v0.7.0-rc.1`) become pre-releases, which `latest` skips.
