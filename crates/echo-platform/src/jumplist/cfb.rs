//! Read-only MS-CFB (Compound File Binary) parser for `.automaticDestinations-ms` files.

use super::parse::decode_utf16le;
use std::collections::{HashMap, HashSet};

const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_REG_SECT: u32 = 0xFFFF_FFFA;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const MAX_STREAM_BYTES: usize = 2 * 1024 * 1024;
const OBJ_STREAM: u8 = 2;
const OBJ_ROOT: u8 = 5;

#[derive(Clone, Debug, Default)]
pub struct CfbContents {
    pub streams: HashMap<String, Vec<u8>>,
    pub order: Vec<String>,
}

fn le_u16(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn le_u32(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le_u64(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off + 8)?;
    Some(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn sector_slice(data: &[u8], sector: u32, sector_size: usize) -> Option<&[u8]> {
    let off = (sector as usize).checked_add(1)?.checked_mul(sector_size)?;
    let end = off.checked_add(sector_size)?;
    data.get(off..end)
}

fn read_chain(data: &[u8], fat: &[u32], start: u32, sector_size: usize, max_bytes: usize) -> Vec<u8> {
    if start > MAX_REG_SECT || max_bytes == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = start;
    let mut seen = HashSet::new();
    while cur <= MAX_REG_SECT && out.len() < max_bytes {
        if !seen.insert(cur) {
            break;
        }
        let Some(sec) = sector_slice(data, cur, sector_size) else {
            break;
        };
        let take = sec.len().min(max_bytes - out.len());
        out.extend_from_slice(&sec[..take]);
        let Some(&next) = fat.get(cur as usize) else {
            break;
        };
        if next == END_OF_CHAIN {
            break;
        }
        cur = next;
    }
    out
}

fn read_mini_chain(mini_stream: &[u8], minifat: &[u32], start: u32, mini_size: usize, max_bytes: usize) -> Vec<u8> {
    if start > MAX_REG_SECT || mini_size == 0 || max_bytes == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = start;
    let mut seen = HashSet::new();
    while cur <= MAX_REG_SECT && out.len() < max_bytes {
        if !seen.insert(cur) {
            break;
        }
        let Some(off) = (cur as usize).checked_mul(mini_size) else { break };
        let Some(end) = off.checked_add(mini_size) else { break };
        let Some(sec) = mini_stream.get(off..end) else { break };
        let take = sec.len().min(max_bytes - out.len());
        out.extend_from_slice(&sec[..take]);
        let Some(&next) = minifat.get(cur as usize) else {
            break;
        };
        if next == END_OF_CHAIN {
            break;
        }
        cur = next;
    }
    out
}

fn collect_fat(data: &[u8], sector_size: usize) -> Vec<u32> {
    let mut fat_sectors = Vec::new();
    for i in 0..109 {
        if let Some(id) = le_u32(data, 0x4C + i * 4) {
            if id <= MAX_REG_SECT {
                fat_sectors.push(id);
            }
        }
    }
    let mut difat_sec = le_u32(data, 0x44).unwrap_or(END_OF_CHAIN);
    let num_difat = le_u32(data, 0x48).unwrap_or(0).min(1024);
    let entries_per_difat = (sector_size / 4).saturating_sub(1);
    let mut seen_difat = HashSet::new();
    for _ in 0..num_difat {
        if difat_sec > MAX_REG_SECT || !seen_difat.insert(difat_sec) {
            break;
        }
        let Some(sec) = sector_slice(data, difat_sec, sector_size) else { break };
        for i in 0..entries_per_difat {
            if let Some(id) = le_u32(sec, i * 4) {
                if id <= MAX_REG_SECT {
                    fat_sectors.push(id);
                }
            }
        }
        difat_sec = le_u32(sec, entries_per_difat * 4).unwrap_or(END_OF_CHAIN);
    }

    // A real file cannot list more FAT sectors than it holds; repeated ids in a
    // crafted DIFAT would otherwise multiply a small file into gigabytes.
    fat_sectors.truncate(data.len() / sector_size);

    let mut fat = Vec::with_capacity(fat_sectors.len() * (sector_size / 4));
    for sec_id in fat_sectors {
        let Some(sec) = sector_slice(data, sec_id, sector_size) else { continue };
        for &chunk in sec.as_chunks::<4>().0 {
            fat.push(u32::from_le_bytes(chunk));
        }
    }
    fat
}

/// Extracts all streams from an MS-CFB byte buffer. Returns `None` if the header is invalid.
pub fn read_streams(data: &[u8]) -> Option<CfbContents> {
    if data.len() < 512 || data[..8] != CFB_MAGIC {
        return None;
    }
    let sector_shift = le_u16(data, 0x1E)?;
    if sector_shift != 9 && sector_shift != 12 {
        return None;
    }
    let sector_size = 1usize << sector_shift;
    let mini_shift = le_u16(data, 0x20)?;
    if mini_shift == 0 || mini_shift >= sector_shift {
        return None;
    }
    let mini_size = 1usize << mini_shift;
    let first_dir = le_u32(data, 0x30)?;
    let mini_cutoff = le_u32(data, 0x38)?;
    let first_minifat = le_u32(data, 0x3C)?;

    let fat = collect_fat(data, sector_size);
    let dir_bytes = read_chain(data, &fat, first_dir, sector_size, 4 * MAX_STREAM_BYTES);
    if dir_bytes.len() < 128 {
        return None;
    }

    struct DirStream {
        name: String,
        start: u32,
        size: usize,
    }

    let mut root: Option<(u32, usize)> = None;
    let mut entries = Vec::new();
    for entry in dir_bytes.as_chunks::<128>().0 {
        let obj_type = entry[0x42];
        if obj_type != OBJ_ROOT && obj_type != OBJ_STREAM {
            continue;
        }
        let name_len = usize::from(le_u16(entry, 0x40).unwrap_or(0)).min(64);
        let name = decode_utf16le(&entry[..name_len]).to_lowercase();
        let start = le_u32(entry, 0x74).unwrap_or(END_OF_CHAIN);
        let raw_size = if sector_shift == 9 {
            u64::from(le_u32(entry, 0x78).unwrap_or(0))
        } else {
            le_u64(entry, 0x78).unwrap_or(0)
        };
        let size = usize::try_from(raw_size).unwrap_or(MAX_STREAM_BYTES).min(MAX_STREAM_BYTES);
        if obj_type == OBJ_ROOT {
            root = Some((start, size));
        } else if !name.is_empty() && size > 0 {
            entries.push(DirStream { name, start, size });
        }
    }

    let (root_start, root_size) = root?;
    let mini_stream =
        if root_size > 0 { read_chain(data, &fat, root_start, sector_size, root_size) } else { Vec::new() };
    let minifat_bytes = read_chain(data, &fat, first_minifat, sector_size, MAX_STREAM_BYTES);
    let minifat: Vec<u32> = minifat_bytes.as_chunks::<4>().0.iter().map(|&c| u32::from_le_bytes(c)).collect();

    let mut out = CfbContents::default();
    for e in entries {
        let bytes = if e.size < mini_cutoff as usize {
            read_mini_chain(&mini_stream, &minifat, e.start, mini_size, e.size)
        } else {
            read_chain(data, &fat, e.start, sector_size, e.size)
        };
        if !bytes.is_empty() {
            if let std::collections::hash_map::Entry::Vacant(slot) = out.streams.entry(e.name.clone()) {
                out.order.push(e.name);
                slot.insert(bytes);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_dir_entry(buf: &mut [u8], name: &str, obj_type: u8, start: u32, size: u32) {
        let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let name_bytes = (units.len() * 2).min(64);
        for (i, u) in units.iter().take(32).enumerate() {
            buf[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        buf[0x40..0x42].copy_from_slice(&(name_bytes as u16).to_le_bytes());
        buf[0x42] = obj_type;
        buf[0x74..0x78].copy_from_slice(&start.to_le_bytes());
        buf[0x78..0x7C].copy_from_slice(&size.to_le_bytes());
    }

    #[test]
    fn reads_regular_and_mini_streams_from_minimal_cfb() {
        // Layout (512-byte sectors):
        // Header (0) | Sec 0: FAT | Sec 1: Dir | Sec 2: MiniFAT | Sec 3: MiniStream (Root) | Sec 4..12: Big stream (4608 bytes)
        let total_sectors = 13usize;
        let mut img = vec![0u8; (1 + total_sectors) * 512];
        img[0..8].copy_from_slice(&CFB_MAGIC);
        img[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
        img[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes()); // 512
        img[0x20..0x22].copy_from_slice(&6u16.to_le_bytes()); // 64
        img[0x2C..0x30].copy_from_slice(&1u32.to_le_bytes()); // 1 FAT sector
        img[0x30..0x34].copy_from_slice(&1u32.to_le_bytes()); // first dir = Sec 1
        img[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes()); // mini cutoff
        img[0x3C..0x40].copy_from_slice(&2u32.to_le_bytes()); // first minifat = Sec 2
        img[0x40..0x44].copy_from_slice(&1u32.to_le_bytes()); // 1 minifat sector
        img[0x44..0x48].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        for i in 0..109 {
            let v = if i == 0 { 0u32 } else { 0xFFFF_FFFFu32 };
            img[0x4C + i * 4..0x4C + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }

        // Sec 0: FAT
        let fat_off = 512;
        let mut set_fat = |idx: usize, val: u32| {
            img[fat_off + idx * 4..fat_off + idx * 4 + 4].copy_from_slice(&val.to_le_bytes());
        };
        set_fat(0, 0xFFFF_FFFD); // FATSECT
        set_fat(1, END_OF_CHAIN); // Dir
        set_fat(2, END_OF_CHAIN); // MiniFAT
        set_fat(3, END_OF_CHAIN); // MiniStream
        for s in 4..12 {
            set_fat(s, (s + 1) as u32);
        }
        set_fat(12, END_OF_CHAIN);

        // Sec 1: Directory
        let dir_off = 2 * 512;
        write_dir_entry(&mut img[dir_off..dir_off + 128], "Root Entry", OBJ_ROOT, 3, 64);
        write_dir_entry(&mut img[dir_off + 128..dir_off + 256], "1", OBJ_STREAM, 0, 5);
        write_dir_entry(&mut img[dir_off + 256..dir_off + 384], "DestList", OBJ_STREAM, 4, 4608);

        // Sec 2: MiniFAT
        let minifat_off = 3 * 512;
        img[minifat_off..minifat_off + 4].copy_from_slice(&END_OF_CHAIN.to_le_bytes());

        // Sec 3: MiniStream
        let mini_off = 4 * 512;
        img[mini_off..mini_off + 5].copy_from_slice(b"hello");

        // Sec 4..12: Big stream
        let big_off = 5 * 512;
        img[big_off..big_off + 4608].fill(0xAB);

        let cfb = read_streams(&img).unwrap();
        assert_eq!(cfb.streams.get("1").map(Vec::as_slice), Some(&b"hello"[..]));
        assert_eq!(cfb.streams.get("destlist").map(Vec::len), Some(4608));
        assert!(cfb.streams["destlist"].iter().all(|&b| b == 0xAB));
    }

    #[test]
    fn rejects_invalid_or_cyclic_cfb_without_panicking() {
        assert!(read_streams(b"not a cfb").is_none());
        let mut bad = vec![0u8; 1024];
        bad[..8].copy_from_slice(&CFB_MAGIC);
        bad[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
        bad[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        // Cyclic FAT pointing sector 0 -> 0 for directory
        bad[0x30..0x34].copy_from_slice(&0u32.to_le_bytes());
        bad[0x4C..0x50].copy_from_slice(&0u32.to_le_bytes());
        assert!(read_streams(&bad).is_none());
    }
}
