//! Duplicate code blocks: statements or JSX copied into otherwise different functions.

use similarity_ts::blocks::{find_similar_blocks, BlockOptions};
use similarity_ts::engine::{self, SearchOptions};
use std::fs;
use tempfile::tempdir;

/// Reported block pairs as `("file:start-end in name", "file:start-end in name", similarity)`.
fn block_pairs(
    files: &[(&str, &str)],
    min_lines: u32,
    min_nodes: u32,
) -> Vec<(String, String, f64)> {
    let dir = tempdir().unwrap();
    for (name, code) in files {
        fs::write(dir.path().join(name), code).unwrap();
    }
    let root = dir.path().to_string_lossy().to_string();
    let sources = engine::discover_files(&[root], &["ts", "tsx"], &[], &[]).unwrap();
    let mut parsed = engine::parse_files(&sources);
    engine::merge_value_ids(&mut parsed);
    let (entries, matches, _) = engine::find_similar_functions(&parsed, &SearchOptions::default());
    let options = BlockOptions { min_lines, min_nodes, ..BlockOptions::default() };
    let (blocks, _) = find_similar_blocks(&parsed, &options, &entries, &matches);
    let describe = |b: &similarity_ts::blocks::Block| {
        let file = &parsed[b.file];
        let name = b
            .unit(&parsed)
            .map_or("top level".to_string(), |u| file.units[u as usize].display_name());
        format!(
            "{}:{}-{} in {}",
            file.path.file_name().unwrap().to_string_lossy(),
            b.start_line(&parsed),
            b.end_line(&parsed),
            name
        )
    };
    blocks.iter().map(|m| (describe(&m.a), describe(&m.b), m.similarity)).collect()
}

const PROCESSORS: &str = r#"function simpleProcessor(items) {
  const output = [];
  for (let i = 0; i < items.length; i++) {
    if (items[i].value > 0) {
      output.push({
        id: items[i].id,
        value: items[i].value * 2,
        timestamp: new Date(),
      });
    }
  }
  return output;
}

function batchProcessor(batches) {
  const allResults = [];
  for (const batch of batches) {
    const batchResults = [];
    for (let i = 0; i < batch.length; i++) {
      if (batch[i].value > 0) {
        batchResults.push({
          id: batch[i].id,
          value: batch[i].value * 2,
          timestamp: new Date(),
        });
      }
    }
    allResults.push(batchResults);
  }
  return allResults;
}
"#;

#[test]
fn copied_loop_inside_different_functions_is_found() {
    let pairs = block_pairs(&[("processors.ts", PROCESSORS)], 5, 40);
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    let (a, b, similarity) = &pairs[0];
    assert_eq!(a, "processors.ts:2-11 in simpleProcessor");
    assert_eq!(b, "processors.ts:18-27 in batchProcessor");
    assert!(*similarity > 0.9 && *similarity < 1.0, "renamed variables cost: {similarity}");
    // Smaller than the default minimums.
    assert!(block_pairs(&[("processors.ts", PROCESSORS)], 8, 80).is_empty());
}

#[test]
fn blocks_of_matching_functions_are_not_reported_again() {
    let simple = &PROCESSORS[..PROCESSORS.find("function batchProcessor").unwrap()];
    let renamed = simple.replace("simpleProcessor", "copiedProcessor").replace("output", "result");
    // The functions match as a whole, so their loop is not reported again as a block.
    assert!(block_pairs(&[("a.ts", simple), ("b.ts", &renamed)], 5, 40).is_empty());
}

#[test]
fn shared_callback_is_reported_as_a_function_not_a_block() {
    let effect = r#"
  useEffect(() => {
    const controller = new AbortController();
    fetch(`/api/items/${id}`, { signal: controller.signal })
      .then((response) => response.json())
      .then((data) => {
        setItems(data.items);
        setTotal(data.total);
        setLoading(false);
      })
      .catch(() => setLoading(false));
    return () => controller.abort();
  }, [id]);
"#;
    let one = format!(
        "function ItemsPanel({{ id }}) {{\n  const [items, setItems] = useState([]);\n{effect}\n  return <List items={{items}} />;\n}}\n"
    );
    let two = format!(
        "function ItemsTable({{ id, columns }}) {{\n  const sorted = useMemo(() => sortBy(columns, 'order'), [columns]);\n  const [page, setPage] = useState(0);\n{effect}\n  return <Table columns={{sorted}} page={{page}} onPage={{setPage}} />;\n}}\n"
    );
    let pairs = block_pairs(&[("panel.tsx", &one), ("table.tsx", &two)], 5, 40);
    assert!(pairs.is_empty(), "{pairs:?}");
}

#[test]
fn repeated_statements_in_one_block_are_not_reported() {
    let mut body = String::from("function buildIndex(rows) {\n  const index = new Map();\n");
    for field in ["name", "email", "phone", "city", "country", "company"] {
        body.push_str(&format!(
            "  for (const row of rows) {{\n    if (row.{field} != null) {{\n      index.set(`{field}:${{row.{field}}}`, row.id);\n    }}\n  }}\n"
        ));
    }
    body.push_str("  return index;\n}\n");
    let pairs = block_pairs(&[("index.ts", &body)], 3, 20);
    assert!(pairs.is_empty(), "{pairs:?}");
}

#[test]
fn copied_jsx_section_is_found() {
    let section = |title: &str| {
        format!(
            r#"      <section className="card">
        <header className="card-header">
          <h2>{title}</h2>
          <button type="button" onClick={{onClose}} aria-label="Close">
            <CloseIcon />
          </button>
        </header>
        <div className="card-body">
          <p className="muted">Choose a file to upload.</p>
          <input type="file" accept=".csv" onChange={{onFile}} />
        </div>
      </section>"#
        )
    };
    let one = format!(
        "export function ImportDialog({{ onClose, onFile }}) {{\n  const [open] = useState(true);\n  if (!open) return null;\n  return (\n    <Dialog>\n{}\n    </Dialog>\n  );\n}}\n",
        section("Import contacts")
    );
    let two = format!(
        "export function UploadPage({{ onClose, onFile, user }}) {{\n  const greeting = user == null ? 'Welcome' : `Welcome back, ${{user.name}}`;\n  useTitle(greeting);\n  return (\n    <main>\n      <h1>{{greeting}}</h1>\n{}\n    </main>\n  );\n}}\n",
        section("Upload a spreadsheet")
    );
    let pairs = block_pairs(&[("dialog.tsx", &one), ("page.tsx", &two)], 8, 60);
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    assert_eq!(pairs[0].0, "dialog.tsx:6-17 in ImportDialog");
    assert_eq!(pairs[0].1, "page.tsx:7-18 in UploadPage");
}

#[test]
fn ignored_functions_are_skipped() {
    let ignored = PROCESSORS
        .replace("function batchProcessor", "// similarity-ignore\nfunction batchProcessor");
    assert!(block_pairs(&[("processors.ts", &ignored)], 5, 40).is_empty());
}

#[test]
fn same_block_twice_in_one_function_is_found() {
    let code = r#"function reconcile(orders, refunds, ledger) {
  const totals = new Map();
  for (const order of orders) {
    const current = totals.get(order.customerId) ?? 0;
    totals.set(order.customerId, current + order.amount);
  }
  ledger.open(totals.size);
  const cutoff = Date.now() - 86_400_000;
  const refundTotals = new Map();
  for (const refund of refunds) {
    const current = refundTotals.get(refund.customerId) ?? 0;
    refundTotals.set(refund.customerId, current + refund.amount);
  }
  return ledger.close(totals, refundTotals, cutoff);
}
"#;
    let pairs = block_pairs(&[("reconcile.ts", code)], 3, 30);
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    assert_eq!(pairs[0].0, "reconcile.ts:2-6 in reconcile");
    assert_eq!(pairs[0].1, "reconcile.ts:9-13 in reconcile");
}
