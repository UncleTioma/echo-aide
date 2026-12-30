//! Minimal reader for Windows shortcut files ([MS-SHLLINK]): target, arguments, icon.
//! Shortcuts that only carry an ID list (packaged apps, some system links) give no target.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LnkInfo {
    /// Local target path, or the one from the environment-variable block (not expanded).
    pub target: Option<String>,
    pub arguments: Option<String>,
    pub icon_location: Option<String>,
    pub working_dir: Option<String>,
}

fn u16_at(b: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize)
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn cstr(b: &[u8], o: usize, ansi: &dyn Fn(&[u8]) -> String) -> Option<String> {
    let tail = b.get(o..)?;
    let end = tail.iter().position(|&c| c == 0)?;
    Some(ansi(&tail[..end]))
}

fn wstr(b: &[u8], o: usize) -> Option<String> {
    let tail = b.get(o..)?;
    let units: Vec<u16> =
        tail.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&u| u != 0).collect();
    Some(String::from_utf16_lossy(&units))
}

/// Parse a `.lnk`; `None` when the bytes are not a shortcut.
pub fn parse_lnk(b: &[u8]) -> Option<LnkInfo> {
    parse_lnk_with(b, &latin1)
}

/// [`parse_lnk`] with a decoder for the ANSI strings (the machine's code page, supplied by the caller).
pub fn parse_lnk_with(b: &[u8], ansi: &dyn Fn(&[u8]) -> String) -> Option<LnkInfo> {
    if u32_at(b, 0)? != 0x4C {
        return None;
    }
    let flags = u32_at(b, 0x14)?;
    let unicode = flags & 0x80 != 0;
    let mut o = 0x4C;
    if flags & 1 != 0 {
        o += 2 + u16_at(b, o)?;
    }
    let mut info = LnkInfo::default();
    if flags & 2 != 0 {
        let size = u32_at(b, o)?;
        let hdr = u32_at(b, o + 4)?;
        let li_flags = u32_at(b, o + 8)?;
        if li_flags & 1 != 0 {
            let (base, suffix) = if hdr >= 0x24 {
                (wstr(b, o + u32_at(b, o + 0x1C)?), wstr(b, o + u32_at(b, o + 0x20)?))
            } else {
                (cstr(b, o + u32_at(b, o + 0x10)?, ansi), cstr(b, o + u32_at(b, o + 0x18)?, ansi))
            };
            if let Some(base) = base {
                info.target = Some(format!("{base}{}", suffix.unwrap_or_default()));
            }
        }
        o += size;
    }
    // StringData: name, relative path, working dir, arguments, icon location.
    let mut strings: [Option<String>; 5] = Default::default();
    for (i, slot) in strings.iter_mut().enumerate() {
        if flags & (4 << i) == 0 {
            continue;
        }
        let n = u16_at(b, o)?;
        o += 2;
        if unicode {
            let raw = b.get(o..o + n * 2)?;
            let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            *slot = Some(String::from_utf16_lossy(&units));
            o += n * 2;
        } else {
            let raw = b.get(o..o + n)?;
            *slot = Some(ansi(raw));
            o += n;
        }
    }
    info.working_dir = strings[2].clone().filter(|s| !s.is_empty());
    info.arguments = strings[3].clone().filter(|s| !s.is_empty());
    info.icon_location = strings[4].clone().filter(|s| !s.is_empty());
    // ExtraData: only the environment block (0xA0000001) matters, as a fallback target.
    while let (Some(size), Some(sig)) = (u32_at(b, o), u32_at(b, o + 4)) {
        if size < 8 {
            break;
        }
        if sig == 0xA000_0001 && size >= 0x314 {
            let t = wstr(b, o + 8 + 260).filter(|s| !s.is_empty()).or_else(|| cstr(b, o + 8, ansi));
            if info.target.is_none() {
                info.target = t.filter(|s| !s.is_empty());
            }
        }
        o += size;
    }
    Some(info)
}
