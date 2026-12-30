use super::aliases::{resolve_registry_app_alias, write_atomic};
use super::detect::{
    collect_ide_recent_projects, detect_project_type, find_ide, has_child_git_repo, parse_project_roots,
    scan_all_projects, scan_projects, IdeFound, ProjectInfo,
};
use crate::slash::{resolve_app, AppItem, ProjectItem};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const RECENT_PROJECTS_FILE: &str = "recent_projects.json";
pub const PROJECTS_CACHE_FILE: &str = "projects_cache.json";
pub const DEFAULT_IDE: &str = "antigravity";
pub const MAX_RECENT_PROJECTS: usize = 10;

pub fn recent_projects_path(data_dir: &Path) -> PathBuf {
    data_dir.join(RECENT_PROJECTS_FILE)
}

pub fn projects_cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PROJECTS_CACHE_FILE)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaunchPlan {
    pub project: ProjectInfo,
    pub ide_slug: String,
    pub ide_name: String,
    pub exec_path: Option<String>,
    pub fallback_target: String,
    pub args: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ProjectsCacheFile {
    roots: String,
    projects: Vec<ProjectInfo>,
}

#[derive(Clone, Debug)]
pub struct ProjectLauncher {
    recent_file: Option<PathBuf>,
    cache_file: Option<PathBuf>,
    roots: String,
    preferred_ide: String,
    cached: Vec<ProjectInfo>,
    recent: Vec<ProjectInfo>,
}

impl ProjectLauncher {
    pub fn new(data_dir: Option<&Path>, roots: impl Into<String>, preferred_ide: impl Into<String>) -> Self {
        let mut launcher = Self {
            recent_file: data_dir.map(recent_projects_path),
            cache_file: data_dir.map(projects_cache_path),
            roots: roots.into(),
            preferred_ide: preferred_ide.into(),
            cached: Vec::new(),
            recent: Vec::new(),
        };
        launcher.load_recent();
        launcher.load_cache();
        launcher
    }

    pub fn from_env(roots: impl Into<String>, preferred_ide: impl Into<String>) -> Self {
        let dir = crate::paths::data_dir_from_env();
        Self::new(dir.as_deref(), roots, preferred_ide)
    }

    pub fn set_roots(&mut self, roots: impl Into<String>) {
        let next = roots.into();
        if parse_project_roots(&self.roots) != parse_project_roots(&next) {
            self.cached.clear();
        }
        self.roots = next;
    }

    pub fn set_preferred_ide(&mut self, ide: impl Into<String>) {
        self.preferred_ide = ide.into();
    }

    pub fn load_recent(&mut self) {
        let Some(path) = &self.recent_file else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(list) = serde_json::from_str::<Vec<ProjectInfo>>(&raw) else {
            return;
        };
        let mut valid = Vec::with_capacity(list.len());
        for mut proj in list {
            let proj_path = Path::new(&proj.path);
            if !proj_path.is_dir() || has_child_git_repo(proj_path) {
                continue;
            }
            let detected = detect_project_type(proj_path);
            if detected != "Project" || proj.project_type.is_empty() || proj.project_type == "Git" {
                proj.project_type = detected;
            }
            valid.push(proj);
        }
        self.recent = valid;
    }

    pub fn save_recent(&self) {
        let Some(path) = &self.recent_file else {
            return;
        };
        if let Ok(json) = serde_json::to_string_pretty(&self.recent) {
            let _ = write_atomic(path, json.as_bytes());
        }
    }

    pub fn load_cache(&mut self) {
        let Some(path) = &self.cache_file else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        if let Ok(file) = serde_json::from_str::<ProjectsCacheFile>(&raw) {
            if parse_project_roots(&file.roots) == parse_project_roots(&self.roots) {
                self.cached = file.projects;
            }
            return;
        }
        if let Ok(list) = serde_json::from_str::<Vec<ProjectInfo>>(&raw) {
            self.cached = list;
        }
    }

    pub fn save_cache(&self) {
        let Some(path) = &self.cache_file else {
            return;
        };
        let file = ProjectsCacheFile { roots: self.roots.clone(), projects: self.cached.clone() };
        if let Ok(json) = serde_json::to_string(&file) {
            let _ = write_atomic(path, json.as_bytes());
        }
    }

    pub fn refresh(&mut self) -> &[ProjectInfo] {
        let roots = parse_project_roots(&self.roots);
        self.cached = scan_projects(&roots);
        self.save_cache();
        &self.cached
    }

    pub fn refresh_with_ide_recent(
        &mut self,
        appdata_dir: Option<&Path>,
        user_home: Option<&Path>,
    ) -> &[ProjectInfo] {
        let roots = parse_project_roots(&self.roots);
        self.cached = scan_all_projects(&roots, appdata_dir, user_home);
        self.save_cache();
        &self.cached
    }

    pub fn set_cached(&mut self, projects: Vec<ProjectInfo>) {
        self.cached = projects;
        self.save_cache();
    }

    pub fn get_projects(&mut self) -> &[ProjectInfo] {
        if self.cached.is_empty() {
            self.refresh();
        }
        &self.cached
    }

    pub fn cached_projects(&self) -> &[ProjectInfo] {
        &self.cached
    }

    pub fn get_recent_projects(&self) -> &[ProjectInfo] {
        &self.recent
    }

    pub fn detect_type(&self, dir: &Path) -> String {
        detect_project_type(dir)
    }

    pub fn record_opened(&mut self, mut proj: ProjectInfo, now_rfc3339: &str) {
        let proj_path = Path::new(&proj.path);
        if has_child_git_repo(proj_path) {
            return;
        }
        Self::normalize_project(&mut proj);
        if !now_rfc3339.is_empty() {
            proj.last_opened = Some(now_rfc3339.to_string());
        }

        let mut updated = Vec::with_capacity(MAX_RECENT_PROJECTS);
        let new_path = proj.path.clone();
        updated.push(proj);
        for item in &self.recent {
            if updated.len() >= MAX_RECENT_PROJECTS {
                break;
            }
            if !item.path.eq_ignore_ascii_case(&new_path) {
                updated.push(item.clone());
            }
        }
        self.recent = updated;
        self.save_recent();
    }

    fn normalize_project(proj: &mut ProjectInfo) {
        let proj_path = Path::new(&proj.path);
        if proj.name.is_empty() {
            if let Some(name) = proj_path.file_name() {
                proj.name = name.to_string_lossy().into_owned();
            }
        }
        if proj.project_type.is_empty() || proj.project_type == "Git" || proj.project_type == "Project" {
            let detected = detect_project_type(proj_path);
            if !detected.is_empty() {
                proj.project_type = detected;
            }
        }
    }

    pub fn find_project(&mut self, query: &str) -> Option<ProjectInfo> {
        let clean = query.trim().to_lowercase();
        if clean.is_empty() {
            return None;
        }
        let list = self.get_projects();
        if let Some(exact) = list.iter().find(|p| p.name.to_lowercase() == clean) {
            return Some(exact.clone());
        }
        list.iter()
            .find(|p| p.name.to_lowercase().contains(&clean))
            .cloned()
    }

    pub fn plan_launch(
        &mut self,
        mut proj: ProjectInfo,
        specific_ide: Option<&str>,
        installed_ides: &[IdeFound],
        apps: &[AppItem],
        now_rfc3339: &str,
    ) -> LaunchPlan {
        let ide_target = specific_ide
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let p = self.preferred_ide.trim();
                (!p.is_empty()).then_some(p)
            })
            .unwrap_or(DEFAULT_IDE)
            .to_string();

        Self::normalize_project(&mut proj);
        self.record_opened(proj.clone(), now_rfc3339);

        let args = vec![proj.path.clone()];

        if let Some(ide) = find_ide(installed_ides, &ide_target) {
            return LaunchPlan {
                project: proj,
                ide_slug: ide.slug.clone(),
                ide_name: ide.name.clone(),
                exec_path: Some(ide.path.clone()),
                fallback_target: ide.path.clone(),
                args,
            };
        }

        if let Some(app) = resolve_app(apps, &ide_target) {
            let exec_path = (!app.exec_path.is_empty()).then(|| app.exec_path.clone());
            return LaunchPlan {
                project: proj,
                ide_slug: app.slug.clone(),
                ide_name: app.name.clone(),
                exec_path,
                fallback_target: if app.exec_path.is_empty() {
                    app.slug.clone()
                } else {
                    app.exec_path.clone()
                },
                args,
            };
        }

        let mapped = resolve_registry_app_alias(&ide_target).unwrap_or(&ide_target);
        LaunchPlan {
            project: proj,
            ide_slug: mapped.to_lowercase(),
            ide_name: ide_target.clone(),
            exec_path: None,
            fallback_target: mapped.to_string(),
            args,
        }
    }

    pub fn to_slash_projects(&mut self) -> Vec<ProjectItem> {
        self.get_projects().iter().map(ProjectItem::from).collect()
    }

    pub fn ide_recent_projects(appdata_dir: Option<&Path>, user_home: Option<&Path>) -> Vec<ProjectInfo> {
        collect_ide_recent_projects(appdata_dir, user_home)
    }
}
