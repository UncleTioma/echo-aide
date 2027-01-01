use super::*;
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("echo-catalog-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn touch(dir: &std::path::Path, rel: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"").unwrap();
}

#[test]
fn slugify_matches_go() {
    assert_eq!(slugify("  Visual Studio Code "), "visual-studio-code");
    assert_eq!(slugify("7-Zip (x64) [beta] 'q' \"w\" & co..."), "7-zip-x64-beta-q-w-co");
    assert_eq!(slugify("Спотіфай  Плеєр"), "спотіфай-плеєр");
}

#[test]
fn canonical_ide_info_table() {
    let cases = [
        (
            "PhpStorm 2026.2.3",
            "phpstorm-2026.2.3",
            r"C:\Program Files\JetBrains\PhpStorm 2026.2.3\bin\phpstorm64.exe",
            Some(("phpstorm", "PhpStorm")),
        ),
        (
            "PhpStorm Elevator",
            "phpstorm-2026.2.3",
            r"C:\Program Files\JetBrains\PhpStorm 2026.2.3\bin\elevator.exe",
            None,
        ),
        (
            "PhpStorm FSNotifier",
            "phpstorm-2026.2.3",
            r"C:\Program Files\JetBrains\PhpStorm 2026.2.3\bin\fsnotifier64.exe",
            None,
        ),
        ("Notepad++", "notepad++", r"C:\Program Files\Notepad++\notepad++.exe", Some(("notepad++", "Notepad++"))),
        (
            "Visual Studio Code",
            "visual-studio-code",
            r"C:\Users\User\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            Some(("code", "Visual Studio Code")),
        ),
        (
            "Antigravity",
            "antigravity",
            r"C:\Users\User\AppData\Local\Programs\Antigravity\Antigravity.exe",
            Some(("antigravity", "Antigravity")),
        ),
        (
            "Antigravity IDE",
            "antigravity-ide",
            r"C:\Users\User\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe",
            Some(("antigravity-ide", "Antigravity IDE")),
        ),
        ("code-cmd", "code-cmd", r"C:\Users\User\AppData\Local\Programs\Microsoft VS Code\bin\code.cmd", None),
        ("Notepad", "notepad", r"C:\Windows\System32\notepad.exe", Some(("notepad", "Notepad"))),
    ];
    for (name, slug, path, want) in cases {
        assert_eq!(canonical_ide_info(name, slug, path), want, "{name} {path}");
    }
}

#[test]
fn name_fallback_requires_matching_exe() {
    // Go: the name says PhpStorm but the exe does not -> not an IDE (no fall-through).
    assert_eq!(canonical_ide_info("PhpStorm", "phpstorm", r"C:\x\tool.exe"), None);
    assert_eq!(canonical_ide_info("Sublime Text", "sublime-text", r"C:\x\tool.exe"), Some(("sublime", "Sublime Text")));
}

#[test]
fn filtering_and_acronym() {
    for n in [
        "B9ECED6F.ASUSPCAssistant.AsusKeyboardHost",
        "B9ECED6F.ASUSPCAssistant.AsusMyASUSNotification",
        "B9ECED6F.ASUSPCAssistant.LiveUpdateToastEXE",
        "claude-ssh-askpass",
        "codex-chrome-native-host",
        "ms-teamsupdate",
        "ActionsMcpHost",
        "ShellMcpServers.Packaging",
    ] {
        assert!(is_ignored_app(n), "{n} must be ignored");
    }
    for n in ["Armoury Crate", "Visual Studio Code", "Windows Terminal", "Claude", "7-Zip File Manager"] {
        assert!(!is_ignored_app(n), "{n} must stay");
    }
    assert_eq!(app_acronym("Visual Studio Code"), "vsc");
    assert_eq!(app_acronym("Windows Terminal"), "wt");
    assert_eq!(app_acronym("Claude"), "");
}

#[test]
fn ignored_exes() {
    assert!(is_ignored_exe("Elevator.exe"));
    assert!(is_ignored_exe("unins000.exe"));
    assert!(is_ignored_exe("QtWebHelper.exe"));
    assert!(!is_ignored_exe("Code.exe"));
}

#[test]
fn editor_slugs() {
    assert!(is_editor_slug("code"));
    assert!(is_editor_slug("Visual-Studio"));
    assert!(!is_editor_slug("explorer"));
    assert!(!is_editor_slug("spotify"));
}

#[test]
fn detect_project_type_multi_language() {
    let go_ts = tmp("gots");
    touch(&go_ts, "go.mod");
    touch(&go_ts, "frontend/package.json");
    assert_eq!(detect_project_type(&go_ts), "Go + TS");
    let node = tmp("node");
    touch(&node, "package.json");
    assert_eq!(detect_project_type(&node), "Node/TS");
    let three = tmp("three");
    touch(&three, "go.mod");
    touch(&three, "package.json");
    touch(&three, "Cargo.toml");
    assert_eq!(detect_project_type(&three), "Go + TS");
    let empty = tmp("empty");
    assert_eq!(detect_project_type(&empty), "Project");
    touch(&empty, "a/x.py");
    assert_eq!(detect_project_type(&empty), "Project"); // only dir/src/app are inspected
    touch(&empty, "src/x.py");
    assert_eq!(detect_project_type(&empty), "Python");
    for d in [go_ts, node, three, empty] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn project_roots_scan() {
    let root = tmp("roots");
    std::fs::create_dir_all(root.join("alpha/.git")).unwrap();
    touch(&root, "beta/Cargo.toml");
    touch(&root, "group/inner/.git/HEAD");
    touch(&root, "node_modules/x/package.json");
    touch(&root, "plain/readme.txt");
    let found = scan_project_roots(std::slice::from_ref(&root));
    let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "inner"]);
    assert_eq!(found[1].project_type, "Rust");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn project_roots_skip_linked_worktrees() {
    let root = tmp("worktrees");
    let write_git = |rel: &str, body: &str| {
        let p = root.join(rel).join(".git");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    };
    std::fs::create_dir_all(root.join("main-repo/.git")).unwrap();
    touch(&root, "main-repo/Cargo.toml");
    write_git("repo-wt/wt-one", "gitdir: D:/main-repo/.git/worktrees/wt-one\n");
    touch(&root, "repo-wt/wt-one/Cargo.toml");
    touch(&root, "repo-wt/wt-one/nested/package.json");
    write_git("repo-wt/wt-two", "gitdir: D:\\main-repo\\.git\\worktrees\\wt-two\r\n");
    touch(&root, "repo-wt/wt-two/package.json");
    write_git("submod", "gitdir: ../.git/modules/submod\n");
    write_git("separate", "gitdir: D:/gitdirs/separate\n");
    let found = scan_project_roots(std::slice::from_ref(&root));
    let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["main-repo", "separate", "submod"]);
    let _ = std::fs::remove_dir_all(root);
}

fn sc(path: &str, target: Option<&str>) -> ShortcutRaw {
    ShortcutRaw { path: path.into(), target: target.map(Into::into), icon: None }
}

fn ids(v: &[CatalogEntry]) -> Vec<&str> {
    v.iter().map(|e| e.id.as_str()).collect()
}

#[test]
fn shortcuts_dedupe_by_slug_and_target() {
    let raw = RawScan {
        shortcuts: vec![
            sc(r"C:\SM\Visual Studio Code.lnk", Some(r"C:\P\Code.exe")),
            sc(r"C:\SM\VS Code (copy).lnk", Some(r"c:\p\code.exe")), // same target
            sc(r"C:\SM\Visual Studio Code.lnk", Some(r"C:\Other\a.exe")), // same slug
            sc(r"C:\SM\Uninstall Foo.lnk", Some(r"C:\P\u.exe")),
            sc(r"C:\SM\Foo.lnk", Some(r"C:\P\unins000.exe")), // ignored exe
            sc(r"C:\SM\Docs.url", None),
            sc(r"C:\SM\Packaged.lnk", None), // unresolved: kept as shortcut
            sc(r"C:\SM\readme.txt", None),   // not a shortcut
        ],
        ..Default::default()
    };
    let out = merge(&raw, &|_| false);
    assert_eq!(ids(&out), ["docs", "packaged", "visual-studio-code"]);
    let vsc = out.iter().find(|e| e.id == "visual-studio-code").unwrap();
    assert_eq!(vsc.kind, CatalogKind::StartMenu);
    assert_eq!(vsc.aliases, ["vsc"]);
    assert_eq!(
        vsc.launch,
        Launch::Shortcut { path: r"C:\SM\Visual Studio Code.lnk".into(), target: Some(r"C:\P\Code.exe".into()) }
    );
}

#[test]
fn source_order_first_wins() {
    let raw = RawScan {
        shortcuts: vec![sc(r"C:\SM\Spotify.lnk", Some(r"C:\Users\u\AppData\Roaming\Spotify\Spotify.exe"))],
        programs: vec![
            ProgramRaw { file_name: "Spotify.exe".into(), path: r"C:\L\Programs\Spotify\Spotify.exe".into() }, // slug taken
            ProgramRaw { file_name: "Tool.exe".into(), path: r"C:\L\Programs\Tool.exe".into() },
            ProgramRaw { file_name: "update.exe".into(), path: r"C:\L\Programs\update.exe".into() },
        ],
        apps_folder: vec![
            ("Spotify".into(), "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into()),
            ("Calculator".into(), "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()),
            ("Auto".into(), "Microsoft.AutoGenerated.{1}".into()),
            ("Manual".into(), r"C:\x\manual.chm".into()),
            ("Notepad2".into(), r"C:\L\Programs\Tool.exe".into()), // exe base already seen? only for .exe ids
        ],
        app_paths: vec![
            ("chrome.exe".into(), r#""C:\Program Files\Google\Chrome\chrome.exe""#.into()),
            ("tool.exe".into(), r"C:\L\Programs\Tool.exe".into()), // target seen
            ("setup.exe".into(), r"C:\s\setup.exe".into()),
        ],
        uninstall: vec![
            UninstallRaw {
                display_name: "Chrome Dup".into(),
                exe: r"C:\Program Files\Google\Chrome\chrome.exe".into(),
            },
            UninstallRaw { display_name: "Fancy App".into(), exe: r"C:\Fancy\fancy.exe".into() },
        ],
        ..Default::default()
    };
    let out = merge(&raw, &|_| false);
    let find = |id: &str| out.iter().find(|e| e.id == id);
    assert_eq!(find("spotify").unwrap().kind, CatalogKind::StartMenu);
    assert_eq!(find("tool").unwrap().kind, CatalogKind::Programs);
    assert_eq!(find("calculator").unwrap().kind, CatalogKind::AppsFolder);
    assert_eq!(find("chrome").unwrap().kind, CatalogKind::Registry);
    assert_eq!(
        find("chrome").unwrap().launch,
        Launch::Exe { path: r"C:\Program Files\Google\Chrome\chrome.exe".into() }
    );
    assert_eq!(find("fancy-app").unwrap().kind, CatalogKind::Uninstall);
    assert!(find("auto").is_none() && find("manual").is_none() && find("update").is_none());
    assert!(find("chrome-dup").is_none());
    assert!(find("setup").is_none());
}

#[test]
fn steam_and_ides_and_projects() {
    let raw = RawScan {
        steam_exe: Some(r"C:\Steam\steam.exe".into()),
        steam_games: vec![("620".into(), "Portal 2".into()), ("1".into(), "Steam Setup Tool".into())],
        ides: vec![
            IdeFound { slug: "idea".into(), name: "IntelliJ IDEA".into(), path: r"C:\J\bin\idea.exe".into() },
            IdeFound { slug: "idea".into(), name: "IntelliJ IDEA".into(), path: r"C:\J\bin\idea64.exe".into() },
            IdeFound { slug: "zed".into(), name: "Zed".into(), path: r"C:\gone\zed.exe".into() }, // missing on disk
        ],
        shortcuts: vec![sc(r"C:\SM\Cursor.lnk", Some(r"C:\L\Cursor\Cursor.exe"))],
        projects: vec![
            ProjectInfo { name: "Zeta".into(), path: r"D:\dev\zeta".into(), project_type: "Go".into() },
            ProjectInfo { name: "alpha".into(), path: r"D:\dev\alpha".into(), project_type: "Rust".into() },
            ProjectInfo { name: "alpha".into(), path: r"d:\dev\ALPHA".into(), project_type: "Rust".into() },
        ],
        ..Default::default()
    };
    let exists = |p: &str| !p.contains("gone");
    let out = merge(&raw, &exists);
    let find = |id: &str| out.iter().find(|e| e.id == id);
    assert_eq!(find("steam").unwrap().kind, CatalogKind::Steam);
    assert_eq!(find("portal-2").unwrap().launch, Launch::Url { url: "steam://rungameid/620".into() });
    assert!(find("steam-setup-tool").is_none());
    // 64-bit exe replaces the 32-bit one for the same IDE slug
    assert_eq!(find("idea").unwrap().launch, Launch::Exe { path: r"C:\J\bin\idea64.exe".into() });
    assert_eq!(find("idea").unwrap().kind, CatalogKind::Ide);
    assert!(find("zed").is_none());
    // slug "cursor" is already taken by the shortcut: IDE pass does not override it
    assert_eq!(find("cursor").unwrap().kind, CatalogKind::StartMenu);
    let projects: Vec<_> = out.iter().filter(|e| e.kind == CatalogKind::Project).map(|e| e.name.as_str()).collect();
    assert_eq!(projects, ["alpha", "Zeta"]);
}

#[test]
fn ide_found_from_discovered_apps() {
    let raw = RawScan {
        shortcuts: vec![sc(r"C:\SM\PhpStorm 2026.lnk", Some(r"C:\J\PhpStorm 2026\bin\phpstorm64.exe"))],
        ..Default::default()
    };
    let out = merge(&raw, &|_| true);
    // slug of the shortcut is "phpstorm-2026"; canonical IDE slug "phpstorm" is added next to it.
    assert!(out.iter().any(|e| e.id == "phpstorm" && e.kind == CatalogKind::Ide));
}

#[test]
fn incremental_update_replaces_only_named_sources() {
    let mut old = RawScan {
        steam_games: vec![("1".into(), "Old Game".into())],
        programs: vec![ProgramRaw { file_name: "a.exe".into(), path: r"C:\a.exe".into() }],
        ..Default::default()
    };
    let fresh = RawScan { steam_games: vec![("2".into(), "New Game".into())], programs: vec![], ..Default::default() };
    old.update_from(fresh, &[Source::Steam]);
    assert_eq!(old.steam_games[0].1, "New Game");
    assert_eq!(old.programs.len(), 1);
}

#[test]
fn steam_parsers() {
    let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\\\\SteamLibrary\"\n\t}\n}\n";
    assert_eq!(parse_library_folders(vdf, r"C:\Program Files (x86)\Steam"), [r"D:\Games\SteamLibrary"]);
    let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n}\n";
    assert_eq!(parse_app_manifest(acf), Some(("620".into(), "Portal 2".into())));
    assert_eq!(parse_app_manifest("\"AppState\"\n{\n\"appid\" \"1\"\n}"), None);
}

#[test]
fn vscode_recent_folders_parse() {
    let json = r#"{
      "openedPathsList": {"entries": [{"folderUri": "file:///d%3A/dev/echo"}, {"workspace": {"id": "x"}}]},
      "backupWorkspaces": {"folders": [{"folderUri": "file:///c%3A/Users/me/My%20Proj"}, {"folderUri": "vscode-remote://wsl/x"}]},
      "profileAssociations": {"workspaces": {"file:///d%3A/dev/echo": "__default__profile__", "file:///e%3A/a": "p"}}
    }"#;
    assert_eq!(vscode_recent_folders(json), [r"d:\dev\echo", r"c:\Users\me\My Proj", r"e:\a"]);
    assert!(vscode_recent_folders("not json").is_empty());
}

#[test]
fn jetbrains_recent_parse() {
    let xml = r#"<application><component name="RecentProjectsManager"><option name="recentPaths"><list>
      <option value="$USER_HOME$/src/app" /><option value="D:/dev/echo" /><option value="/home/x" /></list></option>
      <option name="additionalInfo"><map><entry key="D:/dev/echo"><value/></entry><entry key="$USER_HOME$/old"><value/></entry></map></option>
      </component></application>"#;
    assert_eq!(
        jetbrains_recent_projects(xml, r"C:\Users\me"),
        [r"C:\Users\me\src\app", r"D:\dev\echo", r"C:\Users\me\old"]
    );
}

fn lnk_bytes(unicode: bool, target: &str, args: &str, icon: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x4C];
    b[0] = 0x4C;
    let mut flags = 2u32 | 0x20 | 0x40; // LinkInfo, arguments, icon
    if unicode {
        flags |= 0x80;
    }
    b[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
    // LinkInfo with a local base path only
    let base = [target.as_bytes(), &[0]].concat();
    let hdr = 0x1C;
    let vol = hdr; // empty volume id placeholder
    let local_off = vol;
    let suffix_off = local_off + base.len();
    let size = suffix_off + 1;
    let mut li = Vec::new();
    for v in [size as u32, hdr as u32, 1, vol as u32, local_off as u32, 0, suffix_off as u32] {
        li.extend_from_slice(&v.to_le_bytes());
    }
    li.extend_from_slice(&base);
    li.push(0);
    b.extend(li);
    for s in [args, icon] {
        b.extend_from_slice(&(s.chars().count() as u16).to_le_bytes());
        if unicode {
            for u in s.encode_utf16() {
                b.extend_from_slice(&u.to_le_bytes());
            }
        } else {
            b.extend_from_slice(s.as_bytes());
        }
    }
    b.extend_from_slice(&0u32.to_le_bytes()); // terminal block
    b
}

#[test]
fn lnk_parse_ansi_and_unicode() {
    for unicode in [false, true] {
        let b = lnk_bytes(unicode, r"C:\Program Files\App\app.exe", "--flag x", r"C:\Program Files\App\app.exe");
        let i = parse_lnk(&b).unwrap();
        assert_eq!(i.target.as_deref(), Some(r"C:\Program Files\App\app.exe"));
        assert_eq!(i.arguments.as_deref(), Some("--flag x"));
        assert_eq!(i.icon_location.as_deref(), Some(r"C:\Program Files\App\app.exe"));
    }
    assert!(parse_lnk(b"nope").is_none());
    assert!(parse_lnk(&[0x4C, 0, 0, 0, 1, 2]).is_none());
}
