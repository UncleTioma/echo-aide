//! What the "Screen" tab asks of the window. A child of `window`, as `panel_actions` is.
//! A picture is taken only on a click and leaves the computer only through `run`'s AI requests.

use super::*;
use crate::shell::chat::screen_tab::{self, Origin, ScreenMsg, Shot};
use echo_core::chat::screen_tab::Action;
use std::sync::mpsc::Sender;

const FIRST_SCREEN_IMAGE: u32 = 0x8300_0000;
const COPIED_FOR: Duration = Duration::from_secs(2);

/// What the tab's worker brings back.
pub(super) enum ScreenDone {
    /// `None`: the file dialog was cancelled.
    Shot(Option<std::result::Result<Shot, String>>),
    Text(std::result::Result<String, String>),
}

impl Chat {
    pub(super) fn screen_action(&mut self, msg: ScreenMsg) {
        match msg {
            ScreenMsg::Grab(origin) => self.screen_grab(origin),
            ScreenMsg::Clear => {
                self.view.panel.screen.clear();
                self.screen_job = None;
                self.screen_image = None;
            }
            ScreenMsg::Dismiss => self.view.panel.screen.error.clear(),
            ScreenMsg::Zoom(closer) => self.view.panel.screen.zoom_by(closer),
            ScreenMsg::Run(action) => self.screen_run(action),
            ScreenMsg::Copy => {
                copy(&self.view.panel.screen.result);
                self.view.panel.screen.copied_until = Some(Instant::now() + COPIED_FOR);
            }
        }
        self.dirty = true;
    }

    /// Looked at when the tab opens and when the window is turned to: no watching in between.
    pub(super) fn refresh_clipboard(&mut self) {
        if self.view.side != Some(PanelTab::Screen) {
            return;
        }
        let has = !echo_platform::quiet::in_test() && echo_platform::screen::has_clipboard_image();
        self.dirty |= std::mem::replace(&mut self.view.panel.screen.has_clipboard, has) != has;
    }

    fn screen_grab(&mut self, origin: Origin) {
        if self.screen_job.is_some() {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        let monitor = self.own_monitor();
        let below = (origin == Origin::Window).then(|| echo_platform::screen::window_rect_below(hwnd)).flatten();
        let hide = matches!(origin, Origin::Screen | Origin::Window);
        self.screen_spawn(hide, move || {
            let mut file = None;
            if origin == Origin::File {
                file = echo_platform::save_dialog::pick_open_paths().into_iter().next();
                if file.is_none() {
                    return ScreenDone::Shot(None);
                }
            }
            let source = capture::System { monitor, below };
            ScreenDone::Shot(Some(screen_tab::grab(&source, origin, file)))
        });
    }

    fn screen_run(&mut self, action: Action) {
        let state = &mut self.view.panel.screen;
        if self.screen_job.is_some() {
            return;
        }
        let Some(shot) = &state.shot else {
            state.error = tr("Take a screenshot or choose a picture first").into();
            return;
        };
        let png = shot.png.clone();
        state.begin(action);
        if action == Action::Ocr {
            let monitor = self.own_monitor();
            self.screen_spawn(false, move || {
                let source = capture::System { monitor, below: None };
                ScreenDone::Text(screen_tab::read(&source, &png))
            });
            return;
        }
        let (title, prompt) = screen_tab::request(action, state.prompt.text());
        let sent = capture::save_png(&png, &self.dir, widgets::now_ms())
            .and_then(|file| self.conversation.send_as(&title, Some(&prompt), vec![file]).map_err(|e| e.to_string()));
        match sent {
            Ok(()) => {
                self.view.panel.screen.answer = self.conversation.messages().last().map(|m| m.id.clone());
                self.view.feed.scroll_to_end();
            }
            Err(e) => self.view.panel.screen.error = e,
        }
    }

    /// Runs `work` off the UI thread; with `hide` the chat is left out of the picture meanwhile.
    fn screen_spawn(&mut self, hide: bool, work: impl FnOnce() -> ScreenDone + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        match self.spawn_unseen(hide, tx, work) {
            Ok(()) => {
                self.screen_job = Some(rx);
                self.view.panel.screen.busy = true;
                self.view.panel.screen.error.clear();
            }
            Err(e) => self.view.panel.screen.error = e.to_string(),
        }
    }

    pub(super) fn spawn_unseen<T: Send + 'static>(
        &self,
        hide: bool,
        tx: Sender<T>,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<()> {
        let hwnd = self.hwnd.0 as isize;
        if hide {
            // SAFETY: our own window; DwmFlush waits until the change is on screen.
            unsafe {
                let _ = SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE);
                let _ = DwmFlush();
            }
        }
        std::thread::Builder::new().name("echo-chat-capture".into()).spawn(move || {
            let done = work();
            let _ = tx.send(done);
            if hide {
                // SAFETY: restores our own window; a closed one only makes the call fail.
                let _ = unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), WDA_NONE) };
            }
            uiloop::post(Event::WorkerReady);
        })?;
        Ok(())
    }

    pub(super) fn own_monitor(&self) -> Option<Monitor> {
        let mut r = RECT::default();
        // SAFETY: valid out pointer for our own window.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        echo_platform::monitors::enumerate()
            .into_iter()
            .find(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom)
    }

    /// Takes a finished worker's result and ends the "Copied" mark.
    pub(super) fn screen_poll(&mut self) {
        if self.view.panel.screen.copied_until.is_some_and(|at| Instant::now() >= at) {
            self.view.panel.screen.copied_until = None;
            self.dirty = true;
        }
        let Some(Ok(done)) = self.screen_job.as_ref().map(Receiver::try_recv) else { return };
        self.screen_done(done);
    }

    pub(super) fn screen_done(&mut self, done: ScreenDone) {
        self.screen_job = None;
        let state = &mut self.view.panel.screen;
        state.busy = false;
        match done {
            ScreenDone::Shot(None) => {}
            ScreenDone::Shot(Some(Ok(shot))) => {
                let (w, h, pixels) = &shot.preview;
                let id = ImageId(self.next_screen_image);
                self.next_screen_image = self.next_screen_image.wrapping_add(1).max(FIRST_SCREEN_IMAGE);
                self.screen_image = Some((id, echo_gfx::Image::from_pbgra(*w, *h, pixels.clone())));
                state.image = Some(id);
                state.show(shot);
            }
            ScreenDone::Shot(Some(Err(e))) => state.error = e,
            ScreenDone::Text(Ok(text)) => state.result = text,
            ScreenDone::Text(Err(e)) => state.error = e,
        }
        self.dirty = true;
    }
}
