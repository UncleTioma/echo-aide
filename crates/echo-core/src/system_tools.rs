//! Windows' own tools (consoles, Control Panel items, Settings pages, shell folders), findable by
//! their English or Ukrainian name, a synonym or the command people type. Every one only opens.

mod table;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{LazyLock, OnceLock};

use crate::resolve::{phonetic_words, Parsed};
pub use table::TABLE;

/// What the shell is asked to open. Files are named relative to their Windows folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// An executable in System32.
    Sys(&'static str),
    SysArgs(&'static str, &'static str),
    /// A console in System32, opened by its file type (which also offers "runas").
    Msc(&'static str),
    /// `control.exe <file.cpl>`; the file is in System32.
    Cpl(&'static str),
    /// `control.exe /name <canonical name>`.
    Panel(&'static str),
    /// An executable in the Windows folder.
    Win(&'static str),
    /// An app execution alias in `%LOCALAPPDATA%\Microsoft\WindowsApps`.
    Alias(&'static str),
    Uri(&'static str),
    /// A shell folder, opened by Explorer.
    Shell(&'static str),
    /// A folder path with environment variables.
    Folder(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Tool {
    pub id: &'static str,
    pub en: &'static str,
    pub uk: &'static str,
    /// The raw command people type.
    pub cmd: &'static str,
    pub run: Run,
    /// Segoe Fluent glyph, where the file has no icon of its own.
    pub glyph: char,
    /// `|`-separated, both languages.
    pub synonyms: &'static str,
    /// Extra System32 files that must exist (edition gates).
    pub needs: &'static [&'static str],
    /// An installed app of the same name replaces this entry instead of the other way round.
    pub app_first: bool,
}

/// A ready launch: nothing is passed through a command shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub target: String,
    pub args: String,
    pub admin: bool,
}

fn var(name: &str, fallback: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| fallback.into())
}

fn windows_dir() -> String {
    var("SystemRoot", r"C:\Windows")
}

fn system32(file: &str) -> String {
    format!(r"{}\System32\{file}", windows_dir())
}

fn alias_path(file: &str) -> String {
    format!(r"{}\Microsoft\WindowsApps\{file}", var("LOCALAPPDATA", ""))
}

impl Tool {
    pub fn name(&self, uk: bool) -> &'static str {
        if uk {
            self.uk
        } else {
            self.en
        }
    }

    /// The dim second line: the command, or which of the two settings places it is.
    pub fn detail(&self) -> String {
        match self.run {
            Run::Uri(u) if u.starts_with("ms-settings:") => crate::i18n::tr("Settings").into(),
            Run::Panel(_) => crate::i18n::tr("Control Panel").into(),
            _ if self.cmd.starts_with("shell:::") => crate::i18n::tr("Windows folder").into(),
            _ => self.cmd.into(),
        }
    }

    /// The file behind the tool, for "Show in Explorer", "Copy path" and its icon.
    pub fn file(&self) -> Option<PathBuf> {
        Some(match self.run {
            Run::Sys(f) | Run::SysArgs(f, _) | Run::Msc(f) => system32(f).into(),
            Run::Cpl(f) => system32(f.split(',').next().unwrap_or(f)).into(),
            Run::Win(f) => format!(r"{}\{f}", windows_dir()).into(),
            Run::Alias(f) => alias_path(f).into(),
            Run::Panel(_) | Run::Uri(_) | Run::Shell(_) | Run::Folder(_) => return None,
        })
    }

    /// The exe or cpl whose own icon stands for the tool. Consoles have none the icon service
    /// can read, and a host (`rundll32`) would show the host's.
    pub fn icon_file(&self) -> Option<PathBuf> {
        match self.run {
            Run::Sys("control.exe") | Run::Sys(_) | Run::Win(_) | Run::Cpl(_) => self.file(),
            Run::SysArgs("rundll32.exe", _) => None,
            Run::SysArgs(..) => self.file(),
            _ => None,
        }
    }

    /// `admin` is dropped for pages and folders, which cannot be elevated.
    pub fn launch(&self, admin: bool) -> Launch {
        let file = || self.file().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let (target, args, elevates) = match self.run {
            Run::Sys(_) | Run::Msc(_) | Run::Win(_) | Run::Alias(_) => (file(), String::new(), true),
            Run::SysArgs(_, a) => (file(), a.to_string(), true),
            Run::Cpl(f) => (system32("control.exe"), f.to_string(), true),
            Run::Panel(n) => (system32("control.exe"), format!("/name {n}"), true),
            Run::Uri(u) => (u.to_string(), String::new(), false),
            Run::Shell(s) => (format!(r"{}\explorer.exe", windows_dir()), s.to_string(), false),
            Run::Folder(f) => (f.replace("%TEMP%", &var("TEMP", r"C:\Windows\Temp")), String::new(), false),
        };
        Launch { target, args, admin: admin && elevates }
    }

    fn required_files(&self) -> Vec<String> {
        let mut out: Vec<String> = self.needs.iter().map(|f| system32(f)).collect();
        out.extend(self.file().map(|p| p.to_string_lossy().into_owned()));
        if matches!(self.run, Run::Cpl(_) | Run::Panel(_)) {
            out.push(system32("control.exe"));
        }
        out
    }

    /// The command without its extension: `devmgmt`, `ncpa`.
    pub(crate) fn stem(&self) -> &'static str {
        [".msc", ".cpl", ".exe"].iter().find_map(|e| self.cmd.strip_suffix(e)).unwrap_or(self.cmd)
    }
}

/// Indices into [`TABLE`] of the tools whose files `exists` finds.
pub fn present(exists: &dyn Fn(&str) -> bool) -> Vec<usize> {
    TABLE.iter().enumerate().filter(|(_, t)| t.required_files().iter().all(|f| exists(f))).map(|(i, _)| i).collect()
}

/// The tools of this PC, checked once on first use.
pub fn available() -> &'static [usize] {
    static HERE: OnceLock<Vec<usize>> = OnceLock::new();
    // `symlink_metadata`: an app execution alias cannot be followed, only seen.
    HERE.get_or_init(|| present(&|f| std::fs::symlink_metadata(f).is_ok()))
}

pub fn by_id(id: &str) -> Option<&'static Tool> {
    TABLE.iter().find(|t| t.id == id)
}

/// The `/open_app` name the resolver gives a tool, so no installed app can be mistaken for it.
pub fn slug(tool: &Tool) -> String {
    format!("wintool-{}", tool.id)
}

struct Phrase {
    text: String,
    words: Vec<String>,
    sounds: Vec<String>,
}

fn words(s: &str) -> Vec<String> {
    crate::resolve::parse(s).words
}

static PHRASES: LazyLock<Vec<Vec<Phrase>>> = LazyLock::new(|| {
    TABLE
        .iter()
        .map(|t| {
            [t.en, t.uk]
                .into_iter()
                .chain(t.synonyms.split('|'))
                .map(|s| {
                    // Not `parse`: it would strip "run" and other verbs from a name.
                    let words: Vec<String> = s
                        .to_lowercase()
                        .replace(['’', 'ʼ'], "'")
                        .split(|c: char| !c.is_alphanumeric() && c != '+')
                        .filter(|w| !w.is_empty())
                        .map(str::to_owned)
                        .collect();
                    Phrase { text: words.join(" "), sounds: phonetic_words(s), words }
                })
                .collect()
        })
        .collect()
});

/// The tool named exactly by `query`: its command, name or a synonym. For `/open` and the
/// model's "open app" call.
pub fn find(query: &str) -> Option<&'static Tool> {
    let raw = query.trim().to_lowercase();
    let norm = words(&raw).join(" ");
    if norm.is_empty() {
        return None;
    }
    let here = available().iter().map(|&i| (i, &TABLE[i]));
    let named = |t: &Tool| raw == t.cmd.to_lowercase() || raw == t.stem().to_lowercase() || raw == slug(t);
    here.clone()
        .find(|(_, t)| named(t))
        .or_else(|| here.clone().find(|(i, _)| PHRASES[*i].iter().any(|p| p.text == norm)))
        .map(|(_, t)| t)
}

/// Score of one query for one tool: 100 exact, 88 start, 86 all words, 83/82 sounds alike (82,
/// each word only begun, needs two words: one would match half the table).
fn score(i: usize, raw: &str, query: &[String], sounds: &[String]) -> i32 {
    let tool = &TABLE[i];
    let cmd = tool.cmd.to_lowercase();
    if raw == cmd || raw == tool.stem().to_lowercase() {
        return 100;
    }
    let text = query.join(" ");
    let chars = text.chars().count();
    if chars < 2 {
        return 0;
    }
    let mut best = if chars >= 3 && cmd.starts_with(raw) { 88 } else { 0 };
    let long = |w: &String| w.chars().count() >= 4;
    // Sounds drop vowels: within one alphabet the first letter must still agree, or "update"
    // is "appdata".
    let alike = |p: &Phrase| {
        let (a, b) = (text.chars().next(), p.text.chars().next());
        a == b || a.is_some_and(|c| c.is_ascii()) != b.is_some_and(|c| c.is_ascii())
    };
    for p in &PHRASES[i] {
        let s = if p.text == text {
            100
        } else if p.text.starts_with(&text) {
            88
        } else if chars >= 3 && query.iter().all(|q| p.words.iter().any(|w| w.starts_with(q.as_str()))) {
            86
        } else if chars >= 4 && !sounds.is_empty() && sounds == p.sounds.as_slice() && alike(p) {
            83
        } else if query.len() > 1
            && alike(p)
            && query.iter().all(long)
            && sounds.iter().all(|q| q.chars().count() >= 3 && p.sounds.iter().any(|w| w.starts_with(q.as_str())))
        {
            82
        } else {
            0
        };
        best = best.max(s);
    }
    best
}

/// `(table index, score)` of the tools matching a parsed query, best first and only a few.
pub(crate) fn matches(p: &Parsed, tools: &[usize]) -> Vec<(usize, i32)> {
    let mut forms = vec![(p.rest.trim().to_string(), p.words.clone())];
    // "run dialog" starts with a launch verb that is also part of the name.
    if p.verb == "open" && p.full_rest != p.rest {
        forms.push((p.full_rest.trim().to_string(), words(&p.full_rest)));
        let all: Vec<String> = p.full_rest.split_whitespace().map(str::to_owned).collect();
        forms.push((p.full_rest.trim().to_string(), all));
    }
    let forms: Vec<_> = forms
        .into_iter()
        .filter(|(_, w)| !w.is_empty())
        .map(|(raw, w)| {
            let sounds = phonetic_words(&w.join(" "));
            (raw, w, sounds)
        })
        .collect();
    let mut found: Vec<(usize, i32)> = tools
        .iter()
        .filter_map(|&i| {
            let s = forms.iter().map(|(raw, w, sounds)| score(i, raw, w, sounds)).max()?;
            (s > 0).then_some((i, s))
        })
        .collect();
    // Stable, so the table order decides among equals.
    found.sort_by_key(|&(_, s)| std::cmp::Reverse(s));
    let short = p.rest.chars().count() <= 2;
    found.truncate(if short { 3 } else { 6 });
    found
}
