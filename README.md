# similarity-ts

Finds duplicated and copy-pasted code in TypeScript/JavaScript projects: functions that are
copies or drifted copies of each other, and types (interfaces, type aliases, inline object
types) with the same shape. Written in Rust on top of the [oxc](https://oxc.rs) parser; a
31K-file monorepo is checked in about 7 seconds.

Forked from [mizchi/similarity](https://github.com/mizchi/similarity) and reduced to the
TypeScript/JavaScript tool, with a new function similarity engine (see
[docs/typescript-similarity.md](docs/typescript-similarity.md)).

## Install

```bash
git clone <this repository>
cd similarity
cargo install --path crates/similarity-ts
```

`cargo install similarity-ts` installs the upstream crates.io release, which does not include
the changes in this repository.

## Usage

```bash
similarity-ts .                      # functions and types in the current directory
similarity-ts src lib                # several paths
similarity-ts . --limit 20           # only the 20 most impactful groups
similarity-ts . --print              # include the code of every group member
similarity-ts . --no-types           # functions only
similarity-ts . --no-functions       # types only
similarity-ts . --threshold 0.85     # stricter: fewer "same pattern, different logic" matches
similarity-ts . --threshold 0.75     # looser: more heavily edited copies
similarity-ts . --fail-on-duplicates # exit code 1 if anything is found (CI)
```

## Output

Results are groups of functions that are all similar to each other, ranked by the lines you
would remove by keeping one copy. Paths are clickable in VSCode's terminal:

```
Group 3: 4 functions, 86.6-92.4% similar, ~315 duplicated lines
  src/components/orders-panel.tsx:22-135 OrdersPanel
  src/components/invoices-panel.tsx:22-121 InvoicesPanel  (92.4%)
  src/components/customers-panel.tsx:56-159 CustomersPanel  (89.1%)
  src/components/products-panel.tsx:24-134 ProductsPanel  (86.6%)
```

The first member is the representative. The percentage after each other member is its
similarity to the representative: the share of the larger function that is unchanged. A `~`
before a percentage marks an approximate score (functions over 2,500 syntax nodes).

Types are reported the same way:

```
Group 1: 3 types, 93.3-100.0% similar, up to 4 properties
  src/geometry.ts:3-8 Box (interface)
  src/canvas/layout.ts:12-17 Rect (type)  (100.0%)
  src/editor/selection.ts:40-45 Bounds (interface)  (93.3%)
```

## What is checked

- **Functions**: function declarations and expressions, arrow functions, class and object
  methods, callbacks (`useEffect(() => …)`, `it("…", () => …)`) and JSX handlers. Each is named
  from its context (`Store.load`, `onClick handler in Button`).
- **Types**: interfaces, type aliases and inline object types with at least 3 properties.
- **Skipped by default**:
  - functions under 5 lines or 50 syntax nodes;
  - test, story and fixture files (`*.test.*`, `*.spec.*`, `*.stories.*`, `__tests__/`,
    `tests/`, `fixtures/`, …), judged relative to the scanned directory;
  - generated, minified and bundled files.
- **Ignore comment**: `// similarity-ignore` directly above a function, type or class excludes
  it (`--show-ignored` lists them).

## Options

| Option | Default | Description |
|---|---|---|
| `-t, --threshold <0-1>` | 0.8 (functions), 0.87 (types) | Minimum similarity |
| `--type-threshold <0-1>` | 0.87 | Threshold for types (and classes) only |
| `-r, --rename-cost <0-1>` | 0.5 | Cost of a renamed identifier or changed literal, relative to a structural edit |
| `-m, --min-lines <n>` | 5 | Minimum function length in lines |
| `--min-tokens <n>` | 50 | Minimum function size in syntax tree nodes |
| `--min-properties <n>` | 3 | Minimum properties for a type to be compared |
| `--limit <n>` | 0 (all) | Show only the n most impactful groups |
| `-p, --print` | | Print the code of every group member |
| `--include-tests` | | Also check test, story and fixture files |
| `--include-generated` | | Also check generated, minified and bundled files |
| `--no-functions` / `--no-types` | | Check only types / only functions |
| `--exclude <pattern>` | | Skip paths matching a glob (repeatable) |
| `-e, --extensions <list>` | ts, tsx, js, jsx, mjs, cjs, mts, cts | File extensions to check (types: TypeScript files only) |
| `--filter-function <name>` | | Only groups with a function whose name contains `name` |
| `--filter-function-body <text>` | | Only groups with a function whose code contains `text` |
| `--fail-on-duplicates` | | Exit with code 1 when duplicates are found |
| `--stats` | | Print timing and comparison statistics to stderr |

Run `similarity-ts --help` for the full list, including the type comparison variants
(`--interfaces-only`, `--types-only`, `--type-literals-only`, `--allow-cross-kind`,
`--structural-weight`, `--naming-weight`, `--no-unified-types`, `--use-structure-comparison`).

### Classes

```bash
similarity-ts . --classes            # also compare classes
similarity-ts . --classes-only
```

Classes are compared by their properties and methods. Classes that `extends` or `implements`
something are skipped unless `--include-inheritance` / `--include-implements` is given.

### Partial overlaps (experimental)

```bash
similarity-ts ./src --experimental-overlap --overlap-min-window 8 --overlap-max-window 25
```

Looks for copied fragments inside larger functions by comparing sliding windows of syntax
subtrees. It uses the older TSED metric, is slow on large repositories and stops at the first
file with a parse error.

## How it works

1. Every file is parsed once with oxc. Each function becomes a syntax tree with one node per
   AST node. Operators are part of the node label; TypeScript types, `as`/`!` and formatting
   are ignored.
2. Two functions are compared with the exact tree edit distance (Zhang–Shasha):
   `similarity = 1 - distance / max(size)`. Deleting, inserting or changing a node costs 1; a
   renamed variable or changed literal costs `--rename-cost`.
3. An inverted index and cheap lower bounds skip every pair that provably cannot reach the
   threshold, so only a few thousand pairs get the full comparison, without missing matches.
4. Matches are grouped so that every member of a group is similar to every other member.

[docs/typescript-similarity.md](docs/typescript-similarity.md) explains the metric, the search
and how the defaults were measured.

## Using it with an AI assistant

The repository ships a Claude Code skill in
[.claude/skills/check-similarity-ts](.claude/skills/check-similarity-ts/SKILL.md). Without it,
a prompt like this works:

```
Run `similarity-ts . --limit 30` to find duplicated code. Read the reported groups, decide
which are real duplicates (not just the same pattern with different logic) and propose a
refactoring for each. Check `similarity-ts -h` for options.
```

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings \
  -A clippy::uninlined-format-args -A clippy::only-used-in-recursion   # as in CI
cargo run --release -p similarity-ts -- /path/to/project --stats

# Recall and background-match measurements on a real repository
cargo run --release -p similarity-ts --example eval_quality -- /path/to/project 400
# Random reported pairs in a similarity band, for manual review
cargo run --release -p similarity-ts --example sample_pairs -- /path/to/project 0.8 0.5 0.80 0.85 10
```

Prebuilt binaries: pushing a `v*` tag runs `.github/workflows/release.yaml`, which publishes
`similarity-ts-<tag>-<target>.tar.gz` archives for Linux x86_64 and macOS arm64 to GitHub
Releases.

## License

MIT
