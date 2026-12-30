//! Read-only: scan this PC's catalog and print counts and timing per source.
//! `cargo run -p echo-platform --example catalog_probe [--list]`

use std::collections::BTreeMap;
use std::time::Instant;

#[cfg(windows)]
fn main() {
    use echo_platform::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};

    let list = std::env::args().any(|a| a == "--list");
    let mut scanner = CatalogScanner::new(ScanOptions::default());
    let t = Instant::now();
    let reports = scanner.rescan(&ALL_SOURCES);
    let scan_ms = t.elapsed().as_secs_f64() * 1000.0;
    for r in &reports {
        println!("raw  {:<11} {:>5}  {:>8.1} ms", format!("{:?}", r.source), r.count, r.millis);
    }
    let t = Instant::now();
    let entries = scanner.entries();
    println!("scan total {scan_ms:.1} ms (parallel), merge {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &entries {
        *kinds.entry(e.kind.label()).or_default() += 1;
    }
    for (k, n) in kinds {
        println!("kind {k:<12} {n:>5}");
    }
    println!("entries {}", entries.len());
    if list {
        for e in &entries {
            println!("{}\t{}\t{}\t{:?}", e.kind.label(), e.id, e.name, e.launch);
        }
    }
}

#[cfg(not(windows))]
fn main() {}
