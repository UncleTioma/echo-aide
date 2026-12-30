use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

pub const WAV_HEADER_SIZE: usize = 44;

const SYNC_INTERVAL: Duration = Duration::from_secs(5);
const MAX_RIFF_DATA_BYTES: u64 = (u32::MAX as u64) - 36;

pub fn wav_header(sample_rate: u32, channels: u16, data_size: u32) -> [u8; WAV_HEADER_SIZE] {
    let mut b = [0_u8; WAV_HEADER_SIZE];
    let byte_rate = sample_rate.saturating_mul(u32::from(channels)).saturating_mul(2);
    let block_align = channels.saturating_mul(2);

    b[0..4].copy_from_slice(b"RIFF");
    b[4..8].copy_from_slice(&data_size.saturating_add(36).to_le_bytes());
    b[8..16].copy_from_slice(b"WAVEfmt ");
    b[16..20].copy_from_slice(&16_u32.to_le_bytes());
    b[20..22].copy_from_slice(&1_u16.to_le_bytes());
    b[22..24].copy_from_slice(&channels.to_le_bytes());
    b[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    b[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    b[32..34].copy_from_slice(&block_align.to_le_bytes());
    b[34..36].copy_from_slice(&16_u16.to_le_bytes());
    b[36..40].copy_from_slice(b"data");
    b[40..44].copy_from_slice(&data_size.to_le_bytes());
    b
}

pub fn encode_wav_f32_mono(pcm: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_size = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(WAV_HEADER_SIZE + data_size as usize);
    out.extend_from_slice(&wav_header(sample_rate, 1, data_size));
    for &sample in pcm {
        let val = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

pub struct WavWriter {
    file: Option<File>,
    size: u32,
    last_sync: Instant,
}

impl WavWriter {
    pub fn create<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16) -> io::Result<Self> {
        if sample_rate == 0 || channels == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid WAV format"));
        }
        let mut file = File::create(path)?;
        file.write_all(&wav_header(sample_rate, channels, 0))?;
        Ok(Self { file: Some(file), size: 0, last_sync: Instant::now() })
    }

    pub fn write(&mut self, samples: &[i16]) -> io::Result<()> {
        let Some(file) = self.file.as_mut() else {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "WAV writer is closed"));
        };

        let incoming_bytes = (samples.len() as u64) * 2;
        if u64::from(self.size) + incoming_bytes > MAX_RIFF_DATA_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "WAV exceeds RIFF size limit"));
        }

        let mut buf = [0_u8; 4096];
        for chunk in samples.chunks(buf.len() / 2) {
            let byte_len = chunk.len() * 2;
            for (dst, &sample) in buf[..byte_len].as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                dst.copy_from_slice(&sample.to_le_bytes());
            }
            file.write_all(&buf[..byte_len])?;
            self.size += byte_len as u32;
        }

        if self.last_sync.elapsed() >= SYNC_INTERVAL {
            self.checkpoint()?;
        }
        Ok(())
    }

    pub fn checkpoint(&mut self) -> io::Result<()> {
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        file.seek(SeekFrom::Start(4))?;
        file.write_all(&(self.size + 36).to_le_bytes())?;
        file.seek(SeekFrom::Start(40))?;
        file.write_all(&self.size.to_le_bytes())?;
        file.seek(SeekFrom::End(0))?;
        file.sync_all()?;
        self.last_sync = Instant::now();
        Ok(())
    }

    pub fn close(&mut self) -> io::Result<()> {
        if self.file.is_none() {
            return Ok(());
        }
        let res = self.checkpoint();
        self.file = None;
        res
    }
}

impl Drop for WavWriter {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub fn repair_wav<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut h = [0_u8; WAV_HEADER_SIZE];
    file.read_exact(&mut h)?;

    if &h[0..4] != b"RIFF"
        || &h[8..16] != b"WAVEfmt "
        || &h[36..40] != b"data"
        || u16::from_le_bytes([h[20], h[21]]) != 1
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported WAV header"));
    }

    let align = u64::from(u16::from_le_bytes([h[32], h[33]]));
    if align == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid WAV alignment"));
    }

    let file_len = file.metadata()?.len();
    if file_len < WAV_HEADER_SIZE as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid WAV size"));
    }
    let size = ((file_len - WAV_HEADER_SIZE as u64) / align) * align;
    if size > MAX_RIFF_DATA_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid WAV size"));
    }

    file.set_len(WAV_HEADER_SIZE as u64 + size)?;
    h[4..8].copy_from_slice(&((36 + size as u32).to_le_bytes()));
    h[40..44].copy_from_slice(&(size as u32).to_le_bytes());
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&h)?;
    file.sync_all()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

pub fn read_wav<P: AsRef<Path>>(path: P) -> io::Result<WavAudio> {
    let file = File::open(path)?;
    read_wav_reader(file)
}

pub fn decode_wav(bytes: &[u8]) -> io::Result<WavAudio> {
    read_wav_reader(io::Cursor::new(bytes))
}

pub fn read_wav_reader<R: Read>(mut reader: R) -> io::Result<WavAudio> {
    let mut riff = [0_u8; 12];
    reader.read_exact(&mut riff)?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid RIFF/WAVE header"));
    }

    let mut fmt_info: Option<(u32, u16)> = None;
    let mut chunk_hdr = [0_u8; 8];

    loop {
        reader.read_exact(&mut chunk_hdr)?;
        let chunk_id = &chunk_hdr[0..4];
        let chunk_size = u64::from(u32::from_le_bytes([chunk_hdr[4], chunk_hdr[5], chunk_hdr[6], chunk_hdr[7]]));

        if chunk_id == b"fmt " {
            if chunk_size < 16 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "fmt chunk too short"));
            }
            let mut fmt = [0_u8; 16];
            reader.read_exact(&mut fmt)?;
            let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);

            if audio_format != 1 || bits_per_sample != 16 || channels == 0 || sample_rate == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported WAV format"));
            }

            let extra = (chunk_size - 16) + (chunk_size & 1);
            if extra > 0 {
                io::copy(&mut reader.by_ref().take(extra), &mut io::sink())?;
            }
            fmt_info = Some((sample_rate, channels));
        } else if chunk_id == b"data" {
            let Some((sample_rate, channels)) = fmt_info else {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "data chunk before fmt"));
            };
            let aligned = chunk_size & !1;
            // Grow with the bytes actually read: a forged size must not preallocate 4 GB.
            let mut data = Vec::new();
            let got = reader.by_ref().take(aligned).read_to_end(&mut data)?;
            if (got as u64) < aligned {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            let mut samples = Vec::with_capacity(data.len() / 2);
            for pair in data.as_chunks::<2>().0 {
                samples.push(i16::from_le_bytes(*pair));
            }
            return Ok(WavAudio { sample_rate, channels, samples });
        } else {
            let skip = chunk_size + (chunk_size & 1);
            if skip > 0 {
                io::copy(&mut reader.by_ref().take(skip), &mut io::sink())?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempFileGuard(PathBuf);

    impl TempFileGuard {
        fn new(name: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("echo_voice_{}_{}_{}.wav", std::process::id(), seq, name));
            Self(path)
        }
    }

    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn encode_wav_f32_mono_matches_go_write_wav() {
        let pcm = [0.0_f32, 0.5, -0.5, 1.0, -1.0];
        let wav_bytes = encode_wav_f32_mono(&pcm, 16_000);

        assert_eq!(wav_bytes.len(), 44 + pcm.len() * 2);
        assert!(wav_bytes.starts_with(b"RIFF"));

        let decoded = decode_wav(&wav_bytes).unwrap();
        assert_eq!(decoded.sample_rate, 16_000);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.samples, vec![0, 16383, -16383, 32767, -32767]);
    }

    #[test]
    fn writer_and_reader_mono_and_stereo_roundtrip() {
        for (channels, samples) in [(1_u16, vec![100_i16, -200, 32767, -32768]), (2_u16, vec![10, 20, -30, 40])] {
            let tmp = TempFileGuard::new("roundtrip");
            let mut writer = WavWriter::create(&tmp.0, 16_000, channels).unwrap();
            writer.write(&samples).unwrap();
            writer.close().unwrap();

            let audio = read_wav(&tmp.0).unwrap();
            assert_eq!(audio.sample_rate, 16_000);
            assert_eq!(audio.channels, channels);
            assert_eq!(audio.samples, samples);
        }
    }

    #[test]
    fn writer_rejects_invalid_format_and_closed_writes() {
        let tmp = TempFileGuard::new("invalid");
        assert!(WavWriter::create(&tmp.0, 0, 1).is_err());
        assert!(WavWriter::create(&tmp.0, 16_000, 0).is_err());

        let mut writer = WavWriter::create(&tmp.0, 16_000, 1).unwrap();
        writer.close().unwrap();
        assert!(writer.write(&[1, 2, 3]).is_err());
    }

    #[test]
    fn repair_wav_fixes_header_and_trailing_incomplete_frame() {
        let tmp = TempFileGuard::new("repair");
        let mut raw = Vec::new();
        raw.extend_from_slice(&wav_header(16_000, 2, 0));
        raw.extend_from_slice(&123_i16.to_le_bytes());
        raw.extend_from_slice(&(-456_i16).to_le_bytes());
        raw.push(0xAB);
        fs::write(&tmp.0, &raw).unwrap();

        repair_wav(&tmp.0).unwrap();

        let audio = read_wav(&tmp.0).unwrap();
        assert_eq!(audio.sample_rate, 16_000);
        assert_eq!(audio.channels, 2);
        assert_eq!(audio.samples, vec![123, -456]);
    }

    #[test]
    fn read_wav_forged_data_size_errors_without_huge_allocation() {
        let mut bytes = wav_header(16_000, 1, 0).to_vec();
        bytes[40..44].copy_from_slice(&0xFFFF_FFF0_u32.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 2, 0]);
        let err = decode_wav(&bytes).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn read_wav_skips_unknown_chunks() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"JUNK");
        buf.extend_from_slice(&3_u32.to_le_bytes());
        buf.extend_from_slice(b"abc\0");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&1_u16.to_le_bytes());
        buf.extend_from_slice(&16_000_u32.to_le_bytes());
        buf.extend_from_slice(&32_000_u32.to_le_bytes());
        buf.extend_from_slice(&2_u16.to_le_bytes());
        buf.extend_from_slice(&16_u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&4_u32.to_le_bytes());
        buf.extend_from_slice(&42_i16.to_le_bytes());
        buf.extend_from_slice(&(-42_i16).to_le_bytes());

        let audio = decode_wav(&buf).unwrap();
        assert_eq!(audio.sample_rate, 16_000);
        assert_eq!(audio.channels, 1);
        assert_eq!(audio.samples, vec![42, -42]);
    }
}
