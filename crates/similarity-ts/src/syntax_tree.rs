//! Full-fidelity syntax trees for similarity comparison, and the function units inside them.
//!
//! One visitor pass over a file's AST produces a pre-order flat tree of the whole file:
//!
//! * every runtime AST node becomes a tree node, labelled with its node kind. Operators are
//!   part of the label, so `a + b` and `a - b` differ structurally;
//! * identifiers and literals carry a value (name, string, number...). Two nodes of the same
//!   kind with different values count as a *rename*, which is cheaper than a structural change;
//! * TypeScript type annotations, type declarations and imports are dropped: code that differs
//!   only in its types is still a duplicate. Wrappers that do not change behavior
//!   (parentheses, `as`, `satisfies`, `!`) are transparent;
//! * whitespace-only JSX text is dropped (formatting noise).
//!
//! Every function-like node (declarations, expressions, arrows, methods, callbacks) becomes a
//! [`FunctionUnit`]. Because pre-order subtrees are contiguous, a unit is just a range of the
//! file tree, so nested functions share storage with their parents.

use crate::ignore_directive::has_similarity_ignore_directive_in_lines;
use oxc_ast::ast::*;
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::HashMap;

/// Value id meaning "this node has no value".
pub const NO_VALUE: u32 = 0;

/// Pre-order flat tree of one file.
#[derive(Debug, Default)]
pub struct FileTree {
    /// Node kind, with the operator folded in for operator nodes.
    pub labels: Vec<u32>,
    /// Interned value (identifier name, literal...), `NO_VALUE` if none. Ids are file-local
    /// (see `values_table`) until merged into a global id space.
    pub values: Vec<u32>,
    /// Subtree size of each node (the node itself included).
    pub sizes: Vec<u32>,
    /// File-local value strings; index 0 is the empty "no value" entry.
    pub values_table: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    Function,
    Method,
    Constructor,
    Getter,
    Setter,
    /// Arrow function or function expression bound to a name (`const f = () => {}`).
    Bound,
    /// Function value of an object or class property.
    Property,
    /// Function passed as an argument (`useEffect(() => ...)`, `it("...", () => ...)`).
    Callback,
    /// JSX event handler or render prop (`onClick={() => ...}`).
    Handler,
    Anonymous,
}

#[derive(Debug, Clone)]
pub struct FunctionUnit {
    /// Index of the function node in the file tree; the unit spans
    /// `root..root + size` of the file tree arrays.
    pub root: u32,
    pub size: u32,
    pub name: String,
    pub kind: UnitKind,
    pub class_name: Option<String>,
    /// Index (in the file's unit list) of the innermost enclosing unit.
    pub parent: Option<u32>,
    pub span: Span,
    pub start_line: u32,
    pub end_line: u32,
    pub ignored: bool,
}

impl FunctionUnit {
    pub fn line_count(&self) -> u32 {
        self.end_line - self.start_line + 1
    }

    pub fn display_name(&self) -> String {
        match &self.class_name {
            Some(class)
                if matches!(
                    self.kind,
                    UnitKind::Method
                        | UnitKind::Constructor
                        | UnitKind::Getter
                        | UnitKind::Setter
                        | UnitKind::Property
                ) =>
            {
                format!("{class}.{}", self.name)
            }
            _ => self.name.clone(),
        }
    }
}

/// Build the file tree and its function units from a parsed program.
pub fn build(program: &Program<'_>, source: &str) -> (FileTree, Vec<FunctionUnit>) {
    let mut builder = Builder::new(source);
    builder.visit_program(program);
    builder.finish()
}

struct Pending {
    name: String,
    kind: UnitKind,
    /// Span used for line numbers (e.g. the whole method, including its key).
    display_span: Option<Span>,
}

struct Builder<'s> {
    source: &'s str,
    tree: FileTree,
    value_ids: HashMap<String, u32>,
    /// For each `enter_node`, the emitted node index (None for transparent nodes).
    open: Vec<Option<u32>>,
    units: Vec<FunctionUnit>,
    unit_stack: Vec<u32>,
    class_stack: Vec<Option<String>>,
    /// Names for upcoming function nodes, keyed by the function's start offset.
    pending: HashMap<u32, Pending>,
    newline_offsets: Vec<usize>,
    lines: Vec<&'s str>,
}

impl<'s> Builder<'s> {
    fn new(source: &'s str) -> Self {
        let newline_offsets =
            source.bytes().enumerate().filter_map(|(i, b)| (b == b'\n').then_some(i)).collect();
        Builder {
            source,
            tree: FileTree { values_table: vec![String::new()], ..FileTree::default() },
            value_ids: HashMap::new(),
            open: Vec::new(),
            units: Vec::new(),
            unit_stack: Vec::new(),
            class_stack: Vec::new(),
            pending: HashMap::new(),
            newline_offsets,
            lines: source.lines().collect(),
        }
    }

    fn finish(mut self) -> (FileTree, Vec<FunctionUnit>) {
        for unit in &mut self.units {
            unit.size = self.tree.sizes[unit.root as usize];
        }
        (self.tree, self.units)
    }

    fn line_of(&self, offset: u32) -> u32 {
        let offset = offset as usize;
        (self.newline_offsets.partition_point(|&nl| nl < offset) + 1) as u32
    }

    fn intern(&mut self, value: &str) -> u32 {
        if let Some(&id) = self.value_ids.get(value) {
            return id;
        }
        let id = self.tree.values_table.len() as u32;
        self.tree.values_table.push(value.to_string());
        self.value_ids.insert(value.to_string(), id);
        id
    }

    fn text(&self, span: Span, max: usize) -> String {
        let text = self.source.get(span.start as usize..span.end as usize).unwrap_or("");
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > max {
            let cut: String = text.chars().take(max).collect();
            format!("{cut}…")
        } else {
            text
        }
    }

    fn name_function(
        &mut self,
        function_start: u32,
        name: String,
        kind: UnitKind,
        span: Option<Span>,
    ) {
        self.pending.insert(function_start, Pending { name, kind, display_span: span });
    }

    /// Start a unit for the function node that is about to be emitted.
    fn begin_unit(&mut self, span: Span, own_name: Option<String>, default_kind: UnitKind) {
        let pending = self.pending.remove(&span.start);
        let (name, kind, display_span) = match (pending, own_name) {
            (Some(p), own) => (own.unwrap_or(p.name), p.kind, p.display_span.unwrap_or(span)),
            (None, Some(own)) => (own, default_kind, span),
            (None, None) => {
                let name = match self.unit_stack.last() {
                    Some(&parent) => format!("<anonymous in {}>", self.units[parent as usize].name),
                    None => "<anonymous>".to_string(),
                };
                (name, UnitKind::Anonymous, span)
            }
        };
        let start_line = self.line_of(display_span.start);
        let unit = FunctionUnit {
            root: self.tree.labels.len() as u32,
            size: 0,
            name,
            kind,
            class_name: self.class_stack.last().cloned().flatten(),
            parent: self.unit_stack.last().copied(),
            span: display_span,
            start_line,
            end_line: self.line_of(display_span.end),
            ignored: has_similarity_ignore_directive_in_lines(&self.lines, start_line as usize),
        };
        self.unit_stack.push(self.units.len() as u32);
        self.units.push(unit);
    }

    fn end_unit(&mut self) {
        self.unit_stack.pop();
    }
}

/// Start offset of `expr` if it is (possibly wrapped) a function or arrow function.
fn function_start(expr: &Expression<'_>) -> Option<u32> {
    match expr {
        Expression::FunctionExpression(f) => Some(f.span.start),
        Expression::ArrowFunctionExpression(f) => Some(f.span.start),
        Expression::ParenthesizedExpression(e) => function_start(&e.expression),
        Expression::TSAsExpression(e) => function_start(&e.expression),
        Expression::TSSatisfiesExpression(e) => function_start(&e.expression),
        Expression::TSNonNullExpression(e) => function_start(&e.expression),
        _ => None,
    }
}

fn unwrap_expression<'b, 'a>(expr: &'b Expression<'a>) -> &'b Expression<'a> {
    match expr {
        Expression::ParenthesizedExpression(e) => unwrap_expression(&e.expression),
        Expression::TSAsExpression(e) => unwrap_expression(&e.expression),
        Expression::TSSatisfiesExpression(e) => unwrap_expression(&e.expression),
        Expression::TSNonNullExpression(e) => unwrap_expression(&e.expression),
        _ => expr,
    }
}

fn label_of(kind: &AstKind<'_>) -> u32 {
    let op = match kind {
        AstKind::BinaryExpression(e) => e.operator as u32 + 1,
        AstKind::LogicalExpression(e) => e.operator as u32 + 1,
        AstKind::UnaryExpression(e) => e.operator as u32 + 1,
        AstKind::UpdateExpression(e) => (e.operator as u32) * 2 + u32::from(e.prefix) + 1,
        AstKind::AssignmentExpression(e) => e.operator as u32 + 1,
        _ => 0,
    };
    ((kind.ty() as u32) << 8) | op
}

fn is_transparent(kind: &AstKind<'_>) -> bool {
    matches!(
        kind,
        AstKind::ParenthesizedExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSInstantiationExpression(_)
    )
}

impl<'a> Visit<'a> for Builder<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if is_transparent(&kind) {
            self.open.push(None);
            return;
        }
        let value = match &kind {
            AstKind::IdentifierName(i) => Some(i.name.as_str().to_string()),
            AstKind::IdentifierReference(i) => Some(i.name.as_str().to_string()),
            AstKind::BindingIdentifier(i) => Some(i.name.as_str().to_string()),
            AstKind::LabelIdentifier(i) => Some(i.name.as_str().to_string()),
            AstKind::PrivateIdentifier(i) => Some(i.name.as_str().to_string()),
            AstKind::JSXIdentifier(i) => Some(i.name.as_str().to_string()),
            AstKind::JSXText(t) => {
                Some(t.value.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
            }
            AstKind::StringLiteral(s) => Some(s.value.as_str().to_string()),
            AstKind::NumericLiteral(n) => {
                Some(n.raw.map(|r| r.as_str().to_string()).unwrap_or_else(|| n.value.to_string()))
            }
            AstKind::BigIntLiteral(b) => Some(b.value.as_str().to_string()),
            AstKind::BooleanLiteral(b) => Some(b.value.to_string()),
            AstKind::RegExpLiteral(r) => Some(r.regex.pattern.text.as_str().to_string()),
            AstKind::TemplateElement(t) => Some(t.value.raw.as_str().to_string()),
            _ => None,
        };
        let value = value.map_or(NO_VALUE, |v| self.intern(&v));
        let idx = self.tree.labels.len() as u32;
        self.tree.labels.push(label_of(&kind));
        self.tree.values.push(value);
        self.tree.sizes.push(1);
        self.open.push(Some(idx));
    }

    fn leave_node(&mut self, _kind: AstKind<'a>) {
        if let Some(Some(idx)) = self.open.pop() {
            self.tree.sizes[idx as usize] = (self.tree.labels.len() as u32) - idx;
        }
    }

    // --- Dropped: types, type declarations, imports ---------------------------------------

    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_parameter_declaration(&mut self, _it: &TSTypeParameterDeclaration<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
    fn visit_ts_this_parameter(&mut self, _it: &TSThisParameter<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_import_equals_declaration(&mut self, _it: &TSImportEqualsDeclaration<'a>) {}
    fn visit_import_declaration(&mut self, _it: &ImportDeclaration<'a>) {}
    fn visit_export_all_declaration(&mut self, _it: &ExportAllDeclaration<'a>) {}

    fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
        if !it.value.as_str().trim().is_empty() {
            walk::walk_jsx_text(self, it);
        }
    }

    // --- Function units ---------------------------------------------------------------

    fn visit_function(&mut self, it: &Function<'a>, _flags: ScopeFlags) {
        // Overload signatures and `declare function` have no body.
        let Some(body) = &it.body else { return };
        let own_name = it.id.as_ref().map(|id| id.name.as_str().to_string());
        self.begin_unit(it.span, own_name, UnitKind::Function);
        let kind = AstKind::Function(self.alloc(it));
        self.enter_node(kind);
        // The function's own name is not part of its body: duplicates always differ there.
        self.visit_formal_parameters(&it.params);
        self.visit_function_body(body);
        self.leave_node(kind);
        self.end_unit();
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.begin_unit(it.span, None, UnitKind::Anonymous);
        let kind = AstKind::ArrowFunctionExpression(self.alloc(it));
        self.enter_node(kind);
        self.visit_formal_parameters(&it.params);
        self.visit_function_body(&it.body);
        self.leave_node(kind);
        self.end_unit();
    }

    // --- Naming contexts --------------------------------------------------------------

    fn visit_class(&mut self, it: &Class<'a>) {
        self.class_stack.push(it.id.as_ref().map(|id| id.name.as_str().to_string()));
        walk::walk_class(self, it);
        self.class_stack.pop();
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        let kind = match it.kind {
            MethodDefinitionKind::Constructor => UnitKind::Constructor,
            MethodDefinitionKind::Get => UnitKind::Getter,
            MethodDefinitionKind::Set => UnitKind::Setter,
            MethodDefinitionKind::Method => UnitKind::Method,
        };
        let name = self.key_name(&it.key);
        self.name_function(it.value.span.start, name, kind, Some(it.span));
        walk::walk_method_definition(self, it);
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        if let Some(start) = it.value.as_ref().and_then(function_start) {
            let name = self.key_name(&it.key);
            self.name_function(start, name, UnitKind::Property, Some(it.span));
        }
        walk::walk_property_definition(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if let Some(start) = function_start(&it.value) {
            let name = self.key_name(&it.key);
            self.name_function(start, name, UnitKind::Property, Some(it.span));
        }
        walk::walk_object_property(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init) {
            let name = id.name.as_str().to_string();
            if let Some(start) = function_start(init) {
                self.name_function(start, name, UnitKind::Bound, None);
            } else if let Expression::CallExpression(call) = unwrap_expression(init) {
                // `const Foo = memo((props) => ...)`, `const onSave = useCallback(async () => ...)`:
                // the wrapped function is what the name refers to.
                if let Some(start) =
                    call.arguments.iter().find_map(|a| a.as_expression().and_then(function_start))
                {
                    self.name_function(start, name, UnitKind::Bound, None);
                }
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let Some(start) = function_start(&it.right) {
            let name = self.text(it.left.span(), 60);
            self.name_function(start, name, UnitKind::Bound, None);
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
        let start = match &it.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(f) => Some(f.span.start),
            ExportDefaultDeclarationKind::ArrowFunctionExpression(f) => Some(f.span.start),
            _ => None,
        };
        if let Some(start) = start {
            self.name_function(start, "default export".to_string(), UnitKind::Function, None);
        }
        walk::walk_export_default_declaration(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let label = self.call_label(&it.callee, &it.arguments);
        for arg in &it.arguments {
            if let Some(start) = arg.as_expression().and_then(function_start) {
                if !self.pending.contains_key(&start) {
                    self.name_function(start, label.clone(), UnitKind::Callback, None);
                }
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_jsx_attribute(&mut self, it: &JSXAttribute<'a>) {
        if let Some(JSXAttributeValue::ExpressionContainer(container)) = &it.value {
            if let Some(start) = container.expression.as_expression().and_then(function_start) {
                let name = match &it.name {
                    JSXAttributeName::Identifier(id) => id.name.as_str().to_string(),
                    JSXAttributeName::NamespacedName(n) => {
                        format!("{}:{}", n.namespace.name, n.name.name)
                    }
                };
                let element = self.unit_stack.last().map(|&u| self.units[u as usize].name.clone());
                let name = match element {
                    Some(parent) => format!("{name} handler in {parent}"),
                    None => format!("{name} handler"),
                };
                self.name_function(start, name, UnitKind::Handler, None);
            }
        }
        walk::walk_jsx_attribute(self, it);
    }
}

impl Builder<'_> {
    fn key_name(&self, key: &PropertyKey<'_>) -> String {
        match key {
            PropertyKey::StaticIdentifier(id) => id.name.as_str().to_string(),
            PropertyKey::PrivateIdentifier(id) => format!("#{}", id.name.as_str()),
            PropertyKey::StringLiteral(s) => s.value.as_str().to_string(),
            other => format!("[{}]", self.text(other.span(), 40)),
        }
    }

    /// `it("renders the chart")`, `useEffect`, `items.map`, `server.registerTool("x")`.
    fn call_label(&self, callee: &Expression<'_>, args: &[Argument<'_>]) -> String {
        let callee_text = match unwrap_expression(callee) {
            Expression::Identifier(id) => id.name.as_str().to_string(),
            Expression::StaticMemberExpression(m) => match unwrap_expression(&m.object) {
                Expression::Identifier(obj) => format!("{}.{}", obj.name, m.property.name),
                _ => format!("….{}", m.property.name),
            },
            other => self.text(other.span(), 30),
        };
        let first_string = args.first().and_then(|a| match a.as_expression() {
            Some(Expression::StringLiteral(s)) => Some(s.value.as_str().to_string()),
            Some(Expression::TemplateLiteral(t)) if t.expressions.is_empty() => {
                t.quasis.first().map(|q| q.value.raw.as_str().to_string())
            }
            _ => None,
        });
        match first_string {
            Some(s) => {
                let s: String = if s.chars().count() > 50 {
                    format!("{}…", s.chars().take(50).collect::<String>())
                } else {
                    s
                };
                format!("{callee_text}(\"{s}\")")
            }
            None => format!("{callee_text} callback"),
        }
    }
}

/// Heuristic for generated or minified files, which are not worth reporting duplicates in.
pub fn looks_generated(source: &str) -> Option<&'static str> {
    let head: String = source.lines().take(8).collect::<Vec<_>>().join("\n").to_lowercase();
    for marker in [
        "@generated",
        "auto-generated",
        "autogenerated",
        "do not edit",
        "generated by",
        "this file was generated",
    ] {
        if head.contains(marker) {
            return Some("generated-file header");
        }
    }
    let lines = source.lines().count().max(1);
    if source.len() > 20_000 && source.len() / lines > 300 {
        return Some("minified (very long lines)");
    }
    // Bundler output (esbuild, rollup, webpack) inlines whole dependency trees.
    let mut end = source.len().min(4000);
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    let start = &source[..end];
    if ["__commonJS", "__toESM", "__webpack_require__", "/******/"]
        .iter()
        .any(|m| start.contains(m))
        || source.lines().filter(|l| l.starts_with("// node_modules/")).take(3).count() == 3
    {
        return Some("bundled output");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    fn units_of(source: &str, path: &str) -> (FileTree, Vec<FunctionUnit>) {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, source, SourceType::from_path(path).unwrap()).parse();
        assert!(ret.errors.is_empty(), "{:?}", ret.errors);
        build(&ret.program, source)
    }

    #[test]
    fn names_units_from_context() {
        let source = r#"
export function plain(a: number) { return a; }
export const bound = (x: string) => x.length;
const Wrapped = memo((props: Props) => <div>{props.x}</div>);
class Store {
  load(id: string) { return id; }
  handle = () => 1;
}
const api = { fetchAll() { return []; }, save: async (x) => x };
useEffect(() => { start(); }, []);
it("renders the chart", () => { expect(1).toBe(1); });
export default function () { return 1; }
function Button() { return <button onClick={() => go()}>Go</button>; }
"#;
        let (_, units) = units_of(source, "a.tsx");
        let names: Vec<String> = units.iter().map(FunctionUnit::display_name).collect();
        assert_eq!(
            names,
            vec![
                "plain",
                "bound",
                "Wrapped",
                "Store.load",
                "Store.handle",
                "fetchAll",
                "save",
                "useEffect callback",
                "it(\"renders the chart\")",
                "default export",
                "Button",
                "onClick handler in Button",
            ]
        );
        assert_eq!(units[11].parent, Some(10));
    }

    #[test]
    fn types_and_wrappers_do_not_change_the_tree() {
        let typed = "function f(a: number, b: Map<string, number>): number { return (a as number) + b.get('x')!; }";
        let plain = "function g(a, b) { return a + b.get('x'); }";
        let (t1, u1) = units_of(typed, "a.ts");
        let (t2, u2) = units_of(plain, "b.ts");
        let slice = |t: &FileTree, u: &FunctionUnit| {
            let r = u.root as usize..(u.root + u.size) as usize;
            let values: Vec<String> =
                t.values[r.clone()].iter().map(|&v| t.values_table[v as usize].clone()).collect();
            (t.labels[r.clone()].to_vec(), values, t.sizes[r].to_vec())
        };
        assert_eq!(slice(&t1, &u1[0]), slice(&t2, &u2[0]));
    }

    #[test]
    fn operators_are_part_of_the_label() {
        let (t1, u1) = units_of("function f(a, b) { return a + b; }", "a.ts");
        let (t2, u2) = units_of("function f(a, b) { return a - b; }", "a.ts");
        let labels = |t: &FileTree, u: &FunctionUnit| {
            t.labels[u.root as usize..(u.root + u.size) as usize].to_vec()
        };
        assert_ne!(labels(&t1, &u1[0]), labels(&t2, &u2[0]));
    }

    #[test]
    fn detects_generated_files() {
        assert!(looks_generated("// @generated by protoc\nexport const x = 1;").is_some());
        assert!(looks_generated("/* eslint-disable */\n// Auto-generated file. Do not edit.\n")
            .is_some());
        assert!(looks_generated("export function f() {}\n").is_none());
        assert!(looks_generated("// Generated by Wrangler by running `wrangler types`\n").is_some());
        let bundle = "var __defProp = Object.defineProperty;\nvar __commonJS = (cb, mod) => 1;\n";
        assert_eq!(looks_generated(bundle), Some("bundled output"));
    }
}
