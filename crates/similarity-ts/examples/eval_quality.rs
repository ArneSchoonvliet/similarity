//! Quality benchmark for the function similarity metric.
//!
//!     cargo run --release -p similarity-ts --example eval_quality -- <dir> [samples]
//!
//! 1. Samples real functions from <dir> and creates mutated copies, mimicking how duplicated
//!    code drifts: renamed variables and changed literals, deleted statements, inserted
//!    statements. Reports which share of copies each threshold still recognizes (recall).
//! 2. Scores random pairs of unrelated, similarly sized functions from <dir> (background):
//!    the share above a threshold estimates how often unrelated code would be reported.
//!
//! Both the new metric (full syntax tree, exact tree edit distance) and the original
//! similarity-ts metric are measured on the same pairs.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::scope::ScopeFlags;
use similarity_core::{calculate_tsed_from_code, TSEDOptions};
use similarity_ts::engine;
use similarity_ts::syntax_tree::{self, FunctionUnit, UnitKind};
use similarity_ts::ted::{tree_edit_distance, PostOrder, TedWorkspace, UnitTree};
use std::collections::{HashMap, HashSet};

struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }
}

/// A function as standalone source plus its comparison tree (labels, values, sizes).
struct Snippet {
    source: String,
    /// Text of the function itself (for the original metric).
    function_text: String,
    ext: &'static str,
    lines: u32,
    tree: (Vec<u32>, Vec<u32>, Vec<u32>),
}

#[derive(Default)]
struct Interner(HashMap<String, u32>);
impl Interner {
    fn id(&mut self, s: &str) -> u32 {
        let next = self.0.len() as u32 + 1;
        *self.0.entry(s.to_string()).or_insert(next)
    }
}

fn unit_arrays(
    tree: &syntax_tree::FileTree,
    unit: &FunctionUnit,
    interner: &mut Interner,
) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let r = unit.root as usize..(unit.root + unit.size) as usize;
    let values = tree.values[r.clone()]
        .iter()
        .map(|&v| if v == 0 { 0 } else { interner.id(&tree.values_table[v as usize]) })
        .collect();
    (tree.labels[r.clone()].to_vec(), values, tree.sizes[r].to_vec())
}

/// Parse a standalone snippet and return its outermost function unit's tree and text.
fn snippet_from_source(
    source: String,
    ext: &'static str,
    interner: &mut Interner,
) -> Option<Snippet> {
    let allocator = Allocator::default();
    let ret =
        Parser::new(&allocator, &source, SourceType::from_path(format!("x.{ext}")).ok()?).parse();
    if !ret.errors.is_empty() {
        return None;
    }
    let (tree, units) = syntax_tree::build(&ret.program, &source);
    let unit = units.iter().max_by_key(|u| u.size)?;
    let tree_arrays = unit_arrays(&tree, unit, interner);
    let function_text = source[unit.span.start as usize..unit.span.end as usize].to_string();
    Some(Snippet { lines: unit.line_count(), function_text, ext, tree: tree_arrays, source })
}

/// Collects what the mutations need from a snippet.
#[derive(Default)]
struct Collect {
    depth: u32,
    bindings: HashSet<String>,
    idents: Vec<(Span, String)>,
    strings: Vec<Span>,
    jsx_texts: Vec<Span>,
    statements: Vec<Span>,
}

impl<'a> Visit<'a> for Collect {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.depth += 1;
        walk::walk_function(self, it, flags);
        self.depth -= 1;
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.depth += 1;
        walk::walk_arrow_function_expression(self, it);
        self.depth -= 1;
    }
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if self.depth > 0 {
            self.bindings.insert(it.name.as_str().to_string());
            self.idents.push((it.span, it.name.as_str().to_string()));
        }
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.idents.push((it.span, it.name.as_str().to_string()));
    }
    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        if self.depth > 0 {
            self.strings.push(it.span);
        }
    }
    fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
        if self.depth > 0 && !it.value.as_str().trim().is_empty() {
            self.jsx_texts.push(it.span);
        }
    }
    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        if self.depth > 0 {
            self.statements.extend(it.statements.iter().map(|s| s.span()));
        }
        walk::walk_function_body(self, it);
    }
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        if self.depth > 0 {
            self.statements.extend(it.body.iter().map(|s| s.span()));
        }
        walk::walk_block_statement(self, it);
    }
}

#[derive(Clone, Copy)]
struct Mutation {
    name: &'static str,
    rename: bool,
    delete: usize,
    insert: usize,
}

const MUTATIONS: [Mutation; 5] = [
    Mutation { name: "renamed vars + literals", rename: true, delete: 0, insert: 0 },
    Mutation { name: "1 statement deleted", rename: false, delete: 1, insert: 0 },
    Mutation { name: "2 statements inserted", rename: false, delete: 0, insert: 2 },
    Mutation { name: "renamed + 1 deleted", rename: true, delete: 1, insert: 0 },
    Mutation { name: "renamed + 2 deleted + 1 inserted", rename: true, delete: 2, insert: 1 },
];

fn mutate(
    source: &str,
    ext: &str,
    m: Mutation,
    foreign: &[String],
    rng: &mut Lcg,
) -> Option<String> {
    let allocator = Allocator::default();
    let ret =
        Parser::new(&allocator, source, SourceType::from_path(format!("x.{ext}")).ok()?).parse();
    let mut c = Collect::default();
    c.visit_program(&ret.program);

    let mut edits: Vec<(u32, u32, String)> = Vec::new();
    // Deletions: small statements only, so the function keeps most of its body.
    let total = source.len() as u32;
    let mut deleted: Vec<Span> = Vec::new();
    let mut candidates: Vec<Span> =
        c.statements.iter().copied().filter(|s| (s.end - s.start) * 5 < total).collect();
    for _ in 0..m.delete {
        candidates.retain(|s| deleted.iter().all(|d| s.end <= d.start || s.start >= d.end));
        if candidates.is_empty() {
            return None;
        }
        let s = candidates[rng.below(candidates.len())];
        deleted.push(s);
        edits.push((s.start, s.end, String::new()));
    }
    let inside_deleted = |p: u32| deleted.iter().any(|d| p >= d.start && p < d.end);
    for _ in 0..m.insert {
        let spots: Vec<u32> =
            c.statements.iter().map(|s| s.start).filter(|&p| !inside_deleted(p)).collect();
        if spots.is_empty() || foreign.is_empty() {
            return None;
        }
        let at = spots[rng.below(spots.len())];
        edits.push((at, at, format!("{}\n", foreign[rng.below(foreign.len())])));
    }
    if m.rename {
        for (span, name) in &c.idents {
            if c.bindings.contains(name) && !inside_deleted(span.start) {
                edits.push((span.start, span.end, format!("{name}Alt")));
            }
        }
        let mut literal_ids: HashMap<&str, usize> = HashMap::new();
        for span in &c.strings {
            if !inside_deleted(span.start) {
                let text = &source[span.start as usize..span.end as usize];
                let next = literal_ids.len();
                let id = *literal_ids.entry(text).or_insert(next);
                edits.push((span.start, span.end, format!("\"alt{id}\"")));
            }
        }
        for span in &c.jsx_texts {
            if !inside_deleted(span.start) {
                edits.push((span.start, span.end, "Changed text".to_string()));
            }
        }
    }
    edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = source.to_string();
    let mut last_start = u32::MAX;
    for (start, end, text) in edits {
        if end > last_start {
            continue; // overlapping edit (e.g. shorthand property): skip
        }
        out.replace_range(start as usize..end as usize, &text);
        last_start = start;
    }
    Some(out)
}

fn new_similarity(a: &Snippet, b: &Snippet, rename_cost: f32, ws: &mut TedWorkspace) -> f64 {
    tree_similarity(&a.tree, &b.tree, rename_cost, ws)
}

fn tree_similarity(
    a: &(Vec<u32>, Vec<u32>, Vec<u32>),
    b: &(Vec<u32>, Vec<u32>, Vec<u32>),
    rename_cost: f32,
    ws: &mut TedWorkspace,
) -> f64 {
    let (mut pa, mut pb) = (PostOrder::default(), PostOrder::default());
    pa.load(UnitTree { labels: &a.0, values: &a.1, sizes: &a.2 });
    pb.load(UnitTree { labels: &b.0, values: &b.1, sizes: &b.2 });
    let d = tree_edit_distance(&pa, &pb, rename_cost, ws);
    1.0 - f64::from(d) / a.0.len().max(b.0.len()) as f64
}

/// The original similarity-ts score (coarse tree + top-down distance + size penalties).
fn old_similarity(text1: &str, lines1: u32, text2: &str, lines2: u32) -> f64 {
    let options = TSEDOptions::default();
    let mut s = calculate_tsed_from_code(text1, text2, "a.tsx", "b.tsx", &options).unwrap_or(0.0);
    let avg = f64::from(lines1 + lines2) / 2.0;
    if avg < 10.0 {
        s *= avg / 10.0;
    }
    s
}

fn wrap(unit: &FunctionUnit, text: &str) -> Option<String> {
    match unit.kind {
        UnitKind::Function
            if text.starts_with("function") || text.starts_with("async function") =>
        {
            Some(text.to_string())
        }
        UnitKind::Bound => Some(format!("export const sample = {text};\n")),
        UnitKind::Method | UnitKind::Getter | UnitKind::Setter => {
            Some(format!("class Sample {{\n{text}\n}}\n"))
        }
        _ => None,
    }
}

const RENAME_COSTS: [f32; 3] = [0.3, 0.5, 0.7];
const THRESHOLDS: [f64; 6] = [0.65, 0.7, 0.75, 0.8, 0.85, 0.9];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("usage: eval_quality <dir> [samples]").clone();
    let samples: usize = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(300);

    let files = engine::discover_files(
        std::slice::from_ref(&dir),
        engine::DEFAULT_FUNCTION_EXTENSIONS,
        &[],
        &[],
    )
    .unwrap();
    let parsed = engine::parse_files(&files);

    // Candidate pool: substantial functions from hand-written, non-test code.
    let mut interner = Interner::default();
    let mut pool: Vec<Snippet> = Vec::new();
    let mut contents: HashMap<usize, String> = HashMap::new();
    for (fi, file) in parsed.iter().enumerate() {
        if !file.ok || file.generated.is_some() || file.is_test {
            continue;
        }
        let ext: &'static str = match file.path.extension().and_then(|e| e.to_str()) {
            Some("tsx") => "tsx",
            Some("jsx") => "jsx",
            Some("ts") | Some("mts") | Some("cts") => "ts",
            _ => "js",
        };
        for unit in &file.units {
            if unit.ignored || !(8..=150).contains(&unit.line_count()) || unit.size < 60 {
                continue;
            }
            let content = contents
                .entry(fi)
                .or_insert_with(|| std::fs::read_to_string(&file.path).unwrap_or_default());
            let Some(text) = content.get(unit.span.start as usize..unit.span.end as usize) else {
                continue;
            };
            let Some(source) = wrap(unit, text) else { continue };
            if let Some(snippet) = snippet_from_source(source, ext, &mut interner) {
                pool.push(snippet);
            }
        }
    }
    println!("candidate functions: {}", pool.len());

    let mut rng = Lcg(2026);
    let mut chosen: Vec<usize> = (0..pool.len()).collect();
    for k in 0..chosen.len() {
        let j = k + rng.below(chosen.len() - k);
        chosen.swap(k, j);
    }
    chosen.truncate(samples);

    // Statements from other functions, used as "inserted" code.
    let mut foreign: Vec<String> = Vec::new();
    for &i in chosen.iter().take(200) {
        let s = &pool[i];
        let allocator = Allocator::default();
        let ret = Parser::new(
            &allocator,
            &s.source,
            SourceType::from_path(format!("x.{}", s.ext)).unwrap(),
        )
        .parse();
        let mut c = Collect::default();
        c.visit_program(&ret.program);
        for span in c.statements {
            let text = &s.source[span.start as usize..span.end as usize];
            if text.lines().count() <= 3 {
                foreign.push(text.to_string());
            }
        }
    }

    let mut ws = TedWorkspace::default();
    println!("\n== Recall: mutated copies still recognized (share of copies >= threshold) ==");
    print!("{:<36} {:<12}", "mutation", "metric");
    for t in THRESHOLDS {
        print!(" {:>6}", format!("{t:.2}"));
    }
    println!(" {:>6}", "n");
    for m in MUTATIONS {
        let mut scores: Vec<Vec<f64>> = vec![Vec::new(); RENAME_COSTS.len() + 1];
        for &i in &chosen {
            let original = &pool[i];
            let Some(source) = mutate(&original.source, original.ext, m, &foreign, &mut rng) else {
                continue;
            };
            let Some(copy) = snippet_from_source(source, original.ext, &mut interner) else {
                continue;
            };
            for (k, &r) in RENAME_COSTS.iter().enumerate() {
                scores[k].push(new_similarity(original, &copy, r, &mut ws));
            }
            scores[RENAME_COSTS.len()].push(old_similarity(
                &original.function_text,
                original.lines,
                &copy.function_text,
                copy.lines,
            ));
        }
        for (k, s) in scores.iter().enumerate() {
            let label = if k < RENAME_COSTS.len() {
                format!("new r={}", RENAME_COSTS[k])
            } else {
                "original".to_string()
            };
            print!("{:<36} {:<12}", if k == 0 { m.name } else { "" }, label);
            for t in THRESHOLDS {
                let share = s.iter().filter(|&&x| x >= t).count() as f64 / s.len().max(1) as f64;
                print!(" {:>5.0}%", share * 100.0);
            }
            println!(" {:>6}", s.len());
        }
    }

    // Background: random unrelated pairs of similar size (ratio >= 0.8).
    let mut background: Vec<Vec<f64>> = vec![Vec::new(); RENAME_COSTS.len() + 1];
    let mut tries = 0;
    while background[0].len() < 3000 && tries < 200_000 {
        tries += 1;
        let (i, j) = (rng.below(pool.len()), rng.below(pool.len()));
        let (a, b) = (&pool[i], &pool[j]);
        let (sa, sb) = (a.tree.0.len(), b.tree.0.len());
        if i == j || (sa.min(sb) as f64) < 0.8 * sa.max(sb) as f64 || a.source == b.source {
            continue;
        }
        for (k, &r) in RENAME_COSTS.iter().enumerate() {
            background[k].push(new_similarity(a, b, r, &mut ws));
        }
        background[RENAME_COSTS.len()].push(old_similarity(
            &a.function_text,
            a.lines,
            &b.function_text,
            b.lines,
        ));
    }
    println!("\n== Background: random unrelated pairs of similar size scoring >= threshold ==");
    for (k, s) in background.iter().enumerate() {
        let label = if k < RENAME_COSTS.len() {
            format!("new r={}", RENAME_COSTS[k])
        } else {
            "original".to_string()
        };
        print!("{:<36} {:<12}", "", label);
        for t in THRESHOLDS {
            let share = s.iter().filter(|&&x| x >= t).count() as f64 / s.len().max(1) as f64;
            print!(" {:>5.1}%", share * 100.0);
        }
        println!(" {:>6}", s.len());
    }
}
