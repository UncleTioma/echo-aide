use super::{
    lang::{list, word_ops},
    normalize::{leading, spaces},
};
/// Returns the expression shown to the user, localized result, and numeric value.
pub fn evaluate_calc(input: &str) -> Option<(String, String, f64)> {
    let mut cleaned = input.trim().trim_end_matches('?').trim().to_owned();
    if cleaned.is_empty() || cleaned.starts_with('/') {
        return None;
    }
    if cleaned.starts_with('=') {
        cleaned = cleaned[1..].trim().into();
    } else {
        for p in list("CalcPrefixes") {
            if let Some(t) = leading(&cleaned, p, false) {
                cleaned = t.trim().into();
                break;
            }
        }
    }
    if cleaned.is_empty() {
        return None;
    }
    for (phrase, op) in word_ops() {
        cleaned = replace_phrase(&cleaned, phrase, &format!(" {op} "));
    }
    let normalized = cleaned.replace('×', "*").replace('÷', "/");
    let (normalized, percent) = percentages(&normalized);
    let (tokens, op) = tokenize(&normalized)?;
    if tokens.is_empty() || (!op && !percent) {
        return None;
    }
    let mut parser = Parser { tokens, pos: 0, depth: 0 };
    let value = parser.expression()?;
    if parser.pos != parser.tokens.len() || !value.is_finite() {
        return None;
    }
    Some((spaces(&cleaned), format_math_result(value), value))
}
fn word(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_'
}
fn replace_phrase(s: &str, phrase: &str, repl: &str) -> String {
    let chars: Vec<_> = s.chars().collect();
    let pat: Vec<_> = phrase.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let end = i + pat.len();
        if end <= chars.len()
            && chars[i..end].iter().zip(&pat).all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            && (i == 0 || !word(chars[i - 1]))
            && (end == chars.len() || !word(chars[end]))
        {
            out.push_str(repl);
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
fn percentages(s: &str) -> (String, bool) {
    let mut out = String::new();
    let mut i = 0;
    let mut matched = false;
    while i < s.len() {
        let b = s.as_bytes()[i];
        if b.is_ascii_digit() {
            let start = i;
            while i < s.len() && s.as_bytes()[i].is_ascii_digit() {
                i += 1;
            }
            if i < s.len() && s.as_bytes()[i] == b'.' && i + 1 < s.len() && s.as_bytes()[i + 1].is_ascii_digit() {
                i += 1;
                while i < s.len() && s.as_bytes()[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let num = &s[start..i];
            let tail = s[i..].trim_start();
            if let Some(tail) = tail.strip_prefix('%') {
                matched = true;
                let used = s[i..].len() - tail.len();
                i += used;
                let rest = s[i..].trim_start();
                let lower = rest.to_lowercase();
                let prefix = if lower.starts_with("of") {
                    Some("of")
                } else if lower.starts_with("від") {
                    Some("від")
                } else {
                    None
                };
                if let Some(prefix) = prefix {
                    let rhs = rest[prefix.len()..].trim_start();
                    let end = rhs.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
                    if end > 0 {
                        out.push_str(&format!("({num}/100)*{}", &rhs[..end]));
                        i = s.len() - rhs[end..].len();
                        continue;
                    }
                }
                out.push_str(&format!("({num}/100)"));
            } else {
                out.push_str(num);
            }
        } else {
            let c = s[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    (out, matched)
}
#[derive(Debug, Clone)]
enum Token {
    Number(f64),
    Ident(String),
    Sym(char),
}
fn function(s: &str) -> bool {
    matches!(
        s,
        "sqrt"
            | "cbrt"
            | "sin"
            | "cos"
            | "tan"
            | "abs"
            | "log"
            | "ln"
            | "exp"
            | "pow"
            | "round"
            | "floor"
            | "ceil"
            | "min"
            | "max"
    )
}
fn tokenize(s: &str) -> Option<(Vec<Token>, bool)> {
    let mut tokens = Vec::new();
    let mut op = false;
    let mut i = 0;
    while i < s.len() {
        let b = s.as_bytes()[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_digit() || (b == b'.' && s.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            while i < s.len() && (s.as_bytes()[i].is_ascii_digit() || s.as_bytes()[i] == b'.') {
                i += 1;
            }
            tokens.push(Token::Number(s[start..i].parse().ok()?));
            continue;
        }
        if b.is_ascii_alphabetic() {
            let start = i;
            while i < s.len() && s.as_bytes()[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let name = s[start..i].to_lowercase();
            if name != "pi" && name != "e" {
                if !function(&name) {
                    return None;
                }
                op = true;
            }
            tokens.push(Token::Ident(name));
            continue;
        }
        let c = b as char;
        if !"()+-*/%^,".contains(c) {
            return None;
        }
        if "+-*/%^".contains(c) && matches!(tokens.last(), Some(Token::Number(_) | Token::Ident(_) | Token::Sym(')'))) {
            op = true;
        }
        tokens.push(Token::Sym(c));
        i += 1;
    }
    Some((tokens, op))
}
struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}
impl Parser {
    fn take(&mut self, c: char) -> bool {
        if matches!(self.tokens.get(self.pos),Some(Token::Sym(s)) if *s==c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expression(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 256 {
            return None;
        }
        let mut left = self.term()?;
        loop {
            if self.take('+') {
                left += self.term()?;
            } else if self.take('-') {
                left -= self.term()?;
            } else {
                break;
            }
        }
        self.depth -= 1;
        Some(left)
    }
    fn term(&mut self) -> Option<f64> {
        let mut left = self.power()?;
        loop {
            if self.take('*') {
                left *= self.power()?;
            } else if self.take('/') {
                let r = self.power()?;
                if r == 0.0 {
                    return None;
                }
                left /= r;
            } else if self.take('%') {
                let r = self.power()?;
                if r == 0.0 {
                    return None;
                }
                left %= r;
            } else {
                break;
            }
        }
        Some(left)
    }
    fn power(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 256 {
            return None;
        }
        let left = self.unary()?;
        let v = if self.take('^') { left.powf(self.power()?) } else { left };
        self.depth -= 1;
        Some(v)
    }
    fn unary(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 256 {
            return None;
        }
        let v = if self.take('+') {
            self.unary()?
        } else if self.take('-') {
            -self.unary()?
        } else {
            self.primary()?
        };
        self.depth -= 1;
        Some(v)
    }
    fn primary(&mut self) -> Option<f64> {
        match self.tokens.get(self.pos)?.clone() {
            Token::Number(v) => {
                self.pos += 1;
                Some(v)
            }
            Token::Ident(name) => {
                self.pos += 1;
                if name == "pi" {
                    return Some(std::f64::consts::PI);
                }
                if name == "e" {
                    return Some(std::f64::consts::E);
                }
                if !self.take('(') {
                    return None;
                }
                let mut args = Vec::new();
                if !self.take(')') {
                    args.push(self.expression()?);
                    while self.take(',') {
                        args.push(self.expression()?);
                    }
                    if !self.take(')') {
                        return None;
                    }
                }
                eval(&name, &args)
            }
            Token::Sym('(') => {
                self.pos += 1;
                let v = self.expression()?;
                self.take(')').then_some(v)
            }
            _ => None,
        }
    }
}
fn eval(name: &str, args: &[f64]) -> Option<f64> {
    if name == "min" || name == "max" {
        return args
            .iter()
            .copied()
            .reduce(|a, b| if (name == "min" && b < a) || (name == "max" && b > a) { b } else { a });
    }
    if name == "pow" {
        return (args.len() == 2).then(|| args[0].powf(args[1]));
    }
    if args.len() != 1 {
        return None;
    }
    let a = args[0];
    Some(match name {
        "sqrt" => a.sqrt(),
        "cbrt" => a.cbrt(),
        "abs" => a.abs(),
        "sin" => a.sin(),
        "cos" => a.cos(),
        "tan" => a.tan(),
        "log" => a.log10(),
        "ln" => a.ln(),
        "exp" => a.exp(),
        "round" => a.round(),
        "floor" => a.floor(),
        "ceil" => a.ceil(),
        _ => return None,
    })
}
pub fn format_math_result(value: f64) -> String {
    if !value.is_finite() {
        return "NaN".into();
    }
    if value.abs() >= 1e12 || (value.abs() < 1e-6 && value != 0.0) {
        let s = format!("{value:.4e}");
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let exp = exp.parse::<i32>().unwrap_or(0);
        return format!("{mantissa}e{exp:+03}");
    }
    let rounded = (value * 1e6).round() / 1e6;
    if rounded == 0.0 {
        return "0".into();
    }
    let formatted = format!("{rounded:.6}");
    let formatted = formatted.trim_end_matches('0').trim_end_matches('.');
    let (integer, fraction) = formatted.split_once('.').unwrap_or((formatted, ""));
    let digits = integer.trim_start_matches('-');
    let mut out = String::new();
    if integer.starts_with('-') {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    if !fraction.is_empty() {
        out.push(',');
        out.push_str(fraction);
    }
    out
}
