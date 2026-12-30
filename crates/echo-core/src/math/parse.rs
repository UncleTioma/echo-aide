use super::symbols;

/// Longer or deeper input is shown as code: it would not fit a chat line and could overflow the stack.
const MAX_LEN: usize = 2000;
const MAX_DEPTH: usize = 24;

/// How a symbol is spaced from its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Ord,
    Bin,
    Rel,
    Punct,
    Open,
    Close,
    /// Function name such as `sin`.
    Op,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Center,
    Left,
    /// `aligned`: columns alternate right and left.
    Pairs,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Row(Vec<Node>),
    Sym {
        text: String,
        class: Class,
    },
    /// Width in em.
    Space(f32),
    Frac {
        num: Box<Node>,
        den: Box<Node>,
        bar: bool,
    },
    Sqrt {
        index: Option<Box<Node>>,
        body: Box<Node>,
    },
    BigOp {
        glyph: char,
        limits: bool,
    },
    Script {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
    /// Stretchy delimiters; `None` is an invisible side.
    Fenced {
        left: Option<char>,
        right: Option<char>,
        body: Box<Node>,
    },
    Table {
        rows: Vec<Vec<Node>>,
        align: Align,
    },
    Accent {
        accent: &'static str,
        body: Box<Node>,
    },
}

impl Node {
    fn empty() -> Node {
        Node::Row(Vec::new())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

fn bad<T>(what: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(what.into()))
}

#[derive(Clone, Copy, PartialEq)]
enum Font {
    Italic,
    Roman,
    Bold,
    Blackboard,
    Script,
}

/// What ended a row.
#[derive(Debug, PartialEq)]
enum Stop {
    Eof,
    Brace,
    Bracket,
    Right,
    End(String),
    Cell,
    Line,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

pub fn parse(tex: &str) -> Result<Node, Unsupported> {
    if tex.len() > MAX_LEN {
        return bad("too long");
    }
    let mut p = Parser { chars: tex.chars().collect(), pos: 0, depth: 0 };
    let (nodes, stop) = p.row(Font::Italic, false)?;
    // Bare `&` / `\\` lines (without an environment) are common in display blocks.
    if stop != Stop::Eof {
        return bad(format!("unexpected {stop:?}"));
    }
    if nodes.is_empty() {
        return bad("empty");
    }
    Ok(Node::Row(nodes))
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        self.pos += usize::from(c.is_some());
        c
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    /// After a backslash: a run of letters, or one other character.
    fn command_name(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.pos += 1;
        }
        if self.pos == start {
            return self.next().map(String::from).unwrap_or_default();
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn row(&mut self, font: Font, in_bracket: bool) -> Result<(Vec<Node>, Stop), Unsupported> {
        let mut out: Vec<Node> = Vec::new();
        loop {
            self.skip_space();
            let Some(c) = self.peek() else { return Ok((out, Stop::Eof)) };
            match c {
                '}' => {
                    self.pos += 1;
                    return Ok((out, Stop::Brace));
                }
                ']' if in_bracket => {
                    self.pos += 1;
                    return Ok((out, Stop::Bracket));
                }
                '&' => {
                    self.pos += 1;
                    return Ok((out, Stop::Cell));
                }
                '^' | '_' => {
                    self.pos += 1;
                    let arg = self.argument(font)?;
                    attach(&mut out, c == '^', arg)?;
                }
                '\'' => {
                    let mut primes = String::new();
                    while self.peek() == Some('\'') {
                        self.pos += 1;
                        primes.push('′');
                    }
                    attach(&mut out, true, Node::Sym { text: primes, class: Class::Ord })?;
                }
                '\\' => {
                    self.pos += 1;
                    let name = self.command_name();
                    match name.as_str() {
                        "\\" => return Ok((out, Stop::Line)),
                        "right" => return Ok((out, Stop::Right)),
                        "end" => return Ok((out, Stop::End(self.raw_group()?))),
                        "limits" | "nolimits" => {
                            if let Some(Node::BigOp { limits, .. }) = out.last_mut() {
                                *limits = name == "limits";
                            }
                        }
                        _ => {
                            if let Some(node) = self.command(&name, font)? {
                                out.push(node);
                            }
                        }
                    }
                }
                _ => {
                    let node = self.atom(font)?;
                    out.push(node);
                }
            }
        }
    }

    /// One character, a number or a braced group.
    fn atom(&mut self, font: Font) -> Result<Node, Unsupported> {
        let Some(c) = self.next() else { return bad("missing argument") };
        Ok(match c {
            '{' => self.group(font)?,
            '0'..='9' => {
                let mut text = String::from(c);
                while let Some(d) = self.peek() {
                    let decimal =
                        matches!(d, '.' | ',') && self.chars.get(self.pos + 1).is_some_and(char::is_ascii_digit);
                    if !d.is_ascii_digit() && !decimal {
                        break;
                    }
                    text.push(d);
                    self.pos += 1;
                }
                sym(text.chars().map(|c| styled(c, font)).collect::<String>(), Class::Ord)
            }
            '+' => sym("+", Class::Bin),
            '-' => sym("−", Class::Bin),
            '*' => sym("∗", Class::Bin),
            '=' => sym("=", Class::Rel),
            '<' => sym("<", Class::Rel),
            '>' => sym(">", Class::Rel),
            ':' => sym(":", Class::Rel),
            ',' => sym(",", Class::Punct),
            ';' => sym(";", Class::Punct),
            '(' => sym("(", Class::Open),
            '[' => sym("[", Class::Open),
            ')' => sym(")", Class::Close),
            ']' => sym("]", Class::Close),
            '~' => Node::Space(0.33),
            '|' | '.' | '/' | '!' | '?' | '"' => sym(String::from(c), Class::Ord),
            c if c.is_alphabetic() => sym(String::from(styled(c, font)), Class::Ord),
            c if !c.is_ascii() && !c.is_control() => {
                // Unicode symbols pasted straight into a formula keep their spacing class.
                let class = match c {
                    '±' | '×' | '÷' | '⋅' | '·' | '−' => Class::Bin,
                    '≤' | '≥' | '≠' | '≈' | '→' | '⇒' | '∈' => Class::Rel,
                    _ => Class::Ord,
                };
                sym(String::from(c), class)
            }
            other => return bad(format!("character {other:?}")),
        })
    }

    /// The rest of a `{...}` group.
    fn group(&mut self, font: Font) -> Result<Node, Unsupported> {
        self.enter()?;
        let (nodes, stop) = self.row(font, false)?;
        self.depth -= 1;
        if stop != Stop::Brace {
            return bad("unbalanced braces");
        }
        Ok(Node::Row(nodes))
    }

    fn enter(&mut self) -> Result<(), Unsupported> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return bad("nested too deeply");
        }
        Ok(())
    }

    /// The argument of a command or script: a group, a command or a single character.
    fn argument(&mut self, font: Font) -> Result<Node, Unsupported> {
        self.skip_space();
        self.enter()?;
        let node = match self.peek() {
            Some('\\') => {
                self.pos += 1;
                let name = self.command_name();
                match self.command(&name, font)? {
                    Some(n) => n,
                    None => return bad(format!("\\{name} as an argument")),
                }
            }
            // TeX takes one digit: `x^23` is x² followed by 3.
            Some(c) if c.is_ascii_digit() => {
                self.pos += 1;
                sym(String::from(styled(c, font)), Class::Ord)
            }
            Some('}' | '&' | '^' | '_') | None => return bad("missing argument"),
            _ => self.atom(font)?,
        };
        self.depth -= 1;
        Ok(node)
    }

    /// `{text}` taken literally (environment names, `\text`).
    fn raw_group(&mut self) -> Result<String, Unsupported> {
        self.skip_space();
        if self.next() != Some('{') {
            return bad("expected {");
        }
        let mut text = String::new();
        let mut depth = 0usize;
        loop {
            match self.next() {
                None => return bad("unbalanced braces"),
                Some('}') if depth == 0 => return Ok(text),
                Some('\\') => match self.next() {
                    Some(c @ ('{' | '}' | '%' | '&' | '_' | '#' | '$' | ' ')) => text.push(c),
                    _ => return bad("command inside text"),
                },
                Some(c) => {
                    depth += usize::from(c == '{');
                    depth -= usize::from(c == '}');
                    if !matches!(c, '{' | '}' | '$') {
                        text.push(c);
                    }
                }
            }
        }
    }

    fn delimiter(&mut self) -> Result<Option<char>, Unsupported> {
        self.skip_space();
        match self.next() {
            Some('.') => Ok(None),
            Some(c @ ('(' | ')' | '[' | ']' | '|' | '/')) => Ok(Some(c)),
            Some('<') => Ok(Some('⟨')),
            Some('>') => Ok(Some('⟩')),
            Some('\\') => {
                let name = self.command_name();
                match symbols::symbol(&name) {
                    Some((c @ ('{' | '}' | '⟨' | '⟩' | '⌊' | '⌋' | '⌈' | '⌉' | '‖' | '|'), _)) => {
                        Ok(Some(c))
                    }
                    _ => bad(format!("delimiter \\{name}")),
                }
            }
            other => bad(format!("delimiter {other:?}")),
        }
    }

    fn command(&mut self, name: &str, font: Font) -> Result<Option<Node>, Unsupported> {
        if let Some((c, class)) = symbols::symbol(name) {
            let c = if ('α'..='ω').contains(&c) || "ϵϑϕϱϖ".contains(c) { styled(c, font) } else { c };
            return Ok(Some(sym(String::from(c), class)));
        }
        if let Some((glyph, limits)) = symbols::big_op(name) {
            return Ok(Some(Node::BigOp { glyph, limits }));
        }
        if let Some(limits) = symbols::function(name) {
            let text = match name {
                "limsup" => "lim sup",
                "liminf" => "lim inf",
                other => other,
            };
            let node = sym(text, Class::Op);
            // An empty `under` script marks a function that takes its limit underneath.
            return Ok(Some(if limits { Node::Script { base: Box::new(node), sub: None, sup: None } } else { node }));
        }
        let node = match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = Box::new(self.argument(font)?);
                let den = Box::new(self.argument(font)?);
                Node::Frac { num, den, bar: true }
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = Box::new(self.argument(font)?);
                let den = Box::new(self.argument(font)?);
                let body = Box::new(Node::Frac { num, den, bar: false });
                Node::Fenced { left: Some('('), right: Some(')'), body }
            }
            "sqrt" => {
                self.skip_space();
                let index = if self.peek() == Some('[') {
                    self.pos += 1;
                    self.enter()?;
                    let (nodes, stop) = self.row(font, true)?;
                    self.depth -= 1;
                    if stop != Stop::Bracket {
                        return bad("unbalanced brackets");
                    }
                    Some(Box::new(Node::Row(nodes)))
                } else {
                    None
                };
                Node::Sqrt { index, body: Box::new(self.argument(font)?) }
            }
            "left" => {
                let left = self.delimiter()?;
                self.enter()?;
                let (nodes, stop) = self.row(font, false)?;
                self.depth -= 1;
                if stop != Stop::Right {
                    return bad("\\left without \\right");
                }
                let right = self.delimiter()?;
                Node::Fenced { left, right, body: Box::new(Node::Row(nodes)) }
            }
            "begin" => self.environment(font)?,
            "text" | "textrm" | "textit" | "textbf" | "mbox" => sym(self.raw_group()?, Class::Ord),
            "operatorname" => sym(self.raw_group()?, Class::Op),
            "mathrm" | "mathsf" | "mathtt" => self.argument(Font::Roman)?,
            "mathbf" | "boldsymbol" | "bm" => self.argument(Font::Bold)?,
            "mathbb" => self.argument(Font::Blackboard)?,
            "mathcal" | "mathscr" => self.argument(Font::Script)?,
            "mathit" => self.argument(Font::Italic)?,
            "hat" | "widehat" => self.accent("hat", font)?,
            "bar" | "overline" => self.accent("bar", font)?,
            "vec" | "overrightarrow" => self.accent("vec", font)?,
            "tilde" | "widetilde" => self.accent("tilde", font)?,
            "dot" => self.accent("dot", font)?,
            "ddot" => self.accent("ddot", font)?,
            "underline" => self.accent("underline", font)?,
            "bmod" => sym("mod", Class::Bin),
            "pmod" => {
                let inner = self.argument(font)?;
                Node::Row(vec![
                    Node::Space(0.8),
                    sym("(", Class::Open),
                    sym("mod", Class::Op),
                    inner,
                    sym(")", Class::Close),
                ])
            }
            "," => Node::Space(0.17),
            ":" | ">" => Node::Space(0.22),
            ";" => Node::Space(0.28),
            " " => Node::Space(0.33),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "!" | "displaystyle" | "textstyle" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" => return Ok(None),
            other => return bad(format!("\\{other}")),
        };
        Ok(Some(node))
    }

    fn accent(&mut self, accent: &'static str, font: Font) -> Result<Node, Unsupported> {
        Ok(Node::Accent { accent, body: Box::new(self.argument(font)?) })
    }

    fn environment(&mut self, font: Font) -> Result<Node, Unsupported> {
        let name = self.raw_group()?;
        let (left, right, align) = match name.as_str() {
            "matrix" | "smallmatrix" | "gathered" | "gather" | "gather*" | "equation" | "equation*" => {
                (None, None, Align::Center)
            }
            "pmatrix" => (Some('('), Some(')'), Align::Center),
            "bmatrix" => (Some('['), Some(']'), Align::Center),
            "Bmatrix" => (Some('{'), Some('}'), Align::Center),
            "vmatrix" => (Some('|'), Some('|'), Align::Center),
            "Vmatrix" => (Some('‖'), Some('‖'), Align::Center),
            "cases" => (Some('{'), None, Align::Left),
            "aligned" | "align" | "align*" | "split" => (None, None, Align::Pairs),
            other => return bad(format!("environment {other}")),
        };
        self.enter()?;
        let mut rows: Vec<Vec<Node>> = vec![Vec::new()];
        loop {
            let (mut nodes, stop) = self.row(font, false)?;
            let row = rows.last_mut().expect("never empty");
            // `&= x`: an empty atom keeps the space before the relation.
            if align == Align::Pairs && !row.is_empty() {
                nodes.insert(0, Node::empty());
            }
            row.push(Node::Row(nodes));
            match stop {
                Stop::Cell => {}
                Stop::Line => rows.push(Vec::new()),
                Stop::End(end) if end == name => break,
                _ => return bad(format!("unclosed {name}")),
            }
        }
        self.depth -= 1;
        // A trailing `\\` leaves an empty row.
        if rows.len() > 1 && rows.last().is_some_and(|r| r.iter().all(|c| *c == Node::empty())) {
            rows.pop();
        }
        let table = Node::Table { rows, align };
        Ok(if left.is_none() && right.is_none() { table } else { Node::Fenced { left, right, body: Box::new(table) } })
    }
}

fn sym(text: impl Into<String>, class: Class) -> Node {
    Node::Sym { text: text.into(), class }
}

fn styled(c: char, font: Font) -> char {
    match font {
        // TeX keeps digits and capital Greek upright.
        Font::Italic => symbols::italic(c),
        Font::Roman => c,
        Font::Bold => symbols::bold(c),
        Font::Blackboard => symbols::double_struck(c),
        Font::Script => symbols::script(c),
    }
}

/// Adds a sub- or superscript to the last node of the row.
fn attach(out: &mut Vec<Node>, is_sup: bool, arg: Node) -> Result<(), Unsupported> {
    let last = out.pop().unwrap_or_else(Node::empty);
    let (base, mut sub, mut sup) = match last {
        Node::Script { base, sub, sup } => (base, sub, sup),
        other => (Box::new(other), None, None),
    };
    let slot = if is_sup { &mut sup } else { &mut sub };
    match slot.take() {
        None => *slot = Some(Box::new(arg)),
        // `f'^2`: primes and an exponent share the superscript.
        Some(prev) if is_sup => *slot = Some(Box::new(Node::Row(vec![*prev, arg]))),
        Some(_) => return bad("double subscript"),
    }
    out.push(Node::Script { base, sub, sup });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(tex: &str) -> Node {
        match parse(tex) {
            Ok(Node::Row(mut v)) if v.len() == 1 => v.remove(0),
            other => panic!("{tex}: {other:?}"),
        }
    }

    #[test]
    fn parses_fractions_scripts_and_roots() {
        assert!(matches!(one(r"\frac{a}{b}"), Node::Frac { bar: true, .. }));
        assert!(matches!(one("x_i^2"), Node::Script { sub: Some(_), sup: Some(_), .. }));
        assert!(matches!(one(r"\sqrt[3]{x}"), Node::Sqrt { index: Some(_), .. }));
        assert!(matches!(one(r"\frac12"), Node::Frac { .. }));
        assert!(matches!(one(r"\left( x \right."), Node::Fenced { left: Some('('), right: None, .. }));
    }

    #[test]
    fn variables_are_italic_and_functions_upright() {
        assert_eq!(one("x"), sym("𝑥", Class::Ord));
        assert_eq!(one(r"\sin"), sym("sin", Class::Op));
        assert_eq!(one(r"\mathbb{R}"), Node::Row(vec![sym("ℝ", Class::Ord)]));
        assert_eq!(one("12.5"), sym("12.5", Class::Ord));
    }

    #[test]
    fn matrices_split_into_rows_and_cells() {
        let Node::Fenced { body, .. } = one(r"\begin{bmatrix} 1 & 0 \\ 0 & 1 \\ \end{bmatrix}") else {
            panic!("fenced")
        };
        let Node::Table { rows, .. } = *body else { panic!("table") };
        assert_eq!((rows.len(), rows[0].len()), (2, 2));
    }

    #[test]
    fn unsupported_and_broken_input_is_rejected_without_panics() {
        for bad in [
            "",
            "{",
            "}",
            r"\frac{a}",
            r"\unknowncmd x",
            r"\begin{tikzpicture}x\end{tikzpicture}",
            r"\left( x",
            r"\begin{matrix} a",
            "x_1_2",
            "a & b",
            "x^",
            r"\",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(parse(&"{".repeat(1000)).is_err());
        assert!(parse(&r"\sqrt".repeat(300)).is_err());
        assert!(parse(&"x".repeat(5000)).is_err());
    }
}
