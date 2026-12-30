use std::error::Error;
use std::f64::consts::PI;
use std::fmt;

const TARGET_RATE: i64 = 16_000;
const FILTER_RADIUS: i64 = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcmFormatError {
    pub bits: u16,
    pub channels: usize,
}

impl fmt::Display for PcmFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported PCM format: {}-bit, {} channels", self.bits, self.channels)
    }
}

impl Error for PcmFormatError {}

pub struct Resampler {
    rate: u32,
    data: Vec<f32>,
    base: i64,
    total: i64,
    next: i64,
}

impl Resampler {
    pub fn new(input_rate: u32) -> Self {
        Self { rate: input_rate, data: Vec::new(), base: 0, total: 0, next: 0 }
    }

    pub fn process(&mut self, pcm: &[f32]) -> Vec<f32> {
        let mut out = if self.rate > 0 {
            Vec::with_capacity((pcm.len() * TARGET_RATE as usize) / self.rate as usize + 1)
        } else {
            Vec::new()
        };
        self.process_into(pcm, &mut out);
        out
    }

    pub fn process_into(&mut self, pcm: &[f32], out: &mut Vec<f32>) {
        out.clear();
        self.run(pcm, false, out);
    }

    pub fn flush(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        self.flush_into(&mut out);
        out
    }

    pub fn flush_into(&mut self, out: &mut Vec<f32>) {
        out.clear();
        self.run(&[], true, out);
    }

    fn run(&mut self, pcm: &[f32], is_final: bool, out: &mut Vec<f32>) {
        if self.rate == 0 {
            return;
        }
        self.data.extend_from_slice(pcm);
        self.total += pcm.len() as i64;

        let rate_i64 = i64::from(self.rate);
        let rate_f64 = f64::from(self.rate);
        let cutoff = (7000.0 / rate_f64).min(0.45);
        let radius_f64 = FILTER_RADIUS as f64;

        while self.next * rate_i64 < self.total * TARGET_RATE {
            let pos = (self.next as f64) * rate_f64 / 16000.0;
            let center = pos.floor() as i64;
            if !is_final && center + FILTER_RADIUS >= self.total {
                break;
            }
            let mut sum = 0.0_f64;
            let mut weight = 0.0_f64;
            for k in (center - FILTER_RADIUS + 1)..=(center + FILTER_RADIUS) {
                let x = k as f64 - pos;
                if x.abs() >= radius_f64 {
                    continue;
                }
                let mut v = if x.abs() > 1e-10 { (2.0 * PI * cutoff * x).sin() / (PI * x) } else { 2.0 * cutoff };
                v *= 0.42 + 0.5 * (PI * x / radius_f64).cos() + 0.08 * (2.0 * PI * x / radius_f64).cos();
                weight += v;
                if k >= self.base && k < self.total {
                    sum += f64::from(self.data[(k - self.base) as usize]) * v;
                }
            }
            out.push((sum / weight) as f32);
            self.next += 1;
        }

        let keep = (self.next * rate_i64 / TARGET_RATE - FILTER_RADIUS).min(self.total);
        if keep > self.base {
            let drop_count = (keep - self.base) as usize;
            self.data.drain(..drop_count);
            self.base = keep;
        }
    }
}

pub fn decode_pcm(data: &[u8], bits: u16, channels: usize, floating: bool) -> Result<Vec<f32>, PcmFormatError> {
    let mut out = Vec::new();
    decode_pcm_into(data, bits, channels, floating, &mut out)?;
    Ok(out)
}

pub fn decode_pcm_into(
    data: &[u8],
    bits: u16,
    channels: usize,
    floating: bool,
    out: &mut Vec<f32>,
) -> Result<(), PcmFormatError> {
    out.clear();
    if channels < 1 || !matches!(bits, 16 | 24 | 32) || (floating && bits != 32) {
        return Err(PcmFormatError { bits, channels });
    }
    let width = usize::from(bits / 8);
    let Some(stride) = width.checked_mul(channels) else {
        return Err(PcmFormatError { bits, channels });
    };
    let frames = data.len() / stride;
    out.reserve(frames);

    for frame in data.chunks_exact(stride) {
        let mut sum = 0.0_f64;
        for sample in frame.chunks_exact(width) {
            let v = if floating {
                let f = f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
                if f.is_finite() {
                    f
                } else {
                    0.0
                }
            } else {
                match bits {
                    16 => f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.0,
                    24 => {
                        let raw = i32::from(sample[0]) | (i32::from(sample[1]) << 8) | (i32::from(sample[2]) << 16);
                        let signed = (raw << 8) >> 8;
                        signed as f32 / 8_388_608.0
                    }
                    32 => i32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]) as f32 / 2_147_483_648.0,
                    _ => unreachable!(),
                }
            };
            sum += f64::from(v);
        }
        out.push((sum / channels as f64) as f32);
    }

    Ok(())
}

pub fn float_to_pcm(pcm: &[f32]) -> Vec<i16> {
    let mut out = Vec::with_capacity(pcm.len());
    float_to_pcm_into(pcm, &mut out);
    out
}

pub fn float_to_pcm_into(pcm: &[f32], out: &mut Vec<i16>) {
    out.clear();
    out.reserve(pcm.len());
    for &sample in pcm {
        out.push((sample.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_chunk_independence_and_rate() {
        let input_rate = 48_000_u32;
        let samples: Vec<f32> =
            (0..4800).map(|i| (2.0 * PI * 440.0 * i as f64 / f64::from(input_rate)).sin() as f32).collect();

        let mut single = Resampler::new(input_rate);
        let mut full = single.process(&samples);
        full.extend(single.flush());

        let mut chunked_resampler = Resampler::new(input_rate);
        let mut chunked = Vec::new();
        for chunk in samples.chunks(317) {
            chunked.extend(chunked_resampler.process(chunk));
        }
        chunked.extend(chunked_resampler.flush());

        assert_eq!(full.len(), 1600);
        assert_eq!(full.len(), chunked.len());
        for (a, b) in full.iter().zip(&chunked) {
            assert!((a - b).abs() < 1e-6, "mismatch across chunk boundary: {a} vs {b}");
        }
    }

    #[test]
    fn resampler_zero_rate_returns_empty() {
        let mut resampler = Resampler::new(0);
        assert!(resampler.process(&[0.1, 0.2]).is_empty());
        assert!(resampler.flush().is_empty());
    }

    #[test]
    fn decode_pcm_variants_and_errors() {
        let pcm16 = [0x00_u8, 0x40, 0x00, 0xC0];
        let mono16 = decode_pcm(&pcm16, 16, 1, false).unwrap();
        assert_eq!(mono16.len(), 2);
        assert!((mono16[0] - 0.5).abs() < 1e-5);
        assert!((mono16[1] + 0.5).abs() < 1e-5);

        let stereo16 = decode_pcm(&pcm16, 16, 2, false).unwrap();
        assert_eq!(stereo16.len(), 1);
        assert!(stereo16[0].abs() < 1e-6);

        let pcm24 = [0x00_u8, 0x00, 0x40, 0x00, 0x00, 0xC0];
        let mono24 = decode_pcm(&pcm24, 24, 1, false).unwrap();
        assert!((mono24[0] - 0.5).abs() < 1e-5);
        assert!((mono24[1] + 0.5).abs() < 1e-5);

        let mut pcm32 = Vec::new();
        pcm32.extend_from_slice(&(i32::MAX / 2).to_le_bytes());
        let mono32 = decode_pcm(&pcm32, 32, 1, false).unwrap();
        assert!((mono32[0] - 0.5).abs() < 1e-5);

        let mut f32_bytes = Vec::new();
        f32_bytes.extend_from_slice(&0.25_f32.to_le_bytes());
        f32_bytes.extend_from_slice(&f32::NAN.to_le_bytes());
        let decoded_f32 = decode_pcm(&f32_bytes, 32, 1, true).unwrap();
        assert!((decoded_f32[0] - 0.25).abs() < 1e-6);
        assert!(decoded_f32[1].abs() < 1e-6);

        assert!(decode_pcm(&[], 16, 0, false).is_err());
        assert!(decode_pcm(&[], 8, 1, false).is_err());
        assert!(decode_pcm(&[], 16, 1, true).is_err());
    }

    #[test]
    fn float_to_pcm_clamps() {
        let out = float_to_pcm(&[-1.5, -1.0, 0.0, 1.0, 1.5]);
        assert_eq!(out, vec![-32767, -32767, 0, 32767, 32767]);
    }
}
