pub use crate::catalog::{
    canonical_ide_info, detect_project_type, is_editor_slug, is_ignored_project_dir, jetbrains_recent_projects,
    vscode_recent_folders, IdeFound,
};

use crate::catalog::{scan_project_roots, CatalogEntry, CatalogKind, Launch};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_PROJECT_ROOTS: &str = r"d:\dev";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectInfo {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub project_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened: Option<String>,
}

impl From<crate::catalog::ProjectInfo> for ProjectInfo {
    fn from(p: crate::catalog::ProjectInfo) -> Self {
        Self {
            name: p.name,
            path: p.path,
            project_type: p.project_type,
            last_opened: None,
        }
    }
}

impl From<&ProjectInfo> for crate::slash::ProjectItem {
    fn from(p: &ProjectInfo) -> Self {
        Self {
            name: p.name.clone(),
            path: p.path.clone(),
            kind: p.project_type.clone(),
        }
    }
}

pub fn parse_project_roots(roots_str: &str) -> Vec<PathBuf> {
    let raw = if roots_str.trim().is_empty() { DEFAULT_PROJECT_ROOTS } else { roots_str };
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub fn has_child_git_repo(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|entry| {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            return false;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        !is_ignored_project_dir(&name) && entry.path().join(".git").exists()
    })
}

pub fn scan_projects(roots: &[PathBuf]) -> Vec<ProjectInfo> {
    scan_project_roots(roots).into_iter().map(ProjectInfo::from).collect()
}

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

fn file_uri_to_local_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file:///")?;
    let p = percent_decode(rest).replace('/', "\\");
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(p.trim_end_matches('\\').to_string())
    } else {
        None
    }
}

/// Extracts `.code-workspace` file paths from a VS Code-family `storage.json`.
pub fn vscode_workspace_paths(storage_json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(storage_json) else {
        return Vec::new();
    };
    let mut uris = Vec::new();
    if let Some(entries) = v.pointer("/openedPathsList/entries").and_then(|x| x.as_array()) {
        for e in entries {
            if let Some(u) = e.pointer("/workspace/configPath").and_then(|x| x.as_str()) {
                uris.push(u);
            }
        }
    }
    if let Some(workspaces) = v.pointer("/backupWorkspaces/workspaces").and_then(|x| x.as_array()) {
        for w in workspaces {
            if let Some(u) = w.get("configPath").and_then(|x| x.as_str()) {
                uris.push(u);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for u in uris {
        if let Some(p) = file_uri_to_local_path(u) {
            if !out.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
    }
    out
}

const VSCODE_FAMILY_DIRS: &[&str] =
    &["Code", "Code - Insiders", "Cursor", "Antigravity", "Windsurf", "VSCodium", "Positron"];

pub fn collect_ide_recent_projects(appdata_dir: Option<&Path>, user_home: Option<&Path>) -> Vec<ProjectInfo> {
    let Some(appdata) = appdata_dir else {
        return Vec::new();
    };
    let home_s = user_home
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut folder_paths = Vec::new();
    let mut workspace_paths = Vec::new();

    for dir in VSCODE_FAMILY_DIRS {
        let storage = appdata.join(dir).join("User").join("globalStorage").join("storage.json");
        if let Ok(text) = fs::read_to_string(storage) {
            folder_paths.extend(vscode_recent_folders(&text));
            workspace_paths.extend(vscode_workspace_paths(&text));
        }
    }

    let jb = appdata.join("JetBrains");
    if let Ok(rd) = fs::read_dir(&jb) {
        let mut products: Vec<_> = rd.flatten().collect();
        products.sort_by_key(|e| e.file_name());
        for entry in products {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let recent_xml = entry.path().join("options").join("recentProjects.xml");
            if let Ok(text) = fs::read_to_string(recent_xml) {
                folder_paths.extend(jetbrains_recent_projects(&text, &home_s));
            }
        }
    }

    let mut out: Vec<ProjectInfo> = Vec::new();
    for p in folder_paths {
        let path = Path::new(&p);
        if !path.is_dir() || (!home_s.is_empty() && p.eq_ignore_ascii_case(&home_s)) || path.parent().is_none() {
            continue;
        }
        if out.iter().any(|x| x.path.eq_ignore_ascii_case(&p)) {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.clone());
        let project_type = detect_project_type(path);
        out.push(ProjectInfo {
            name,
            path: p,
            project_type,
            last_opened: None,
        });
    }

    for ws in workspace_paths {
        let path = Path::new(&ws);
        if !path.is_file() || out.iter().any(|x| x.path.eq_ignore_ascii_case(&ws)) {
            continue;
        }
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| ws.clone());
        out.push(ProjectInfo {
            name,
            path: ws,
            project_type: "Workspace".to_string(),
            last_opened: None,
        });
    }

    out
}

pub fn scan_all_projects(
    roots: &[PathBuf],
    appdata_dir: Option<&Path>,
    user_home: Option<&Path>,
) -> Vec<ProjectInfo> {
    let mut out = scan_projects(roots);
    for recent in collect_ide_recent_projects(appdata_dir, user_home) {
        if !out.iter().any(|x| x.path.eq_ignore_ascii_case(&recent.path)) {
            out.push(recent);
        }
    }
    out
}

pub fn ides_from_catalog(entries: &[CatalogEntry]) -> Vec<IdeFound> {
    let mut out: Vec<IdeFound> = Vec::new();
    for entry in entries {
        let path = match &entry.launch {
            Launch::Exe { path } => path.as_str(),
            Launch::Shortcut { path, target } => target.as_deref().unwrap_or(path.as_str()),
            _ => continue,
        };
        let is_ide = entry.kind == CatalogKind::Ide || is_editor_slug(&entry.id);
        if !is_ide {
            continue;
        }
        let (slug, name) = canonical_ide_info(&entry.name, &entry.id, path)
            .map(|(s, n)| (s.to_string(), n.to_string()))
            .unwrap_or_else(|| (entry.id.clone(), entry.name.clone()));

        if let Some(prev) = out.iter_mut().find(|i| i.slug.eq_ignore_ascii_case(&slug)) {
            if path.to_ascii_lowercase().ends_with("64.exe")
                && !prev.path.to_ascii_lowercase().ends_with("64.exe")
            {
                prev.path = path.to_string();
            }
            continue;
        }
        out.push(IdeFound { slug, name, path: path.to_string() });
    }
    out
}

pub fn find_ide<'a>(ides: &'a [IdeFound], query: &str) -> Option<&'a IdeFound> {
    let clean = query.trim();
    if clean.is_empty() {
        return None;
    }
    let aliased = super::aliases::resolve_registry_app_alias(clean);
    for candidate in std::iter::once(clean).chain(aliased) {
        if let Some(ide) = ides
            .iter()
            .find(|i| i.slug.eq_ignore_ascii_case(candidate) || i.name.eq_ignore_ascii_case(candidate))
        {
            return Some(ide);
        }
    }
    None
}
