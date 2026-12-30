use super::*;
use std::time::Duration;

fn sample() -> Index {
    let mut b = IndexBuilder::new();
    let root = b.add_root(r"C:\Users\me").unwrap();
    let docs = b.add_dir(root, "Documents", 100).unwrap();
    b.add_file(docs, "Report 2026.docx", 500);
    b.add_file(docs, "my-report.txt", 400);
    b.add_file(docs, "xreport.txt", 300);
    b.add_file(docs, "Звіт за рік.xlsx", 450);
    b.add_file(root, "notes.md", 200);
    let sub = b.add_dir(docs, "Archive", 50).unwrap();
    b.add_file(sub, "report-old.pdf", 10);
    b.finish(1_000)
}

fn names(i: &Index, hits: &[Hit]) -> Vec<String> {
    hits.iter().map(|h| i.name(h.entry).to_string()).collect()
}

#[test]
fn ranks_prefix_then_word_start_then_substring() {
    let i = sample();
    let hits = i.search(&["report"], 10);
    // prefix (newest first), word start, substring
    assert_eq!(names(&i, &hits), ["Report 2026.docx", "report-old.pdf", "my-report.txt", "xreport.txt"]);
    assert_eq!(hits.iter().map(|h| h.rank).collect::<Vec<_>>(), [0, 0, 1, 2]);
}

#[test]
fn limit_and_empty_queries() {
    let i = sample();
    assert_eq!(i.search(&["report"], 2).len(), 2);
    assert!(i.search(&["  "], 10).is_empty());
    assert!(i.search(&[], 10).is_empty());
    assert!(i.search(&["report"], 0).is_empty());
    assert!(i.search(&["zzz"], 10).is_empty());
}

#[test]
fn case_insensitive_including_cyrillic() {
    let i = sample();
    assert_eq!(names(&i, &i.search(&["REPORT 2026"], 5)), ["Report 2026.docx"]);
    assert_eq!(names(&i, &i.search(&["звіт"], 5)), ["Звіт за рік.xlsx"]);
    assert_eq!(names(&i, &i.search(&["ЗВІТ"], 5)), ["Звіт за рік.xlsx"]);
    assert_eq!(i.search(&["рік"], 5)[0].rank, 1);
}

#[test]
fn query_variants_act_as_translit_hook() {
    let i = sample();
    // the caller passes the typed text plus its transliteration
    let hits = i.search(&["zvit", "звіт"], 5);
    assert_eq!(names(&i, &hits), ["Звіт за рік.xlsx"]);
}

#[test]
fn all_words_match_anywhere() {
    let i = sample();
    let hits = i.search(&["2026 report"], 5);
    assert_eq!(names(&i, &hits), ["Report 2026.docx"]);
    assert_eq!(hits[0].rank, 3);
}

#[test]
fn paths_are_rebuilt_from_dirs() {
    let i = sample();
    let hit = i.search(&["report-old"], 1)[0];
    assert_eq!(i.path(hit.entry), r"C:\Users\me\Documents\Archive\report-old.pdf");
    let d = i.search(&["archive"], 1)[0];
    assert!(i.is_dir(d.entry));
    assert_eq!(i.path(d.entry), r"C:\Users\me\Documents\Archive");
}

#[test]
fn newest_first_with_stable_ties() {
    let mut b = IndexBuilder::new();
    let r = b.add_root("D:\\").unwrap();
    for n in ["b.txt", "a.txt", "c.txt"] {
        b.add_file(r, n, 7);
    }
    b.add_file(r, "z.txt", 9);
    let i = b.finish(0);
    let hits = i.search(&[".txt"], 10);
    assert_eq!(names(&i, &hits), ["z.txt", "a.txt", "b.txt", "c.txt"]);
}

#[test]
fn rejects_bad_names() {
    let mut b = IndexBuilder::new();
    let r = b.add_root("D:\\").unwrap();
    assert!(!b.add_file(r, "", 0));
    assert!(!b.add_file(r, "a\0b", 0));
    assert!(!b.add_file(r, &"x".repeat(2000), 0));
    assert!(b.add_file(r, "ok", 0));
    assert_eq!(b.len(), 1);
}

#[test]
fn cache_roundtrip() {
    let i = sample();
    let mut bytes = Vec::new();
    write_index(&mut bytes, &i).unwrap();
    let j = read_index(&bytes[..]).unwrap();
    assert_eq!(j.len(), i.len());
    assert_eq!(j.scanned_at(), 1_000);
    let (a, b) = (i.search(&["report"], 10), j.search(&["report"], 10));
    assert_eq!(a, b);
    assert_eq!(i.path(a[0].entry), j.path(b[0].entry));
}

#[test]
fn cache_rejects_damage() {
    let i = sample();
    let mut bytes = Vec::new();
    write_index(&mut bytes, &i).unwrap();
    // flipped byte in the middle
    let mut bad = bytes.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 0x55;
    assert!(read_index(&bad[..]).is_err());
    // truncated
    assert!(matches!(read_index(&bytes[..bytes.len() - 3]), Err(CacheError::Corrupt(_))));
    // wrong version
    let mut v = bytes.clone();
    v[4] = 9;
    assert!(matches!(read_index(&v[..]), Err(CacheError::Corrupt("version"))));
    assert!(matches!(read_index(&b"junk"[..]), Err(CacheError::Corrupt(_))));
    assert!(read_index(&b""[..]).is_err());
}

#[test]
fn cache_file_atomic_save_and_load() {
    let dir = std::env::temp_dir().join(format!("echo-fileindex-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("sub").join("file_index.bin");
    save_to_path(&path, &sample()).unwrap();
    assert!(!path.with_extension("tmp").exists());
    assert_eq!(load_from_path(&path).unwrap().len(), 8);
    assert!(matches!(load_from_path(&dir.join("missing.bin")), Err(CacheError::Io(_))));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn slot_unloads_after_idle_and_use_resets_timer() {
    let s = Duration::from_secs;
    let mut slot = IndexSlot::new();
    assert!(slot.get(s(0)).is_none());
    slot.set(sample(), s(0));
    assert_eq!(slot.unload_in(s(60), IDLE_UNLOAD), Some(s(540)));
    assert!(!slot.unload_if_idle(s(599), IDLE_UNLOAD));
    assert!(slot.get(s(599)).is_some()); // a search resets the timer
    assert!(!slot.unload_if_idle(s(1000), IDLE_UNLOAD));
    assert!(slot.unload_if_idle(s(599 + 600), IDLE_UNLOAD));
    assert!(!slot.is_loaded());
    assert_eq!(slot.unload_in(s(5000), IDLE_UNLOAD), None);
}

#[test]
fn unloaded_snapshot_still_valid_for_running_search() {
    let mut slot = IndexSlot::new();
    slot.set(sample(), Duration::ZERO);
    let held = slot.get(Duration::ZERO).unwrap();
    slot.unload_if_idle(IDLE_UNLOAD, IDLE_UNLOAD);
    assert_eq!(held.search(&["notes"], 1).len(), 1);
}

#[test]
fn scan_delay_rules() {
    assert_eq!(scan_delay(10_000, 0, false), Duration::ZERO);
    assert_eq!(scan_delay(1_000, 400, true), CACHE_INTERVAL - Duration::from_secs(600));
    assert_eq!(scan_delay(5_000, 100, true), STARTUP_DELAY);
    assert_eq!(scan_delay(10, 500, true), CACHE_INTERVAL); // clock went backwards
}

#[test]
fn ignored_dirs_and_exclusions() {
    for d in ["node_modules", "AppData", "$Recycle.Bin", "Program Files (x86)", ".git", "Windows"] {
        assert!(is_ignored_dir(d), "{d}");
    }
    for d in ["Documents", "src", "Projects"] {
        assert!(!is_ignored_dir(d), "{d}");
    }
    let ex = vec![r"D:\Secret".to_string(), "  ".to_string()];
    assert!(is_path_excluded(r"d:\secret", &ex));
    assert!(is_path_excluded("D:/Secret/inner/file.txt", &ex));
    assert!(!is_path_excluded(r"D:\SecretOther", &ex));
}

/// 400k realistic entries must stay within the 15 MB budget (3 tables, exact sizes).
#[test]
fn memory_budget_400k() {
    let words = [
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
    let exts = ["txt", "docx", "png", "jpg", "rs", "json", "pdf", "md"];
    let mut b = IndexBuilder::with_capacity(400_000, 10_000_000);
    let root = b.add_root(r"D:\data").unwrap();
    let mut dirs = vec![root];
    for d in 0..20_000u32 {
        let parent = dirs[(d as usize * 7) % dirs.len()];
        dirs.push(
            b.add_dir(parent, &format!("{}-{d}", words[d as usize % words.len()]), 1_700_000_000 + d as i64).unwrap(),
        );
    }
    for n in 0..380_000u32 {
        let dir = dirs[(n as usize * 13) % dirs.len()];
        let name = format!(
            "{}_{}_{}.{}",
            words[n as usize % words.len()],
            words[(n as usize / 7) % words.len()],
            n,
            exts[n as usize % exts.len()]
        );
        b.add_file(dir, &name, 1_600_000_000 + (n as i64 * 37) % 90_000_000);
    }
    let i = b.finish(1);
    assert_eq!(i.len(), 400_000);
    let bytes = i.heap_bytes();
    assert!(bytes <= 15 * 1024 * 1024, "{bytes} bytes");
    assert!(!i.search(&["invoice_report"], 200).is_empty());
}

/// What a loaded index costs: 12 bytes per entry, its name and terminator, and 8 per directory.
#[test]
fn an_entry_costs_its_name_plus_thirteen_bytes_and_its_share_of_folders() {
    let mut b = IndexBuilder::new();
    let root = b.add_root(r"D:\x").unwrap();
    let mut names = 0;
    let mut dir = root;
    for i in 0..1000 {
        let name = format!("report-{i:05}.txt");
        names += name.len();
        if i % 20 == 0 {
            dir = b.add_dir(root, &name, i).unwrap();
        } else {
            b.add_file(dir, &name, i);
        }
    }
    let index = b.finish(0);
    let folders = (index.dir_count() - 1) * 8;
    let root_bytes = r"D:\x".len() + 1 + 8;
    assert_eq!(index.heap_bytes(), names + 1000 * 13 + folders + root_bytes);
}
