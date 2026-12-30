//! Steam `libraryfolders.vdf` and `appmanifest_*.acf`, read line by line like the Go scanner.

fn quoted_value(line: &str) -> Option<&str> {
    // `"key"		"value"` -> value (4th piece when split on quotes).
    line.split('"').nth(3)
}

/// Library roots from `steamapps/libraryfolders.vdf`, `\\` unescaped, without the main library.
pub fn parse_library_folders(vdf: &str, main_path: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let line = line.trim();
        if line.starts_with("\"path\"") {
            if let Some(v) = quoted_value(line) {
                let p = v.replace("\\\\", "\\").replace('/', "\\");
                if !p.is_empty() && p != main_path && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// `(appid, name)` of an installed game; the last matching line wins (Go behaviour).
pub fn parse_app_manifest(acf: &str) -> Option<(String, String)> {
    let (mut id, mut name) = (String::new(), String::new());
    for line in acf.lines() {
        let line = line.trim();
        if line.starts_with("\"appid\"") {
            if let Some(v) = quoted_value(line) {
                id = v.to_string();
            }
        } else if line.starts_with("\"name\"") {
            if let Some(v) = quoted_value(line) {
                name = v.to_string();
            }
        }
    }
    (!id.is_empty() && !name.is_empty()).then_some((id, name))
}
