//! Cargo warns about a workspace dependency nobody uses; keep the build warning-free.
use std::fs;
use std::path::Path;

#[test]
fn every_workspace_dependency_has_a_user() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap().replace('\r', "");
    let table = manifest.split("[workspace.dependencies]\n").nth(1).unwrap().split("\n[").next().unwrap();
    let members: String = fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|d| fs::read_to_string(d.unwrap().path().join("Cargo.toml")).unwrap_or_default())
        .collect();
    let unused: Vec<&str> = table
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('=').map(|(name, _)| name.trim()))
        .filter(|name| {
            !members.lines().any(|l| {
                l.strip_prefix(name).is_some_and(|rest| rest.starts_with(['.', ' ', '=']) && rest.contains("workspace"))
            })
        })
        .collect();
    assert!(unused.is_empty(), "unused workspace dependencies: {unused:?}");
}
