//! Blocking window metadata and icon extraction stay off the compositor thread.
use echo_core::apps::{AppGroup, Tracker, WindowEvent};
use echo_core::bar_apps;
use echo_core::settings::BarLayout;
use echo_platform::icons::{app::AppIcons, IconBitmap, IconService};
use echo_platform::uiloop::{post, Event};
use echo_platform::windows::{
    info, pins,
    watcher::{Change, Watcher},
};
use std::path::Path;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

pub struct AppSnapshot {
    pub groups: Vec<AppGroup>,
    pub icons: Vec<Option<Arc<IconBitmap>>>,
}
enum Request {
    Change(Change),
    Resync,
    Layout(Box<BarLayout>),
    Quit,
}
pub struct AppWorker {
    watcher: Option<Watcher>,
    tx: mpsc::Sender<Request>,
    pub rx: mpsc::Receiver<AppSnapshot>,
    join: Option<JoinHandle<()>>,
}
impl AppWorker {
    pub fn start(dir: &Path, dark: bool, icon_px: u32, mut layout: BarLayout) -> std::io::Result<Self> {
        let (tx, commands) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let dir = dir.to_owned();
        let join = std::thread::Builder::new().name("echo-bar-apps".into()).spawn(move || {
            let mut tracker = Tracker::new(info::WinSource::new());
            let windows_pins = pins::load(&pins::sources());
            let mut pins = bar_apps::pins(&windows_pins, &layout);
            let mut icons = AppIcons::new(IconService::new(&dir, 2 * 1024 * 1024));
            let mut initial = true;
            let mut request = Request::Resync;
            loop {
                let changed = match request {
                    Request::Quit => break,
                    Request::Layout(new) => {
                        layout = *new;
                        pins = bar_apps::pins(&windows_pins, &layout);
                        true
                    }
                    Request::Resync => {
                        tracker.resync(&info::enum_top_level(), initial, echo_platform::windows::now_ms());
                        tracker.handle(WindowEvent::Foreground, info::foreground(), echo_platform::windows::now_ms());
                        initial = false;
                        true
                    }
                    Request::Change(Change::Window { event, hwnd }) => {
                        echo_platform::launcher::window_changed(Change::Window { event, hwnd });
                        tracker.handle(event, hwnd, echo_platform::windows::now_ms())
                    }
                    Request::Change(Change::Flash { hwnd, on }) => {
                        echo_platform::launcher::window_changed(Change::Flash { hwnd, on });
                        tracker.set_flashing(hwnd, on)
                    }
                };
                if changed {
                    let groups = tracker.groups(&pins);
                    let images = groups.iter().map(|g| icons.get(g, icon_px, dark)).collect();
                    if results.send(AppSnapshot { groups, icons: images }).is_err() {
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
        Ok(Self { watcher, tx, rx, join: Some(join) })
    }
    /// The pins and their order may have changed.
    pub fn set_layout(&self, layout: &BarLayout) {
        let _ = self.tx.send(Request::Layout(Box::new(layout.clone())));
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
