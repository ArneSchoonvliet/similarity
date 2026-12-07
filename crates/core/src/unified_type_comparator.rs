use crate::structure_comparator::{ComparisonOptions, Structure};
use crate::type_comparator::{
    compare_type_literal_with_type, compare_types, TypeComparisonOptions, TypeComparisonResult,
};
use crate::type_extractor::{TypeDefinition, TypeKind, TypeLiteralDefinition};
use crate::typescript_structure_adapter::TypeScriptStructureComparator;

#[derive(Debug, Clone)]
pub enum UnifiedType {
    TypeDef(TypeDefinition),
    TypeLiteral(TypeLiteralDefinition),
}

impl UnifiedType {
    pub fn name(&self) -> &str {
        match self {
            UnifiedType::TypeDef(def) => &def.name,
            UnifiedType::TypeLiteral(lit) => &lit.name,
        }
    }

    pub fn file_path(&self) -> &str {
        match self {
            UnifiedType::TypeDef(def) => &def.file_path,
            UnifiedType::TypeLiteral(lit) => &lit.file_path,
        }
    }

    pub fn start_line(&self) -> usize {
        match self {
            UnifiedType::TypeDef(def) => def.start_line,
            UnifiedType::TypeLiteral(lit) => lit.start_line,
        }
    }

    pub fn end_line(&self) -> usize {
        match self {
            UnifiedType::TypeDef(def) => def.end_line,
            UnifiedType::TypeLiteral(lit) => lit.end_line,
        }
    }

    pub fn type_string(&self) -> String {
        match self {
            UnifiedType::TypeDef(def) => match def.kind {
                TypeKind::Interface => "interface",
                TypeKind::TypeAlias => "type",
                TypeKind::TypeLiteral => "type-literal",
            }
            .to_string(),
            UnifiedType::TypeLiteral(_) => "type-literal".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UnifiedTypeComparisonPair {
    pub type1: UnifiedType,
    pub type2: UnifiedType,
    pub result: TypeComparisonResult,
}

/// Compare two unified types
fn compare_unified_types(
    type1: &UnifiedType,
    type2: &UnifiedType,
    options: &TypeComparisonOptions,
) -> TypeComparisonResult {
    match (type1, type2) {
        (UnifiedType::TypeDef(def1), UnifiedType::TypeDef(def2)) => {
            compare_types(def1, def2, options)
        }
        (UnifiedType::TypeDef(def), UnifiedType::TypeLiteral(lit))
        | (UnifiedType::TypeLiteral(lit), UnifiedType::TypeDef(def)) => {
            compare_type_literal_with_type(lit, def, options)
        }
        (UnifiedType::TypeLiteral(lit1), UnifiedType::TypeLiteral(lit2)) => {
            // Convert type literals to temporary type definitions for comparison
            let def1 = type_literal_to_type_def(lit1);
            let def2 = type_literal_to_type_def(lit2);
            compare_types(&def1, &def2, options)
        }
    }
}

/// Convert type literal to type definition for comparison
fn type_literal_to_type_def(literal: &TypeLiteralDefinition) -> TypeDefinition {
    TypeDefinition {
        name: literal.name.clone(),
        kind: TypeKind::TypeLiteral,
        properties: literal.properties.clone(),
        generics: Vec::new(),
        extends: Vec::new(),
        start_line: literal.start_line,
        end_line: literal.end_line,
        file_path: literal.file_path.clone(),
        has_ignore_directive: false,
    }
}

/// Check if two types should be compared (avoid self-comparison)
fn should_compare(type1: &UnifiedType, type2: &UnifiedType) -> bool {
    // Never compare a type with itself
    if std::ptr::eq(type1, type2) {
        return false;
    }

    // If same file and overlapping lines, it's likely the same definition
    if type1.file_path() == type2.file_path() {
        let range1 = type1.start_line()..=type1.end_line();
        let range2 = type2.start_line()..=type2.end_line();

        // Check if ranges overlap
        if range1.start() <= range2.end() && range2.start() <= range1.end() {
            return false;
        }

        // For type literals with same name in same file, skip
        if matches!((type1, type2), (UnifiedType::TypeLiteral(_), UnifiedType::TypeLiteral(_)))
            && type1.name() == type2.name()
        {
            return false;
        }
    }

    true
}

/// Find all similar types (unified comparison)
pub fn find_similar_unified_types(
    type_definitions: &[TypeDefinition],
    type_literals: &[TypeLiteralDefinition],
    threshold: f64,
    options: &TypeComparisonOptions,
) -> Vec<UnifiedTypeComparisonPair> {
    // Combine all types into unified list
    let mut all_types = Vec::new();

    for def in type_definitions {
        all_types.push(UnifiedType::TypeDef(def.clone()));
    }

    for lit in type_literals {
        all_types.push(UnifiedType::TypeLiteral(lit.clone()));
    }

    let mut similar_pairs = Vec::new();

    // Compare all pairs
    for i in 0..all_types.len() {
        for j in (i + 1)..all_types.len() {
            let type1 = &all_types[i];
            let type2 = &all_types[j];

            if !should_compare(type1, type2) {
                continue;
            }

            let result = compare_unified_types(type1, type2, options);

            if result.similarity >= threshold {
                similar_pairs.push(UnifiedTypeComparisonPair {
                    type1: type1.clone(),
                    type2: type2.clone(),
                    result,
                });
            }
        }
    }

    // Sort by similarity (descending)
    similar_pairs.sort_by(|a, b| b.result.similarity.partial_cmp(&a.result.similarity).unwrap());

    similar_pairs
}

/// Same result as [`find_similar_unified_types`] (same pairs, same scores, same order), but
/// without comparing every pair.
///
/// `compare_types` only matches properties whose lowercased names are identical, and its
/// score is bounded by the property-name overlap:
///
/// ```text
/// similarity <= structural_weight * Q * 2c / (n1 + n2) + naming_weight * [c > 0]
/// ```
///
/// where `c` is the number of shared property names, `n1`/`n2` the number of distinct names
/// and `Q` the best possible property type similarity (1.0, or < 2.0 for the rare property
/// types with repeated union/intersection members). Only pairs whose bound reaches the
/// threshold are compared. They are found through an inverted index over property names
/// with prefix filtering, which is guaranteed to return every pair above a
/// Jaccard/Dice overlap threshold.
pub fn find_similar_unified_types_indexed(
    type_definitions: &[TypeDefinition],
    type_literals: &[TypeLiteralDefinition],
    threshold: f64,
    options: &TypeComparisonOptions,
) -> Vec<UnifiedTypeComparisonPair> {
    use rayon::prelude::*;
    use std::collections::HashMap;

    let all_types: Vec<UnifiedType> = type_definitions
        .iter()
        .cloned()
        .map(UnifiedType::TypeDef)
        .chain(type_literals.iter().cloned().map(UnifiedType::TypeLiteral))
        .collect();
    let n = all_types.len();

    let sw = options.structural_weight;
    let nw = options.naming_weight;
    // Rounding slack: bounds are only ever loosened by it.
    const SLACK: f64 = 1e-9;

    let compare_pair = |i: usize, j: usize| -> Option<UnifiedTypeComparisonPair> {
        let (type1, type2) = (&all_types[i], &all_types[j]);
        if !should_compare(type1, type2) {
            return None;
        }
        let result = compare_unified_types(type1, type2, options);
        (result.similarity >= threshold).then(|| UnifiedTypeComparisonPair {
            type1: type1.clone(),
            type2: type2.clone(),
            result,
        })
    };

    // The bound needs non-negative weights; otherwise fall back to comparing everything.
    let candidates: Vec<(u32, u32)> = if !(sw >= 0.0 && nw >= 0.0) || threshold <= 0.0 {
        (0..n as u32).flat_map(|i| (i + 1..n as u32).map(move |j| (i, j))).collect()
    } else {
        // Distinct normalized property names per type (the keys `normalize_type` produces),
        // interned and later ranked by frequency (rarest first) for prefix filtering.
        let mut token_ids: HashMap<String, u32> = HashMap::new();
        let mut sets: Vec<Vec<u32>> = Vec::with_capacity(n);
        let mut exotic: Vec<bool> = Vec::with_capacity(n);
        for ty in &all_types {
            let props = match ty {
                UnifiedType::TypeDef(def) => &def.properties,
                UnifiedType::TypeLiteral(lit) => &lit.properties,
            };
            let mut set: Vec<u32> = props
                .iter()
                .map(|p| {
                    let key = p.name.to_lowercase().trim().to_string();
                    let next = token_ids.len() as u32;
                    *token_ids.entry(key).or_insert(next)
                })
                .collect();
            set.sort_unstable();
            set.dedup();
            sets.push(set);
            exotic.push(props.iter().any(|p| {
                has_repeated_type_members(&p.type_annotation, &options.normalization_options)
            }));
        }

        let mut frequency = vec![0u32; token_ids.len()];
        for set in &sets {
            for &t in set {
                frequency[t as usize] += 1;
            }
        }
        let mut order: Vec<u32> = (0..token_ids.len() as u32).collect();
        order.sort_unstable_by_key(|&t| (frequency[t as usize], t));
        let mut rank = vec![0u32; token_ids.len()];
        for (r, &t) in order.iter().enumerate() {
            rank[t as usize] = r as u32;
        }
        for set in &mut sets {
            for t in set.iter_mut() {
                *t = rank[*t as usize];
            }
            set.sort_unstable();
        }

        let shared = |a: &[u32], b: &[u32]| -> usize {
            let (mut i, mut j, mut c) = (0, 0, 0);
            while i < a.len() && j < b.len() {
                match a[i].cmp(&b[j]) {
                    std::cmp::Ordering::Less => i += 1,
                    std::cmp::Ordering::Greater => j += 1,
                    std::cmp::Ordering::Equal => {
                        c += 1;
                        i += 1;
                        j += 1;
                    }
                }
            }
            c
        };
        let upper_bound = |i: usize, j: usize, c: usize| -> f64 {
            let (n1, n2) = (sets[i].len(), sets[j].len());
            if n1 == 0 && n2 == 0 {
                return sw; // structural 1.0, no matches so naming 0
            }
            if c == 0 {
                return 0.0;
            }
            let q = if exotic[i] || exotic[j] { 2.0 } else { 1.0 };
            sw * q * (2 * c) as f64 / (n1 + n2) as f64 + nw
        };
        let passes = |i: usize, j: usize, c: usize| upper_bound(i, j, c) >= threshold - SLACK;

        // Full index: token -> every type containing it.
        let mut full_index: Vec<Vec<u32>> = vec![Vec::new(); token_ids.len()];
        for (i, set) in sets.iter().enumerate() {
            for &t in set {
                full_index[t as usize].push(i as u32);
            }
        }

        // Ordinary types need Dice >= delta; delta <= 0 means any shared name is enough.
        let delta = if sw > 0.0 { (threshold - nw) / sw } else { f64::INFINITY };
        let any_overlap = delta <= 0.0 || (sw == 0.0 && nw >= threshold - SLACK);
        let jaccard =
            if any_overlap || delta > 1.0 { 0.0 } else { (delta / (2.0 - delta) - SLACK).max(0.0) };
        let prefix_len = |len: usize| -> usize {
            if any_overlap {
                len
            } else {
                (len + 1)
                    .saturating_sub((jaccard * len as f64).ceil() as usize)
                    .clamp(1, len.max(1))
            }
        };
        let mut prefix_index: Vec<Vec<u32>> = vec![Vec::new(); token_ids.len()];
        if any_overlap || delta <= 1.0 + SLACK {
            for (i, set) in sets.iter().enumerate() {
                if exotic[i] {
                    continue;
                }
                for &t in &set[..prefix_len(set.len()).min(set.len())] {
                    prefix_index[t as usize].push(i as u32);
                }
            }
        }

        let mut pairs: Vec<(u32, u32)> = (0..n)
            .into_par_iter()
            .map_init(
                || vec![u32::MAX; n],
                |seen, i| {
                    let mut out = Vec::new();
                    let set = &sets[i];
                    if set.is_empty() {
                        return out;
                    }
                    let mut consider = |j: usize, out: &mut Vec<(u32, u32)>| {
                        if seen[j] == i as u32 {
                            return;
                        }
                        seen[j] = i as u32;
                        let c = shared(set, &sets[j]);
                        if passes(i, j, c) {
                            out.push((i.min(j) as u32, i.max(j) as u32));
                        }
                    };
                    if exotic[i] {
                        // Rare: check every type sharing at least one name, in both directions.
                        for &t in set {
                            for &j in &full_index[t as usize] {
                                let j = j as usize;
                                if j != i && (!exotic[j] || j > i) {
                                    consider(j, &mut out);
                                }
                            }
                        }
                    } else {
                        let len = set.len() as f64;
                        for &t in &set[..prefix_len(set.len()).min(set.len())] {
                            for &j in &prefix_index[t as usize] {
                                let j = j as usize;
                                if j <= i {
                                    continue;
                                }
                                let other = sets[j].len() as f64;
                                if !any_overlap
                                    && (other < jaccard * len - SLACK
                                        || len < jaccard * other - SLACK)
                                {
                                    continue;
                                }
                                consider(j, &mut out);
                            }
                        }
                    }
                    out
                },
            )
            .flatten()
            .collect();

        // Two empty types score `structural_weight`; only relevant for unusual weights.
        if sw >= threshold - SLACK {
            let empty: Vec<u32> = (0..n as u32).filter(|&i| sets[i as usize].is_empty()).collect();
            for (a, &i) in empty.iter().enumerate() {
                for &j in &empty[a + 1..] {
                    pairs.push((i, j));
                }
            }
        }
        pairs
    };

    let mut found: Vec<(u32, u32, UnifiedTypeComparisonPair)> = candidates
        .into_par_iter()
        .filter_map(|(i, j)| compare_pair(i as usize, j as usize).map(|p| (i, j, p)))
        .collect();

    // Same order as the all-pairs version: similarity descending, then generation order.
    found.sort_by(|a, b| {
        b.2.result
            .similarity
            .partial_cmp(&a.2.result.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then((a.0, a.1).cmp(&(b.0, b.1)))
    });
    found.into_iter().map(|(_, _, pair)| pair).collect()
}

/// Whether a property type could make `calculate_type_similarity` exceed 1.0: its union or
/// intersection member lists (as compared, i.e. after normalization) contain repeats.
fn has_repeated_type_members(
    annotation: &str,
    options: &crate::type_normalizer::NormalizationOptions,
) -> bool {
    use crate::type_normalizer::normalize_type_name;
    let stored = if options.normalize_type_names {
        normalize_type_name(annotation)
    } else {
        annotation.to_string()
    };
    let compared = normalize_type_name(&stored);
    [" | ", " & "].iter().any(|sep| {
        let mut parts: Vec<&str> = compared.split(sep).map(str::trim).collect();
        let total = parts.len();
        parts.sort_unstable();
        parts.dedup();
        parts.len() != total
    })
}

/// Find similar types using the new generalized structure comparison framework
pub fn find_similar_unified_types_structured(
    type_definitions: &[TypeDefinition],
    type_literals: &[TypeLiteralDefinition],
    threshold: f64,
    options: Option<ComparisonOptions>,
) -> Vec<UnifiedTypeComparisonPair> {
    let mut comparator = if let Some(opts) = options {
        TypeScriptStructureComparator::with_options(opts)
    } else {
        TypeScriptStructureComparator::new()
    };

    let mut similar_pairs = Vec::new();

    // Convert all to structures
    let mut all_structures: Vec<(UnifiedType, Structure)> = Vec::new();

    for type_def in type_definitions {
        let unified = UnifiedType::TypeDef(type_def.clone());
        let structure = Structure::from(type_def.clone());
        all_structures.push((unified, structure));
    }

    for type_literal in type_literals {
        let unified = UnifiedType::TypeLiteral(type_literal.clone());
        let structure = Structure::from(type_literal.clone());
        all_structures.push((unified, structure));
    }

    // Compare all pairs
    for i in 0..all_structures.len() {
        for j in (i + 1)..all_structures.len() {
            let (unified1, struct1) = &all_structures[i];
            let (unified2, struct2) = &all_structures[j];

            if !should_compare(unified1, unified2) {
                continue;
            }

            let result = comparator.comparator.compare(struct1, struct2);

            if result.overall_similarity >= threshold {
                // Convert structure comparison result to TypeComparisonResult
                let type_result = TypeComparisonResult {
                    similarity: result.overall_similarity,
                    structural_similarity: result.member_similarity,
                    naming_similarity: result.identifier_similarity,
                    matched_properties: result
                        .member_matches
                        .iter()
                        .map(|m| crate::type_comparator::MatchedProperty {
                            prop1: m.member1.clone(),
                            prop2: m.member2.clone(),
                            similarity: m.similarity,
                        })
                        .collect(),
                    differences: crate::type_comparator::TypeDifferences {
                        missing_properties: result.differences.missing_members.clone(),
                        extra_properties: result.differences.extra_members.clone(),
                        type_mismatches: result
                            .differences
                            .type_mismatches
                            .iter()
                            .map(|(name, t1, t2)| crate::type_comparator::TypeMismatch {
                                property: name.clone(),
                                type1: t1.clone(),
                                type2: t2.clone(),
                            })
                            .collect(),
                        optionality_differences: Vec::new(),
                    },
                };

                similar_pairs.push(UnifiedTypeComparisonPair {
                    type1: unified1.clone(),
                    type2: unified2.clone(),
                    result: type_result,
                });
            }
        }
    }

    // Sort by similarity (descending)
    similar_pairs.sort_by(|a, b| b.result.similarity.partial_cmp(&a.result.similarity).unwrap());

    similar_pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::type_extractor::{PropertyDefinition, TypeLiteralContext};

    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    fn random_props(rng: &mut Lcg) -> Vec<PropertyDefinition> {
        const NAMES: [&str; 14] = [
            "id",
            "name",
            "Name",
            "email",
            "createdAt",
            "updatedAt",
            "status",
            "count",
            "items",
            "owner",
            "title",
            "url",
            "kind",
            "value",
        ];
        const TYPES: [&str; 9] = [
            "string",
            "number",
            "String",
            "boolean",
            "Array<string>",
            "string[]",
            "'a' | 'b'",
            "'a' | 'a'", // repeated union member: type similarity can exceed 1.0
            "A & B & A",
        ];
        (0..rng.below(7))
            .map(|_| PropertyDefinition {
                name: NAMES[rng.below(NAMES.len() as u64) as usize].to_string(),
                type_annotation: TYPES[rng.below(TYPES.len() as u64) as usize].to_string(),
                optional: rng.below(4) == 0,
                readonly: false,
            })
            .collect()
    }

    #[test]
    fn indexed_search_matches_all_pairs() {
        let mut rng = Lcg(1234);
        for round in 0..12 {
            let mut defs = Vec::new();
            let mut lits = Vec::new();
            for k in 0..120 {
                let file = format!("f{}.ts", rng.below(6));
                let start = (k * 10) as usize;
                if rng.below(4) == 0 {
                    lits.push(TypeLiteralDefinition {
                        name: format!("lit{}", rng.below(5)),
                        context: TypeLiteralContext::VariableDeclaration("v".to_string()),
                        properties: random_props(&mut rng),
                        start_line: start,
                        end_line: start + 3,
                        file_path: file,
                    });
                } else {
                    defs.push(TypeDefinition {
                        name: format!("Type{}", rng.below(30)),
                        kind: if rng.below(2) == 0 {
                            TypeKind::Interface
                        } else {
                            TypeKind::TypeAlias
                        },
                        properties: random_props(&mut rng),
                        generics: Vec::new(),
                        extends: Vec::new(),
                        start_line: start,
                        end_line: start + 5,
                        file_path: file,
                        has_ignore_directive: false,
                    });
                }
            }

            let weights = [(0.6, 0.4), (0.8, 0.2), (1.0, 0.0), (0.3, 0.7)][round % 4];
            let options = TypeComparisonOptions {
                structural_weight: weights.0,
                naming_weight: weights.1,
                allow_cross_kind_comparison: round % 3 != 0,
                ..Default::default()
            };
            for threshold in [0.3, 0.6, 0.75, 0.87, 0.95] {
                let reference = find_similar_unified_types(&defs, &lits, threshold, &options);
                let indexed = find_similar_unified_types_indexed(&defs, &lits, threshold, &options);
                let key = |p: &UnifiedTypeComparisonPair| {
                    (
                        p.type1.file_path().to_string(),
                        p.type1.start_line(),
                        p.type2.file_path().to_string(),
                        p.type2.start_line(),
                        p.result.similarity.to_bits(),
                    )
                };
                let mut a: Vec<_> = reference.iter().map(key).collect();
                let mut b: Vec<_> = indexed.iter().map(key).collect();
                // Scores can differ in the last bit between runs (HashMap iteration order
                // inside compare_types), so compare as sets with similarity rounded.
                let round_key = |k: &mut (String, usize, String, usize, u64)| {
                    k.4 = (f64::from_bits(k.4) * 1e9).round() as u64;
                };
                a.iter_mut().for_each(round_key);
                b.iter_mut().for_each(round_key);
                a.sort();
                b.sort();
                assert_eq!(a, b, "round {round} threshold {threshold}");
                if threshold <= 0.75 {
                    assert!(!a.is_empty(), "test data should produce matches");
                }
            }
        }
    }
}
