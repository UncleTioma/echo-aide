//! File index measurements. Nothing outside the temp folder is written.
//! `index_probe synthetic [N]` - N entries built in memory
//! `index_probe tree [N]`      - N real files generated in %TEMP%, walked, then deleted
//! `index_probe real [query..]`- read-only walk of the default roots (cache kept for `load`)
//! `index_probe load <cache> [query..]` - load a cache in a fresh process and query it

#[cfg(windows)]
mod probe {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    use echo_core::file_index::{load_from_path, save_to_path, Index, IndexBuilder, QUERY_LIMIT};
    use echo_platform::scan::files::{default_roots, hits, scan};
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    const MB: f64 = 1024.0 * 1024.0;
    const WORDS: [&str; 12] = [
        "report",
        "invoice",
        "photo",
        "IMG",
        "screenshot",
        "notes",
        "main",
        "config",
        "backup",
        "draft",
        "Звіт",
        "проєкт",
    ];
    const EXTS: [&str; 8] = ["txt", "docx", "png", "jpg", "rs", "json", "pdf", "md"];

    /// `(working set, peak working set, private bytes)` in MB.
    fn memory() -> (f64, f64, f64) {
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        // SAFETY: `c` is the struct the call fills, with its own size.
        unsafe {
            let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of_val(&c) as u32);
        }
        (c.WorkingSetSize as f64 / MB, c.PeakWorkingSetSize as f64 / MB, c.PagefileUsage as f64 / MB)
    }

    fn mem_line(label: &str) {
        let (ws, peak, private) = memory();
        println!("{label}: working set {ws:.1} MB, peak {peak:.1} MB, private {private:.1} MB");
    }

    fn file_name(n: u32) -> String {
        let n_ = n as usize;
        format!("{}_{}_{n}.{}", WORDS[n_ % WORDS.len()], WORDS[(n_ / 7) % WORDS.len()], EXTS[n_ % EXTS.len()])
    }

    fn describe(i: &Index) {
        println!(
            "entries {}, dirs {}, index tables {:.2} MB ({:.1} B/entry)",
            i.len(),
            i.dir_count(),
            i.heap_bytes() as f64 / MB,
            i.heap_bytes() as f64 / i.len().max(1) as f64
        );
    }

    fn queries(i: &Index, extra: &[String]) {
        let mut list: Vec<String> =
            ["report", "img", "звіт", "a", "zzzz-nothing", "invoice notes"].map(String::from).to_vec();
        list.extend_from_slice(extra);
        for q in list {
            let t = Instant::now();
            let found = hits(i, &[&q], QUERY_LIMIT);
            println!("query {q:?}: {} hits in {:.1} ms", found.len(), t.elapsed().as_secs_f64() * 1000.0);
        }
    }

    fn cache_roundtrip(i: &Index, path: &Path) {
        let t = Instant::now();
        if let Err(e) = save_to_path(path, i) {
            println!("save failed: {e}");
            return;
        }
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        println!("cache saved: {:.2} MB in {:.0} ms", size as f64 / MB, t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        match load_from_path(path) {
            Ok(j) => println!("cache loaded: {} entries in {:.0} ms", j.len(), t.elapsed().as_secs_f64() * 1000.0),
            Err(e) => println!("load failed: {e}"),
        }
    }

    fn synthetic(n: u32) {
        let t = Instant::now();
        let mut b = IndexBuilder::new();
        let Some(root) = b.add_root(r"D:\data") else { return };
        let mut dirs = vec![root];
        for d in 0..n / 20 {
            let parent = dirs[(d as usize * 7) % dirs.len()];
            if let Some(id) =
                b.add_dir(parent, &format!("{}-{d}", WORDS[d as usize % WORDS.len()]), 1_700_000_000 + d as i64)
            {
                dirs.push(id);
            }
        }
        for k in 0..n - n / 20 {
            b.add_file(
                dirs[(k as usize * 13) % dirs.len()],
                &file_name(k),
                1_600_000_000 + (k as i64 * 37) % 90_000_000,
            );
        }
        let i = b.finish(0);
        println!("built in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
        describe(&i);
        mem_line("after build");
        queries(&i, &[]);
    }

    /// Removes the generated tree even if a later step panics.
    struct TempTree(PathBuf);
    impl Drop for TempTree {
        fn drop(&mut self) {
            let t = Instant::now();
            let r = std::fs::remove_dir_all(&self.0);
            println!("tree deleted: {r:?} in {:.0} s", t.elapsed().as_secs_f64());
        }
    }

    fn tree(n: u32) {
        let root = TempTree(std::env::temp_dir().join(format!("echo-index-probe-{}", std::process::id())));
        let t = Instant::now();
        let per_dir = 40;
        let dirs = n / per_dir;
        std::thread::scope(|s| {
            for w in 0..8u32 {
                let root = &root.0;
                s.spawn(move || {
                    for d in (w..dirs).step_by(8) {
                        let dir =
                            root.join(format!("g{}", d % 100)).join(format!("{}-{d}", WORDS[d as usize % WORDS.len()]));
                        if std::fs::create_dir_all(&dir).is_err() {
                            continue;
                        }
                        for f in 0..per_dir {
                            let _ = std::fs::File::create(dir.join(file_name(d * per_dir + f)));
                        }
                    }
                });
            }
        });
        println!("generated ~{n} files in {:.0} s", t.elapsed().as_secs_f64());
        mem_line("before scan");
        let t = Instant::now();
        let Some(i) = scan(std::slice::from_ref(&root.0), &[], &AtomicBool::new(false)) else { return };
        println!("walk + sort: {:.1} s", t.elapsed().as_secs_f64());
        describe(&i);
        mem_line("after scan");
        queries(&i, &[]);
        let cache = std::env::temp_dir().join("echo-index-probe-tree.bin");
        cache_roundtrip(&i, &cache);
        drop(i);
        println!("cache kept for `load`: {}", cache.display());
    }

    fn real(extra: &[String]) {
        let roots = default_roots();
        println!("roots: {}", roots.len());
        mem_line("before scan");
        let t = Instant::now();
        let Some(i) = scan(&roots, &[], &AtomicBool::new(false)) else { return };
        println!("walk + sort: {:.1} s", t.elapsed().as_secs_f64());
        describe(&i);
        mem_line("after scan");
        queries(&i, extra);
        let cache = std::env::temp_dir().join("echo-index-probe-real.bin");
        cache_roundtrip(&i, &cache);
        println!("cache kept for `load` (contains file names, delete it): {}", cache.display());
    }

    fn load(path: &str, extra: &[String]) {
        mem_line("before load");
        let t = Instant::now();
        match load_from_path(Path::new(path)) {
            Ok(i) => {
                println!("loaded in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
                describe(&i);
                mem_line("loaded");
                queries(&i, extra);
                drop(i);
                mem_line("unloaded");
            }
            Err(e) => println!("load failed: {e}"),
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let count = |d: u32| args.get(1).and_then(|s| s.parse().ok()).unwrap_or(d);
        match args.first().map(String::as_str) {
            Some("tree") => tree(count(400_000)),
            Some("real") => real(&args[1..]),
            Some("load") if args.len() > 1 => load(&args[1], &args[2..]),
            _ => synthetic(count(400_000)),
        }
    }
}

fn main() {
    #[cfg(windows)]
    probe::main();
}
