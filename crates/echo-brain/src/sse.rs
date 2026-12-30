//! Incremental Server-Sent Events parser (WHATWG "event stream" rules).
//!
//! Feed bytes in any chunking; complete events come out. Lines end in LF,
//! CR or CRLF (a CRLF split across chunks is handled).

use std::collections::VecDeque;
use std::io::{self, Read};

/// Guard against a server that never sends a line break.
const MAX_LINE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// `event:` field; `None` means the default type "message".
    pub event: Option<String>,
    /// `data:` lines joined with `\n`.
    pub data: String,
    /// Last `id:` seen (sticky across events, as in the spec).
    pub id: Option<String>,
    pub retry_ms: Option<u64>,
}

impl SseEvent {
    /// OpenAI's `data: [DONE]` end marker.
    pub fn is_done(&self) -> bool {
        self.data.trim() == "[DONE]"
    }
}

#[derive(Default)]
pub struct SseParser {
    line: Vec<u8>,
    skip_lf: bool,
    started: bool,
    event: Option<String>,
    data: String,
    has_data: bool,
    id: Option<String>,
    retry: Option<u64>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk; completed events are appended to `out`.
    pub fn push(&mut self, chunk: &[u8], out: &mut Vec<SseEvent>) {
        let mut chunk = chunk;
        if !self.started && !chunk.is_empty() {
            self.started = true;
            // Optional UTF-8 BOM at stream start (may itself be split; rare).
            if let Some(rest) = chunk.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
                chunk = rest;
            }
        }
        for &b in chunk {
            match b {
                b'\n' if self.skip_lf => self.skip_lf = false,
                b'\n' | b'\r' => {
                    self.skip_lf = b == b'\r';
                    let line = std::mem::take(&mut self.line);
                    self.process_line(&line, out);
                    // Reuse the allocation.
                    self.line = line;
                    self.line.clear();
                }
                _ => {
                    self.skip_lf = false;
                    if self.line.len() < MAX_LINE {
                        self.line.push(b);
                    }
                }
            }
        }
    }

    /// End of stream. An unterminated last line is processed; an event that
    /// was not closed by a blank line is discarded, per the spec.
    pub fn finish(&mut self, out: &mut Vec<SseEvent>) {
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.process_line(&line, out);
        }
        self.data.clear();
        self.has_data = false;
        self.event = None;
    }

    fn process_line(&mut self, line: &[u8], out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        if line[0] == b':' {
            return; // comment / keep-alive
        }
        let (name, value) = match line.iter().position(|&b| b == b':') {
            Some(i) => {
                let v = &line[i + 1..];
                (&line[..i], v.strip_prefix(b" ").unwrap_or(v))
            }
            None => (line, &line[line.len()..]),
        };
        let value = String::from_utf8_lossy(value);
        match name {
            b"event" => self.event = Some(value.into_owned()),
            b"data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(&value);
                self.has_data = true;
            }
            b"id" => {
                if !value.contains('\0') {
                    self.id = Some(value.into_owned());
                }
            }
            b"retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                self.retry = value.parse().ok();
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        if self.has_data {
            out.push(SseEvent {
                event: self.event.take(),
                data: std::mem::take(&mut self.data),
                id: self.id.clone(),
                retry_ms: self.retry.take(),
            });
        }
        self.event = None;
        self.data.clear();
        self.has_data = false;
    }
}

/// Pull-style wrapper: reads from `R` and yields events one by one.
pub struct SseReader<R: Read> {
    reader: R,
    parser: SseParser,
    pending: VecDeque<SseEvent>,
    buf: Vec<u8>,
    eof: bool,
}

impl<R: Read> SseReader<R> {
    pub fn new(reader: R) -> Self {
        Self { reader, parser: SseParser::new(), pending: VecDeque::new(), buf: vec![0; 8192], eof: false }
    }

    /// Next event, `Ok(None)` at a clean end of stream.
    pub fn next_event(&mut self) -> io::Result<Option<SseEvent>> {
        let mut tmp = Vec::new();
        loop {
            if let Some(ev) = self.pending.pop_front() {
                return Ok(Some(ev));
            }
            if self.eof {
                return Ok(None);
            }
            let n = match self.reader.read(&mut self.buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if n == 0 {
                self.eof = true;
                self.parser.finish(&mut tmp);
            } else {
                self.parser.push(&self.buf[..n], &mut tmp);
            }
            self.pending.extend(tmp.drain(..));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(bytes: &[u8], chunk: usize) -> Vec<SseEvent> {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        for c in bytes.chunks(chunk) {
            p.push(c, &mut out);
        }
        p.finish(&mut out);
        out
    }

    fn ev(event: Option<&str>, data: &str) -> SseEvent {
        SseEvent { event: event.map(str::to_string), data: data.to_string(), ..Default::default() }
    }

    #[test]
    fn simple_events_any_chunking() {
        let src = b"data: one\n\ndata: two\n\n";
        for chunk in [1, 2, 3, 5, 7, 64] {
            assert_eq!(parse_all(src, chunk), vec![ev(None, "one"), ev(None, "two")], "chunk {chunk}");
        }
    }

    #[test]
    fn multi_line_data_and_event_name() {
        let src = b"event: delta\ndata: a\ndata: b\ndata:\ndata: c\n\n";
        for chunk in [1, 4, 100] {
            assert_eq!(parse_all(src, chunk), vec![ev(Some("delta"), "a\nb\n\nc")]);
        }
    }

    #[test]
    fn crlf_cr_and_lf_mix_including_split_crlf() {
        let src = b"data: a\r\n\r\ndata: b\r\rdata: c\n\n";
        for chunk in [1, 2, 3, 8, 100] {
            assert_eq!(parse_all(src, chunk), vec![ev(None, "a"), ev(None, "b"), ev(None, "c")], "chunk {chunk}");
        }
    }

    #[test]
    fn comments_and_unknown_fields_ignored() {
        let src = b": keep-alive\nfoo: bar\ndata: x\n: another\n\n";
        assert_eq!(parse_all(src, 3), vec![ev(None, "x")]);
    }

    #[test]
    fn id_is_sticky_and_nul_rejected() {
        let src = b"id: 7\ndata: a\n\ndata: b\n\nid: bad\0\ndata: c\n\n";
        let got = parse_all(src, 1);
        assert_eq!(got[0].id.as_deref(), Some("7"));
        assert_eq!(got[1].id.as_deref(), Some("7"));
        assert_eq!(got[2].id.as_deref(), Some("7"));
    }

    #[test]
    fn retry_parsed() {
        let got = parse_all(b"retry: 1500\ndata: a\n\n", 2);
        assert_eq!(got[0].retry_ms, Some(1500));
        let got = parse_all(b"retry: soon\ndata: a\n\n", 2);
        assert_eq!(got[0].retry_ms, None);
    }

    #[test]
    fn only_one_leading_space_stripped() {
        assert_eq!(parse_all(b"data:  two\n\n", 1), vec![ev(None, " two")]);
        assert_eq!(parse_all(b"data:none\n\n", 1), vec![ev(None, "none")]);
        assert_eq!(parse_all(b"data\n\n", 1), vec![ev(None, "")]);
    }

    #[test]
    fn blank_event_without_data_is_not_dispatched() {
        assert!(parse_all(b"event: x\n\n\n\n", 1).is_empty());
        // The event name must not leak into the next event.
        assert_eq!(parse_all(b"event: x\n\ndata: y\n\n", 1), vec![ev(None, "y")]);
    }

    #[test]
    fn unterminated_event_dropped_at_eof() {
        assert!(parse_all(b"data: partial", 1).is_empty());
        assert!(parse_all(b"data: partial\n", 1).is_empty());
    }

    #[test]
    fn bom_skipped() {
        assert_eq!(parse_all(b"\xEF\xBB\xBFdata: a\n\n", 100), vec![ev(None, "a")]);
    }

    #[test]
    fn utf8_split_across_chunks() {
        let src = "data: Привіт, світе 🌍\n\n".as_bytes();
        assert_eq!(parse_all(src, 1), vec![ev(None, "Привіт, світе 🌍")]);
    }

    #[test]
    fn done_sentinel() {
        let got = parse_all(b"data: {\"a\":1}\n\ndata: [DONE]\n\n", 3);
        assert!(!got[0].is_done());
        assert!(got[1].is_done());
    }

    #[test]
    fn reader_yields_events_from_slow_source() {
        struct OneByte<'a>(&'a [u8]);
        impl Read for OneByte<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                buf[0] = self.0[0];
                self.0 = &self.0[1..];
                Ok(1)
            }
        }
        let mut r = SseReader::new(OneByte(b"data: a\n\nevent: e\ndata: b\n\n"));
        assert_eq!(r.next_event().unwrap(), Some(ev(None, "a")));
        assert_eq!(r.next_event().unwrap(), Some(ev(Some("e"), "b")));
        assert_eq!(r.next_event().unwrap(), None);
        assert_eq!(r.next_event().unwrap(), None);
    }
}
