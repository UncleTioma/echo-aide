//! Asks Explorer for the icons of programs that sent us none. Some (Spotify) ignore
//! `TaskbarCreated`: what they added before our window was there only Explorer has. Its answer to
//! the `Shell_NotifyIconGetRect` query tells whether it does. All on a thread of its own, so a slow
//! Explorer does not hold up the tray window.

use std::collections::HashSet;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, IsWindowVisible, SendMessageTimeoutW, HWND_MESSAGE, SMTO_ABORTIFHUNG, WM_COPYDATA,
};

use super::clicks::IconId;
use super::protocol::{icon_rect_query, COPYDATA_ICON_POS};
use super::snapshot::Recorded;
use super::state::Recovered;
use super::win32::{self, file_name, TrayInner, TrayShared};
use crate::icons::{extract, IconBitmap};
use crate::windows::info;

/// A program that was just asked itself gets this long to answer: its own word is better.
const ANSWER_TIME: Duration = Duration::from_millis(500);
const TIMEOUT_MS: u32 = 200;
/// For one program: some have dozens of recorded icons or windows.
const MAX_QUESTIONS: usize = 256;
const MAX_MESSAGE_WINDOWS: usize = 8192;
/// Of the exe's own icon, when Windows recorded no picture.
const ICON_PX: u32 = 32;

pub(crate) struct Program {
    pub exe: String,
    pub pids: HashSet<u32>,
}

/// Lets the next search start, also after a panic.
struct Busy(Arc<TrayShared>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.finding.store(false, Ordering::Release);
    }
}

/// False when the last search is not over yet. `asked`: some of the programs were asked just now.
pub(crate) fn start(shared: &Arc<TrayShared>, programs: Vec<Program>, asked: bool) -> bool {
    if shared.finding.swap(true, Ordering::AcqRel) {
        return false;
    }
    let busy = Busy(shared.clone());
    let spawned = std::thread::Builder::new().name("echo-tray-find".into()).spawn(move || {
        if asked {
            std::thread::sleep(ANSWER_TIME);
        }
        let shared = busy.0.clone();
        let (found, again) = search(&shared, &programs);
        drop(busy);
        win32::post_found(shared.hwnd.load(Ordering::Acquire), found, again);
    });
    if let Err(e) = spawned {
        crate::warn!("tray: cannot ask Explorer for icons: {e}");
    }
    true
}

/// Whether icons were added, and whether to try once more later.
fn search(shared: &TrayShared, programs: &[Program]) -> (bool, bool) {
    let own = HWND(shared.hwnd.load(Ordering::Acquire) as *mut c_void);
    let Some(explorer) = win32::find_explorer_tray(own) else { return (false, true) };
    let windows = windows_of(programs);
    let (mut found, mut again) = (false, false);
    for p in programs {
        // The host was stopped.
        if shared.hwnd.load(Ordering::Acquire) == 0 {
            break;
        }
        let mine: Vec<u64> = windows.iter().filter(|w| p.pids.contains(&w.0)).map(|w| w.1).collect();
        // It has ended meanwhile.
        if mine.is_empty() {
            continue;
        }
        let (records, picture, deletes) = {
            let guard = shared.lock();
            if guard.state.has_icon_of(&p.exe) {
                continue;
            }
            let (records, picture) = shared.records(&guard, &p.exe);
            (records, picture, guard.state.deletes())
        };
        let mut hits = Vec::new();
        for (window, record) in questions(&mine, &records) {
            match explorer_has(explorer, window, record.id) {
                Some(true) => hits.push((window, record)),
                Some(false) => {}
                None => return (found, true),
            }
        }
        if hits.is_empty() {
            if shared.lock().absent.insert(p.exe.to_lowercase()) {
                crate::info!("tray: Explorer has no icon of {} either", file_name(&p.exe));
            }
            continue;
        }
        let icon = if picture { None } else { exe_icon(&p.exe) };
        let icons: Vec<Recovered> =
            hits.into_iter().map(|(window, r)| recovered(shared, &p.exe, &mine, window, r, icon.clone())).collect();
        let mut guard = shared.lock();
        // One of the answers may be about an icon that is gone by now.
        if guard.state.deletes() != deletes {
            again = true;
            continue;
        }
        // It answered after all.
        if guard.state.has_icon_of(&p.exe) {
            continue;
        }
        let TrayInner { state, platform, absent, .. } = &mut *guard;
        absent.remove(&p.exe.to_lowercase());
        for icon in icons {
            let clicks = if icon.callback != 0 { "known" } else { "not known" };
            if state.recover(icon, platform) {
                found = true;
                crate::info!("tray: icon of {} found at Explorer, its clicks are {clicks}", file_name(&p.exe));
            }
        }
    }
    (found, again)
}

/// The windows of these programs with their processes, message-only ones too: icons live there, and
/// no broadcast reaches them.
fn windows_of(programs: &[Program]) -> Vec<(u32, u64)> {
    let mut all = info::enum_top_level();
    let mut last = None;
    for _ in 0..MAX_MESSAGE_WINDOWS {
        // SAFETY: plain search; when `last` has died meanwhile it fails and the walk ends.
        let next = unsafe { FindWindowExW(Some(HWND_MESSAGE), last, PCWSTR::null(), PCWSTR::null()) };
        let Ok(w) = next else { break };
        all.push(info::id_of(w));
        last = Some(w);
    }
    all.into_iter()
        .map(|w| (info::window_pid(w), w))
        .filter(|(pid, _)| programs.iter().any(|p| p.pids.contains(pid)))
        .collect()
}

/// What to ask about: a guid says it all, a number counts within a window.
fn questions<'a>(windows: &[u64], records: &'a [Recorded]) -> Vec<(u64, &'a Recorded)> {
    let mut seen = HashSet::new();
    let records: Vec<&Recorded> = records.iter().filter(|r| seen.insert(r.id)).collect();
    let (guids, numbers): (Vec<&Recorded>, Vec<&Recorded>) =
        records.into_iter().partition(|r| matches!(r.id, IconId::Guid(_)));
    let guids = guids.into_iter().filter(|_| !windows.is_empty()).map(|r| (0, r));
    let numbers = windows.iter().flat_map(|&w| numbers.iter().map(move |&r| (w, r)));
    guids.chain(numbers).take(MAX_QUESTIONS).collect()
}

/// `None`: Explorer did not answer in time.
fn explorer_has(explorer: HWND, window: u64, id: IconId) -> Option<bool> {
    let query = icon_rect_query(window as u32, id);
    let data =
        COPYDATASTRUCT { dwData: COPYDATA_ICON_POS, cbData: query.len() as u32, lpData: query.as_ptr() as *mut c_void };
    let lp = LPARAM(&data as *const COPYDATASTRUCT as isize);
    let mut at = 0usize;
    // SAFETY: `query` and `data` outlive the call; Windows copies them for the receiver.
    let sent = unsafe {
        SendMessageTimeoutW(explorer, WM_COPYDATA, WPARAM(0), lp, SMTO_ABORTIFHUNG, TIMEOUT_MS, Some(&mut at))
    };
    (sent.0 != 0).then_some(at != 0)
}

fn exe_icon(exe: &str) -> Option<Arc<IconBitmap>> {
    extract::from_file(Path::new(exe), 0, ICON_PX).map(Arc::new)
}

/// `window` is 0 for an icon with a guid.
fn recovered(
    shared: &TrayShared,
    exe: &str,
    windows: &[u64],
    window: u64,
    record: &Recorded,
    icon: Option<Arc<IconBitmap>>,
) -> Recovered {
    let mut click = shared.clicks().find(exe, record.id).cloned();
    let window = if window != 0 {
        window
    } else {
        let class = click.as_ref().map(|c| c.class.clone()).unwrap_or_default();
        let mut owners = windows.iter().copied().filter(|&w| !class.is_empty() && info::class_name(w) == class);
        match (owners.next(), owners.next()) {
            (Some(w), None) => w,
            // A click must not go to a wrong window. Any window will do to see that the program
            // lives; a hidden one stays longer.
            _ => {
                click = None;
                // SAFETY: plain query.
                let hidden = |w: &&u64| !unsafe { IsWindowVisible(info::hwnd(**w)) }.as_bool();
                windows.iter().find(hidden).or(windows.first()).copied().unwrap_or(0)
            }
        }
    };
    let (uid, guid) = match record.id {
        IconId::Uid(u) => (u, None),
        IconId::Guid(g) => (click.as_ref().map_or(0, |c| c.uid), Some(g)),
    };
    Recovered {
        hwnd: window as isize,
        uid,
        guid,
        tip: record.tip.clone(),
        icon,
        callback: click.as_ref().map_or(0, |c| c.callback),
        version: click.as_ref().map_or(0, |c| c.version),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_are_asked_once_numbers_for_every_window_and_not_without_end() {
        let of = |id| Recorded { id, tip: String::new() };
        let (guid, uid) = (IconId::Guid([7; 16]), IconId::Uid(2));
        let records = [of(uid), of(guid), of(uid)];
        let asked: Vec<_> = questions(&[10, 11], &records).into_iter().map(|(w, r)| (w, r.id)).collect();
        assert_eq!(asked, [(0, guid), (10, uid), (11, uid)]);
        assert!(questions(&[], &records).is_empty());
        let many: Vec<u64> = (1..5000).collect();
        assert_eq!(questions(&many, &records).len(), MAX_QUESTIONS);
    }
}
