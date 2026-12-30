//! Local mock servers only; nothing leaves the machine.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::shell::fetch::{Item, Job};
use crate::shell::host::Page;
use crate::shell::settings_ui::{Autostart, SettingsPage};
use echo_core::{
    download::{part_path, Asset},
    settings::SecretStore,
    settings_form::Context,
};

struct NoSecrets;
impl SecretStore for NoSecrets {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct NoAutostart;
impl Autostart for NoAutostart {
    fn get(&self) -> bool {
        false
    }
    fn set(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

/// Answers every request with `body` and no length, then holds the connection open when `hang`
/// until the client drops it. Returns the address, the request count and the last request head.
fn serve(body: &'static str, hang: bool) -> (String, Arc<AtomicUsize>, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (count, head) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(String::new())));
    let (counted, seen) = (count.clone(), head.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let (counted, seen) = (counted.clone(), seen.clone());
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
                let mut reader = BufReader::new(&mut stream);
                let (mut request, mut length) = (String::new(), 0usize);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                    request.push_str(&line);
                }
                let mut sent = vec![0; length];
                let _ = reader.read_exact(&mut sent);
                *seen.lock().unwrap() = request;
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
                let _ = stream.flush();
                if hang {
                    let _ = io::copy(&mut stream, &mut io::sink());
                }
            });
        }
    });
    (base, count, head)
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn temp(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-downloads-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const HALF: &str = "{\"status\":\"pulling 8eeb\",\"total\":100,\"completed\":50}\n";

#[test]
fn a_second_request_attaches_and_stopping_ends_the_worker() {
    let (base, requests, _) = serve(HALF, true);
    let downloads = Downloads::default();
    let first = downloads.ollama(&base, "m");
    wait("progress", || first.state().done == 50);
    drop(first);
    let again = downloads.ollama(&base, "m");
    assert_eq!(again.state().status, Status::Downloading, "dropping a handle cancels nothing");
    assert!(again.is_running());
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    let other = downloads.ollama(&base, "n");
    assert_eq!(again.state().status, Status::Cancelled, "one pull at a time");
    wait("second request", || other.state().done == 50);
    assert!(!again.is_running(), "the new worker waited for the old one");

    let started = Instant::now();
    downloads.stop_all();
    assert!(!other.is_running());
    assert_eq!(other.state().status, Status::Cancelled);
    assert!(started.elapsed() < STOP_WAIT);
    assert!(downloads.get(Kind::Ollama).is_none() && downloads.take_finished(Path::new(".")).is_empty());
}

#[test]
fn success_is_told_once() {
    let (base, ..) = serve("{\"status\":\"success\"}\n", false);
    let downloads = Downloads::default();
    let fetch = downloads.ollama(&base, "m");
    wait("done", || !fetch.state().status.is_active());
    assert_eq!(fetch.state().status, Status::Done);
    assert_eq!(downloads.take_finished(Path::new(".")), [(Kind::Ollama, Status::Done)]);
    assert!(downloads.take_finished(Path::new(".")).is_empty());
}

#[test]
fn after_quitting_the_next_click_resumes_the_part_file() {
    let (base, _, head) = serve("0123", true);
    let dir = temp("resume");
    let job = Job {
        item: Item::LlamaModel,
        asset: Asset { url: format!("{base}/m.bin"), file: "m.bin".into(), bytes: 16, sha256: "" },
        dir: dir.clone(),
        unpack: None,
    };
    let part = part_path(&dir.join("m.bin"));
    let begin = |downloads: &Downloads| {
        let jobs = vec![job.clone()];
        let staging = dir.clone();
        downloads.start(Kind::LocalModel, "k".into(), |previous| {
            Fetch::spawn(Item::LlamaModel, staging, jobs, previous)
        })
    };
    let downloads = Downloads::default();
    begin(&downloads);
    wait("part file", || std::fs::metadata(&part).is_ok_and(|m| m.len() == 4));
    downloads.stop_all();
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 4);

    let next_run = Downloads::default();
    begin(&next_run);
    wait("range request", || head.lock().unwrap().to_ascii_lowercase().contains("range: bytes=4-"));
    next_run.stop_all();
    let _ = std::fs::remove_dir_all(dir);
}

fn settings_page(dir: &Path, downloads: &Arc<Downloads>) -> SettingsPage {
    let settings = settings_store::load(dir).0;
    let mut page = SettingsPage::new(
        settings,
        Some(dir.to_path_buf()),
        Box::new(NoSecrets),
        Box::new(NoAutostart),
        Context::default(),
    );
    page.use_downloads(downloads.clone());
    page
}

#[test]
fn a_reopened_settings_page_shows_the_running_pull_and_cancels_it() {
    let (base, requests, _) = serve(HALF, true);
    let dir = temp("settings");
    settings_store::update(&dir, |s| s.ollama_endpoint = base.clone()).unwrap();
    let downloads = Arc::new(Downloads::default());

    let mut page = settings_page(&dir, &downloads);
    page.start_ollama_pull();
    wait("progress", || {
        page.poll();
        page.ollama_state.as_ref().is_some_and(|s| s.done == 50)
    });
    page.close();
    drop(page);

    let mut page = settings_page(&dir, &downloads);
    assert_eq!(page.ollama_state.as_ref().map(|s| (s.done, s.status.clone())), Some((50, Status::Downloading)));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    page.cancel_ollama_pull();
    assert_eq!(page.ollama_state.as_ref().unwrap().status, Status::Cancelled);
    downloads.stop_all();
    let _ = std::fs::remove_dir_all(dir);
}

/// Every speech download of `downloads` is this job from `base`.
fn stub_speech(downloads: &Downloads, base: &str, dir: &Path) {
    let job = Job {
        item: Item::Model,
        asset: Asset { url: format!("{base}/m.bin"), file: "m.bin".into(), bytes: 16, sha256: "" },
        dir: dir.to_path_buf(),
        unpack: None,
    };
    let staging = dir.to_path_buf();
    *downloads.speech_stub.lock().unwrap() =
        Some(Box::new(move |previous| Fetch::spawn(Item::Model, staging.clone(), vec![job.clone()], previous)));
}

/// What the wizard leaves behind for the copy that goes on.
fn wanted(dir: &Path) -> Settings {
    settings_store::update(dir, |s| want_speech(s, true)).unwrap()
}

fn load(dir: &Path) -> Settings {
    settings_store::load(dir).0
}

#[test]
fn a_wanted_speech_model_starts_once_and_resumes_after_quitting() {
    let (base, requests, head) = serve("0123", true);
    let dir = temp("follow");
    let part = part_path(&dir.join("m.bin"));
    let settings = wanted(&dir);
    assert_eq!(settings.stt_download, settings.stt_engine);

    let first_run = Downloads::default();
    stub_speech(&first_run, &base, &dir);
    first_run.follow(&dir, &settings);
    first_run.follow(&dir, &settings);
    wait("part file", || std::fs::metadata(&part).is_ok_and(|m| m.len() == 4));
    assert_eq!(requests.load(Ordering::SeqCst), 1, "settings changes do not start it again");
    assert!(first_run.speech_message(&settings).unwrap().contains("still downloading: "));
    first_run.stop_all();
    assert_eq!(load(&dir).stt_download, settings.stt_engine, "quitting is not cancelling");

    let next_run = Downloads::default();
    stub_speech(&next_run, &base, &dir);
    next_run.follow(&dir, &load(&dir));
    wait("range request", || head.lock().unwrap().to_ascii_lowercase().contains("range: bytes=4-"));
    next_run.stop_all();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_cancelled_or_replaced_speech_model_stays_away() {
    let (base, requests, _) = serve("0123", true);
    let dir = temp("cancel");
    wanted(&dir);
    let downloads = Arc::new(Downloads::default());
    stub_speech(&downloads, &base, &dir);
    downloads.follow(&dir, &load(&dir));
    wait("request", || requests.load(Ordering::SeqCst) == 1);

    let mut page = settings_page(&dir, &downloads);
    assert!(page.speech_state.as_ref().is_some_and(|s| s.status.is_active()), "the row shows it");
    page.cancel_speech_download();
    assert_eq!(page.speech_state.as_ref().unwrap().status, Status::Cancelled);
    downloads.follow(&dir, &load(&dir));
    let next_run = Downloads::default();
    stub_speech(&next_run, &base, &dir);
    next_run.follow(&dir, &load(&dir));
    assert!(next_run.get(Kind::Speech).is_none());
    assert_eq!(downloads.speech_message(&load(&dir)), None);
    assert!(downloads.take_finished(&dir).is_empty(), "no notice about a cancelled one");

    // Asked for again, then another engine is chosen: that one was not asked for.
    page.start_speech_download();
    wait("second request", || requests.load(Ordering::SeqCst) == 2);
    let other = settings_store::update(&dir, |s| s.stt_engine = "whisper-turbo".into()).unwrap();
    downloads.follow(&dir, &other);
    assert_eq!(downloads.get(Kind::Speech).unwrap().state().status, Status::Cancelled);
    assert_eq!(load(&dir).stt_download, "");
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    downloads.stop_all();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_finished_speech_model_is_told_once_and_not_wanted_any_more() {
    let (base, requests, _) = serve("0123456789abcdef", false);
    let dir = temp("finish");
    let settings = wanted(&dir);
    let downloads = Downloads::default();
    stub_speech(&downloads, &base, &dir);
    downloads.follow(&dir, &settings);
    wait("done", || !downloads.get(Kind::Speech).unwrap().state().status.is_active());
    assert_eq!(downloads.take_finished(&dir), [(Kind::Speech, Status::Done)]);
    assert!(downloads.take_finished(&dir).is_empty());
    assert_eq!(load(&dir).stt_download, "");
    downloads.follow(&dir, &load(&dir));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_speech_model_waits_for_the_user_or_the_next_start() {
    let dir = temp("fail");
    let settings = wanted(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) != 0 && line != "\r\n" {
                line.clear();
            }
            let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let downloads = Downloads::default();
    stub_speech(&downloads, &base, &dir);
    downloads.follow(&dir, &settings);
    wait("failure", || matches!(downloads.get(Kind::Speech).unwrap().state().status, Status::Failed(_)));
    assert!(matches!(downloads.take_finished(&dir)[..], [(Kind::Speech, Status::Failed(_))]));
    downloads.follow(&dir, &settings);
    assert!(matches!(downloads.get(Kind::Speech).unwrap().state().status, Status::Failed(_)), "no storm");
    assert!(downloads.speech_message(&settings).unwrap().contains("not downloaded"));
    assert_eq!(load(&dir).stt_download, settings.stt_engine);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_lost_network_is_waited_for_and_cancelling_ends_the_wait() {
    // Nobody listens there any more.
    let base = format!("http://{}", TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
    let dir = temp("offline");
    let settings = wanted(&dir);
    let downloads = Downloads::default();
    stub_speech(&downloads, &base, &dir);
    downloads.follow(&dir, &settings);
    let fetch = downloads.get(Kind::Speech).unwrap();
    wait("waiting", || fetch.state().status == Status::Waiting);
    assert!(downloads.speech_message(&settings).unwrap().contains("internet"));
    assert!(downloads.take_finished(&dir).is_empty());
    let started = Instant::now();
    fetch.cancel();
    wait("the worker", || !fetch.is_running());
    assert!(started.elapsed() < Duration::from_secs(3), "the pause is five seconds");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_copy_that_hands_over_starts_and_reports_nothing() {
    let (base, requests, _) = serve("0123", true);
    let dir = temp("handed-over");
    let settings = wanted(&dir);
    let downloads = Downloads::default();
    stub_speech(&downloads, &base, &dir);
    downloads.close();
    downloads.follow(&dir, &settings);
    assert!(downloads.speech_state(&settings).is_none());
    assert_eq!(requests.load(Ordering::SeqCst), 0);

    // One that ended just then is left to the next copy, which still finds it wanted.
    let done = Fetch::spawn(Item::Model, dir.clone(), Vec::new(), None);
    let done = downloads.start(Kind::Speech, "done".into(), |_| done);
    wait("the end", || done.state().status == Status::Done);
    assert!(downloads.take_finished(&dir).is_empty());
    assert_eq!(load(&dir).stt_download, settings.stt_download);
    let _ = std::fs::remove_dir_all(dir);
}
