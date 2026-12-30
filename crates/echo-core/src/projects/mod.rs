//! User aliases (shortcuts to apps, folders, URLs, commands) and the project launcher.
//! App-alias registry lookups stay in `crate::resolve` and catalog scanning rules stay in
//! `crate::catalog`.

pub mod aliases;
pub mod detect;
pub mod launcher;

#[cfg(test)]
mod tests;

pub use aliases::{
    aliases_path, derive_alias, import_aliases_from_dir, import_go_workflows_json, is_valid_alias_slug,
    normalize_alias_url, plan_alias_action, resolve_registry_app_alias, sanitize_alias_slug, valid_alias_icon,
    validate_alias, AliasActionPlan, AliasError, AliasKind, AliasStore, ImportReport, UserAlias, ALIASES_FILE,
    BROKEN_ALIASES_FILE, GO_WORKFLOWS_FILE,
};
pub use detect::{
    canonical_ide_info, collect_ide_recent_projects, detect_project_type, find_ide, has_child_git_repo,
    ides_from_catalog, is_editor_slug, is_ignored_project_dir, jetbrains_recent_projects, parse_project_roots,
    scan_all_projects, scan_projects, vscode_recent_folders, vscode_workspace_paths, IdeFound, ProjectInfo,
    DEFAULT_PROJECT_ROOTS,
};
pub use launcher::{
    projects_cache_path, recent_projects_path, LaunchPlan, ProjectLauncher, DEFAULT_IDE, MAX_RECENT_PROJECTS,
    PROJECTS_CACHE_FILE, RECENT_PROJECTS_FILE,
};
