//! Turning similar pairs into readable duplicate groups.
//!
//! Connected components chain unrelated code together (A~B, B~C, C~D...), which produced one
//! group with thousands of functions. Instead, groups are built greedily from the most similar
//! pairs, and an item only joins a group if it is similar to *every* member. Every group is
//! therefore a set of mutually similar items. An item that matched something but fits no
//! group is still reported, paired with its most similar partner. That partner already
//! belongs to another group, so such a pair is marked ([`Group::rep_in_other_group`]) and
//! reports should count each item once.

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Group {
    /// Item ids; the representative (most similar to the others) comes first.
    pub members: Vec<usize>,
    /// Similarity of each member to the representative (1.0 for the representative).
    pub similarity_to_rep: Vec<f64>,
    /// The representative is a member of another group; this group only adds the items in
    /// `members[1..]`, which are similar to the representative but not to the rest of its
    /// group.
    pub rep_in_other_group: bool,
}

impl Group {
    pub fn min_similarity(&self) -> f64 {
        self.similarity_to_rep.iter().skip(1).copied().fold(f64::INFINITY, f64::min)
    }

    pub fn max_similarity(&self) -> f64 {
        self.similarity_to_rep.iter().skip(1).copied().fold(0.0, f64::max)
    }
}

/// Build groups from `(a, b, similarity)` pairs (`a != b`).
pub fn build_groups(pairs: &[(usize, usize, f64)]) -> Vec<Group> {
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let similarity: HashMap<(usize, usize), f64> =
        pairs.iter().map(|&(a, b, s)| (key(a, b), s)).collect();

    let mut order: Vec<&(usize, usize, f64)> = pairs.iter().collect();
    order.sort_by(|x, y| {
        y.2.partial_cmp(&x.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(key(x.0, x.1).cmp(&key(y.0, y.1)))
    });

    let mut group_of: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let all_similar = |xs: &[usize], ys: &[usize]| {
        xs.iter().all(|&x| ys.iter().all(|&y| similarity.contains_key(&key(x, y))))
    };

    for &&(a, b, _) in &order {
        match (group_of.get(&a).copied(), group_of.get(&b).copied()) {
            (None, None) => {
                group_of.insert(a, groups.len());
                group_of.insert(b, groups.len());
                groups.push(vec![a, b]);
            }
            (Some(g), None) | (None, Some(g)) => {
                let newcomer = if group_of.contains_key(&a) { b } else { a };
                if all_similar(&groups[g], &[newcomer]) {
                    groups[g].push(newcomer);
                    group_of.insert(newcomer, g);
                }
            }
            (Some(ga), Some(gb)) if ga != gb && all_similar(&groups[ga], &groups[gb]) => {
                let moved = std::mem::take(&mut groups[gb]);
                for &m in &moved {
                    group_of.insert(m, ga);
                }
                groups[ga].extend(moved);
            }
            _ => {}
        }
    }

    // Items that matched but could not join a group: pair them with their best partner. When
    // such an item's pairs were processed its partners were already grouped (two ungrouped
    // items would have formed a group), so the partner always belongs to another group.
    let mut best_partner: HashMap<usize, (f64, usize)> = HashMap::new();
    for &&(a, b, s) in &order {
        for (x, y) in [(a, b), (b, a)] {
            if !group_of.contains_key(&x) {
                best_partner.entry(x).or_insert((s, y));
            }
        }
    }
    let mut leftovers: Vec<(usize, usize)> =
        best_partner.into_iter().map(|(x, (_, y))| (x, y)).collect();
    leftovers.sort_unstable();
    let mut built: Vec<(Vec<usize>, Option<usize>)> =
        groups.into_iter().filter(|g| g.len() >= 2).map(|g| (g, None)).collect();
    for (x, y) in leftovers {
        built.push((vec![y, x], Some(y)));
    }

    built
        .into_iter()
        .map(|(members, borrowed_rep)| {
            // Representative: the borrowed partner, or the member with the highest total
            // similarity to the others.
            let rep = borrowed_rep.unwrap_or_else(|| {
                *members
                    .iter()
                    .max_by(|&&x, &&y| {
                        let total = |m: usize| -> f64 {
                            members
                                .iter()
                                .filter(|&&o| o != m)
                                .map(|&o| similarity[&key(m, o)])
                                .sum()
                        };
                        total(x)
                            .partial_cmp(&total(y))
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then(y.cmp(&x))
                    })
                    .unwrap()
            });
            let mut rest: Vec<(usize, f64)> = members
                .iter()
                .filter(|&&m| m != rep)
                .map(|&m| (m, similarity[&key(rep, m)]))
                .collect();
            rest.sort_by(|x, y| {
                y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal).then(x.0.cmp(&y.0))
            });
            let mut members = vec![rep];
            let mut similarity_to_rep = vec![1.0];
            for (m, s) in rest {
                members.push(m);
                similarity_to_rep.push(s);
            }
            Group { members, similarity_to_rep, rep_in_other_group: borrowed_rep.is_some() }
        })
        .collect()
}

/// Number of distinct items in `groups` (an item can be in two groups, see
/// [`Group::rep_in_other_group`]).
pub fn distinct_members(groups: &[Group]) -> usize {
    let mut items: Vec<usize> = groups.iter().flat_map(|g| g.members.iter().copied()).collect();
    items.sort_unstable();
    items.dedup();
    items.len()
}

/// For each item, the 1-based display position of its own group (not of groups that only
/// borrow it as their representative). `order` lists group indices in display order.
pub fn home_group_numbers(groups: &[Group], order: &[usize]) -> HashMap<usize, usize> {
    let mut numbers = HashMap::new();
    for (rank, &g) in order.iter().enumerate() {
        let group = &groups[g];
        let skip = usize::from(group.rep_in_other_group);
        for &m in &group.members[skip..] {
            numbers.entry(m).or_insert(rank + 1);
        }
    }
    numbers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_do_not_merge_into_one_group() {
        // 0~1, 1~2, 2~3 but 0 !~ 2, 1 !~ 3: no clique larger than 2.
        let groups = build_groups(&[(0, 1, 0.95), (1, 2, 0.9), (2, 3, 0.85)]);
        assert!(groups.iter().all(|g| g.members.len() == 2));
        let mut covered: Vec<usize> = groups.iter().flat_map(|g| g.members.clone()).collect();
        covered.sort_unstable();
        covered.dedup();
        assert_eq!(covered, vec![0, 1, 2, 3]);
    }

    #[test]
    fn cliques_form_one_group() {
        let groups = build_groups(&[(0, 1, 0.9), (0, 2, 0.95), (1, 2, 0.92), (3, 4, 0.99)]);
        assert_eq!(groups.len(), 2);
        let big = groups.iter().find(|g| g.members.len() == 3).unwrap();
        assert_eq!(big.members[0], 2); // most similar to the others
        assert_eq!(big.similarity_to_rep, vec![1.0, 0.95, 0.92]);
        assert!(groups.iter().all(|g| !g.rep_in_other_group));
    }

    #[test]
    fn leftovers_borrow_their_partner_and_are_counted_once() {
        // {0, 1} is a group; 2 matches 0 but not 1, so it is paired with 0.
        let groups = build_groups(&[(0, 1, 0.95), (0, 2, 0.9)]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].members, vec![0, 1]);
        assert!(!groups[0].rep_in_other_group);
        assert_eq!(groups[1].members, vec![0, 2]);
        assert!(groups[1].rep_in_other_group);
        assert_eq!(distinct_members(&groups), 3);
        let numbers = home_group_numbers(&groups, &[1, 0]);
        assert_eq!((numbers[&0], numbers[&1], numbers[&2]), (2, 2, 1));
    }
}
