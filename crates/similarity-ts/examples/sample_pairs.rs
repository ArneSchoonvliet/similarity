//! Print random matched function pairs from a similarity band, with their code, for manual
//! precision review.
//!
//!     cargo run --release -p similarity-ts --example sample_pairs -- \
//!         <dir> <threshold> <rename_cost> <band_low> <band_high> <count> [seed] [--include-tests]

use similarity_ts::engine::{self, SearchOptions};
use std::collections::HashMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args[1].clone();
    let threshold: f64 = args[2].parse().unwrap();
    let rename_cost: f32 = args[3].parse().unwrap();
    let (lo, hi): (f64, f64) = (args[4].parse().unwrap(), args[5].parse().unwrap());
    let count: usize = args[6].parse().unwrap();
    let mut seed: u64 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(7);
    let include_tests = args.iter().any(|a| a == "--include-tests");

    let files = engine::discover_files(
        std::slice::from_ref(&dir),
        engine::DEFAULT_FUNCTION_EXTENSIONS,
        &[],
        &[],
    )
    .unwrap();
    let mut parsed = engine::parse_files(&files);
    engine::merge_value_ids(&mut parsed);
    let options =
        SearchOptions { threshold, rename_cost, include_tests, ..SearchOptions::default() };
    let (entries, matches, stats) = engine::find_similar_functions(&parsed, &options);
    eprintln!("functions {} matches {}", stats.functions, stats.matches);

    let band: Vec<_> = matches.iter().filter(|m| m.similarity >= lo && m.similarity < hi).collect();
    eprintln!("pairs in band [{lo}, {hi}): {}", band.len());

    let mut contents: HashMap<usize, String> = HashMap::new();
    for k in 0..count.min(band.len()) {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let m = band[(seed >> 33) as usize % band.len()];
        println!("\n######## PAIR {} — similarity {:.1}%", k + 1, m.similarity * 100.0);
        for e in [m.a, m.b] {
            let entry = &entries[e];
            let file = &parsed[entry.file];
            let content = contents
                .entry(entry.file)
                .or_insert_with(|| std::fs::read_to_string(&file.path).unwrap_or_default());
            let f = entry.function;
            println!(
                "==== {}:{}-{} {} ({} nodes)",
                file.path.display(),
                f.start_line,
                f.end_line,
                f.display_name(),
                f.size
            );
            let text: Vec<&str> = content
                .lines()
                .skip(f.start_line as usize - 1)
                .take((f.end_line - f.start_line + 1).min(45) as usize)
                .collect();
            println!("{}", text.join("\n"));
            if f.line_count() > 45 {
                println!("    … ({} more lines)", f.line_count() - 45);
            }
        }
    }
}
