//! Binary protocol parsing for `Shell_NotifyIcon` and `Shell_NotifyIconGetRect` (`WM_COPYDATA`)
//! across 32-bit and 64-bit `NOTIFYICONDATAW` layouts, plus click callback message encoding.

use super::clicks::IconId;

pub const TRAY_SIGNATURE: u32 = 0x3475_3423;

pub const COPYDATA_APPBAR: usize = 0;
/// An app bar message: `APPBARDATA` with 32-bit handles, then the message (4 bytes and 4 of
/// padding), a shared block with the same structure for the answer, and the process the block was
/// made for.
pub const APPBAR_DATA_SIZE: usize = 40;
pub const APPBAR_BLOCK: std::ops::Range<usize> = 48..56;
pub const APPBAR_OWNER: std::ops::Range<usize> = 56..60;
pub const COPYDATA_NOTIFY: usize = 1;
pub const COPYDATA_ICON_POS: usize = 3;

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETFOCUS: u32 = 3;
pub const NIM_SETVERSION: u32 = 4;

pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;
pub const NIF_STATE: u32 = 0x08;
pub const NIF_INFO: u32 = 0x10;
pub const NIF_GUID: u32 = 0x20;
pub const NIF_REALTIME: u32 = 0x40;
pub const NIF_SHOWTIP: u32 = 0x80;

pub const NIS_HIDDEN: u32 = 0x01;

pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const NIN_SELECT: u32 = 0x0400;

pub(crate) const NID32_V1_SIZE: u32 = 152;
pub(crate) const NID32_V2_SIZE: u32 = 936;
pub(crate) const NID32_V3_SIZE: u32 = 952;
pub(crate) const NID32_V4_SIZE: u32 = 956;

pub(crate) const NID64_V1_SIZE: u32 = 168;
pub(crate) const NID64_V2_SIZE: u32 = 952;
pub(crate) const NID64_V3_SIZE: u32 = 968;
pub(crate) const NID64_V4_SIZE: u32 = 976;

// `detect_layout` matches this value once and tells the two apart by the handle bytes.
const _: () = assert!(NID64_V2_SIZE == NID32_V3_SIZE);

const NID32_MIN_HEADER: usize = 24;
const NID64_MIN_HEADER: usize = 40;

const ICON_ID32_SIZE: u32 = 28;
const ICON_ID64_SIZE: u32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyOp {
    Add,
    Modify,
    Delete,
    SetFocus,
    SetVersion,
}

impl NotifyOp {
    pub fn from_raw(op: u32) -> Option<Self> {
        match op {
            NIM_ADD => Some(Self::Add),
            NIM_MODIFY => Some(Self::Modify),
            NIM_DELETE => Some(Self::Delete),
            NIM_SETFOCUS => Some(Self::SetFocus),
            NIM_SETVERSION => Some(Self::SetVersion),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NidLayout {
    Win32,
    Win64,
}

struct LayoutOffsets {
    min_header: usize,
    tip_offset: usize,
    state_offset: usize,
    state_mask_offset: usize,
    version_offset: usize,
    guid_offset: usize,
}

const OFFSETS_32: LayoutOffsets = LayoutOffsets {
    min_header: NID32_MIN_HEADER,
    tip_offset: 24,
    state_offset: 280,
    state_mask_offset: 284,
    version_offset: 800,
    guid_offset: 936,
};

const OFFSETS_64: LayoutOffsets = LayoutOffsets {
    min_header: NID64_MIN_HEADER,
    tip_offset: 40,
    state_offset: 296,
    state_mask_offset: 300,
    version_offset: 816,
    guid_offset: 952,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedNotify {
    pub op: NotifyOp,
    pub layout: NidLayout,
    pub hwnd: isize,
    pub uid: u32,
    pub flags: u32,
    pub callback: u32,
    pub hicon: isize,
    pub tip: Option<String>,
    pub hidden: Option<bool>,
    pub version: u32,
    pub guid: Option<[u8; 16]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconRectQuery {
    pub which: u32,
    pub owner_hwnd: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClick {
    Left,
    DoubleLeft,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickMessage {
    pub wparam: usize,
    pub lparam: isize,
}

fn u16_le(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_le(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn i32_le(b: &[u8], off: usize) -> Option<i32> {
    b.get(off..off + 4).map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn i64_le(b: &[u8], off: usize) -> Option<i64> {
    b.get(off..off + 8).map(|s| i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// Detects whether `nid` uses 32-bit or 64-bit `NOTIFYICONDATAW` alignment.
pub fn detect_layout(nid: &[u8]) -> Option<NidLayout> {
    if nid.len() < NID32_MIN_HEADER {
        return None;
    }
    let cb_size = u32_le(nid, 0)?;
    match cb_size {
        NID32_V1_SIZE | NID32_V2_SIZE | NID32_V4_SIZE => Some(NidLayout::Win32),
        NID64_V1_SIZE | NID64_V3_SIZE | NID64_V4_SIZE => (nid.len() >= NID64_MIN_HEADER).then_some(NidLayout::Win64),
        // 952 is both 32-bit V3 and 64-bit V2. In 64-bit, bytes 4..8 are alignment padding (0)
        // and bytes 8..16 hold hWnd; in 32-bit, bytes 4..8 hold hWnd.
        NID32_V3_SIZE => {
            if u32_le(nid, 4)? != 0 {
                Some(NidLayout::Win32)
            } else if nid.len() >= NID64_MIN_HEADER && u32_le(nid, 8)? != 0 {
                Some(NidLayout::Win64)
            } else {
                Some(NidLayout::Win32)
            }
        }
        _ => {
            if cb_size >= NID64_V3_SIZE && nid.len() >= NID64_MIN_HEADER && u32_le(nid, 4)? == 0 {
                Some(NidLayout::Win64)
            } else {
                Some(NidLayout::Win32)
            }
        }
    }
}

fn read_utf16_z(b: &[u8], off: usize, max_units: usize) -> Option<String> {
    let avail = b.len().checked_sub(off)?;
    let units_cap = (avail / 2).min(max_units);
    if units_cap == 0 {
        return None;
    }
    let mut units = Vec::with_capacity(units_cap);
    for i in 0..units_cap {
        let u = u16_le(b, off + i * 2)?;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    Some(String::from_utf16_lossy(&units))
}

/// Parses one `SHELLTRAYDATA` `WM_COPYDATA` (`dwData == 1`) payload.
pub fn parse_notify_data(blob: &[u8]) -> Option<ParsedNotify> {
    if blob.len() < 8 || u32_le(blob, 0)? != TRAY_SIGNATURE {
        return None;
    }
    let op = NotifyOp::from_raw(u32_le(blob, 4)?)?;
    let nid = &blob[8..];
    let layout = detect_layout(nid)?;
    let offsets = match layout {
        NidLayout::Win32 => &OFFSETS_32,
        NidLayout::Win64 => &OFFSETS_64,
    };
    if nid.len() < offsets.min_header {
        return None;
    }

    let cb_size = u32_le(nid, 0)?;
    let (hwnd, uid, flags, callback, hicon) = match layout {
        NidLayout::Win32 => {
            (i32_le(nid, 4)? as isize, u32_le(nid, 8)?, u32_le(nid, 12)?, u32_le(nid, 16)?, i32_le(nid, 20)? as isize)
        }
        NidLayout::Win64 => {
            (i64_le(nid, 8)? as isize, u32_le(nid, 16)?, u32_le(nid, 20)?, u32_le(nid, 24)?, i64_le(nid, 32)? as isize)
        }
    };

    let v1_size = match layout {
        NidLayout::Win32 => NID32_V1_SIZE,
        NidLayout::Win64 => NID64_V1_SIZE,
    };
    let max_tip_units = if cb_size == v1_size { 64 } else { 128 };
    let tip = if flags & NIF_TIP != 0 { read_utf16_z(nid, offsets.tip_offset, max_tip_units) } else { None };

    let hidden = if flags & NIF_STATE != 0 {
        match (u32_le(nid, offsets.state_offset), u32_le(nid, offsets.state_mask_offset)) {
            (Some(state), Some(mask)) if mask & NIS_HIDDEN != 0 => Some(state & NIS_HIDDEN != 0),
            _ => None,
        }
    } else {
        None
    };

    let version = if op == NotifyOp::SetVersion { u32_le(nid, offsets.version_offset).unwrap_or(0) } else { 0 };

    let guid = if flags & NIF_GUID != 0 {
        nid.get(offsets.guid_offset..offsets.guid_offset + 16).and_then(|s| s.try_into().ok())
    } else {
        None
    };

    Some(ParsedNotify { op, layout, hwnd, uid, flags, callback, hicon, tip, hidden, version, guid })
}

/// Parses one `Shell_NotifyIconGetRect` (`dwData == 3`) `WM_COPYDATA` payload.
pub fn parse_icon_rect_query(blob: &[u8]) -> Option<IconRectQuery> {
    if blob.len() < 24 || u32_le(blob, 0)? != TRAY_SIGNATURE {
        return None;
    }
    let which = u32_le(blob, 4)?;
    let cb_size = u32_le(blob, 8)?;
    let owner_hwnd = if cb_size == ICON_ID32_SIZE {
        i32_le(blob, 12)? as isize
    } else if cb_size == ICON_ID64_SIZE {
        i64_le(blob, 16)? as isize
    } else {
        i32_le(blob, 16)? as isize
    };
    Some(IconRectQuery { which, owner_hwnd })
}

/// The payload of a `Shell_NotifyIconGetRect` query for the corner of an icon.
pub(crate) fn icon_rect_query(hwnd: u32, id: IconId) -> [u8; 40] {
    let (uid, guid) = match id {
        IconId::Uid(uid) => (uid, [0; 16]),
        IconId::Guid(guid) => (0, guid),
    };
    let mut b = [0u8; 40];
    for (at, value) in [(0, TRAY_SIGNATURE), (4, 1), (8, 32), (16, hwnd), (20, uid)] {
        b[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    b[24..].copy_from_slice(&guid);
    b
}

/// Packs signed 16-bit `(x, y)` coordinates into a Win32 `WPARAM`/`LPARAM`.
pub fn pack_xy(x: i32, y: i32) -> usize {
    let lo = u32::from(x as i16 as u16);
    let hi = u32::from(y as i16 as u16);
    (lo | (hi << 16)) as usize
}

/// Builds the callback message payloads Explorer sends to a tray icon owner for a click.
pub fn build_click_messages(uid: u32, version: u32, x: i32, y: i32, click: TrayClick) -> Vec<ClickMessage> {
    let mut events = match click {
        TrayClick::Left => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        TrayClick::DoubleLeft => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        TrayClick::Right => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
        TrayClick::Middle => vec![WM_MBUTTONDOWN, WM_MBUTTONUP],
    };
    if version >= 3 {
        match click {
            TrayClick::Left | TrayClick::DoubleLeft => events.push(NIN_SELECT),
            TrayClick::Right => events.push(WM_CONTEXTMENU),
            TrayClick::Middle => {}
        }
    }
    events
        .into_iter()
        .map(|ev| {
            if version >= 4 {
                ClickMessage { wparam: pack_xy(x, y), lparam: ((ev & 0xFFFF) | ((uid & 0xFFFF) << 16)) as isize }
            } else {
                ClickMessage { wparam: uid as usize, lparam: ev as isize }
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::*;

    #[derive(Default)]
    pub struct BlobSpec<'a> {
        pub op: u32,
        pub cb_size: u32,
        pub hwnd: u64,
        pub uid: u32,
        pub flags: u32,
        pub callback: u32,
        pub hicon: u64,
        pub tip: &'a str,
        pub state: u32,
        pub mask: u32,
        pub version: u32,
        pub guid: Option<[u8; 16]>,
    }

    pub fn blob_32(s: &BlobSpec<'_>) -> Vec<u8> {
        let nid_len = (s.cb_size as usize).max(NID32_V4_SIZE as usize);
        let mut b = vec![0u8; 8 + nid_len];
        b[0..4].copy_from_slice(&TRAY_SIGNATURE.to_le_bytes());
        b[4..8].copy_from_slice(&s.op.to_le_bytes());
        let d = &mut b[8..];
        d[0..4].copy_from_slice(&s.cb_size.to_le_bytes());
        d[4..8].copy_from_slice(&(s.hwnd as u32).to_le_bytes());
        d[8..12].copy_from_slice(&s.uid.to_le_bytes());
        d[12..16].copy_from_slice(&s.flags.to_le_bytes());
        d[16..20].copy_from_slice(&s.callback.to_le_bytes());
        d[20..24].copy_from_slice(&(s.hicon as u32).to_le_bytes());
        let max_units = if s.cb_size == NID32_V1_SIZE { 63 } else { 127 };
        for (i, u) in s.tip.encode_utf16().take(max_units).enumerate() {
            d[24 + i * 2..24 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        if nid_len >= 288 {
            d[280..284].copy_from_slice(&s.state.to_le_bytes());
            d[284..288].copy_from_slice(&s.mask.to_le_bytes());
        }
        if nid_len >= 804 {
            d[800..804].copy_from_slice(&s.version.to_le_bytes());
        }
        if let Some(g) = s.guid {
            if nid_len >= 952 {
                d[936..952].copy_from_slice(&g);
            }
        }
        b.truncate(8 + s.cb_size as usize);
        b
    }

    pub fn blob_64(s: &BlobSpec<'_>) -> Vec<u8> {
        let nid_len = (s.cb_size as usize).max(NID64_V4_SIZE as usize);
        let mut b = vec![0u8; 8 + nid_len];
        b[0..4].copy_from_slice(&TRAY_SIGNATURE.to_le_bytes());
        b[4..8].copy_from_slice(&s.op.to_le_bytes());
        let d = &mut b[8..];
        d[0..4].copy_from_slice(&s.cb_size.to_le_bytes());
        d[8..16].copy_from_slice(&s.hwnd.to_le_bytes());
        d[16..20].copy_from_slice(&s.uid.to_le_bytes());
        d[20..24].copy_from_slice(&s.flags.to_le_bytes());
        d[24..28].copy_from_slice(&s.callback.to_le_bytes());
        d[32..40].copy_from_slice(&s.hicon.to_le_bytes());
        let max_units = if s.cb_size == NID64_V1_SIZE { 63 } else { 127 };
        for (i, u) in s.tip.encode_utf16().take(max_units).enumerate() {
            d[40 + i * 2..40 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        if nid_len >= 304 {
            d[296..300].copy_from_slice(&s.state.to_le_bytes());
            d[300..304].copy_from_slice(&s.mask.to_le_bytes());
        }
        if nid_len >= 820 {
            d[816..820].copy_from_slice(&s.version.to_le_bytes());
        }
        if let Some(g) = s.guid {
            if nid_len >= 968 {
                d[952..968].copy_from_slice(&g);
            }
        }
        b.truncate(8 + s.cb_size as usize);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::{blob_32, blob_64, BlobSpec};
    use super::*;

    #[test]
    fn parse_32_bit_layouts_v1_through_v4() {
        let v1 = blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V1_SIZE,
            hwnd: 0x1234,
            uid: 7,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x8001,
            hicon: 0x55,
            tip: "Steam",
            ..Default::default()
        });
        let p1 = parse_notify_data(&v1).unwrap();
        assert_eq!(p1.layout, NidLayout::Win32);
        assert_eq!(p1.op, NotifyOp::Add);
        assert_eq!(p1.hwnd, 0x1234);
        assert_eq!(p1.uid, 7);
        assert_eq!(p1.callback, 0x8001);
        assert_eq!(p1.hicon, 0x55);
        assert_eq!(p1.tip.as_deref(), Some("Steam"));
        assert_eq!(p1.hidden, None);
        assert_eq!(p1.guid, None);

        let v2 = blob_32(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V2_SIZE,
            hwnd: 0x1234,
            uid: 7,
            flags: NIF_STATE,
            state: NIS_HIDDEN,
            mask: NIS_HIDDEN,
            ..Default::default()
        });
        let p2 = parse_notify_data(&v2).unwrap();
        assert_eq!(p2.layout, NidLayout::Win32);
        assert_eq!(p2.hidden, Some(true));

        let guid = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let v3 = blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V3_SIZE,
            hwnd: 0x1234,
            uid: 7,
            flags: NIF_GUID | NIF_ICON,
            callback: 0x8001,
            hicon: 0x66,
            guid: Some(guid),
            ..Default::default()
        });
        let p3 = parse_notify_data(&v3).unwrap();
        assert_eq!(p3.layout, NidLayout::Win32);
        assert_eq!(p3.guid, Some(guid));

        let v4 = blob_32(&BlobSpec {
            op: NIM_SETVERSION,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x1234,
            uid: 7,
            version: 4,
            ..Default::default()
        });
        let p4 = parse_notify_data(&v4).unwrap();
        assert_eq!(p4.layout, NidLayout::Win32);
        assert_eq!(p4.op, NotifyOp::SetVersion);
        assert_eq!(p4.version, 4);
    }

    #[test]
    fn parse_64_bit_layouts_v1_through_v4() {
        let v1 = blob_64(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID64_V1_SIZE,
            hwnd: 0x1234_5678,
            uid: 9,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x8002,
            hicon: 0x77,
            tip: "Discord",
            ..Default::default()
        });
        let p1 = parse_notify_data(&v1).unwrap();
        assert_eq!(p1.layout, NidLayout::Win64);
        assert_eq!(p1.hwnd, 0x1234_5678);
        assert_eq!(p1.uid, 9);
        assert_eq!(p1.callback, 0x8002);
        assert_eq!(p1.hicon, 0x77);
        assert_eq!(p1.tip.as_deref(), Some("Discord"));

        let v2 = blob_64(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID64_V2_SIZE,
            hwnd: 0x2222,
            uid: 3,
            flags: NIF_TIP | NIF_STATE,
            tip: "Tip64",
            state: NIS_HIDDEN,
            mask: NIS_HIDDEN,
            ..Default::default()
        });
        let p2 = parse_notify_data(&v2).unwrap();
        assert_eq!(p2.layout, NidLayout::Win64);
        assert_eq!(p2.hwnd, 0x2222);
        assert_eq!(p2.tip.as_deref(), Some("Tip64"));
        assert_eq!(p2.hidden, Some(true));

        let guid = [0xAA; 16];
        let v3 = blob_64(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID64_V3_SIZE,
            hwnd: 0x3333,
            uid: 4,
            flags: NIF_GUID | NIF_MESSAGE,
            callback: 0x401,
            guid: Some(guid),
            ..Default::default()
        });
        let p3 = parse_notify_data(&v3).unwrap();
        assert_eq!(p3.layout, NidLayout::Win64);
        assert_eq!(p3.guid, Some(guid));

        let v4 = blob_64(&BlobSpec {
            op: NIM_SETVERSION,
            cb_size: NID64_V4_SIZE,
            hwnd: 0x4444,
            uid: 5,
            version: 4,
            ..Default::default()
        });
        let p4 = parse_notify_data(&v4).unwrap();
        assert_eq!(p4.layout, NidLayout::Win64);
        assert_eq!(p4.version, 4);
    }

    #[test]
    fn sign_extends_32_bit_handles_and_rejects_bad_blobs() {
        let b = blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x8000_0001,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON,
            callback: 0x401,
            hicon: 0x8000_0002,
            ..Default::default()
        });
        let p = parse_notify_data(&b).unwrap();
        assert_eq!(p.hwnd, 0x8000_0001u32 as i32 as isize);
        assert_eq!(p.hicon, 0x8000_0002u32 as i32 as isize);

        assert_eq!(parse_notify_data(&[1, 2, 3]), None);
        let truncated = [&b[..20], &[0u8]].concat();
        assert_eq!(parse_notify_data(&truncated), None);

        let mut bad_sig = b.clone();
        bad_sig[0] = 0;
        assert_eq!(parse_notify_data(&bad_sig), None);

        let mut bad_op = b;
        bad_op[4] = 99;
        assert_eq!(parse_notify_data(&bad_op), None);
    }

    #[test]
    fn parse_icon_rect_query_32_and_64() {
        let mut q64 = vec![0u8; 48];
        q64[0..4].copy_from_slice(&TRAY_SIGNATURE.to_le_bytes());
        q64[4..8].copy_from_slice(&1u32.to_le_bytes());
        q64[8..12].copy_from_slice(&ICON_ID64_SIZE.to_le_bytes());
        q64[16..24].copy_from_slice(&0x1234u64.to_le_bytes());
        assert_eq!(parse_icon_rect_query(&q64), Some(IconRectQuery { which: 1, owner_hwnd: 0x1234 }));

        let mut q32 = vec![0u8; 36];
        q32[0..4].copy_from_slice(&TRAY_SIGNATURE.to_le_bytes());
        q32[4..8].copy_from_slice(&2u32.to_le_bytes());
        q32[8..12].copy_from_slice(&ICON_ID32_SIZE.to_le_bytes());
        q32[12..16].copy_from_slice(&0x5678u32.to_le_bytes());
        assert_eq!(parse_icon_rect_query(&q32), Some(IconRectQuery { which: 2, owner_hwnd: 0x5678 }));

        assert_eq!(parse_icon_rect_query(&q64[..12]), None);
    }

    #[test]
    fn pack_xy_keeps_negative_coordinates() {
        let v = pack_xy(-10, 300);
        assert_eq!((v & 0xFFFF) as u16 as i16, -10);
        assert_eq!(((v >> 16) & 0xFFFF) as u16 as i16, 300);
    }

    #[test]
    fn click_messages_respect_uversion() {
        let v0 = build_click_messages(7, 0, 100, 200, TrayClick::Left);
        assert_eq!(
            v0,
            vec![
                ClickMessage { wparam: 7, lparam: WM_LBUTTONDOWN as isize },
                ClickMessage { wparam: 7, lparam: WM_LBUTTONUP as isize },
            ]
        );

        let v3_r = build_click_messages(7, 3, 100, 200, TrayClick::Right);
        assert_eq!(
            v3_r,
            vec![
                ClickMessage { wparam: 7, lparam: WM_RBUTTONDOWN as isize },
                ClickMessage { wparam: 7, lparam: WM_RBUTTONUP as isize },
                ClickMessage { wparam: 7, lparam: WM_CONTEXTMENU as isize },
            ]
        );

        let v4_l = build_click_messages(7, 4, -10, 300, TrayClick::Left);
        let xy = pack_xy(-10, 300);
        assert_eq!(
            v4_l,
            vec![
                ClickMessage { wparam: xy, lparam: (WM_LBUTTONDOWN | (7 << 16)) as isize },
                ClickMessage { wparam: xy, lparam: (WM_LBUTTONUP | (7 << 16)) as isize },
                ClickMessage { wparam: xy, lparam: (NIN_SELECT | (7 << 16)) as isize },
            ]
        );

        let v4_dbl = build_click_messages(2, 4, 5, 6, TrayClick::DoubleLeft);
        assert_eq!(v4_dbl.len(), 3);
        assert_eq!(v4_dbl[0].lparam, (WM_LBUTTONDBLCLK | (2 << 16)) as isize);

        let v4_mid = build_click_messages(2, 4, 5, 6, TrayClick::Middle);
        assert_eq!(v4_mid.len(), 2);
        assert_eq!(v4_mid[0].lparam, (WM_MBUTTONDOWN | (2 << 16)) as isize);
    }
}
