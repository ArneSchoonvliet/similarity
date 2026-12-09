//! Find duplicate functions and types in TypeScript/JavaScript code.
//!
//! - Functions: [`syntax_tree`] builds one syntax tree per function, [`candidates`] finds the
//!   pairs that can reach the threshold, [`ted`] scores them with the exact tree edit distance
//!   and [`groups`] turns matches into groups. [`engine`] ties these together. See
//!   `docs/typescript-similarity.md`.
//! - Code blocks: [`blocks`] finds runs of statements or JSX copied into otherwise different
//!   functions.
//! - Types: interfaces, type aliases and inline object types are compared by their properties.
//! - Classes (`--classes`).

pub mod blocks;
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

#[cfg(test)]
mod structure_comparator_tests;

pub use class_comparator::{find_similar_classes, ClassComparisonResult};
pub use class_extractor::{extract_classes_from_code, ClassDefinition, MethodKind};
pub use structure_comparator::ComparisonOptions;
pub use type_comparator::{
    find_similar_type_literals, find_similar_type_literals_pairs, find_similar_types,
    SimilarTypePair, TypeComparisonOptions, TypeComparisonResult, TypeLiteralComparisonPair,
};
pub use type_extractor::{TypeDefinition, TypeKind, TypeLiteralContext, TypeLiteralDefinition};
pub use unified_type_comparator::{
    find_similar_unified_types_indexed, find_similar_unified_types_structured, UnifiedType,
};
