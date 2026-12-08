## Project Goal

`similarity-ts` finds duplicated code in TypeScript/JavaScript projects: similar functions,
types (interfaces, type aliases, inline object types) and classes. This repository contains
only the TypeScript/JavaScript tool (one crate, `crates/similarity-ts`).

## Layout

```
crates/similarity-ts/
  src/main.rs          CLI (clap); type, class and overlap reports
  src/check.rs         function report (groups, filters, --print)
  src/types_report.rs  grouped type report
  src/engine.rs        file discovery, one parse per file, function search
  src/syntax_tree.rs   per-function syntax trees and unit naming (oxc Visit)
  src/ted.rs           Zhang–Shasha tree edit distance and the lower bounds
  src/candidates.rs    weighted prefix-filtering inverted index (exact candidates)
  src/groups.rs        groups of mutually similar items (no transitive chains)
  src/type_*.rs, unified_type_comparator.rs, structure_comparator.rs,
  typescript_structure_adapter.rs   type extraction and comparison
  src/class_*.rs       class extraction and comparison (--classes)
  src/overlap_detector.rs, subtree_fingerprint.rs, tsed.rs, apted.rs, parser.rs,
  function_extractor.rs, tree.rs    --experimental-overlap (older TSED metric)
  examples/eval_quality.rs   recall / background-match measurement on a real repository
  examples/sample_pairs.rs   random reported pairs in a similarity band, for manual review
docs/typescript-similarity.md   how the function metric, search and defaults work
examples/                       small inputs for trying the CLI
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
- Before pushing, run what `.github/workflows/rust.yaml` runs:

  ```bash
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings \
    -A clippy::uninlined-format-args -A clippy::only-used-in-recursion
  cargo test --workspace
  cargo build --workspace --release
  ```
