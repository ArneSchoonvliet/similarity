//! Function extraction for `--experimental-overlap`: named functions, arrow functions bound
//! to variables and class methods, including nested ones.

use oxc_ast::ast::*;
use oxc_span::Span;

#[derive(Debug, Clone)]
pub struct FunctionDefinition {
    pub name: String,
    pub start_line: u32,
    pub end_line: u32,
}

/// Extract all functions from TypeScript/JavaScript code
pub fn extract_functions(
    filename: &str,
    source_text: &str,
) -> Result<Vec<FunctionDefinition>, String> {
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    let allocator = Allocator::default();
    let source_type = SourceType::from_path(filename).unwrap_or(SourceType::tsx());
    let ret = Parser::new(&allocator, source_text, source_type).parse();

    if !ret.errors.is_empty() {
        // Create a more readable error message
        let error_messages: Vec<String> =
            ret.errors.iter().map(|e| e.message.to_string()).collect();
        return Err(format!("Parse errors: {}", error_messages.join(", ")));
    }

    let mut context = ExtractionContext::new(source_text);
    extract_from_program(&ret.program, &mut context);
    Ok(context.functions)
}

struct ExtractionContext {
    functions: Vec<FunctionDefinition>,
    /// Byte offsets of every '\n', for O(log n) line lookups.
    newline_offsets: Vec<usize>,
}

impl ExtractionContext {
    fn new(source_text: &str) -> Self {
        let newline_offsets = source_text
            .bytes()
            .enumerate()
            .filter_map(|(i, b)| (b == b'\n').then_some(i))
            .collect();
        ExtractionContext { functions: Vec::new(), newline_offsets }
    }

    /// 1-based line of a byte offset: one plus the number of newlines before it.
    fn line_of(&self, offset: u32) -> u32 {
        let offset = offset as usize;
        (self.newline_offsets.partition_point(|&nl| nl < offset) + 1) as u32
    }

    fn record(&mut self, name: String, span: Span) {
        let start_line = self.line_of(span.start);
        let end_line = self.line_of(span.end);
        self.functions.push(FunctionDefinition { name, start_line, end_line });
    }
}

fn extract_from_program(program: &Program, ctx: &mut ExtractionContext) {
    for stmt in &program.body {
        extract_from_statement(stmt, ctx);
    }
}

fn extract_from_statement(stmt: &Statement, ctx: &mut ExtractionContext) {
    match stmt {
        Statement::FunctionDeclaration(func) => extract_named_function(func, ctx),
        Statement::ClassDeclaration(class) => extract_from_class(class, ctx),
        Statement::VariableDeclaration(var_decl) => extract_from_variables(var_decl, ctx),
        Statement::ExportNamedDeclaration(export) => {
            if let Some(decl) = &export.declaration {
                extract_from_declaration(decl, ctx);
            }
        }
        Statement::ExportDefaultDeclaration(export) => {
            if let ExportDefaultDeclarationKind::FunctionDeclaration(func) = &export.declaration {
                let name = func
                    .id
                    .as_ref()
                    .map(|id| id.name.to_string())
                    .unwrap_or_else(|| "default".to_string());
                extract_function(func, name, ctx);
            }
        }
        _ => {}
    }
}

fn extract_from_declaration(decl: &Declaration, ctx: &mut ExtractionContext) {
    match decl {
        Declaration::FunctionDeclaration(func) => extract_named_function(func, ctx),
        Declaration::ClassDeclaration(class) => extract_from_class(class, ctx),
        Declaration::VariableDeclaration(var) => extract_from_variables(var, ctx),
        _ => {}
    }
}

/// Function declarations are only recorded when they have a name.
fn extract_named_function(func: &Function, ctx: &mut ExtractionContext) {
    if let Some(name) = &func.id {
        extract_function(func, name.name.to_string(), ctx);
    }
}

fn extract_function(func: &Function, func_name: String, ctx: &mut ExtractionContext) {
    ctx.record(func_name, func.span);

    // Extract nested functions within the function body
    if let Some(body) = &func.body {
        extract_from_function_body(body, ctx);
    }
}

fn extract_from_class(class: &Class, ctx: &mut ExtractionContext) {
    for element in &class.body.body {
        if let ClassElement::MethodDefinition(method) = element {
            let method_name = match &method.key {
                PropertyKey::StaticIdentifier(ident) => ident.name.to_string(),
                PropertyKey::PrivateIdentifier(ident) => format!("#{}", ident.name),
                _ => "anonymous".to_string(),
            };
            ctx.record(method_name, method.span);

            // Extract nested functions within method body
            if let Some(body) = &method.value.body {
                extract_from_function_body(body, ctx);
            }
        }
    }
}

fn extract_from_variables(var_decl: &VariableDeclaration, ctx: &mut ExtractionContext) {
    for decl in &var_decl.declarations {
        if let Some(Expression::ArrowFunctionExpression(arrow)) = &decl.init {
            if let BindingPattern::BindingIdentifier(ident) = &decl.id {
                ctx.record(ident.name.to_string(), arrow.span);

                // Extract nested functions within arrow function body
                if !arrow.expression {
                    extract_from_function_body(&arrow.body, ctx);
                }
            }
        }
    }
}

fn extract_from_function_body(body: &FunctionBody, ctx: &mut ExtractionContext) {
    for stmt in &body.statements {
        extract_from_statement(stmt, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_functions() {
        let code = r"
            function add(a: number, b: number): number {
                return a + b;
            }

            const multiply = (x: number, y: number) => x * y;

            class Calculator {
                constructor(private initial: number) {}

                add(value: number): number {
                    return this.initial + value;
                }

                subtract(value: number): number {
                    return this.initial - value;
                }
            }

            export function divide(a: number, b: number): number {
                return a / b;
            }
        ";

        let functions = extract_functions("test.ts", code).unwrap();

        assert_eq!(functions.len(), 6);

        let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["add", "multiply", "constructor", "add", "subtract", "divide"]);

        let add = &functions[0];
        assert_eq!((add.start_line, add.end_line), (2, 4));
        let multiply = &functions[1];
        assert_eq!((multiply.start_line, multiply.end_line), (6, 6));
    }

    #[test]
    fn test_extract_nested_functions() {
        let code = r"
function outer() {
    const inner = () => {
        return 1;
    };
    return inner();
}
";
        let functions = extract_functions("test.ts", code).unwrap();
        let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["outer", "inner"]);
        assert_eq!((functions[1].start_line, functions[1].end_line), (3, 5));
    }
}
