//! Function similarity cases from the earlier TSED-based tests, checked against the current
//! metric (exact tree edit distance, `--threshold 0.8`). Small functions are included
//! (`min_lines`/`min_nodes` 1) so the snippets can stay short.

use similarity_ts::engine::{self, SearchOptions};
use std::fs;
use tempfile::tempdir;

const DEFAULT_THRESHOLD: f64 = 0.8;

/// Similar function pairs `(name, name, similarity)` among `files`, names sorted per pair.
fn similar_pairs(files: &[(&str, &str)], threshold: f64) -> Vec<(String, String, f64)> {
    let dir = tempdir().unwrap();
    for (name, code) in files {
        fs::write(dir.path().join(name), code).unwrap();
    }
    let root = dir.path().to_string_lossy().to_string();
    let sources = engine::discover_files(&[root], &["ts"], &[], &[]).unwrap();
    let mut parsed = engine::parse_files(&sources);
    engine::merge_value_ids(&mut parsed);
    let options =
        SearchOptions { threshold, min_lines: 1, min_nodes: 1, ..SearchOptions::default() };
    let (entries, matches, _) = engine::find_similar_functions(&parsed, &options);
    matches
        .iter()
        .map(|m| {
            let mut names =
                [entries[m.a].function.display_name(), entries[m.b].function.display_name()];
            names.sort();
            let [x, y] = names;
            (x, y, m.similarity)
        })
        .collect()
}

fn find(pairs: &[(String, String, f64)], a: &str, b: &str) -> Option<f64> {
    pairs.iter().find(|(x, y, _)| (x == a && y == b) || (x == b && y == a)).map(|p| p.2)
}

/// The similarity of `a` and `b`, printed for reference. 0 when the edit distance is at
/// least the size of the larger function (nothing in common worth keeping).
fn score(files: &[(&str, &str)], a: &str, b: &str) -> f64 {
    let similarity = find(&similar_pairs(files, 1e-9), a, b).unwrap_or(0.0);
    println!("{a} vs {b}: {:.1}%", similarity * 100.0);
    similarity
}

fn assert_not_reported(files: &[(&str, &str)], a: &str, b: &str) {
    let similarity = score(files, a, b);
    assert!(
        similarity < DEFAULT_THRESHOLD,
        "{a} vs {b} scored {:.1}%, expected below the default threshold",
        similarity * 100.0
    );
    assert_eq!(find(&similar_pairs(files, DEFAULT_THRESHOLD), a, b), None);
}

// Unrelated functions that the earlier metric scored 83-89%.

#[test]
fn ast_traversal_and_label_switch_are_not_similar() {
    let code1 = r#"
export function extractTokensFromAST(ast: any): string[] {
    const tokens: string[] = [];

    function traverse(node: any) {
        if (!node) return;

        if (node.type) {
            tokens.push(node.type);
        }

        if (Array.isArray(node)) {
            for (const child of node) {
                traverse(child);
            }
        } else if (typeof node === 'object') {
            for (const key in node) {
                if (key !== 'type' && node[key]) {
                    traverse(node[key]);
                }
            }
        }
    }

    traverse(ast);
    return tokens;
}
"#;
    let code2 = r#"
function getNodeLabel(node: TreeNode): string {
    switch (node.type) {
        case 'Identifier':
            return `ID:${node.name}`;
        case 'StringLiteral':
            return `STR:${node.value}`;
        case 'NumericLiteral':
            return `NUM:${node.value}`;
        case 'BooleanLiteral':
            return `BOOL:${node.value}`;
        case 'FunctionDeclaration':
        case 'FunctionExpression':
        case 'ArrowFunction':
            return 'FUNC';
        case 'MethodDefinition':
            return 'METHOD';
        case 'CallExpression':
            return 'CALL';
        case 'MemberExpression':
            return 'MEMBER';
        default:
            return node.type || 'UNKNOWN';
    }
}
"#;
    assert_not_reported(
        &[("a.ts", code1), ("b.ts", code2)],
        "extractTokensFromAST",
        "getNodeLabel",
    );
}

#[test]
fn cli_main_and_dynamic_programming_are_not_similar() {
    let code1 = r#"
async function main() {
    const args = parseArgs();
    const config = loadConfig();

    try {
        if (args.command === 'check') {
            const files = await findFiles(args.path);
            const results = await analyzeFiles(files);
            displayResults(results);
        } else if (args.command === 'compare') {
            const result = await compareFiles(args.file1, args.file2);
            console.log(result);
        }
    } catch (error) {
        console.error('Error:', error);
        process.exit(1);
    }
}
"#;
    let code2 = r#"
function computeChildrenAlignment(node1: TreeNode, node2: TreeNode): AlignmentResult {
    const children1 = node1.children || [];
    const children2 = node2.children || [];

    const matrix: number[][] = [];

    // Initialize matrix
    for (let i = 0; i <= children1.length; i++) {
        matrix[i] = [];
        for (let j = 0; j <= children2.length; j++) {
            if (i === 0 || j === 0) {
                matrix[i][j] = 0;
            }
        }
    }

    // Fill matrix using dynamic programming
    for (let i = 1; i <= children1.length; i++) {
        for (let j = 1; j <= children2.length; j++) {
            const similarity = computeSimilarity(children1[i-1], children2[j-1]);
            matrix[i][j] = Math.max(
                matrix[i-1][j],
                matrix[i][j-1],
                matrix[i-1][j-1] + similarity
            );
        }
    }

    return { score: matrix[children1.length][children2.length], alignment: matrix };
}
"#;
    assert_not_reported(&[("a.ts", code1), ("b.ts", code2)], "main", "computeChildrenAlignment");
}

#[test]
fn generic_traversal_does_not_match_a_specific_loop() {
    let code1 = r#"
function traverse(node: any) {
    if (!node) return;

    if (Array.isArray(node)) {
        for (const item of node) {
            traverse(item);
        }
    } else if (typeof node === 'object') {
        for (const key in node) {
            traverse(node[key]);
        }
    }
}
"#;
    let code2 = r#"
function calculateTotal(items: Item[]): number {
    let total = 0;

    for (const item of items) {
        if (item.price && item.quantity) {
            total += item.price * item.quantity;
        }
    }

    return total;
}
"#;
    assert_not_reported(&[("a.ts", code1), ("b.ts", code2)], "traverse", "calculateTotal");
}

#[test]
fn same_loop_shape_with_different_logic_is_not_similar() {
    let code1 = r#"
function findMax(numbers: number[]): number {
    let max = numbers[0];
    for (let i = 1; i < numbers.length; i++) {
        if (numbers[i] > max) {
            max = numbers[i];
        }
    }
    return max;
}
"#;
    let code2 = r#"
function countOccurrences(text: string, char: string): number {
    let count = 0;
    for (let i = 0; i < text.length; i++) {
        if (text[i] === char) {
            count++;
        }
    }
    return count;
}
"#;
    assert_not_reported(&[("a.ts", code1), ("b.ts", code2)], "findMax", "countOccurrences");
}

// Nested functions.

#[test]
fn parent_and_child_functions_are_never_paired() {
    let code = r#"
// Parent function
function parentFunction() {
    console.log("parent start");

    // Child arrow function
    const childArrow = () => {
        console.log("child arrow");
    };

    // Child function declaration
    function childFunction() {
        console.log("child function");
    }

    console.log("parent end");
}

// Similar to child but not nested
const similarToChild = () => {
    console.log("child arrow");
};

// Another similar function
function anotherSimilar() {
    console.log("child function");
}
"#;
    let pairs = similar_pairs(&[("test.ts", code)], 1e-9);
    assert_eq!(find(&pairs, "parentFunction", "childArrow"), None);
    assert_eq!(find(&pairs, "parentFunction", "childFunction"), None);

    let pairs = similar_pairs(&[("test.ts", code)], DEFAULT_THRESHOLD);
    assert_eq!(find(&pairs, "childArrow", "similarToChild"), Some(1.0));
    assert_eq!(find(&pairs, "childFunction", "anotherSimilar"), Some(1.0));
}

#[test]
fn nested_arrow_matches_standalone_copy_but_not_its_parent() {
    let code = r#"
const outerArrow = (x: number) => {
    // Nested arrow that would be similar if not parent-child
    const innerArrow = (y: number) => {
        return y * 2;
    };

    return innerArrow(x);
};

// Similar to innerArrow but not nested
const standaloneArrow = (z: number) => {
    return z * 2;
};
"#;
    let files = [("test.ts", code)];
    assert_eq!(find(&similar_pairs(&files, 1e-9), "outerArrow", "innerArrow"), None);

    let similarity = score(&files, "innerArrow", "standaloneArrow");
    assert!(similarity >= DEFAULT_THRESHOLD);
    assert!(
        find(&similar_pairs(&files, DEFAULT_THRESHOLD), "innerArrow", "standaloneArrow").is_some()
    );
}

#[test]
fn renamed_arrow_pipeline_matches_but_different_logic_does_not() {
    let code = r#"
// Arrow function 1
const processData = (data: number[]): number => {
    const filtered = data.filter(x => x > 0);
    const mapped = filtered.map(x => x * 2);
    return mapped.reduce((a, b) => a + b, 0);
};

// Arrow function 2 - similar logic
const handleData = (items: number[]): number => {
    const positive = items.filter(n => n > 0);
    const doubled = positive.map(n => n * 2);
    return doubled.reduce((acc, val) => acc + val, 0);
};

// Arrow function 3 - very different logic
const countData = (arr: number[]): number => {
    let count = 0;
    for (const item of arr) {
        count++;
    }
    return count;
};
"#;
    let files = [("test.ts", code)];
    let similarity = score(&files, "processData", "handleData");
    assert!(similarity >= DEFAULT_THRESHOLD);
    assert_not_reported(&files, "processData", "countData");
}
