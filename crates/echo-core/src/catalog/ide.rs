//! IDE detection by executable name and parsers for "recent projects" files.

use super::{base_name, ext_lower, is_ignored_exe};

/// An IDE executable the scanner verified on disk (known path, JetBrains folder or PATH).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdeFound {
    pub slug: String,
    pub name: String,
    pub path: String,
}

const EDITOR_KEYWORDS: &[&str] = &[
    "code",
    "vscode",
    "visual-studio-code",
    "vscodium",
    "cursor",
    "windsurf",
    "trae",
    "positron",
    "zed",
    "antigravity",
    "antigravity-ide",
    "phpstorm",
    "goland",
    "idea",
    "intellij",
    "pycharm",
    "webstorm",
    "rider",
    "clion",
    "rustrover",
    "datagrip",
    "rubymine",
    "fleet",
    "android-studio",
    "studio64",
    "sublime",
    "subl",
    "sublime-text",
    "notepad++",
    "notepadplusplus",
    "notepad-plus-plus",
    "npp",
    "notepad",
    "notepad2",
    "notepad3",
    "devenv",
    "visual-studio",
    "visualstudio",
    "kate",
    "geany",
    "atom",
    "brackets",
    "eclipse",
    "netbeans",
    "nvim",
    "neovim",
    "gvim",
    "vim",
    "emacs",
];

/// Slugs of text editors/IDEs: such apps get the current folder when launched (Go `isEditorSlug`).
pub fn is_editor_slug(slug: &str) -> bool {
    let s = slug.trim().to_lowercase();
    if s.is_empty() || s == "explorer" {
        return false;
    }
    // The Go list also matched on a bare prefix, which makes the other two checks redundant.
    EDITOR_KEYWORDS.iter().any(|kw| s.starts_with(kw))
}

/// Map an executable (plus the display name/slug it was found under) to a canonical IDE.
/// Returns `(slug, name)`.
pub fn canonical_ide_info(name: &str, slug: &str, exec_path: &str) -> Option<(&'static str, &'static str)> {
    let base = base_name(exec_path).to_lowercase();
    if is_ignored_exe(&base) {
        return None;
    }
    let ext = ext_lower(exec_path);
    if ext == ".cmd" || ext == ".bat" {
        return None;
    }
    if ["uninstall", "unins000", "helper", "crash", "client", "server"].iter().any(|s| base.contains(s)) {
        return None;
    }
    let path_lower = exec_path.to_lowercase();
    let b = base.as_str();
    let starts = |p: &str| b.starts_with(p);
    // Same order as the Go switch: the first matching case decides.
    let by_exe: Option<(&'static str, &'static str)> = if starts("phpstorm") {
        Some(("phpstorm", "PhpStorm"))
    } else if starts("goland") {
        Some(("goland", "GoLand"))
    } else if starts("idea") {
        Some(("idea", "IntelliJ IDEA"))
    } else if starts("pycharm") {
        Some(("pycharm", "PyCharm"))
    } else if starts("webstorm") {
        Some(("webstorm", "WebStorm"))
    } else if starts("rider") {
        Some(("rider", "Rider"))
    } else if starts("clion") {
        Some(("clion", "CLion"))
    } else if starts("rustrover") {
        Some(("rustrover", "RustRover"))
    } else if starts("datagrip") {
        Some(("datagrip", "DataGrip"))
    } else if starts("rubymine") {
        Some(("rubymine", "RubyMine"))
    } else if starts("studio64") || b == "studio.exe" {
        Some(("android-studio", "Android Studio"))
    } else if starts("fleet") {
        Some(("fleet", "Fleet"))
    } else if starts("antigravity ide") || starts("antigravity-ide") || path_lower.contains("antigravity ide") {
        Some(("antigravity-ide", "Antigravity IDE"))
    } else if starts("antigravity") {
        Some(("antigravity", "Antigravity"))
    } else if starts("cursor") {
        Some(("cursor", "Cursor"))
    } else if starts("windsurf") {
        Some(("windsurf", "Windsurf"))
    } else if starts("code") {
        Some(("code", "Visual Studio Code"))
    } else if starts("vscodium") {
        Some(("vscodium", "VSCodium"))
    } else if starts("positron") {
        Some(("positron", "Positron"))
    } else if starts("zed") {
        Some(("zed", "Zed"))
    } else if starts("trae") {
        Some(("trae", "Trae"))
    } else if starts("sublime") || starts("subl") {
        Some(("sublime", "Sublime Text"))
    } else if starts("notepad++") || starts("npp") {
        Some(("notepad++", "Notepad++"))
    } else if b == "notepad.exe" {
        Some(("notepad", "Notepad"))
    } else if starts("devenv") {
        Some(("visual-studio", "Visual Studio"))
    } else if starts("kate") {
        Some(("kate", "Kate"))
    } else if starts("geany") {
        Some(("geany", "Geany"))
    } else if starts("nvim") || starts("neovim") {
        Some(("neovim", "Neovim"))
    } else if starts("gvim") || b == "vim.exe" {
        Some(("vim", "Vim"))
    } else if starts("emacs") {
        Some(("emacs", "Emacs"))
    } else if starts("eclipse") {
        Some(("eclipse", "Eclipse"))
    } else if starts("netbeans") {
        Some(("netbeans", "NetBeans"))
    } else {
        None
    };
    if let Some((s, n)) = by_exe {
        return Some((s, n));
    }

    let combined = format!("{} {}", name.to_lowercase(), slug.to_lowercase());
    let c = |s: &str| combined.contains(s);
    let e = |s: &str| b.contains(s);
    // Go: a matching case whose inner check fails ends the switch with "not an IDE".
    let r: Option<(&'static str, &'static str)> = if c("phpstorm") {
        e("phpstorm").then_some(("phpstorm", "PhpStorm"))
    } else if c("goland") {
        e("goland").then_some(("goland", "GoLand"))
    } else if c("intellij") || c("idea") {
        e("idea").then_some(("idea", "IntelliJ IDEA"))
    } else if c("pycharm") {
        e("pycharm").then_some(("pycharm", "PyCharm"))
    } else if c("webstorm") {
        e("webstorm").then_some(("webstorm", "WebStorm"))
    } else if c("rider") {
        e("rider").then_some(("rider", "Rider"))
    } else if c("clion") {
        e("clion").then_some(("clion", "CLion"))
    } else if c("rustrover") {
        e("rustrover").then_some(("rustrover", "RustRover"))
    } else if c("datagrip") {
        e("datagrip").then_some(("datagrip", "DataGrip"))
    } else if c("rubymine") {
        e("rubymine").then_some(("rubymine", "RubyMine"))
    } else if c("android studio") {
        e("studio").then_some(("android-studio", "Android Studio"))
    } else if c("notepad++") || c("notepadplusplus") || c("notepad-plus-plus") || c("npp") {
        Some(("notepad++", "Notepad++"))
    } else if c("sublime") || c("subl") {
        Some(("sublime", "Sublime Text"))
    } else if c("antigravity ide") || c("antigravity-ide") || path_lower.contains("antigravity ide") {
        Some(("antigravity-ide", "Antigravity IDE"))
    } else if c("antigravity") {
        Some(("antigravity", "Antigravity"))
    } else if c("cursor") {
        Some(("cursor", "Cursor"))
    } else if c("windsurf") {
        Some(("windsurf", "Windsurf"))
    } else if c("vscodium") {
        Some(("vscodium", "VSCodium"))
    } else if c("visual studio code") || c("vscode") || slug.to_lowercase() == "code" {
        Some(("code", "Visual Studio Code"))
    } else if c("positron") {
        Some(("positron", "Positron"))
    } else if c("zed") {
        Some(("zed", "Zed"))
    } else if c("trae") {
        Some(("trae", "Trae"))
    } else if c("visual studio 20") || c("visual studio 1") {
        Some(("visual-studio", "Visual Studio"))
    } else {
        None
    };
    r
}

// ---- recent projects ----------------------------------------------------------------------

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `file:///c%3A/Users/me/proj` -> `c:\Users\me\proj`; other schemes (remote, vscode-vfs) give `None`.
fn file_uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file:///")?;
    let p = percent_decode(rest).replace('/', "\\");
    // Drive paths only; UNC (`file://server/..`) never reaches here because of the third slash.
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(p.trim_end_matches('\\').to_string())
    } else {
        None
    }
}

/// Folders from a VS Code–family `globalStorage/storage.json` (VS Code, Cursor, Antigravity, ...).
/// Reads `backupWorkspaces.folders`, `profileAssociations.workspaces` and the legacy
/// `openedPathsList.entries`; local `file:` folders only, in file order, without duplicates.
pub fn vscode_recent_folders(storage_json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(storage_json) else {
        return Vec::new();
    };
    let mut uris: Vec<String> = Vec::new();
    if let Some(a) = v.pointer("/openedPathsList/entries").and_then(|x| x.as_array()) {
        for e in a {
            if let Some(u) = e.get("folderUri").and_then(|x| x.as_str()) {
                uris.push(u.to_string());
            }
        }
    }
    if let Some(a) = v.pointer("/backupWorkspaces/folders").and_then(|x| x.as_array()) {
        for e in a {
            if let Some(u) = e.get("folderUri").and_then(|x| x.as_str()) {
                uris.push(u.to_string());
            }
        }
    }
    if let Some(o) = v.pointer("/profileAssociations/workspaces").and_then(|x| x.as_object()) {
        uris.extend(o.keys().cloned());
    }
    let mut out: Vec<String> = Vec::new();
    for u in uris {
        if let Some(p) = file_uri_to_path(&u) {
            if !out.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Paths from JetBrains `options/recentProjects.xml` (`<entry key="$USER_HOME$/proj">`).
/// Only the `recentPaths` list is read, so the many other entries of the file are ignored.
pub fn jetbrains_recent_projects(xml: &str, user_home: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let p = xml_unescape(raw).replace("$USER_HOME$", user_home).replace('/', "\\");
        let b = p.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && !out.iter().any(|x| x.eq_ignore_ascii_case(&p))
        {
            out.push(p);
        }
    };
    if let Some(start) = xml.find("name=\"recentPaths\"") {
        let tail = &xml[start..];
        let end = tail.find("</list>").unwrap_or(tail.len());
        for part in tail[..end].split("<option value=\"").skip(1) {
            if let Some(q) = part.find('"') {
                push(&part[..q]);
            }
        }
    }
    // Newer IDEs keep the list as `<entry key="path">` under additionalInfo.
    for part in xml.split("<entry key=\"").skip(1) {
        if let Some(q) = part.find('"') {
            push(&part[..q]);
        }
    }
    out
}
