//! A recording's replacement map, kept beside it in the old Echo's files:
//! `privacy/map.json` (placeholder -> original, local only) and `privacy/transcript.anon.json`.

use super::{AnonymousCache, LocalState, ReplacementMap};
use std::{io, path::Path};

const MAP: &str = "map.json";
const CACHE: &str = "transcript.anon.json";

/// A missing map is an empty one; a damaged one is an error, so placeholders never get
/// new meanings behind the user's back.
pub fn load(dir: &Path) -> io::Result<LocalState> {
    let dir = dir.join("privacy");
    let map = match std::fs::read(dir.join(MAP)) {
        Ok(data) => serde_json::from_slice::<Option<ReplacementMap>>(&data)?.unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => ReplacementMap::new(),
        Err(e) => return Err(e),
    };
    let cache = std::fs::read(dir.join(CACHE)).ok().and_then(|d| serde_json::from_slice::<AnonymousCache>(&d).ok());
    Ok(LocalState { map, cache, ..LocalState::default() })
}

pub fn save(dir: &Path, state: &LocalState) -> io::Result<()> {
    let dir = dir.join("privacy");
    std::fs::create_dir_all(&dir)?;
    write(&dir.join(MAP), &serde_json::to_vec_pretty(&state.map)?)?;
    if let Some(cache) = &state.cache {
        write(&dir.join(CACHE), &serde_json::to_vec_pretty(cache)?)?;
    }
    Ok(())
}

fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, data)?;
    std::fs::rename(temp, path)
}
