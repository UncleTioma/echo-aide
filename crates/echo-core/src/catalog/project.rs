//! Project folders: type detection and the git-root walk of the Go project launcher.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectInfo {
    pub name: String,
    pub path: String,
    pub project_type: String,
}

fn exists_any(paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| p.exists())
}

fn p(dir: &Path, rel: &str) -> PathBuf {
    dir.join(rel)
}

pub fn is_ignored_project_dir(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        ".git"
            | ".svn"
            | ".hg"
            | "node_modules"
            | "vendor"
            | ".idea"
            | ".vscode"
            | "target"
            | "bin"
            | "obj"
            | "dist"
            | "build"
            | "logs"
            | "mysql"
            | "tmp"
            | "temp"
            | "cache"
            | ".cache"
            | "downloads"
    )
}

fn scan_code_extensions(dir: &Path) -> &'static str {
    let mut exts: Vec<String> = Vec::new();
    for folder in [dir.to_path_buf(), dir.join("src"), dir.join("app")] {
        let Ok(rd) = fs::read_dir(folder) else { continue };
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            if let Some(x) = Path::new(&e.file_name()).extension() {
                exts.push(format!(".{}", x.to_string_lossy().to_lowercase()));
            }
        }
    }
    let has = |s: &[&str]| exts.iter().any(|e| s.contains(&e.as_str()));
    if has(&[".php"]) {
        "PHP"
    } else if has(&[".py"]) {
        "Python"
    } else if has(&[".go"]) {
        "Go"
    } else if has(&[".rs"]) {
        "Rust"
    } else if has(&[".cs"]) {
        "C#"
    } else if has(&[".ts", ".tsx", ".jsx", ".js"]) {
        "Node/TS"
    } else if has(&[".html", ".htm"]) {
        "Web"
    } else if has(&[".cpp", ".c", ".h"]) {
        "C/C++"
    } else if has(&[".java", ".kt"]) {
        "Java"
    } else {
        ""
    }
}

/// "Go", "Go + TS", "Project" when nothing is recognised (Go `detectProjectType`).
pub fn detect_project_type(dir: &Path) -> String {
    let src = dir.join("src");
    let app = dir.join("app");
    let frontend = dir.join("frontend");
    let mut langs: Vec<&str> = Vec::new();
    let mut add = |name: &'static str, found: bool| {
        if found && langs.len() < 2 {
            langs.push(name);
        }
    };
    add("Go", exists_any(&[p(dir, "go.mod"), p(dir, "main.go"), p(&src, "main.go")]));
    add(
        "PHP",
        exists_any(&[
            p(dir, "composer.json"),
            p(&src, "composer.json"),
            p(&app, "composer.json"),
            p(dir, "artisan"),
            p(&src, "artisan"),
        ]),
    );
    add(
        "Node/TS",
        exists_any(&[
            p(dir, "package.json"),
            p(&src, "package.json"),
            p(&frontend, "package.json"),
            p(dir, "tsconfig.json"),
            p(&src, "tsconfig.json"),
            p(dir, "vite.config.ts"),
            p(dir, "vite.config.js"),
            p(&src, "vite.config.js"),
            p(&src, "vite.config.ts"),
        ]),
    );
    add(
        "Python",
        exists_any(&[
            p(dir, "pyproject.toml"),
            p(dir, "requirements.txt"),
            p(dir, "Pipfile"),
            p(dir, "setup.py"),
            p(dir, "manage.py"),
            p(dir, "environment.yml"),
        ]),
    );
    add("Rust", exists_any(&[p(dir, "Cargo.toml"), p(&src, "main.rs"), p(&src, "lib.rs")]));
    add("Java", exists_any(&[p(dir, "pom.xml"), p(dir, "build.gradle"), p(dir, "build.gradle.kts")]));
    add("C/C++", exists_any(&[p(dir, "CMakeLists.txt")]));
    if !langs.is_empty() {
        if langs.len() > 1 {
            for l in langs.iter_mut() {
                if *l == "Node/TS" {
                    *l = "TS";
                }
            }
        }
        return langs.join(" + ");
    }
    if exists_any(&[p(dir, "Makefile")]) {
        return "C/C++".into();
    }
    if exists_any(&[p(dir, "index.html"), p(dir, "index.htm")]) {
        return "Web".into();
    }
    if exists_any(&[p(dir, "docker-compose.yml"), p(dir, "Dockerfile")]) {
        return "Docker".into();
    }
    let scanned = scan_code_extensions(dir);
    if scanned.is_empty() {
        "Project".into()
    } else {
        scanned.into()
    }
}

fn is_git_dir(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn is_linked_worktree(dir: &Path) -> bool {
    let dot_git = dir.join(".git");
    if !dot_git.is_file() {
        return false;
    }
    let Ok(content) = fs::read_to_string(&dot_git) else { return false };
    let line = content.trim_start_matches('\u{feff}').lines().find(|l| !l.trim().is_empty());
    let Some(rest) = line.and_then(|l| l.trim().strip_prefix("gitdir:")) else { return false };
    let mut parts = rest.trim().rsplit(['/', '\\']).filter(|s| !s.is_empty());
    let (Some(name), Some(wt), Some(git)) = (parts.next(), parts.next(), parts.next()) else { return false };
    name != "." && name != ".." && wt.eq_ignore_ascii_case("worktrees") && git.eq_ignore_ascii_case(".git")
}

fn has_child_git_repo(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    rd.flatten().any(|e| {
        e.file_type().map(|t| t.is_dir()).unwrap_or(false)
            && !is_ignored_project_dir(&e.file_name().to_string_lossy())
            && is_git_dir(&e.path())
            && !is_linked_worktree(&e.path())
    })
}

/// Git repos and recognisable project folders under `roots`, at most 3 levels deep (Go `scanProjects`).
pub fn scan_project_roots(roots: &[PathBuf]) -> Vec<ProjectInfo> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<ProjectInfo>, seen: &mut Vec<String>) {
        if depth > 3 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if is_ignored_project_dir(&name) {
                continue;
            }
            let sub = e.path();
            if is_linked_worktree(&sub) {
                continue;
            }
            let mut add = |t: String| {
                let key = sub.to_string_lossy().to_lowercase();
                if !seen.contains(&key) {
                    seen.push(key);
                    out.push(ProjectInfo {
                        name: name.clone(),
                        path: sub.to_string_lossy().into_owned(),
                        project_type: t,
                    });
                }
            };
            if is_git_dir(&sub) {
                add(detect_project_type(&sub));
                continue;
            }
            if has_child_git_repo(&sub) {
                walk(&sub, depth + 1, out, seen);
                continue;
            }
            let t = detect_project_type(&sub);
            if t != "Project" {
                add(t);
                continue;
            }
            if depth < 3 {
                walk(&sub, depth + 1, out, seen);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for r in roots {
        if r.is_dir() {
            walk(r, 1, &mut out, &mut seen);
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}
