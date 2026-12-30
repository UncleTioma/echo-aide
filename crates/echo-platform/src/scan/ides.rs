//! Installed IDEs (known paths, JetBrains folders, PATH) and recent project folders.

use std::path::{Path, PathBuf};

use echo_core::catalog::{
    canonical_ide_info, detect_project_type, jetbrains_recent_projects, scan_project_roots, vscode_recent_folders,
    IdeFound, ProjectInfo,
};

use super::sys::{env_path, sorted_dir};

fn join(base: &Option<PathBuf>, rel: &str) -> Option<PathBuf> {
    base.as_ref().map(|b| b.join(rel))
}

/// `(early, late)`: early = known locations + JetBrains, late = PATH + Notepad (see `RawScan`).
pub fn ides() -> (Vec<IdeFound>, Vec<IdeFound>) {
    let local = env_path("LOCALAPPDATA");
    let pf = env_path("ProgramFiles");
    let pf86 = env_path("ProgramFiles(x86)");
    let appdata = env_path("APPDATA");
    let mut early: Vec<IdeFound> = Vec::new();
    let push = |v: &mut Vec<IdeFound>, slug: &str, name: &str, p: Option<PathBuf>| {
        if let Some(p) = p.filter(|p| p.is_file()) {
            v.push(IdeFound { slug: slug.into(), name: name.into(), path: p.to_string_lossy().into_owned() });
        }
    };
    let known: [(&str, &str, Option<PathBuf>); 16] = [
        ("antigravity", "Antigravity", join(&local, r"Programs\Antigravity\Antigravity.exe")),
        ("antigravity-ide", "Antigravity IDE", join(&local, r"Programs\Antigravity IDE\Antigravity IDE.exe")),
        ("code", "Visual Studio Code", join(&local, r"Programs\Microsoft VS Code\Code.exe")),
        ("code", "Visual Studio Code", join(&pf, r"Microsoft VS Code\Code.exe")),
        ("cursor", "Cursor", join(&local, r"Programs\cursor\Cursor.exe")),
        ("windsurf", "Windsurf", join(&local, r"Programs\Windsurf\Windsurf.exe")),
        ("vscodium", "VSCodium", join(&local, r"Programs\VSCodium\VSCodium.exe")),
        ("positron", "Positron", join(&local, r"Programs\Positron\Positron.exe")),
        ("zed", "Zed", join(&local, r"Programs\Zed\zed.exe")),
        ("zed", "Zed", join(&local, r"Zed\zed.exe")),
        ("notepad++", "Notepad++", join(&pf, r"Notepad++\notepad++.exe")),
        ("notepad++", "Notepad++", join(&pf86, r"Notepad++\notepad++.exe")),
        ("notepad++", "Notepad++", join(&local, r"Programs\Notepad++\notepad++.exe")),
        ("sublime", "Sublime Text", join(&pf, r"Sublime Text\sublime_text.exe")),
        ("sublime", "Sublime Text", join(&pf, r"Sublime Text 3\sublime_text.exe")),
        ("sublime", "Sublime Text", join(&pf86, r"Sublime Text 3\sublime_text.exe")),
    ];
    for (s, n, p) in known {
        push(&mut early, s, n, p);
    }

    let jb_roots: Vec<PathBuf> = [
        join(&pf, "JetBrains"),
        join(&pf86, "JetBrains"),
        join(&local, "Programs"),
        join(&local, r"JetBrains\Toolbox\apps"),
        join(&local, "JetBrains"),
        join(&appdata, "JetBrains"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let bin_exes = |bin: &Path, product: &str, out: &mut Vec<IdeFound>| {
        for (n, is_dir) in sorted_dir(bin) {
            if is_dir || !n.to_lowercase().ends_with(".exe") {
                continue;
            }
            let full = bin.join(&n);
            let full_s = full.to_string_lossy().into_owned();
            if let Some((slug, name)) = canonical_ide_info(product, &echo_core::catalog::slugify(product), &full_s) {
                out.push(IdeFound { slug: slug.into(), name: name.into(), path: full_s });
            }
        }
    };
    for root in jb_roots {
        for (product, is_dir) in sorted_dir(&root) {
            if !is_dir {
                continue;
            }
            let folder = root.join(&product);
            bin_exes(&folder.join("bin"), &product, &mut early);
            let ch0 = folder.join("ch-0");
            for (c, d) in sorted_dir(&ch0) {
                if d {
                    bin_exes(&ch0.join(c).join("bin"), &product, &mut early);
                }
            }
        }
    }

    let mut late = Vec::new();
    let on_path = |exe: &str| -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
    };
    const PATH_IDES: &[(&str, &str, &str)] = &[
        ("antigravity", "Antigravity", "antigravity.exe"),
        ("antigravity-ide", "Antigravity IDE", "antigravity-ide.exe"),
        ("antigravity-ide", "Antigravity IDE", "Antigravity IDE.exe"),
        ("cursor", "Cursor", "cursor.exe"),
        ("code", "Visual Studio Code", "code.exe"),
        ("windsurf", "Windsurf", "windsurf.exe"),
        ("phpstorm", "PhpStorm", "phpstorm64.exe"),
        ("phpstorm", "PhpStorm", "phpstorm.exe"),
        ("goland", "GoLand", "goland64.exe"),
        ("goland", "GoLand", "goland.exe"),
        ("idea", "IntelliJ IDEA", "idea64.exe"),
        ("idea", "IntelliJ IDEA", "idea.exe"),
        ("webstorm", "WebStorm", "webstorm64.exe"),
        ("webstorm", "WebStorm", "webstorm.exe"),
        ("pycharm", "PyCharm", "pycharm64.exe"),
        ("pycharm", "PyCharm", "pycharm.exe"),
        ("rider", "Rider", "rider64.exe"),
        ("rider", "Rider", "rider.exe"),
        ("clion", "CLion", "clion64.exe"),
        ("clion", "CLion", "clion.exe"),
        ("rustrover", "RustRover", "rustrover64.exe"),
        ("rustrover", "RustRover", "rustrover.exe"),
        ("datagrip", "DataGrip", "datagrip64.exe"),
        ("datagrip", "DataGrip", "datagrip.exe"),
        ("rubymine", "RubyMine", "rubymine64.exe"),
        ("rubymine", "RubyMine", "rubymine.exe"),
        ("android-studio", "Android Studio", "studio64.exe"),
        ("fleet", "Fleet", "Fleet.exe"),
        ("notepad++", "Notepad++", "notepad++.exe"),
        ("sublime", "Sublime Text", "subl.exe"),
        ("sublime", "Sublime Text", "sublime_text.exe"),
        ("zed", "Zed", "zed.exe"),
        ("vscodium", "VSCodium", "vscodium.exe"),
        ("positron", "Positron", "positron.exe"),
    ];
    for (s, n, exe) in PATH_IDES {
        if let Some(p) = on_path(exe) {
            late.push(IdeFound { slug: (*s).into(), name: (*n).into(), path: p.to_string_lossy().into_owned() });
        }
    }
    if let Some(root) = env_path("SystemRoot") {
        for p in [root.join(r"System32\notepad.exe"), root.join("notepad.exe")] {
            if p.is_file() {
                late.push(IdeFound {
                    slug: "notepad".into(),
                    name: "Notepad".into(),
                    path: p.to_string_lossy().into_owned(),
                });
                break;
            }
        }
    }
    (early, late)
}

/// Folders named by editors' own "recent" lists (VS Code family and JetBrains).
pub fn recent_projects() -> Vec<ProjectInfo> {
    let Some(appdata) = env_path("APPDATA") else { return Vec::new() };
    let home = env_path("USERPROFILE");
    let home_s = home.as_ref().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    let mut paths: Vec<String> = Vec::new();
    for dir in ["Code", "Code - Insiders", "Cursor", "Antigravity", "Windsurf", "VSCodium", "Positron"] {
        let f = appdata.join(dir).join(r"User\globalStorage\storage.json");
        if let Ok(text) = std::fs::read_to_string(f) {
            paths.extend(vscode_recent_folders(&text));
        }
    }
    let jb = appdata.join("JetBrains");
    for (product, is_dir) in sorted_dir(&jb) {
        if !is_dir {
            continue;
        }
        let f = jb.join(product).join(r"options\recentProjects.xml");
        if let Ok(text) = std::fs::read_to_string(f) {
            paths.extend(jetbrains_recent_projects(&text, &home_s));
        }
    }
    let mut out: Vec<ProjectInfo> = Vec::new();
    for p in paths {
        let path = Path::new(&p);
        if !path.is_dir() || p.eq_ignore_ascii_case(&home_s) || path.parent().is_none() {
            continue;
        }
        if out.iter().any(|x| x.path.eq_ignore_ascii_case(&p)) {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
        out.push(ProjectInfo { name, project_type: detect_project_type(path), path: p });
    }
    out
}

/// Git/project folders under the given roots plus the editors' recent folders.
pub fn projects(roots: &[PathBuf]) -> Vec<ProjectInfo> {
    let mut out = scan_project_roots(roots);
    for r in recent_projects() {
        if !out.iter().any(|x| x.path.eq_ignore_ascii_case(&r.path)) {
            out.push(r);
        }
    }
    out
}
