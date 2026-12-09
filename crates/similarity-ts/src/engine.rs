//! Single-pass analysis pipeline.
//!
//! 1. Walk the input paths once.
//! 2. Parse every file once, in parallel, and extract everything the analyzers need: a
//!    full-fidelity syntax tree with its function units, type definitions and type literals.
//! 3. Run the searches on the extracted data. Nothing is re-read or re-parsed.

use crate::candidates::CandidateIndex;
use crate::syntax_tree::{self, FileTree, FunctionUnit};
use crate::ted::{
    preorder_distance_within, shared_full_labels, shared_labels, similarity_upper_bound,
    sketch_shared, tree_edit_distance, KindSketch, PostOrder, TedWorkspace, UnitProfile, UnitTree,
    SKETCH_BUCKETS,
};
use crate::type_extractor::TypeExtractor;
use crate::{TypeDefinition, TypeLiteralDefinition};
use ignore::WalkBuilder;
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub const DEFAULT_FUNCTION_EXTENSIONS: &[&str] =
    &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];
pub const DEFAULT_TYPE_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts"];

/// A file to analyze and which analyzers want it.
#[derive(Debug, Clone)]
pub struct SourceFile {
    pub path: PathBuf,
    pub for_functions: bool,
    pub for_types: bool,
    /// Test, story or fixture file (judged on the path below the scanned directory).
    pub is_test: bool,
    /// Named on the command line: analyzed even if it looks generated.
    pub explicit: bool,
}

/// Everything extracted from one file.
#[derive(Debug, Default)]
pub struct ParsedFile {
    pub path: PathBuf,
    pub for_functions: bool,
    pub for_types: bool,
    pub is_test: bool,
    /// `false` if the file could not be read or had parse errors (it is then skipped).
    pub ok: bool,
    /// Why the file looks generated or minified, if it does.
    pub generated: Option<&'static str>,
    pub tree: FileTree,
    pub units: Vec<FunctionUnit>,
    pub types: Vec<TypeDefinition>,
    pub type_literals: Vec<TypeLiteralDefinition>,
}

pub fn create_exclude_matcher(exclude_patterns: &[String]) -> Option<globset::GlobSet> {
    if exclude_patterns.is_empty() {
        return None;
    }

    let mut builder = globset::GlobSetBuilder::new();
    for pattern in exclude_patterns {
        // Add the pattern as-is
        if let Ok(glob) = globset::Glob::new(pattern) {
            builder.add(glob);
        }

        // If the pattern doesn't start with **, also add a **/ prefix version
        // This allows "tests/fixtures" to match "any/path/tests/fixtures"
        if !pattern.starts_with("**") {
            let prefixed = format!("**/{}", pattern);
            if let Ok(glob) = globset::Glob::new(&prefixed) {
                builder.add(glob);
            }

            // Also add a suffix version for matching files within the directory
            let suffixed = format!("{}/**", pattern.trim_end_matches('/'));
            if let Ok(glob) = globset::Glob::new(&suffixed) {
                builder.add(glob);
            }

            // And both prefix and suffix
            let both = format!("**/{}", suffixed);
            if let Ok(glob) = globset::Glob::new(&both) {
                builder.add(glob);
            }
        }
    }

    builder.build().ok()
}

/// Collect files under `paths` (respecting .gitignore), sorted and de-duplicated.
pub fn discover_files(
    paths: &[String],
    function_exts: &[&str],
    type_exts: &[&str],
    exclude_patterns: &[String],
) -> anyhow::Result<Vec<SourceFile>> {
    let exclude_matcher = create_exclude_matcher(exclude_patterns);
    let current_dir = std::env::current_dir().ok();
    let mut files = Vec::new();
    let mut visited = HashSet::new();

    let mut consider = |path: &Path, is_test: bool, explicit: bool, files: &mut Vec<SourceFile>| {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return;
        };
        let for_functions = function_exts.contains(&ext);
        let for_types = type_exts.contains(&ext);
        if !for_functions && !for_types {
            return;
        }
        if let Ok(canonical) = path.canonicalize() {
            if visited.insert(canonical) {
                files.push(SourceFile {
                    path: path.to_path_buf(),
                    for_functions,
                    for_types,
                    is_test,
                    explicit,
                });
            }
        }
    };

    for path_str in paths {
        let path = Path::new(path_str);

        if path.is_file() {
            // A file named explicitly is always analyzed, even a test or generated file.
            consider(path, false, true, &mut files);
        } else if path.is_dir() {
            // Walk the directory respecting .gitignore
            let walker = WalkBuilder::new(path)
                .follow_links(false)
                .git_ignore(true) // Respect .gitignore files
                .git_global(true) // Respect global gitignore
                .git_exclude(true) // Respect .git/info/exclude
                .build();

            for entry in walker {
                let entry = entry?;
                let entry_path = entry.path();
                // Symlinked files are followed (the walker itself does not follow links, so
                // linked directories are not entered); `consider` de-duplicates by real path.
                let is_file = entry
                    .file_type()
                    .is_some_and(|t| t.is_file() || (t.is_symlink() && entry_path.is_file()));
                if !is_file {
                    continue;
                }

                if let Some(ref matcher) = exclude_matcher {
                    // Check both the full path and the path relative to the current directory
                    if matcher.is_match(entry_path) {
                        continue;
                    }
                    if let Some(relative) =
                        current_dir.as_ref().and_then(|cwd| entry_path.strip_prefix(cwd).ok())
                    {
                        if matcher.is_match(relative) {
                            continue;
                        }
                    }
                }

                // Only the part below the scanned directory decides whether a file is a test:
                // a project checked out under ~/tests/ is not all tests.
                let below_root = entry_path.strip_prefix(path).unwrap_or(entry_path);
                consider(entry_path, is_test_file(below_root), false, &mut files);
            }
        } else {
            eprintln!("Path does not exist or is not accessible: {}", path_str);
        }
    }

    // Sort files for consistent output
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Test, story and fixture files. Duplication there is usually deliberate (readable,
/// self-contained tests), so they are skipped unless `--include-tests` is given.
/// `path` should be relative to the scanned directory.
pub fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if [".spec.", ".test.", ".stories.", ".story.", ".e2e.", ".fixture.", ".fixtures."]
        .iter()
        .any(|m| name.contains(m))
    {
        return true;
    }
    path.components().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some(
                "__tests__"
                    | "__mocks__"
                    | "__fixtures__"
                    | "tests"
                    | "test"
                    | "e2e"
                    | "fixtures"
                    | "cypress"
                    | "playwright"
            )
        )
    })
}

/// Read and parse all files in parallel, extracting functions and types in one pass.
pub fn parse_files(files: &[SourceFile]) -> Vec<ParsedFile> {
    files.par_iter().map(parse_file).collect()
}

fn parse_file(file: &SourceFile) -> ParsedFile {
    let mut parsed = ParsedFile {
        path: file.path.clone(),
        for_functions: file.for_functions,
        for_types: file.for_types,
        is_test: file.is_test,
        ..ParsedFile::default()
    };

    let content = match std::fs::read_to_string(&file.path) {
        Ok(content) => content,
        Err(e) => {
            eprintln!("Error reading {}: {}", file.path.display(), e);
            return parsed;
        }
    };
    if !file.explicit {
        parsed.generated = syntax_tree::looks_generated(&content);
    }

    let allocator = Allocator::default();
    let source_type = SourceType::from_path(&file.path).unwrap_or(SourceType::tsx());
    let ret = Parser::new(&allocator, &content, source_type).parse();
    if !ret.errors.is_empty() {
        // Files with parse errors are skipped silently.
        return parsed;
    }
    parsed.ok = true;

    if file.for_functions {
        let (tree, units) = syntax_tree::build(&ret.program, &content);
        parsed.tree = tree;
        parsed.units = units;
    }

    if file.for_types {
        let extractor =
            TypeExtractor::new(content.clone(), file.path.to_string_lossy().to_string());
        parsed.types = extractor.extract_types_from_program(&ret.program);
        parsed.type_literals = extractor.extract_type_literals_from_program(&ret.program);
    }

    parsed
}

/// Merge the per-file value tables (identifier names, literals) into one id space so units
/// from different files can be compared. Must run once before [`find_similar_functions`].
pub fn merge_value_ids(parsed: &mut [ParsedFile]) {
    // Index 0 of every table is "no value"; real values (even "") get ids from 1.
    let mut global_ids: HashMap<String, u32> = HashMap::new();
    for file in parsed.iter_mut() {
        let table = std::mem::take(&mut file.tree.values_table);
        if table.is_empty() {
            continue;
        }
        let map: Vec<u32> = table
            .into_iter()
            .enumerate()
            .map(|(local, value)| {
                if local == 0 {
                    return syntax_tree::NO_VALUE;
                }
                let next = global_ids.len() as u32 + 1;
                *global_ids.entry(value).or_insert(next)
            })
            .collect();
        for v in &mut file.tree.values {
            *v = map[*v as usize];
        }
    }
}

/// Options for the function search.
#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub threshold: f64,
    /// Cost of matching two nodes of the same kind with different values (0..=1).
    pub rename_cost: f32,
    pub min_lines: u32,
    /// Minimum number of syntax tree nodes.
    pub min_nodes: u32,
    pub include_generated: bool,
    /// Also compare functions in test, story and fixture files.
    pub include_tests: bool,
    /// Units larger than this (in nodes) are compared with the pre-order approximation
    /// instead of the exact tree edit distance (which is quadratic in memory).
    pub exact_size_limit: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            threshold: 0.8,
            rename_cost: 0.5,
            min_lines: 5,
            min_nodes: 50,
            include_generated: false,
            include_tests: false,
            exact_size_limit: 2500,
        }
    }
}

/// A function selected for comparison.
pub struct FunctionEntry<'a> {
    pub file: usize,
    pub unit: usize,
    pub function: &'a FunctionUnit,
}

impl FunctionEntry<'_> {
    fn tree<'p>(&self, parsed: &'p [ParsedFile]) -> UnitTree<'p> {
        let t = &parsed[self.file].tree;
        let r = self.function.root as usize..(self.function.root + self.function.size) as usize;
        UnitTree { labels: &t.labels[r.clone()], values: &t.values[r.clone()], sizes: &t.sizes[r] }
    }
}

/// A similar function pair (indices into the entry list, `a < b`).
#[derive(Debug, Clone, Copy)]
pub struct FunctionMatch {
    pub a: usize,
    pub b: usize,
    pub similarity: f64,
    /// Scored with the pre-order approximation (one of the units is very large).
    pub approximate: bool,
}

#[derive(Debug, Default)]
pub struct FunctionSearchStats {
    pub units: usize,
    pub functions: usize,
    pub generated_files_skipped: usize,
    pub test_files_skipped: usize,
    /// Pairs sharing an index prefix token (and within the size window).
    pub pairs_in_window: u64,
    pub after_label_bound: u64,
    pub after_preorder_bound: u64,
    pub exact_distances: u64,
    pub matches: usize,
    pub nested_matches_dropped: usize,
}

/// Kind sketches with buckets for the globally most common node kinds.
fn kind_sketches(profiles: &[UnitProfile]) -> Vec<KindSketch> {
    let mut totals: HashMap<u32, u64> = HashMap::new();
    for p in profiles {
        for &(label, count) in &p.label_counts {
            *totals.entry(label).or_insert(0) += u64::from(count);
        }
    }
    let mut common: Vec<(u32, u64)> = totals.into_iter().collect();
    common.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let buckets: HashMap<u32, usize> = common
        .iter()
        .take(SKETCH_BUCKETS - 1)
        .enumerate()
        .map(|(i, &(label, _))| (label, i))
        .collect();
    let bucket_of = |label: u32| buckets.get(&label).copied().unwrap_or(SKETCH_BUCKETS - 1);
    profiles.par_iter().map(|p| KindSketch::new(p, &bucket_of)).collect()
}

/// Find all function pairs (within and across files) with similarity `>= threshold`.
///
/// Pairs are only skipped when their similarity provably cannot reach the threshold:
/// the distance is at least the size difference (size window), at least what the shared
/// node labels allow (label bound) and at least the pre-order sequence edit distance.
/// Matches between functions nested inside other matching functions are dropped, since the
/// enclosing match already reports them.
pub fn find_similar_functions<'a>(
    parsed: &'a [ParsedFile],
    options: &SearchOptions,
) -> (Vec<FunctionEntry<'a>>, Vec<FunctionMatch>, FunctionSearchStats) {
    let mut stats = FunctionSearchStats::default();
    let mut entries = Vec::new();
    let mut entry_of: HashMap<(usize, usize), usize> = HashMap::new();
    for (file_idx, file) in parsed.iter().enumerate() {
        if !file.ok || !file.for_functions {
            continue;
        }
        stats.units += file.units.len();
        if !options.include_tests && file.is_test {
            stats.test_files_skipped += 1;
            continue;
        }
        if file.generated.is_some() && !options.include_generated {
            stats.generated_files_skipped += 1;
            continue;
        }
        for (unit_idx, unit) in file.units.iter().enumerate() {
            if unit.ignored
                || unit.line_count() < options.min_lines
                || unit.size < options.min_nodes
            {
                continue;
            }
            entry_of.insert((file_idx, unit_idx), entries.len());
            entries.push(FunctionEntry { file: file_idx, unit: unit_idx, function: unit });
        }
    }
    stats.functions = entries.len();

    let threshold = options.threshold;
    let rename_cost = options.rename_cost;
    let trees: Vec<UnitTree> = entries.iter().map(|e| e.tree(parsed)).collect();
    let profiles: Vec<UnitProfile> = trees.par_iter().map(|t| UnitProfile::new(*t)).collect();
    let sketches = kind_sketches(&profiles);
    let index = CandidateIndex::build(&trees, threshold, rename_cost);

    let is_nested = |a: &FunctionEntry, b: &FunctionEntry| -> bool {
        if a.file != b.file {
            return false;
        }
        let units = &parsed[a.file].units;
        let contains = |outer: usize, mut inner: usize| {
            while let Some(p) = units[inner].parent {
                if p as usize == outer {
                    return true;
                }
                inner = p as usize;
            }
            false
        };
        contains(a.unit, b.unit) || contains(b.unit, a.unit)
    };

    let counters: [AtomicU64; 4] = Default::default();
    #[derive(Default)]
    struct Scratch {
        post_a: PostOrder,
        post_b: PostOrder,
        ws: TedWorkspace,
        row: Vec<f32>,
        seen: Vec<u32>,
        candidates: Vec<usize>,
    }

    // Large units first: they are the most expensive, so rayon can balance the rest.
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(trees[i].len()));

    // One scratch per worker thread, reused by all its jobs: `seen` has a slot per function,
    // so allocating it per job (n / 64 jobs) would cost O(n^2). Each thread only locks its
    // own slot, so the locks are uncontended.
    let scratches: Vec<Mutex<Scratch>> =
        (0..rayon::current_num_threads().max(1)).map(|_| Mutex::default()).collect();

    let mut matches: Vec<FunctionMatch> = order
        .into_par_iter()
        .with_max_len(64)
        .map(|a| {
            let slot = rayon::current_thread_index().unwrap_or(0) % scratches.len();
            let mut guard = scratches[slot].lock().unwrap_or_else(|e| e.into_inner());
            let scratch = &mut *guard;
            if scratch.seen.len() != entries.len() {
                // Stamps are entry ids, so the array never needs resetting between jobs.
                scratch.seen = vec![u32::MAX; entries.len()];
            }
            let size_a = trees[a].len();
            // distance >= size difference, so similarity <= smaller / larger.
            let min_size = (threshold * size_a as f64 - 1e-6).ceil().max(0.0) as u32;
            let max_size = (size_a as f64 / threshold.max(1e-9) + 1e-6).floor() as u32;
            let mut candidates = std::mem::take(&mut scratch.candidates);
            index.candidates(a, min_size, max_size, &mut scratch.seen, a as u32, &mut candidates);

            let mut found = Vec::new();
            let mut local = [0u64; 4];
            let mut loaded_a = false;
            for &b in &candidates {
                local[0] += 1;
                let max = size_a.max(trees[b].len());
                // Cheapest bounds first: shared kinds (sketch, then exact) cap the score at
                // shared / max, since value matches are a subset of kind matches.
                let need = threshold * max as f64 - 1e-6;
                if (sketch_shared(&sketches[a], &sketches[b]) as f64) < need {
                    continue;
                }
                let shared = shared_labels(&profiles[a], &profiles[b]);
                if (shared as f64) < need {
                    continue;
                }
                let shared_full = shared_full_labels(&profiles[a], &profiles[b]);
                let bound = similarity_upper_bound(
                    size_a,
                    trees[b].len(),
                    shared,
                    shared_full,
                    rename_cost,
                );
                if f64::from(bound) < threshold - 1e-6 || is_nested(&entries[a], &entries[b]) {
                    continue;
                }
                local[1] += 1;

                let budget = ((1.0 - threshold) * max as f64) as f32 + 1e-3;
                let pre = preorder_distance_within(
                    trees[a],
                    trees[b],
                    rename_cost,
                    budget,
                    &mut scratch.row,
                );
                if pre > budget {
                    continue;
                }
                local[2] += 1;

                let (distance, approximate) = if max <= options.exact_size_limit {
                    local[3] += 1;
                    if !loaded_a {
                        scratch.post_a.load(trees[a]);
                        loaded_a = true;
                    }
                    scratch.post_b.load(trees[b]);
                    let d = tree_edit_distance(
                        &scratch.post_a,
                        &scratch.post_b,
                        rename_cost,
                        &mut scratch.ws,
                    );
                    (d, false)
                } else {
                    (pre, true)
                };
                let similarity = 1.0 - f64::from(distance) / max as f64;
                if similarity >= threshold {
                    found.push(FunctionMatch { a, b, similarity, approximate });
                }
            }
            scratch.candidates = candidates;
            for (c, v) in counters.iter().zip(local) {
                c.fetch_add(v, Ordering::Relaxed);
            }
            found
        })
        .flatten()
        .collect();

    let [window, after_label, after_pre, exact] = counters;
    stats.pairs_in_window = window.into_inner();
    stats.after_label_bound = after_label.into_inner();
    stats.after_preorder_bound = after_pre.into_inner();
    stats.exact_distances = exact.into_inner();

    // Drop matches whose functions sit inside two functions that already match each other.
    let matched: HashSet<(usize, usize)> = matches.iter().map(|m| (m.a, m.b)).collect();
    let ancestors = |e: usize| -> Vec<usize> {
        let entry = &entries[e];
        let units = &parsed[entry.file].units;
        let mut out = Vec::new();
        let mut cur = entry.unit;
        while let Some(p) = units[cur].parent {
            cur = p as usize;
            if let Some(&id) = entry_of.get(&(entry.file, cur)) {
                out.push(id);
            }
        }
        out
    };
    let before = matches.len();
    matches.retain(|m| {
        let (aa, ab) = (ancestors(m.a), ancestors(m.b));
        !aa.iter().any(|&x| ab.iter().any(|&y| matched.contains(&(x.min(y), x.max(y)))))
    });
    stats.nested_matches_dropped = before - matches.len();

    matches.sort_by_key(|m| (m.a, m.b));
    stats.matches = matches.len();
    (entries, matches, stats)
}

/// Simple wall-clock phase timer for `--stats`.
pub struct PhaseTimer {
    enabled: bool,
    start: Instant,
    last: Instant,
}

impl PhaseTimer {
    pub fn new(enabled: bool) -> Self {
        let now = Instant::now();
        PhaseTimer { enabled, start: now, last: now }
    }

    pub fn lap(&mut self, label: &str) {
        if self.enabled {
            let now = Instant::now();
            eprintln!(
                "[stats] {:<28} {:>8.2}s (total {:.2}s)",
                label,
                (now - self.last).as_secs_f64(),
                (now - self.start).as_secs_f64()
            );
            self.last = now;
        }
    }

    pub fn note(&self, message: &str) {
        if self.enabled {
            eprintln!("[stats] {}", message);
        }
    }
}
