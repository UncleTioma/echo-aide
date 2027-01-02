//! Blocking window metadata and icon extraction stay off the compositor thread.
use echo_core::app_menu::PinTarget;
use echo_core::apps::{AppGroup, PinnedApp, Tracker, WindowEvent};
use echo_core::bar_apps;
use echo_core::settings::BarLayout;
use echo_platform::icons::{app::AppIcons, IconBitmap, IconService};
use echo_platform::uiloop::{post, Event};
use echo_platform::windows::{
    info, pins,
    watcher::{Change, Watcher},
};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

pub struct AppSnapshot {
    pub groups: Vec<AppGroup>,
    pub windows_pins: Vec<PinnedApp>,
    pub icons: Vec<Option<Arc<IconBitmap>>>,
    pub layout_gen: u64,
}
pub struct PinPreview {
    pub gen: u64,
    pub target: Option<PinTarget>,
    pub icon: Option<Arc<IconBitmap>>,
}
enum Request {
    Change(Change),
    Resync,
    Layout(u64, Box<BarLayout>),
    Preview(u64, PathBuf),
    Quit,
}
pub struct AppWorker {
    watcher: Option<Watcher>,
    tx: mpsc::Sender<Request>,
    pub rx: mpsc::Receiver<AppSnapshot>,
    pub preview_rx: mpsc::Receiver<PinPreview>,
    join: Option<JoinHandle<()>>,
}
impl AppWorker {
    pub fn start(dir: &Path, dark: bool, icon_px: u32, mut layout: BarLayout) -> std::io::Result<Self> {
        let (tx, commands) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let (preview_tx, preview_rx) = mpsc::channel();
        let dir = dir.to_owned();
        let join = std::thread::Builder::new().name("echo-bar-apps".into()).spawn(move || {
            let mut tracker = Tracker::new(info::WinSource::new());
            let mut pin_sources = pins::sources();
            let mut windows_pins = pins::load(&pin_sources);
            let mut pins = bar_apps::pins(&windows_pins, &layout);
            let mut icons = AppIcons::new(IconService::new(&dir, 2 * 1024 * 1024));
            let mut initial = true;
            let mut layout_gen = 0u64;
            let mut request = Request::Resync;
            loop {
                let mut refresh_pins = false;
                let mut changed = match request {
                    Request::Quit => break,
                    Request::Layout(gen, new) => {
                        layout_gen = gen;
                        layout = *new;
                        pins = bar_apps::pins(&windows_pins, &layout);
                        true
                    }
                    Request::Preview(gen, path) => {
                        let target = pins::pin_from_file(&path);
                        let icon = target.as_ref().and_then(|t| {
                            let tmp = AppGroup {
                                key: t.identity.key(),
                                identity: t.identity.clone(),
                                name: t.name.clone(),
                                launch_target: t.launch_target.clone(),
                                ..Default::default()
                            };
                            icons.get(&tmp, icon_px, dark)
                        });
                        if preview_tx.send(PinPreview { gen, target, icon }).is_ok() {
                            post(Event::WorkerReady);
                        }
                        false
                    }
                    Request::Resync => {
                        refresh_pins = !initial;
                        tracker.resync(&info::enum_top_level(), initial, echo_platform::windows::now_ms());
                        tracker.handle(WindowEvent::Foreground, info::foreground(), echo_platform::windows::now_ms());
                        initial = false;
                        true
                    }
                    Request::Change(Change::Window { event, hwnd }) => {
                        refresh_pins = event == WindowEvent::Foreground;
                        echo_platform::launcher::window_changed(Change::Window { event, hwnd });
                        tracker.handle(event, hwnd, echo_platform::windows::now_ms())
                    }
                    Request::Change(Change::Flash { hwnd, on }) => {
                        echo_platform::launcher::window_changed(Change::Flash { hwnd, on });
                        tracker.set_flashing(hwnd, on)
                    }
                };
                if refresh_pins {
                    let latest = pins::sources();
                    if latest != pin_sources {
                        pin_sources = latest;
                        windows_pins = pins::load(&pin_sources);
                        pins = bar_apps::pins(&windows_pins, &layout);
                        changed = true;
                    }
                }
                if changed {
                    let groups = tracker.groups(&pins);
                    let images = groups.iter().map(|g| icons.get(g, icon_px, dark)).collect();
                    if results
                        .send(AppSnapshot { groups, windows_pins: windows_pins.clone(), icons: images, layout_gen })
                        .is_err()
                    {
                        break;
                    }
                    post(Event::WorkerReady);
                }
                let Ok(next) = commands.recv() else {
                    break;
                };
                request = next;
            }
        })?;
        let events = tx.clone();
        let watcher = match Watcher::start(move |change| {
            let _ = events.send(Request::Change(change));
            if matches!(change, Change::Window { event: WindowEvent::Foreground, .. }) {
                post(Event::MenuFocusLost);
                post(Event::SystemChanged);
            }
        }) {
            Ok(w) => Some(w),
            Err(e) => {
                echo_platform::warn!("window watcher: {e}");
                None
            }
        };
        Ok(Self { watcher, tx, rx, preview_rx, join: Some(join) })
    }
    /// The pins and their order may have changed.
    pub fn set_layout(&self, gen: u64, layout: &BarLayout) {
        let _ = self.tx.send(Request::Layout(gen, Box::new(layout.clone())));
    }
    pub fn load_preview(&self, gen: u64, path: PathBuf) {
        let _ = self.tx.send(Request::Preview(gen, path));
    }
    pub fn resync(&self) {
        let _ = self.tx.send(Request::Resync);
    }
}
impl Drop for AppWorker {
    fn drop(&mut self) {
        self.watcher.take();
        let _ = self.tx.send(Request::Quit);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
