//! Minimal ZIP container: reader with bomb limits and a writer (stored/deflate), no zip64.

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::{decompress_to_vec_with_limit, TINFLStatus};
use std::io::Write;

/// Most entries we accept in a central directory.
pub const MAX_ENTRIES: usize = 10_000;
/// Uncompressed size cap for one part.
pub const MAX_ENTRY_BYTES: usize = 64 * 1024 * 1024;
/// Uncompressed bytes we hand out for one archive in total.
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    method: u16,
    csize: usize,
    usize_: usize,
    local_offset: usize,
}

pub struct ZipReader<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
    budget: usize,
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}

impl<'a> ZipReader<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 22 {
            return Err("not a zip archive".into());
        }
        // End of central directory: last 22 + comment bytes.
        let lowest = data.len().saturating_sub(22 + 65_535);
        let mut eocd = None;
        let mut i = data.len() - 22;
        loop {
            if u32_at(data, i) == Some(0x0605_4b50) {
                eocd = Some(i);
                break;
            }
            if i == lowest {
                break;
            }
            i -= 1;
        }
        let eocd = eocd.ok_or("not a zip archive (no end record)")?;
        let count = u16_at(data, eocd + 10).ok_or("truncated")? as usize;
        let cd_offset = u32_at(data, eocd + 16).ok_or("truncated")? as usize;
        if count == 0xFFFF || cd_offset == 0xFFFF_FFFF {
            return Err("zip64 archives are not supported".into());
        }
        if count > MAX_ENTRIES {
            return Err(format!("too many entries ({count})"));
        }
        let mut entries = Vec::with_capacity(count);
        let mut p = cd_offset;
        for _ in 0..count {
            if u32_at(data, p) != Some(0x0201_4b50) {
                return Err("bad central directory".into());
            }
            let flags = u16_at(data, p + 8).ok_or("truncated")?;
            let method = u16_at(data, p + 10).ok_or("truncated")?;
            let csize = u32_at(data, p + 20).ok_or("truncated")? as usize;
            let usize_ = u32_at(data, p + 24).ok_or("truncated")? as usize;
            let nlen = u16_at(data, p + 28).ok_or("truncated")? as usize;
            let elen = u16_at(data, p + 30).ok_or("truncated")? as usize;
            let clen = u16_at(data, p + 32).ok_or("truncated")? as usize;
            let local_offset = u32_at(data, p + 42).ok_or("truncated")? as usize;
            let name = data.get(p + 46..p + 46 + nlen).ok_or("truncated")?;
            if flags & 1 != 0 {
                return Err("encrypted archive".into());
            }
            entries.push(Entry {
                name: String::from_utf8_lossy(name).replace('\\', "/"),
                method,
                csize,
                usize_,
                local_offset,
            });
            p += 46 + nlen + elen + clen;
        }
        Ok(ZipReader { data, entries, budget: MAX_TOTAL_BYTES })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// Uncompressed bytes of a part; `Ok(None)` when the part does not exist.
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(e) = self.entries.iter().find(|e| e.name == name).cloned() else {
            return Ok(None);
        };
        if e.usize_ > MAX_ENTRY_BYTES {
            return Err(format!("part {name} is too large ({} bytes)", e.usize_));
        }
        if e.usize_ > self.budget {
            return Err("archive expands beyond the allowed total size".into());
        }
        let lo = e.local_offset;
        if u32_at(self.data, lo) != Some(0x0403_4b50) {
            return Err(format!("bad local header for {name}"));
        }
        let nlen = u16_at(self.data, lo + 26).ok_or("truncated")? as usize;
        let elen = u16_at(self.data, lo + 28).ok_or("truncated")? as usize;
        let start = lo + 30 + nlen + elen;
        let raw = self
            .data
            .get(start..start.checked_add(e.csize).ok_or("bad size")?)
            .ok_or_else(|| format!("part {name} is truncated"))?;
        let out = match e.method {
            0 => raw.to_vec(),
            8 => match decompress_to_vec_with_limit(raw, e.usize_.max(1)) {
                Ok(v) => v,
                Err(err) if err.status == TINFLStatus::HasMoreOutput => {
                    return Err(format!("part {name} is larger than declared (zip bomb?)"))
                }
                Err(err) => return Err(format!("part {name}: bad deflate data ({:?})", err.status)),
            },
            m => return Err(format!("unsupported compression method {m}")),
        };
        self.budget = self.budget.saturating_sub(out.len());
        Ok(Some(out))
    }
}

pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        t
    });
    let mut c = !0u32;
    for &b in data {
        c = t[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

pub struct ZipWriter<W: Write> {
    out: W,
    written: u64,
    central: Vec<u8>,
    count: u16,
}

impl<W: Write> ZipWriter<W> {
    pub fn new(out: W) -> Self {
        ZipWriter { out, written: 0, central: Vec::new(), count: 0 }
    }

    fn put(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.out.write_all(b)?;
        self.written += b.len() as u64;
        Ok(())
    }

    /// Adds a part, deflated when that makes it smaller. `name` must be ASCII.
    pub fn add(&mut self, name: &str, data: &[u8]) -> std::io::Result<()> {
        let crc = crc32(data);
        let packed = compress_to_vec(data, 6);
        let (method, body): (u16, &[u8]) = if packed.len() < data.len() { (8, &packed) } else { (0, data) };
        let offset = self.written as u32;
        let (time, date) = (0u16, 0x0021u16); // 1980-01-01 00:00, keeps output reproducible
        let mut h = Vec::with_capacity(30 + name.len());
        h.extend(0x0403_4b50u32.to_le_bytes());
        h.extend(20u16.to_le_bytes());
        h.extend(0u16.to_le_bytes());
        h.extend(method.to_le_bytes());
        h.extend(time.to_le_bytes());
        h.extend(date.to_le_bytes());
        h.extend(crc.to_le_bytes());
        h.extend((body.len() as u32).to_le_bytes());
        h.extend((data.len() as u32).to_le_bytes());
        h.extend((name.len() as u16).to_le_bytes());
        h.extend(0u16.to_le_bytes());
        h.extend(name.as_bytes());
        self.put(&h)?;
        self.put(body)?;

        let c = &mut self.central;
        c.extend(0x0201_4b50u32.to_le_bytes());
        c.extend(20u16.to_le_bytes());
        c.extend(20u16.to_le_bytes());
        c.extend(0u16.to_le_bytes());
        c.extend(method.to_le_bytes());
        c.extend(time.to_le_bytes());
        c.extend(date.to_le_bytes());
        c.extend(crc.to_le_bytes());
        c.extend((body.len() as u32).to_le_bytes());
        c.extend((data.len() as u32).to_le_bytes());
        c.extend((name.len() as u16).to_le_bytes());
        c.extend([0u8; 8]); // extra, comment, disk, internal attrs
        c.extend(0u32.to_le_bytes()); // external attrs
        c.extend(offset.to_le_bytes());
        c.extend(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> std::io::Result<W> {
        let cd_offset = self.written as u32;
        let central = std::mem::take(&mut self.central);
        self.put(&central)?;
        let mut e = Vec::with_capacity(22);
        e.extend(0x0605_4b50u32.to_le_bytes());
        e.extend([0u8; 4]);
        e.extend(self.count.to_le_bytes());
        e.extend(self.count.to_le_bytes());
        e.extend((central.len() as u32).to_le_bytes());
        e.extend(cd_offset.to_le_bytes());
        e.extend(0u16.to_le_bytes());
        self.put(&e)?;
        Ok(self.out)
    }
}

/// Convenience for fixtures and tests: archive of `(name, bytes)` pairs in memory.
pub fn build(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Vec::new());
    for (n, d) in parts {
        let _ = w.add(n, d);
    }
    w.finish().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_stored_and_deflated() {
        let big = "abc ".repeat(1000);
        let z = build(&[("a.txt", b"hi"), ("dir/b.xml", big.as_bytes())]);
        let mut r = ZipReader::new(&z).unwrap();
        assert_eq!(r.read("a.txt").unwrap().unwrap(), b"hi");
        assert_eq!(r.read("dir/b.xml").unwrap().unwrap(), big.as_bytes());
        assert!(r.read("nope").unwrap().is_none());
    }

    #[test]
    fn crc_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn bomb_with_lying_size_is_rejected() {
        let big = vec![0u8; 5_000_000];
        let mut z = build(&[("x", &big)]);
        // Patch the declared uncompressed size (local + central) down to 10 bytes.
        for i in 0..z.len().saturating_sub(4) {
            if z[i..i + 4] == (big.len() as u32).to_le_bytes() {
                z[i..i + 4].copy_from_slice(&10u32.to_le_bytes());
            }
        }
        let mut r = ZipReader::new(&z).unwrap();
        assert!(r.read("x").is_err());
    }

    #[test]
    fn oversized_declared_part_is_rejected() {
        let mut z = build(&[("x", b"hello hello hello hello")]);
        let n = 23u32.to_le_bytes();
        let huge = (MAX_ENTRY_BYTES as u32 + 1).to_le_bytes();
        for i in 0..z.len().saturating_sub(4) {
            if z[i..i + 4] == n {
                z[i..i + 4].copy_from_slice(&huge);
            }
        }
        let mut r = ZipReader::new(&z).unwrap();
        assert!(r.read("x").unwrap_err().contains("too large"));
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(ZipReader::new(b"PK\x03\x04 nope").is_err());
        assert!(ZipReader::new(&[]).is_err());
    }
}
