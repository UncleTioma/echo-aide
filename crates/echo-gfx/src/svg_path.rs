//! SVG path data (`d` attribute) into absolute segments, for single-colour icons.

pub type P = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move(P),
    Line(P),
    Cubic(P, P, P),
    Quad(P, P),
    Arc { radius: P, rotation: f32, large: bool, sweep: bool, to: P },
    Close,
}

struct Scanner<'a> {
    b: &'a [u8],
    i: usize,
}

impl Scanner<'_> {
    fn skip(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.b.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }

    fn digits(&mut self) {
        while self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
    }

    /// One number. A second dot or a sign starts the next one: `.079-.2307` is two.
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
            self.i += 1;
        }
        self.digits();
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            self.digits();
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.digits();
            } else {
                self.i = mark;
            }
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }

    /// Arc flags are single digits that may touch what follows: `00-.5`.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.b.get(self.i)?;
        matches!(c, b'0' | b'1').then(|| {
            self.i += 1;
            c == b'1'
        })
    }

    fn point(&mut self, base: P) -> Option<P> {
        let x = self.number()?;
        let y = self.number()?;
        Some((base.0 + x, base.1 + y))
    }
}

/// Parsing stops at the first thing it does not understand, as browsers do.
pub fn parse(d: &str) -> Vec<Segment> {
    let mut s = Scanner { b: d.as_bytes(), i: 0 };
    let mut out = Vec::new();
    let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
    // Second control point of the last cubic, control point of the last quadratic.
    let (mut cubic, mut quad): (Option<P>, Option<P>) = (None, None);
    let mut command = 0u8;
    loop {
        s.skip();
        if s.i >= s.b.len() {
            break;
        }
        match s.command() {
            Some(c) => command = c,
            // Implicit repeat; after a move it continues as lines.
            None => match command {
                b'M' => command = b'L',
                b'm' => command = b'l',
                0 | b'Z' | b'z' => break,
                _ => {}
            },
        }
        let base = if command.is_ascii_lowercase() { at } else { (0.0, 0.0) };
        let reflect = |c: Option<P>| c.map_or(at, |c| (2.0 * at.0 - c.0, 2.0 * at.1 - c.1));
        let (mut next_cubic, mut next_quad) = (None, None);
        let segment = (|| {
            Some(match command.to_ascii_uppercase() {
                b'M' => Segment::Move(s.point(base)?),
                b'L' => Segment::Line(s.point(base)?),
                b'H' => Segment::Line((base.0 + s.number()?, at.1)),
                b'V' => Segment::Line((at.0, base.1 + s.number()?)),
                b'C' => {
                    let (a, b, to) = (s.point(base)?, s.point(base)?, s.point(base)?);
                    next_cubic = Some(b);
                    Segment::Cubic(a, b, to)
                }
                b'S' => {
                    let a = reflect(cubic);
                    let (b, to) = (s.point(base)?, s.point(base)?);
                    next_cubic = Some(b);
                    Segment::Cubic(a, b, to)
                }
                b'Q' => {
                    let (c, to) = (s.point(base)?, s.point(base)?);
                    next_quad = Some(c);
                    Segment::Quad(c, to)
                }
                b'T' => {
                    let c = reflect(quad);
                    next_quad = Some(c);
                    Segment::Quad(c, s.point(base)?)
                }
                b'A' => {
                    let radius = (s.number()?.abs(), s.number()?.abs());
                    let rotation = s.number()?;
                    let (large, sweep) = (s.flag()?, s.flag()?);
                    Segment::Arc { radius, rotation, large, sweep, to: s.point(base)? }
                }
                b'Z' => Segment::Close,
                _ => return None,
            })
        })();
        let Some(segment) = segment else { break };
        (cubic, quad) = (next_cubic, next_quad);
        match segment {
            Segment::Move(p) => (at, start) = (p, p),
            Segment::Line(p) | Segment::Cubic(_, _, p) | Segment::Quad(_, p) | Segment::Arc { to: p, .. } => at = p,
            Segment::Close => at = start,
        }
        out.push(segment);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Segment::*;
    use super::*;

    #[test]
    fn numbers_may_touch() {
        assert_eq!(parse("m4 4 .079-.2307"), [Move((4.0, 4.0)), Line((4.079, 4.0 - 0.2307))]);
        assert_eq!(parse("M1.5.5-1-2"), [Move((1.5, 0.5)), Line((-1.0, -2.0))]);
        assert_eq!(parse("M1e1,2E-1"), [Move((10.0, 0.2))]);
    }

    #[test]
    fn relative_shorthands_and_close() {
        let got = parse("M10 10h5v5H0V0zl1 1");
        let want = [
            Move((10.0, 10.0)),
            Line((15.0, 10.0)),
            Line((15.0, 15.0)),
            Line((0.0, 15.0)),
            Line((0.0, 0.0)),
            Close,
            // Relative to the start of the closed figure.
            Line((11.0, 11.0)),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn smooth_curves_mirror_the_last_control() {
        let got = parse("M0 0C1 1 2 2 4 0s3 1 4 0");
        assert_eq!(got[2], Cubic((6.0, -2.0), (7.0, 1.0), (8.0, 0.0)));
        let got = parse("M0 0Q2 2 4 0T8 0");
        assert_eq!(got[2], Quad((6.0, -2.0), (8.0, 0.0)));
    }

    #[test]
    fn arcs_with_packed_flags() {
        let got = parse("M5 5a5.98 5.98 0 00-.5157-4.9108");
        let to = (5.0 - 0.5157, 5.0 - 4.9108);
        assert_eq!(got[1], Arc { radius: (5.98, 5.98), rotation: 0.0, large: false, sweep: false, to });
    }

    #[test]
    fn garbage_ends_the_path() {
        assert_eq!(parse("M1 1 L2 x"), [Move((1.0, 1.0))]);
        assert!(parse("12 3").is_empty());
    }
}
