//! Pure jump list binary parsers and AppID hashing (ported from Go `jumplist_parse.go`).

use echo_core::app_menu::JumpListItem;
use std::collections::HashSet;

const APP_ID_CRC64_POLY: u64 = 0x92C6_4265_D321_39A4;
const CUSTOM_DEST_FOOTER: u32 = 0xBABF_FBAB;
const SHELL_LINK_HEADER_SIZE: usize = 0x4C;

const LINK_FLAG_HAS_ID_LIST: u32 = 0x0000_0001;
const LINK_FLAG_HAS_LINK_INFO: u32 = 0x0000_0002;
const LINK_FLAG_HAS_NAME: u32 = 0x0000_0004;
const LINK_FLAG_HAS_REL_PATH: u32 = 0x0000_0008;
const LINK_FLAG_HAS_WORK_DIR: u32 = 0x0000_0010;
const LINK_FLAG_HAS_ARGS: u32 = 0x0000_0020;
const LINK_FLAG_HAS_ICON_LOC: u32 = 0x0000_0040;
const LINK_FLAG_IS_UNICODE: u32 = 0x0000_0080;
const LINK_INFO_FLAG_LOCAL_PATH: u32 = 0x0000_0001;

const EXTRA_ENV_BLOCK_SIG: u32 = 0xA000_0001;
const EXTRA_PROP_STORE_BLOCK_SIG: u32 = 0xA000_0009;
const PROP_STORE_MAGIC: u32 = 0x5350_5331;
const VT_BOOL: u16 = 11;
const VT_LPWSTR: u16 = 31;

const CLSID_SHELL_LINK_BYTES: [u8; 16] =
    [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];
const FMTID_TITLE_BYTES: [u8; 16] =
    [0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9];
const FMTID_APP_USER_MODEL: [u8; 16] =
    [0x55, 0x28, 0x4C, 0x9F, 0x79, 0x9F, 0x39, 0x4B, 0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownFolderPrefix {
    pub guid: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedShellLink {
    pub item: JumpListItem,
    pub aumid: String,
    pub is_separator: bool,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomDestEntry {
    pub item: JumpListItem,
    pub is_separator: bool,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DestListEntry {
    pub stream_name: String,
    pub pinned: bool,
    pub last_mod: u64,
    pub path: String,
}

fn le_u16(b: &[u8], off: usize) -> Option<u16> {
    let slice = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn le_u32(b: &[u8], off: usize) -> Option<u32> {
    let slice = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn le_u64(b: &[u8], off: usize) -> Option<u64> {
    let slice = b.get(off..off + 8)?;
    Some(u64::from_le_bytes([slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7]]))
}

pub fn app_id_crc64_raw(id: &str) -> Option<u64> {
    let upper = id.trim().to_uppercase();
    if upper.is_empty() {
        return None;
    }
    let mut crc = 0xFFFF_FFFF_FFFF_FFFFu64;
    for code in upper.encode_utf16() {
        for b in code.to_le_bytes() {
            crc ^= u64::from(b);
            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ APP_ID_CRC64_POLY;
                } else {
                    crc >>= 1;
                }
            }
        }
    }
    Some(crc)
}

/// Computes the Windows Jump List CRC64 hash (16 lowercase hex digits) for an AppID or normalized path.
pub fn app_id_crc64(id: &str) -> String {
    app_id_crc64_raw(id).map_or_else(String::new, |crc| format!("{crc:016x}"))
}

/// Replaces the longest matching known-folder prefix of `exe_path` with its `{GUID}`.
pub fn normalize_app_id_path(exe_path: &str, folders: &[KnownFolderPrefix]) -> String {
    let p = exe_path.trim().replace('/', "\\");
    if p.is_empty() {
        return String::new();
    }
    let p_bytes = p.as_bytes();
    let mut best_len = 0usize;
    let mut best_guid = "";
    for f in folders {
        let fp = f.path.trim().replace('/', "\\");
        let fp = fp.trim_end_matches('\\');
        if fp.is_empty() || f.guid.is_empty() || fp.len() <= best_len {
            continue;
        }
        if p.len() >= fp.len()
            && p.get(..fp.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(fp))
            && (p.len() == fp.len() || p_bytes.get(fp.len()) == Some(&b'\\'))
        {
            best_len = fp.len();
            best_guid = f.guid.as_str();
        }
    }
    if best_guid.is_empty() {
        p
    } else {
        format!("{best_guid}{}", &p[best_len..])
    }
}

/// Produces candidate Jump List filename hashes (without extension) for `aumid` and `exe_path`.
pub fn candidate_app_id_hashes(aumid: &str, exe_path: &str, folders: &[KnownFolderPrefix]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |raw: &str| {
        if let Some(crc) = app_id_crc64_raw(raw) {
            let padded = format!("{crc:016x}");
            if seen.insert(padded.clone()) {
                out.push(padded);
            }
            let unpadded = format!("{crc:x}");
            if seen.insert(unpadded.clone()) {
                out.push(unpadded);
            }
        }
    };
    if !aumid.trim().is_empty() {
        add(aumid);
    }
    if !exe_path.trim().is_empty() {
        let norm = normalize_app_id_path(exe_path, folders);
        if !norm.is_empty() {
            add(&norm);
        }
        add(exe_path);
        for folder in folders {
            let single = normalize_app_id_path(exe_path, std::slice::from_ref(folder));
            if !single.is_empty() {
                add(&single);
            }
        }
    }
    out
}

pub(crate) fn decode_utf16le(b: &[u8]) -> String {
    let mut units = Vec::with_capacity(b.len() / 2);
    for &pair in b.as_chunks::<2>().0 {
        let v = u16::from_le_bytes(pair);
        if v == 0 {
            break;
        }
        units.push(v);
    }
    String::from_utf16_lossy(&units).trim().to_string()
}

fn decode_c_string(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

fn join_windows_path(base: &str, suffix: &str) -> String {
    if suffix.is_empty() {
        base.to_string()
    } else {
        format!("{}\\{}", base.trim_end_matches('\\'), suffix.trim_start_matches('\\'))
    }
}

fn file_name_part(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn parse_link_info_path(li: &[u8]) -> String {
    if li.len() < 0x1C {
        return String::new();
    }
    let Some(hdr_size) = le_u32(li, 4) else { return String::new() };
    let Some(flags) = le_u32(li, 8) else { return String::new() };
    if flags & LINK_INFO_FLAG_LOCAL_PATH == 0 {
        return String::new();
    }
    if hdr_size >= 0x24 && li.len() >= 0x24 {
        if let (Some(base_off), Some(suffix_off)) = (le_u32(li, 0x1C), le_u32(li, 0x20)) {
            let (bo, so) = (base_off as usize, suffix_off as usize);
            if bo > 0 && bo < li.len() {
                let base = decode_utf16le(&li[bo..]);
                let suffix = if so > 0 && so < li.len() { decode_utf16le(&li[so..]) } else { String::new() };
                if !base.is_empty() {
                    return join_windows_path(&base, &suffix);
                }
            }
        }
    }
    if let (Some(base_off), Some(suffix_off)) = (le_u32(li, 0x10), le_u32(li, 0x18)) {
        let (bo, so) = (base_off as usize, suffix_off as usize);
        if bo > 0 && bo < li.len() {
            let base = decode_c_string(&li[bo..]);
            let suffix = if so > 0 && so < li.len() { decode_c_string(&li[so..]) } else { String::new() };
            if !base.is_empty() {
                return join_windows_path(&base, &suffix);
            }
        }
    }
    String::new()
}

fn parse_property_store_values(block: &[u8]) -> (String, bool, String) {
    let mut title = String::new();
    let mut is_separator = false;
    let mut aumid = String::new();
    let mut pos = 0usize;
    while let Some(raw_size) = le_u32(block, pos) {
        let storage_size = raw_size as usize;
        if storage_size < 24 || pos.saturating_add(storage_size) > block.len() {
            break;
        }
        let st = &block[pos..pos + storage_size];
        pos += storage_size;
        if le_u32(st, 4) != Some(PROP_STORE_MAGIC) {
            continue;
        }
        let fmt_id = &st[8..24];
        let mut vp = 24usize;
        while let Some(raw_val_size) = le_u32(st, vp) {
            let val_size = raw_val_size as usize;
            if val_size < 13 || vp.saturating_add(val_size) > st.len() {
                break;
            }
            let pid = le_u32(st, vp + 4).unwrap_or(0);
            let vt = le_u16(st, vp + 9).unwrap_or(0);
            let val_data = &st[vp + 13..vp + val_size];
            if vt == VT_LPWSTR && val_data.len() >= 4 {
                let char_count = le_u32(val_data, 0).unwrap_or(0) as usize;
                let byte_len = char_count.saturating_mul(2);
                if char_count > 0 && 4usize.saturating_add(byte_len) <= val_data.len() {
                    let s = decode_utf16le(&val_data[4..4 + byte_len]);
                    if !s.is_empty() {
                        if fmt_id == FMTID_TITLE_BYTES && pid == 2 {
                            title = s;
                        } else if fmt_id == FMTID_APP_USER_MODEL && pid == 5 {
                            aumid = s;
                        }
                    }
                }
            }
            if fmt_id == FMTID_APP_USER_MODEL
                && pid == 6
                && vt == VT_BOOL
                && val_data.len() >= 2
                && le_u16(val_data, 0).unwrap_or(0) != 0
            {
                is_separator = true;
            }
            vp += val_size;
        }
    }
    (title, is_separator, aumid)
}

/// Parses one binary ShellLink (`.lnk`) structure, returning `(parsed, bytes_consumed)`.
pub fn parse_shell_link(data: &[u8]) -> Result<(ParsedShellLink, usize), &'static str> {
    if data.len() < SHELL_LINK_HEADER_SIZE {
        return Err("shell link header truncated");
    }
    if le_u32(data, 0) != Some(SHELL_LINK_HEADER_SIZE as u32) {
        return Err("invalid shell link header size");
    }
    if data[4..20] != CLSID_SHELL_LINK_BYTES {
        return Err("invalid shell link CLSID");
    }
    let flags = le_u32(data, 0x14).ok_or("missing flags")?;
    let icon_index = le_u32(data, 0x38).ok_or("missing icon index")? as i32;
    let mut pos = SHELL_LINK_HEADER_SIZE;

    if flags & LINK_FLAG_HAS_ID_LIST != 0 {
        let id_size = usize::from(le_u16(data, pos).ok_or("truncated IDList")?);
        pos = pos.checked_add(2 + id_size).ok_or("IDList overflow")?;
        if pos > data.len() {
            return Err("IDList out of bounds");
        }
    }

    let mut local_path = String::new();
    if flags & LINK_FLAG_HAS_LINK_INFO != 0 {
        let li_size = le_u32(data, pos).ok_or("truncated LinkInfo")? as usize;
        if li_size < 4 || pos.saturating_add(li_size) > data.len() {
            return Err("LinkInfo out of bounds");
        }
        local_path = parse_link_info_path(&data[pos..pos + li_size]);
        pos += li_size;
    }

    let is_unicode = flags & LINK_FLAG_IS_UNICODE != 0;
    let mut read_string_data = || -> Result<String, &'static str> {
        let chars = usize::from(le_u16(data, pos).ok_or("truncated StringData")?);
        pos += 2;
        let byte_len = if is_unicode { chars.saturating_mul(2) } else { chars };
        if pos.saturating_add(byte_len) > data.len() {
            return Err("StringData out of bounds");
        }
        let raw = &data[pos..pos + byte_len];
        pos += byte_len;
        Ok(if is_unicode { decode_utf16le(raw) } else { String::from_utf8_lossy(raw).trim().to_string() })
    };

    let mut name_str = String::new();
    let mut rel_path = String::new();
    let mut work_dir = String::new();
    let mut args = String::new();
    let mut icon_path = String::new();
    for (flag, dst) in [
        (LINK_FLAG_HAS_NAME, &mut name_str),
        (LINK_FLAG_HAS_REL_PATH, &mut rel_path),
        (LINK_FLAG_HAS_WORK_DIR, &mut work_dir),
        (LINK_FLAG_HAS_ARGS, &mut args),
        (LINK_FLAG_HAS_ICON_LOC, &mut icon_path),
    ] {
        if flags & flag != 0 {
            *dst = read_string_data()?;
        }
    }

    let mut env_target = String::new();
    let mut title = String::new();
    let mut aumid = String::new();
    let mut is_separator = false;
    loop {
        let block_size = le_u32(data, pos).ok_or("truncated ExtraData")? as usize;
        if block_size < 4 {
            pos += 4;
            break;
        }
        if pos.saturating_add(block_size) > data.len() {
            return Err("ExtraData out of bounds");
        }
        if block_size >= 8 {
            let sig = le_u32(data, pos + 4).unwrap_or(0);
            let payload = &data[pos + 8..pos + block_size];
            match sig {
                EXTRA_ENV_BLOCK_SIG => {
                    if payload.len() >= 780 {
                        let s = decode_utf16le(&payload[260..780]);
                        if !s.is_empty() {
                            env_target = s;
                        }
                    }
                    if env_target.is_empty() && payload.len() >= 260 {
                        env_target = decode_c_string(&payload[..260]);
                    }
                }
                EXTRA_PROP_STORE_BLOCK_SIG => {
                    let (t, sep, id) = parse_property_store_values(payload);
                    if !id.is_empty() {
                        aumid = id;
                    }
                    if !t.is_empty() {
                        title = t;
                    }
                    if sep {
                        is_separator = true;
                    }
                }
                _ => {}
            }
        }
        pos += block_size;
    }

    let target = if !local_path.is_empty() {
        local_path
    } else if !env_target.is_empty() {
        env_target
    } else {
        rel_path
    };
    let label = if !title.is_empty() {
        title
    } else if !name_str.is_empty() {
        name_str
    } else if !target.is_empty() {
        file_name_part(&target).to_string()
    } else {
        String::new()
    };

    Ok((
        ParsedShellLink {
            item: JumpListItem { label, target, args, work_dir, icon_path, icon_index, category: String::new() },
            aumid,
            is_separator,
            raw: data[..pos].to_vec(),
        },
        pos,
    ))
}

/// Parses a `.customDestinations-ms` binary file into category-tagged items.
pub fn parse_custom_destinations(data: &[u8]) -> Vec<CustomDestEntry> {
    let mut out = Vec::new();
    if data.len() < 12 {
        return out;
    }
    let category_count = le_u32(data, 4).unwrap_or(0).min(64);
    let mut pos = 12usize;

    for _ in 0..category_count {
        let Some(cat_type) = le_u32(data, pos) else { break };
        pos += 4;
        match cat_type {
            0 => {
                let Some(chars) = le_u16(data, pos) else { break };
                pos += 2;
                let byte_len = usize::from(chars).saturating_mul(2);
                if pos.saturating_add(byte_len) > data.len() {
                    break;
                }
                let title = decode_utf16le(&data[pos..pos + byte_len]);
                pos += byte_len;
                let Some(count) = le_u32(data, pos) else { break };
                pos += 4;
                pos = read_custom_items(data, pos, count, &title, &mut out);
            }
            1 => {
                if pos + 4 > data.len() {
                    break;
                }
                pos += 4;
            }
            2 => {
                let Some(count) = le_u32(data, pos) else { break };
                pos += 4;
                pos = read_custom_items(data, pos, count, "Tasks", &mut out);
            }
            _ => break,
        }
        if le_u32(data, pos) == Some(CUSTOM_DEST_FOOTER) {
            pos += 4;
        }
    }
    out
}

fn read_custom_items(data: &[u8], mut pos: usize, count: u32, category: &str, out: &mut Vec<CustomDestEntry>) -> usize {
    for _ in 0..count.min(256) {
        if pos + 16 <= data.len() && data[pos..pos + 16] == CLSID_SHELL_LINK_BYTES {
            pos += 16;
        }
        match parse_shell_link(&data[pos..]) {
            Ok((mut parsed, consumed)) => {
                pos += consumed;
                if !parsed.is_separator {
                    parsed.item.category = category.to_string();
                    out.push(CustomDestEntry { item: parsed.item, is_separator: false, raw: parsed.raw });
                }
            }
            Err(_) => {
                if let Some(footer) = find_footer(&data[pos..]) {
                    return pos + footer;
                }
                return data.len();
            }
        }
    }
    pos
}

fn find_footer(slice: &[u8]) -> Option<usize> {
    let magic = CUSTOM_DEST_FOOTER.to_le_bytes();
    slice.windows(4).position(|w| w == magic)
}

/// Parses the `DestList` stream of an `.automaticDestinations-ms` compound file.
pub fn parse_dest_list(data: &[u8]) -> Result<Vec<DestListEntry>, &'static str> {
    if data.len() < 32 {
        return Err("DestList header truncated");
    }
    let version = le_u32(data, 0).ok_or("missing version")?;
    let total_entries = le_u32(data, 4).ok_or("missing entry count")?.min(1024);
    let fixed_prefix = if version >= 3 { 128usize } else { 112usize };
    let mut pos = 32usize;
    let mut entries = Vec::with_capacity(total_entries as usize);

    for _ in 0..total_entries {
        if pos.saturating_add(fixed_prefix + 2) > data.len() {
            break;
        }
        let entry_id = le_u64(data, pos + 88).ok_or("missing entry id")?;
        let last_mod = le_u64(data, pos + 100).unwrap_or(0);
        let pin_status = le_u32(data, pos + 108).unwrap_or(u32::MAX);
        let path_chars = usize::from(le_u16(data, pos + fixed_prefix).ok_or("missing path length")?);
        let str_start = pos + fixed_prefix + 2;
        let str_bytes = path_chars.saturating_mul(2);
        if str_start.saturating_add(str_bytes) > data.len() {
            break;
        }
        let path = decode_utf16le(&data[str_start..str_start + str_bytes]);
        pos = str_start + str_bytes;
        if version >= 3 && pos + 4 <= data.len() {
            pos += 4;
        }
        entries.push(DestListEntry {
            stream_name: format!("{entry_id:x}"),
            pinned: pin_status != u32::MAX,
            last_mod,
            path,
        });
    }

    entries.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.last_mod.cmp(&a.last_mod)));
    Ok(entries)
}

/// Deduplicates jump list items case-insensitively by `(target, args)`, preserving order up to `max_items`.
pub fn deduplicate_jump_list(items: Vec<JumpListItem>, max_items: usize) -> Vec<JumpListItem> {
    if max_items == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len().min(max_items));
    for item in items {
        if item.target.trim().is_empty() || item.label.trim().is_empty() {
            continue;
        }
        let key = (item.target.to_lowercase(), item.args.clone());
        if seen.insert(key) {
            out.push(item);
            if out.len() >= max_items {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16z_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn utf16_counted(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().collect();
        let mut out = Vec::with_capacity(2 + units.len() * 2);
        out.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    fn prop_storage(fmtid: &[u8; 16], pid: u32, vt: u16, data: &[u8]) -> Vec<u8> {
        let val_size = (13 + data.len()) as u32;
        let storage_size = (24 + val_size as usize + 4) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(&storage_size.to_le_bytes());
        out.extend_from_slice(&PROP_STORE_MAGIC.to_le_bytes());
        out.extend_from_slice(fmtid);
        out.extend_from_slice(&val_size.to_le_bytes());
        out.extend_from_slice(&pid.to_le_bytes());
        out.push(0);
        out.extend_from_slice(&vt.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(&0u32.to_le_bytes()); // end of values
        out
    }

    fn prop_lpwstr(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
        let mut out = Vec::with_capacity(4 + units.len() * 2);
        out.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[derive(Default)]
    struct TestShellLink<'a> {
        rel_path: &'a str,
        work_dir: &'a str,
        args: &'a str,
        icon: &'a str,
        icon_idx: i32,
        title: &'a str,
        aumid: &'a str,
        separator: bool,
    }

    fn build_shell_link(spec: TestShellLink<'_>) -> Vec<u8> {
        let mut flags = LINK_FLAG_IS_UNICODE;
        if !spec.rel_path.is_empty() {
            flags |= LINK_FLAG_HAS_REL_PATH;
        }
        if !spec.work_dir.is_empty() {
            flags |= LINK_FLAG_HAS_WORK_DIR;
        }
        if !spec.args.is_empty() {
            flags |= LINK_FLAG_HAS_ARGS;
        }
        if !spec.icon.is_empty() {
            flags |= LINK_FLAG_HAS_ICON_LOC;
        }

        let mut hdr = vec![0u8; SHELL_LINK_HEADER_SIZE];
        hdr[0..4].copy_from_slice(&(SHELL_LINK_HEADER_SIZE as u32).to_le_bytes());
        hdr[4..20].copy_from_slice(&CLSID_SHELL_LINK_BYTES);
        hdr[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
        hdr[0x38..0x3C].copy_from_slice(&(spec.icon_idx as u32).to_le_bytes());

        let mut out = hdr;
        for s in [spec.rel_path, spec.work_dir, spec.args, spec.icon] {
            if !s.is_empty() {
                out.extend(utf16_counted(s));
            }
        }

        let mut prop_payload = Vec::new();
        if !spec.title.is_empty() {
            prop_payload.extend(prop_storage(&FMTID_TITLE_BYTES, 2, VT_LPWSTR, &prop_lpwstr(spec.title)));
        }
        if !spec.aumid.is_empty() {
            prop_payload.extend(prop_storage(&FMTID_APP_USER_MODEL, 5, VT_LPWSTR, &prop_lpwstr(spec.aumid)));
        }
        if spec.separator {
            prop_payload.extend(prop_storage(&FMTID_APP_USER_MODEL, 6, VT_BOOL, &1u16.to_le_bytes()));
        }
        if !prop_payload.is_empty() {
            prop_payload.extend_from_slice(&0u32.to_le_bytes());
            let block_size = (8 + prop_payload.len()) as u32;
            out.extend_from_slice(&block_size.to_le_bytes());
            out.extend_from_slice(&EXTRA_PROP_STORE_BLOCK_SIG.to_le_bytes());
            out.extend(prop_payload);
        }
        out.extend_from_slice(&0u32.to_le_bytes()); // terminal ExtraData block
        out
    }

    #[test]
    fn crc64_is_case_insensitive_and_stable() {
        assert_eq!(app_id_crc64(""), "");
        assert_eq!(app_id_crc64("   "), "");
        let a = app_id_crc64(r"C:\Windows\System32\notepad.exe");
        let b = app_id_crc64(r"c:\windows\system32\NOTEPAD.EXE");
        assert_eq!(a.len(), 16);
        assert_eq!(a, b);
    }

    #[test]
    fn normalize_path_uses_longest_boundary_match() {
        let folders = [
            KnownFolderPrefix { guid: "{F38BF404-1D43-42F2-9305-67DE0B28FC23}".into(), path: r"C:\Windows".into() },
            KnownFolderPrefix {
                guid: "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}".into(),
                path: r"C:\Windows\System32".into(),
            },
            KnownFolderPrefix { guid: "{BAD}".into(), path: r"C:\Win".into() },
        ];
        assert_eq!(
            normalize_app_id_path(r"c:/windows/system32/notepad.exe", &folders),
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"
        );
        assert_eq!(normalize_app_id_path(r"C:\Windows2\foo.exe", &folders), r"C:\Windows2\foo.exe");
    }

    #[test]
    fn candidate_hashes_deduplicate() {
        let folders = [KnownFolderPrefix {
            guid: "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}".into(),
            path: r"C:\Windows\System32".into(),
        }];
        let h = candidate_app_id_hashes("App.Id", r"C:\Windows\System32\cmd.exe", &folders);
        assert!(h.contains(&app_id_crc64("App.Id")));
        assert!(h.contains(&app_id_crc64(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe")));
        assert!(h.contains(&app_id_crc64(r"C:\Windows\System32\cmd.exe")));
        let unique: HashSet<&String> = h.iter().collect();
        assert_eq!(unique.len(), h.len());
    }

    #[test]
    fn shell_link_parses_unicode_properties_and_separator() {
        let link = build_shell_link(TestShellLink {
            rel_path: r"C:\Apps\browser.exe",
            work_dir: r"C:\Apps",
            args: "--incognito",
            icon: r"C:\Apps\browser.exe",
            icon_idx: -2,
            title: "New Private Window",
            aumid: "Browser.App",
            separator: false,
        });
        let (parsed, consumed) = parse_shell_link(&link).unwrap();
        assert_eq!(consumed, link.len());
        assert!(!parsed.is_separator);
        assert_eq!(parsed.aumid, "Browser.App");
        assert_eq!(parsed.item.label, "New Private Window");
        assert_eq!(parsed.item.target, r"C:\Apps\browser.exe");
        assert_eq!(parsed.item.args, "--incognito");
        assert_eq!(parsed.item.work_dir, r"C:\Apps");
        assert_eq!(parsed.item.icon_index, -2);

        let sep = build_shell_link(TestShellLink { separator: true, ..Default::default() });
        let (parsed_sep, _) = parse_shell_link(&sep).unwrap();
        assert!(parsed_sep.is_separator);
    }

    #[test]
    fn shell_link_rejects_corrupt_data_safely() {
        assert!(parse_shell_link(&[]).is_err());
        assert!(parse_shell_link(&[0u8; 80]).is_err());
        let mut bad_clsid = vec![0u8; 80];
        bad_clsid[0] = 0x4C;
        assert!(parse_shell_link(&bad_clsid).is_err());
    }

    #[test]
    fn custom_destinations_parses_tasks_and_custom_categories_and_skips_separators() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&2u32.to_le_bytes()); // version
        buf.extend_from_slice(&3u32.to_le_bytes()); // 3 categories
        buf.extend_from_slice(&0u32.to_le_bytes()); // reserved

        // Category 1: Tasks (type 2), 2 items (1 task + 1 separator)
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
        buf.extend(build_shell_link(TestShellLink {
            rel_path: r"C:\a.exe",
            args: "--new",
            title: "New window",
            ..Default::default()
        }));
        buf.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
        buf.extend(build_shell_link(TestShellLink { separator: true, ..Default::default() }));
        buf.extend_from_slice(&CUSTOM_DEST_FOOTER.to_le_bytes());

        // Category 2: Known category (type 1)
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&CUSTOM_DEST_FOOTER.to_le_bytes());

        // Category 3: Custom category (type 0)
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend(utf16_counted("Workspaces"));
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
        buf.extend(build_shell_link(TestShellLink {
            rel_path: r"C:\ws.code-workspace",
            title: "Echo",
            ..Default::default()
        }));
        buf.extend_from_slice(&CUSTOM_DEST_FOOTER.to_le_bytes());

        let entries = parse_custom_destinations(&buf);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].item.category, "Tasks");
        assert_eq!(entries[0].item.label, "New window");
        assert_eq!(entries[0].item.args, "--new");
        assert_eq!(entries[1].item.category, "Workspaces");
        assert_eq!(entries[1].item.label, "Echo");
    }

    #[test]
    fn dest_list_sorts_pinned_first_then_most_recent() {
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&3u32.to_le_bytes()); // v3
        buf[4..8].copy_from_slice(&3u32.to_le_bytes()); // 3 entries

        let push_entry = |out: &mut Vec<u8>, id: u64, last_mod: u64, pin_status: u32, path: &str| {
            let mut e = vec![0u8; 128];
            e[88..96].copy_from_slice(&id.to_le_bytes());
            e[100..108].copy_from_slice(&last_mod.to_le_bytes());
            e[108..112].copy_from_slice(&pin_status.to_le_bytes());
            out.extend(e);
            out.extend(utf16_counted(path));
            out.extend_from_slice(&0u32.to_le_bytes());
        };
        push_entry(&mut buf, 1, 100, u32::MAX, r"C:\old.txt");
        push_entry(&mut buf, 10, 50, 0, r"C:\pinned.txt");
        push_entry(&mut buf, 2, 200, u32::MAX, r"C:\newer.txt");

        let parsed = parse_dest_list(&buf).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!((&parsed[0].stream_name[..], parsed[0].pinned), ("a", true));
        assert_eq!((&parsed[1].stream_name[..], parsed[1].pinned), ("2", false));
        assert_eq!((&parsed[2].stream_name[..], parsed[2].pinned), ("1", false));
        assert_eq!(decode_utf16le(&utf16z_bytes("ok")), "ok");
    }

    #[test]
    fn deduplicate_ignores_case_and_respects_limit() {
        let mk = |l: &str, t: &str, a: &str| JumpListItem {
            label: l.into(),
            target: t.into(),
            args: a.into(),
            ..Default::default()
        };
        let out = deduplicate_jump_list(
            vec![
                mk("One", r"C:\A.exe", "--x"),
                mk("Dup", r"c:\a.exe", "--x"),
                mk("Two", r"C:\A.exe", "--y"),
                mk("Three", r"C:\B.exe", ""),
            ],
            2,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].label, "One");
        assert_eq!(out[1].label, "Two");
    }
}
