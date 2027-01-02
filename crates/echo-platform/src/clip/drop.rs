//! Drops onto the pill, the shelf widget and the popup. The memory formats are copied during the
//! drop, everything slow happens on another thread where the source allows it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use echo_core::clip::{is_temporary, safe_file_name, FileRef, MAX_COPIED_BYTES, MAX_IMAGE_PIXELS};
use windows::core::{implement, Interface, Ref, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, POINTL, S_OK};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows::Win32::System::Com::Marshal::CoMarshalInterThreadInterfaceInStream;
use windows::Win32::System::Com::StructuredStorage::{CoGetInterfaceAndReleaseStream, IStorage, StgCreateDocfile};
use windows::Win32::System::Com::{
    IDataObject, IStream, FORMATETC, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE, TYMED_HGLOBAL, TYMED_ISTORAGE,
    TYMED_ISTREAM,
};
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{IDataObjectAsyncCapability, FD_ATTRIBUTES, FILEDESCRIPTORW};

use super::drag::memory_format;
use super::formats::{registered, Format, Source};
use super::service::Dropped;
use crate::screen::clipboard::{parse_dropfiles, read_hglobal_bytes};
use crate::windows::{from_wide, wide};

/// Without a helping hand from the source the UI thread waits for the copy, so it is a small one.
const MAX_WHILE_WAITING: u64 = 20 * 1024 * 1024;
const FORMATS: [Format; 7] =
    [Format::Own, Format::Files, Format::Text, Format::Html, Format::Rtf, Format::Png, Format::Dib];

/// What the window hears. Coordinates are screen pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Over {
    /// The answer says whether there is a place to drop at this point.
    At {
        x: i32,
        y: i32,
    },
    Leave,
    /// `own`: entries of our own popup came back; nothing was put on the shelf for them.
    Dropped {
        x: i32,
        y: i32,
        own: bool,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PinDrop {
    Enter(Vec<PathBuf>),
    At { x: i32, y: i32 },
    Leave,
    Drop { x: i32, y: i32, files: Vec<PathBuf> },
}

pub type OnPin = Box<dyn Fn(PinDrop) -> bool>;
/// Formats copied out of a drag, readable after it ended.
struct Copy(HashMap<u16, Vec<u8>>);

impl Source for Copy {
    fn has(&self, format: Format) -> bool {
        self.0.contains_key(&format.id())
    }
    fn bytes(&self, format: Format, max: usize) -> Option<Vec<u8>> {
        self.0.get(&format.id()).filter(|b| b.len() <= max).cloned()
    }
}

fn offers(data: &IDataObject, id: u16) -> bool {
    // SAFETY: only asks whether the format is offered.
    unsafe { data.QueryGetData(&memory_format(id)) == S_OK }
}

fn memory(data: &IDataObject, format: &FORMATETC) -> Option<Vec<u8>> {
    // SAFETY: the medium is global memory by its tag, read and released once.
    unsafe {
        let mut medium = data.GetData(format).ok()?;
        let handle = (medium.tymed == TYMED_HGLOBAL.0 as u32).then_some(medium.u.hGlobal);
        let bytes = handle
            .filter(|h| GlobalSize(*h) <= MAX_IMAGE_PIXELS as usize * 4 + 1024)
            .and_then(|h| read_hglobal_bytes(h, 0).ok());
        ReleaseStgMedium(&mut medium);
        bytes
    }
}

fn descriptor_id() -> u16 {
    static ID: OnceLock<u16> = OnceLock::new();
    *ID.get_or_init(|| registered("FileGroupDescriptorW"))
}

fn contents_id() -> u16 {
    static ID: OnceLock<u16> = OnceLock::new();
    *ID.get_or_init(|| registered("FileContents"))
}

/// Names out of a FILEGROUPDESCRIPTORW, with a flag for folders.
fn descriptors(raw: &[u8]) -> Vec<(String, bool)> {
    const SIZE: usize = size_of::<FILEDESCRIPTORW>();
    let Some((count, rest)) = raw.split_first_chunk::<4>() else { return Vec::new() };
    let count = u32::from_le_bytes(*count) as usize;
    rest.as_chunks::<SIZE>()
        .0
        .iter()
        .take(count)
        .map(|chunk| {
            // SAFETY: plain data of exactly this size; the bytes need not be aligned.
            let d: FILEDESCRIPTORW = unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast()) };
            let name = d.cFileName;
            let (flags, attributes) = (d.dwFlags, d.dwFileAttributes);
            let dir = flags & FD_ATTRIBUTES.0 as u32 != 0 && attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            (from_wide(&name), dir)
        })
        .collect()
}

/// Where a file named by another program goes inside `root`, keeping its folders.
fn place(root: &Path, name: &str) -> PathBuf {
    let parts = name.split(['\\', '/']).filter(|p| !p.is_empty()).map(safe_file_name);
    parts.fold(root.to_path_buf(), |at, part| at.join(part))
}

fn save_stream(stream: &IStream, to: &Path, left: &mut u64) -> bool {
    let Ok(mut file) = File::create(to) else { return false };
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: the buffer is valid for its length.
        let r = unsafe { stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)) };
        if r.is_err() || u64::from(read) > *left {
            return false;
        }
        if read == 0 {
            return true;
        }
        *left -= u64::from(read);
        if file.write_all(&buffer[..read as usize]).is_err() {
            return false;
        }
    }
}

fn save_contents(data: &IDataObject, index: usize, to: &Path, left: &mut u64) -> bool {
    let format = FORMATETC {
        lindex: index as i32,
        tymed: (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0) as u32,
        ..memory_format(contents_id())
    };
    // SAFETY: the union is read by its tag; the medium is released once.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else { return false };
        let done = match medium.tymed {
            t if t == TYMED_ISTREAM.0 as u32 => {
                (*medium.u.pstm).as_ref().is_some_and(|stream| save_stream(stream, to, left))
            }
            t if t == TYMED_HGLOBAL.0 as u32 => {
                let size = GlobalSize(medium.u.hGlobal) as u64;
                size <= *left
                    && read_hglobal_bytes(medium.u.hGlobal, 0).is_ok_and(|bytes| {
                        *left -= size;
                        fs::write(to, bytes).is_ok()
                    })
            }
            // A mail dragged out of Outlook.
            t if t == TYMED_ISTORAGE.0 as u32 => (*medium.u.pstg).as_ref().is_some_and(|s: &IStorage| {
                let path = wide(&to.to_string_lossy());
                let mode = STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
                StgCreateDocfile(PCWSTR(path.as_ptr()), mode, None).and_then(|out| s.CopyTo(None, None, &out)).is_ok()
            }),
            _ => false,
        };
        ReleaseStgMedium(&mut medium);
        done
    }
}

/// Writes files that exist only in the drag into `root`. All of them or none.
fn save_virtual(data: &IDataObject, names: &[(String, bool)], root: &Path, limit: u64) -> Option<Vec<FileRef>> {
    let mut left = limit;
    let mut top: Vec<FileRef> = Vec::new();
    for (i, (name, dir)) in names.iter().enumerate() {
        let to = place(root, name);
        let parent = if *dir { Some(to.as_path()) } else { to.parent() };
        let made = parent.is_some_and(|p| fs::create_dir_all(p).is_ok());
        if !made || !*dir && !save_contents(data, i, &to, &mut left) {
            let _ = fs::remove_dir_all(root);
            return None;
        }
        // A folder comes with everything in it listed behind it: only the outermost is an item.
        let Some(first) = to.strip_prefix(root).ok().and_then(|p| p.components().next()) else { continue };
        let path = root.join(first).to_string_lossy().into_owned();
        if !top.iter().any(|f| f.path == path) {
            let dir = Path::new(&path).is_dir();
            top.push(FileRef { path, dir, owned: true });
        }
    }
    (!top.is_empty()).then_some(top)
}

/// A second name for the same data is made at once; only another disk needs a real copy.
fn link_tree(from: &Path, to: &Path, left: &mut u64) -> bool {
    if from.is_dir() {
        let Ok(items) = fs::read_dir(from) else { return false };
        return fs::create_dir_all(to).is_ok()
            && items.flatten().all(|item| link_tree(&item.path(), &to.join(item.file_name()), left));
    }
    if fs::hard_link(from, to).is_ok() {
        return true;
    }
    match fs::metadata(from) {
        Ok(m) if m.len() <= *left => {
            *left -= m.len();
            fs::copy(from, to).is_ok()
        }
        _ => false,
    }
}

/// Dropped paths; what lies in the temp folder will be deleted by its program soon, so it is
/// taken over into `root`.
fn adopt(paths: Vec<String>, temp: &Path, root: &Path) -> Option<Vec<FileRef>> {
    let mut left = MAX_WHILE_WAITING;
    let mut out = Vec::new();
    for path in paths {
        let from = Path::new(&path);
        let dir = from.is_dir();
        if !is_temporary(from, temp) {
            out.push(FileRef { path, dir, owned: false });
            continue;
        }
        let to = root.join(safe_file_name(&from.file_name()?.to_string_lossy()));
        if fs::create_dir_all(root).is_err() || !link_tree(from, &to, &mut left) {
            let _ = fs::remove_dir_all(root);
            return None;
        }
        out.push(FileRef { path: to.to_string_lossy().into(), dir, owned: true });
    }
    Some(out)
}

/// A folder of its own for each drop.
fn new_folder(root: &Path) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    root.join(format!("{}-{}", super::listen::now_ms(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

/// A web address comes with a made-up shortcut file beside it: the address is what is meant.
fn only_a_shortcut(names: &[(String, bool)], has_text: bool) -> bool {
    has_text && matches!(names, [(name, false)] if name.to_lowercase().ends_with(".url"))
}

fn take(data: &IDataObject, dropped: &Dropped) {
    let source = String::new();
    if let Some(raw) =
        offers(data, Format::Files.id()).then(|| memory(data, &memory_format(Format::Files.id()))).flatten()
    {
        let paths = parse_dropfiles(&raw).unwrap_or_default();
        if !paths.is_empty() {
            return match adopt(paths, &std::env::temp_dir(), &new_folder(&dropped.files_dir)) {
                Some(files) => dropped.put(Box::new(Copy(HashMap::new())), files, source),
                None => dropped.failed(),
            };
        }
    }
    let names = memory(data, &memory_format(descriptor_id())).map(|raw| descriptors(&raw)).unwrap_or_default();
    if !names.is_empty() && !only_a_shortcut(&names, offers(data, Format::Text.id())) {
        return take_virtual(data, names, dropped);
    }
    let formats = FORMATS.iter().filter(|f| offers(data, f.id()));
    let copy = formats.filter_map(|f| Some((f.id(), memory(data, &memory_format(f.id()))?))).collect();
    dropped.put(Box::new(Copy(copy)), Vec::new(), source);
}

fn take_virtual(data: &IDataObject, names: Vec<(String, bool)>, dropped: &Dropped) {
    let root = new_folder(&dropped.files_dir);
    let finish = |files: Option<Vec<FileRef>>, dropped: &Dropped| match files {
        Some(files) => dropped.put(Box::new(Copy(HashMap::new())), files, String::new()),
        None => dropped.failed(),
    };
    // SAFETY: the source agreed to be read after the drop; the interface travels to the other
    // thread in a stream, as COM wants, and EndOperation tells the source that we are done.
    unsafe {
        let later = data.cast::<IDataObjectAsyncCapability>().ok();
        let later = later.filter(|a| a.GetAsyncMode().is_ok_and(|on| on.as_bool()) && a.StartOperation(None).is_ok());
        let stream = later.as_ref().and_then(|_| CoMarshalInterThreadInterfaceInStream(&IDataObject::IID, data).ok());
        if let Some(stream) = stream {
            let raw = stream.into_raw() as usize;
            let (names, to, dropped) = (names.clone(), root.clone(), dropped.clone());
            let run = move || {
                let _ = OleInitialize(None);
                let stream = IStream::from_raw(raw as *mut _);
                // The call releases the stream itself.
                let stream = std::mem::ManuallyDrop::new(stream);
                let data: Result<IDataObject> = CoGetInterfaceAndReleaseStream(&*stream);
                let files = data.as_ref().ok().and_then(|d| save_virtual(d, &names, &to, MAX_COPIED_BYTES));
                if let Ok(a) = data.and_then(|d| d.cast::<IDataObjectAsyncCapability>()) {
                    let _ = a.EndOperation(S_OK, None, DROPEFFECT_COPY.0);
                }
                finish(files, &dropped);
            };
            if std::thread::Builder::new().name("echo-drop".into()).spawn(run).is_ok() {
                return;
            }
        }
        if let Some(a) = later {
            let _ = a.EndOperation(S_OK, None, DROPEFFECT_COPY.0);
        }
    }
    finish(save_virtual(data, &names, &root, MAX_WHILE_WAITING), dropped);
}

/// Whether the drag holds something for the shelf. What came out of the shelf does not go back.
fn wanted(data: &IDataObject) -> (bool, bool) {
    let own = offers(data, Format::Own.id()).then(|| memory(data, &memory_format(Format::Own.id()))).flatten();
    if let Some(from) = own {
        return (from.first() == Some(&b'h'), true);
    }
    let known = [Format::Files, Format::Text, Format::Png, Format::Dib].iter().any(|f| offers(data, f.id()));
    (known || offers(data, descriptor_id()), false)
}

fn is_pinnable_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk"))
}

fn pinnable_files(data: &IDataObject) -> Vec<PathBuf> {
    if offers(data, Format::Own.id()) || !offers(data, Format::Files.id()) {
        return Vec::new();
    }
    let Some(raw) = memory(data, &memory_format(Format::Files.id())) else {
        return Vec::new();
    };
    let paths = parse_dropfiles(&raw).unwrap_or_default();
    if paths.is_empty() {
        return Vec::new();
    }
    let out: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if out.iter().all(|p| is_pinnable_file(p)) {
        out
    } else {
        Vec::new()
    }
}

type OnOver = Box<dyn Fn(Over) -> bool>;

struct PinState {
    on_pin: Option<OnPin>,
    files: RefCell<Vec<PathBuf>>,
    here: Cell<bool>,
}

impl PinState {
    fn has_files(&self) -> bool {
        !self.files.borrow().is_empty()
    }

    fn enter(&self, files: Vec<PathBuf>) {
        if !files.is_empty() {
            if let Some(on_pin) = &self.on_pin {
                on_pin(PinDrop::Enter(files.clone()));
            }
        }
        *self.files.borrow_mut() = files;
    }

    fn over(&self, x: i32, y: i32) -> bool {
        let pin = self.has_files() && self.on_pin.as_ref().is_some_and(|f| f(PinDrop::At { x, y }));
        self.here.set(pin);
        pin
    }

    fn leave(&self) {
        let had_pins = self.has_files();
        self.files.borrow_mut().clear();
        self.here.set(false);
        if had_pins {
            if let Some(on_pin) = &self.on_pin {
                on_pin(PinDrop::Leave);
            }
        }
    }

    fn finish_drop(&self, takes: bool, x: i32, y: i32) -> bool {
        let files = std::mem::take(&mut *self.files.borrow_mut());
        let here = self.here.replace(false);
        if takes && here {
            if let Some(on_pin) = &self.on_pin {
                on_pin(PinDrop::Drop { x, y, files });
            }
            return true;
        }
        if !files.is_empty() {
            if let Some(on_pin) = &self.on_pin {
                on_pin(PinDrop::Leave);
            }
        }
        false
    }
}

#[implement(IDropTarget)]
struct Target {
    on: OnOver,
    dropped: Dropped,
    wanted: Cell<bool>,
    own: Cell<bool>,
    pins: PinState,
}

impl Target_Impl {
    fn over(&self, point: &POINTL, effect: *mut DROPEFFECT) {
        let pin = self.pins.over(point.x, point.y);
        let here = if pin {
            if self.wanted.get() {
                (self.on)(Over::Leave);
            }
            true
        } else {
            self.wanted.get() && (self.on)(Over::At { x: point.x, y: point.y })
        };
        if effect.is_null() {
            return;
        }
        // SAFETY: OLE passes a valid in/out effect pointer; it holds what the source allows.
        unsafe {
            *effect = match *effect {
                allowed if here && allowed.0 & DROPEFFECT_COPY.0 != 0 => DROPEFFECT_COPY,
                allowed if here && allowed.0 & DROPEFFECT_LINK.0 != 0 => DROPEFFECT_LINK,
                _ => DROPEFFECT_NONE,
            }
        };
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let (wanted, own) = data.as_ref().map_or((false, false), wanted);
        let pins = if self.pins.on_pin.is_some() && !own {
            data.as_ref().map(pinnable_files).unwrap_or_default()
        } else {
            Vec::new()
        };
        self.wanted.set(wanted);
        self.own.set(own);
        self.pins.enter(pins);
        self.over(point, effect);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, point: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.over(point, effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.pins.leave();
        if self.wanted.replace(false) {
            (self.on)(Over::Leave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.over(point, effect);
        // SAFETY: as in `over`, which has just written it.
        let takes = !effect.is_null() && unsafe { *effect } != DROPEFFECT_NONE;
        self.wanted.set(false);
        (self.on)(Over::Leave);
        if !self.pins.finish_drop(takes, point.x, point.y) && takes {
            if let Some(data) = data.as_ref().filter(|_| !self.own.get()) {
                take(data, &self.dropped);
            }
            (self.on)(Over::Dropped { x: point.x, y: point.y, own: self.own.get() });
        }
        Ok(())
    }
}

/// Unregisters when dropped; drop it before destroying the window, on the same thread.
pub struct ShelfTarget(HWND);

/// Lets `hwnd` of this (STA) thread take drops for the shelf.
pub fn register(hwnd: HWND, dropped: Dropped, on: OnOver) -> Result<ShelfTarget> {
    register_target(hwnd, dropped, on, None)
}

/// Lets `hwnd` of this (STA) thread take shelf drops and `.exe`/`.lnk` app-pin drops.
pub fn register_bar(hwnd: HWND, dropped: Dropped, on: OnOver, on_pin: OnPin) -> Result<ShelfTarget> {
    register_target(hwnd, dropped, on, Some(on_pin))
}

fn register_target(hwnd: HWND, dropped: Dropped, on: OnOver, on_pin: Option<OnPin>) -> Result<ShelfTarget> {
    // SAFETY: OLE on the UI thread (idempotent for an STA) and our own window.
    unsafe {
        OleInitialize(None)?;
        let target: IDropTarget = Target {
            on,
            dropped,
            wanted: Default::default(),
            own: Default::default(),
            pins: PinState { on_pin, files: Default::default(), here: Default::default() },
        }
        .into();
        RegisterDragDrop(hwnd, &target)?;
    }
    Ok(ShelfTarget(hwnd))
}

impl Drop for ShelfTarget {
    fn drop(&mut self) {
        // SAFETY: matches the registration above.
        let _ = unsafe { RevokeDragDrop(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::drag::data_object;
    use crate::clip::formats::Payload;
    use crate::clip::store::tests::temp;

    fn descriptor(files: &[(&str, bool)]) -> Vec<u8> {
        let mut out = (files.len() as u32).to_le_bytes().to_vec();
        for (name, dir) in files {
            let mut d = FILEDESCRIPTORW::default();
            let mut buffer = [0u16; 260];
            for (to, from) in buffer.iter_mut().zip(name.encode_utf16()) {
                *to = from;
            }
            d.cFileName = buffer;
            if *dir {
                d.dwFlags = FD_ATTRIBUTES.0 as u32;
                d.dwFileAttributes = FILE_ATTRIBUTE_DIRECTORY.0;
            }
            // SAFETY: plain data viewed as bytes.
            out.extend_from_slice(unsafe {
                std::slice::from_raw_parts((&raw const d).cast::<u8>(), size_of::<FILEDESCRIPTORW>())
            });
        }
        out
    }

    #[test]
    fn a_drag_of_ours_reads_back_like_one_of_others() {
        crate::windows::ensure_com();
        let payload = Payload { text: Some("привіт".into()), from: b'h', ..Default::default() };
        let data = data_object(&payload.formats()).unwrap();
        assert_eq!(wanted(&data), (true, true));
        assert_eq!(memory(&data, &memory_format(Format::Own.id())).unwrap()[0], b'h');
        let shelf = data_object(&Payload { from: b's', ..payload }.formats()).unwrap();
        assert_eq!(wanted(&shelf), (false, true));
        let text = data_object(&[(Format::Text.id(), vec![65, 0, 0, 0])]).unwrap();
        assert_eq!(wanted(&text), (true, false));
        assert_eq!(wanted(&data_object(&[]).unwrap()), (false, false));
    }

    #[test]
    fn files_that_exist_only_in_the_drag_are_written_out() {
        crate::windows::ensure_com();
        let raw = descriptor(&[(r"..\..\лист.txt", false)]);
        let names = descriptors(&raw);
        assert_eq!(names, [(r"..\..\лист.txt".to_string(), false)]);
        let data = data_object(&[(descriptor_id(), raw), (contents_id(), b"hello".to_vec())]).unwrap();
        assert_eq!(wanted(&data), (true, false));
        let root = temp("virtual");
        // The shell's object keeps contents under index -1 only, which is enough to try the rest.
        let format = memory_format(contents_id());
        assert_eq!(&memory(&data, &format).unwrap()[..5], b"hello");
        assert!(place(&root, &names[0].0).starts_with(&root));
        assert_eq!(place(&root, r"mail\a.txt"), root.join("mail").join("a.txt"));
        assert!(!place(&root, r"..\..\x").to_string_lossy().contains(".."));
        assert!(descriptors(&[3, 0, 0, 0, 1]).is_empty() && descriptors(&[]).is_empty());
    }

    #[test]
    fn a_stream_is_cut_off_at_the_limit() {
        crate::windows::ensure_com();
        let root = temp("stream");
        fs::create_dir_all(&root).unwrap();
        // SAFETY: a memory stream over a copy of the bytes.
        let stream = || unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(&[7u8; 1000])) }.unwrap();
        let mut left = 1000;
        assert!(save_stream(&stream(), &root.join("a"), &mut left));
        assert_eq!((left, fs::read(root.join("a")).unwrap().len()), (0, 1000));
        assert!(!save_stream(&stream(), &root.join("b"), &mut 999));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn temporary_files_are_taken_over_and_others_only_named() {
        let (temp_dir, root, home) = (temp("t-temp"), temp("t-root"), temp("t-home"));
        for d in [&temp_dir, &home] {
            fs::create_dir_all(d.join("folder")).unwrap();
            fs::write(d.join("folder").join("a.txt"), "a").unwrap();
        }
        let name = |p: PathBuf| p.to_string_lossy().into_owned();
        let files = adopt(vec![name(temp_dir.join("folder")), name(home.join("folder"))], &temp_dir, &root).unwrap();
        assert_eq!(files.iter().map(|f| (f.dir, f.owned)).collect::<Vec<_>>(), [(true, true), (true, false)]);
        // Its program cleans up; our copy stays.
        fs::remove_dir_all(&temp_dir).unwrap();
        assert_eq!(fs::read_to_string(root.join("folder").join("a.txt")).unwrap(), "a");
        assert!(adopt(vec![name(temp_dir.join("gone.txt"))], &temp_dir, &root).is_none());
        for d in [&root, &home] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_dragged_address_is_not_a_file() {
        let one = |n: &str| vec![(n.to_string(), false)];
        assert!(only_a_shortcut(&one("Echo.URL"), true));
        assert!(!only_a_shortcut(&one("Echo.url"), false) && !only_a_shortcut(&one("photo.png"), true));
    }

    #[test]
    fn pinnable_files_accepts_only_exe_and_lnk_files() {
        crate::windows::ensure_com();
        let root = temp("pinnable");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("app.exe");
        let lnk = root.join("app.lnk");
        let txt = root.join("note.txt");
        let dir = root.join("dir.exe");
        fs::write(&exe, b"").unwrap();
        fs::write(&lnk, b"").unwrap();
        fs::write(&txt, b"").unwrap();
        fs::create_dir_all(&dir).unwrap();

        let dropfiles = |paths: &[&Path]| {
            let mut raw = vec![0u8; 20];
            raw[0..4].copy_from_slice(&20u32.to_le_bytes());
            raw[16..20].copy_from_slice(&1u32.to_le_bytes());
            for p in paths {
                for u in p.to_string_lossy().encode_utf16().chain([0]) {
                    raw.extend_from_slice(&u.to_le_bytes());
                }
            }
            raw.extend_from_slice(&0u16.to_le_bytes());
            data_object(&[(Format::Files.id(), raw)]).unwrap()
        };

        assert_eq!(pinnable_files(&dropfiles(&[&exe, &lnk])), vec![exe.clone(), lnk.clone()]);
        assert!(pinnable_files(&dropfiles(&[&txt])).is_empty());
        assert!(pinnable_files(&dropfiles(&[&exe, &txt])).is_empty());
        assert!(pinnable_files(&dropfiles(&[&dir])).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pin_drop_lifecycle_reports_enter_at_leave_and_drop() {
        use std::rc::Rc;
        let events: Rc<RefCell<Vec<PinDrop>>> = Default::default();
        let log = events.clone();
        let accept = Rc::new(Cell::new(true));
        let allow = accept.clone();
        let state = PinState {
            on_pin: Some(Box::new(move |ev| {
                log.borrow_mut().push(ev);
                allow.get()
            })),
            files: Default::default(),
            here: Default::default(),
        };
        let files = vec![PathBuf::from(r"C:\app.exe")];
        state.enter(files.clone());
        assert!(state.over(120, 1000));
        state.leave();
        state.enter(files.clone());
        assert!(state.over(120, 1000));
        assert!(state.finish_drop(true, 120, 1000));
        state.enter(files.clone());
        accept.set(false);
        assert!(!state.over(120, 1000));
        assert!(!state.finish_drop(false, 120, 1000));

        assert_eq!(
            &*events.borrow(),
            &[
                PinDrop::Enter(files.clone()),
                PinDrop::At { x: 120, y: 1000 },
                PinDrop::Leave,
                PinDrop::Enter(files.clone()),
                PinDrop::At { x: 120, y: 1000 },
                PinDrop::Drop { x: 120, y: 1000, files: files.clone() },
                PinDrop::Enter(files),
                PinDrop::At { x: 120, y: 1000 },
                PinDrop::Leave,
            ]
        );
    }
}
