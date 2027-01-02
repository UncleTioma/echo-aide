//! Spotlight presentation data. Resolver order is preserved, including its Ask/Web tail.
use crate::{
    catalog::{ext_lower, CatalogEntry, Launch},
    i18n::tr,
    projects::UserAlias,
    resolve::{self, Catalog, CatalogApp, CatalogFlow, Kind, Options},
    slash::{self, AppItem, CatalogExtras},
    system_tools,
};

pub const TOOLS_GROUP: &str = "Windows tools";

/// Where an "Ask Echo" query is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskTarget {
    Pill,
    Chat,
}

/// The pill's answer panel if a bar shows the pill, else the chat; nothing for an empty query.
pub fn ask_target(prompt: &str, pill_on_bar: bool) -> Option<AskTarget> {
    if prompt.trim().is_empty() {
        None
    } else if pill_on_bar {
        Some(AskTarget::Pill)
    } else {
        Some(AskTarget::Chat)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Target(String),
    Slash(String),
    Alias(String),
    Ask(String),
    Copy(String),
    /// A Windows tool, by its id in `system_tools`.
    Tool(&'static str),
}
/// The picture a row asks for. Rows of one file type or folder share one, so it is loaded once.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowIcon {
    /// A Windows tool, by its id in `system_tools`.
    Tool(&'static str),
    /// What the target itself shows: a program, a shortcut, a Store app.
    Own(String),
    /// What Windows shows for an extension: lowercase with the dot, empty for a file without one.
    Type(String),
    Folder,
}

/// The icon of a file or folder found by search.
pub fn file_icon(path: &str, is_dir: bool) -> RowIcon {
    if is_dir {
        return RowIcon::Folder;
    }
    match ext_lower(path) {
        ext if matches!(ext.as_str(), ".exe" | ".lnk" | ".url" | ".ico") => RowIcon::Own(path.into()),
        ext => RowIcon::Type(ext),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub detail: String,
    pub group: &'static str,
    pub intent: Intent,
    pub path: Option<String>,
    /// `None` keeps the glyph of the row's group.
    pub icon: Option<RowIcon>,
}

/// Whether a Spotlight row can be pinned to the bar (apps, Store apps, `.exe`, `.lnk`).
pub fn is_pinnable_row(row: &Row) -> bool {
    if row.icon == Some(RowIcon::Folder) {
        return false;
    }
    let Intent::Target(target) = &row.intent else {
        return false;
    };
    matches!(ext_lower(target).as_str(), ".exe" | ".lnk")
        || (row.group == "Apps" && target.trim().to_ascii_lowercase().starts_with(r"shell:appsfolder\"))
}

pub fn target(launch: &Launch) -> String {
    match launch {
        Launch::Exe { path } | Launch::Shortcut { path, .. } | Launch::Project { path, .. } => path.clone(),
        Launch::AppsFolder { app_id } => format!("shell:AppsFolder\\{app_id}"),
        Launch::Url { url } => url.clone(),
    }
}
pub fn apps(entries: &[CatalogEntry]) -> Vec<AppItem> {
    entries
        .iter()
        .map(|e| AppItem {
            slug: e.id.clone(),
            name: e.name.clone(),
            exec_path: target(&e.launch),
            aliases: e.aliases.clone(),
            ..Default::default()
        })
        .collect()
}
pub fn projects(entries: &[CatalogEntry]) -> Vec<slash::ProjectItem> {
    entries
        .iter()
        .filter_map(|e| match &e.launch {
            Launch::Project { path, .. } => {
                Some(slash::ProjectItem { name: e.name.clone(), path: path.clone(), kind: String::new() })
            }
            _ => None,
        })
        .collect()
}

pub fn search(query: &str, entries: &[CatalogEntry], aliases: &[UserAlias], lang: &str) -> Vec<Row> {
    search_with_workflows(query, entries, aliases, &[], lang)
}

pub fn search_with_workflows(
    query: &str,
    entries: &[CatalogEntry],
    aliases: &[UserAlias],
    extra_workflows: &[slash::WorkflowItem],
    lang: &str,
) -> Vec<Row> {
    search_with_tools(query, entries, aliases, extra_workflows, system_tools::available(), lang)
}

/// `tools` are the Windows tools present, so tests need not depend on this PC.
pub fn search_with_tools(
    query: &str,
    entries: &[CatalogEntry],
    aliases: &[UserAlias],
    extra_workflows: &[slash::WorkflowItem],
    tools: &[usize],
    lang: &str,
) -> Vec<Row> {
    let non_project: Vec<_> = entries.iter().filter(|e| !matches!(e.launch, Launch::Project { .. })).cloned().collect();
    let apps = apps(&non_project);
    let projects = projects(entries);
    let mut workflows: Vec<_> =
        aliases.iter().map(|a| slash::WorkflowItem { alias: a.alias.clone(), name: a.name.clone() }).collect();
    for wf in extra_workflows {
        if !workflows.iter().any(|existing| existing.alias.eq_ignore_ascii_case(&wf.alias)) {
            workflows.push(wf.clone());
        }
    }
    if query.starts_with('/') {
        let catalog = slash::full_catalog(
            Some(slash::builtin_commands()),
            CatalogExtras { projects: &projects, workflows: &workflows },
        );
        if crate::pill_input::autocomplete::typed_app(query, &catalog, &apps) {
            return Vec::new();
        }
        let prefix = query.trim_start_matches('/');
        let mut rows: Vec<_> = crate::pill_input::autocomplete::match_commands(query, &catalog)
            .into_iter()
            .take(crate::pill_input::autocomplete::MAX_COMMANDS)
            .map(|i| {
                let cmd = &catalog[i];
                let slug = cmd.name.trim_start_matches('/');
                let is_alias = aliases.iter().any(|a| a.alias.eq_ignore_ascii_case(slug))
                    || extra_workflows.iter().any(|w| w.alias.eq_ignore_ascii_case(slug));
                Row {
                    title: cmd.name.clone(),
                    detail: cmd.description.clone(),
                    group: "Commands",
                    path: None,
                    icon: None,
                    intent: if is_alias { Intent::Alias(slug.into()) } else { Intent::Slash(cmd.name.clone()) },
                }
            })
            .collect();
        // Keep exact echo prefix matching working for `/echo wea` before assuming arguments.
        let trimmed_prefix = prefix.trim();
        let is_partial_echo = trimmed_prefix.split_once(char::is_whitespace).is_some_and(|(head, rest)| {
            let rest = rest.trim();
            head.eq_ignore_ascii_case("echo")
                && !rest.contains(char::is_whitespace)
                && slash::canonical_builtin(rest).is_none()
                && !catalog.iter().any(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case(rest))
        });
        if trimmed_prefix.contains(char::is_whitespace) && !is_partial_echo {
            rows.insert(
                0,
                Row {
                    title: query.into(),
                    detail: tr("Run command").into(),
                    group: "Commands",
                    path: None,
                    icon: None,
                    intent: Intent::Slash(query.into()),
                },
            );
        }
        return rows;
    }
    if query.trim().is_empty() {
        return entries.iter().take(12).map(row_for_entry).collect();
    }
    let catalog = Catalog::new(
        1,
        apps.iter()
            .map(|a| CatalogApp { slug: a.slug.clone(), name: a.name.clone(), aliases: a.aliases.clone() })
            .collect(),
        workflows.iter().map(|a| CatalogFlow { alias: a.alias.clone(), name: a.name.clone() }).collect(),
    )
    .with_tools(tools);
    resolve::resolve(query, Some(&catalog), &Options { lang: lang.into(), limit: 18, ..Default::default() })
        .items
        .into_iter()
        .map(|c| {
            if c.kind == Kind::App {
                if let Some(e) = entries.iter().find(|e| e.id == c.id) {
                    return row_for_entry(e);
                }
            }
            if let Some(tool) = (c.kind == Kind::Tool).then(|| system_tools::by_id(&c.id)).flatten() {
                return Row {
                    title: c.title,
                    detail: c.subtitle,
                    group: TOOLS_GROUP,
                    intent: Intent::Tool(tool.id),
                    path: tool.file().map(|p| p.to_string_lossy().into_owned()),
                    icon: Some(RowIcon::Tool(tool.id)),
                };
            }
            let (group, intent) = match c.kind {
                Kind::Workflow => ("Aliases and projects", Intent::Alias(c.id)),
                Kind::Ask => ("Ask Echo", Intent::Ask(query.into())),
                Kind::Calc => ("Commands", Intent::Copy(c.value)),
                Kind::Web | Kind::Site | Kind::Url => ("Web", Intent::Slash(c.action.slash)),
                _ => ("Commands", Intent::Slash(c.action.slash)),
            };
            Row { title: c.title, detail: c.subtitle, group, intent, path: None, icon: None }
        })
        .collect()
}
fn row_for_entry(e: &CatalogEntry) -> Row {
    let target = target(&e.launch);
    let path = matches!(e.launch, Launch::Exe { .. } | Launch::Shortcut { .. } | Launch::Project { .. })
        .then(|| target.clone());
    let project = matches!(e.launch, Launch::Project { .. });
    Row {
        title: e.name.clone(),
        detail: target.clone(),
        group: if project { "Aliases and projects" } else { "Apps" },
        icon: (!project).then(|| RowIcon::Own(target.clone())),
        intent: Intent::Target(target),
        path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolver_order_and_targets_survive_presentation() {
        let e = CatalogEntry {
            id: "notepad".into(),
            name: "Notepad".into(),
            kind: crate::catalog::CatalogKind::Programs,
            launch: Launch::Exe { path: "C:\\notepad.exe".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        };
        let rows = search("notepad", &[e], &[], "en");
        assert_eq!(rows[0].intent, Intent::Target("C:\\notepad.exe".into()));
        assert!(rows.iter().any(|r| matches!(r.intent, Intent::Ask(_))));
    }
    #[test]
    fn apps_files_and_tools_ask_for_icons_and_the_rest_keep_their_glyph() {
        let app = |name: &str, launch| CatalogEntry {
            id: name.to_lowercase(),
            name: name.into(),
            kind: crate::catalog::CatalogKind::Programs,
            launch,
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        };
        let entries = [
            app("Notepad", Launch::Exe { path: r"C:\notepad.exe".into() }),
            app("Notes", Launch::AppsFolder { app_id: "Notes_1!App".into() }),
            app("Notebook", Launch::Project { path: r"D:\notebook".into(), project_type: String::new() }),
        ];
        let icon = |rows: &[Row], title: &str| rows.iter().find(|r| r.title == title).map(|r| r.icon.clone());
        let rows = search("", &entries, &[], "en");
        assert_eq!(icon(&rows, "Notepad"), Some(Some(RowIcon::Own(r"C:\notepad.exe".into()))));
        assert_eq!(icon(&rows, "Notes"), Some(Some(RowIcon::Own(r"shell:AppsFolder\Notes_1!App".into()))));
        assert_eq!(icon(&rows, "Notebook"), Some(None));
        let rows = search("notepad", &entries, &[], "en");
        assert!(rows.iter().filter(|r| matches!(r.group, "Ask Echo" | "Web" | "Commands")).all(|r| r.icon.is_none()));
        assert!(search("/", &entries, &[], "en").iter().all(|r| r.icon.is_none()));
        let tools: Vec<usize> = (0..system_tools::TABLE.len()).collect();
        let rows = search_with_tools("appwiz", &[], &[], &[], &tools, "en");
        assert!(rows.iter().any(|r| r.icon == Some(RowIcon::Tool("appwiz"))));
    }
    #[test]
    fn files_of_one_type_share_an_icon_and_programs_have_their_own() {
        assert_eq!(file_icon(r"D:\a\One.PDF", false), RowIcon::Type(".pdf".into()));
        assert_eq!(file_icon(r"D:\b\two.pdf", false), RowIcon::Type(".pdf".into()));
        assert_eq!(file_icon(r"D:\v1.2\README", false), RowIcon::Type(String::new()));
        assert_eq!(file_icon(r"D:\my.app", true), RowIcon::Folder);
        for own in [r"D:\a.EXE", r"D:\a.lnk", r"D:\a.url", r"D:\a.ico"] {
            assert_eq!(file_icon(own, false), RowIcon::Own(own.into()));
        }
    }
    #[test]
    fn slash_arguments_are_not_lost() {
        let rows = search("/browser https://example.com", &[], &[], "en");
        assert_eq!(rows[0].intent, Intent::Slash("/browser https://example.com".into()));
    }
    #[test]
    fn slash_suggestions_have_one_slash_and_alias_intents() {
        let rows = search("/browser", &[], &[], "en");
        assert_eq!(rows[0].intent, Intent::Slash("/browser".into()));
        let alias =
            UserAlias { alias: "work".into(), name: "Work".into(), target: "D:\\work".into(), ..Default::default() };
        assert_eq!(search("/work", &[], &[alias], "en")[0].intent, Intent::Alias("work".into()));
    }
    #[test]
    fn alias_uses_resolver_workflow_priority() {
        let alias =
            UserAlias { alias: "work".into(), name: "Work".into(), target: "D:\\work".into(), ..Default::default() };
        assert_eq!(search("work", &[], &[alias], "en")[0].intent, Intent::Alias("work".into()));
    }
    #[test]
    fn slash_catalog_includes_whitelisted_and_prefix_matching() {
        let ping = search("/ping", &[], &[], "en");
        assert!(ping.iter().any(|r| r.intent == Intent::Slash("/ping".into())));

        let echo_wea = search("/echo wea", &[], &[], "en");
        assert_eq!(echo_wea[0].intent, Intent::Slash("/weather".into()));

        let wf = [slash::WorkflowItem { alias: "morning".into(), name: "Morning".into() }];
        let flows = search_with_workflows("/morn", &[], &[], &wf, "en");
        assert_eq!(flows[0].intent, Intent::Alias("morning".into()));

        let proj = CatalogEntry {
            id: "echo_site".into(),
            name: "echo_site".into(),
            kind: crate::catalog::CatalogKind::Project,
            launch: Launch::Project { path: "D:\\Projects\\echo_site".into(), project_type: String::new() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        };
        let prows = search("/code echo", &[proj], &[], "en");
        assert!(prows.iter().any(|r| r.intent == Intent::Slash("/code echo_site".into())));
    }

    #[test]
    fn pinnable_rows_cover_apps_store_apps_exe_and_lnk_only() {
        let app = |launch| CatalogEntry {
            id: "a".into(),
            name: "A".into(),
            kind: crate::catalog::CatalogKind::Programs,
            launch,
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        };
        assert!(is_pinnable_row(&row_for_entry(&app(Launch::Exe { path: r"C:\a.exe".into() }))));
        assert!(is_pinnable_row(&row_for_entry(&app(Launch::Shortcut { path: r"C:\a.lnk".into(), target: None }))));
        assert!(!is_pinnable_row(&row_for_entry(&app(Launch::Shortcut { path: r"C:\a.url".into(), target: None }))));
        assert!(is_pinnable_row(&row_for_entry(&app(Launch::AppsFolder { app_id: "Calc_8wekyb3d8bbwe!App".into() }))));
        assert!(!is_pinnable_row(&row_for_entry(&app(Launch::Url { url: "steam://rungameid/1".into() }))));
        assert!(!is_pinnable_row(&row_for_entry(&app(Launch::Project {
            path: r"D:\proj".into(),
            project_type: String::new(),
        }))));
        let file = |path: &str, is_dir| Row {
            title: "f".into(),
            detail: path.into(),
            group: "Files",
            intent: Intent::Target(path.into()),
            path: Some(path.into()),
            icon: Some(file_icon(path, is_dir)),
        };
        assert!(is_pinnable_row(&file(r"D:\tool.EXE", false)));
        assert!(is_pinnable_row(&file(r"D:\tool.lnk", false)));
        assert!(!is_pinnable_row(&file(r"D:\tool.exe", true)));
        assert!(!is_pinnable_row(&file(r"D:\notes.txt", false)));
    }
}

#[cfg(test)]
mod ask_tests {
    use super::*;

    #[test]
    fn ask_goes_to_the_pill_or_the_chat() {
        assert_eq!(ask_target("why", true), Some(AskTarget::Pill));
        assert_eq!(ask_target("why", false), Some(AskTarget::Chat));
        assert_eq!(ask_target("  ", true), None);
    }
}
