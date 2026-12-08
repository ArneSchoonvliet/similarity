//! Find duplicate functions and types in TypeScript/JavaScript code.
//!
//! - Functions: [`syntax_tree`] builds one syntax tree per function, [`candidates`] finds the
//!   pairs that can reach the threshold, [`ted`] scores them with the exact tree edit distance
//!   and [`groups`] turns matches into groups. [`engine`] ties these together. See
//!   `docs/typescript-similarity.md`.
//! - Types: interfaces, type aliases and inline object types are compared by their properties.
//! - Classes (`--classes`) and partial overlaps (`--experimental-overlap`).

pub mod candidates;
pub mod engine;
pub mod groups;
pub mod syntax_tree;
pub mod ted;

mod ignore_directive;

// Types
mod structure_comparator;
mod type_comparator;
mod type_extractor;
mod type_normalizer;
mod typescript_structure_adapter;
mod unified_type_comparator;

// Classes
mod class_comparator;
mod class_extractor;

// Experimental overlap detection (TSED on sliding subtree windows)
mod apted;
mod function_extractor;
mod overlap_detector;
mod parser;
mod subtree_fingerprint;
mod tree;
mod tsed;

#[cfg(test)]
mod structure_comparator_tests;

pub use class_comparator::{find_similar_classes, ClassComparisonResult};
pub use class_extractor::{extract_classes_from_code, ClassDefinition, MethodKind};
pub use overlap_detector::{find_function_overlaps, find_overlaps_across_files};
pub use parser::parse_and_convert_to_tree;
pub use structure_comparator::ComparisonOptions;
pub use subtree_fingerprint::OverlapOptions;
pub use tree::TreeNode;
pub use tsed::{calculate_tsed_from_code, TSEDOptions};
pub use type_comparator::{
    find_similar_type_literals, find_similar_type_literals_pairs, find_similar_types,
    SimilarTypePair, TypeComparisonOptions, TypeComparisonResult, TypeLiteralComparisonPair,
};
pub use type_extractor::{TypeDefinition, TypeKind, TypeLiteralContext, TypeLiteralDefinition};
pub use unified_type_comparator::{
    find_similar_unified_types_indexed, find_similar_unified_types_structured, UnifiedType,
};
