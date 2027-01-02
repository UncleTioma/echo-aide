//! The command whitelist: the built-in set (`data/commands.json`) under the user's own
//! `commands.yaml` ([`super::user`]), parameter validation and the path from
//! "name + arguments" to a validated execution plan.

use super::params::{kind_for, validate_value, ParamKind};
use super::plan::{ExecPlan, ExecTemplate, INTERNAL_WIDGET};
use super::CommandError;
use crate::i18n::Language;
use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, HashMap};

/// The whitelist shipped with Echo.
pub const DEFAULT_COMMANDS_JSON: &str = include_str!("../../data/commands.json");

/// Command names whose confirmation is always skipped (Go `Dispatch`): they only open UI.
const CONFIRM_EXEMPT: &[&str] = &["wt", "terminal", "open_terminal", "browser", "open_browser"];

/// Declared parameters in file order. A trailing `?` on the name marks an optional one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Params(pub Vec<(String, String)>);

impl Params {
    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.0.iter()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for Params {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for Params {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Params;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of parameter names to types")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Params, A::Error> {
                let mut v = Vec::new();
                while let Some((k, t)) = a.next_entry::<String, String>()? {
                    v.push((k, t));
                }
                Ok(Params(v))
            }
        }
        d.deserialize_map(V)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommandDef {
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub descriptions: BTreeMap<String, String>,
    #[serde(default)]
    pub params: Params,
    pub cmd: String,
    #[serde(default)]
    pub require_confirm: bool,
}

impl CommandDef {
    pub fn is_widget(&self) -> bool {
        self.cmd == INTERNAL_WIDGET
    }

    pub fn localized_description(&self, lang: Language) -> &str {
        let key = if lang == Language::Uk { "uk" } else { "en" };
        for k in [key, "en"] {
            if let Some(d) = self.descriptions.get(k).map(|d| d.trim()).filter(|d| !d.is_empty()) {
                return d;
            }
        }
        &self.description
    }

    /// Whether at least one parameter is required (no `?` suffix).
    pub fn requires_args(&self) -> bool {
        self.params.iter().any(|(n, _)| !n.ends_with('?'))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommandsConfig {
    #[serde(default)]
    pub commands: BTreeMap<String, CommandDef>,
}

/// Argument values by parameter name (without the `?`).
pub type Args = HashMap<String, String>;

/// Go `%v` of a JSON value: strings as is, numbers and booleans in their JSON form.
pub fn args_from_json(v: &serde_json::Value) -> Args {
    let mut out = Args::new();
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            match val {
                serde_json::Value::Null => {}
                serde_json::Value::String(s) => {
                    out.insert(k.clone(), s.clone());
                }
                other => {
                    out.insert(k.clone(), other.to_string());
                }
            }
        }
    }
    out
}

/// What a validated call turns into.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// Handled by a widget; `args` are validated values.
    Widget { args: Args },
    /// A process to start.
    Exec { plan: ExecPlan },
}

/// Who selected a command and its parameters.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ActionOrigin {
    #[default]
    User,
    Model,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Validated {
    pub origin: ActionOrigin,
    pub name: String,
    pub action: Action,
    /// Text shown in the confirmation dialog and logs.
    pub preview: String,
    pub requires_confirm: bool,
}

pub fn needs_confirmation(name: &str, def: &CommandDef) -> bool {
    // Only the widgets are exempt: a process a user named `terminal` still asks.
    def.require_confirm && !(def.is_widget() && CONFIRM_EXEMPT.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

impl CommandsConfig {
    pub fn parse(json: &str) -> Result<Self, CommandError> {
        let cfg: CommandsConfig = serde_json::from_str(json).map_err(|e| CommandError::Parse(e.to_string()))?;
        cfg.check()?;
        Ok(cfg)
    }

    /// The whitelist shipped with Echo.
    pub fn builtin() -> Self {
        // The embedded file is covered by a test; an error here is a build mistake.
        Self::parse(DEFAULT_COMMANDS_JSON).unwrap_or_default()
    }

    /// Load-time checks: every placeholder is declared, templates have no shell syntax.
    pub(super) fn check(&self) -> Result<(), CommandError> {
        for (name, def) in &self.commands {
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(CommandError::InvalidTemplate {
                    command: name.clone(),
                    reason: "command names are letters, digits and '_'".into(),
                });
            }
            if def.is_widget() {
                continue;
            }
            let tpl = ExecTemplate::parse(name, &def.cmd)?;
            for p in tpl.param_names() {
                if !def.params.iter().any(|(d, _)| d.trim_end_matches('?') == p) {
                    return Err(CommandError::UndefinedParam { command: name.clone(), param: p.to_string() });
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&CommandDef> {
        self.commands.get(name)
    }

    /// Checks `name` against the whitelist, validates every parameter against its declared type,
    /// and only then builds the plan. Nothing is interpolated from an unchecked value.
    pub fn validate(&self, name: &str, args: &Args) -> Result<Validated, CommandError> {
        self.validate_from(name, args, ActionOrigin::User)
    }

    pub fn validate_from(&self, name: &str, args: &Args, origin: ActionOrigin) -> Result<Validated, CommandError> {
        if self.commands.is_empty() {
            return Err(CommandError::NoCommands);
        }
        let def = self.commands.get(name).ok_or_else(|| CommandError::NotWhitelisted(name.to_string()))?;
        let is_exec = !def.is_widget();
        let mut clean = Args::new();
        for (decl, ty) in def.params.iter() {
            let optional = decl.ends_with('?');
            let pname = decl.trim_end_matches('?');
            let raw = args.get(pname).or_else(|| args.get(decl.as_str()));
            let Some(raw) = raw else {
                if optional {
                    continue;
                }
                return Err(CommandError::MissingParam { command: name.to_string(), param: pname.to_string() });
            };
            if raw.trim().is_empty() {
                if optional {
                    continue;
                }
                return Err(CommandError::EmptyParam(pname.to_string()));
            }
            let kind = if name == "rdp" && pname == "host" {
                ParamKind::Host
            } else if name == "rdp" && pname == "username" {
                ParamKind::UserName
            } else {
                kind_for(pname, ty, is_exec)
            };
            let value = validate_value(kind, raw).map_err(|r| CommandError::InvalidParam {
                command: name.to_string(),
                param: pname.to_string(),
                reason: r.as_str(),
            })?;
            clean.insert(pname.to_string(), value);
        }
        let mut requires_confirm = needs_confirmation(name, def);
        if origin == ActionOrigin::Model {
            if matches!(name, "browser" | "open_browser") {
                if let Some(url) = clean.get_mut("url") {
                    let raw_url = args.get("url").or_else(|| args.get("url?")).map(String::as_str).unwrap_or(url);
                    *url = super::params::model_browser_url(raw_url).map_err(|reason| CommandError::InvalidParam {
                        command: name.to_string(),
                        param: "url".into(),
                        reason: reason.as_str(),
                    })?;
                    requires_confirm = true;
                }
            }
            if matches!(name, "rdp" | "curl_head" | "ping" | "tracert" | "nslookup") {
                requires_confirm = true;
            }
        }
        if !is_exec {
            let mut keys: Vec<_> = clean.iter().collect();
            keys.sort();
            let preview = keys.iter().fold(name.to_string(), |acc, (k, v)| format!("{acc} {k}={v}"));
            return Ok(Validated {
                origin,
                name: name.to_string(),
                action: Action::Widget { args: clean },
                preview,
                requires_confirm,
            });
        }
        let plan = ExecTemplate::parse(name, &def.cmd)?.build(name, &clean)?;
        Ok(Validated {
            origin,
            name: name.to_string(),
            preview: plan.preview(),
            action: Action::Exec { plan },
            requires_confirm,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(pairs: &[(&str, &str)]) -> Args {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn cfg(json: &str) -> CommandsConfig {
        CommandsConfig::parse(json).unwrap()
    }

    #[test]
    fn rdp_uses_host_and_user_name_rules_for_every_origin() {
        let config = CommandsConfig::builtin();
        for origin in [ActionOrigin::User, ActionOrigin::Model] {
            for host in ["192.0.2.1", "::1", "desktop.example.com"] {
                for username in ["user", "DOMAIN\\user", "user@example.com"] {
                    let valid =
                        config.validate_from("rdp", &a(&[("host", host), ("username", username)]), origin).unwrap();
                    assert_eq!(valid.requires_confirm, origin == ActionOrigin::Model);
                }
            }
            for host in ["desktop extra", "folder/desktop", "\\\\server\\share"] {
                assert!(config.validate_from("rdp", &a(&[("host", host)]), origin).is_err());
            }
            for username in ["user extra", "folder/user", "C:\\user"] {
                assert!(config
                    .validate_from("rdp", &a(&[("host", "desktop"), ("username", username)]), origin)
                    .is_err());
            }
        }
    }

    #[test]
    fn model_browser_destinations_are_web_addresses_and_need_confirmation() {
        let mut config = CommandsConfig::builtin();
        config.commands.insert("open_browser".into(), config.get("browser").unwrap().clone());
        for name in ["browser", "open_browser"] {
            for url in ["example.com", "http://example.com", "https://example.com/a?b=c"] {
                let args = a(&[("url", url)]);
                assert!(config.validate_from(name, &args, ActionOrigin::Model).unwrap().requires_confirm);
                assert!(!config.validate(name, &args).unwrap().requires_confirm);
            }
            for url in [
                "file:///example.txt",
                "custom:example",
                "C:\\example.exe",
                "\\\\server\\share",
                "https://user@example.com",
                "https://example.com\n",
            ] {
                assert!(config.validate_from(name, &a(&[("url", url)]), ActionOrigin::Model).is_err());
            }
            assert!(!config.validate_from(name, &a(&[]), ActionOrigin::Model).unwrap().requires_confirm);
        }
    }

    #[test]
    fn builtin_whitelist_loads_with_go_content() {
        let c = CommandsConfig::builtin();
        assert_eq!(c.commands.len(), 27);
        for n in ["ping", "tracert", "nslookup", "netstat_port", "curl_head", "weather", "timer", "open_app"] {
            assert!(c.get(n).is_some(), "{n}");
        }
        assert_eq!(c.get("ping").unwrap().cmd, "ping -n 4 {target}");
        assert!(c.get("netstat_port").unwrap().cmd.contains("findstr"));
        let weather = c.get("weather").unwrap();
        assert_eq!(weather.params.0[0].0, "city?");
        assert_eq!(weather.params.0[1].0, "date?");
        assert!(c.get("terminal").unwrap().is_widget());
    }

    #[test]
    fn localized_description() {
        let c = CommandsConfig::builtin();
        let w = c.get("weather").unwrap();
        assert!(w.localized_description(Language::Uk).starts_with("Отримати"));
        assert!(w.localized_description(Language::En).starts_with("Get weather"));
        let d = CommandDef { description: "plain".into(), ..Default::default() };
        assert_eq!(d.localized_description(Language::Uk), "plain");
    }

    #[test]
    fn go_load_test_ping_and_missing_param() {
        let c = cfg(
            r#"{"commands":{"ping_server":{"description":"Ping server","params":{"target":"string"},"cmd":"ping {target}","require_confirm":false}}}"#,
        );
        let v = c.validate("ping_server", &a(&[("target", "127.0.0.1")])).unwrap();
        assert_eq!(v.preview, "ping 127.0.0.1");
        assert!(c.validate("ping_server", &a(&[])).is_err());
    }

    #[test]
    fn go_docker_template_with_shell_operators_is_refused_at_load() {
        let r = CommandsConfig::parse(
            r#"{"commands":{"docker_rebuild":{"params":{"project_name":"string"},
            "cmd":"cd C:\\Projects\\{project_name} && docker compose up -d --build","require_confirm":true}}}"#,
        );
        assert!(matches!(r, Err(CommandError::InvalidTemplate { .. })));
    }

    #[test]
    fn undefined_placeholder_is_refused() {
        let r = CommandsConfig::parse(r#"{"commands":{"x":{"params":{},"cmd":"ping {target}"}}}"#);
        assert!(matches!(r, Err(CommandError::UndefinedParam { .. })));
    }

    #[test]
    fn not_whitelisted_and_empty_config() {
        let c = CommandsConfig::builtin();
        assert_eq!(c.validate("rm_rf_root", &a(&[])), Err(CommandError::NotWhitelisted("rm_rf_root".into())));
        assert_eq!(CommandsConfig::default().validate("ping", &a(&[])), Err(CommandError::NoCommands));
        // Case and path tricks do not match a whitelisted name.
        for n in ["PING", "ping ", "ping.exe", "..\\ping", "cmd", ""] {
            assert!(
                matches!(c.validate(n, &a(&[("target", "8.8.8.8")])), Err(CommandError::NotWhitelisted(_))),
                "{n:?}"
            );
        }
    }

    #[test]
    fn go_safety_optional_params() {
        let c =
            cfg(r#"{"commands":{"test_opt":{"params":{"city":"string","date?":"string"},"cmd":"internal_widget"}}}"#);
        assert!(c.validate("test_opt", &a(&[("city", "Київ")])).is_ok());
        assert!(c.validate("test_opt", &a(&[("city", "Київ"), ("date", "tomorrow")])).is_ok());
        assert!(c.validate("test_opt", &a(&[("date", "tomorrow")])).is_err());
        assert_eq!(c.validate("test_opt", &a(&[("city", "  ")])), Err(CommandError::EmptyParam("city".into())));
        // Blank optional is the same as omitted.
        assert!(c.validate("test_opt", &a(&[("city", "x"), ("date", " ")])).is_ok());
    }

    #[test]
    fn ping_injection_is_rejected_not_stripped() {
        // Go stripped the `;` and ran `ping 127.0.0.1 whoami`; here the call fails.
        let c = CommandsConfig::builtin();
        let attempts = [
            "127.0.0.1; whoami",
            "127.0.0.1 & calc",
            "127.0.0.1 | more",
            "$(whoami)",
            "`whoami`",
            "127.0.0.1\nwhoami",
            "127.0.0.1\r\ncalc",
            "\"127.0.0.1\" -t",
            "'127.0.0.1'",
            "-t",
            "-n 100 8.8.8.8",
            "\\\\evil\\share",
            "..\\..\\evil",
            "%COMPUTERNAME%",
            "%USERPROFILE%\\x",
            "127.0.0.1 > out.txt",
            "127.0.0.1 < in.txt",
            "a.com && calc",
            "host name",
            "^&calc",
            "(calc)",
            "8.8.8.8!",
        ];
        for att in attempts {
            for cmd in ["ping", "tracert"] {
                assert!(c.validate(cmd, &a(&[("target", att)])).is_err(), "{cmd}: {att:?}");
            }
            assert!(c.validate("nslookup", &a(&[("domain", att)])).is_err(), "nslookup: {att:?}");
        }
        for att in ["80; calc", "80 | calc", "8080 8081", "-1", "0", "65536", "80\n", "%PORT%", "$(x)", "80&calc"] {
            assert!(c.validate("netstat_port", &a(&[("port", att)])).is_err(), "port {att:?}");
        }
        for att in [
            "file:///c:/x",
            "https://a.com/;calc",
            "https://a.com/`x`",
            "-o x",
            "https://a.com/$(x)",
            "https://%USERPROFILE%",
        ] {
            assert!(c.validate("curl_head", &a(&[("url", att)])).is_err(), "url {att:?}");
        }
    }

    #[test]
    fn valid_calls_build_argv_without_shell() {
        let c = CommandsConfig::builtin();
        let v = c.validate("ping", &a(&[("target", "example.com")])).unwrap();
        let Action::Exec { plan } = v.action else { panic!("exec expected") };
        assert_eq!(plan.program, "ping");
        assert_eq!(plan.args, ["-n", "4", "example.com"]);
        let v = c.validate("netstat_port", &a(&[("port", "8080")])).unwrap();
        let Action::Exec { plan } = v.action else { panic!() };
        assert_eq!(
            (plan.program.as_str(), plan.args.as_slice(), plan.line_filter.as_deref()),
            ("netstat", ["-ano".to_string()].as_slice(), Some(":8080"))
        );
        let v = c.validate("curl_head", &a(&[("url", "https://example.com/a?b=1&c=2")])).unwrap();
        let Action::Exec { plan } = v.action else { panic!() };
        assert_eq!(plan.args, ["-I", "https://example.com/a?b=1&c=2"]);
        let v = c.validate("nslookup", &a(&[("domain", "example.com")])).unwrap();
        assert!(matches!(v.action, Action::Exec { .. }));
    }

    #[test]
    fn widget_commands_pass_through_validated_args() {
        let c = CommandsConfig::builtin();
        let v = c.validate("calc", &a(&[("expression", "(145 * 12) / 4")])).unwrap();
        assert!(matches!(&v.action, Action::Widget { args } if args["expression"] == "(145 * 12) / 4"));
        assert!(c.validate("calc", &a(&[])).is_err());
        assert!(c.validate("pass", &a(&[("length", "16")])).is_ok());
        assert!(c.validate("pass", &a(&[("length", "16; x")])).is_err());
        assert!(c.validate("weather", &a(&[])).is_ok());
        let v = c.validate("timer", &a(&[("duration", "10m"), ("label", "Чай")])).unwrap();
        assert!(!v.requires_confirm);
    }

    #[test]
    fn confirmation_policy() {
        let c = cfg(r#"{"commands":{
            "danger":{"params":{},"cmd":"shutdown /s","require_confirm":true},
            "wt":{"params":{},"cmd":"internal_widget","require_confirm":true},
            "browser":{"params":{},"cmd":"internal_widget","require_confirm":true},
            "safe":{"params":{},"cmd":"hostname","require_confirm":false}}}"#);
        assert!(c.validate("danger", &a(&[])).unwrap().requires_confirm);
        assert!(!c.validate("wt", &a(&[])).unwrap().requires_confirm);
        assert!(!c.validate("browser", &a(&[])).unwrap().requires_confirm);
        assert!(!c.validate("safe", &a(&[])).unwrap().requires_confirm);
    }

    #[test]
    fn json_args_stringify_like_go() {
        let v: serde_json::Value = serde_json::json!({"a":"x","n":16,"f":1.5,"b":true,"z":null});
        let m = args_from_json(&v);
        assert_eq!(m["a"], "x");
        assert_eq!(m["n"], "16");
        assert_eq!(m["f"], "1.5");
        assert_eq!(m["b"], "true");
        assert!(!m.contains_key("z"));
    }

    #[test]
    fn config_roundtrip_keeps_param_order() {
        let c = CommandsConfig::builtin();
        let json = serde_json::to_string(&c).unwrap();
        let back = CommandsConfig::parse(&json).unwrap();
        assert_eq!(c, back);
    }
}
