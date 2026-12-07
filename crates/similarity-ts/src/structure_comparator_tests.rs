#[cfg(test)]
mod tests {
    use crate::structure_comparator::*;
    use crate::type_extractor::{PropertyDefinition, TypeDefinition, TypeKind};
    use crate::typescript_structure_adapter::*;

    #[test]
    fn test_structure_comparison_basic() {
        let comparator = StructureComparator::new(ComparisonOptions::default());

        let struct1 = Structure {
            identifier: StructureIdentifier {
                name: "User".to_string(),
                kind: StructureKind::Interface,
            },
            members: vec![
                StructureMember {
                    name: "id".to_string(),
                    value_type: "string".to_string(),
                    modifiers: vec![],
                },
                StructureMember {
                    name: "name".to_string(),
                    value_type: "string".to_string(),
                    modifiers: vec![],
                },
            ],
        };

        let struct2 = Structure {
            identifier: StructureIdentifier {
                name: "Person".to_string(),
                kind: StructureKind::Interface,
            },
            members: vec![
                StructureMember {
                    name: "id".to_string(),
                    value_type: "string".to_string(),
                    modifiers: vec![],
                },
                StructureMember {
                    name: "name".to_string(),
                    value_type: "string".to_string(),
                    modifiers: vec![],
                },
            ],
        };

        let result = comparator.compare(&struct1, &struct2);

        // Should have high structural similarity (same members)
        assert!(result.member_similarity > 0.9);
        // Should have lower naming similarity (different names)
        assert!(result.identifier_similarity < 0.5);
        // Overall should be reasonably high
        assert!(result.overall_similarity > 0.6);
    }

    #[test]
    fn test_typescript_adapter() {
        let comparator = TypeScriptStructureComparator::new();

        let type1 = TypeDefinition {
            name: "User".to_string(),
            kind: TypeKind::Interface,
            properties: vec![PropertyDefinition {
                name: "id".to_string(),
                type_annotation: "string".to_string(),
                optional: false,
                readonly: false,
            }],
            generics: vec![],
            extends: vec![],
            start_line: 1,
            end_line: 5,
            file_path: "test.ts".to_string(),
            has_ignore_directive: false,
        };

        let type2 = TypeDefinition {
            name: "User".to_string(),
            kind: TypeKind::Interface,
            properties: vec![PropertyDefinition {
                name: "id".to_string(),
                type_annotation: "string".to_string(),
                optional: false,
                readonly: false,
            }],
            generics: vec![],
            extends: vec![],
            start_line: 10,
            end_line: 15,
            file_path: "test.ts".to_string(),
            has_ignore_directive: false,
        };

        let result =
            comparator.comparator.compare(&Structure::from(type1), &Structure::from(type2));

        // Identical types should have very high similarity
        assert!(result.overall_similarity > 0.95);
        assert!(result.differences.missing_members.is_empty());
        assert!(result.differences.extra_members.is_empty());
    }
}
