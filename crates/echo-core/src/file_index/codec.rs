//! Streaming cache file. Layout (little endian):
//! `"ECIX" | version u32 | scanned_at u64 | arena_len u64 | n_dirs u32 | n_entries u32 |`
//! `arena | dirs (parent u32, name_off u32)* | entries (name_off, dir_flags, mtime u32)* | fnv1a64 u64`.
//! The checksum covers everything before it. Loading allocates the final tables once and reads
//! straight into them; a truncated or altered file is rejected, never half-used.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use super::{Dir, Entry, Index, DIR_FLAG, NO_PARENT};

const MAGIC: [u8; 4] = *b"ECIX";
const VERSION: u32 = 1;
const MAX_ARENA: u64 = 1 << 31;
const MAX_ITEMS: u32 = 1 << 28;

#[derive(Debug)]
pub enum CacheError {
    Io(io::Error),
    /// Wrong magic/version, checksum mismatch or inconsistent tables.
    Corrupt(&'static str),
}

impl From<io::Error> for CacheError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            Self::Corrupt("truncated")
        } else {
            Self::Io(e)
        }
    }
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Corrupt(why) => write!(f, "corrupt index cache: {why}"),
        }
    }
}

impl std::error::Error for CacheError {}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn update(&mut self, data: &[u8]) {
        let mut h = self.0;
        for &b in data {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }
}

struct HashWriter<W> {
    inner: W,
    hash: Fnv,
}

impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

struct HashReader<R> {
    inner: R,
    hash: Fnv,
}

impl<R: Read> Read for HashReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

pub fn write_index<W: Write>(w: W, index: &Index) -> io::Result<()> {
    let mut w = HashWriter { inner: w, hash: Fnv::new() };
    w.write_all(&MAGIC)?;
    w.write_all(&VERSION.to_le_bytes())?;
    w.write_all(&index.scanned_at.to_le_bytes())?;
    w.write_all(&(index.arena.len() as u64).to_le_bytes())?;
    w.write_all(&(index.dirs.len() as u32).to_le_bytes())?;
    w.write_all(&(index.entries.len() as u32).to_le_bytes())?;
    w.write_all(index.arena.as_bytes())?;
    let mut chunk = Vec::with_capacity(64 * 1024);
    for d in index.dirs.iter() {
        chunk.extend_from_slice(&d.parent.to_le_bytes());
        chunk.extend_from_slice(&d.name_off.to_le_bytes());
        if chunk.len() >= 64 * 1024 - 8 {
            w.write_all(&chunk)?;
            chunk.clear();
        }
    }
    w.write_all(&chunk)?;
    chunk.clear();
    for e in index.entries.iter() {
        chunk.extend_from_slice(&e.name_off.to_le_bytes());
        chunk.extend_from_slice(&e.dir_flags.to_le_bytes());
        chunk.extend_from_slice(&e.mtime.to_le_bytes());
        if chunk.len() >= 64 * 1024 - 12 {
            w.write_all(&chunk)?;
            chunk.clear();
        }
    }
    w.write_all(&chunk)?;
    let sum = w.hash.0;
    w.inner.write_all(&sum.to_le_bytes())?;
    w.inner.flush()
}

fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub fn read_index<R: Read>(r: R) -> Result<Index, CacheError> {
    let mut r = HashReader { inner: r, hash: Fnv::new() };
    let mut head = [0u8; 28];
    r.read_exact(&mut head)?;
    if head[..4] != MAGIC {
        return Err(CacheError::Corrupt("magic"));
    }
    if u32le(&head[4..]) != VERSION {
        return Err(CacheError::Corrupt("version"));
    }
    let scanned_at = u64::from_le_bytes(head[8..16].try_into().unwrap_or_default());
    let arena_len = u64::from_le_bytes(head[16..24].try_into().unwrap_or_default());
    let n_dirs = u32le(&head[24..]);
    // n_entries follows the first 28 bytes
    let mut tail = [0u8; 4];
    r.read_exact(&mut tail)?;
    let n_entries = u32le(&tail);
    if arena_len > MAX_ARENA || n_dirs > MAX_ITEMS || n_entries > MAX_ITEMS {
        return Err(CacheError::Corrupt("size"));
    }
    let mut arena = vec![0u8; arena_len as usize];
    r.read_exact(&mut arena)?;
    let arena = String::from_utf8(arena).map_err(|_| CacheError::Corrupt("utf8"))?;

    let mut dirs = Vec::with_capacity(n_dirs as usize);
    let mut buf = vec![0u8; 8 * 8192];
    let mut left = n_dirs as usize;
    while left > 0 {
        let n = left.min(8192);
        r.read_exact(&mut buf[..n * 8])?;
        dirs.extend(buf[..n * 8].as_chunks::<8>().0.iter().map(|c| Dir { parent: u32le(c), name_off: u32le(&c[4..]) }));
        left -= n;
    }
    let mut entries = Vec::with_capacity(n_entries as usize);
    let mut buf = vec![0u8; 12 * 8192];
    let mut left = n_entries as usize;
    while left > 0 {
        let n = left.min(8192);
        r.read_exact(&mut buf[..n * 12])?;
        entries.extend(buf[..n * 12].as_chunks::<12>().0.iter().map(|c| Entry {
            name_off: u32le(c),
            dir_flags: u32le(&c[4..]),
            mtime: u32le(&c[8..]),
        }));
        left -= n;
    }
    let want = r.hash.0;
    let mut sum = [0u8; 8];
    r.inner.read_exact(&mut sum)?;
    if u64::from_le_bytes(sum) != want {
        return Err(CacheError::Corrupt("checksum"));
    }
    validate(&arena, &dirs, &entries)?;
    Ok(Index {
        arena: arena.into_boxed_str(),
        dirs: dirs.into_boxed_slice(),
        entries: entries.into_boxed_slice(),
        scanned_at,
    })
}

/// Offsets must point at the start of a NUL-terminated name and directory chains must be acyclic,
/// otherwise lookups could panic.
fn validate(arena: &str, dirs: &[Dir], entries: &[Entry]) -> Result<(), CacheError> {
    let ok_off = |off: u32| {
        let o = off as usize;
        o < arena.len() && arena.is_char_boundary(o) && (o == 0 || arena.as_bytes()[o - 1] == 0)
    };
    if !arena.is_empty() && !arena.ends_with('\0') {
        return Err(CacheError::Corrupt("arena end"));
    }
    for (i, d) in dirs.iter().enumerate() {
        if !ok_off(d.name_off) || (d.parent != NO_PARENT && d.parent as usize >= i) {
            return Err(CacheError::Corrupt("dir table"));
        }
    }
    for e in entries {
        if !ok_off(e.name_off) || ((e.dir_flags & !DIR_FLAG) as usize) >= dirs.len() {
            return Err(CacheError::Corrupt("entry table"));
        }
    }
    Ok(())
}

/// Write atomically: temp file next to the target, then rename over it.
pub fn save_to_path(path: &Path, index: &Index) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let result = (|| {
        let f = File::create(&tmp)?;
        let mut w = BufWriter::with_capacity(256 * 1024, f);
        write_index(&mut w, index)?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn load_from_path(path: &Path) -> Result<Index, CacheError> {
    let f = File::open(path)?;
    read_index(BufReader::with_capacity(256 * 1024, f))
}
