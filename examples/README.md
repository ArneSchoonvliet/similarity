# Examples

Small inputs for trying `similarity-ts`. Run the commands from the repository root.

## Functions

```bash
similarity-ts examples/specs/duplicate-functions.ts --min-lines 3 --min-tokens 20
```

Reports `processUserData` / `processCustomerData` (~90%) and `calculateUserAge` /
`calculateCustomerAge` (100%). `findMaxValue` / `getMaximumValue` is not reported: one uses an
index loop and the other `for...of`, so their structure differs (~56%). The lower
`--min-lines` / `--min-tokens` are needed because these functions are smaller than the defaults
(5 lines, 50 syntax nodes).

```bash
similarity-ts examples/specs/sample_project
```

Reports `ProductList.render` / `UserList.render` and `ProductService.updateProduct` /
`UserService.updateUser` across files.

## Types

```bash
similarity-ts examples/specs/duplicate-types.ts --no-functions
```

Reports `User` / `Customer` and `ApiResponse` / `ServiceResponse`.

More type inputs: `examples/specs/type-similarity/`, `examples/many_types.ts`,
`examples/specs/test_type_literals.ts`, `examples/specs/test_cross_type_comparison.ts`.

## Duplicate code blocks

```bash
similarity-ts examples/specs/duplicate-blocks.tsx --no-types
```

`OrdersTable` and `TicketList` do different things, but both contain the same fetch effect and
the same pagination footer. The effect is a function of its own and is reported under
functions; the footer (lines 60-77 and 125-142) is reported under "Duplicate Code Blocks".
