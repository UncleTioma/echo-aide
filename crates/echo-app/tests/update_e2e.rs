//! A whole update against a server on this PC: manifest, download, `--version`, swap, handover,
//! rollback. The "Echo" is this test binary: a copy with a version and a behaviour appended to the
//! file, so every version has its own hash. No windows, only files in a temp folder.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use echo_brain::update_http::UpdateHttp;
use echo_core::update::flow::{self, TrustMode, Verdict, ROLLBACK_MARKER, URL_ENV};
use echo_core::update::{hash_hex, UpdateError, Updater};
use echo_platform::msgwin::MessageWindow;
use echo_platform::update::{self, ManifestVerifier};

const TAIL: &str = "\nECHO-FAKE ";
const CLASS_ENV: &str = "ECHO_FAKE_CLASS";
const SETTING_URL_ENV: &str = "ECHO_FAKE_SETTING_URL";
const WATCH: Duration = Duration::from_secs(2);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn main() -> ExitCode {
    let exe = std::env::current_exe().unwrap();
    let bytes = fs::read(&exe).unwrap();
    let end = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64)..]).into_owned();
    if let Some((_, tail)) = end.rsplit_once(TAIL) {
        let (version, mode) = tail.split_once(' ').unwrap();
        return fake_echo(&exe, version, mode);
    }
    // `cargo test <filter>` also starts a test without the standard harness.
    let filter = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    if filter.is_some_and(|f| !"update_e2e".contains(&f)) {
        return ExitCode::SUCCESS;
    }
    the_real_exe_answers_its_version();
    a_good_version_takes_over(&bytes);
    a_version_that_dies_is_rolled_back(&bytes);
    a_version_without_a_window_is_rolled_back(&bytes);
    bad_downloads_change_nothing(&bytes);
    unsigned_updates_are_refused(&bytes);
    println!("update_e2e: 6 passed");
    ExitCode::SUCCESS
}

// ---- The copy that plays Echo ----

fn fake_echo(exe: &Path, version: &str, mode: &str) -> ExitCode {
    let dir = exe.parent().unwrap();
    let class = std::env::var(CLASS_ENV).unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--version"] => println!("Echo {version}"),
        ["--update"] => {
            // What the button in Settings does.
            let setting = std::env::var(SETTING_URL_ENV).unwrap_or_default();
            let (url, trust) = flow::server_target(std::env::var(URL_ENV).ok().as_deref(), &setting);
            let done =
                flow::check(&UpdateHttp, &ManifestVerifier, version, &url, trust).and_then(|found| match found {
                    Some(manifest) => update::install(&UpdateHttp, &manifest, exe, trust, &mut |_| {})
                        .map(|()| "installed".to_string()),
                    None => Ok("up to date".into()),
                });
            put(dir, "update.txt", &done.unwrap_or_else(|e| format!("error: {e}")));
        }
        ["--install-direct", url] => {
            let manifest = Updater::new()
                .check_for_update(&UpdateHttp, version, url)
                .and_then(|info| info.manifest.ok_or_else(|| UpdateError::NotFound("none".into())));
            let done = manifest.and_then(|m| {
                update::install(&UpdateHttp, &m, exe, TrustMode::Signed, &mut |_| {}).map(|()| "installed".to_string())
            });
            put(dir, "update.txt", &done.unwrap_or_else(|e| format!("error: {e}")));
        }
        ["--handover", pid, target] => {
            let verdict = update::handover(pid.parse().unwrap(), Path::new(target), &class, dir, WATCH);
            put(dir, "handover.txt", &format!("{version} {verdict:?}"));
        }
        [] => {
            put(dir, &format!("started-{version}.txt"), &exe.to_string_lossy());
            if mode == "dies" {
                return ExitCode::from(3);
            }
            let _window = (mode == "healthy").then(|| MessageWindow::create(&class, Box::new(|_, _| {})).unwrap());
            let end = Instant::now() + Duration::from_secs(60);
            while !dir.join("quit").exists() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
            put(dir, &format!("quit-{version}.txt"), "");
        }
        _ => return ExitCode::from(2),
    }
    ExitCode::SUCCESS
}

/// Appears whole: the test polls for these files.
fn put(dir: &Path, name: &str, text: &str) {
    let temp = dir.join(format!("{name}.part"));
    fs::write(&temp, text).unwrap();
    fs::rename(temp, dir.join(name)).unwrap();
}

// ---- The server ----

/// Address and content.
type Files = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

struct Server {
    base: String,
    files: Files,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Like GitHub, this address only redirects to another host.
        let base = format!("http://127.0.0.1:{port}/latest");
        let files: Files = Arc::default();
        let served = files.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default().to_string();
                if let Some(rest) = path.strip_prefix("/latest/") {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/{rest}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    continue;
                }
                let body = served.lock().unwrap().iter().find(|(p, _)| *p == path).map(|(_, b)| b.clone());
                let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
                let body = body.unwrap_or_default();
                let _ =
                    write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        Server { base, files }
    }

    /// The manifest as scripts/publish_release.ps1 writes it.
    fn publish(&self, version: &str, program: Vec<u8>, sha256: &str) {
        self.publish_with_sig(version, program, sha256, "");
    }

    fn publish_with_sig(&self, version: &str, program: Vec<u8>, sha256: &str, signature: &str) {
        let name = format!("/echo-aide_v{version}.exe");
        let mut manifest = serde_json::json!({
            "version": version, "release_date": "2026-12-28T10:00:00Z", "url": format!("{}{name}", self.base),
            "sha256": sha256, "size_bytes": program.len(), "min_version": "0.11.0",
            "notes": "n", "notes_en": "n", "notes_uk": "н", "mandatory": false,
        });
        if !signature.is_empty() {
            manifest["signature"] = serde_json::Value::String(signature.into());
        }
        *self.files.lock().unwrap() = vec![("/latest.json".into(), manifest.to_string().into_bytes()), (name, program)];
    }
}

// ---- One PC ----

struct Pc {
    dir: PathBuf,
    exe: PathBuf,
    old: Vec<u8>,
}

impl Pc {
    fn new(label: &str, me: &[u8]) -> Pc {
        let dir = std::env::temp_dir().join(format!("echo-update-e2e-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let old = fake(me, "0.51.0", "healthy");
        let exe = dir.join("echo-aide.exe");
        fs::write(&exe, &old).unwrap();
        Pc { dir, exe, old }
    }

    /// Runs the old version's update to its end and returns what it said.
    fn update(&self, server: &Server) -> String {
        let status = Command::new(&self.exe)
            .arg("--update")
            .env_remove("ECHO_TEST")
            .env_remove(SETTING_URL_ENV)
            .env(URL_ENV, format!("{}/latest.json", server.base))
            .env(CLASS_ENV, format!("Echo.E2e.{}", self.dir.file_name().unwrap().to_string_lossy()))
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(status.success());
        self.wait("update.txt")
    }

    fn update_from_setting(&self, server: &Server) -> String {
        let status = Command::new(&self.exe)
            .arg("--update")
            .env_remove("ECHO_TEST")
            .env_remove(URL_ENV)
            .env(SETTING_URL_ENV, format!("{}/latest.json", server.base))
            .env(CLASS_ENV, format!("Echo.E2e.{}", self.dir.file_name().unwrap().to_string_lossy()))
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(status.success());
        self.wait("update.txt")
    }

    fn install_direct(&self, server: &Server) -> String {
        let status = Command::new(&self.exe)
            .args(["--install-direct", &format!("{}/latest.json", server.base)])
            .env_remove("ECHO_TEST")
            .env_remove(URL_ENV)
            .env_remove(SETTING_URL_ENV)
            .env(CLASS_ENV, format!("Echo.E2e.{}", self.dir.file_name().unwrap().to_string_lossy()))
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(status.success());
        self.wait("update.txt")
    }

    fn wait(&self, name: &str) -> String {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(text) = fs::read_to_string(self.dir.join(name)) {
                return text;
            }
            assert!(Instant::now() < end, "{name} did not appear in {:?}", self.names());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn names(&self) -> Vec<String> {
        fs::read_dir(&self.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }

    fn has(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    /// Lets the running copy quit, then removes the folder.
    fn finish(self, running: &str) {
        fs::write(self.dir.join("quit"), "").unwrap();
        self.wait(&format!("quit-{running}.txt"));
        for _ in 0..40 {
            if fs::remove_dir_all(&self.dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn fake(me: &[u8], version: &str, mode: &str) -> Vec<u8> {
    [me, TAIL.as_bytes(), format!("{version} {mode}").as_bytes()].concat()
}

// ---- The tests ----

fn the_real_exe_answers_its_version() {
    let version = update::version_of(Path::new(env!("CARGO_BIN_EXE_echo-aide"))).unwrap();
    assert_eq!(version.to_string(), env!("CARGO_PKG_VERSION"));
}

fn a_good_version_takes_over(me: &[u8]) {
    let (pc, server) = (Pc::new("good", me), Server::start());
    let new = fake(me, "0.51.1", "healthy");
    server.publish("0.51.1", new.clone(), &hash_hex(&new));
    assert_eq!(pc.update(&server), "installed");
    assert_eq!(pc.wait("handover.txt"), format!("0.51.0 Ok({:?})", Verdict::Healthy));
    assert_eq!(pc.wait("started-0.51.1.txt"), pc.exe.to_string_lossy());
    assert!(!pc.has("started-0.51.0.txt") && !pc.has(ROLLBACK_MARKER));
    assert!(fs::read(&pc.exe).unwrap() == new);
    assert!(fs::read(pc.dir.join("echo-aide.old.exe")).unwrap() == pc.old);
    pc.finish("0.51.1");
}

fn a_version_that_dies_is_rolled_back(me: &[u8]) {
    rolled_back(me, "dies", Verdict::Died);
}

fn a_version_without_a_window_is_rolled_back(me: &[u8]) {
    rolled_back(me, "hangs", Verdict::NoWindow);
}

fn rolled_back(me: &[u8], mode: &str, verdict: Verdict) {
    let (pc, server) = (Pc::new(mode, me), Server::start());
    let new = fake(me, "0.51.1", mode);
    server.publish("0.51.1", new.clone(), &hash_hex(&new));
    assert_eq!(pc.update(&server), "installed");
    assert_eq!(pc.wait("handover.txt"), format!("0.51.0 Ok({verdict:?})"));
    assert!(pc.has("started-0.51.1.txt"), "the new version was tried");
    assert_eq!(pc.wait("started-0.51.0.txt"), pc.exe.to_string_lossy(), "the old one runs from its place");
    assert!(fs::read(&pc.exe).unwrap() == pc.old);
    assert!(pc.has(ROLLBACK_MARKER));
    pc.finish("0.51.0");
}

fn bad_downloads_change_nothing(me: &[u8]) {
    let (pc, server) = (Pc::new("bad", me), Server::start());
    let new = fake(me, "0.51.1", "healthy");
    let good = hash_hex(&new);
    let check = |expected: &str| {
        let said = pc.update(&server);
        assert!(said.contains(expected), "{said:?} should have {expected:?}");
        assert!(fs::read(&pc.exe).unwrap() == pc.old);
        let mut names = pc.names();
        names.sort();
        assert_eq!(names, ["echo-aide.exe", "update.txt"], "{expected}");
        fs::remove_file(pc.dir.join("update.txt")).unwrap();
    };

    check("error");
    server.publish("0.51.1", new.clone(), "");
    check("no SHA-256");
    server.publish("0.51.1", new.clone(), &hash_hex(b"another file"));
    check("error");
    // The right hash of a program with another version inside.
    server.publish("0.51.2", new.clone(), &good);
    check("it is 0.51.1, not 0.51.2");
    server.publish("0.51.3", b"not a program".to_vec(), &hash_hex(b"not a program"));
    check("error");
    server.publish("0.51.0", new.clone(), &good);
    check("up to date");
    // The manifest is there, the file is not yet.
    server.publish("0.51.1", new, &good);
    server.files.lock().unwrap().truncate(1);
    check("error");
    let _ = fs::remove_dir_all(&pc.dir);
}

fn unsigned_updates_are_refused(me: &[u8]) {
    let (pc, server) = (Pc::new("unsigned", me), Server::start());
    let new = fake(me, "0.51.1", "healthy");
    let good = hash_hex(&new);
    let check_refused = |said: String| {
        assert!(said.contains("invalid update signature"), "{said:?}");
        assert!(fs::read(&pc.exe).unwrap() == pc.old);
        let mut names = pc.names();
        names.sort();
        assert_eq!(names, ["echo-aide.exe", "update.txt"]);
        fs::remove_file(pc.dir.join("update.txt")).unwrap();
    };

    // No signature on manifest, coming from update_server_url (not ECHO_UPDATE_URL).
    server.publish("0.51.1", new.clone(), &good);
    check_refused(pc.update_from_setting(&server));
    check_refused(pc.install_direct(&server));

    // Well-formed 64-byte base64 signature, refused when key mismatches or is empty.
    server.publish_with_sig(
        "0.51.1",
        new.clone(),
        &good,
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
    );
    check_refused(pc.update_from_setting(&server));
    check_refused(pc.install_direct(&server));

    // Malformed base64 signature.
    server.publish_with_sig("0.51.1", new, &good, "not-base64!");
    check_refused(pc.update_from_setting(&server));
    check_refused(pc.install_direct(&server));

    let _ = fs::remove_dir_all(&pc.dir);
}
