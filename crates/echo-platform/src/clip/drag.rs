//! Dragging entries out of the popup. OLE's loop runs on the UI thread: it keeps dispatching
//! messages, and `uiloop::pump` lets the bar go on living meanwhile. The one thing it waits for is
//! the program under the pointer, so a program that hangs is found out before OLE calls it.

use std::cell::Cell;

use windows::core::{implement, Result, BOOL, HRESULT};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, LPARAM, POINT, S_OK, WPARAM,
};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::SHCreateDataObject;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowThreadProcessId, SendMessageTimeoutW, WindowFromPoint, SMTO_ABORTIFHUNG, WM_NULL,
};

use crate::screen::clipboard::OwnedHGlobal;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragEnd {
    Taken,
    /// Dropped where nobody took it, or Esc.
    NotTaken,
}

/// A FORMATETC for global memory.
pub(super) fn memory_format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The shell's own data object, which also carries the drag picture formats of others.
pub fn data_object(formats: &[(u16, Vec<u8>)]) -> Result<IDataObject> {
    // SAFETY: no inputs; each block of memory goes over to the object only when SetData succeeds.
    unsafe {
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        for (id, bytes) in formats {
            let Ok(memory) = OwnedHGlobal::from_bytes(bytes) else { continue };
            let medium = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: memory.0 },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            };
            data.SetData(&memory_format(*id), &medium, true)?;
            memory.disarm();
        }
        Ok(data)
    }
}

/// How long the program under the pointer may take to show that it is alive.
const ANSWER_MS: u32 = 1000;

/// Whether the window's thread looks at its messages. One of ours is on this very thread.
fn answers(window: HWND, ms: u32) -> bool {
    let mut pid = 0;
    // SAFETY: an empty message with a time limit; a dead window fails at once, which is an answer.
    unsafe {
        let thread = GetWindowThreadProcessId(window, Some(&mut pid));
        thread == 0
            || pid == std::process::id()
            || SendMessageTimeoutW(window, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, ms, None).0 != 0
            || GetWindowThreadProcessId(window, None) == 0
    }
}

fn under_pointer() -> HWND {
    let mut at = POINT::default();
    // SAFETY: plain queries.
    unsafe {
        let _ = GetCursorPos(&mut at);
        WindowFromPoint(at)
    }
}

/// Asks a window when the pointer comes to it, and again before something is dropped on it.
#[implement(IDropSource)]
struct Dragging {
    asked: Cell<isize>,
}

impl Dragging {
    fn stuck(&self, window: HWND, dropping: bool, answers: impl Fn(HWND) -> bool) -> bool {
        let new = self.asked.replace(window.0 as isize) != window.0 as isize;
        (new || dropping) && !answers(window)
    }
}

fn next_step(escape: bool, left_down: bool, stuck: impl FnOnce() -> bool) -> HRESULT {
    match (escape, left_down) {
        (true, _) => DRAGDROP_S_CANCEL,
        _ if stuck() => {
            crate::warn!("drag: the program under the pointer does not answer");
            DRAGDROP_S_CANCEL
        }
        (_, false) => DRAGDROP_S_DROP,
        _ => S_OK,
    }
}

impl IDropSource_Impl for Dragging_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        crate::uiloop::pump();
        let down = keys.0 & MK_LBUTTON.0 != 0;
        next_step(escape.as_bool(), down, || self.stuck(under_pointer(), !down, |w| answers(w, ANSWER_MS)))
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Runs until the button is released. Call it from a window procedure of the UI thread, or the
/// loop gets no turns meanwhile. Only a copy is offered: nobody may move the user's files away.
pub fn run(formats: &[(u16, Vec<u8>)]) -> DragEnd {
    if crate::quiet::quiet() {
        crate::quiet::blocked("drag", "entries", "");
        return DragEnd::NotTaken;
    }
    crate::uiloop::set_dragging(true);
    let mut effect = DROPEFFECT_NONE;
    // SAFETY: this thread is an STA with OLE; the object and the source live through the call.
    let result = unsafe {
        let _ = OleInitialize(None);
        data_object(formats).map(|data| {
            let source: IDropSource = Dragging { asked: Cell::new(0) }.into();
            DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect)
        })
    };
    crate::uiloop::set_dragging(false);
    match result {
        Ok(r) if r == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE => DragEnd::Taken,
        Ok(_) => DragEnd::NotTaken,
        Err(e) => {
            crate::warn!("drag: {e}");
            DragEnd::NotTaken
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, PeekMessageW, HWND_MESSAGE, MSG, PM_REMOVE};

    #[test]
    fn the_drag_goes_on_while_the_button_is_down() {
        assert_eq!(next_step(false, true, || false), S_OK);
        assert_eq!(next_step(false, false, || false), DRAGDROP_S_DROP);
        assert_eq!(next_step(true, true, || false), DRAGDROP_S_CANCEL);
        assert_eq!(next_step(false, false, || true), DRAGDROP_S_CANCEL);
    }

    #[test]
    fn a_window_is_asked_when_reached_and_before_the_drop() {
        let drag = Dragging { asked: Cell::new(0) };
        let (one, two) = (HWND(11 as *mut _), HWND(12 as *mut _));
        let dead = |_: HWND| false;
        assert!(!drag.stuck(one, false, |_| true));
        assert!(!drag.stuck(one, false, dead), "not on every move");
        assert!(drag.stuck(two, false, dead));
        assert!(drag.stuck(two, true, dead));
        assert!(!drag.stuck(two, true, |_| true));
    }

    /// Another program whose window looks at its messages only for the first half second.
    #[test]
    fn a_program_that_hangs_is_found_out() {
        const CHILD: &str = "ECHO_TEST_HANGS";
        if std::env::var_os(CHILD).is_some() {
            // SAFETY: a message-only window of a system class, gone with this process.
            unsafe {
                let parent = Some(HWND_MESSAGE);
                let window = CreateWindowExW(
                    Default::default(),
                    w!("STATIC"),
                    None,
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    parent,
                    None,
                    None,
                    None,
                );
                println!("window {}", window.unwrap().0 as isize);
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(1500) {
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE);
                    std::thread::sleep(Duration::from_millis(5));
                }
                println!("hangs");
                std::thread::sleep(Duration::from_secs(20));
            }
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["a_program_that_hangs_is_found_out", "--nocapture"])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(|l| l.ok());
        let window = lines.find_map(|l| l.split_once("window ")?.1.trim().parse::<isize>().ok()).unwrap();
        let window = HWND(window as *mut _);
        let alive = answers(window, 1000);
        lines.find(|l| l.contains("hangs")).unwrap();
        let start = Instant::now();
        let hung = answers(window, 300);
        let took = start.elapsed();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(alive && !hung && took < Duration::from_millis(1500), "{alive} {hung} {took:?}");
        assert!(answers(window, 300), "a window that is gone holds nobody up");
    }
}
