use std::error::Error;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::screen::base64;
use crate::screen::capture;
use crate::timefmt;

#[derive(Debug)]
pub enum ScreenError {
    InvalidDimensions(String),
    InvalidData(String),
    Capture(String),
    Encode(String),
    Clipboard(String),
    Ocr(String),
    Windows(windows::core::Error),
}

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions(msg) => write!(f, "invalid dimensions: {msg}"),
            Self::InvalidData(msg) => write!(f, "invalid data: {msg}"),
            Self::Capture(msg) => write!(f, "capture error: {msg}"),
            Self::Encode(msg) => write!(f, "encode error: {msg}"),
            Self::Clipboard(msg) => write!(f, "clipboard error: {msg}"),
            Self::Ocr(msg) => write!(f, "ocr error: {msg}"),
            Self::Windows(err) => write!(f, "windows error: {err}"),
        }
    }
}

impl Error for ScreenError {}

impl From<windows::core::Error> for ScreenError {
    fn from(err: windows::core::Error) -> Self {
        Self::Windows(err)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureOptions {
    pub full_screen: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA pixels, tightly packed (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
    pub captured_at: String,
    pub source: String,
}

impl CapturedImage {
    pub fn new(width: u32, height: u32, bgra: Vec<u8>, source: impl Into<String>) -> Result<Self, ScreenError> {
        let expected = pixel_byte_len(width, height)?;
        if bgra.len() != expected {
            return Err(ScreenError::InvalidData(format!(
                "expected {expected} pixel bytes for {width}x{height}, got {}",
                bgra.len()
            )));
        }
        Ok(Self { width, height, bgra, captured_at: timefmt::now_utc(), source: source.into() })
    }

    pub fn encode_png(&self) -> Result<Vec<u8>, ScreenError> {
        capture::encode_png(self.width, self.height, &self.bgra)
    }

    pub fn to_screen_data(&self) -> Result<ScreenData, ScreenError> {
        let png = self.encode_png()?;
        let b64 = base64::encode(&png);
        let data_uri = format!("data:image/png;base64,{b64}");
        Ok(ScreenData {
            bgra: self.bgra.clone(),
            png,
            base64: b64,
            data_uri,
            width: self.width,
            height: self.height,
            format: "png".to_string(),
            captured_at: self.captured_at.clone(),
            source: self.source.clone(),
        })
    }

    pub fn into_screen_data(self) -> Result<ScreenData, ScreenError> {
        let png = self.encode_png()?;
        let b64 = base64::encode(&png);
        let data_uri = format!("data:image/png;base64,{b64}");
        Ok(ScreenData {
            bgra: self.bgra,
            png,
            base64: b64,
            data_uri,
            width: self.width,
            height: self.height,
            format: "png".to_string(),
            captured_at: self.captured_at,
            source: self.source,
        })
    }
}

pub(crate) fn pixel_byte_len(width: u32, height: u32) -> Result<usize, ScreenError> {
    if width == 0 || height == 0 {
        return Err(ScreenError::InvalidDimensions("width and height must be positive".into()));
    }
    usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| ScreenError::InvalidDimensions("image byte length overflow".into()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenData {
    #[serde(skip)]
    pub bgra: Vec<u8>,
    #[serde(skip)]
    pub png: Vec<u8>,
    pub base64: String,
    pub data_uri: String,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub captured_at: String,
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPreset {
    Ocr,
    Explain,
    Translate,
    Table,
    CodeFix,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRequest {
    pub image_base64: String,
    pub action: ActionPreset,
    pub custom_prompt: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OcrRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub bounds: OcrRect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<OcrWord>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrResult {
    pub language: String,
    pub text: String,
    pub lines: Vec<OcrLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrLanguageInfo {
    pub tag: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OcrSupport {
    pub available: Vec<OcrLanguageInfo>,
    pub has_en: bool,
    pub has_uk: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_data_json_matches_go_fields() {
        let data = ScreenData {
            bgra: vec![1, 2, 3, 255],
            png: vec![137, 80, 78, 71],
            base64: "AAAA".into(),
            data_uri: "data:image/png;base64,AAAA".into(),
            width: 1,
            height: 1,
            format: "png".into(),
            captured_at: "2026-12-26 12:00:00.000".into(),
            source: "screen_capture".into(),
        };
        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.contains("\"bgra\":"));
        assert!(!json.contains("\"png\":"));
        assert!(json.contains("\"format\":\"png\""));
        assert!(json.contains("\"data_uri\":\"data:image/png;base64,AAAA\""));
        let decoded: ScreenData = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.base64, "AAAA");
        assert_eq!(decoded.width, 1);
        assert!(decoded.bgra.is_empty());
        assert!(decoded.png.is_empty());
    }

    #[test]
    fn action_preset_serde_names() {
        assert_eq!(serde_json::to_string(&ActionPreset::CodeFix).unwrap(), "\"code_fix\"");
        assert_eq!(serde_json::to_string(&ActionPreset::Ocr).unwrap(), "\"ocr\"");
    }
}
