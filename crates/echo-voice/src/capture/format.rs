//! Mix-format description and conversion of raw device packets to 16 kHz mono.

use super::polyphase::Polyphase;
use crate::resample::{decode_pcm_into, PcmFormatError};

pub const TARGET_RATE: u32 = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    Int,
    Float,
}

/// Format of the packets a device delivers (the shared-mode mix format).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixFormat {
    pub rate: u32,
    pub channels: u16,
    /// Container width in bits (16, 24 or 32). 24-in-32 devices report 32.
    pub bits: u16,
    pub kind: SampleKind,
}

impl MixFormat {
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.bits / 8) * usize::from(self.channels)
    }

    pub fn validate(&self) -> Result<(), PcmFormatError> {
        let bad = self.rate == 0
            || self.channels == 0
            || !matches!(self.bits, 16 | 24 | 32)
            || (self.kind == SampleKind::Float && self.bits != 32);
        if bad {
            Err(PcmFormatError { bits: self.bits, channels: usize::from(self.channels) })
        } else {
            Ok(())
        }
    }
}

/// Front-left/right at unity, centre and surrounds at -3 dB, LFE dropped; the sum is clamped.
/// A plain average would make stereo content on a 7.1 device 12 dB quieter.
fn downmix_surround(data: &[u8], fmt: &MixFormat, out: &mut Vec<f32>) {
    let width = usize::from(fmt.bits / 8);
    let ch = usize::from(fmt.channels);
    let read = |s: &[u8]| -> f32 {
        match (fmt.kind, fmt.bits) {
            (SampleKind::Float, _) => {
                let f = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                if f.is_finite() {
                    f
                } else {
                    0.0
                }
            }
            (_, 16) => f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0,
            (_, 24) => {
                let raw = i32::from(s[0]) | (i32::from(s[1]) << 8) | (i32::from(s[2]) << 16);
                ((raw << 8) >> 8) as f32 / 8_388_608.0
            }
            _ => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
        }
    };
    out.clear();
    for frame in data.chunks_exact(width * ch) {
        let mut l = 0.0_f32;
        let mut r = 0.0_f32;
        for (i, s) in frame.chunks_exact(width).enumerate() {
            let v = read(s);
            match i {
                0 => l += v,
                1 => r += v,
                2 => {
                    l += v * 0.707;
                    r += v * 0.707;
                }
                3 => {}
                // Remaining channels alternate left/right (side and rear pairs).
                n if n % 2 == 0 => l += v * 0.707,
                _ => r += v * 0.707,
            }
        }
        out.push(((l + r) * 0.5).clamp(-1.0, 1.0));
    }
}

/// Decodes any supported layout to mono f32 at the device rate.
pub fn to_mono(data: &[u8], fmt: &MixFormat, out: &mut Vec<f32>) -> Result<(), PcmFormatError> {
    fmt.validate()?;
    if fmt.channels > 2 {
        downmix_surround(data, fmt, out);
        Ok(())
    } else {
        decode_pcm_into(data, fmt.bits, usize::from(fmt.channels), fmt.kind == SampleKind::Float, out)
    }
}

/// Raw device packets in, 16 kHz mono f32 out. Keeps resampler state across packets.
pub struct PacketConverter {
    fmt: MixFormat,
    resampler: Option<Polyphase>,
    mono: Vec<f32>,
}

impl PacketConverter {
    pub fn new(fmt: MixFormat) -> Result<Self, PcmFormatError> {
        fmt.validate()?;
        let resampler = (fmt.rate != TARGET_RATE).then(|| Polyphase::new(fmt.rate));
        Ok(Self { fmt, resampler, mono: Vec::new() })
    }

    pub fn format(&self) -> MixFormat {
        self.fmt
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        match self.resampler.as_mut() {
            Some(r) => r.process_into(&self.mono, out),
            None => {
                out.clear();
                out.extend_from_slice(&self.mono);
            }
        }
    }

    /// `silent` packets (AUDCLNT_BUFFERFLAGS_SILENT) carry garbage bytes: only their length counts.
    pub fn convert(
        &mut self,
        data: &[u8],
        frames: usize,
        silent: bool,
        out: &mut Vec<f32>,
    ) -> Result<(), PcmFormatError> {
        if silent {
            self.convert_silence(frames, out);
            return Ok(());
        }
        let take = (frames * self.fmt.frame_bytes()).min(data.len());
        let mut mono = std::mem::take(&mut self.mono);
        let res = to_mono(&data[..take], &self.fmt, &mut mono);
        self.mono = mono;
        res?;
        self.finish(out);
        Ok(())
    }

    /// Feeds `frames` device-rate zeros through the resampler so its state stays continuous.
    pub fn convert_silence(&mut self, frames: usize, out: &mut Vec<f32>) {
        self.mono.clear();
        self.mono.resize(frames, 0.0);
        self.finish(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(rate: u32, channels: u16, bits: u16, kind: SampleKind) -> MixFormat {
        MixFormat { rate, channels, bits, kind }
    }

    fn i16_bytes(v: &[i16]) -> Vec<u8> {
        v.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn int16_mono_and_stereo() {
        let mut out = Vec::new();
        to_mono(&i16_bytes(&[16384, -16384]), &fmt(16000, 1, 16, SampleKind::Int), &mut out).unwrap();
        assert_eq!(out, vec![0.5, -0.5]);
        to_mono(&i16_bytes(&[16384, 0, -32768, -32768]), &fmt(16000, 2, 16, SampleKind::Int), &mut out).unwrap();
        assert_eq!(out, vec![0.25, -1.0]);
    }

    #[test]
    fn int24_sign_extension() {
        // 24-bit little endian: 0x400000 = +0.5, 0xC00000 = -0.5
        let data = [0x00, 0x00, 0x40, 0x00, 0x00, 0xC0];
        let mut out = Vec::new();
        to_mono(&data, &fmt(48000, 1, 24, SampleKind::Int), &mut out).unwrap();
        assert_eq!(out, vec![0.5, -0.5]);
    }

    #[test]
    fn int32_and_float32() {
        let mut out = Vec::new();
        let data: Vec<u8> = [1_073_741_824_i32, -1_073_741_824].iter().flat_map(|s| s.to_le_bytes()).collect();
        to_mono(&data, &fmt(48000, 1, 32, SampleKind::Int), &mut out).unwrap();
        assert_eq!(out, vec![0.5, -0.5]);
        let data: Vec<u8> = [0.25_f32, f32::NAN, -0.75].iter().flat_map(|s| s.to_le_bytes()).collect();
        to_mono(&data, &fmt(48000, 1, 32, SampleKind::Float), &mut out).unwrap();
        assert_eq!(out, vec![0.25, 0.0, -0.75]);
    }

    #[test]
    fn surround_keeps_front_level_and_drops_lfe() {
        // 5.1 float: FL, FR, FC, LFE, BL, BR
        let frame = [0.5_f32, 0.5, 0.0, 1.0, 0.0, 0.0];
        let data: Vec<u8> = frame.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = Vec::new();
        to_mono(&data, &fmt(48000, 6, 32, SampleKind::Float), &mut out).unwrap();
        assert_eq!(out.len(), 1);
        assert!((out[0] - 0.5).abs() < 1e-6, "front pair must stay at 0.5, got {}", out[0]);
    }

    #[test]
    fn eight_channels_decode_and_clamp() {
        let frame = [1.0_f32; 8];
        let data: Vec<u8> = frame.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = Vec::new();
        to_mono(&data, &fmt(48000, 8, 32, SampleKind::Float), &mut out).unwrap();
        assert_eq!(out, vec![1.0]);
        // 8-channel 16-bit goes through the same path
        let data = i16_bytes(&[16384; 8]);
        to_mono(&data, &fmt(48000, 8, 16, SampleKind::Int), &mut out).unwrap();
        assert!(out[0] > 0.5);
    }

    #[test]
    fn rejects_unsupported() {
        let mut out = Vec::new();
        assert!(to_mono(&[0; 4], &fmt(48000, 1, 8, SampleKind::Int), &mut out).is_err());
        assert!(to_mono(&[0; 4], &fmt(48000, 0, 16, SampleKind::Int), &mut out).is_err());
        assert!(to_mono(&[0; 4], &fmt(48000, 1, 24, SampleKind::Float), &mut out).is_err());
        assert!(PacketConverter::new(fmt(0, 1, 16, SampleKind::Int)).is_err());
    }

    #[test]
    fn partial_trailing_frame_is_ignored() {
        let mut out = Vec::new();
        to_mono(&[0, 0, 0, 0, 7], &fmt(16000, 1, 16, SampleKind::Int), &mut out).unwrap();
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn converter_48k_gives_one_third_of_the_samples() {
        let f = fmt(48000, 2, 16, SampleKind::Int);
        let mut conv = PacketConverter::new(f).unwrap();
        let mut out = Vec::new();
        let mut total = 0;
        for _ in 0..100 {
            // 10 ms of stereo at 48 kHz
            let data = i16_bytes(&vec![1000; 480 * 2]);
            conv.convert(&data, 480, false, &mut out).unwrap();
            total += out.len();
        }
        // one second in; the sinc filter holds back its look-ahead
        assert!((15_900..=16_000).contains(&total), "got {total}");
    }

    #[test]
    fn silent_flag_ignores_payload_but_keeps_length() {
        let mut conv = PacketConverter::new(fmt(16000, 1, 16, SampleKind::Int)).unwrap();
        let mut out = Vec::new();
        conv.convert(&[0x55; 320], 160, true, &mut out).unwrap();
        assert_eq!(out.len(), 160);
        assert!(out.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn bypass_at_16k_is_exact() {
        let mut conv = PacketConverter::new(fmt(16000, 1, 16, SampleKind::Int)).unwrap();
        let mut out = Vec::new();
        conv.convert(&i16_bytes(&[8192, -8192, 0]), 3, false, &mut out).unwrap();
        assert_eq!(out, vec![0.25, -0.25, 0.0]);
    }

    #[test]
    fn short_data_is_not_overread() {
        let mut conv = PacketConverter::new(fmt(16000, 1, 16, SampleKind::Int)).unwrap();
        let mut out = Vec::new();
        conv.convert(&[0, 0], 100, false, &mut out).unwrap();
        assert_eq!(out.len(), 1);
    }
}
