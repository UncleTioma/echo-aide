//! Command templates and execution plans. A template is trusted configuration, but it is still
//! parsed into an argv: no shell is ever involved, so operators such as `&&` are refused when the
//! config loads. The one pipe Go used (`| findstr x`) becomes an in-process line filter.

use super::CommandError;
use std::collections::HashMap;

/// The `cmd` value that marks a command handled by a widget instead of a process.
pub const INTERNAL_WIDGET: &str = "internal_widget";

/// Programs that interpret text as commands; they may only run with a static script.
const INTERPRETERS: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "bash",
    "sh",
    "wsl",
    "rundll32",
    "regsvr32",
    "msiexec",
    "forfiles",
    "pcalua",
    "conhost",
    "start",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Seg {
    Lit(String),
    Param(String),
}

/// One whitespace-separated word of a template, e.g. `:{port}` = [Lit(":"), Param("port")].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token(pub Vec<Seg>);

impl Token {
    pub fn params(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|s| match s {
            Seg::Param(p) => Some(p.as_str()),
            Seg::Lit(_) => None,
        })
    }

    /// `Some(name)` when the whole token is exactly one placeholder.
    pub fn sole_param(&self) -> Option<&str> {
        match self.0.as_slice() {
            [Seg::Param(p)] => Some(p),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecTemplate {
    pub program: String,
    pub args: Vec<Token>,
    pub line_filter: Option<Token>,
}

/// A ready-to-run process: program + argv + optional output line filter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecPlan {
    /// Bare name (resolved by the platform in System32) or absolute path.
    pub program: String,
    pub args: Vec<String>,
    /// Keep only output lines that contain this text (replaces `| findstr`).
    pub line_filter: Option<String>,
}

impl ExecPlan {
    /// Human-readable command line for confirmation dialogs and logs. Display only.
    pub fn preview(&self) -> String {
        let mut out = self.program.clone();
        for a in &self.args {
            out.push(' ');
            if a.is_empty() || a.contains([' ', '\t']) {
                out.push('"');
                out.push_str(a);
                out.push('"');
            } else {
                out.push_str(a);
            }
        }
        if let Some(f) = &self.line_filter {
            out.push_str(" | findstr ");
            out.push_str(f);
        }
        out
    }
}

fn bad(command: &str, reason: impl Into<String>) -> CommandError {
    CommandError::InvalidTemplate { command: command.to_string(), reason: reason.into() }
}

/// Characters that can only mean a shell operator, quoting or expansion in a template literal.
const TEMPLATE_FORBIDDEN: &[char] =
    &['&', ';', '>', '<', '`', '"', '\'', '%', '^', '(', ')', '!', '$', '\n', '\r', '\0'];

fn parse_token(command: &str, word: &str) -> Result<Token, CommandError> {
    let mut segs = Vec::new();
    let mut lit = String::new();
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(ch) if ch.is_ascii_alphanumeric() || ch == '_' => name.push(ch),
                        _ => return Err(bad(command, "malformed {placeholder}")),
                    }
                }
                if name.is_empty() {
                    return Err(bad(command, "empty {placeholder}"));
                }
                if !lit.is_empty() {
                    segs.push(Seg::Lit(std::mem::take(&mut lit)));
                }
                segs.push(Seg::Param(name));
            }
            '}' => return Err(bad(command, "stray '}'")),
            c if TEMPLATE_FORBIDDEN.contains(&c) => {
                return Err(bad(
                    command,
                    format!("shell operator {c:?} is not supported; commands run without a shell"),
                ))
            }
            c => lit.push(c),
        }
    }
    if !lit.is_empty() {
        segs.push(Seg::Lit(lit));
    }
    Ok(Token(segs))
}

fn program_stem(program: &str) -> String {
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
    file.strip_suffix(".exe").map(str::to_string).unwrap_or(file)
}

impl ExecTemplate {
    pub fn parse(command: &str, cmd: &str) -> Result<Self, CommandError> {
        let mut stages = cmd.split('|');
        let left = stages.next().unwrap_or("");
        let right = stages.next();
        if stages.next().is_some() {
            return Err(bad(command, "only one `| findstr` stage is supported"));
        }
        let mut words = left.split_whitespace();
        let program_word = words.next().ok_or_else(|| bad(command, "empty command"))?;
        let program_token = parse_token(command, program_word)?;
        let program = match program_token.0.as_slice() {
            [Seg::Lit(p)] => p.clone(),
            _ => return Err(bad(command, "the program must be a fixed name")),
        };
        let mut args = Vec::new();
        for w in words {
            args.push(parse_token(command, w)?);
        }
        let line_filter = match right {
            None => None,
            Some(r) => {
                let mut rw = r.split_whitespace();
                if !rw.next().is_some_and(|w| w.eq_ignore_ascii_case("findstr")) {
                    return Err(bad(command, "only `| findstr <text>` may follow a pipe"));
                }
                let needle = rw.next().ok_or_else(|| bad(command, "findstr needs a search text"))?;
                if rw.next().is_some() || needle.starts_with('/') {
                    return Err(bad(command, "findstr takes exactly one literal text"));
                }
                Some(parse_token(command, needle)?)
            }
        };
        if INTERPRETERS.contains(&program_stem(&program).as_str())
            && (args.iter().any(|t| t.params().next().is_some()) || line_filter.is_some())
        {
            return Err(bad(command, "a shell or script interpreter cannot take parameters"));
        }
        Ok(ExecTemplate { program, args, line_filter })
    }

    /// Names of all placeholders in the template.
    pub fn param_names(&self) -> Vec<&str> {
        self.args.iter().chain(self.line_filter.iter()).flat_map(Token::params).collect()
    }

    /// Fills the template. `values` must already be validated; a missing optional value drops a
    /// token that is only that placeholder, any other missing value is an error.
    pub fn build(&self, command: &str, values: &HashMap<String, String>) -> Result<ExecPlan, CommandError> {
        let fill = |t: &Token| -> Result<Option<String>, CommandError> {
            let mut out = String::new();
            for seg in &t.0 {
                match seg {
                    Seg::Lit(l) => out.push_str(l),
                    Seg::Param(p) => match values.get(p) {
                        Some(v) => out.push_str(v),
                        None if t.sole_param().is_some() => return Ok(None),
                        None => {
                            return Err(CommandError::MissingParam { command: command.to_string(), param: p.clone() })
                        }
                    },
                }
            }
            // A value placed alone could be read as an option by the program.
            if t.sole_param().is_some() && out.starts_with('-') {
                return Err(CommandError::InvalidParam {
                    command: command.to_string(),
                    param: t.sole_param().unwrap_or_default().to_string(),
                    reason: super::params::Reject::LeadingDash.as_str(),
                });
            }
            Ok(Some(out))
        };
        let mut args = Vec::new();
        for t in &self.args {
            if let Some(a) = fill(t)? {
                args.push(a);
            }
        }
        let line_filter = match &self.line_filter {
            Some(t) => fill(t)?,
            None => None,
        };
        Ok(ExecPlan { program: self.program.clone(), args, line_filter })
    }
}

/// Arguments for `powershell -NoProfile -NonInteractive -EncodedCommand <b64>`. The script is passed
/// as UTF-16LE base64, so no quoting or escaping of the text is involved. Only for static scripts.
pub fn powershell_encoded_args(script: &str) -> Vec<String> {
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    vec![
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-EncodedCommand".into(),
        base64(&bytes),
    ]
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_ping() {
        let t = ExecTemplate::parse("ping", "ping -n 4 {target}").unwrap();
        assert_eq!(t.program, "ping");
        let plan = t.build("ping", &vals(&[("target", "8.8.8.8")])).unwrap();
        assert_eq!(plan.args, ["-n", "4", "8.8.8.8"]);
        assert_eq!(plan.preview(), "ping -n 4 8.8.8.8");
    }

    #[test]
    fn findstr_becomes_filter() {
        let t = ExecTemplate::parse("n", "netstat -ano | findstr :{port}").unwrap();
        let plan = t.build("n", &vals(&[("port", "8080")])).unwrap();
        assert_eq!(plan.program, "netstat");
        assert_eq!(plan.args, ["-ano"]);
        assert_eq!(plan.line_filter.as_deref(), Some(":8080"));
    }

    #[test]
    fn rejects_shell_operators_in_template() {
        for cmd in [
            "cd C:\\Projects\\{project_name} && docker compose up -d --build",
            "ping {t} & calc",
            "ping {t} ; calc",
            "ping {t} > out.txt",
            "ping `x`",
            "ping \"{t}\"",
            "ping %PATH%",
            "ping $(x)",
            "a | b",
            "a | findstr x | findstr y",
            "a | findstr /R x",
            "a | findstr",
            "ping {",
            "ping {a b}",
            "ping }",
            "ping {}",
            "{prog} x",
            "",
        ] {
            assert!(ExecTemplate::parse("c", cmd).is_err(), "{cmd}");
        }
    }

    #[test]
    fn interpreters_cannot_take_parameters() {
        assert!(ExecTemplate::parse("c", "cmd /c {x}").is_err());
        assert!(ExecTemplate::parse("c", "powershell -Command {x}").is_err());
        assert!(ExecTemplate::parse("c", "C:\\Windows\\System32\\cmd.exe /c {x}").is_err());
        assert!(ExecTemplate::parse("c", "powershell -NoProfile -File static.ps1").is_ok());
    }

    #[test]
    fn leading_dash_value_is_refused_in_sole_position() {
        let t = ExecTemplate::parse("c", "tool {a}").unwrap();
        assert!(t.build("c", &vals(&[("a", "-oProxy=x")])).is_err());
        let t2 = ExecTemplate::parse("c", "tool --name={a}").unwrap();
        assert!(t2.build("c", &vals(&[("a", "-x")])).is_ok());
    }

    #[test]
    fn missing_optional_drops_token() {
        let t = ExecTemplate::parse("c", "tool {a} -x").unwrap();
        assert_eq!(t.build("c", &vals(&[])).unwrap().args, ["-x"]);
        let t2 = ExecTemplate::parse("c", "tool --a={a}").unwrap();
        assert!(t2.build("c", &vals(&[])).is_err());
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn powershell_encoding() {
        let a = powershell_encoded_args("Get-Date");
        assert_eq!(a[0], "-NoProfile");
        assert_eq!(a[1], "-NonInteractive");
        assert_eq!(a.last().unwrap(), "RwBlAHQALQBEAGEAdABlAA==");
    }
}
