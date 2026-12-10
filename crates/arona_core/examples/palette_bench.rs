//! Palette latency bar: p99 < 2ms over 10,000 items.
//! Run: `cargo run --release -p arona_core --example palette_bench`

use arona_core::commands::PaletteIndex;
use arona_core::{BrowserData, HistoryEntry};
use std::time::Instant;

fn main() {
    let mut data = BrowserData::default_workspace();
    for i in 0..10_000 {
        data.history.push(HistoryEntry {
            url: format!("https://site{}.example.com/path/{i}/article-about-topic-{}", i % 97, i % 13),
            title: format!("Article {i} about topic {} on Site {}", i % 13, i % 97),
            visited_at: chrono::Utc::now(),
            visit_count: (i % 7) as u32,
        });
    }
    let index = PaletteIndex::build(&data, &["General", "Appearance", "Keyboard Shortcuts"]);
    let queries = ["g", "gi", "git", "github", "site4", "article 99", "zzqx", "open dow", "tpc", "example.com/path/42"];
    let mut hits = Vec::with_capacity(index.entries.len());
    let mut times = Vec::new();
    for q in queries {
        let start = times.len();
        for _ in 0..50 {
            let t = Instant::now();
            index.query(q, 14, &mut hits);
            times.push(t.elapsed());
        }
        println!("{q:>22}: max {:?}", times[start..].iter().max().unwrap());
    }
    times.sort();
    let pct = |p: usize| times[(times.len() * p / 100).min(times.len() - 1)];
    println!("items={} queries={} p50={:?} p99={:?} max={:?}", index.entries.len(), times.len(), pct(50), pct(99), times[times.len() - 1]);
    assert!(pct(99).as_micros() < 2000, "p99 over 2ms");
}
