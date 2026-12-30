use echo_core::resolve::*;
use serde::Deserialize;
#[derive(Debug, Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Case {
    q: String,
    kind: Kind,
    voice_kind: Kind,
    target: String,
    query: String,
    args: Args,
    value: String,
    slash: String,
    complete: String,
    ui: String,
    weak_target: String,
}
#[derive(Deserialize)]
struct Golden {
    cases: Vec<Case>,
}
fn escape(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
fn run(data: &str, expected: usize) {
    let mut cat: Catalog = serde_json::from_str(include_str!("data/catalog.json")).unwrap();
    cat.prepare();
    let golden: Golden = serde_json::from_str(data).unwrap();
    assert_eq!(golden.cases.len(), expected);
    let mut failures = Vec::new();
    for voice in [false, true] {
        for (i, tc) in golden.cases.iter().enumerate() {
            let kind = if voice && tc.voice_kind != Kind::Empty { tc.voice_kind } else { tc.kind };
            let res = resolve(&tc.q, Some(&cat), &Options { voice, ..Options::default() });
            let best = &res.best;
            let error = if best.kind != kind {
                Some(format!("kind {kind:?} != {:?} ({})", best.kind, best.id))
            } else {
                let mut errors = Vec::new();
                if matches!(kind, Kind::App | Kind::Workflow | Kind::Url | Kind::Site | Kind::Command | Kind::Web)
                    && !tc.target.is_empty()
                    && best.id != tc.target
                {
                    errors.push(format!("target {} != {}", tc.target, best.id));
                }
                if kind == Kind::Command {
                    if !tc.args.is_empty() && tc.args != best.action.args {
                        errors.push(format!("args {:?} != {:?}", tc.args, best.action.args));
                    }
                    if !tc.slash.is_empty() && tc.slash != best.action.slash {
                        errors.push(format!("slash {:?} != {:?}", tc.slash, best.action.slash));
                    }
                    if !voice && !tc.complete.is_empty() && tc.complete != best.action.complete {
                        errors.push("completion mismatch".into());
                    }
                    if !tc.ui.is_empty() && tc.ui != best.action.ui {
                        errors.push("ui mismatch".into());
                    }
                }
                if kind == Kind::Calc && !tc.value.is_empty() && tc.value != best.value {
                    errors.push(format!("value {} != {}", tc.value, best.value));
                }
                if kind == Kind::Web
                    && !tc.query.is_empty()
                    && (best.subtitle != format!("«{}»", tc.query) || !best.action.slash.contains(&escape(&tc.query)))
                {
                    errors.push("web query mismatch".into());
                }
                if kind == Kind::Ask && !best.action.ask {
                    errors.push("ask flag missing".into());
                }
                if !tc.weak_target.is_empty() && !res.items.iter().any(|c| c.id == tc.weak_target && !c.strong) {
                    errors.push(format!("weak candidate {} missing", tc.weak_target));
                }
                (!errors.is_empty()).then(|| errors.join(", "))
            };
            if let Some(error) = error {
                failures.push(format!("voice={voice} #{} {:?}: {error}", i + 1, tc.q));
            }
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
#[test]
fn golden_core() {
    run(include_str!("data/golden_core.json"), 152);
}
#[test]
fn golden_commands() {
    run(include_str!("data/golden_commands.json"), 143);
}
