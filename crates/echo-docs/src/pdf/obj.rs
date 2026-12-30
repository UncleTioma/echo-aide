//! PDF objects: syntax, object lookup by scanning the file, and stream filters.
//!
//! The xref table is not trusted: every `N G obj` in the file is indexed (the last one wins, which
//! matches incremental updates), so damaged files still open.

use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// Decompressed size cap for one stream.
const MAX_STREAM: usize = 32 * 1024 * 1024;
/// Decompressed bytes for the whole document.
const MAX_TOTAL: usize = 256 * 1024 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_ITEMS: usize = 200_000;

pub(crate) type Dict = HashMap<String, Obj>;

#[derive(Debug, Clone)]
pub(crate) enum Obj {
    Null,
    Bool,
    Num(f64),
    Str(Vec<u8>),
    Name(String),
    Arr(Vec<Obj>),
    Dict(Dict),
    Ref(u32),
    Stream(Dict, Range<usize>),
    /// Bare keyword: only meaningful inside content streams and CMaps.
    Op(String),
}

impl Obj {
    pub(crate) fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }
    pub(crate) fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub(crate) fn name(&self) -> Option<&str> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn hex_val(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

pub(crate) struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Lexer { data, pos }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub(crate) fn skip_space(&mut self) {
        while let Some(b) = self.peek() {
            if is_space(b) {
                self.pos += 1;
            } else if b == b'%' {
                while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &'a [u8] {
        let start = self.pos;
        while self.peek().is_some_and(|b| !is_space(b) && !is_delim(b)) {
            self.pos += 1;
        }
        &self.data[start..self.pos]
    }

    /// Next object, or `None` at end of input. Malformed bytes are skipped as `Null`.
    pub(crate) fn object(&mut self, depth: usize) -> Option<Obj> {
        self.skip_space();
        let b = self.peek()?;
        if depth > MAX_DEPTH {
            self.pos += 1;
            return Some(Obj::Null);
        }
        Some(match b {
            b'/' => {
                self.pos += 1;
                Obj::Name(self.name_body())
            }
            b'(' => Obj::Str(self.literal()),
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Obj::Dict(self.dict_body(depth))
            }
            b'<' => Obj::Str(self.hex()),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    match self.peek() {
                        None => break,
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => {
                            let o = self.object(depth + 1)?;
                            if items.len() < MAX_ITEMS {
                                items.push(o);
                            }
                        }
                    }
                }
                Obj::Arr(items)
            }
            b']' | b'>' | b')' | b'{' | b'}' => {
                self.pos += 1;
                Obj::Null
            }
            _ => {
                let w = self.word();
                match w {
                    b"true" | b"false" => Obj::Bool,
                    b"null" => Obj::Null,
                    _ => match std::str::from_utf8(w).ok().and_then(|s| {
                        let first = s.bytes().next()?;
                        (first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.'))
                            .then(|| s.parse::<f64>().ok())?
                    }) {
                        Some(n) => self.maybe_ref(w, n),
                        None => Obj::Op(String::from_utf8_lossy(w).into_owned()),
                    },
                }
            }
        })
    }

    /// `12 0 R` after having read `12`.
    fn maybe_ref(&mut self, word: &[u8], n: f64) -> Obj {
        if !word.iter().all(u8::is_ascii_digit) {
            return Obj::Num(n);
        }
        let save = self.pos;
        self.skip_space();
        let gen = self.word();
        if !gen.is_empty() && gen.iter().all(u8::is_ascii_digit) {
            self.skip_space();
            if self.word() == b"R" {
                return Obj::Ref(n as u32);
            }
        }
        self.pos = save;
        Obj::Num(n)
    }

    fn name_body(&mut self) -> String {
        let raw = self.word();
        let mut out = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == b'#' && i + 2 < raw.len() {
                if let (Some(h), Some(l)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                    out.push(h * 16 + l);
                    i += 3;
                    continue;
                }
            }
            out.push(raw[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn dict_body(&mut self, depth: usize) -> Dict {
        let mut d = Dict::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => break,
                Some(b'>') => {
                    self.pos += if self.data.get(self.pos + 1) == Some(&b'>') { 2 } else { 1 };
                    break;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let key = self.name_body();
                    self.skip_space();
                    if self.peek() == Some(b'>') {
                        continue;
                    }
                    let Some(v) = self.object(depth + 1) else {
                        break;
                    };
                    if d.len() < MAX_ITEMS {
                        d.insert(key, v);
                    }
                }
                _ => {
                    // Junk between entries.
                    if self.object(depth + 1).is_none() {
                        break;
                    }
                }
            }
        }
        d
    }

    fn literal(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut level = 1usize;
        while let Some(b) = self.peek() {
            self.pos += 1;
            match b {
                b'(' => level += 1,
                b')' => {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        other => out.push(other),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(b);
        }
        out
    }

    fn hex(&mut self) -> Vec<u8> {
        self.pos += 1;
        let start = self.pos;
        while !matches!(self.peek(), None | Some(b'>')) {
            self.pos += 1;
        }
        let out = ascii_hex(&self.data[start..self.pos]);
        self.pos = (self.pos + 1).min(self.data.len());
        out
    }
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let Some(v) = hex_val(b) else { continue };
        match high.take() {
            None => high = Some(v),
            Some(h) => out.push(h * 16 + v),
        }
    }
    if let Some(h) = high {
        out.push(h * 16);
    }
    out
}

pub(crate) fn find(data: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = *needle.first()?;
    let mut i = from;
    while i + needle.len() <= data.len() {
        let p = data[i..].iter().position(|&b| b == first)?;
        i += p;
        if data[i..].starts_with(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Object number of a header ending just before the `obj` keyword at `at`, with its start.
fn header_before(data: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut i = at;
    let back_spaces = |i: &mut usize| {
        let s = *i;
        while *i > 0 && is_space(data[*i - 1]) {
            *i -= 1;
        }
        s != *i
    };
    let back_digits = |i: &mut usize| {
        let s = *i;
        while *i > 0 && s - *i < 10 && data[*i - 1].is_ascii_digit() {
            *i -= 1;
        }
        s != *i
    };
    if !back_spaces(&mut i) || !back_digits(&mut i) || !back_spaces(&mut i) {
        return None;
    }
    let end = i;
    if !back_digits(&mut i) || (i > 0 && !is_space(data[i - 1]) && !is_delim(data[i - 1])) {
        return None;
    }
    let num = std::str::from_utf8(&data[i..end]).ok()?.parse().ok()?;
    Some((num, i))
}

pub(crate) struct Pdf<'a> {
    pub data: &'a [u8],
    /// Object number → position of its header.
    offsets: HashMap<u32, usize>,
    /// Object number → (object stream, offset after `/First`).
    packed: HashMap<u32, (u32, usize)>,
    /// Sorted header positions: an object's syntax never runs past the next header.
    starts: Vec<usize>,
    /// Sorted `endstream` positions, so streams without a usable length cost no rescans.
    stream_ends: Vec<usize>,
    cache: RefCell<HashMap<u32, Rc<Obj>>>,
    stm_cache: RefCell<HashMap<u32, Rc<Vec<u8>>>>,
    budget: Cell<usize>,
    /// Set when a stream used a filter we do not decode, or hit a size cap.
    pub skipped_streams: Cell<bool>,
}

impl<'a> Pdf<'a> {
    pub(crate) fn open(data: &'a [u8]) -> Self {
        let mut offsets = HashMap::new();
        let mut i = 0;
        while let Some(p) = find(data, b"obj", i) {
            i = p + 3;
            if data.get(p + 3).is_some_and(|&b| !is_space(b) && !is_delim(b)) {
                continue;
            }
            if let Some((num, start)) = header_before(data, p) {
                offsets.insert(num, start);
            }
        }
        let mut starts: Vec<usize> = offsets.values().copied().collect();
        starts.sort_unstable();
        let mut stream_ends = Vec::new();
        let mut i = 0;
        while let Some(p) = find(data, b"endstream", i) {
            stream_ends.push(p);
            i = p + 9;
        }
        let mut pdf = Pdf {
            data,
            starts,
            stream_ends,
            offsets,
            packed: HashMap::new(),
            cache: RefCell::default(),
            stm_cache: RefCell::default(),
            budget: Cell::new(MAX_TOTAL),
            skipped_streams: Cell::new(false),
        };
        pdf.index_object_streams();
        pdf
    }

    pub(crate) fn has_objects(&self) -> bool {
        !self.offsets.is_empty()
    }

    fn index_object_streams(&mut self) {
        let mut heads: Vec<(usize, u32)> = self.offsets.iter().map(|(&n, &o)| (o, n)).collect();
        heads.sort_unstable();
        let mut stms = Vec::new();
        let mut i = 0;
        while let Some(p) = find(self.data, b"/ObjStm", i) {
            i = p + 7;
            let k = heads.partition_point(|h| h.0 <= p);
            if k > 0 && stms.last() != Some(&heads[k - 1].1) {
                stms.push(heads[k - 1].1);
            }
        }
        for stm in stms {
            let Some((body, first, n)) = self.object_stream(stm) else {
                continue;
            };
            let mut lx = Lexer::new(&body[..first.min(body.len())], 0);
            for _ in 0..n.min(MAX_ITEMS) {
                let (Some(Obj::Num(num)), Some(Obj::Num(off))) = (lx.object(0), lx.object(0)) else {
                    break;
                };
                let at = first.saturating_add(off.max(0.0) as usize);
                self.packed.insert(num as u32, (stm, at.min(body.len())));
            }
        }
    }

    /// Decoded body of an object stream with `/First` and `/N`.
    fn object_stream(&self, stm: u32) -> Option<(Rc<Vec<u8>>, usize, usize)> {
        let obj = self.get(stm);
        let d = obj.dict()?;
        if d.get("Type").and_then(Obj::name) != Some("ObjStm") {
            return None;
        }
        let first = self.resolve_num(d.get("First")?)? as usize;
        let n = self.resolve_num(d.get("N")?)? as usize;
        let cached = self.stm_cache.borrow().get(&stm).cloned();
        let body = match cached {
            Some(b) => b,
            None => {
                let b = Rc::new(self.stream_data(&obj)?);
                self.stm_cache.borrow_mut().insert(stm, b.clone());
                b
            }
        };
        Some((body, first, n))
    }

    fn parse_at(&self, start: usize) -> Obj {
        let next = self.starts.partition_point(|&s| s <= start);
        let limit = self.starts.get(next).copied().unwrap_or(self.data.len());
        let mut lx = Lexer::new(&self.data[..limit], start);
        // `num gen obj`
        for _ in 0..3 {
            lx.skip_space();
            lx.word();
        }
        let obj = lx.object(0).unwrap_or(Obj::Null);
        let Obj::Dict(d) = obj else { return obj };
        lx.skip_space();
        if !self.data[lx.pos.min(limit)..].starts_with(b"stream") {
            return Obj::Dict(d);
        }
        let mut s = lx.pos + 6;
        if self.data.get(s) == Some(&b'\r') {
            s += 1;
        }
        if self.data.get(s) == Some(&b'\n') {
            s += 1;
        }
        // Trust a direct /Length only when `endstream` really follows it.
        let by_length = d.get("Length").and_then(Obj::num).and_then(|l| {
            let end = s.checked_add(l as usize)?;
            let mut t = Lexer::new(self.data, end.min(self.data.len()));
            t.skip_space();
            (end <= self.data.len() && self.data[t.pos..].starts_with(b"endstream")).then_some(end)
        });
        let s = s.min(self.data.len());
        let end = by_length.unwrap_or_else(|| {
            // No `endstream` at all: an empty stream rather than the rest of the file.
            let k = self.stream_ends.partition_point(|&e| e < s);
            let mut e = self.stream_ends.get(k).copied().unwrap_or(s);
            while e > s && matches!(self.data[e - 1], b'\n' | b'\r') {
                e -= 1;
            }
            e
        });
        Obj::Stream(d, s..end.max(s))
    }

    pub(crate) fn get(&self, num: u32) -> Rc<Obj> {
        if let Some(o) = self.cache.borrow().get(&num) {
            return o.clone();
        }
        // Placeholder first: a self-referencing object must not recurse.
        self.cache.borrow_mut().insert(num, Rc::new(Obj::Null));
        let obj = if let Some(&start) = self.offsets.get(&num) {
            self.parse_at(start)
        } else if let Some(&(stm, at)) = self.packed.get(&num) {
            self.parse_packed(stm, at).unwrap_or(Obj::Null)
        } else {
            Obj::Null
        };
        let rc = Rc::new(obj);
        self.cache.borrow_mut().insert(num, rc.clone());
        rc
    }

    fn parse_packed(&self, stm: u32, at: usize) -> Option<Obj> {
        let (body, _, _) = self.object_stream(stm)?;
        Lexer::new(&body, at.min(body.len())).object(0)
    }

    /// Follows references (bounded).
    pub(crate) fn resolve(&self, o: &Obj) -> Rc<Obj> {
        let mut cur = Rc::new(match o {
            Obj::Ref(_) => o.clone(),
            other => return Rc::new(other.clone()),
        });
        for _ in 0..16 {
            match *cur {
                Obj::Ref(n) => cur = self.get(n),
                _ => return cur,
            }
        }
        Rc::new(Obj::Null)
    }

    pub(crate) fn resolve_num(&self, o: &Obj) -> Option<f64> {
        self.resolve(o).num()
    }

    /// `dict[key]` with references followed; `Null` when absent.
    pub(crate) fn key(&self, d: &Dict, key: &str) -> Rc<Obj> {
        d.get(key).map_or_else(|| Rc::new(Obj::Null), |o| self.resolve(o))
    }

    /// Decoded bytes of a stream object; `None` for unsupported filters.
    pub(crate) fn stream_data(&self, obj: &Obj) -> Option<Vec<u8>> {
        let Obj::Stream(d, range) = obj else {
            return None;
        };
        let raw = self.data.get(range.clone())?;
        // Input is charged too: the same huge stream may be referenced thousands of times.
        if !self.charge(raw.len()) {
            return None;
        }
        let filter = self.key(d, "Filter");
        let filters: Vec<String> = match &*filter {
            Obj::Name(n) => vec![n.clone()],
            Obj::Arr(a) => a.iter().take(8).filter_map(|f| self.resolve(f).name().map(str::to_owned)).collect(),
            _ => Vec::new(),
        };
        let parms = self.key(d, "DecodeParms");
        let mut data = Cow::Borrowed(raw);
        for (i, f) in filters.iter().enumerate() {
            data = Cow::Owned(match f.as_str() {
                "FlateDecode" | "Fl" => {
                    let out = self.inflate(&data)?;
                    let p = match &*parms {
                        Obj::Arr(a) => a.get(i).map(|o| self.resolve(o)),
                        _ => Some(parms.clone()),
                    };
                    match p.as_ref().and_then(|p| p.dict()) {
                        Some(p) => self.unpredict(out, p),
                        None => out,
                    }
                }
                "ASCIIHexDecode" | "AHx" => ascii_hex(&data),
                "ASCII85Decode" | "A85" => ascii85(&data),
                _ => {
                    self.skipped_streams.set(true);
                    return None;
                }
            });
        }
        if !self.charge(data.len().saturating_sub(raw.len())) {
            return None;
        }
        Some(data.into_owned())
    }

    fn charge(&self, bytes: usize) -> bool {
        match self.budget.get().checked_sub(bytes) {
            Some(left) => {
                self.budget.set(left);
                true
            }
            None => {
                self.skipped_streams.set(true);
                false
            }
        }
    }

    /// Partial output of a truncated or oversized stream is still useful text.
    fn inflate(&self, data: &[u8]) -> Option<Vec<u8>> {
        let limit = MAX_STREAM.min(self.budget.get());
        let result = decompress_to_vec_zlib_with_limit(data, limit).or_else(|e| match e.output.is_empty() {
            // No zlib header: some writers emit raw deflate.
            true => decompress_to_vec_with_limit(data, limit),
            false => Err(e),
        });
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.skipped_streams.set(true);
                (!e.output.is_empty()).then_some(e.output)
            }
        }
    }

    /// PNG predictors (`/Predictor` 10 and up).
    fn unpredict(&self, data: Vec<u8>, p: &Dict) -> Vec<u8> {
        let get = |k: &str, def: f64| p.get(k).and_then(|o| self.resolve_num(o)).unwrap_or(def);
        if get("Predictor", 1.0) < 10.0 {
            return data;
        }
        let colors = get("Colors", 1.0).clamp(1.0, 32.0) as usize;
        let bits = get("BitsPerComponent", 8.0).clamp(1.0, 16.0) as usize;
        let columns = get("Columns", 1.0).clamp(1.0, 100_000.0) as usize;
        let bpp = (colors * bits).div_ceil(8);
        let row = (colors * bits * columns).div_ceil(8);
        let mut out = Vec::with_capacity(data.len());
        let mut prev = vec![0u8; row];
        for chunk in data.chunks(row + 1) {
            let kind = chunk[0];
            let mut cur = chunk[1..].to_vec();
            for i in 0..cur.len() {
                let a = if i >= bpp { cur[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                let add = match kind {
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    4 => {
                        let e = i16::from(a) + i16::from(b) - i16::from(c);
                        let (pa, pb, pc) =
                            ((e - i16::from(a)).abs(), (e - i16::from(b)).abs(), (e - i16::from(c)).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                    _ => 0,
                };
                cur[i] = cur[i].wrapping_add(add);
            }
            prev[..cur.len()].copy_from_slice(&cur);
            out.extend(cur);
        }
        out
    }

    /// Merged `trailer` dictionaries; later ones override.
    pub(crate) fn trailer(&self) -> Dict {
        let mut out = Dict::new();
        let mut i = 0;
        while let Some(p) = find(self.data, b"trailer", i) {
            i = p + 7;
            let limit = find(self.data, b"trailer", i).unwrap_or(self.data.len());
            if let Some(Obj::Dict(d)) = Lexer::new(&self.data[..limit], i).object(0) {
                out.extend(d);
            }
        }
        out
    }

    /// Object numbers in ascending order (direct and packed).
    pub(crate) fn numbers(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.offsets.keys().chain(self.packed.keys()).copied().collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut n = 0;
    let flush = |g: &[u8; 5], n: usize, out: &mut Vec<u8>| {
        let v = g.iter().fold(0u64, |acc, &d| acc * 85 + u64::from(d)).min(u64::from(u32::MAX)) as u32;
        out.extend_from_slice(&v.to_be_bytes()[..n.saturating_sub(1)]);
    };
    for &b in data {
        match b {
            b'~' => break,
            b'z' if n == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group[n] = b - b'!';
                n += 1;
                if n == 5 {
                    flush(&group, 5, &mut out);
                    n = 0;
                }
            }
            _ => {}
        }
        if out.len() > MAX_STREAM {
            break;
        }
    }
    if n > 1 {
        group[n..].fill(84);
        flush(&group, n, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax() {
        let mut lx = Lexer::new(b"<< /A 12 0 R /B (a\\(b\\)\\101) /C <48 65> /D [1 -2.5 /N#20x] >>", 0);
        let Some(Obj::Dict(d)) = lx.object(0) else { panic!("dict") };
        assert!(matches!(d["A"], Obj::Ref(12)));
        assert!(matches!(&d["B"], Obj::Str(s) if s == b"a(b)A"));
        assert!(matches!(&d["C"], Obj::Str(s) if s == b"He"));
        let Obj::Arr(a) = &d["D"] else { panic!("arr") };
        assert_eq!(a[1].num(), Some(-2.5));
        assert_eq!(a[2].name(), Some("N x"));
    }

    #[test]
    fn ascii85_decodes() {
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo7~>"), b"Hello World");
    }

    #[test]
    fn deep_nesting_terminates() {
        let deep = "[".repeat(100_000);
        let mut lx = Lexer::new(deep.as_bytes(), 0);
        let _ = lx.object(0);
    }
}
