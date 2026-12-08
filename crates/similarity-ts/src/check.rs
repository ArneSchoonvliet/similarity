#![allow(clippy::uninlined_format_args)]

use similarity_ts::engine::{
    find_similar_functions, merge_value_ids, FunctionEntry, ParsedFile, PhaseTimer, SearchOptions,
};
use similarity_ts::groups::{build_groups, Group};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Extract lines from file content within the specified range
fn extract_lines_from_content(content: &str, start_line: u32, end_line: u32) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let start_idx = (start_line.saturating_sub(1)) as usize;
    let end_idx = std::cmp::min(end_line as usize, lines.len());

    if start_idx >= lines.len() {
        return String::new();
    }

    lines[start_idx..end_idx].join("\n")
}

/// Format function output in VSCode-compatible format
fn format_function_output(
    file_path: &str,
    function_name: &str,
    start_line: u32,
    end_line: u32,
) -> String {
    format!("{}:{}-{} {}", file_path, start_line, end_line, function_name)
}

/// Display code content for a function
fn show_function_code(file_path: &str, function_name: &str, start_line: u32, end_line: u32) {
    match fs::read_to_string(file_path) {
        Ok(content) => {
            let code = extract_lines_from_content(&content, start_line, end_line);
            println!(
                "\n\x1b[36m--- {}:{} (lines {}-{}) ---\x1b[0m",
                file_path, function_name, start_line, end_line
            );
            println!("{}", code);
        }
        Err(e) => {
            eprintln!("Error reading file {}: {}", file_path, e);
        }
    }
}

struct PathDisplay {
    current_dir: Option<PathBuf>,
}

impl PathDisplay {
    fn new() -> Self {
        PathDisplay { current_dir: std::env::current_dir().ok() }
    }

    fn relative(&self, path: &Path) -> String {
        let path = path.strip_prefix(".").unwrap_or(path);
        match &self.current_dir {
            Some(cwd) => path.strip_prefix(cwd).unwrap_or(path).to_string_lossy().to_string(),
            None => path.to_string_lossy().to_string(),
        }
    }
}

/// Options for the function similarity check.
pub struct FunctionCheckOptions<'a> {
    pub search: SearchOptions,
    pub print: bool,
    pub filter_function: Option<&'a String>,
    pub filter_function_body: Option<&'a String>,
    pub show_ignored: bool,
    /// Show only the N most impactful groups (0 = all).
    pub limit: usize,
}

/// Lines that could be removed by keeping a single copy: every member but the largest.
fn duplicated_lines(group: &Group, entries: &[FunctionEntry]) -> u32 {
    let lines: Vec<u32> = group.members.iter().map(|&m| entries[m].function.line_count()).collect();
    lines.iter().sum::<u32>() - lines.iter().max().copied().unwrap_or(0)
}

/// Find and report similar functions (within and across files) in already parsed files.
pub fn check_functions(
    parsed: &mut [ParsedFile],
    opts: &FunctionCheckOptions,
    timer: &mut PhaseTimer,
) -> usize {
    let file_count = parsed.iter().filter(|f| f.for_functions).count();
    if file_count == 0 {
        println!("No TypeScript/JavaScript files found in the specified paths.");
        return 0;
    }

    println!("Checking {} files for duplicates...", file_count);

    let ignored: Vec<(String, String, u32)> = if opts.show_ignored {
        parsed
            .iter()
            .filter(|f| f.ok && f.for_functions)
            .flat_map(|f| {
                f.units
                    .iter()
                    .filter(|u| u.ignored)
                    .map(|u| (f.path.display().to_string(), u.display_name(), u.start_line))
            })
            .collect()
    } else {
        Vec::new()
    };

    merge_value_ids(parsed);
    let parsed: &[ParsedFile] = parsed;
    let (entries, matches, stats) = find_similar_functions(parsed, &opts.search);
    timer.lap("function search");
    timer.note(&format!(
        "function units: {}, compared: {}, generated files skipped: {}",
        stats.units, stats.functions, stats.generated_files_skipped
    ));
    timer.note(&format!(
        "pairs: {} in size window -> {} after label bound -> {} after pre-order bound -> {} exact distances -> {} matches ({} nested dropped)",
        stats.pairs_in_window,
        stats.after_label_bound,
        stats.after_preorder_bound,
        stats.exact_distances,
        stats.matches,
        stats.nested_matches_dropped
    ));

    if stats.test_files_skipped > 0 {
        println!(
            "Skipped {} test/story/fixture file(s) (use --include-tests to check them)",
            stats.test_files_skipped
        );
    }
    if stats.generated_files_skipped > 0 {
        println!(
            "Skipped {} generated or minified file(s) (use --include-generated to check them)",
            stats.generated_files_skipped
        );
    }

    let approximate: HashMap<(usize, usize), bool> =
        matches.iter().map(|m| ((m.a, m.b), m.approximate)).collect();
    let pairs: Vec<(usize, usize, f64)> =
        matches.iter().map(|m| (m.a, m.b, m.similarity)).collect();
    let mut groups = build_groups(&pairs);

    // Optional filters: keep groups where any member matches.
    let mut contents: HashMap<PathBuf, Option<String>> = HashMap::new();
    groups.retain(|group| {
        group.members.iter().any(|&m| {
            let entry = &entries[m];
            if let Some(filter) = opts.filter_function {
                if !entry.function.display_name().contains(filter.as_str()) {
                    return false;
                }
            }
            if let Some(filter) = opts.filter_function_body {
                let path = &parsed[entry.file].path;
                let content =
                    contents.entry(path.clone()).or_insert_with(|| fs::read_to_string(path).ok());
                let found = content.as_deref().is_some_and(|c| {
                    extract_lines_from_content(
                        c,
                        entry.function.start_line,
                        entry.function.end_line,
                    )
                    .contains(filter.as_str())
                });
                if !found {
                    return false;
                }
            }
            true
        })
    });

    if groups.is_empty() {
        println!("\nNo duplicate functions found!");
    } else {
        let impact: Vec<u32> = groups.iter().map(|g| duplicated_lines(g, &entries)).collect();
        let mut order: Vec<usize> = (0..groups.len()).collect();
        order.sort_by(|&x, &y| {
            impact[y]
                .cmp(&impact[x])
                .then(
                    groups[y]
                        .max_similarity()
                        .partial_cmp(&groups[x].max_similarity())
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(groups[x].members.cmp(&groups[y].members))
        });

        let functions: usize = groups.iter().map(|g| g.members.len()).sum();
        let total_lines: u32 = impact.iter().sum();
        println!(
            "\nFound {} duplicate group{} covering {} functions (~{} duplicated lines):",
            groups.len(),
            if groups.len() == 1 { "" } else { "s" },
            functions,
            total_lines
        );
        println!("{}", "-".repeat(60));

        let paths = PathDisplay::new();
        let shown = if opts.limit > 0 { opts.limit.min(order.len()) } else { order.len() };
        for (rank, &g) in order.iter().take(shown).enumerate() {
            let group = &groups[g];
            let (lo, hi) = (group.min_similarity() * 100.0, group.max_similarity() * 100.0);
            let range = if (hi - lo).abs() < 0.05 {
                format!("{:.1}% similar", hi)
            } else {
                format!("{:.1}-{:.1}% similar", lo, hi)
            };
            println!(
                "\nGroup {}: {} functions, {}, ~{} duplicated lines",
                rank + 1,
                group.members.len(),
                range,
                impact[g]
            );
            let rep = group.members[0];
            for (k, &m) in group.members.iter().enumerate() {
                let entry = &entries[m];
                let location = format_function_output(
                    &paths.relative(&parsed[entry.file].path),
                    &entry.function.display_name(),
                    entry.function.start_line,
                    entry.function.end_line,
                );
                if k == 0 {
                    println!("  {}", location);
                } else {
                    let approx = if approximate.get(&(rep.min(m), rep.max(m))) == Some(&true) {
                        "~"
                    } else {
                        ""
                    };
                    println!(
                        "  {}  ({}{:.1}%)",
                        location,
                        approx,
                        group.similarity_to_rep[k] * 100.0
                    );
                }
            }
            if opts.print {
                for &m in &group.members {
                    let entry = &entries[m];
                    show_function_code(
                        &paths.relative(&parsed[entry.file].path),
                        &entry.function.display_name(),
                        entry.function.start_line,
                        entry.function.end_line,
                    );
                }
            }
        }
        if shown < order.len() {
            println!(
                "\n... {} more group(s) not shown (use --limit 0 to show all)",
                order.len() - shown
            );
        }
    }

    if !ignored.is_empty() {
        println!("Ignored {} function(s) via similarity-ignore directive:", ignored.len());
        for (file, name, line) in ignored {
            println!("  {}:{} {}", file, line, name);
        }
    }

    groups.len()
}
