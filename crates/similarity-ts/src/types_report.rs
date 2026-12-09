//! Grouped report for similar types (interfaces, type aliases, inline object types).

use crate::{show_type_details, show_type_literal_details};
use similarity_ts::groups::{build_groups, distinct_members, home_group_numbers};
use similarity_ts::{
    find_similar_unified_types_indexed, TypeComparisonOptions, TypeDefinition, TypeKind,
    TypeLiteralDefinition, UnifiedType,
};
use std::collections::HashMap;

fn relative(path: &str, cwd: &Option<std::path::PathBuf>) -> String {
    let p = std::path::Path::new(path);
    let p = p.strip_prefix(".").unwrap_or(p);
    match cwd {
        Some(cwd) => p.strip_prefix(cwd).unwrap_or(p).to_string_lossy().to_string(),
        None => p.to_string_lossy().to_string(),
    }
}

fn describe(ty: &UnifiedType) -> String {
    match ty {
        UnifiedType::TypeDef(def) => {
            let kind = match def.kind {
                TypeKind::Interface => "interface",
                TypeKind::TypeAlias => "type",
                TypeKind::TypeLiteral => "type literal",
            };
            format!("{} ({kind})", def.name)
        }
        UnifiedType::TypeLiteral(lit) => format!("{} (inline object type)", lit.name),
    }
}

fn property_count(ty: &UnifiedType) -> usize {
    match ty {
        UnifiedType::TypeDef(def) => def.properties.len(),
        UnifiedType::TypeLiteral(lit) => lit.properties.len(),
    }
}

/// Find similar types and print them as groups of mutually similar types. Returns the
/// number of groups.
pub fn report_type_groups(
    definitions: &[TypeDefinition],
    literals: &[TypeLiteralDefinition],
    threshold: f64,
    options: &TypeComparisonOptions,
    print: bool,
    limit: usize,
) -> usize {
    let pairs = find_similar_unified_types_indexed(definitions, literals, threshold, options);

    let mut ids: HashMap<(String, usize, String, bool), usize> = HashMap::new();
    let mut items: Vec<UnifiedType> = Vec::new();
    let mut id_of = |ty: &UnifiedType| -> usize {
        let key = (
            ty.file_path().to_string(),
            ty.start_line(),
            ty.name().to_string(),
            matches!(ty, UnifiedType::TypeLiteral(_)),
        );
        *ids.entry(key).or_insert_with(|| {
            items.push(ty.clone());
            items.len() - 1
        })
    };
    let scored: Vec<(usize, usize, f64)> =
        pairs.iter().map(|p| (id_of(&p.type1), id_of(&p.type2), p.result.similarity)).collect();
    let groups = build_groups(&scored);

    if groups.is_empty() {
        println!("\nNo similar types found!");
        return 0;
    }

    // Most worth consolidating first: many copies of a large shape.
    let weight = |g: &similarity_ts::groups::Group| {
        let props: usize = g.members.iter().map(|&m| property_count(&items[m])).max().unwrap_or(0);
        (g.members.len() - 1) * props
    };
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&x, &y| {
        weight(&groups[y])
            .cmp(&weight(&groups[x]))
            .then(
                groups[y]
                    .max_similarity()
                    .partial_cmp(&groups[x].max_similarity())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(groups[x].members.cmp(&groups[y].members))
    });

    let covered = distinct_members(&groups);
    let home_group = home_group_numbers(&groups, &order);
    println!(
        "\nFound {} similar type group{} covering {} types:",
        groups.len(),
        if groups.len() == 1 { "" } else { "s" },
        covered
    );
    println!("{}", "-".repeat(60));

    let cwd = std::env::current_dir().ok();
    let shown = if limit > 0 { limit.min(order.len()) } else { order.len() };
    for (rank, &g) in order.iter().take(shown).enumerate() {
        let group = &groups[g];
        let (lo, hi) = (group.min_similarity() * 100.0, group.max_similarity() * 100.0);
        let range = if (hi - lo).abs() < 0.05 {
            format!("{:.1}% similar", hi)
        } else {
            format!("{:.1}-{:.1}% similar", lo, hi)
        };
        let props = group.members.iter().map(|&m| property_count(&items[m])).max().unwrap_or(0);
        println!(
            "\nGroup {}: {} types, {}, up to {} properties",
            rank + 1,
            group.members.len(),
            range,
            props
        );
        for (k, &m) in group.members.iter().enumerate() {
            let ty = &items[m];
            let location = format!(
                "{}:{}-{} {}",
                relative(ty.file_path(), &cwd),
                ty.start_line(),
                ty.end_line(),
                describe(ty)
            );
            if k == 0 {
                match home_group.get(&m) {
                    Some(n) if group.rep_in_other_group => {
                        println!("  {}  (also in group {})", location, n)
                    }
                    _ => println!("  {}", location),
                }
            } else {
                println!("  {}  ({:.1}%)", location, group.similarity_to_rep[k] * 100.0);
            }
        }
        if print {
            for &m in &group.members {
                match &items[m] {
                    UnifiedType::TypeDef(def) => show_type_details(def),
                    UnifiedType::TypeLiteral(lit) => show_type_literal_details(lit),
                }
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
