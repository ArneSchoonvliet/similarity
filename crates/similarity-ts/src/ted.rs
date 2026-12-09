//! Tree edit distance between function units, and cheap lower bounds for pruning.
//!
//! Costs: deleting or inserting a node costs 1. Matching two nodes costs 0 if kind and value
//! are equal, `rename_cost` if only the value differs (renamed identifier, changed literal)
//! and 1 if the kind differs.
//!
//! The similarity of two units is `1 - distance / max(size1, size2)`: the share of the larger
//! function that does not need to change. Unlike the previous top-down approximation, this is
//! the real (Zhang–Shasha) tree edit distance, so code that is missing or added is always
//! charged, wrapping code in a block only costs the wrapper, and no size penalties are needed.

/// A function unit: a pre-order slice of a file tree.
#[derive(Clone, Copy)]
pub struct UnitTree<'a> {
    pub labels: &'a [u32],
    pub values: &'a [u32],
    pub sizes: &'a [u32],
}

impl UnitTree<'_> {
    pub fn len(&self) -> usize {
        self.labels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }
}

/// Post-order view of a unit, as needed by Zhang–Shasha.
#[derive(Default)]
pub struct PostOrder {
    labels: Vec<u32>,
    values: Vec<u32>,
    /// Post-order index of the leftmost leaf of each node.
    leftmost: Vec<u32>,
    /// Keyroots in increasing post-order.
    keyroots: Vec<u32>,
    stack: Vec<(u32, u32)>,
}

impl PostOrder {
    pub fn load(&mut self, tree: UnitTree<'_>) {
        let n = tree.len();
        self.labels.clear();
        self.labels.resize(n, 0);
        self.values.clear();
        self.values.resize(n, 0);
        self.leftmost.clear();
        self.leftmost.resize(n, 0);
        self.keyroots.clear();
        self.stack.clear();

        // Pre-order position p with `depth` ancestors and subtree size s has
        // post-order index p - depth + s - 1; its leftmost leaf is at post - s + 1.
        for p in 0..n {
            while let Some(&(_, end)) = self.stack.last() {
                if (p as u32) < end {
                    break;
                }
                self.stack.pop();
            }
            let depth = self.stack.len() as u32;
            let size = tree.sizes[p];
            let post = p as u32 - depth + size - 1;
            self.labels[post as usize] = tree.labels[p];
            self.values[post as usize] = tree.values[p];
            self.leftmost[post as usize] = post + 1 - size;
            // Keyroots: the root, and every node that is not the first child of its parent.
            let first_child = self.stack.last().is_some_and(|&(parent, _)| parent + 1 == p as u32);
            if p == 0 || !first_child {
                self.keyroots.push(post);
            }
            self.stack.push((p as u32, p as u32 + size));
        }
        self.keyroots.sort_unstable();
    }

    pub fn len(&self) -> usize {
        self.labels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }
}

/// Reusable buffers for [`tree_edit_distance`].
#[derive(Default)]
pub struct TedWorkspace {
    tree_dist: Vec<f32>,
    forest_dist: Vec<f32>,
}

#[inline]
fn rename(a: &PostOrder, i: usize, b: &PostOrder, j: usize, rename_cost: f32) -> f32 {
    if a.labels[i] != b.labels[j] {
        1.0
    } else if a.values[i] != b.values[j] {
        rename_cost
    } else {
        0.0
    }
}

/// Exact ordered tree edit distance (Zhang & Shasha, 1989).
pub fn tree_edit_distance(
    a: &PostOrder,
    b: &PostOrder,
    rename_cost: f32,
    ws: &mut TedWorkspace,
) -> f32 {
    let (n1, n2) = (a.len(), b.len());
    if n1 == 0 || n2 == 0 {
        return (n1 + n2) as f32;
    }
    ws.tree_dist.clear();
    ws.tree_dist.resize(n1 * n2, 0.0);
    let stride = n2 + 1;
    ws.forest_dist.clear();
    ws.forest_dist.resize((n1 + 1) * stride, 0.0);
    let td = &mut ws.tree_dist;
    let fd = &mut ws.forest_dist;

    for &k1 in &a.keyroots {
        let k1 = k1 as usize;
        let l1 = a.leftmost[k1] as usize;
        for &k2 in &b.keyroots {
            let k2 = k2 as usize;
            let l2 = b.leftmost[k2] as usize;
            let rows = k1 - l1 + 1;
            let cols = k2 - l2 + 1;

            // fd[x][y]: distance between forests a[l1 .. l1+x) and b[l2 .. l2+y).
            fd[0] = 0.0;
            for x in 1..=rows {
                fd[x * stride] = fd[(x - 1) * stride] + 1.0;
            }
            for y in 1..=cols {
                fd[y] = fd[y - 1] + 1.0;
            }
            for x in 1..=rows {
                let i = l1 + x - 1;
                let li = a.leftmost[i] as usize;
                let row = x * stride;
                let prev = (x - 1) * stride;
                for y in 1..=cols {
                    let j = l2 + y - 1;
                    let lj = b.leftmost[j] as usize;
                    let del = fd[prev + y] + 1.0;
                    let ins = fd[row + y - 1] + 1.0;
                    let value = if li == l1 && lj == l2 {
                        let m = fd[prev + y - 1] + rename(a, i, b, j, rename_cost);
                        let v = del.min(ins).min(m);
                        td[i * n2 + j] = v;
                        v
                    } else {
                        let m = fd[(li - l1) * stride + (lj - l2)] + td[i * n2 + j];
                        del.min(ins).min(m)
                    };
                    fd[row + y] = value;
                }
            }
        }
    }
    td[(n1 - 1) * n2 + (n2 - 1)]
}

/// Per-unit summary used for lower bounds.
pub struct UnitProfile {
    /// (label, count), sorted by label.
    pub label_counts: Vec<(u32, u32)>,
    /// (label << 32 | value), sorted.
    pub full_labels: Vec<u64>,
}

impl UnitProfile {
    pub fn new(tree: UnitTree<'_>) -> Self {
        let mut full_labels: Vec<u64> = tree
            .labels
            .iter()
            .zip(tree.values)
            .map(|(&l, &v)| (u64::from(l) << 32) | u64::from(v))
            .collect();
        full_labels.sort_unstable();
        let mut label_counts: Vec<(u32, u32)> = Vec::new();
        for &fl in &full_labels {
            let l = (fl >> 32) as u32;
            match label_counts.last_mut() {
                Some((last, c)) if *last == l => *c += 1,
                _ => label_counts.push((l, 1)),
            }
        }
        UnitProfile { label_counts, full_labels }
    }
}

/// Number of buckets in a [`KindSketch`].
pub const SKETCH_BUCKETS: usize = 32;

/// Fixed-size histogram of node kinds: the most common kinds get their own bucket, all
/// others share the last one. `sketch_shared(a, b) >= shared_labels(a, b)`, so it is a valid
/// (and very cheap) first filter.
///
/// Counts are exact: a bucket holds at most the unit's size, which fits in a `u32`. (Capped
/// counts would make the sketch *smaller* than the real overlap and drop valid pairs.)
#[derive(Clone, Copy)]
pub struct KindSketch([u32; SKETCH_BUCKETS]);

impl KindSketch {
    /// `bucket_of` maps a label to its bucket (`SKETCH_BUCKETS - 1` for "other").
    pub fn new(profile: &UnitProfile, bucket_of: &impl Fn(u32) -> usize) -> Self {
        let mut counts = [0u32; SKETCH_BUCKETS];
        for &(label, count) in &profile.label_counts {
            counts[bucket_of(label)] += count;
        }
        KindSketch(counts)
    }
}

/// Upper bound on [`shared_labels`]: within a bucket, at most the smaller count can match.
pub fn sketch_shared(a: &KindSketch, b: &KindSketch) -> usize {
    a.0.iter().zip(&b.0).map(|(&x, &y)| x.min(y) as usize).sum()
}

/// Size of the multiset intersection of node kinds.
pub fn shared_labels(a: &UnitProfile, b: &UnitProfile) -> usize {
    let (x, y) = (&a.label_counts, &b.label_counts);
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while i < x.len() && j < y.len() {
        match x[i].0.cmp(&y[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += x[i].1.min(y[j].1) as usize;
                i += 1;
                j += 1;
            }
        }
    }
    shared
}

/// Size of the multiset intersection of (kind, value) labels.
pub fn shared_full_labels(a: &UnitProfile, b: &UnitProfile) -> usize {
    let (x, y) = (&a.full_labels, &b.full_labels);
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while i < x.len() && j < y.len() {
        match x[i].cmp(&y[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    shared
}

/// Upper bound on similarity from label multisets.
///
/// Any edit script maps at most `shared_kinds` node pairs at a cost below 1 and at most
/// `shared_full` pairs at cost 0; every other node of the larger tree costs at least 1.
/// So `distance >= max - (1 - r) * shared_kinds - r * shared_full`.
pub fn similarity_upper_bound(
    size1: usize,
    size2: usize,
    shared_kinds: usize,
    shared_full: usize,
    rename_cost: f32,
) -> f32 {
    let max = size1.max(size2) as f32;
    let r = rename_cost.min(1.0);
    ((1.0 - r) * shared_kinds as f32 + r * shared_full as f32) / max
}

/// Lower bound on the tree edit distance: edit distance between the pre-order label
/// sequences (Guha et al.), computed only within `budget` (returns a value `> budget` when
/// the bound exceeds it).
pub fn preorder_distance_within(
    a: UnitTree<'_>,
    b: UnitTree<'_>,
    rename_cost: f32,
    budget: f32,
    row: &mut Vec<f32>,
) -> f32 {
    let (n, m) = (a.len(), b.len());
    if (n as f32 - m as f32).abs() > budget {
        return budget + 1.0;
    }
    let band = budget.floor() as usize + 1;
    let inf = f32::INFINITY;
    // Single-row DP restricted to the diagonal band |i - j| <= band.
    row.clear();
    row.resize(m + 1, inf);
    for (j, cell) in row.iter_mut().enumerate().take(band.min(m) + 1) {
        *cell = j as f32;
    }
    for i in 1..=n {
        let lo = i.saturating_sub(band).max(1);
        let hi = (i + band).min(m);
        let mut diag = if lo == 1 { row[0] } else { row[lo - 1] };
        row[0] = if i <= band { i as f32 } else { inf };
        if lo > 1 {
            row[lo - 1] = inf;
        }
        let mut best = row[0];
        for j in lo..=hi {
            let sub = if a.labels[i - 1] != b.labels[j - 1] {
                1.0
            } else if a.values[i - 1] != b.values[j - 1] {
                rename_cost
            } else {
                0.0
            };
            let v = (row[j] + 1.0).min(row[j - 1] + 1.0).min(diag + sub);
            diag = row[j];
            row[j] = v;
            best = best.min(v);
        }
        if hi < m {
            row[hi + 1] = inf;
        }
        if best > budget {
            return budget + 1.0;
        }
    }
    row[m]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// Random pre-order tree: (labels, values, sizes).
    fn random_tree(rng: &mut Lcg, max_nodes: usize) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
        fn grow(
            rng: &mut Lcg,
            out: &mut (Vec<u32>, Vec<u32>, Vec<u32>),
            budget: &mut usize,
            depth: u32,
        ) {
            let idx = out.0.len();
            out.0.push(rng.below(3) as u32);
            out.1.push(rng.below(3) as u32);
            out.2.push(1);
            *budget -= 1;
            let kids = if depth > 3 { 0 } else { rng.below(4) };
            for _ in 0..kids {
                if *budget == 0 {
                    break;
                }
                grow(rng, out, budget, depth + 1);
            }
            out.2[idx] = (out.0.len() - idx) as u32;
        }
        let mut out = (Vec::new(), Vec::new(), Vec::new());
        let mut budget = 1 + rng.below(max_nodes as u64) as usize;
        grow(rng, &mut out, &mut budget, 0);
        out
    }

    /// Textbook recursive forest edit distance over post-order ranges (exponential-free
    /// thanks to memoization; only for tiny trees).
    fn reference(a: &PostOrder, b: &PostOrder, r: f32) -> f32 {
        #[allow(clippy::too_many_arguments)]
        fn forest(
            a: &PostOrder,
            b: &PostOrder,
            r: f32,
            s1: usize,
            e1: usize, // exclusive
            s2: usize,
            e2: usize,
            memo: &mut HashMap<(usize, usize, usize, usize), f32>,
        ) -> f32 {
            if s1 >= e1 && s2 >= e2 {
                return 0.0;
            }
            if s1 >= e1 {
                return (e2 - s2) as f32;
            }
            if s2 >= e2 {
                return (e1 - s1) as f32;
            }
            if let Some(&v) = memo.get(&(s1, e1, s2, e2)) {
                return v;
            }
            let (v, w) = (e1 - 1, e2 - 1); // rightmost roots
            let (lv, lw) = (a.leftmost[v] as usize, b.leftmost[w] as usize);
            let del = forest(a, b, r, s1, e1 - 1, s2, e2, memo) + 1.0;
            let ins = forest(a, b, r, s1, e1, s2, e2 - 1, memo) + 1.0;
            let ren = if a.labels[v] != b.labels[w] {
                1.0
            } else if a.values[v] != b.values[w] {
                r
            } else {
                0.0
            };
            let matched =
                forest(a, b, r, s1, lv, s2, lw, memo) + forest(a, b, r, lv, v, lw, w, memo) + ren;
            let best = del.min(ins).min(matched);
            memo.insert((s1, e1, s2, e2), best);
            best
        }
        forest(a, b, r, 0, a.len(), 0, b.len(), &mut HashMap::new())
    }

    #[test]
    fn zhang_shasha_matches_reference() {
        let mut rng = Lcg(99);
        let mut ws = TedWorkspace::default();
        let (mut pa, mut pb) = (PostOrder::default(), PostOrder::default());
        let mut row = Vec::new();
        for case in 0..1500 {
            let ta = random_tree(&mut rng, 14);
            let tb = random_tree(&mut rng, 14);
            let ua = UnitTree { labels: &ta.0, values: &ta.1, sizes: &ta.2 };
            let ub = UnitTree { labels: &tb.0, values: &tb.1, sizes: &tb.2 };
            pa.load(ua);
            pb.load(ub);
            for r in [0.0f32, 0.4, 1.0] {
                let expected = reference(&pa, &pb, r);
                let got = tree_edit_distance(&pa, &pb, r, &mut ws);
                assert!((expected - got).abs() < 1e-4, "case {case}: {expected} vs {got}");

                // Lower bounds really are lower bounds.
                let (prof_a, prof_b) = (UnitProfile::new(ua), UnitProfile::new(ub));
                let ub_sim = similarity_upper_bound(
                    ua.len(),
                    ub.len(),
                    shared_labels(&prof_a, &prof_b),
                    shared_full_labels(&prof_a, &prof_b),
                    r,
                );
                let sim = 1.0 - got / ua.len().max(ub.len()) as f32;
                assert!(ub_sim + 1e-5 >= sim, "case {case}: bound {ub_sim} < {sim}");
                let unbounded = preorder_distance_within(ua, ub, r, 1e9, &mut row);
                assert!(unbounded <= got + 1e-4, "case {case}: preorder {unbounded} > ted {got}");
                for budget in [0.0f32, 1.0, 2.5, got, got + 0.5] {
                    let pre = preorder_distance_within(ua, ub, r, budget, &mut row);
                    if unbounded <= budget {
                        assert!(
                            (pre - unbounded).abs() < 1e-4,
                            "case {case}: banded {pre} vs {unbounded}"
                        );
                    } else {
                        assert!(pre > budget, "case {case}");
                    }
                }
            }
        }
    }

    #[test]
    fn identical_and_disjoint_trees() {
        let labels = [1, 2, 3, 2];
        let values = [0, 5, 0, 6];
        let sizes = [4, 1, 2, 1];
        let t = UnitTree { labels: &labels, values: &values, sizes: &sizes };
        let (mut a, mut b) = (PostOrder::default(), PostOrder::default());
        a.load(t);
        b.load(t);
        let mut ws = TedWorkspace::default();
        assert_eq!(tree_edit_distance(&a, &b, 0.4, &mut ws), 0.0);

        let other = [9, 9, 9, 9];
        let u = UnitTree { labels: &other, values: &values, sizes: &sizes };
        b.load(u);
        assert_eq!(tree_edit_distance(&a, &b, 0.4, &mut ws), 4.0);
    }

    #[test]
    fn sketch_never_undercounts_shared_labels() {
        // Two identical units far larger than any 16-bit counter, with several kinds sharing
        // the "other" bucket.
        let profile = || UnitProfile {
            label_counts: vec![(1, 300_000), (2, 70_000), (3, 70_000), (4, 70_000)],
            full_labels: Vec::new(),
        };
        let (a, b) = (profile(), profile());
        for other_bucket in [SKETCH_BUCKETS - 1, 0] {
            let bucket_of = |label: u32| if label == 1 { 0 } else { other_bucket };
            let (sa, sb) = (KindSketch::new(&a, &bucket_of), KindSketch::new(&b, &bucket_of));
            assert!(sketch_shared(&sa, &sb) >= shared_labels(&a, &b));
        }
        assert_eq!(shared_labels(&a, &b), 510_000);
    }
}
