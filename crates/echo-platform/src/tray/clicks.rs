//! What a click on an icon has to send, kept between runs. A program tells its callback message
//! only when it adds the icon; one that Explorer had to tell us of never does.

use std::path::{Path, PathBuf};

/// Messages of a window class or program. Registered ones (0xC000 and up) get other numbers in
/// the next Windows session, smaller ones belong to the system.
const LASTING: std::ops::Range<u32> = 0x0400..0xC000;
const MAX_ICONS: usize = 200;
const MAX_BYTES: u64 = 128 * 1024;

/// How a program names its icon: by a number within its window, or by a guid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconId {
    Uid(u32),
    Guid([u8; 16]),
}

pub(crate) fn hex16(bytes: &[u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(*bytes))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Click {
    /// Lower case.
    pub exe: String,
    pub id: IconId,
    pub callback: u32,
    pub version: u32,
    pub uid: u32,
    /// Of the icon's window, only with a guid: Explorer does not say which window such an icon has.
    pub class: String,
}

impl Click {
    fn line(&self) -> String {
        let id = match self.id {
            IconId::Uid(_) => "-".to_string(),
            IconId::Guid(g) => hex16(&g),
        };
        format!("{id}\t{}\t{}\t{}\t{}\t{}\n", self.uid, self.callback, self.version, self.class, self.exe)
    }

    fn parse(line: &str) -> Option<Click> {
        let mut parts = line.split('\t');
        let id = parts.next()?;
        let mut number = || parts.next()?.parse::<u32>().ok();
        let (uid, callback, version) = (number()?, number()?, number()?);
        let id = match id {
            "-" => IconId::Uid(uid),
            g if g.len() == 32 => IconId::Guid(u128::from_str_radix(g, 16).ok()?.to_be_bytes()),
            _ => return None,
        };
        let (class, exe) = (parts.next()?.to_string(), parts.next()?.to_string());
        let click = Click { exe, id, callback, version, uid, class };
        (click.lasts() && parts.next().is_none()).then_some(click)
    }

    fn lasts(&self) -> bool {
        LASTING.contains(&self.callback) && !self.exe.is_empty() && !self.exe.contains(char::is_control)
    }

    fn same_icon(&self, other: &Click) -> bool {
        self.id == other.id && self.exe == other.exe
    }
}

#[derive(Default)]
pub(crate) struct ClickMemory {
    file: Option<PathBuf>,
    /// The newest last.
    clicks: Vec<Click>,
}

impl ClickMemory {
    /// A missing or broken file is an empty one.
    pub fn load(file: Option<PathBuf>) -> ClickMemory {
        let text = file
            .as_deref()
            .filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() <= MAX_BYTES))
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        let mut memory = ClickMemory { file, clicks: Vec::new() };
        memory.note(text.lines().filter_map(Click::parse).collect());
        memory
    }

    pub fn find(&self, exe: &str, id: IconId) -> Option<&Click> {
        let exe = exe.to_lowercase();
        self.clicks.iter().find(|c| c.id == id && c.exe == exe)
    }

    /// `seen`: the icons that are there now. True when there is something new to write.
    pub fn note(&mut self, seen: Vec<Click>) -> bool {
        let mut changed = false;
        for click in seen.iter().filter(|c| c.lasts()) {
            let known = self.clicks.iter().position(|c| c.same_icon(click));
            // Two running copies of a program may differ: what is known stays while one has it.
            if known.is_some_and(|at| seen.contains(&self.clicks[at])) {
                continue;
            }
            if let Some(at) = known {
                self.clicks.remove(at);
            }
            self.clicks.push(click.clone());
            changed = true;
        }
        let extra = self.clicks.len().saturating_sub(MAX_ICONS);
        self.clicks.drain(..extra);
        changed
    }

    /// Where to and what to write.
    pub fn contents(&self) -> Option<(PathBuf, String)> {
        Some((self.file.clone()?, self.clicks.iter().map(Click::line).collect()))
    }
}

/// Whole or not at all: Echo may be closed at any moment.
pub(crate) fn write(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = file.with_extension("tmp");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(exe: &str, id: IconId, callback: u32) -> Click {
        let uid = if let IconId::Uid(u) = id { u } else { 3 };
        let class = if let IconId::Uid(_) = id { "" } else { "Tray Window" };
        Click { exe: exe.into(), id, callback, version: 4, uid, class: class.into() }
    }

    #[test]
    fn clicks_are_kept_between_runs_and_broken_files_ignored() {
        let dir = std::env::temp_dir().join(format!("echo-clicks-{}", std::process::id()));
        let file = dir.join("sub").join("clicks.txt");
        let mut memory = ClickMemory::load(Some(file.clone()));
        let (a, b) =
            (click(r"c:\ю\a.exe", IconId::Uid(0), 0x8001), click(r"c:\b.exe", IconId::Guid([0xAB; 16]), 0x400));
        assert!(memory.note(vec![a.clone(), b.clone()]));
        assert!(!memory.note(vec![a.clone(), b.clone()]), "nothing new");
        let (to, text) = memory.contents().unwrap();
        write(&to, &text).unwrap();
        let again = ClickMemory::load(Some(file.clone()));
        assert_eq!(again.find(r"C:\Ю\A.exe", IconId::Uid(0)), Some(&a));
        assert_eq!(again.find(r"c:\b.exe", IconId::Guid([0xAB; 16])), Some(&b));
        assert_eq!(again.find(r"c:\b.exe", IconId::Uid(3)), None);
        // One bad line does not take the others with it; a file that is no text is no file.
        std::fs::write(&file, format!("junk\n-\t1\t99999999999\t0\t\tx\n-\t1\t49152\t0\t\tx\n{}", a.line())).unwrap();
        assert_eq!(ClickMemory::load(Some(file.clone())).clicks, [a]);
        std::fs::write(&file, [0xFF, 0xFE, 0, 0xD8]).unwrap();
        assert!(ClickMemory::load(Some(file.clone())).clicks.is_empty());
        std::fs::write(&file, vec![b'\n'; MAX_BYTES as usize + 1]).unwrap();
        assert!(ClickMemory::load(Some(file)).clicks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_lasting_callbacks_are_kept_and_not_too_many() {
        let mut memory = ClickMemory::default();
        for callback in [0, 0x3FF, 0xC000, 0xC123, 0x1_0000] {
            assert!(!memory.note(vec![click("a", IconId::Uid(1), callback)]), "{callback:#x}");
        }
        assert!(memory.note(vec![click("a", IconId::Uid(1), 0xBFFF)]));
        assert!(memory.note(vec![click("a", IconId::Uid(1), 0x400)]));
        assert_eq!(memory.clicks.len(), 1);
        // Two copies of a program that use different messages do not make it write for ever.
        let both = || vec![click("a", IconId::Uid(1), 0x500), click("a", IconId::Uid(1), 0x400)];
        assert!(!memory.note(both()) && !memory.note(both()));
        memory.note((0..MAX_ICONS as u32).map(|i| click("b", IconId::Uid(i), 0x400)).collect());
        assert_eq!(memory.clicks.len(), MAX_ICONS);
        assert!(memory.find("a", IconId::Uid(1)).is_none(), "the oldest goes first");
    }
}
