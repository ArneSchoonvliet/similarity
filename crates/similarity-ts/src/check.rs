#![allow(clippy::uninlined_format_args)]

use similarity_ts::blocks::{find_similar_blocks, Block, BlockOptions};
use similarity_ts::engine::{
    find_similar_functions, merge_value_ids, ParsedFile, PhaseTimer, SearchOptions,
};
use similarity_ts::groups::{build_groups, distinct_members, home_group_numbers, Group};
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
    /// Also report duplicate code blocks inside otherwise different functions.
    pub blocks: Option<BlockOptions>,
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
        let search = &opts.search;
        parsed
            .iter()
            .filter(|f| {
                f.ok && f.for_functions
                    && (search.include_tests || !f.is_test)
                    && (search.include_generated || f.generated.is_none())
            })
            .flat_map(|f| {
                // Only the functions carrying the directive, not everything nested inside them.
                f.units
                    .iter()
                    .filter(|u| u.ignored && u.parent.is_none_or(|p| !f.units[p as usize].ignored))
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
    let paths = PathDisplay::new();
    let function_member = |m: usize| {
        let entry = &entries[m];
        Member {
            file: &parsed[entry.file].path,
            start_line: entry.function.start_line,
            end_line: entry.function.end_line,
            name: entry.function.display_name(),
            filter_name: entry.function.display_name(),
        }
    };
    let mut group_count = report_groups(
        "function",
        build_groups(&pairs),
        &function_member,
        &|rep, m| approximate.get(&(rep.min(m), rep.max(m))) == Some(&true),
        opts,
        &paths,
    );

    if !ignored.is_empty() {
        println!("Ignored {} function(s) via similarity-ignore directive:", ignored.len());
        for (file, name, line) in ignored {
            println!("  {}:{} {}", file, line, name);
        }
    }

    if let Some(block_options) = &opts.blocks {
        println!("\n{}\n", "-".repeat(60));
        println!("=== Duplicate Code Blocks ===");
        let (block_matches, stats) = find_similar_blocks(parsed, block_options, &entries, &matches);
        timer.lap("block search");
        timer.note(&format!(
            "blocks: {} lists, {} seeds ({} capped buckets) -> {} identical runs -> {} below threshold, {} explained by function matches, {} nested -> {} matches",
            stats.lists,
            stats.seeds,
            stats.capped_buckets,
            stats.runs,
            stats.below_threshold,
            stats.explained_by_functions,
            stats.nested,
            stats.matches
        ));
        let mut ids: HashMap<Block, usize> = HashMap::new();
        let mut blocks: Vec<Block> = Vec::new();
        let mut id_of = |b: Block| {
            *ids.entry(b).or_insert_with(|| {
                blocks.push(b);
                blocks.len() - 1
            })
        };
        let pairs: Vec<(usize, usize, f64)> =
            block_matches.iter().map(|m| (id_of(m.a), id_of(m.b), m.similarity)).collect();
        let block_member = |m: usize| {
            let block = &blocks[m];
            let file = &parsed[block.file];
            let function = block.unit(parsed).map(|u| file.units[u as usize].display_name());
            Member {
                file: &file.path,
                start_line: block.start_line(parsed),
                end_line: block.end_line(parsed),
                name: match &function {
                    Some(name) => format!("in {name}"),
                    None => "at top level".to_string(),
                },
                filter_name: function.unwrap_or_default(),
            }
        };
        group_count += report_groups(
            "block",
            build_groups(&pairs),
            &block_member,
            &|_, _| false,
            opts,
            &paths,
        );
    }

    group_count
}

/// A reported function or block.
struct Member<'p> {
    file: &'p Path,
    start_line: u32,
    end_line: u32,
    /// Shown after the location.
    name: String,
    /// Matched by `--filter-function` (the function's name).
    filter_name: String,
}

impl Member<'_> {
    fn line_count(&self) -> u32 {
        self.end_line - self.start_line + 1
    }
}

/// Lines that could be removed by keeping a single copy: every member but the largest. When
/// the representative belongs to another group (and is counted there), every other member.
fn duplicated_lines<'p>(group: &Group, member: &dyn Fn(usize) -> Member<'p>) -> u32 {
    let lines: Vec<u32> = group.members.iter().map(|&m| member(m).line_count()).collect();
    let kept =
        if group.rep_in_other_group { lines[0] } else { lines.iter().max().copied().unwrap_or(0) };
    lines.iter().sum::<u32>() - kept
}

/// Filter, rank and print groups of functions or blocks (`noun`). Returns the number of groups.
fn report_groups<'p>(
    noun: &str,
    mut groups: Vec<Group>,
    member: &dyn Fn(usize) -> Member<'p>,
    approximate: &dyn Fn(usize, usize) -> bool,
    opts: &FunctionCheckOptions,
    paths: &PathDisplay,
) -> usize {
    // Optional filters: keep groups where any member matches.
    let mut contents: HashMap<PathBuf, Option<String>> = HashMap::new();
    groups.retain(|group| {
        group.members.iter().any(|&m| {
            let member = member(m);
            if let Some(filter) = opts.filter_function {
                if !member.filter_name.contains(filter.as_str()) {
                    return false;
                }
            }
            if let Some(filter) = opts.filter_function_body {
                let content = contents
                    .entry(member.file.to_path_buf())
                    .or_insert_with(|| fs::read_to_string(member.file).ok());
                let found = content.as_deref().is_some_and(|c| {
                    extract_lines_from_content(c, member.start_line, member.end_line)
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
        println!("\nNo duplicate {noun}s found!");
        return 0;
    }

    let impact: Vec<u32> = groups.iter().map(|g| duplicated_lines(g, member)).collect();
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

    let covered = distinct_members(&groups);
    let total_lines: u32 = impact.iter().sum();
    let home_group = home_group_numbers(&groups, &order);
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    println!(
        "\nFound {} duplicate {noun} group{} covering {} {noun}{} (~{} duplicated lines):",
        groups.len(),
        plural(groups.len()),
        covered,
        plural(covered),
        total_lines
    );
    println!("{}", "-".repeat(60));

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
            "\nGroup {}: {} {noun}s, {}, ~{} duplicated lines",
            rank + 1,
            group.members.len(),
            range,
            impact[g]
        );
        let rep = group.members[0];
        for (k, &m) in group.members.iter().enumerate() {
            let member = member(m);
            let location = format_function_output(
                &paths.relative(member.file),
                &member.name,
                member.start_line,
                member.end_line,
            );
            if k == 0 {
                match home_group.get(&m) {
                    Some(n) if group.rep_in_other_group => {
                        println!("  {}  (also in group {})", location, n)
                    }
                    _ => println!("  {}", location),
                }
            } else {
                let approx = if approximate(rep, m) { "~" } else { "" };
                println!("  {}  ({}{:.1}%)", location, approx, group.similarity_to_rep[k] * 100.0);
            }
        }
        if opts.print {
            for &m in &group.members {
                let member = member(m);
                show_function_code(
                    &paths.relative(member.file),
                    &member.name,
                    member.start_line,
                    member.end_line,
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
    groups.len()
}
