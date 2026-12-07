//! Exact candidate generation for the function search.
//!
//! Every edit script between two units maps at most as many node pairs at reduced cost as
//! their label multisets share, which gives
//!
//! ```text
//! similarity <= W(A, B) / max(|A|, |B|)
//! W = shared structural kinds + (1 - r) * shared value kinds + r * shared (kind, value) labels
//! ```
//!
//! (see `ted::similarity_upper_bound`). Each node is turned into weighted tokens so that the
//! weight of the tokens two units share is exactly `W`: a structural node gives a
//! `(kind, k)` token of weight 1 (its k-th occurrence), an identifier or literal gives a
//! `(kind, k)` token of weight `1 - r` and a `(kind, value, k)` token of weight `r`.
//!
//! A pair can only reach the threshold `t` if `W >= t * max(|A|, |B|)`. With all tokens in one
//! global order (rarest first), each unit's *prefix* is its shortest leading run of tokens
//! whose remaining weight is below `t * |unit|`. Two units that pass must share a token
//! inside both prefixes: if their first shared token lay outside one prefix, all their
//! shared weight would fit in that unit's remainder, i.e. below the threshold. So indexing
//! prefixes only finds every passing pair (prefix filtering, as in AllPairs/SourcererCC).

use crate::ted::UnitTree;
use rayon::prelude::*;
use std::collections::HashMap;

fn mix(mut x: u64) -> u64 {
    // splitmix64 finalizer
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn kind_token(label: u32, k: u32) -> u64 {
    mix((u64::from(label) << 32 | u64::from(k)) ^ 0x6b69_6e64)
}

fn value_token(label: u32, value: u32, k: u32) -> u64 {
    mix(mix(u64::from(label) << 32 | u64::from(value)) ^ u64::from(k))
}

/// Weighted tokens of a unit. Hash collisions can only merge tokens, which only adds
/// candidates, never removes them.
fn unit_tokens(tree: UnitTree<'_>, rename_cost: f32, out: &mut Vec<(u64, f32)>) {
    let mut kind_seen: HashMap<u32, u32> = HashMap::new();
    let mut value_seen: HashMap<(u32, u32), u32> = HashMap::new();
    out.clear();
    for (&label, &value) in tree.labels.iter().zip(tree.values) {
        let k = kind_seen.entry(label).or_insert(0);
        *k += 1;
        if value == 0 {
            out.push((kind_token(label, *k), 1.0));
        } else {
            out.push((kind_token(label, *k), 1.0 - rename_cost));
            let kv = value_seen.entry((label, value)).or_insert(0);
            *kv += 1;
            out.push((value_token(label, value, *kv), rename_cost));
        }
    }
}

pub struct CandidateIndex {
    /// Distinct prefix tokens, sorted.
    tokens: Vec<u64>,
    /// `postings[offsets[t]..offsets[t + 1]]` are the (size, unit) pairs whose prefix holds
    /// `tokens[t]`, sorted by size.
    offsets: Vec<u32>,
    postings: Vec<(u32, u32)>,
    prefixes: Vec<Vec<u64>>,
}

impl CandidateIndex {
    pub fn build(trees: &[UnitTree<'_>], threshold: f64, rename_cost: f32) -> Self {
        // Global order: estimated frequency (from a sample of units), then token value.
        // Any fixed order is correct; rare-first keeps posting lists short.
        let step = (trees.len() / 40_000).max(1);
        let frequency: HashMap<u64, u32> = {
            let mut counts: HashMap<u64, u32> = HashMap::new();
            let mut buf = Vec::new();
            for tree in trees.iter().step_by(step) {
                unit_tokens(*tree, rename_cost, &mut buf);
                for &(t, _) in &buf {
                    *counts.entry(t).or_insert(0) += 1;
                }
            }
            counts
        };

        let prefixes: Vec<Vec<u64>> = trees
            .par_iter()
            .map_init(Vec::new, |buf, tree| {
                unit_tokens(*tree, rename_cost, buf);
                buf.sort_unstable_by_key(|&(t, _)| (frequency.get(&t).copied().unwrap_or(0), t));
                let need = threshold * tree.len() as f64 - 1e-6;
                let mut remaining: f64 = buf.iter().map(|&(_, w)| f64::from(w)).sum();
                let mut prefix = Vec::new();
                for &(t, w) in buf.iter() {
                    if remaining < need {
                        break;
                    }
                    prefix.push(t);
                    remaining -= f64::from(w);
                }
                prefix
            })
            .collect();

        let mut entries: Vec<(u64, u32, u32)> = prefixes
            .par_iter()
            .enumerate()
            .flat_map_iter(|(unit, prefix)| {
                let size = trees[unit].len() as u32;
                prefix.iter().map(move |&t| (t, size, unit as u32))
            })
            .collect();
        entries.par_sort_unstable();

        let mut tokens = Vec::new();
        let mut offsets = Vec::new();
        let mut postings = Vec::with_capacity(entries.len());
        for (t, size, unit) in entries {
            if tokens.last() != Some(&t) {
                tokens.push(t);
                offsets.push(postings.len() as u32);
            }
            postings.push((size, unit));
        }
        offsets.push(postings.len() as u32);

        CandidateIndex { tokens, offsets, postings, prefixes }
    }

    /// Units with a larger index than `unit` whose size lies in `[min_size, max_size]` and
    /// that share a prefix token with `unit`. `seen` must have one slot per unit.
    pub fn candidates(
        &self,
        unit: usize,
        min_size: u32,
        max_size: u32,
        seen: &mut [u32],
        stamp: u32,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        for t in &self.prefixes[unit] {
            let Ok(pos) = self.tokens.binary_search(t) else { continue };
            let list = &self.postings[self.offsets[pos] as usize..self.offsets[pos + 1] as usize];
            let start = list.partition_point(|&(s, _)| s < min_size);
            for &(size, other) in &list[start..] {
                if size > max_size {
                    break;
                }
                let other = other as usize;
                if other > unit && seen[other] != stamp {
                    seen[other] = stamp;
                    out.push(other);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ted::{shared_full_labels, shared_labels, similarity_upper_bound, UnitProfile};

    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    #[test]
    fn finds_every_pair_that_passes_the_label_bound() {
        let mut rng = Lcg(5);
        // Flat label/value sequences are enough: the bound ignores shape.
        let units: Vec<(Vec<u32>, Vec<u32>, Vec<u32>)> = (0..300)
            .map(|_| {
                let n = 10 + rng.below(30) as usize;
                let labels: Vec<u32> = (0..n).map(|_| rng.below(6) as u32).collect();
                let values: Vec<u32> = labels
                    .iter()
                    .map(|&l| if l < 3 { 0 } else { 1 + rng.below(4) as u32 })
                    .collect();
                let mut sizes = vec![1u32; n];
                sizes[0] = n as u32;
                (labels, values, sizes)
            })
            .collect();
        let trees: Vec<UnitTree> =
            units.iter().map(|(l, v, s)| UnitTree { labels: l, values: v, sizes: s }).collect();
        let profiles: Vec<UnitProfile> = trees.iter().map(|t| UnitProfile::new(*t)).collect();

        for (threshold, rename_cost) in [(0.6, 0.3), (0.75, 0.5), (0.85, 0.5), (0.7, 0.9)] {
            let index = CandidateIndex::build(&trees, threshold, rename_cost);
            let mut seen = vec![u32::MAX; trees.len()];
            let mut out = Vec::new();
            for i in 0..trees.len() {
                let size = trees[i].len() as f64;
                let (lo, hi) =
                    ((threshold * size - 1e-6).ceil() as u32, (size / threshold + 1e-6) as u32);
                index.candidates(i, lo, hi, &mut seen, i as u32, &mut out);
                for j in i + 1..trees.len() {
                    let bound = similarity_upper_bound(
                        trees[i].len(),
                        trees[j].len(),
                        shared_labels(&profiles[i], &profiles[j]),
                        shared_full_labels(&profiles[i], &profiles[j]),
                        rename_cost,
                    );
                    if f64::from(bound) >= threshold {
                        assert!(
                            out.contains(&j),
                            "missed pair {i}-{j} (t={threshold}, r={rename_cost})"
                        );
                    }
                }
            }
        }
    }
}
