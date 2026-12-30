//! The bar's "Project Launcher" card, after the old ProjectLauncherWidget: its state, its geometry
//! (DIPs, from the Tailwind classes), and launching a project.

use crate::projects::{IdeFound, ProjectInfo, ProjectLauncher};
use crate::widgets::ProjectRow;

pub const WIDTH: f32 = 560.0;
pub const HEADER_H: f32 = 53.0;
/// Popup padding and card padding are both `p-4`.
pub const PAD: f32 = 16.0;
/// `gap-3.5` between the card's blocks.
pub const GAP: f32 = 14.0;
/// The IDE button and the count, then `pb-2.5` and the divider.
pub const TOOLBAR_H: f32 = 37.0;
pub const LABEL_H: f32 = 16.0;
pub const ROW_H: f32 = 53.0;
pub const ROW_GAP: f32 = 6.0;
/// `max-h-60`.
pub const LIST_MAX: f32 = 240.0;
pub const RECENT_H: f32 = 34.0;
pub const RECENT_MAX: usize = 4;
pub const CHOICE_H: f32 = 48.0;
pub const CHOICE_GAP: f32 = 6.0;
pub const EMPTY_H: f32 = 56.0;
/// A project folder's row and the "Add folder" button.
pub const ROOT_ROW_H: f32 = 30.0;
pub const ROOT_GAP: f32 = 6.0;
/// The IDE drop-down: `w-64`, rows of name plus slug in a `max-h-52` list.
pub const PICKER_W: f32 = 256.0;
pub const PICKER_HEAD_H: f32 = 22.0;
pub const PICKER_ROW_H: f32 = 42.0;
pub const PICKER_ROW_GAP: f32 = 2.0;
pub const PICKER_LIST_MAX: f32 = 208.0;
pub const PICKER_BROWSE_H: f32 = 30.0;
/// One wheel notch is the 100 px a browser would report.
const NOTCH: f32 = 100.0;

/// The folders as saved: the settings keep one comma-separated line.
pub fn root_list(saved: &str) -> Vec<String> {
    saved.split(',').map(str::trim).filter(|r| !r.is_empty()).map(String::from).collect()
}

/// The saved line with `folder` at the end; `None` when it is there already or cannot be stored
/// (a comma would split it in two).
pub fn add_root(saved: &str, folder: &str) -> Option<String> {
    let folder = folder.trim();
    let mut roots = root_list(saved);
    if folder.is_empty() || folder.contains(',') || roots.iter().any(|r| r.eq_ignore_ascii_case(folder)) {
        return None;
    }
    roots.push(folder.to_string());
    Some(roots.join(","))
}

/// The saved line without folder number `index`. An empty line means the default folder again.
pub fn remove_root(saved: &str, index: usize) -> String {
    let mut roots = root_list(saved);
    if index < roots.len() {
        roots.remove(index);
    }
    roots.join(",")
}

/// A workflow bound to a project folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowButton {
    pub alias: String,
    pub name: String,
    pub project_path: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProjectsCard {
    /// The first answer (cached list, recent, editors) is in.
    pub loaded: bool,
    pub recent: Vec<ProjectRow>,
    pub ides: Vec<IdeFound>,
    pub preferred: String,
    pub flows: Vec<FlowButton>,
    /// The project folders and whether their editor is open.
    pub roots: Vec<String>,
    pub editing: bool,
    pub picker: bool,
    pub scroll: f32,
    pub picker_scroll: f32,
    /// Alias of the workflow that is running.
    pub running: Option<String>,
}

/// Vertical places, from the top of the popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub card_y: f32,
    pub card_h: f32,
    pub toolbar_y: f32,
    pub error_y: Option<f32>,
    pub setup: Option<(f32, f32)>,
    pub roots: Option<(f32, f32)>,
    pub recent: Option<(f32, f32)>,
    pub all_y: f32,
    pub list: (f32, f32),
    pub picker: Option<(f32, f32)>,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Cyan,
    Emerald,
    Amber,
    Blue,
    Indigo,
    Purple,
    Sky,
    Plain,
}

/// Colour of the type badge: by the first part of "Rust + TS".
pub fn badge(kind: &str) -> Badge {
    match kind.split(" + ").next().unwrap_or("").to_lowercase().as_str() {
        "go" => Badge::Cyan,
        "node/ts" | "web" => Badge::Emerald,
        "rust" => Badge::Amber,
        "python" => Badge::Blue,
        "php" => Badge::Indigo,
        "c/c++" | "c#" => Badge::Purple,
        "docker" => Badge::Sky,
        _ => Badge::Plain,
    }
}

fn list_content(projects: usize) -> f32 {
    (projects as f32 * (ROW_H + ROW_GAP) - ROW_GAP).max(0.0)
}

impl ProjectsCard {
    /// No editor chosen yet: the card asks for one.
    pub fn needs_setup(&self) -> bool {
        self.loaded && self.preferred.trim().is_empty()
    }

    pub fn is_selected(&self, ide: &IdeFound) -> bool {
        self.preferred.eq_ignore_ascii_case(&ide.slug) || self.preferred.eq_ignore_ascii_case(&ide.path)
    }

    /// Name on the IDE button; `none` when nothing is chosen.
    pub fn ide_name(&self, none: &str) -> String {
        if let Some(ide) = self.ides.iter().find(|i| self.is_selected(i)) {
            return ide.name.clone();
        }
        let chosen = self.preferred.trim();
        if chosen.contains(['\\', '/']) {
            let file = chosen.rsplit(['\\', '/']).next().unwrap_or(chosen);
            let stem =
                file.len().checked_sub(4).filter(|&n| file.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(".exe")));
            return stem.map_or(file, |n| &file[..n]).to_string();
        }
        if chosen.is_empty() {
            none.to_string()
        } else {
            chosen.to_string()
        }
    }

    pub fn flow_of(&self, path: &str) -> Option<usize> {
        self.flows.iter().position(|f| !f.project_path.is_empty() && f.project_path.eq_ignore_ascii_case(path))
    }

    pub fn layout(&self, projects: usize, error: bool) -> Layout {
        let card_y = HEADER_H + PAD;
        let toolbar_y = card_y + PAD;
        let mut y = toolbar_y + TOOLBAR_H;
        let error_y = error.then(|| {
            y += GAP;
            y += LABEL_H;
            y - LABEL_H
        });
        let mut block = |h: f32| {
            y += GAP;
            let at = (y, h);
            y += h;
            at
        };
        let roots = self
            .editing
            .then(|| block(LABEL_H + 6.0 + (self.roots.len() + 1) as f32 * (ROOT_ROW_H + ROOT_GAP) - ROOT_GAP));
        let setup = self.needs_setup().then(|| {
            // Editors plus "Browse", three to a row.
            let rows = (self.ides.len() + 1).div_ceil(3) as f32;
            block(14.0 + LABEL_H + 10.0 + rows * (CHOICE_H + CHOICE_GAP) - CHOICE_GAP + 14.0)
        });
        let recent = (!self.recent.is_empty()).then(|| {
            let rows = self.recent.len().min(RECENT_MAX).div_ceil(2) as f32;
            block(LABEL_H + 6.0 + rows * (RECENT_H + 8.0) - 8.0)
        });
        let list_h = if projects == 0 { EMPTY_H } else { list_content(projects).min(LIST_MAX) };
        let (all_y, all_h) = block(LABEL_H + 6.0 + list_h);
        let card_bottom = all_y + all_h + PAD;
        let picker = self.picker.then(|| {
            let h = 6.0 + PICKER_HEAD_H + 4.0 + self.picker_view_h() + 6.0 + PICKER_BROWSE_H + 6.0;
            (toolbar_y + 32.0, h)
        });
        // The drop-down hangs over the card; a short card makes room for it.
        let height = (card_bottom + PAD).max(picker.map_or(0.0, |(y, h)| y + h + PAD));
        Layout {
            card_y,
            card_h: card_bottom - card_y,
            toolbar_y,
            error_y,
            setup,
            roots,
            recent,
            all_y,
            list: (all_y + LABEL_H + 6.0, list_h),
            picker,
            height,
        }
    }

    fn picker_content_h(&self) -> f32 {
        (self.ides.len() as f32 * (PICKER_ROW_H + PICKER_ROW_GAP) - PICKER_ROW_GAP).max(0.0)
    }

    pub fn picker_view_h(&self) -> f32 {
        self.picker_content_h().min(PICKER_LIST_MAX)
    }

    /// `notches` > 0 scrolls towards the end. `over_picker` says which list is under the pointer.
    pub fn wheel(&mut self, notches: f32, over_picker: bool, projects: usize) {
        if over_picker {
            let max = self.picker_content_h() - self.picker_view_h();
            self.picker_scroll = (self.picker_scroll + notches * NOTCH).clamp(0.0, max.max(0.0));
        } else {
            let max = list_content(projects) - LIST_MAX;
            self.scroll = (self.scroll + notches * NOTCH).clamp(0.0, max.max(0.0));
        }
    }
}

/// Opens `path` in the preferred editor through `start(program, argument)` and records it as recent.
pub fn launch(
    launcher: &mut ProjectLauncher,
    path: &str,
    ides: &[IdeFound],
    start: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let project = ProjectInfo { path: path.into(), ..Default::default() };
    let plan = launcher.plan_launch(project, None, ides, &[], "");
    let target = plan.exec_path.as_deref().unwrap_or(&plan.fallback_target);
    let raw = plan.args.first().map(String::as_str).unwrap_or("");
    let quoted = raw.contains(' ') && !raw.starts_with('"');
    let arg = if quoted { format!("\"{raw}\"") } else { raw.to_string() };
    start(target, &arg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn ide(slug: &str) -> IdeFound {
        IdeFound { slug: slug.into(), name: slug.to_uppercase(), path: format!(r"C:\ide\{slug}.exe") }
    }

    /// A throwaway tree: two projects under `roots`, an empty data folder.
    fn tree(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("echo-bar-projects-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (roots, data) = (base.join("roots"), base.join("data"));
        fs::create_dir_all(roots.join("alpha").join(".git")).unwrap();
        fs::write(roots.join("alpha").join("Cargo.toml"), "[package]").unwrap();
        fs::create_dir_all(roots.join("two words").join(".git")).unwrap();
        fs::create_dir_all(&data).unwrap();
        (roots, data)
    }

    #[test]
    fn lists_the_roots_opens_in_the_chosen_editor_and_remembers_it() {
        let (roots, data) = tree("open");
        let mut launcher = ProjectLauncher::new(Some(&data), roots.to_string_lossy().into_owned(), "cursor");
        let found: Vec<_> = launcher.refresh().to_vec();
        assert_eq!(found.len(), 2, "{found:?}");
        let path = found.iter().find(|p| p.name == "two words").unwrap().path.clone();
        let mut started = None;
        launch(&mut launcher, &path, &[ide("code"), ide("cursor")], |program, arg| {
            started = Some((program.to_string(), arg.to_string()));
            Ok(())
        })
        .unwrap();
        assert_eq!(started, Some((r"C:\ide\cursor.exe".into(), format!("\"{path}\""))));
        let again = ProjectLauncher::new(Some(&data), roots.to_string_lossy().into_owned(), "cursor");
        assert_eq!(again.get_recent_projects()[0].path, path);
        let _ = fs::remove_dir_all(roots.parent().unwrap());
    }

    #[test]
    fn without_a_choice_the_default_editor_is_used_and_a_failure_is_reported() {
        let (roots, data) = tree("default");
        let mut launcher = ProjectLauncher::new(Some(&data), roots.to_string_lossy().into_owned(), "");
        let path = roots.join("alpha").to_string_lossy().into_owned();
        let result = launch(&mut launcher, &path, &[ide("antigravity")], |program, _| Err(program.to_string()));
        assert_eq!(result, Err(r"C:\ide\antigravity.exe".into()));
        let _ = fs::remove_dir_all(roots.parent().unwrap());
    }

    #[test]
    fn project_folders_are_added_once_and_removed_by_position() {
        assert_eq!(add_root("", r"D:\code"), Some(r"D:\code".into()));
        assert_eq!(add_root(r"D:\code", r"E:\x"), Some(r"D:\code,E:\x".into()));
        assert_eq!(add_root(r"D:\code , E:\x", r"d:\CODE"), None);
        assert_eq!(add_root("", r"D:\a,b"), None);
        assert_eq!(add_root("", "  "), None);
        assert_eq!(remove_root(r"D:\code,E:\x", 0), r"E:\x");
        assert_eq!(remove_root(r"E:\x", 0), "");
        assert_eq!(remove_root(r"E:\x", 5), r"E:\x");
        let mut card = ProjectsCard { loaded: true, preferred: "code".into(), ..Default::default() };
        let closed = card.layout(3, false);
        card.editing = true;
        card.roots = vec!["a".into(), "b".into()];
        let open = card.layout(3, false);
        assert_eq!(open.roots.unwrap().1, LABEL_H + 6.0 + 3.0 * ROOT_ROW_H + 2.0 * ROOT_GAP);
        assert_eq!(open.height - closed.height, open.roots.unwrap().1 + GAP);
    }

    #[test]
    fn ide_button_names() {
        let mut card = ProjectsCard { ides: vec![ide("cursor")], preferred: "Cursor".into(), ..Default::default() };
        assert_eq!(card.ide_name("Select IDE"), "CURSOR");
        card.preferred = r"D:\tools\My Editor.EXE".into();
        assert_eq!(card.ide_name("Select IDE"), "My Editor");
        card.preferred = "zed".into();
        assert_eq!(card.ide_name("Select IDE"), "zed");
        card.preferred.clear();
        assert_eq!(card.ide_name("Select IDE"), "Select IDE");
    }

    #[test]
    fn badges_and_bound_workflows() {
        assert_eq!(badge("Rust + TS"), Badge::Amber);
        assert_eq!(badge("Node/TS"), Badge::Emerald);
        assert_eq!(badge("Git"), Badge::Plain);
        let flow = FlowButton { alias: "up".into(), name: "Up".into(), project_path: r"D:\A".into() };
        let card = ProjectsCard { flows: vec![FlowButton::default(), flow], ..Default::default() };
        assert_eq!(card.flow_of(r"d:\a"), Some(1));
        assert_eq!(card.flow_of(""), None);
    }

    #[test]
    fn the_popup_grows_with_its_blocks() {
        let mut card = ProjectsCard { loaded: true, preferred: "code".into(), ..Default::default() };
        let plain = card.layout(3, false);
        assert_eq!((plain.setup, plain.recent, plain.picker), (None, None, None));
        assert_eq!(plain.list.1, 3.0 * ROW_H + 2.0 * ROW_GAP);
        assert_eq!(plain.height, plain.card_y + plain.card_h + PAD);
        assert_eq!(card.layout(40, false).list.1, LIST_MAX);
        assert_eq!(card.layout(0, false).list.1, EMPTY_H);
        card.recent = vec![ProjectRow { name: "p".into(), path: "p".into(), kind: String::new() }; 6];
        card.preferred.clear();
        card.ides = (0..9).map(|i| ide(&format!("e{i}"))).collect();
        let full = card.layout(3, true);
        assert!(full.error_y.is_some() && full.setup.unwrap().0 < full.recent.unwrap().0);
        assert_eq!(full.recent.unwrap().1, LABEL_H + 6.0 + 2.0 * RECENT_H + 8.0);
        assert!(full.height > plain.height);
        card.picker = true;
        let short = ProjectsCard {
            loaded: true,
            preferred: "e0".into(),
            picker: true,
            ides: card.ides.clone(),
            ..Default::default()
        };
        let l = short.layout(0, false);
        let (y, h) = l.picker.unwrap();
        assert!(l.height >= y + h + PAD);
    }

    #[test]
    fn the_wheel_stops_at_both_ends() {
        let mut card = ProjectsCard { ides: (0..9).map(|i| ide(&format!("e{i}"))).collect(), ..Default::default() };
        card.wheel(-1.0, false, 10);
        assert_eq!(card.scroll, 0.0);
        card.wheel(99.0, false, 10);
        assert_eq!(card.scroll, list_content(10) - LIST_MAX);
        card.wheel(99.0, false, 2);
        assert_eq!(card.scroll, 0.0, "everything fits");
        card.wheel(99.0, true, 0);
        assert_eq!(card.picker_scroll, card.picker_content_h() - PICKER_LIST_MAX);
    }
}
