//! Box layout of a parsed formula. Every box sits on a baseline; y grows downwards.

use crate::canvas::Canvas;
use crate::geom::{Color, Point};
use echo_core::math::{Align, Class, Node};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item {
    Glyph { text: String, x: f32, y: f32, size: f32, y_scale: f32 },
    Line { a: Point, b: Point, width: f32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MathBox {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub items: Vec<Item>,
}

impl MathBox {
    fn space(width: f32) -> MathBox {
        MathBox { width, ..MathBox::default() }
    }

    /// Places `child` with its baseline origin at (x, dy) and grows the extents to hold it.
    fn put(&mut self, child: MathBox, x: f32, dy: f32) {
        self.ascent = self.ascent.max(child.ascent - dy);
        self.descent = self.descent.max(child.descent + dy);
        self.width = self.width.max(x + child.width);
        self.items.extend(child.items.into_iter().map(|item| match item {
            Item::Glyph { text, x: gx, y, size, y_scale } => Item::Glyph { text, x: gx + x, y: y + dy, size, y_scale },
            Item::Line { a, b, width } => {
                Item::Line { a: Point::new(a.x + x, a.y + dy), b: Point::new(b.x + x, b.y + dy), width }
            }
        }));
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32) {
        for (x, y) in [a, b] {
            self.ascent = self.ascent.max(width * 0.5 - y);
            self.descent = self.descent.max(y + width * 0.5);
            self.width = self.width.max(x);
        }
        self.items.push(Item::Line { a: Point::new(a.0, a.1), b: Point::new(b.0, b.1), width });
    }

    pub fn paint(&self, origin: Point, color: Color, mut emit: impl FnMut(Painted)) {
        for item in &self.items {
            emit(match item {
                Item::Glyph { text, x, y, size, y_scale } => Painted::Glyph {
                    text: text.clone(),
                    origin: Point::new(origin.x + x, origin.y + y),
                    size: *size,
                    y_scale: *y_scale,
                    color,
                },
                Item::Line { a, b, width } => Painted::Line {
                    a: Point::new(origin.x + a.x, origin.y + a.y),
                    b: Point::new(origin.x + b.x, origin.y + b.y),
                    width: *width,
                    color,
                },
            });
        }
    }
}

pub(crate) enum Painted {
    Glyph { text: String, origin: Point, size: f32, y_scale: f32, color: Color },
    Line { a: Point, b: Point, width: f32, color: Color },
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    /// Full-size fractions and limits above/below operators.
    display: bool,
    /// Scripts are set tight.
    script: bool,
}

const MIN_SIZE: f32 = 8.0;

impl Style {
    fn smaller(self, factor: f32) -> Style {
        Style { size: (self.size * factor).max(MIN_SIZE), display: false, script: true }
    }

    /// Height of the math axis (fraction bars, operator centres) above the baseline.
    fn axis(self) -> f32 {
        self.size * 0.27
    }

    fn rule(self) -> f32 {
        (self.size * 0.065).max(1.0)
    }
}

pub(crate) fn layout(node: &Node, size: f32, display: bool, canvas: &mut dyn Canvas) -> MathBox {
    lay(node, Style { size, display, script: false }, canvas)
}

fn glyph(text: &str, size: f32, canvas: &mut dyn Canvas) -> MathBox {
    let m = canvas.measure_math(text, size);
    MathBox {
        width: m.width,
        ascent: m.ascent,
        descent: m.descent,
        items: vec![Item::Glyph { text: text.to_string(), x: 0.0, y: 0.0, size, y_scale: 1.0 }],
    }
}

/// A glyph stretched vertically to span `top..bottom`.
fn stretched(c: char, top: f32, bottom: f32, size: f32, canvas: &mut dyn Canvas) -> MathBox {
    let text = c.to_string();
    let m = canvas.measure_math(&text, size);
    let y_scale = (bottom - top) / (m.ascent + m.descent).max(1.0);
    let y = top + m.ascent * y_scale;
    MathBox {
        width: m.width,
        ascent: -top,
        descent: bottom,
        items: vec![Item::Glyph { text, x: 0.0, y, size, y_scale }],
    }
}

fn class_of(node: &Node) -> Option<Class> {
    match node {
        Node::Sym { class, .. } => Some(*class),
        Node::BigOp { .. } => Some(Class::Op),
        Node::Script { base, .. } => class_of(base),
        Node::Space(_) => None,
        _ => Some(Class::Ord),
    }
}

/// Space between two neighbours, in em (TeX's thin, medium and thick).
fn gap(prev: Class, next: Class) -> f32 {
    use Class::*;
    match (prev, next) {
        (_, Rel) if prev != Rel && prev != Open => 0.27,
        (Rel, _) if next != Close && next != Punct => 0.27,
        (Bin, _) | (_, Bin) => 0.2,
        (Punct, _) => 0.17,
        (Op, Open) => 0.0,
        (Op, _) => 0.17,
        (Ord | Close, Op) => 0.17,
        _ => 0.0,
    }
}

fn row(nodes: &[Node], st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let mut out = MathBox::default();
    let mut x = 0.0;
    let mut prev: Option<Class> = None;
    for (i, node) in nodes.iter().enumerate() {
        let mut class = class_of(node);
        // A leading or doubled operator is a sign: `-x`, `= -1`.
        if class == Some(Class::Bin) {
            let binary_before = matches!(prev, Some(Class::Ord | Class::Close));
            let has_next = nodes.get(i + 1).is_some();
            if !binary_before || !has_next {
                class = Some(Class::Ord);
            }
        }
        if let (Some(p), Some(n)) = (prev, class) {
            if !st.script {
                x += gap(p, n) * st.size;
            }
        }
        let b = lay(node, st, canvas);
        let w = b.width;
        out.put(b, x, 0.0);
        x += w;
        if class.is_some() {
            prev = class;
        }
    }
    out.width = x;
    out
}

fn lay(node: &Node, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    match node {
        Node::Row(nodes) => row(nodes, st, canvas),
        Node::Sym { text, .. } => glyph(text, st.size, canvas),
        Node::Space(em) => MathBox::space(em * st.size),
        Node::Frac { num, den, bar } => fraction(num, den, *bar, st, canvas),
        Node::Sqrt { index, body } => root(index.as_deref(), body, st, canvas),
        Node::BigOp { glyph: c, .. } => big_op(*c, st, canvas),
        Node::Script { base, sub, sup } => script(base, sub.as_deref(), sup.as_deref(), st, canvas),
        Node::Fenced { left, right, body } => fenced(*left, *right, body, st, canvas),
        Node::Table { rows, align } => table(rows, *align, st, canvas),
        Node::Accent { accent, body } => accented(accent, body, st, canvas),
    }
}

fn fraction(num: &Node, den: &Node, bar: bool, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let inner = if st.display {
        Style { display: false, ..st }
    } else {
        Style { size: (st.size * 0.8).max(MIN_SIZE), display: false, script: st.script }
    };
    let n = lay(num, inner, canvas);
    let d = lay(den, inner, canvas);
    let pad = st.size * 0.12;
    let width = n.width.max(d.width) + pad * 2.0;
    let gap = st.size * 0.16 + st.rule() * 0.5;
    let axis = st.axis();
    let mut out = MathBox::default();
    let (nx, ny) = ((width - n.width) * 0.5, -axis - gap - n.descent);
    let (dx, dy) = ((width - d.width) * 0.5, -axis + gap + d.ascent);
    out.put(n, nx, ny);
    out.put(d, dx, dy);
    if bar {
        out.line((pad * 0.3, -axis), (width - pad * 0.3, -axis), st.rule());
    }
    out.width = width;
    out
}

fn root(index: Option<&Node>, body: &Node, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let b = lay(body, st, canvas);
    let s = st.size;
    let top = -(b.ascent.max(s * 0.55) + s * 0.18);
    let bottom = b.descent.max(s * 0.08);
    let mid = bottom - (bottom - top) * 0.45;
    let index = index.map(|i| lay(i, st.smaller(0.6), canvas));
    let lead = index.as_ref().map_or(0.0, |i| (i.width - s * 0.22).max(0.0));
    let w = st.rule();
    let mut out = MathBox::default();
    out.line((lead, mid + s * 0.07), (lead + s * 0.13, mid), w);
    out.line((lead + s * 0.13, mid), (lead + s * 0.3, bottom), w * 1.6);
    out.line((lead + s * 0.3, bottom), (lead + s * 0.55, top), w);
    let body_x = lead + s * 0.63;
    let end = body_x + b.width + s * 0.08;
    out.line((lead + s * 0.55, top), (end, top), w);
    out.put(b, body_x, 0.0);
    if let Some(i) = index {
        let y = mid - s * 0.12 - i.descent;
        out.put(i, 0.0, y);
    }
    out.width = end + s * 0.05;
    out
}

fn big_op(c: char, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let size = st.size * if st.display { 1.45 } else { 1.05 };
    let g = glyph(c.encode_utf8(&mut [0; 4]), size, canvas);
    // Centre the sign on the axis, whatever its own baseline is.
    let dy = -st.axis() + (g.ascent - g.descent) * 0.5;
    let (width, ascent, descent) = (g.width, g.ascent - dy, g.descent + dy);
    let mut out = MathBox::default();
    out.put(g, 0.0, dy);
    MathBox { width, ascent, descent, items: out.items }
}

fn script(base: &Node, sub: Option<&Node>, sup: Option<&Node>, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let limits = st.display
        && match base {
            Node::BigOp { limits, .. } => *limits,
            Node::Sym { class: Class::Op, .. } => takes_limits(base),
            _ => false,
        };
    let b = lay(base, st, canvas);
    let small = st.smaller(0.72);
    let sub = sub.map(|n| lay(n, small, canvas));
    // The prime glyph is already small and raised: it sits on the baseline at full size.
    let prime = matches!(sup, Some(Node::Sym { text, .. }) if text.starts_with('′'));
    let sup = sup.map(|n| lay(n, if prime { st } else { small }, canvas));
    if sub.is_none() && sup.is_none() {
        return b;
    }
    let s = st.size;
    let mut out = MathBox::default();
    if limits {
        let width = [sub.as_ref(), sup.as_ref()].iter().flatten().fold(b.width, |w, m| w.max(m.width));
        let (bw, ba, bd) = (b.width, b.ascent, b.descent);
        out.put(b, (width - bw) * 0.5, 0.0);
        if let Some(m) = sup {
            let (x, y) = ((width - m.width) * 0.5, -ba - s * 0.12 - m.descent);
            out.put(m, x, y);
        }
        if let Some(m) = sub {
            let (x, y) = ((width - m.width) * 0.5, bd + s * 0.14 + m.ascent);
            out.put(m, x, y);
        }
        out.width = width;
        return out;
    }
    let (bw, ba, bd) = (b.width, b.ascent, b.descent);
    out.put(b, 0.0, 0.0);
    let mut up = sup.as_ref().map_or(0.0, |m| (ba - m.ascent * 0.55).max(s * 0.38).max(m.descent + s * 0.12));
    if prime {
        up = 0.0;
    }
    let mut down = sub.as_ref().map_or(0.0, |m| (bd + s * 0.05).max(s * 0.18).max(m.ascent - s * 0.45));
    if let (Some(u), Some(d), false) = (&sup, &sub, prime) {
        let clash = s * 0.1 - ((up - u.descent) + (down - d.ascent));
        if clash > 0.0 {
            up += clash * 0.5;
            down += clash * 0.5;
        }
    }
    let x = bw + s * 0.04;
    let mut end = x;
    if let Some(m) = sup {
        end = end.max(x + m.width);
        out.put(m, x, -up);
    }
    if let Some(m) = sub {
        end = end.max(x + m.width);
        out.put(m, x, down);
    }
    out.width = end + s * 0.02;
    out
}

fn takes_limits(base: &Node) -> bool {
    let Node::Sym { text, .. } = base else { return false };
    matches!(text.as_str(), "lim" | "max" | "min" | "sup" | "inf" | "lim sup" | "lim inf" | "det" | "gcd")
}

fn fenced(left: Option<char>, right: Option<char>, body: &Node, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let b = lay(body, st, canvas);
    let axis = st.axis();
    let half = (b.ascent - axis).max(b.descent + axis) + st.size * 0.06;
    let side = |c: char, canvas: &mut dyn Canvas| {
        if half * 2.0 <= st.size * 1.1 {
            glyph(c.encode_utf8(&mut [0; 4]), st.size, canvas)
        } else {
            stretched(c, -axis - half, -axis + half, st.size, canvas)
        }
    };
    let mut out = MathBox::default();
    let mut x = 0.0;
    if let Some(c) = left {
        let g = side(c, canvas);
        let w = g.width;
        out.put(g, x, 0.0);
        x += w + st.size * 0.05;
    }
    let w = b.width;
    out.put(b, x, 0.0);
    x += w;
    if let Some(c) = right {
        let g = side(c, canvas);
        x += st.size * 0.05;
        let w = g.width;
        out.put(g, x, 0.0);
        x += w;
    }
    out.width = x;
    out
}

fn table(rows: &[Vec<Node>], align: Align, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let cell_style = if align == Align::Pairs { st } else { Style { display: false, ..st } };
    let cells: Vec<Vec<MathBox>> =
        rows.iter().map(|r| r.iter().map(|c| lay(c, cell_style, canvas)).collect()).collect();
    let cols = cells.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0.0f32; cols];
    for row in &cells {
        for (i, c) in row.iter().enumerate() {
            widths[i] = widths[i].max(c.width);
        }
    }
    let s = st.size;
    let col_gap = |i: usize| match align {
        Align::Pairs if i % 2 == 1 => 0.0,
        Align::Pairs => s,
        _ => s * 0.8,
    };
    // Rows keep at least a text line's height so short cells do not crowd.
    let extents: Vec<(f32, f32)> = cells
        .iter()
        .map(|r| {
            let a = r.iter().fold(s * 0.72, |a, c| a.max(c.ascent));
            let d = r.iter().fold(s * 0.24, |d, c| d.max(c.descent));
            (a, d)
        })
        .collect();
    let row_gap = s * 0.28;
    let total: f32 = extents.iter().map(|(a, d)| a + d).sum::<f32>() + row_gap * rows.len().saturating_sub(1) as f32;
    let mut y = -st.axis() - total * 0.5;
    let mut out = MathBox::default();
    let mut width = 0.0f32;
    for (row, (a, d)) in cells.into_iter().zip(extents) {
        let mut x = 0.0;
        for (i, cell) in row.into_iter().enumerate() {
            if i > 0 {
                x += col_gap(i);
            }
            let slack = widths[i] - cell.width;
            let dx = match align {
                Align::Center => slack * 0.5,
                Align::Left => 0.0,
                Align::Pairs if i % 2 == 0 => slack,
                Align::Pairs => 0.0,
            };
            out.put(cell, x + dx, y + a);
            x += widths[i];
        }
        width = width.max(x);
        y += a + d + row_gap;
    }
    out.width = width;
    out.ascent = out.ascent.max(total * 0.5 + st.axis());
    out.descent = out.descent.max(total * 0.5 - st.axis());
    out
}

fn accented(accent: &str, body: &Node, st: Style, canvas: &mut dyn Canvas) -> MathBox {
    let b = lay(body, st, canvas);
    let s = st.size;
    let (w, t) = (b.width, st.rule());
    let under = b.descent + s * 0.12;
    // Just above the ink; the italic slant moves marks a little to the right.
    let y = -(b.ascent + s * 0.14);
    let cx = w * 0.5 + s * 0.04;
    let half = (w * 0.5).min(s * 0.28);
    let mut out = MathBox::default();
    out.put(b, 0.0, 0.0);
    match accent {
        "bar" => out.line((s * 0.06, y), (w, y), t),
        "underline" => out.line((0.0, under), (w, under), t),
        "vec" => {
            let (from, to) = (s * 0.06, w.max(s * 0.45) + s * 0.04);
            out.line((from, y), (to, y), t);
            out.line((to - s * 0.16, y - s * 0.1), (to, y), t);
            out.line((to - s * 0.16, y + s * 0.1), (to, y), t);
        }
        "hat" => {
            out.line((cx - half, y), (cx, y - s * 0.16), t);
            out.line((cx, y - s * 0.16), (cx + half, y), t);
        }
        "tilde" => {
            let step = half * 0.5;
            let dy = s * 0.07;
            out.line((cx - half, y), (cx - step, y - dy), t);
            out.line((cx - step, y - dy), (cx + step, y), t);
            out.line((cx + step, y), (cx + half, y - dy), t);
        }
        _ => {
            let dot = (s * 0.12).max(1.5);
            let centres: &[f32] = if accent == "ddot" { &[-0.13, 0.13] } else { &[0.0] };
            for off in centres {
                let x = cx + off * s;
                out.line((x - dot * 0.5, y), (x + dot * 0.5, y), dot);
            }
        }
    }
    out.width = w;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::RecordingCanvas;
    use echo_core::math::{chat_formulas, parse};

    fn boxed(tex: &str, display: bool) -> MathBox {
        layout(&parse(tex).unwrap(), 20.0, display, &mut RecordingCanvas::new())
    }

    fn glyph_at(b: &MathBox, want: &str) -> (f32, f32, f32) {
        b.items
            .iter()
            .find_map(|i| match i {
                Item::Glyph { text, x, y, size, .. } if text == want => Some((*x, *y, *size)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {want:?} in {:?}", b.items))
    }

    #[test]
    fn fraction_stacks_around_a_bar() {
        let b = boxed(r"\frac{1}{2}", true);
        let (_, num_y, _) = glyph_at(&b, "1");
        let (_, den_y, _) = glyph_at(&b, "2");
        let bar = b.items.iter().find_map(|i| match i {
            Item::Line { a, .. } => Some(a.y),
            _ => None,
        });
        let bar = bar.unwrap();
        assert!(num_y < bar && bar < den_y);
        assert!(b.ascent > 20.0 && b.descent > 5.0);
    }

    #[test]
    fn scripts_shrink_and_move_off_the_baseline() {
        let b = boxed("x_i^2", false);
        let (xx, _, base) = glyph_at(&b, "𝑥");
        let (sx, sup_y, small) = glyph_at(&b, "2");
        let (_, sub_y, _) = glyph_at(&b, "𝑖");
        assert!(sup_y < 0.0 && sub_y > 0.0 && small < base && sx > xx);
    }

    #[test]
    fn sum_limits_go_above_and_below_only_in_display_style() {
        let shown = boxed(r"\sum_{i}^{n}", true);
        let inline = boxed(r"\sum_{i}^{n}", false);
        let sum_x = glyph_at(&shown, "∑").0;
        assert!(glyph_at(&shown, "𝑛").0 < sum_x + 20.0 && glyph_at(&shown, "𝑛").1 < -10.0);
        assert!(glyph_at(&inline, "𝑛").0 > glyph_at(&inline, "∑").0 + 5.0);
    }

    #[test]
    fn tall_delimiters_and_matrices_stretch() {
        let b = boxed(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", true);
        let stretched = b.items.iter().filter(|i| matches!(i, Item::Glyph { y_scale, .. } if *y_scale > 1.5)).count();
        assert_eq!(stretched, 2);
        assert!(glyph_at(&b, "𝑎").1 < glyph_at(&b, "𝑐").1);
        assert!(glyph_at(&b, "𝑎").0 < glyph_at(&b, "𝑏").0);
    }

    #[test]
    fn every_fixture_formula_has_finite_extents() {
        for (name, tex) in chat_formulas() {
            let b = boxed(tex, true);
            assert!(b.width > 0.0 && b.width.is_finite() && b.ascent > 0.0, "{name}");
            assert!(b.descent >= 0.0 && b.ascent + b.descent < 200.0, "{name}");
        }
    }
}
