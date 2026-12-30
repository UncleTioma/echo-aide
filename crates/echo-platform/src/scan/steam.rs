//! Steam client and installed games from the library folders.

use std::path::{Path, PathBuf};

use echo_core::catalog::{parse_app_manifest, parse_library_folders};

use super::registry::steam_path;

/// `(steam.exe if present, [(appid, name)])`.
pub fn steam() -> (Option<String>, Vec<(String, String)>) {
    let Some(main) = steam_path() else { return (None, Vec::new()) };
    let main = main.replace('/', "\\");
    let exe = Path::new(&main).join("steam.exe");
    let exe = exe.is_file().then(|| exe.to_string_lossy().into_owned());
    let mut libs = vec![main.clone()];
    if let Ok(vdf) = std::fs::read_to_string(Path::new(&main).join("steamapps").join("libraryfolders.vdf")) {
        libs.extend(parse_library_folders(&vdf, &main));
    }
    let mut games = Vec::new();
    for lib in libs {
        let dir: PathBuf = Path::new(&lib).join("steamapps");
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("appmanifest_") && n.ends_with(".acf")
            })
            .collect();
        files.sort();
        for f in files {
            if let Some(g) = std::fs::read_to_string(&f).ok().and_then(|c| parse_app_manifest(&c)) {
                games.push(g);
            }
        }
    }
    (exe, games)
}
