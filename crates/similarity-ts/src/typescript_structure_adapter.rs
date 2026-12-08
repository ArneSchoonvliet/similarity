use crate::structure_comparator::{
    ComparisonOptions, Structure, StructureComparator, StructureIdentifier, StructureKind,
    StructureMember,
};
use crate::type_extractor::{PropertyDefinition, TypeDefinition, TypeKind, TypeLiteralDefinition};

/// TypeScriptの型定義を一般構造に変換
impl From<TypeDefinition> for Structure {
    fn from(type_def: TypeDefinition) -> Self {
        let kind = match type_def.kind {
            TypeKind::Interface => StructureKind::Interface,
            TypeKind::TypeAlias => StructureKind::TypeAlias,
            TypeKind::TypeLiteral => StructureKind::TypeLiteral,
        };

        Structure {
            identifier: StructureIdentifier { name: type_def.name, kind },
            members: type_def.properties.into_iter().map(property_to_member).collect(),
        }
    }
}

/// TypeScriptのtype literalを一般構造に変換
impl From<TypeLiteralDefinition> for Structure {
    fn from(literal: TypeLiteralDefinition) -> Self {
        Structure {
            identifier: StructureIdentifier {
                name: literal.name,
                kind: StructureKind::TypeLiteral,
            },
            members: literal.properties.into_iter().map(property_to_member).collect(),
        }
    }
}

fn property_to_member(prop: PropertyDefinition) -> StructureMember {
    let mut modifiers = Vec::new();
    if prop.optional {
        modifiers.push("optional".to_string());
    }
    if prop.readonly {
        modifiers.push("readonly".to_string());
    }

    StructureMember { name: prop.name, value_type: prop.type_annotation, modifiers }
}

/// TypeScript用の比較エンジン
pub struct TypeScriptStructureComparator {
    pub comparator: StructureComparator,
}

impl Default for TypeScriptStructureComparator {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeScriptStructureComparator {
    pub fn new() -> Self {
        Self::with_options(ComparisonOptions::default())
    }

    pub fn with_options(options: ComparisonOptions) -> Self {
        Self { comparator: StructureComparator::new(options) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_type_to_structure_conversion() {
        let type_def = TypeDefinition {
            name: "User".to_string(),
            kind: TypeKind::Interface,
            properties: vec![
                PropertyDefinition {
                    name: "id".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: true,
                },
                PropertyDefinition {
                    name: "name".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: false,
                },
            ],
            generics: vec![],
            extends: vec![],
            start_line: 1,
            end_line: 5,
            file_path: "user.ts".to_string(),
            has_ignore_directive: false,
        };

        let structure = Structure::from(type_def);

        assert_eq!(structure.identifier.name, "User");
        assert_eq!(structure.identifier.kind, StructureKind::Interface);
        assert_eq!(structure.members.len(), 2);
        assert!(structure.members[0].modifiers.contains(&"readonly".to_string()));
    }

    #[test]
    fn test_structure_comparison() {
        let comparator = TypeScriptStructureComparator::new();

        let type1 = TypeDefinition {
            name: "User".to_string(),
            kind: TypeKind::Interface,
            properties: vec![
                PropertyDefinition {
                    name: "id".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: false,
                },
                PropertyDefinition {
                    name: "name".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: false,
                },
            ],
            generics: vec![],
            extends: vec![],
            start_line: 1,
            end_line: 5,
            file_path: "user.ts".to_string(),
            has_ignore_directive: false,
        };

        let type2 = TypeDefinition {
            name: "Person".to_string(),
            kind: TypeKind::Interface,
            properties: vec![
                PropertyDefinition {
                    name: "id".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: false,
                },
                PropertyDefinition {
                    name: "name".to_string(),
                    type_annotation: "string".to_string(),
                    optional: false,
                    readonly: false,
                },
            ],
            generics: vec![],
            extends: vec![],
            start_line: 10,
            end_line: 15,
            file_path: "person.ts".to_string(),
            has_ignore_directive: false,
        };

        let result =
            comparator.comparator.compare(&Structure::from(type1), &Structure::from(type2));

        // User vs Person have different names but same structure
        // With default weights (0.3 name, 0.7 structure), similarity should be ~0.7
        assert!(result.overall_similarity > 0.6);
        assert!(result.differences.missing_members.is_empty());
        assert!(result.differences.extra_members.is_empty());
    }
}
