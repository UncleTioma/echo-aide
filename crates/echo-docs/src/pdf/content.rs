//! Page content interpreter and reading-order assembly.

use super::font::Font;
use super::obj::{find, Dict, Lexer, Obj, Pdf};
use crate::types::MAX_TEXT_BYTES;
use std::collections::HashMap;
use std::rc::Rc;

const MAX_OPS: usize = 3_000_000;
const MAX_RUNS: usize = 200_000;
const MAX_FORM_DEPTH: usize = 4;

type Matrix = [f64; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(m: &Matrix, n: &Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Rc<Font>,
    size: f64,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
}

/// One piece of shown text in page coordinates.
struct Run {
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    text: String,
}

pub(crate) struct Interp<'p, 'a> {
    pdf: &'p Pdf<'a>,
    /// Fonts shared between pages, by object number.
    fonts: &'p mut HashMap<u32, Rc<Font>>,
    runs: Vec<Run>,
    ops: usize,
    text_bytes: usize,
    pub unreadable_font: bool,
    pub cut: bool,
}

impl<'p, 'a> Interp<'p, 'a> {
    pub(crate) fn new(pdf: &'p Pdf<'a>, fonts: &'p mut HashMap<u32, Rc<Font>>) -> Self {
        Interp { pdf, fonts, runs: Vec::new(), ops: 0, text_bytes: 0, unreadable_font: false, cut: false }
    }

    fn font(&mut self, resources: &Dict, name: &str) -> Rc<Font> {
        let fonts = self.pdf.key(resources, "Font");
        let Some(entry) = fonts.dict().and_then(|f| f.get(name)) else {
            return Rc::new(Font::fallback());
        };
        let number = match entry {
            Obj::Ref(n) => Some(*n),
            _ => None,
        };
        if let Some(f) = number.and_then(|n| self.fonts.get(&n)) {
            return f.clone();
        }
        let obj = self.pdf.resolve(entry);
        let font = Rc::new(obj.dict().map_or_else(Font::fallback, |d| Font::load(self.pdf, d)));
        if let Some(n) = number {
            self.fonts.insert(n, font.clone());
        }
        font
    }

    pub(crate) fn run(&mut self, content: &[u8], resources: &Dict) {
        let state = State {
            ctm: IDENTITY,
            font: Rc::new(Font::fallback()),
            size: 1.0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        };
        self.execute(content, resources, state, 0);
    }

    fn execute(&mut self, content: &[u8], resources: &Dict, mut gs: State, depth: usize) {
        let mut lx = Lexer::new(content, 0);
        let mut stack: Vec<State> = Vec::new();
        let mut args: Vec<Obj> = Vec::new();
        let (mut tm, mut tlm) = (IDENTITY, IDENTITY);
        while let Some(o) = lx.object(0) {
            let op = match o {
                Obj::Op(op) => op,
                other => {
                    if args.len() < 64 {
                        args.push(other);
                    }
                    continue;
                }
            };
            self.ops += 1;
            if self.ops > MAX_OPS || self.runs.len() > MAX_RUNS || self.text_bytes > MAX_TEXT_BYTES {
                self.cut = true;
                return;
            }
            // Operands counted from the end: `n(0)` is the last one.
            let n = |back: usize| {
                args.len().checked_sub(back + 1).and_then(|i| args[i].num()).filter(|v| v.is_finite()).unwrap_or(0.0)
            };
            let matrix = || [n(5), n(4), n(3), n(2), n(1), n(0)];
            let move_line = |tlm: &mut Matrix, tx: f64, ty: f64| {
                *tlm = mul(&[1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                *tlm
            };
            match op.as_str() {
                "q" => {
                    if stack.len() < 256 {
                        stack.push(gs.clone());
                    }
                }
                "Q" => {
                    if let Some(s) = stack.pop() {
                        gs = s;
                    }
                }
                "cm" => gs.ctm = mul(&matrix(), &gs.ctm),
                "BT" => (tm, tlm) = (IDENTITY, IDENTITY),
                "Tf" => {
                    gs.size = n(0);
                    let name = args.len().checked_sub(2).and_then(|i| args[i].name()).unwrap_or("");
                    gs.font = self.font(resources, name);
                }
                "Tc" => gs.char_space = n(0),
                "Tw" => gs.word_space = n(0),
                "Tz" => gs.scale = n(0) / 100.0,
                "TL" => gs.leading = n(0),
                "Ts" => gs.rise = n(0),
                "Td" => tm = move_line(&mut tlm, n(1), n(0)),
                "TD" => {
                    gs.leading = -n(0);
                    tm = move_line(&mut tlm, n(1), n(0));
                }
                "Tm" => (tm, tlm) = (matrix(), matrix()),
                "T*" => tm = move_line(&mut tlm, 0.0, -gs.leading),
                "Tj" | "'" | "\"" | "TJ" => {
                    if op == "\"" {
                        gs.word_space = n(2);
                        gs.char_space = n(1);
                    }
                    if op == "'" || op == "\"" {
                        tm = move_line(&mut tlm, 0.0, -gs.leading);
                    }
                    if let Some(a) = args.last() {
                        self.show(&gs, &mut tm, a);
                    }
                }
                "Do" => {
                    if let Some(name) = args.last().and_then(Obj::name) {
                        self.form(resources, name, &gs, depth);
                    }
                }
                // Inline image: binary data would confuse the lexer.
                "ID" => {
                    let mut i = lx.pos;
                    loop {
                        let Some(p) = find(content, b"EI", i) else {
                            return;
                        };
                        let after = content.get(p + 2);
                        if p > 0 && content[p - 1].is_ascii_whitespace() && after.is_none_or(u8::is_ascii_whitespace) {
                            lx.pos = p + 2;
                            break;
                        }
                        i = p + 2;
                    }
                }
                _ => {}
            }
            args.clear();
        }
    }

    fn form(&mut self, resources: &Dict, name: &str, gs: &State, depth: usize) {
        if depth >= MAX_FORM_DEPTH {
            return;
        }
        let xobjects = self.pdf.key(resources, "XObject");
        let Some(entry) = xobjects.dict().and_then(|x| x.get(name)) else {
            return;
        };
        let obj = self.pdf.resolve(entry);
        let Some(d) = obj.dict() else { return };
        if self.pdf.key(d, "Subtype").name() != Some("Form") {
            return;
        }
        let Some(data) = self.pdf.stream_data(&obj) else {
            return;
        };
        let mut inner = gs.clone();
        if let Obj::Arr(m) = &*self.pdf.key(d, "Matrix") {
            let v: Vec<f64> = m.iter().filter_map(|o| self.pdf.resolve_num(o)).collect();
            if let Ok(m) = <Matrix>::try_from(v) {
                inner.ctm = mul(&m, &inner.ctm);
            }
        }
        let own = self.pdf.key(d, "Resources");
        self.execute(&data, own.dict().unwrap_or(resources), inner, depth + 1);
    }

    /// Shows a string (`Tj`) or an array of strings and kerning numbers (`TJ`).
    fn show(&mut self, gs: &State, tm: &mut Matrix, arg: &Obj) {
        if gs.font.unreadable() {
            self.unreadable_font = true;
        }
        let start = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, gs.rise], &mul(tm, &gs.ctm));
        let mut text = String::new();
        let mut advance = 0.0;
        let single;
        let items: &[Obj] = match arg {
            Obj::Arr(a) => a,
            other => {
                single = [other.clone()];
                &single
            }
        };
        for item in items {
            match item {
                Obj::Num(k) => {
                    advance -= k / 1000.0 * gs.size * gs.scale;
                    // A large negative kern is how many writers encode a space.
                    if *k < -180.0 && !text.is_empty() && !text.ends_with(' ') {
                        text.push(' ');
                    }
                }
                Obj::Str(s) => {
                    let step = if gs.font.two_byte() { 2 } else { 1 };
                    for code in s.chunks(step) {
                        // A CMap can map one code to many characters.
                        if self.text_bytes + text.len() > MAX_TEXT_BYTES {
                            self.cut = true;
                            break;
                        }
                        let code = code.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b));
                        gs.font.text(code, &mut text);
                        let word = if step == 1 && code == 32 { gs.word_space } else { 0.0 };
                        advance += (gs.font.width(code) / 1000.0 * gs.size + gs.char_space + word) * gs.scale;
                    }
                }
                _ => {}
            }
        }
        *tm = mul(&[1.0, 0.0, 0.0, 1.0, advance, 0.0], tm);
        if text.is_empty() {
            return;
        }
        self.text_bytes += text.len();
        let x_scale = start[0].hypot(start[1]);
        let size = (gs.size * start[2].hypot(start[3])).abs();
        let (x0, y) = (start[4], start[5]);
        let x1 = x0 + advance * x_scale;
        if [x0, x1, y, size].iter().all(|v| v.is_finite()) {
            self.runs.push(Run { x0, x1, y, size: if size > 0.0 { size } else { 1.0 }, text });
        }
    }

    /// Lines top to bottom, runs left to right; a blank line marks a paragraph gap.
    pub(crate) fn layout(mut self) -> String {
        self.runs.sort_by(|a, b| b.y.total_cmp(&a.y));
        let mut out = String::new();
        let mut rest = &mut self.runs[..];
        let mut previous: Option<(f64, f64)> = None; // baseline, size
        while !rest.is_empty() {
            let (y, size) = (rest[0].y, rest[0].size);
            let len = rest.iter().position(|r| y - r.y > 0.5 * size.min(r.size).max(1.0)).unwrap_or(rest.len());
            let (line, tail) = rest.split_at_mut(len);
            rest = tail;
            line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            let mut s = String::new();
            let mut end: Option<f64> = None;
            for r in line.iter() {
                if let Some(end) = end {
                    if r.x0 - end > 0.15 * r.size && !s.ends_with(' ') && !r.text.starts_with(' ') {
                        s.push(' ');
                    }
                }
                s.push_str(&r.text);
                end = Some(r.x1);
            }
            let s = s.trim();
            if s.is_empty() {
                continue;
            }
            if let Some((py, ps)) = previous {
                out.push('\n');
                if py - y > 1.8 * ps.max(size) {
                    out.push('\n');
                }
            }
            out.push_str(s);
            previous = Some((y, size));
        }
        out
    }
}
