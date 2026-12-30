//! Notification area (`Shell_TrayWnd`) host: receives `Shell_NotifyIcon` icons, copies
//! their `HICON`s, forwards traffic to Explorer, delivers clicks, and publishes change events.

mod clicks;
mod find;
mod missing;
mod popups;
mod programs;
pub mod protocol;
mod snapshot;
pub mod state;
mod win32;
#[cfg(test)]
mod live_tests;

use std::fmt;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::screen_side::Rect;

use crate::monitors::Monitor;
use crate::screen::rect::logical_to_physical_unclamped;

pub use clicks::IconId;
pub use programs::{open_program, quit_program};
pub use protocol::{
    build_click_messages, pack_xy, parse_icon_rect_query, parse_notify_data, ClickMessage, IconRectQuery, NidLayout,
    NotifyOp, ParsedNotify, TrayClick,
};
pub use snapshot::OwnedHicon;
pub use state::{AnchorState, TrayEntry, TrayEvent, TrayIcon, TrayPlatform, TrayState, ANCHOR_LIFETIME};

const CLICK_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum TrayError {
    ThreadStart(std::io::Error),
    StartupTimeout,
    CreateWindow(windows::core::Error),
    IconGone,
    NotResponding,
    SendFailed(windows::core::Error),
}

impl fmt::Display for TrayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ThreadStart(e) => write!(f, "tray thread start failed: {e}"),
            Self::StartupTimeout => f.write_str("tray host window did not start in time"),
            Self::CreateWindow(e) => write!(f, "create Shell_TrayWnd failed: {e}"),
            Self::IconGone => f.write_str("tray icon is gone"),
            Self::NotResponding => f.write_str("the program does not respond"),
            Self::SendFailed(e) => write!(f, "tray click send failed: {e}"),
        }
    }
}

impl std::error::Error for TrayError {}

pub type ScaleFn = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type FallbackAnchorFn = Arc<dyn Fn() -> Option<Rect> + Send + Sync>;

#[derive(Clone)]
pub struct TrayConfig {
    /// Returns the bar's DPI scale (`1.5` at 150%); falls back to the monitor DPI when `None`.
    pub scale: Option<ScaleFn>,
    /// Fallback icon anchor rectangle in physical screen pixels for `Shell_NotifyIconGetRect`.
    pub fallback_anchor: Option<FallbackAnchorFn>,
    /// Posts `uiloop::Event::WorkerReady` whenever the tray icon list changes.
    pub wake_uiloop: bool,
    /// Remembers what a click on an icon has to send, for icons only Explorer can tell of.
    pub clicks_file: Option<PathBuf>,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self { scale: None, fallback_anchor: None, wake_uiloop: true, clicks_file: None }
    }
}

pub struct TrayHost {
    shared: Arc<win32::TrayShared>,
    done: mpsc::Receiver<()>,
    join: Option<JoinHandle<()>>,
}

impl TrayHost {
    pub fn start(config: TrayConfig) -> Result<Self, TrayError> {
        Self::start_with(config, win32::Tuning::default())
    }

    pub(crate) fn start_with(config: TrayConfig, tuning: win32::Tuning) -> Result<Self, TrayError> {
        let shared = Arc::new(win32::TrayShared::new(config, tuning));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let shared_thread = shared.clone();
        let join = std::thread::Builder::new()
            .name("echo-tray-host".into())
            .spawn(move || win32::run_tray_thread(shared_thread, ready_tx, done_tx))
            .map_err(TrayError::ThreadStart)?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(_hwnd)) => Ok(Self { shared, done, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err(TrayError::StartupTimeout),
        }
    }

    /// Subscribes to debounced icon-list change notifications.
    pub fn subscribe(&self) -> mpsc::Receiver<TrayEvent> {
        self.shared.subscribe()
    }

    /// Current list of visible tray icons.
    pub fn icons(&self) -> Vec<TrayIcon> {
        self.shared.icons()
    }

    pub fn icon(&self, id: &str) -> Option<TrayIcon> {
        self.icons().into_iter().find(|i| i.id == id)
    }

    /// Puts our window back in front of Explorer's and asks the programs that should have an icon
    /// here and have none. Called when the popup opens.
    pub fn refresh(&self) {
        win32::post_refresh(self.shared.hwnd.load(std::sync::atomic::Ordering::Acquire));
    }

    /// Updates the fallback anchor rectangle (physical screen pixels) used by `Shell_NotifyIconGetRect`.
    pub fn set_fallback_anchor(&self, rect_phys: Option<Rect>) {
        let mut guard = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.fallback_override = rect_phys;
    }

    /// Forwards a click at `from_phys` (physical screen pixels) to the icon's owning window.
    pub fn click(&self, id: &str, from_phys: Rect, button: TrayClick) -> Result<(), TrayError> {
        self.shared.click(id, from_phys, button)
    }

    /// Converts a monitor-local logical rectangle (`echo-ui` DIPs) to physical screen pixels and forwards the click.
    pub fn click_logical(
        &self,
        id: &str,
        monitor: &Monitor,
        from_logical: Rect,
        button: TrayClick,
    ) -> Result<(), TrayError> {
        let phys = logical_to_physical_unclamped(from_logical, (monitor.rect.left, monitor.rect.top), monitor.dpi)
            .unwrap_or(monitor.rect);
        self.click(id, phys, button)
    }

    /// True shortly after forwarding a click or while what it opened (a menu, a flyout) is there.
    pub fn is_menu_or_popup_active(&self) -> bool {
        let recent = self
            .shared
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_click
            .is_some_and(|at| at.elapsed() < CLICK_GRACE);
        recent || popups::any_open(&self.shared.popups)
    }

    /// Whether a screen pixel is on a menu or flyout that a click here opened.
    pub fn on_popup(&self, x: i32, y: i32) -> bool {
        popups::contains(&self.shared.popups, x, y)
    }

    pub fn stop(&mut self) {
        let hwnd = self.shared.hwnd.swap(0, std::sync::atomic::Ordering::AcqRel);
        if hwnd != 0 {
            win32::post_close(hwnd);
            let _ = self.done.recv_timeout(Duration::from_secs(2));
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore = "live tray probe against Explorer; run manually with --ignored"]
    fn live_tray_host_probe() {
        let want = std::env::var("ECHO_TRAY_PROBE").unwrap_or_default().to_lowercase();
        let mut host = TrayHost::start(TrayConfig { wake_uiloop: false, ..Default::default() }).unwrap();
        let rx = host.subscribe();
        std::thread::sleep(Duration::from_secs(3));
        while rx.try_recv().is_ok() {}
        let icons = host.icons();
        assert!(!icons.is_empty() || want.is_empty(), "expected at least one live tray icon");
        if !want.is_empty() {
            let target = icons
                .into_iter()
                .find(|i| i.name.to_lowercase().contains(&want) || i.exe_path.to_lowercase().contains(&want))
                .expect("requested tray icon found");
            assert!(target.icon.is_some());
            host.click(&target.id, Rect::new(24, 1000, 56, 1032), TrayClick::Right).unwrap();
            std::thread::sleep(Duration::from_millis(500));
        }
        host.stop();
    }
}
