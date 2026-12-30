use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::readretry::write_json_atomic;
use super::segmenter::SAMPLE_RATE;
use crate::wav::{wav_header, WAV_HEADER_SIZE};

static PLAYBACK_GAIN_MU: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct GainCache {
    gains: [f64; 2],
    sizes: [u64; 2],
    modified: [i128; 2],
}

impl Default for GainCache {
    fn default() -> Self {
        Self { gains: [1.0, 1.0], sizes: [0, 0], modified: [0, 0] }
    }
}

fn modified_unix_nanos(t: SystemTime) -> i128 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

fn read_exact_or_eof(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

pub fn playback_gains(dir: &Path, files: &mut [Option<File>; 2]) -> io::Result<[f64; 2]> {
    let _guard = PLAYBACK_GAIN_MU.lock().unwrap_or_else(|e| e.into_inner());
    let mut cache = GainCache::default();

    for (i, slot) in files.iter().enumerate() {
        if let Some(f) = slot {
            let meta = f.metadata()?;
            cache.sizes[i] = meta.len();
            cache.modified[i] = modified_unix_nanos(meta.modified()?);
        }
    }

    let cache_path = dir.join("playback.json");
    if let Ok(bytes) = fs::read(&cache_path) {
        if let Ok(cached) = serde_json::from_slice::<GainCache>(&bytes) {
            let valid = cached.sizes == cache.sizes
                && cached.modified == cache.modified
                && cached.gains.iter().all(|g| g.is_finite() && (1.0..=16.0).contains(g));
            if valid {
                return Ok(cached.gains);
            }
        }
    }

    let mut buf = [0_u8; 3200];
    for (i, slot) in files.iter_mut().enumerate() {
        let Some(f) = slot.as_mut() else {
            continue;
        };
        let mut rms = Vec::new();
        let mut offset = WAV_HEADER_SIZE as u64;
        while offset < cache.sizes[i] {
            f.seek(SeekFrom::Start(offset))?;
            let n = read_exact_or_eof(f, &mut buf)?;
            if n == 0 {
                break;
            }
            if n >= 2 {
                let sample_count = n / 2;
                let mut sum = 0.0_f64;
                for pair in buf[..sample_count * 2].as_chunks::<2>().0 {
                    let v = f64::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0;
                    sum += v * v;
                }
                rms.push((sum / sample_count as f64).sqrt());
            }
            offset += n as u64;
        }
        cache.gains[i] = speech_gain(&rms);
    }

    write_json_atomic(&cache_path, &cache)?;
    Ok(cache.gains)
}

pub fn speech_gain(windows: &[f64]) -> f64 {
    if windows.is_empty() {
        return 1.0;
    }
    let mut sorted = windows.to_vec();
    sorted.sort_by(f64::total_cmp);
    let threshold = (3.0 * sorted[sorted.len() / 10]).max(0.004);
    let mut sum = 0.0_f64;
    let mut count = 0_usize;
    for &rms in windows {
        if rms > threshold {
            sum += rms * rms;
            count += 1;
        }
    }
    if count == 0 {
        // A constant voiced test tone or uninterrupted utterance has no noise-only window.
        let level = sorted[(sorted.len() - 1) * 9 / 10];
        if level <= 0.004 {
            return 1.0;
        }
        return (0.1 / level).clamp(1.0, 16.0);
    }
    (0.1 / (sum / count as f64).sqrt()).clamp(1.0, 16.0)
}

pub fn limit_sample(mut value: f64) -> i16 {
    // Linear at speech levels, smoothly approaches full scale above -2 dBFS.
    let sign = if value < 0.0 {
        value = -value;
        -1.0
    } else {
        1.0
    };
    if value > 0.8 {
        value = 0.8 + 0.2 * ((value - 0.8) / 0.2).tanh();
    }
    (sign * value * 32767.0).round() as i16
}

pub fn normalize_segment(pcm: &[i16]) -> Vec<i16> {
    let mut peak = 0.0_f64;
    for &v in pcm {
        peak = peak.max(f64::from(v).abs());
    }
    if peak == 0.0 || peak > 32768.0 * 10.0_f64.powf(-6.0 / 20.0) {
        return pcm.to_vec();
    }
    let gain = (10.0_f64.powf(30.0 / 20.0)).min(32768.0 * 10.0_f64.powf(-3.0 / 20.0) / peak);
    pcm.iter().map(|&v| (f64::from(v) * gain).round() as i16).collect()
}

#[derive(Debug, Default)]
pub struct QuietMeter {
    pending: Vec<i16>,
    levels: VecDeque<f64>,
    first: Option<SystemTime>,
}

impl QuietMeter {
    pub fn push(&mut self, pcm: &[i16], now: SystemTime) -> bool {
        let first = *self.first.get_or_insert(now);
        self.pending.extend_from_slice(pcm);
        while self.pending.len() >= 1600 {
            let mut sum = 0.0_f64;
            for &v in &self.pending[..1600] {
                let x = f64::from(v) / 32768.0;
                sum += x * x;
            }
            self.levels.push_back((sum / 1600.0).sqrt());
            self.pending.drain(..1600);
            if self.levels.len() > 100 {
                self.levels.pop_front();
            }
        }
        if now.duration_since(first).unwrap_or_default() < Duration::from_secs(10) || self.levels.len() < 100 {
            return false;
        }
        let mut sorted: Vec<f64> = self.levels.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let p90 = sorted[89];
        p90 < 0.01 && p90 > 0.0001
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Virtual stereo WAV stream mixing `mic.wav` and `system.wav` with cached speech gain.
pub struct StereoReader {
    files: [Option<File>; 2],
    lengths: [u64; 2],
    length: u64,
    position: u64,
    header: [u8; WAV_HEADER_SIZE],
    gains: [f64; 2],
}

pub fn open_stereo(dir: &Path) -> io::Result<StereoReader> {
    let mut files: [Option<File>; 2] = [None, None];
    let mut lengths = [0_u64; 2];
    let mut length = 0_u64;

    for (i, name) in ["mic.wav", "system.wav"].iter().enumerate() {
        let f = match File::open(dir.join(name)) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let size = f.metadata()?.len();
        lengths[i] = size.saturating_sub(WAV_HEADER_SIZE as u64) / 2;
        length = length.max(lengths[i]);
        files[i] = Some(f);
    }

    if length == 0 {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }

    let gains = playback_gains(dir, &mut files)?;
    let data_bytes = u32::try_from(length.saturating_mul(4)).unwrap_or(u32::MAX - 36);
    let header = wav_header(SAMPLE_RATE, 2, data_bytes);
    Ok(StereoReader { files, lengths, length, position: 0, header, gains })
}

impl StereoReader {
    pub fn total_bytes(&self) -> u64 {
        WAV_HEADER_SIZE as u64 + self.length * 4
    }
}

impl Seek for StereoReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let total = self.total_bytes() as i64;
        let next = match pos {
            SeekFrom::Start(n) => i64::try_from(n).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?,
            SeekFrom::Current(d) => (self.position as i64).checked_add(d).ok_or(io::ErrorKind::InvalidInput)?,
            SeekFrom::End(d) => total.checked_add(d).ok_or(io::ErrorKind::InvalidInput)?,
        };
        if next < 0 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}

impl Read for StereoReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let total = self.total_bytes();
        if self.position >= total || out.is_empty() {
            return Ok(0);
        }
        let n = (out.len() as u64).min(total - self.position) as usize;
        let buf = &mut out[..n];
        buf.fill(0);

        let mut written = 0_usize;
        if self.position < WAV_HEADER_SIZE as u64 {
            let pos = self.position as usize;
            let take = (WAV_HEADER_SIZE - pos).min(n);
            buf[..take].copy_from_slice(&self.header[pos..pos + take]);
            self.position += take as u64;
            written = take;
        }

        if written < n {
            let start = self.position - WAV_HEADER_SIZE as u64;
            let end = start + (n - written) as u64;
            let first = start / 4;
            let last = end.div_ceil(4);

            let mut tracks: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
            for (ch, slot) in self.files.iter_mut().enumerate() {
                let Some(f) = slot.as_mut() else {
                    continue;
                };
                if first >= self.lengths[ch] {
                    continue;
                }
                let frames = last.min(self.lengths[ch]) - first;
                let mut data = vec![0_u8; (frames * 2) as usize];
                f.seek(SeekFrom::Start(WAV_HEADER_SIZE as u64 + first * 2))?;
                let read = read_exact_or_eof(f, &mut data)?;
                data.truncate(read);
                tracks[ch] = data;
            }

            for frame in first..last {
                let mut mixed = 0.0_f64;
                for (ch, data) in tracks.iter().enumerate() {
                    let index = ((frame - first) * 2) as usize;
                    if index + 1 < data.len() {
                        let s = i16::from_le_bytes([data[index], data[index + 1]]);
                        mixed += (f64::from(s) / 32768.0) * self.gains[ch];
                    }
                }
                let sample = limit_sample(mixed).to_le_bytes();
                for j in 0..4_u64 {
                    let vpos = frame * 4 + j;
                    if vpos >= start && vpos < end {
                        buf[written + (vpos - start) as usize] = sample[(j % 2) as usize];
                    }
                }
            }
            self.position += (n - written) as u64;
        }

        Ok(n)
    }
}
