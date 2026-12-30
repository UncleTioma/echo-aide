//! `chats/<id>.json` on disk, replaced atomically.

use echo_core::chat::ChatStorage;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct DiskStorage {
    dir: PathBuf,
    counter: u32,
}

impl DiskStorage {
    pub fn new(data_dir: &Path) -> io::Result<Self> {
        let dir = data_dir.join("chats");
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, counter: 0 })
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }
}

fn since_epoch() -> std::time::Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

impl ChatStorage for DiskStorage {
    fn list_ids(&self) -> io::Result<Vec<String>> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json") {
                if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
                    ids.push(id.to_owned());
                }
            }
        }
        Ok(ids)
    }

    fn read(&self, id: &str) -> io::Result<Vec<u8>> {
        fs::read(self.path(id))
    }

    fn write_atomic(&mut self, id: &str, json: &[u8]) -> io::Result<()> {
        // Written beside the old file, then renamed over it.
        let temp = self.dir.join(format!("{id}.tmp"));
        fs::write(&temp, json)?;
        fs::rename(&temp, self.path(id))
    }

    fn remove(&mut self, id: &str) -> io::Result<()> {
        fs::remove_file(self.path(id))
    }

    fn now(&self) -> String {
        let text = echo_platform::timefmt::format_unix_millis(since_epoch().as_millis() as u64);
        format!("{}Z", text.replacen(' ', "T", 1))
    }

    fn new_id(&mut self) -> String {
        self.counter = self.counter.wrapping_add(1);
        format!("{:x}-{:x}", since_epoch().as_nanos(), self.counter)
    }
}
