//! Duplicate code blocks: runs of statements or JSX children that were copied into functions
//! that are otherwise different.
//!
//! The function search compares whole functions, so a 30-line block pasted into two unrelated
//! functions is invisible to it. This search finds such blocks:
//!
//! 1. Every statement and JSX child is hashed by its structure (node kinds, not names or
//!    literals). For every position in a [`SiblingList`](crate::syntax_tree::SiblingList), the
//!    shortest run starting there with at least `min_nodes` nodes is a *seed*.
//! 2. Seeds with equal hashes are structurally identical. Each pair is extended item by item
//!    while the structure stays identical. Only the leftmost seed pair of a run is extended,
//!    so every run is found once.
//! 3. A run is scored like functions, `1 - distance / size`, where the distance is the number
//!    of renamed identifiers and changed literals times `rename_cost`. The structure is
//!    identical, so this is an edit script and the score never overstates the similarity.
//! 4. Pairs already explained are dropped: blocks inside two matching functions, blocks that
//!    mostly consist of matching functions (`useEffect(() => ...)`), and pairs that overlap a
//!    larger pair on both sides (the same copy, seen from a nested list or a shifted
//!    alignment of repeated items).
//!
//! Blocks must have the same structure: a copy with an added or removed statement splits into
//! the identical runs around the edit, which are reported if each is large enough. Statements
//! repeated back to back in one block (`a(); a(); a();`) are repetition, not a copied block,
//! and are not reported.

use crate::engine::{FunctionEntry, FunctionMatch, ParsedFile};
use crate::syntax_tree::{FileTree, ListItem};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Options for the block search.
#[derive(Debug, Clone)]
pub struct BlockOptions {
    pub threshold: f64,
    /// Cost of a renamed identifier or changed literal (0..=1).
    pub rename_cost: f32,
    pub min_lines: u32,
    /// Minimum number of syntax tree nodes.
    pub min_nodes: u32,
    pub include_tests: bool,
    pub include_generated: bool,
}

impl Default for BlockOptions {
    fn default() -> Self {
        BlockOptions {
            threshold: 0.8,
            rename_cost: 0.5,
            min_lines: 8,
            min_nodes: 80,
            include_tests: false,
            include_generated: false,
        }
    }
}

/// A run of `len` consecutive items of one sibling list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Block {
    pub file: usize,
    /// Index into the file's `tree.lists`.
    pub list: usize,
    pub start: usize,
    pub len: usize,
}

impl Block {
    fn items<'p>(&self, parsed: &'p [ParsedFile]) -> &'p [ListItem] {
        &parsed[self.file].tree.lists[self.list].items[self.start..self.start + self.len]
    }

    pub fn start_line(&self, parsed: &[ParsedFile]) -> u32 {
        self.items(parsed)[0].start_line
    }

    pub fn end_line(&self, parsed: &[ParsedFile]) -> u32 {
        self.items(parsed)[self.len - 1].end_line
    }

    pub fn line_count(&self, parsed: &[ParsedFile]) -> u32 {
        self.end_line(parsed) - self.start_line(parsed) + 1
    }

    /// Innermost function unit containing the block, if any.
    pub fn unit(&self, parsed: &[ParsedFile]) -> Option<u32> {
        parsed[self.file].tree.lists[self.list].unit
    }

    /// The block's nodes in the file tree (sibling items are contiguous in pre-order).
    fn nodes(&self, parsed: &[ParsedFile]) -> Range<u32> {
        let items = self.items(parsed);
        let sizes = &parsed[self.file].tree.sizes;
        let last = items[items.len() - 1].node;
        items[0].node..last + sizes[last as usize]
    }
}

/// A similar pair of blocks.
#[derive(Debug, Clone, Copy)]
pub struct BlockMatch {
    pub a: Block,
    pub b: Block,
    pub similarity: f64,
}

#[derive(Debug, Default)]
pub struct BlockSearchStats {
    pub lists: usize,
    pub seeds: usize,
    /// Seed hashes shared by more pairs than are compared (only the first members are used).
    pub capped_buckets: usize,
    /// Structurally identical runs of at least `min_nodes` and `min_lines`.
    pub runs: usize,
    pub below_threshold: usize,
    pub explained_by_functions: usize,
    pub nested: usize,
    pub matches: usize,
}

/// More seeds with one hash than this are boilerplate; only the first ones are paired.
const MAX_BUCKET: usize = 500;
const HASH_BASE: u64 = 0x9E37_79B9_7F4A_7C15;

/// Structure hash of one item: node kinds and shape, not values.
fn item_hash(tree: &FileTree, node: u32) -> u64 {
    let range = node as usize..(node + tree.sizes[node as usize]) as usize;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (&label, &size) in tree.labels[range.clone()].iter().zip(&tree.sizes[range]) {
        h ^= (u64::from(label) << 32) | u64::from(size);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        h ^= h >> 29;
    }
    h
}

struct ListData<'p> {
    file: usize,
    list: usize,
    items: &'p [ListItem],
    hashes: Vec<u64>,
}

#[derive(Clone, Copy)]
struct Seed {
    hash: u64,
    list: u32,
    start: u32,
    len: u32,
}

/// Find similar blocks. `function_entries` and `function_matches` are the result of
/// [`find_similar_functions`](crate::engine::find_similar_functions) on the same files (with
/// merged value ids); blocks those matches already explain are not reported.
pub fn find_similar_blocks(
    parsed: &[ParsedFile],
    options: &BlockOptions,
    function_entries: &[FunctionEntry],
    function_matches: &[FunctionMatch],
) -> (Vec<BlockMatch>, BlockSearchStats) {
    let mut stats = BlockSearchStats::default();
    let min_nodes = u64::from(options.min_nodes.max(1));

    // 1. Lists worth searching, with their item hashes.
    let wanted: Vec<(usize, usize)> = parsed
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            f.ok && f.for_functions
                && (options.include_tests || !f.is_test)
                && (options.include_generated || f.generated.is_none())
        })
        .flat_map(|(file_idx, f)| {
            f.tree.lists.iter().enumerate().filter_map(move |(list_idx, list)| {
                let ignored = list.unit.is_some_and(|u| f.units[u as usize].ignored);
                let size: u64 =
                    list.items.iter().map(|it| u64::from(f.tree.sizes[it.node as usize])).sum();
                (!ignored && size >= min_nodes).then_some((file_idx, list_idx))
            })
        })
        .collect();
    let lists: Vec<ListData> = wanted
        .par_iter()
        .map(|&(file, list)| {
            let tree = &parsed[file].tree;
            let items = &tree.lists[list].items[..];
            ListData {
                file,
                list,
                items,
                hashes: items.iter().map(|it| item_hash(tree, it.node)).collect(),
            }
        })
        .collect();
    stats.lists = lists.len();

    // 2. Seeds: the shortest run of at least `min_nodes` nodes from every position.
    let mut seeds: Vec<Seed> = lists
        .par_iter()
        .enumerate()
        .flat_map_iter(|(id, list)| {
            let sizes: Vec<u64> = list
                .items
                .iter()
                .map(|it| u64::from(parsed[list.file].tree.sizes[it.node as usize]))
                .collect();
            let n = list.items.len();
            let mut prefix = vec![0u64; n + 1];
            let mut power = vec![1u64; n + 1];
            for k in 0..n {
                prefix[k + 1] = prefix[k].wrapping_mul(HASH_BASE).wrapping_add(list.hashes[k]);
                power[k + 1] = power[k].wrapping_mul(HASH_BASE);
            }
            let mut out = Vec::new();
            let mut segment_start = 0;
            while segment_start < n {
                // Segments are separated by barriers (function and class declarations).
                if list.items[segment_start].barrier {
                    segment_start += 1;
                    continue;
                }
                let mut end = segment_start;
                while end < n && !list.items[end].barrier {
                    end += 1;
                }
                let (mut j, mut sum) = (segment_start, 0u64);
                for i in segment_start..end {
                    while j < end && sum < min_nodes {
                        sum += sizes[j];
                        j += 1;
                    }
                    if sum < min_nodes {
                        break;
                    }
                    let hash = prefix[j].wrapping_sub(prefix[i].wrapping_mul(power[j - i]));
                    out.push(Seed { hash, list: id as u32, start: i as u32, len: (j - i) as u32 });
                    sum -= sizes[i];
                }
                segment_start = end;
            }
            out
        })
        .collect();
    stats.seeds = seeds.len();
    seeds.par_sort_unstable_by_key(|s| (s.hash, s.list, s.start));

    // 3. Pair seeds with equal hashes and extend them to maximal identical runs.
    let mut buckets: Vec<&[Seed]> =
        seeds.chunk_by(|x, y| x.hash == y.hash).filter(|b| b.len() > 1).collect();
    stats.capped_buckets = buckets.iter().filter(|b| b.len() > MAX_BUCKET).count();
    for bucket in &mut buckets {
        *bucket = &bucket[..bucket.len().min(MAX_BUCKET)];
    }
    let extended: Vec<Extended> = buckets
        .par_iter()
        .flat_map_iter(|bucket| {
            let mut out = Vec::new();
            for (k, p) in bucket.iter().enumerate() {
                for q in &bucket[k + 1..] {
                    match extend(p, q, &lists, parsed) {
                        Extended::Skip => {}
                        found => out.push(found),
                    }
                }
            }
            out
        })
        .collect();
    let mut runs = Vec::new();
    let mut repetition: HashMap<usize, Vec<Range<u32>>> = HashMap::new();
    for found in extended {
        match found {
            Extended::Run(a, b, size, renamed) => runs.push((a, b, size, renamed)),
            Extended::Repetition(block) => {
                repetition.entry(block.file).or_default().push(block.nodes(parsed))
            }
            Extended::Skip => {}
        }
    }
    // Merge each file's repetition regions into disjoint intervals.
    for regions in repetition.values_mut() {
        regions.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<u32>> = Vec::with_capacity(regions.len());
        for r in regions.drain(..) {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => merged.push(r),
            }
        }
        *regions = merged;
    }
    let in_one_repetition = |file: usize, x: &Range<u32>, y: &Range<u32>| {
        repetition.get(&file).is_some_and(|regions| {
            let i = regions.partition_point(|r| r.end <= x.start);
            regions
                .get(i)
                .is_some_and(|r| r.start <= x.start.min(y.start) && x.end.max(y.end) <= r.end)
        })
    };

    // 4. Size, score and explanation filters.
    let min_lines = options.min_lines;
    let mut candidates: Vec<(Block, Block, f64, u64)> = Vec::new();
    for (a, b, size, renamed) in runs {
        if size < min_nodes || a.line_count(parsed) < min_lines || b.line_count(parsed) < min_lines
        {
            continue;
        }
        stats.runs += 1;
        let similarity = 1.0 - f64::from(options.rename_cost) * renamed as f64 / size as f64;
        if similarity < options.threshold - 1e-9 {
            stats.below_threshold += 1;
            continue;
        }
        candidates.push((a, b, similarity, size));
    }
    // Largest first, so nested pairs come after the pairs containing them.
    candidates.sort_by(|x, y| y.3.cmp(&x.3).then((x.0, x.1).cmp(&(y.0, y.1))));

    let explain = FunctionExplanations::new(parsed, function_entries, function_matches);
    // Node ranges of the pairs handled so far, by (file of a, file of b).
    type RangePairs = Vec<(Range<u32>, Range<u32>)>;
    let mut seen: HashMap<(usize, usize), RangePairs> = HashMap::new();
    let mut matches = Vec::new();
    for (a, b, similarity, _) in candidates {
        let (ra, rb) = (a.nodes(parsed), b.nodes(parsed));
        let overlap = |x: &Range<u32>, y: &Range<u32>| x.start < y.end && y.start < x.end;
        // A pair overlapping a larger pair on both sides is the same copy, found again in a
        // nested list or at a shifted alignment of repeated items.
        // Blocks inside the repeated items of one run (`for` loops one after another) are the
        // repetition again, one level down.
        let nested = (a.file == b.file
            && (overlap(&ra, &rb) || in_one_repetition(a.file, &ra, &rb)))
            || seen.get(&(a.file, b.file)).is_some_and(|pairs| {
                pairs.iter().any(|(x, y)| {
                    (overlap(x, &ra) && overlap(y, &rb))
                        || (a.file == b.file && overlap(x, &rb) && overlap(y, &ra))
                })
            });
        seen.entry((a.file, b.file)).or_default().push((ra.clone(), rb.clone()));
        if nested {
            stats.nested += 1;
            continue;
        }
        if explain.inside_matching_functions(&a, &b)
            || explain.mostly_matching_functions(&a, &ra, &b, &rb)
        {
            stats.explained_by_functions += 1;
            continue;
        }
        matches.push(BlockMatch { a, b, similarity });
    }
    matches.sort_by_key(|m| (m.a, m.b));
    stats.matches = matches.len();
    (matches, stats)
}

enum Extended {
    /// Two blocks, their size in nodes and the number of differing values.
    Run(Block, Block, u64, u64),
    /// Items of one list that repeat the same structure one after another.
    Repetition(Block),
    Skip,
}

/// Extend a pair of seeds with equal hashes (`p` before `q`) to the maximal structurally
/// identical run.
fn extend(p: &Seed, q: &Seed, lists: &[ListData], parsed: &[ParsedFile]) -> Extended {
    let (la, lb) = (&lists[p.list as usize], &lists[q.list as usize]);
    let (pa, qb) = (p.start as usize, q.start as usize);
    let same_list = p.list == q.list;
    let repetition = |end: usize| {
        Extended::Repetition(Block { file: la.file, list: la.list, start: pa, len: end - pa })
    };
    if same_list && qb < pa + p.len as usize {
        // Overlapping equal windows of one list: the structure repeats with a period of
        // `qb - pa` items.
        return repetition(qb + q.len as usize);
    }
    // Only the leftmost seed pair of a run is extended.
    if pa > 0 && qb > 0 {
        let (x, y) = (pa - 1, qb - 1);
        if !la.items[x].barrier && !lb.items[y].barrier && la.hashes[x] == lb.hashes[y] {
            return Extended::Skip;
        }
    }
    let max_len = if same_list { qb - pa } else { usize::MAX };
    let mut len = 0;
    while len < max_len && pa + len < la.items.len() && qb + len < lb.items.len() {
        let (x, y) = (pa + len, qb + len);
        if la.items[x].barrier || lb.items[y].barrier || la.hashes[x] != lb.hashes[y] {
            break;
        }
        len += 1;
    }
    // In one list, a run that continues straight into the other copy is repetition.
    if same_list && (pa + len == qb || la.hashes[pa + len] == lb.hashes[qb]) {
        return repetition(qb + len);
    }

    // Verify the structure (hash collisions) and count differing values.
    let (ta, tb) = (&parsed[la.file].tree, &parsed[lb.file].tree);
    let (mut size, mut renamed) = (0u64, 0u64);
    let mut verified = 0;
    for k in 0..len {
        let (na, nb) = (la.items[pa + k].node as usize, lb.items[qb + k].node as usize);
        let n = ta.sizes[na] as usize;
        let (ra, rb) = (na..na + n, nb..nb + n);
        if tb.sizes[nb] as usize != n
            || ta.labels[ra.clone()] != tb.labels[rb.clone()]
            || ta.sizes[ra.clone()] != tb.sizes[rb.clone()]
        {
            break;
        }
        size += n as u64;
        renamed += ta.values[ra].iter().zip(&tb.values[rb]).filter(|(x, y)| x != y).count() as u64;
        verified += 1;
    }
    if verified == 0 {
        return Extended::Skip;
    }
    let a = Block { file: la.file, list: la.list, start: pa, len: verified };
    let b = Block { file: lb.file, list: lb.list, start: qb, len: verified };
    Extended::Run(a, b, size, renamed)
}

/// Function matches, indexed for explaining block pairs.
struct FunctionExplanations<'a> {
    parsed: &'a [ParsedFile],
    entry_of: HashMap<(usize, usize), usize>,
    matched: HashSet<(usize, usize)>,
    partners: HashMap<usize, Vec<usize>>,
    entries: &'a [FunctionEntry<'a>],
}

impl<'a> FunctionExplanations<'a> {
    fn new(
        parsed: &'a [ParsedFile],
        entries: &'a [FunctionEntry<'a>],
        matches: &[FunctionMatch],
    ) -> Self {
        let entry_of = entries.iter().enumerate().map(|(i, e)| ((e.file, e.unit), i)).collect();
        let mut partners: HashMap<usize, Vec<usize>> = HashMap::new();
        for m in matches {
            partners.entry(m.a).or_default().push(m.b);
            partners.entry(m.b).or_default().push(m.a);
        }
        let matched = matches.iter().map(|m| (m.a.min(m.b), m.a.max(m.b))).collect();
        FunctionExplanations { parsed, entry_of, matched, partners, entries }
    }

    /// Compared functions enclosing the block, innermost first.
    fn enclosing(&self, block: &Block) -> Vec<usize> {
        let units = &self.parsed[block.file].units;
        let mut out = Vec::new();
        let mut cur = block.unit(self.parsed);
        while let Some(u) = cur {
            if let Some(&e) = self.entry_of.get(&(block.file, u as usize)) {
                out.push(e);
            }
            cur = units[u as usize].parent;
        }
        out
    }

    /// Both blocks sit inside functions that match each other.
    fn inside_matching_functions(&self, a: &Block, b: &Block) -> bool {
        let (ea, eb) = (self.enclosing(a), self.enclosing(b));
        ea.iter().any(|&x| eb.iter().any(|&y| self.matched.contains(&(x.min(y), x.max(y)))))
    }

    /// Nodes of `block` covered by (outermost) functions inside it that match a function
    /// inside `other`.
    fn covered(
        &self,
        block: &Block,
        range: &Range<u32>,
        other: &Block,
        other_range: &Range<u32>,
    ) -> u64 {
        let units = &self.parsed[block.file].units;
        let first = units.partition_point(|u| u.root < range.start);
        let mut covered = 0u64;
        let mut covered_until = range.start;
        for (idx, unit) in units.iter().enumerate().skip(first) {
            if unit.root >= range.end {
                break;
            }
            if unit.root < covered_until {
                continue; // nested in a unit already counted
            }
            let Some(&e) = self.entry_of.get(&(block.file, idx)) else { continue };
            let explained = self.partners.get(&e).is_some_and(|ps| {
                ps.iter().any(|&p| {
                    let entry = &self.entries[p];
                    entry.file == other.file
                        && other_range.start <= entry.function.root
                        && entry.function.root < other_range.end
                })
            });
            if explained {
                covered += u64::from(unit.size);
                covered_until = unit.root + unit.size;
            }
        }
        covered
    }

    /// At least half of each block consists of functions that match each other.
    fn mostly_matching_functions(
        &self,
        a: &Block,
        ra: &Range<u32>,
        b: &Block,
        rb: &Range<u32>,
    ) -> bool {
        let half =
            |covered: u64, range: &Range<u32>| 2 * covered >= u64::from(range.end - range.start);
        half(self.covered(a, ra, b, rb), ra) && half(self.covered(b, rb, a, ra), rb)
    }
}
