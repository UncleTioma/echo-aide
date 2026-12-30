use super::*;

const ECHO: &str = "C:/Apps/echo-aide.exe --echo-claude-limits";

/// Claude Code's folder and Echo's, both temporary. The real ones are never asked for.
struct Pc {
    root: PathBuf,
}

impl Pc {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("echo-claude-status-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("claude")).unwrap();
        Self { root }
    }
    fn config(&self) -> PathBuf {
        self.root.join("claude")
    }
    fn data(&self) -> PathBuf {
        self.root.join("echo")
    }
    fn put(&self, text: &str) {
        fs::write(self.config().join(SETTINGS_FILE), text).unwrap();
    }
    fn text(&self) -> String {
        fs::read_to_string(self.config().join(SETTINGS_FILE)).unwrap()
    }
    fn command(&self) -> Option<String> {
        command_of(json_edit::get(&self.text(), LINE)?)
    }
    fn connect(&self, command: &str) {
        connect(&self.config(), &self.data(), command).unwrap();
    }
    fn disconnect(&self) {
        disconnect(&self.config(), &self.data()).unwrap();
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn only_the_two_limits_are_kept() {
    let pc = Pc::new("take");
    fs::create_dir_all(pc.data()).unwrap();
    let told = br#"{"session_id":"secret-id","cwd":"C:\\secret","model":{"id":"m"},"cost":{"total_cost_usd":9},
        "rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":2000},"seven_day":{"used_percentage":141.2,"resets_at":9000.0},
        "spend_limit":{"used_percentage":5}}}"#;
    note(&pc.data(), told, 1000).unwrap();
    let file = fs::read_to_string(pc.data().join(LIMITS_FILE)).unwrap();
    assert_eq!(
        file,
        r#"{"five_hour":{"used":23.5,"resets_at":2000},"seven_day":{"used":100.0,"resets_at":9000},"at":1000}"#
    );
    // Before the first answer there are no limits: the last ones stay with their time.
    for none in
        [&br#"{"model":{}}"#[..], br#"{"rate_limits":{}}"#, br#"{"rate_limits":null}"#, b"", b"[1]", b"{ broken"]
    {
        note(&pc.data(), none, 3000).unwrap();
        assert_eq!(fs::read_to_string(pc.data().join(LIMITS_FILE)).unwrap(), file);
    }
    note(&pc.data(), br#"{"rate_limits":{"seven_day":{"used_percentage":42}}}"#, 4000).unwrap();
    let limits = Limits::load(&pc.data()).unwrap();
    assert_eq!(limits.five_hour, Some(Limit { used: 23.5, resets_at: Some(2000) }));
    assert_eq!((limits.seven_day, limits.at), (Some(Limit { used: 42.0, resets_at: None }), 4000));
    assert_eq!(fs::read_dir(pc.data()).unwrap().count(), 1, "no temporary file is left");
}

#[test]
fn connecting_and_disconnecting_gives_the_same_file_back() {
    for before in [
        "{}",
        "{\r\n  \"zeta\": 1.50,\r\n  \"alpha\": { \"b\": [\"}\"], \"a\": \"\\u0457\" }\r\n}\r\n",
        "{\n  \"statusLine\": {\n    \"type\": \"command\",\n    \"command\": \"~/.claude/line.sh \\\"a b\\\"\",\n    \"padding\": 2\n  },\n  \"alpha\": 1\n}\n",
        "{\"statusLine\":null,\"a\":1}",
        "\u{feff}{ \"a\": 1 }",
    ] {
        let pc = Pc::new("round");
        pc.put(before);
        assert!(!is_connected(&pc.config()));
        pc.connect(ECHO);
        assert!(is_connected(&pc.config()));
        assert_eq!(pc.command().as_deref(), Some(ECHO));
        let backup = pc.config().join(BACKUP_FILE);
        assert_eq!(fs::read_to_string(&backup).unwrap(), before);
        // Once more: neither the earlier line nor the backup is lost.
        pc.connect(ECHO);
        assert_eq!(fs::read_to_string(&backup).unwrap(), before);
        fs::write(pc.data().join(LIMITS_FILE), "{\"at\":1}").unwrap();
        pc.disconnect();
        assert_eq!(pc.text(), before);
        assert_eq!(fs::read_dir(pc.data()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(pc.config()).unwrap().count(), 1);
    }
}

#[test]
fn the_other_fields_of_the_line_and_the_other_settings_stay() {
    let pc = Pc::new("fields");
    pc.put(r#"{"b":1,"statusLine":{"padding":2,"type":"command","command":"mine","refreshInterval":5},"a":2}"#);
    pc.connect(ECHO);
    let want = format!(
        r#"{{"b":1,"statusLine":{{"padding":2,"type":"command","command":"{ECHO}","refreshInterval":5}},"a":2}}"#
    );
    assert_eq!(pc.text(), want);
    assert_eq!(earlier_command(&pc.data()).as_deref(), Some("mine"));
    // What was changed meanwhile is not undone.
    pc.put(&want.replace("\"padding\":2", "\"padding\":0").replace("\"a\":2", "\"a\":3"));
    pc.disconnect();
    assert_eq!(
        pc.text(),
        r#"{"b":1,"statusLine":{"padding":0,"type":"command","command":"mine","refreshInterval":5},"a":3}"#
    );
    assert_eq!(earlier_command(&pc.data()), None);
}

#[test]
fn a_line_the_user_has_changed_is_left_alone() {
    let pc = Pc::new("changed");
    pc.put(r#"{"statusLine":{"type":"command","command":"mine"}}"#);
    pc.connect(ECHO);
    let own = r#"{"statusLine":{"type":"command","command":"another"}}"#;
    pc.put(own);
    assert!(!is_connected(&pc.config()));
    pc.disconnect();
    assert_eq!(pc.text(), own);
    // Connected anew, the line of now is the earlier one.
    pc.connect(ECHO);
    pc.put(own);
    pc.connect(ECHO);
    assert_eq!(earlier_command(&pc.data()).as_deref(), Some("another"));
    // Echo inside the user's own line works, and is theirs.
    let wrapped = format!(r#"{{"statusLine":{{"type":"command","command":"tee x | {ECHO}"}}}}"#);
    pc.put(&wrapped);
    assert!(is_connected(&pc.config()));
    pc.connect(ECHO);
    pc.disconnect();
    assert_eq!(pc.text(), wrapped);
}

#[test]
fn a_like_named_option_of_another_program_is_not_echo() {
    for other in [
        "C:/Tools/other.exe --claude-statusline",
        "C:/Tools/other.exe --echo-claude-limits-x",
        "C:/Tools/other.exe --no--echo-claude-limits",
    ] {
        let pc = Pc::new("alike");
        let before = format!(
            "{{\r\n  \"statusLine\": {{ \"type\": \"command\", \"command\": \"{other}\" }},\r\n  \"a\": 1\r\n}}\r\n"
        );
        pc.put(&before);
        assert!(!is_connected(&pc.config()), "{other}");
        assert!(!is_ours(other), "{other}");
        for _ in 0..2 {
            pc.connect(ECHO);
            assert!(is_connected(&pc.config()));
            assert_eq!(pc.command().as_deref(), Some(ECHO));
            assert_eq!(earlier_command(&pc.data()).as_deref(), Some(other));
        }
        pc.disconnect();
        assert_eq!(pc.text(), before);
    }
    // The whole argument counts wherever it stands, also after a look-alike.
    let both = format!("other --echo-claude-limits-x | '{ECHO}'");
    assert!(around_flag(&both).is_some());
}

#[test]
fn settings_that_cannot_be_read_are_not_touched() {
    for bad in ["{ \"a\": 1, }", "// note\n{}", "[]", "{\"a\""] {
        let pc = Pc::new("bad");
        pc.put(bad);
        assert!(matches!(connect(&pc.config(), &pc.data(), ECHO), Err(Refusal::BadSettings)), "{bad}");
        assert_eq!(pc.text(), bad);
        assert!(!pc.data().exists());
        assert_eq!(fs::read_dir(pc.config()).unwrap().count(), 1);
    }
    let pc = Pc::new("absent");
    let nowhere = pc.root.join("nowhere");
    assert!(matches!(connect(&nowhere, &pc.data(), ECHO), Err(Refusal::NoClaudeCode)));
    assert!(!nowhere.exists());
    disconnect(&nowhere, &pc.data()).unwrap();
    // Claude Code is here but has no settings file yet.
    pc.connect(ECHO);
    assert_eq!(pc.command().as_deref(), Some(ECHO));
    assert_eq!(earlier_command(&pc.data()), None);
    pc.disconnect();
    assert_eq!(pc.text(), "{}\n");
}

#[test]
fn a_moved_echo_takes_its_command_along() {
    let pc = Pc::new("moved");
    pc.put(r#"{"statusLine":{"type":"command","command":"mine"}}"#);
    let moved = "D:/New/echo-aide.exe --echo-claude-limits";
    assert!(!follow(&pc.config(), &pc.data(), moved).unwrap(), "never connected");
    pc.connect(ECHO);
    assert!(!follow(&pc.config(), &pc.data(), ECHO).unwrap());
    assert!(follow(&pc.config(), &pc.data(), moved).unwrap());
    assert_eq!(pc.command().as_deref(), Some(moved));
    // The button does the same.
    pc.connect(ECHO);
    assert_eq!(pc.command().as_deref(), Some(ECHO));
    pc.disconnect();
    assert_eq!(pc.command().as_deref(), Some("mine"));
}

#[test]
fn the_command_suits_both_shells() {
    let line = |exe: &str, home: Option<&str>, data: Option<&str>, bash| {
        command_line(Path::new(exe), home.map(Path::new), data.map(Path::new), bash)
    };
    let local = r"AppData\Local\Programs\EchoAide\echo-aide.exe";
    for bash in [true, false] {
        let plain = line(&format!(r"C:\Users\me\{local}"), Some(r"C:\Users\me"), None, bash);
        assert_eq!(plain, "C:/Users/me/AppData/Local/Programs/EchoAide/echo-aide.exe --echo-claude-limits");
        for user in ["Марія Їжак", "O'Neil $x"] {
            let home = format!(r"C:\Users\{user}");
            let short = line(&format!(r"{home}\{local}"), Some(&home), None, bash);
            assert_eq!(short, "~/AppData/Local/Programs/EchoAide/echo-aide.exe --echo-claude-limits");
        }
    }
    let odd = r"D:\My Apps\echo-aide.exe";
    assert_eq!(line(odd, None, None, true), "'D:/My Apps/echo-aide.exe' --echo-claude-limits");
    assert_eq!(line(odd, None, None, false), "& 'D:/My Apps/echo-aide.exe' --echo-claude-limits");
    assert_eq!(
        line(r"D:\e\echo-aide.exe", None, Some(r"D:\my data"), true),
        "D:/e/echo-aide.exe --echo-claude-limits 'D:/my data'"
    );
    for ours in [
        line(odd, None, None, true),
        line(odd, None, Some(r"D:\it's"), true),
        line(odd, None, Some(r"D:\it's"), false),
        ECHO.into(),
    ] {
        assert!(is_ours(&ours), "{ours}");
    }
    for not in ["mine", "cat | C:/echo-aide.exe --echo-claude-limits", "C:/echo-aide.exe --echo-claude-limits; other"] {
        assert!(!is_ours(not), "{not}");
    }
}

#[test]
fn echo_is_never_its_own_earlier_command() {
    let pc = Pc::new("loop");
    fs::create_dir_all(pc.data()).unwrap();
    let earlier = |line: &str| {
        Link { earlier: Some(line.into()), ..Link::default() }.save(&pc.data()).unwrap();
        earlier_command(&pc.data())
    };
    assert_eq!(earlier(r#"{"command":"sh -c 'echo-aide --echo-claude-limits'"}"#), None);
    assert_eq!(earlier(r#"{"command":" "}"#), None);
    assert_eq!(earlier("null"), None);
    assert_eq!(earlier(r#"{"command":"a \"b\""}"#).as_deref(), Some("a \"b\""));
}
