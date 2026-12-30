//! Background I/O and execution helpers shared by the bar Aliases popup and chat lightning popup.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use echo_core::alias_form::{base64_decode, base64_encode, FormContext};
use echo_core::i18n::tr;
use echo_core::projects::{ides_from_catalog, AliasError, AliasKind, AliasStore, ProjectLauncher};
use echo_core::settings_store;
use echo_core::slash::{default_catalog, ProjectItem};
use echo_core::widgets::WorkflowConfirmPrompt;
use echo_core::workflows::{StepType, WorkflowAlias, WorkflowError, WorkflowStep, WorkflowStore, MAX_ICON_DATA_URL_LEN};
use echo_platform::browse_dialog::{pick_executable_file, pick_folder, pick_image_file};
use echo_platform::exec::AbortHandle;
use echo_platform::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};
use echo_platform::uiloop::{post, Event};
use echo_platform::workstation::SystemWorkstation;
use echo_ui::ImageId;
use echo_platform::warn;

use super::alias_form_view::{AliasEffect, AliasesPanel};
use super::workflow_exec::{self, ExecEvent, SystemTts};

const MAX_IMAGE_FILE_BYTES: u64 = 2 * 1024 * 1024;
const DONE_BADGE_FOR: Duration = Duration::from_secs(3);

pub fn load_all_workflows(dir: &Path) -> Vec<WorkflowAlias> {
    let mut store = WorkflowStore::in_data_dir(dir);
    store.set_reserved_provider(Box::new(default_catalog));
    let mut list = store.get_workflows();
    let mut aliases = AliasStore::in_data_dir(dir);
    aliases.load();
    for a in aliases.list() {
        if list.iter().any(|w| w.id == a.id || w.alias.eq_ignore_ascii_case(&a.alias)) {
            continue;
        }
        let kind = match a.kind {
            AliasKind::App => StepType::App,
            AliasKind::Folder => StepType::Folder,
            AliasKind::Url => StepType::Url,
            AliasKind::Command => StepType::Command,
        };
        list.push(WorkflowAlias {
            id: a.id.clone(),
            name: a.name.clone(),
            alias: a.alias.clone(),
            description: a.description.clone(),
            icon: a.icon.clone(),
            steps: vec![WorkflowStep {
                kind,
                target: a.target.clone(),
                args: a.args.clone(),
                working_dir: a.working_dir.clone(),
                delay_ms: 0,
                extra: Default::default(),
            }],
            created_at: a.created_at.clone(),
            ..Default::default()
        });
    }
    list
}

pub fn save_workflow(dir: &Path, wf: WorkflowAlias) -> Result<(), String> {
    let mut store = WorkflowStore::in_data_dir(dir);
    store.set_reserved_provider(Box::new(default_catalog));
    let id = wf.id.clone();
    store.save_workflow(wf).map_err(|e| e.to_string())?;
    if !id.is_empty() {
        let mut aliases = AliasStore::in_data_dir(dir);
        let _ = aliases.delete(&id);
    }
    Ok(())
}

pub fn delete_workflow(dir: &Path, id: &str) -> Result<(), String> {
    let mut store = WorkflowStore::in_data_dir(dir);
    let wf_deleted = match store.delete_workflow(id) {
        Ok(()) => true,
        Err(WorkflowError::NotFound(_)) => false,
        Err(e) => return Err(e.to_string()),
    };
    let mut aliases = AliasStore::in_data_dir(dir);
    let alias_deleted = match aliases.delete(id) {
        Ok(()) => true,
        Err(AliasError::NotFound(_)) => false,
        Err(e) => return Err(e.to_string()),
    };
    if wf_deleted || alias_deleted {
        Ok(())
    } else {
        Err(tr("Alias not found").to_string())
    }
}

pub fn load_context(dir: &Path) -> FormContext {
    let s = settings_store::load(dir).0;
    let mut launcher = ProjectLauncher::new(Some(dir), &s.project_roots, &s.preferred_ide);
    let projects: Vec<ProjectItem> = launcher.get_projects().iter().map(ProjectItem::from).collect();
    let mut scan = CatalogScanner::new(ScanOptions::default());
    scan.rescan(&ALL_SOURCES);
    let entries = scan.entries();
    let ides = ides_from_catalog(&entries);
    let apps = echo_core::spotlight::apps(&entries);
    FormContext { projects, ides, apps, commands: default_catalog() }
}

pub fn resize_icon_to_data_url(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|_| tr("Failed to open image").to_string())?;
    if meta.len() > MAX_IMAGE_FILE_BYTES {
        return Err(tr("File too large: maximum 2 MB").to_string());
    }
    let bytes = std::fs::read(path).map_err(|_| tr("Failed to open image").to_string())?;
    let img = echo_gfx::Image::decode(&bytes, Some(64)).map_err(|_| tr("Failed to open image").to_string())?;
    let (iw, ih) = img.size();
    if iw == 0 || ih == 0 {
        return Err(tr("Failed to open image").to_string());
    }
    let scale = (64.0 / iw as f32).min(64.0 / ih as f32);
    let dw = iw as f32 * scale;
    let dh = ih as f32 * scale;
    let dest = echo_gfx::Rect::new((64.0 - dw) / 2.0, (64.0 - dh) / 2.0, dw, dh);
    let png = echo_gfx::render_png(64.0, 64.0, 1.0, None, |p| p.draw_image(&img, dest, 1.0))
        .map_err(|_| tr("Failed to open image").to_string())?;
    let data_url = format!("data:image/png;base64,{}", base64_encode(&png));
    if data_url.len() > MAX_ICON_DATA_URL_LEN {
        return Err(tr("Compressed image is too large, choose another one").to_string());
    }
    Ok(data_url)
}

pub fn decode_data_url_image(icon: &str) -> Option<echo_gfx::Image> {
    let rest = icon.strip_prefix("data:image/")?;
    let (_, b64) = rest.split_once(";base64,")?;
    let bytes = base64_decode(b64)?;
    echo_gfx::Image::decode(&bytes, Some(64)).ok()
}

pub enum AliasRunEvent {
    Progress { id: String, wf_name: String, text: String, is_test: bool },
    Confirm { id: String, wf_name: String, prompt: WorkflowConfirmPrompt },
    Done { id: String, result: Result<String, String>, is_test: bool },
}

/// Manages async background requests and temporary run-result timers for an `AliasesPanel`.
#[derive(Default)]
pub struct AliasHost {
    context_rx: Option<Receiver<FormContext>>,
    browse_rx: Option<Receiver<(usize, Option<String>)>>,
    image_rx: Option<Receiver<Result<Option<String>, String>>>,
    run_rxs: Vec<(String, Receiver<AliasRunEvent>)>,
    confirm_txs: HashMap<String, Sender<bool>>,
    done_until: HashMap<String, Instant>,
    notices: Vec<String>,
}

impl AliasHost {
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn run_quick_workflow(&mut self, dir: &Path, wf: WorkflowAlias) {
        self.spawn_run(dir, wf, false);
    }

    fn spawn_run(&mut self, dir: &Path, wf: WorkflowAlias, is_test: bool) {
        let (tx, rx) = mpsc::channel();
        let (confirm_tx, confirm_rx) = mpsc::channel();
        let dir = dir.to_owned();
        let run_id = if is_test {
            format!("__test__{}", wf.id)
        } else if wf.id.is_empty() {
            wf.alias.clone()
        } else {
            wf.id.clone()
        };
        // A second press on a running alias is ignored, as in old Echo.
        if self.confirm_txs.contains_key(&run_id) {
            return;
        }
        let wf_name = wf.name.clone();
        self.confirm_txs.insert(run_id.clone(), confirm_tx);
        let id = run_id.clone();
        let spawned = std::thread::Builder::new().name("echo-alias-run".into()).spawn(move || {
            let abort = AbortHandle::new();
            let result = workflow_exec::run_workflow_with(
                &dir,
                &wf,
                &abort,
                Some(&confirm_rx),
                &SystemTts,
                &SystemWorkstation,
                &mut |ev| match ev {
                    ExecEvent::Progress(p) => {
                        let _ = tx.send(AliasRunEvent::Progress {
                            id: run_id.clone(),
                            wf_name: wf_name.clone(),
                            text: p.text,
                            is_test,
                        });
                        post(Event::WorkerReady);
                    }
                    ExecEvent::Confirm(prompt) => {
                        let _ = tx.send(AliasRunEvent::Confirm {
                            id: run_id.clone(),
                            wf_name: wf_name.clone(),
                            prompt,
                        });
                        post(Event::WorkerReady);
                    }
                },
            );
            let _ = tx.send(AliasRunEvent::Done { id: run_id, result, is_test });
            post(Event::WorkerReady);
        });
        // If the spawn failed the sender is gone and `poll` drops the run.
        if let Err(e) = spawned {
            warn!("alias run: {e}");
        }
        self.run_rxs.push((id, rx));
    }

    pub fn next_wake(&self) -> Option<Duration> {
        self.done_until
            .values()
            .map(|t| t.saturating_duration_since(Instant::now()) + Duration::from_millis(5))
            .min()
    }

    pub fn sync_custom_icons(
        workflows: &[WorkflowAlias],
        panel: &mut AliasesPanel,
        images: &mut HashMap<ImageId, echo_gfx::Image>,
        next_image: &mut u32,
        min_id: u32,
    ) {
        panel.custom_icons.retain(|icon, id| {
            let keep = workflows.iter().any(|w| w.icon == *icon);
            if !keep {
                images.remove(id);
            }
            keep
        });
        for wf in workflows {
            if !wf.icon.starts_with("data:image/") || panel.custom_icons.contains_key(&wf.icon) {
                continue;
            }
            if let Some(img) = decode_data_url_image(&wf.icon) {
                let id = ImageId(*next_image);
                *next_image = next_image.wrapping_add(1).max(min_id);
                images.insert(id, img);
                panel.custom_icons.insert(wf.icon.clone(), id);
            }
        }
    }

    pub fn dispatch(
        &mut self,
        dir: &Path,
        effects: Vec<AliasEffect>,
        panel: &mut AliasesPanel,
        close: &mut bool,
        reloaded: &mut Option<Vec<WorkflowAlias>>,
    ) {
        for eff in effects {
            match eff {
                AliasEffect::Close => *close = true,
                AliasEffect::LoadContext => {
                    let (tx, rx) = mpsc::channel();
                    let dir = dir.to_owned();
                    let _ = std::thread::Builder::new().name("echo-alias-ctx".into()).spawn(move || {
                        let _ = tx.send(load_context(&dir));
                        post(Event::WorkerReady);
                    });
                    self.context_rx = Some(rx);
                }
                AliasEffect::Save(wf) => {
                    let res = save_workflow(dir, wf);
                    panel.set_save_result(res.clone());
                    if res.is_ok() {
                        let list = load_all_workflows(dir);
                        panel.set_workflows(list.clone());
                        *reloaded = Some(list);
                    }
                }
                AliasEffect::Delete(id) => {
                    let res = delete_workflow(dir, &id);
                    panel.set_delete_result(res.clone());
                    if res.is_ok() {
                        let list = load_all_workflows(dir);
                        panel.set_workflows(list.clone());
                        *reloaded = Some(list);
                    }
                }
                AliasEffect::Run(wf) => self.spawn_run(dir, wf, false),
                // The chat window takes this one itself; the bar never emits it.
                AliasEffect::SendToChat(_) => {}
                AliasEffect::Test(wf) => self.spawn_run(dir, wf, true),
                AliasEffect::ConfirmStep { id, approved } => {
                    if let Some(tx) = self.confirm_txs.get(&id) {
                        let _ = tx.send(approved);
                    }
                }
                AliasEffect::Browse { step, folder } => {
                    let (tx, rx) = mpsc::channel();
                    let _ = std::thread::Builder::new().name("echo-alias-browse".into()).spawn(move || {
                        let picked = if folder { pick_folder() } else { pick_executable_file() };
                        let s = picked.map(|p| p.to_string_lossy().into_owned());
                        let _ = tx.send((step, s));
                        post(Event::WorkerReady);
                    });
                    self.browse_rx = Some(rx);
                }
                AliasEffect::BrowseImage => {
                    let (tx, rx) = mpsc::channel();
                    let _ = std::thread::Builder::new().name("echo-alias-img".into()).spawn(move || {
                        let res = match pick_image_file() {
                            Some(path) => resize_icon_to_data_url(&path).map(Some),
                            None => Ok(None),
                        };
                        let _ = tx.send(res);
                        post(Event::WorkerReady);
                    });
                    self.image_rx = Some(rx);
                }
            }
        }
    }

    pub fn poll(&mut self, panel: &mut AliasesPanel) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.context_rx {
            if let Ok(ctx) = rx.try_recv() {
                panel.set_context(ctx);
                self.context_rx = None;
                changed = true;
            }
        }
        if let Some(rx) = &self.browse_rx {
            if let Ok((step, target)) = rx.try_recv() {
                panel.set_browse_result(step, target);
                self.browse_rx = None;
                changed = true;
            }
        }
        if let Some(rx) = &self.image_rx {
            if let Ok(res) = rx.try_recv() {
                panel.set_image_result(res);
                self.image_rx = None;
                changed = true;
            }
        }
        let mut remaining = Vec::with_capacity(self.run_rxs.len());
        for (run_id, rx) in self.run_rxs.drain(..) {
            let mut finished = false;
            loop {
                match rx.try_recv() {
                    Ok(AliasRunEvent::Progress { id, wf_name, text, is_test }) => {
                        if !is_test {
                            self.notices.push(if wf_name.is_empty() {
                                text.clone()
                            } else {
                                format!("{wf_name}: {text}")
                            });
                        }
                        panel.set_run_progress(&id, text);
                        changed = true;
                    }
                    Ok(AliasRunEvent::Confirm { id, wf_name, prompt }) => {
                        panel.set_run_confirm(&id, wf_name, prompt);
                        changed = true;
                    }
                    Ok(AliasRunEvent::Done { id, result, is_test }) => {
                        finished = true;
                        self.confirm_txs.remove(&id);
                        let notice = match &result {
                            Ok(m) | Err(m) if !m.trim().is_empty() => Some(m.clone()),
                            _ => None,
                        };
                        if let Some(m) = notice.filter(|_| !is_test) {
                            self.notices.push(m);
                        }
                        if is_test {
                            panel.set_test_result(&id, result);
                        } else {
                            let ok = result.is_ok();
                            panel.set_run_result(&id, result);
                            if ok {
                                self.done_until.insert(id, Instant::now() + DONE_BADGE_FOR);
                            } else {
                                self.done_until.remove(&id);
                            }
                        }
                        changed = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.confirm_txs.remove(&run_id);
                        finished = true;
                        break;
                    }
                }
            }
            if !finished {
                remaining.push((run_id, rx));
            }
        }
        self.run_rxs = remaining;

        let now = Instant::now();
        self.done_until.retain(|id, until| {
            if now >= *until {
                panel.runs.remove(id);
                changed = true;
                false
            } else {
                true
            }
        });
        changed
    }
}
