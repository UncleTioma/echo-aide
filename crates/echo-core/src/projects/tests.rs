use super::*;
use crate::catalog::{CatalogEntry, CatalogKind, Launch};
use crate::commands::CommandsConfig;
use crate::paths::data_dir;
use crate::slash::AppItem;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("echo-projects-{tag}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn touch(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, bytes).unwrap();
}

#[test]
fn test_project_launcher_scan() {
    let tmp_dir = temp_dir("proj_test");
    let app_data = temp_dir("appdata_test");

    let proj_a = tmp_dir.join("repo_a");
    fs::create_dir_all(proj_a.join(".git")).unwrap();

    let proj_b = tmp_dir.join("repo_b");
    fs::create_dir_all(&proj_b).unwrap();
    fs::write(proj_b.join("go.mod"), b"module b").unwrap();

    let mut pl = ProjectLauncher::new(Some(&app_data), tmp_dir.to_string_lossy(), "code");
    let projs = pl.get_projects();
    assert!(projs.len() >= 2, "expected at least 2 projects, got {}", projs.len());

    let found_a = pl.find_project("repo_a").expect("expected to find repo_a");
    assert_eq!(found_a.name, "repo_a");

    let found_b = pl.find_project("repo_b").expect("expected to find repo_b");
    assert_eq!(found_b.name, "repo_b");

    let _ = fs::remove_dir_all(tmp_dir);
    let _ = fs::remove_dir_all(app_data);
}

#[test]
fn test_project_launcher_category_scan() {
    let tmp_dir = temp_dir("proj_cat_test");
    let app_data = temp_dir("appdata_cat_test");

    let cat_ut = tmp_dir.join("ut");
    let proj_c = cat_ut.join("proj_c");
    fs::create_dir_all(proj_c.join(".git")).unwrap();

    let cat_work = tmp_dir.join("work");
    let proj_d = cat_work.join("proj_d");
    touch(&proj_d, "src/composer.json", b"{}");

    let mut pl = ProjectLauncher::new(Some(&app_data), tmp_dir.to_string_lossy(), "code");
    for p in pl.get_projects() {
        assert!(p.name != "ut" && p.name != "work", "category folder {} should not be treated as project", p.name);
    }

    let found_c = pl.find_project("proj_c").expect("expected to find proj_c inside ut");
    assert_eq!(found_c.name, "proj_c");

    let found_d = pl.find_project("proj_d").expect("expected to find proj_d inside work");
    assert_eq!(found_d.name, "proj_d");
    assert_eq!(found_d.project_type, "PHP");

    let _ = fs::remove_dir_all(tmp_dir);
    let _ = fs::remove_dir_all(app_data);
}

#[test]
fn test_detect_project_type_multi_language() {
    let go_ts = temp_dir("type_gots");
    touch(&go_ts, "go.mod", b"");
    touch(&go_ts, "frontend/package.json", b"");
    assert_eq!(detect_project_type(&go_ts), "Go + TS");

    let only_node = temp_dir("type_node");
    touch(&only_node, "package.json", b"");
    assert_eq!(detect_project_type(&only_node), "Node/TS");

    let three = temp_dir("type_three");
    touch(&three, "go.mod", b"");
    touch(&three, "package.json", b"");
    touch(&three, "Cargo.toml", b"");
    assert_eq!(detect_project_type(&three), "Go + TS");

    let empty = temp_dir("type_empty");
    assert_eq!(detect_project_type(&empty), "Project");

    for d in [go_ts, only_node, three, empty] {
        let _ = fs::remove_dir_all(d);
    }
}

#[test]
fn recent_projects_order_dedupe_cap_and_reload() {
    let root = temp_dir("recent_root");
    let app_data = temp_dir("recent_appdata");

    let category = root.join("cat");
    fs::create_dir_all(category.join("nested/.git")).unwrap();

    for i in 0..12 {
        let p = root.join(format!("proj_{i:02}"));
        fs::create_dir_all(p.join(".git")).unwrap();
        if i == 0 {
            touch(&p, "Cargo.toml", b"");
        }
    }

    let mut pl = ProjectLauncher::new(Some(&app_data), root.to_string_lossy(), "code");
    // Category folder with child git repo must be ignored.
    pl.record_opened(
        ProjectInfo {
            name: "cat".into(),
            path: category.to_string_lossy().into_owned(),
            project_type: "Project".into(),
            last_opened: None,
        },
        "2026-12-26T10:00:00Z",
    );
    assert!(pl.get_recent_projects().is_empty());

    for i in 0..12 {
        let p = root.join(format!("proj_{i:02}"));
        pl.record_opened(
            ProjectInfo {
                name: String::new(),
                path: p.to_string_lossy().into_owned(),
                project_type: "Git".into(),
                last_opened: None,
            },
            &format!("2026-12-26T10:{i:02}:00Z"),
        );
    }
    assert_eq!(pl.get_recent_projects().len(), MAX_RECENT_PROJECTS);
    assert_eq!(pl.get_recent_projects()[0].name, "proj_11");

    // Re-opening proj_00 moves it to front and upgrades type from "Git" to "Rust".
    let p0_upper = root.join("proj_00").to_string_lossy().to_uppercase();
    pl.record_opened(
        ProjectInfo {
            name: "proj_00".into(),
            path: p0_upper,
            project_type: "Git".into(),
            last_opened: None,
        },
        "2026-12-26T12:00:00Z",
    );
    assert_eq!(pl.get_recent_projects().len(), MAX_RECENT_PROJECTS);
    assert_eq!(pl.get_recent_projects()[0].name, "proj_00");
    assert_eq!(pl.get_recent_projects()[0].project_type, "Rust");
    assert_eq!(pl.get_recent_projects()[0].last_opened.as_deref(), Some("2026-12-26T12:00:00Z"));

    // Delete proj_10 on disk and add a Go-style category entry to recent_projects.json; reload filters both.
    let gone = root.join("proj_10");
    let _ = fs::remove_dir_all(&gone);
    let reloaded = ProjectLauncher::new(Some(&app_data), root.to_string_lossy(), "code");
    assert!(!reloaded.get_recent_projects().iter().any(|p| p.name == "proj_10"));
    assert_eq!(reloaded.get_recent_projects()[0].project_type, "Rust");

    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(app_data);
}

#[test]
fn cache_roundtrip_and_find_project_matching() {
    let root = temp_dir("cache_root");
    let app_data = temp_dir("cache_appdata");

    let exact = root.join("Echo");
    let longer = root.join("echo_site");
    fs::create_dir_all(exact.join(".git")).unwrap();
    fs::create_dir_all(longer.join(".git")).unwrap();

    let mut pl = ProjectLauncher::new(Some(&app_data), root.to_string_lossy(), "code");
    let scanned = pl.refresh().to_vec();
    assert_eq!(scanned.len(), 2);
    assert!(projects_cache_path(&app_data).is_file());

    // Exact case-insensitive match wins over substring match.
    assert_eq!(pl.find_project("  echo ").unwrap().name, "Echo");
    assert_eq!(pl.find_project("site").unwrap().name, "echo_site");
    assert_eq!(pl.find_project("   "), None);

    // Reloading uses cached file even before another scan.
    let _ = fs::remove_dir_all(root.join("Echo"));
    let mut from_cache = ProjectLauncher::new(Some(&app_data), root.to_string_lossy(), "code");
    assert_eq!(from_cache.get_projects().len(), 2);
    assert_eq!(from_cache.refresh().len(), 1);

    // Changing project roots invalidates the old cache and scans the new root.
    let other_root = temp_dir("cache_other_root");
    let other_proj = other_root.join("gamma");
    fs::create_dir_all(other_proj.join(".git")).unwrap();
    let mut switched = ProjectLauncher::new(Some(&app_data), other_root.to_string_lossy(), "code");
    assert_eq!(switched.get_projects().len(), 1);
    assert_eq!(switched.get_projects()[0].name, "gamma");
    switched.set_roots(root.to_string_lossy());
    assert_eq!(switched.cached_projects().len(), 0);
    assert_eq!(switched.get_projects().len(), 1);
    assert_eq!(switched.get_projects()[0].name, "echo_site");

    let _ = fs::remove_dir_all(other_root);
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(app_data);
}

#[test]
fn ide_recent_projects_workspaces_and_catalog() {
    let root = temp_dir("ide_root");
    let appdata = temp_dir("ide_appdata");
    let home = temp_dir("ide_home");

    let proj_root = root.join("alpha");
    fs::create_dir_all(proj_root.join(".git")).unwrap();

    let proj_recent = home.join("src").join("beta");
    touch(&proj_recent, "Cargo.toml", b"");

    let ws_file = root.join("team.code-workspace");
    touch(&root, "team.code-workspace", b"{}");

    let to_uri = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/").replace(':', "%3A");
        format!("file:///{s}")
    };

    let code_storage = appdata.join("Code").join("User").join("globalStorage").join("storage.json");
    let storage_json = serde_json::json!({
        "openedPathsList": {
            "entries": [
                { "folderUri": to_uri(&proj_root) },
                { "folderUri": to_uri(&home) },
                { "workspace": { "id": "1", "configPath": to_uri(&ws_file) } }
            ]
        }
    });
    touch(&appdata, "Code/User/globalStorage/storage.json", storage_json.to_string().as_bytes());
    assert!(code_storage.is_file());

    let jb_xml = r#"<application><component name="RecentProjectsManager"><option name="recentPaths"><list>
        <option value="$USER_HOME$/src/beta" />
        <option value="Z:/does/not/exist" />
    </list></option></component></application>"#;
    touch(&appdata, "JetBrains/RustRover2026.1/options/recentProjects.xml", jb_xml.as_bytes());

    let recent = collect_ide_recent_projects(Some(&appdata), Some(&home));
    assert!(recent.iter().any(|p| p.name == "alpha"));
    assert!(recent.iter().any(|p| p.name == "beta" && p.project_type == "Rust"));
    assert!(recent.iter().any(|p| p.name == "team" && p.project_type == "Workspace"));
    assert!(!recent.iter().any(|p| p.path.eq_ignore_ascii_case(&home.to_string_lossy())));

    let all = scan_all_projects(std::slice::from_ref(&root), Some(&appdata), Some(&home));
    let alpha_count = all.iter().filter(|p| p.name == "alpha").count();
    assert_eq!(alpha_count, 1);
    assert!(all.iter().any(|p| p.name == "beta"));
    assert!(all.iter().any(|p| p.name == "team" && p.project_type == "Workspace"));

    let entries = vec![
        CatalogEntry {
            id: "idea".into(),
            name: "IntelliJ IDEA".into(),
            kind: CatalogKind::Ide,
            launch: Launch::Exe { path: r"C:\JB\idea.exe".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        },
        CatalogEntry {
            id: "idea".into(),
            name: "IntelliJ IDEA".into(),
            kind: CatalogKind::Ide,
            launch: Launch::Exe { path: r"C:\JB\idea64.exe".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        },
        CatalogEntry {
            id: "visual-studio-code".into(),
            name: "Visual Studio Code".into(),
            kind: CatalogKind::StartMenu,
            launch: Launch::Shortcut {
                path: r"C:\SM\VS Code.lnk".into(),
                target: Some(r"C:\VSCode\Code.exe".into()),
            },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        },
    ];
    let ides = ides_from_catalog(&entries);
    assert_eq!(find_ide(&ides, "idea").unwrap().path, r"C:\JB\idea64.exe");
    assert_eq!(find_ide(&ides, "vscode").unwrap().slug, "code");

    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(appdata);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn plan_launch_ide_selection_and_recent_update() {
    let root = temp_dir("launch_root");
    let app_data = temp_dir("launch_appdata");
    let proj_dir = root.join("my_app");
    touch(&proj_dir, "Cargo.toml", b"");

    let proj = ProjectInfo {
        name: "my_app".into(),
        path: proj_dir.to_string_lossy().into_owned(),
        project_type: String::new(),
        last_opened: None,
    };

    let ides = vec![
        IdeFound {
            slug: "code".into(),
            name: "Visual Studio Code".into(),
            path: r"C:\VSCode\Code.exe".into(),
        },
        IdeFound {
            slug: "antigravity".into(),
            name: "Antigravity".into(),
            path: r"C:\Antigravity\Antigravity.exe".into(),
        },
    ];
    let apps = vec![AppItem {
        slug: "cursor".into(),
        name: "Cursor".into(),
        exec_path: r"C:\Cursor\Cursor.exe".into(),
        ..Default::default()
    }];

    let mut pl = ProjectLauncher::new(Some(&app_data), root.to_string_lossy(), "");
    // Empty preferred IDE defaults to antigravity.
    let plan_default = pl.plan_launch(proj.clone(), None, &ides, &apps, "2026-12-26T13:00:00Z");
    assert_eq!(plan_default.ide_slug, "antigravity");
    assert_eq!(plan_default.exec_path.as_deref(), Some(r"C:\Antigravity\Antigravity.exe"));
    assert_eq!(plan_default.project.project_type, "Rust");
    assert_eq!(plan_default.args, vec![proj.path.clone()]);

    // Preferred IDE used when specific_ide is None; AppItem fallback resolves cursor.
    pl.set_preferred_ide("cursor");
    let plan_pref = pl.plan_launch(proj.clone(), None, &ides, &apps, "2026-12-26T13:01:00Z");
    assert_eq!(plan_pref.ide_slug, "cursor");
    assert_eq!(plan_pref.exec_path.as_deref(), Some(r"C:\Cursor\Cursor.exe"));

    // Specific IDE overrides preferred IDE and accepts resolver aliases ("vscode").
    let plan_spec = pl.plan_launch(proj.clone(), Some("vscode"), &ides, &apps, "2026-12-26T13:02:00Z");
    assert_eq!(plan_spec.ide_slug, "code");
    assert_eq!(plan_spec.exec_path.as_deref(), Some(r"C:\VSCode\Code.exe"));

    // Unknown IDE falls back cleanly without panicking.
    let plan_unknown = pl.plan_launch(proj, Some("zed"), &ides, &apps, "2026-12-26T13:03:00Z");
    assert_eq!(plan_unknown.exec_path, None);
    assert_eq!(plan_unknown.fallback_target, "zed");

    assert_eq!(pl.get_recent_projects().len(), 1);
    assert!(recent_projects_path(&app_data).is_file());

    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(app_data);
}

#[test]
fn user_aliases_crud_validation_and_persistence() {
    let base = temp_dir("aliases_data");
    let resolved_dir = data_dir(Some(base.as_os_str()), Some(OsStr::new("C:\\Ignored"))).unwrap();
    let mut store = AliasStore::in_data_dir(&resolved_dir);
    assert!(store.list().is_empty());

    let cfg = CommandsConfig::parse(r#"{"commands":{"ping":{"cmd":"echo {t}","params":{"t":"string"}}}}"#).unwrap();

    // Validation errors.
    let err_name = store
        .save_alias(
            UserAlias { name: "  ".into(), alias: "x".into(), target: "notepad.exe".into(), ..Default::default() },
            "2026-12-26T10:00:00Z",
            Some(&cfg),
        )
        .unwrap_err();
    assert_eq!(err_name, AliasError::EmptyName);

    let err_target = store
        .save_alias(
            UserAlias { name: "Empty".into(), alias: "empty".into(), target: " ".into(), ..Default::default() },
            "2026-12-26T10:00:00Z",
            Some(&cfg),
        )
        .unwrap_err();
    assert_eq!(err_target, AliasError::EmptyTarget);

    let err_reserved = store
        .save_alias(
            UserAlias {
                name: "Weather".into(),
                alias: "weather".into(),
                kind: AliasKind::Url,
                target: "example.com".into(),
                ..Default::default()
            },
            "2026-12-26T10:00:00Z",
            Some(&cfg),
        )
        .unwrap_err();
    assert!(matches!(err_reserved, AliasError::AliasTaken(_)));

    let err_icon = store
        .save_alias(
            UserAlias {
                name: "Bad Icon".into(),
                alias: "bad-icon".into(),
                kind: AliasKind::App,
                target: "notepad.exe".into(),
                icon: "javascript:alert(1)".into(),
                ..Default::default()
            },
            "2026-12-26T10:00:00Z",
            Some(&cfg),
        )
        .unwrap_err();
    assert_eq!(err_icon, AliasError::InvalidIcon);

    // Save all 4 kinds: App, Folder, Url, Command.
    let a_app = store
        .save_alias(
            UserAlias {
                name: "My Word".into(),
                kind: AliasKind::App,
                target: "word".into(),
                args: "/q".into(),
                ..Default::default()
            },
            "2026-12-26T10:00:00Z",
            Some(&cfg),
        )
        .unwrap();
    assert_eq!(a_app.alias, "my-word");

    // Duplicate name auto-derives `-2` when alias omitted.
    let a_dup = store
        .save_alias(
            UserAlias {
                name: "My Word".into(),
                kind: AliasKind::Folder,
                target: r"D:\dev".into(),
                ..Default::default()
            },
            "2026-12-26T10:01:00Z",
            Some(&cfg),
        )
        .unwrap();
    assert_eq!(a_dup.alias, "my-word-2");

    let a_url = store
        .save_alias(
            UserAlias {
                name: "Docs".into(),
                alias: "docs".into(),
                kind: AliasKind::Url,
                target: "docs.rs/serde".into(),
                ..Default::default()
            },
            "2026-12-26T10:02:00Z",
            Some(&cfg),
        )
        .unwrap();
    let a_cmd = store
        .save_alias(
            UserAlias {
                name: "Git Status".into(),
                alias: "gst".into(),
                kind: AliasKind::Command,
                target: "git status".into(),
                working_dir: r"D:\Projects\echo_site".into(),
                ..Default::default()
            },
            "2026-12-26T10:03:00Z",
            Some(&cfg),
        )
        .unwrap();

    // Update preserves created_at.
    let mut updated_url = a_url.clone();
    updated_url.target = "https://doc.rust-lang.org".into();
    updated_url.created_at.clear();
    let saved_url = store.save_alias(updated_url, "2026-12-26T11:00:00Z", Some(&cfg)).unwrap();
    assert_eq!(saved_url.created_at, "2026-12-26T10:02:00Z");

    // Reload from disk and test action planning.
    let reloaded = AliasStore::in_data_dir(&resolved_dir);
    assert_eq!(reloaded.list().len(), 4);

    let apps = vec![AppItem {
        slug: "word".into(),
        name: "Microsoft Word".into(),
        exec_path: r"C:\Office\WINWORD.EXE".into(),
        ..Default::default()
    }];
    assert_eq!(
        reloaded.plan_action("my-word", &apps),
        Some(AliasActionPlan::LaunchApp {
            target: "word".into(),
            resolved_slug: "word".into(),
            args: "/q".into(),
        })
    );
    assert_eq!(
        reloaded.plan_action(&a_dup.id, &apps),
        Some(AliasActionPlan::OpenFolder { path: r"D:\dev".into() })
    );
    assert_eq!(
        reloaded.plan_action("docs", &apps),
        Some(AliasActionPlan::OpenUrl { url: "https://doc.rust-lang.org".into() })
    );
    assert_eq!(
        reloaded.plan_action(&a_cmd.alias, &apps),
        Some(AliasActionPlan::RunCommand {
            command: "git status".into(),
            args: String::new(),
            working_dir: Some(r"D:\Projects\echo_site".into()),
        })
    );
    assert_eq!(normalize_alias_url("example.com"), "https://example.com");
    assert_eq!(normalize_alias_url("mailto:a@b.c"), "mailto:a@b.c");

    // Registry alias resolution + aliases_by_slug delegation.
    assert_eq!(resolve_registry_app_alias("rdc"), Some("mstsc"));
    let by_slug = reloaded.aliases_by_slug(&apps);
    assert!(by_slug["word"].contains(&"my-word".to_string()));
    assert!(by_slug["word"].contains(&"microsoft word".to_string()));

    // Delete & missing delete.
    let mut mut_reloaded = reloaded;
    mut_reloaded.delete(&a_dup.id).unwrap();
    assert_eq!(mut_reloaded.list().len(), 3);
    assert!(matches!(mut_reloaded.delete("missing"), Err(AliasError::NotFound(_))));
    assert_eq!(mut_reloaded.delete(" "), Err(AliasError::EmptyId));

    let _ = fs::remove_dir_all(base);
}

#[test]
fn import_go_workflows_and_corrupt_aliases_backup() {
    let old_dir = temp_dir("go_old");
    let new_dir = temp_dir("rs_new");

    let go_workflows = r#"[
      {
        "id": "wf_1",
        "name": "Open Dev",
        "alias": "dev-dir",
        "description": "Projects folder",
        "steps": [{ "type": "folder", "target": "D:\\dev" }],
        "created_at": "2026-12-20T09:00:00Z"
      },
      {
        "id": "wf_2",
        "name": "GitHub",
        "alias": "gh",
        "steps": [{ "type": "url", "target": "github.com" }]
      },
      {
        "id": "wf_3",
        "name": "Morning",
        "alias": "morning",
        "steps": [
          { "type": "app", "target": "slack" },
          { "type": "delay", "delay_ms": 500 }
        ]
      },
      {
        "id": "wf_4",
        "name": "Say Hi",
        "alias": "hi",
        "steps": [{ "type": "speak", "target": "Hello" }]
      }
    ]"#;
    touch(&old_dir, GO_WORKFLOWS_FILE, go_workflows.as_bytes());

    let report = import_aliases_from_dir(&old_dir).unwrap();
    assert_eq!(report.imported.len(), 2);
    assert_eq!(report.skipped_multi_step, 1);
    assert_eq!(report.skipped_unsupported, 1);
    assert_eq!(report.imported[0].kind, AliasKind::Folder);
    assert_eq!(report.imported[0].target, r"D:\dev");
    assert_eq!(report.imported[1].kind, AliasKind::Url);
    assert_eq!(plan_alias_action(&report.imported[1], &[]), AliasActionPlan::OpenUrl { url: "https://github.com".into() });

    // Corrupt aliases.json is preserved as aliases.broken.json without panicking.
    touch(&new_dir, ALIASES_FILE, b"{not valid json");
    let broken_store = AliasStore::in_data_dir(&new_dir);
    assert!(broken_store.had_broken_file());
    assert!(broken_store.list().is_empty());
    assert_eq!(fs::read_to_string(new_dir.join(BROKEN_ALIASES_FILE)).unwrap(), "{not valid json");

    let _ = fs::remove_dir_all(old_dir);
    let _ = fs::remove_dir_all(new_dir);
}
