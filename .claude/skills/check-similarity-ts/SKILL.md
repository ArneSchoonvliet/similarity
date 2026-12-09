---
name: check-similarity-ts
description: Detect duplicate TypeScript/JavaScript code using AST-based similarity analysis. Use when working with .ts/.tsx/.js/.jsx files and looking for code duplication or refactoring opportunities.
argument-hint: "[path] [--threshold 0.8] [--limit 30] [--print]"
allowed-tools: Bash(similarity-ts *) Bash(cargo run -p similarity-ts *) Read Grep Glob
paths: "**/*.ts,**/*.tsx,**/*.js,**/*.jsx"
---

# TypeScript/JavaScript Code Similarity Detection

## What to do

Run `similarity-ts` on the target project to detect duplicate functions and types, then analyze results and propose refactoring.

If `similarity-ts` is not installed, install the prebuilt binary from this repository's
GitHub Releases (Linux and macOS; it goes to `/usr/local/bin` when writable, otherwise
`~/.local/bin`):

```bash
curl -fsSL https://raw.githubusercontent.com/ArneSchoonvliet/similarity/main/install.sh | sh
```

On Windows: `irm https://raw.githubusercontent.com/ArneSchoonvliet/similarity/main/install.ps1 | iex`.
Do not use `cargo install similarity-ts`: the crates.io crate is the upstream version, with a
different metric and output.

## Step 1: Run similarity analysis

```bash
similarity-ts $ARGUMENTS
```

If no arguments given:

```bash
similarity-ts . --limit 30
```

Functions and types are both checked by default. Test, story, fixture, generated and bundled
files are skipped (add `--include-tests` / `--include-generated` to check them).

## Step 2: Analyze results

Results are groups of functions that are all similar to each other, ranked by duplicated lines:

```
Group 2: 4 functions, 86.6-92.4% similar, ~315 duplicated lines
  src/components/orders-panel.tsx:22-135 OrdersPanel
  src/components/invoices-panel.tsx:22-121 InvoicesPanel  (92.4%)
```

Percentages are the share of the larger function that is unchanged (tree edit distance; a renamed
variable or changed literal costs half a structural edit).

A second section, "Duplicate Code Blocks", lists statements or JSX pasted into functions that
are otherwise different (`path:start-end in FunctionName`). These usually become a shared
helper, hook or component.

### High-priority
- **95-100%**: copies. Extract a shared function/component, or delete the stale copy
- **85-95%**: drifted copies. Parameterize the differences
- **Type groups**: consolidate into one definition (or a shared base type)

### Check before refactoring (80-85%)
- Often real duplicates, but some are the same recurring pattern with different logic (e.g.
  handler skeletons). Read both before proposing a merge

### Acceptable
- Framework recipes that repeat by design (route loaders, tool handlers) when the logic differs
- Overloaded variants that differ only in types

## Step 3: Propose refactoring

For each high-priority group, show before/after code with concrete implementation. Use `--print`
to see the code of every member.

## Key Options

| Option | Description |
|--------|-------------|
| `--threshold <0-1>` | Function threshold (default 0.8; 0.85 = stricter, 0.75 = catches more edited copies) |
| `--type-threshold <0-1>` | Type threshold (default 0.87) |
| `--limit <n>` | Show only the n most impactful groups |
| `--print` | Show code for every group member |
| `--min-lines <n>` / `--min-tokens <n>` | Minimum function size (defaults 5 lines / 50 syntax nodes) |
| `--block-min-lines <n>` / `--block-min-tokens <n>` | Minimum code block size (defaults 8 lines / 80 syntax nodes) |
| `--no-blocks` | Don't report duplicate code blocks |
| `--min-properties <n>` | Minimum properties for types (default 3) |
| `--include-tests` | Also check test, story and fixture files |
| `--include-generated` | Also check generated/minified/bundled files |
| `--no-functions` / `--no-types` | Check only types / only functions |
| `--exclude <pattern>` | Skip matching paths |
| `--filter-function <name>` | Only groups containing a matching function name |
| `--fail-on-duplicates` | Exit code 1 if duplicates found |
| `--stats` | Timing and comparison statistics |

## Common TS/JS refactoring patterns

- **Similar components** that differ in labels/fields -> one component with props
- **Copied hooks** (`useXState`) -> generic hook
- **Data processing loops** with different field names -> generic mapper
- **API/tool handlers** with similar request/response logic -> shared helper
- **Duplicate interfaces** -> shared base interface with extensions
