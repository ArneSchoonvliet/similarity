use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn test_functions_within_file() {
    let dir = tempdir().unwrap();
    let sample_path = dir.path().join("sample.ts");

    // Create a file with similar functions
    fs::write(
        &sample_path,
        r#"
export function calculateSum(numbers: number[]): number {
    if (numbers.length === 0) return 0;
    
    let total = 0;
    for (const num of numbers) {
        total += num;
    }
    
    return total;
}

export function computeTotal(values: number[]): number {
    if (values.length === 0) return 0;
    
    let sum = 0;
    for (const val of values) {
        sum += val;
    }
    
    return sum;
}
"#,
    )
    .unwrap();

    // These functions are smaller than the default minimum size
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("-t")
        .arg("0.8")
        .arg("--min-tokens")
        .arg("20")
        .assert()
        .success()
        .stdout(predicate::str::contains("Found 1 duplicate function group"))
        .stdout(predicate::str::contains("calculateSum"))
        .stdout(predicate::str::contains("computeTotal"))
        .stdout(predicate::str::contains("% similar"));
}

#[test]
fn test_functions_cross_file() {
    let dir = tempdir().unwrap();
    let file1 = dir.path().join("file1.ts");
    let file2 = dir.path().join("file2.ts");

    // Create first file
    fs::write(
        &file1,
        r#"
export function processData(items: any[]): number {
    let result = 0;
    // Process each item
    for (const item of items) {
        result += item.value;
    }
    // Return the result
    return result;
}
"#,
    )
    .unwrap();

    // Create second file with similar function
    fs::write(
        &file2,
        r#"
export function calculateTotal(elements: any[]): number {
    let total = 0;
    // Process each element
    for (const element of elements) {
        total += element.value;
    }
    // Return the total
    return total;
}
"#,
    )
    .unwrap();

    // Run the CLI with lower threshold
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("-t")
        .arg("0.6")
        .assert()
        .success()
        .stdout(predicate::str::contains("Checking 2 files for duplicates"));
}

#[test]
fn test_types_similarity() {
    let dir = tempdir().unwrap();
    let types_file = dir.path().join("types.ts");

    // Create a file with similar types
    fs::write(
        &types_file,
        r#"
interface User {
    id: string;
    name: string;
    email: string;
}

interface Person {
    id: string;
    name: string;
    email: string;
}

type UserData = {
    id: string;
    name: string;
    email: string;
};
"#,
    )
    .unwrap();

    // Run the CLI for types
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("--no-functions")
        .assert()
        .success()
        .stdout(predicate::str::contains("User"))
        .stdout(predicate::str::contains("Person"))
        .stdout(predicate::str::contains("UserData"))
        .stdout(predicate::str::contains("Found 1 similar type group covering 3 types"));
}

#[test]
fn test_default_command_runs_functions_and_types() {
    let dir = tempdir().unwrap();
    let test_file = dir.path().join("test.ts");

    // Create a file with both functions and types
    fs::write(
        &test_file,
        r#"
// Similar functions
export function add(a: number, b: number): number {
    // Add two numbers together
    const result = a + b;
    // Return the result
    return result;
}

export function sum(x: number, y: number): number {
    // Sum two numbers together  
    const result = x + y;
    // Return the result
    return result;
}

// Similar types
interface IUser {
    name: string;
    age: number;
}

interface IPerson {
    name: string;
    age: number;
}
"#,
    )
    .unwrap();

    // Run default (functions + types)
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("--min-lines")
        .arg("3")
        .arg("--min-properties")
        .arg("2")
        .assert()
        .success()
        .stdout(predicate::str::contains("Function Similarity"))
        .stdout(predicate::str::contains("Checking 1 files for duplicates"))
        .stdout(predicate::str::contains("Type Similarity"))
        .stdout(predicate::str::contains("IUser"))
        .stdout(predicate::str::contains("IPerson"));
}

#[test]
fn test_threshold_option() {
    let dir = tempdir().unwrap();
    let sample_path = dir.path().join("sample.ts");

    // Create functions with moderate similarity
    fs::write(
        &sample_path,
        r#"
export function processArray(arr: number[]): number {
    let result = 0;
    // Process each element
    for (let i = 0; i < arr.length; i++) {
        result += arr[i] * 2;
    }
    // Return the result
    return result;
}

export function handleList(list: number[]): number {
    let output = 0;
    // Process each element
    for (let j = 0; j < list.length; j++) {
        output += list[j] * 3;
    }
    // Return the output
    return output;
}
"#,
    )
    .unwrap();

    // With low threshold and no size penalty - should find similarity
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("--threshold")
        .arg("0.5")
        .arg("--min-tokens")
        .arg("20")
        .assert()
        .success()
        .stdout(predicate::str::contains("processArray"))
        .stdout(predicate::str::contains("handleList"));

    // With high threshold - should not find similarity
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .arg("--threshold")
        .arg("0.9")
        .arg("--min-tokens")
        .arg("20")
        .assert()
        .success()
        .stdout(predicate::str::contains("No duplicate functions found"));
}

#[test]
fn test_three_similar_functions_are_grouped_into_one_cluster() {
    let dir = tempdir().unwrap();
    let sample_path = dir.path().join("cluster.ts");

    fs::write(
        &sample_path,
        r#"
export function calculateSum(numbers: number[]): number {
    let total = 0;
    for (const number of numbers) {
        total += number;
    }
    return total;
}

export function computeTotal(values: number[]): number {
    let total = 0;
    for (const value of values) {
        total += value;
    }
    return total;
}

export function aggregateAmount(items: number[]): number {
    let total = 0;
    for (const item of items) {
        total += item;
    }
    return total;
}
"#,
    )
    .unwrap();

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(dir.path())
        .arg("--threshold")
        .arg("0.8")
        .arg("--min-lines")
        .arg("1")
        .arg("--min-tokens")
        .arg("20")
        .assert()
        .success()
        .stdout(predicate::str::contains("Found 1 duplicate function group covering 3 functions"))
        .stdout(predicate::str::contains("calculateSum"))
        .stdout(predicate::str::contains("computeTotal"))
        .stdout(predicate::str::contains("aggregateAmount"));
}

#[test]
fn test_multiple_paths() {
    let dir = tempdir().unwrap();
    let dir1 = dir.path().join("src");
    let dir2 = dir.path().join("lib");
    fs::create_dir(&dir1).unwrap();
    fs::create_dir(&dir2).unwrap();

    // Create files in different directories
    fs::write(
        dir1.join("utils.ts"),
        r#"
export function double(n: number): number {
    // Double the input
    const result = n * 2;
    // Return the result
    return result;
}
"#,
    )
    .unwrap();

    fs::write(
        dir2.join("helpers.ts"),
        r#"
export function twice(num: number): number {
    // Multiply by two
    const result = num * 2;
    // Return the result  
    return result;
}
"#,
    )
    .unwrap();

    // Run with multiple paths
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(&dir1)
        .arg(&dir2)
        .arg("-t")
        .arg("0.6")
        .assert()
        .success()
        .stdout(predicate::str::contains("Checking 2 files for duplicates"));
}

#[test]
fn test_ignores_node_modules() {
    let dir = tempdir().unwrap();
    let node_modules = dir.path().join("node_modules");
    fs::create_dir(&node_modules).unwrap();

    // Create files in node_modules (should be ignored)
    fs::write(
        node_modules.join("test.ts"),
        r#"
export function ignored() {
    return "This should be ignored";
}
"#,
    )
    .unwrap();

    // Create file in root (should be found)
    fs::write(
        dir.path().join("app.ts"),
        r#"
export function found() {
    return "This should be found";
}
"#,
    )
    .unwrap();

    // Run the CLI
    let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
    cmd.arg(dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("No duplicate functions found"));
}

const COPIED_FUNCTION: &str = r#"
export function summarizeOrders(orders: Order[]): Summary {
    const totals = new Map<string, number>();
    for (const order of orders) {
        if (order.status === "cancelled") {
            continue;
        }
        const current = totals.get(order.customerId) ?? 0;
        totals.set(order.customerId, current + order.amount);
    }
    const customers = [...totals.entries()].map(([id, amount]) => ({ id, amount }));
    customers.sort((a, b) => b.amount - a.amount);
    return { customers, count: customers.length };
}
"#;

#[test]
fn test_files_are_skipped_by_default_and_included_on_request() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("orders.spec.ts"), COPIED_FUNCTION).unwrap();
    fs::write(dir.path().join("orders-copy.spec.ts"), COPIED_FUNCTION).unwrap();

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(dir.path())
        .arg("--no-types")
        .assert()
        .success()
        .stdout(predicate::str::contains("Skipped 2 test/story/fixture file(s)"))
        .stdout(predicate::str::contains("No duplicate functions found"));

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(dir.path())
        .arg("--no-types")
        .arg("--include-tests")
        .assert()
        .success()
        .stdout(predicate::str::contains("Found 1 duplicate function group"))
        .stdout(predicate::str::contains("summarizeOrders"));
}

#[test]
fn test_project_inside_a_tests_directory_is_not_treated_as_tests() {
    let dir = tempdir().unwrap();
    let project = dir.path().join("tests").join("my-app");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("a.ts"), COPIED_FUNCTION).unwrap();
    fs::write(project.join("b.ts"), COPIED_FUNCTION).unwrap();

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(&project)
        .arg("--no-types")
        .assert()
        .success()
        .stdout(predicate::str::contains("Found 1 duplicate function group"));
}

#[test]
fn test_generated_files_are_skipped() {
    let dir = tempdir().unwrap();
    let generated = format!("// @generated by codegen. Do not edit.\n{COPIED_FUNCTION}");
    fs::write(dir.path().join("a.ts"), &generated).unwrap();
    fs::write(dir.path().join("b.ts"), &generated).unwrap();

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(dir.path())
        .arg("--no-types")
        .assert()
        .success()
        .stdout(predicate::str::contains("Skipped 2 generated or minified file(s)"))
        .stdout(predicate::str::contains("No duplicate functions found"));
}

#[test]
fn test_renamed_copy_is_found_but_different_logic_is_not() {
    let dir = tempdir().unwrap();
    // Renamed variables and a changed literal: still a duplicate.
    let renamed = COPIED_FUNCTION
        .replace("summarizeOrders", "summarizeInvoices")
        .replace("totals", "sums")
        .replace("current", "previous")
        .replace("\"cancelled\"", "\"void\"");
    // Same size, different logic.
    let different = r#"
export function renderReport(rows: Row[], options: Options): string {
    const lines: string[] = [];
    lines.push(`# ${options.title}`);
    for (const row of rows) {
        const label = row.label.padEnd(options.width, " ");
        lines.push(`${label} | ${row.value.toFixed(2)}`);
    }
    if (options.footer) {
        lines.push("", options.footer);
    }
    return lines.join("\n");
}
"#;
    fs::write(dir.path().join("orders.ts"), COPIED_FUNCTION).unwrap();
    fs::write(dir.path().join("invoices.ts"), renamed).unwrap();
    fs::write(dir.path().join("report.ts"), different).unwrap();

    Command::cargo_bin("similarity-ts")
        .unwrap()
        .arg(dir.path())
        .arg("--no-types")
        .assert()
        .success()
        .stdout(predicate::str::contains("Found 1 duplicate function group covering 2 functions"))
        .stdout(predicate::str::contains("summarizeInvoices"))
        .stdout(predicate::str::contains("renderReport").not());
}

#[test]
fn test_duplicate_blocks_are_reported_by_default_and_can_be_disabled() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("processors.ts"),
        r#"export function simpleProcessor(items: Item[]) {
  const output = [];
  for (let i = 0; i < items.length; i++) {
    if (items[i].value > 0) {
      output.push({
        id: items[i].id,
        value: items[i].value * 2,
        timestamp: new Date(),
      });
    }
  }
  return output;
}

export function batchProcessor(batches: Item[][]) {
  const allResults = [];
  for (const batch of batches) {
    const batchResults = [];
    for (let i = 0; i < batch.length; i++) {
      if (batch[i].value > 0) {
        batchResults.push({
          id: batch[i].id,
          value: batch[i].value * 2,
          timestamp: new Date(),
        });
      }
    }
    allResults.push(batchResults);
  }
  return allResults;
}
"#,
    )
    .unwrap();

    let run = |extra: &[&str]| {
        let mut cmd = Command::cargo_bin("similarity-ts").unwrap();
        cmd.arg(dir.path()).args(["--no-types", "--block-min-tokens", "40"]).args(extra);
        cmd.assert().success()
    };
    run(&[])
        .stdout(predicate::str::contains("No duplicate functions found!"))
        .stdout(predicate::str::contains("=== Duplicate Code Blocks ==="))
        .stdout(predicate::str::contains("Found 1 duplicate block group covering 2 blocks"))
        .stdout(predicate::str::contains("processors.ts:2-11 in simpleProcessor"))
        .stdout(predicate::str::contains("processors.ts:18-27 in batchProcessor"));
    run(&["--no-blocks"]).stdout(predicate::str::contains("Duplicate Code Blocks").not());
    // The old overlap flags are accepted and ignored.
    run(&["--experimental-overlap", "--overlap-min-window", "8"])
        .stdout(predicate::str::contains("Found 1 duplicate block group"));
}

/// `similarity-ts . | head` must not panic when the reader closes the pipe early.
#[cfg(unix)]
#[test]
fn test_closed_stdout_pipe_does_not_panic() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.ts"), "export function a(x: number) { return x + 1; }\n").unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_similarity-ts"))
        .arg(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Close the read end before anything is printed.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(output.status.signal(), Some(libc::SIGPIPE), "{:?}", output.status);
}
