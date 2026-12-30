use echo_core::resolve::*;
use std::collections::HashSet;
#[test]
fn registry_validity() {
    let reg = registry();
    assert!(!reg.commands.is_empty());
    assert!(!reg.sites.is_empty());
    let mut ids = HashSet::new();
    let dispatch: Vec<String> = serde_json::from_str(include_str!("data/dispatch_ids.json")).unwrap();
    for cmd in &reg.commands {
        assert!(!cmd.id.is_empty());
        assert!(ids.insert(&cmd.id));
        assert_eq!(cmd.compiled_patterns().len(), cmd.patterns.len());
        for pat in &cmd.patterns {
            compile_pattern(pat).unwrap();
        }
        let mut required = extract_placeholder_slots(&cmd.run.slash);
        for arg in cmd.run.args.values() {
            required.extend(extract_placeholder_slots(arg));
        }
        for slot in required {
            if !cmd.parser.is_empty() {
                assert!(["amount", "from", "to"].contains(&slot.as_str()));
                continue;
            }
            assert!(!cmd.compiled_patterns().is_empty());
            for pattern in cmd.compiled_patterns() {
                assert!(pattern.has_slot(&slot), "{} {} {}", cmd.id, slot, pattern.raw);
            }
        }
        if !cmd.run.dispatch.is_empty() {
            assert!(dispatch.contains(&cmd.run.dispatch), "{}", cmd.id);
        }
    }
    ids.clear();
    for site in &reg.sites {
        assert!(!site.id.is_empty());
        assert!(!site.url.is_empty());
        assert!(ids.insert(&site.id));
    }
}
#[test]
fn resolve_hints() {
    let res = resolve("погода впливає на настрій?", None, &Options::default());
    assert_eq!(res.best.kind, Kind::Ask);
    assert!(res.hints.iter().any(|s| s == "weather"));
    let res = resolve("погода у Львові", None, &Options::default());
    assert_eq!(res.best.kind, Kind::Command);
    assert!(res.best.strong);
    assert!(res.hints.is_empty());
    let res = resolve("диктофон", None, &Options::default());
    assert_eq!(res.best.kind, Kind::Ask);
    assert!(res.hints.iter().any(|s| s == "record_start"));
}
