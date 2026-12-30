use windows::core::{Interface, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{Buffer, IBuffer};
use windows::Win32::System::WinRT::IBufferByteAccess;

use crate::screen::types::{
    pixel_byte_len, CapturedImage, OcrLanguageInfo, OcrLine, OcrRect, OcrResult, OcrSupport, OcrWord, ScreenError,
};

pub fn available_languages() -> Result<Vec<OcrLanguageInfo>, ScreenError> {
    crate::windows::ensure_com();
    let langs = OcrEngine::AvailableRecognizerLanguages()?;
    let count = langs.Size()?;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let lang = langs.GetAt(i)?;
        out.push(OcrLanguageInfo {
            tag: lang.LanguageTag()?.to_string(),
            display_name: lang.DisplayName()?.to_string(),
        });
    }
    Ok(out)
}

pub fn is_language_available(language: &str) -> Result<bool, ScreenError> {
    let available = available_languages()?;
    let tags: Vec<String> = available.into_iter().map(|l| l.tag).collect();
    Ok(match_language_tag(&tags, language).is_some())
}

pub fn ocr_support_summary() -> Result<OcrSupport, ScreenError> {
    let available = available_languages()?;
    let tags: Vec<String> = available.iter().map(|l| l.tag.clone()).collect();
    Ok(OcrSupport {
        has_en: match_language_tag(&tags, "en").is_some(),
        has_uk: match_language_tag(&tags, "uk").is_some(),
        available,
    })
}

pub(crate) fn match_language_tag<'a>(available: &'a [String], requested: &str) -> Option<&'a str> {
    let req = requested.trim();
    if req.is_empty() {
        return None;
    }
    if let Some(exact) = available.iter().find(|t| t.eq_ignore_ascii_case(req)) {
        return Some(exact.as_str());
    }
    let prefix = req.split(['-', '_']).next().unwrap_or(req);
    available
        .iter()
        .find(|t| t.split(['-', '_']).next().is_some_and(|p| p.eq_ignore_ascii_case(prefix)))
        .map(String::as_str)
}

fn create_engine(language: Option<&str>) -> Result<(OcrEngine, String), ScreenError> {
    let available = available_languages()?;
    let tags: Vec<String> = available.iter().map(|l| l.tag.clone()).collect();

    if let Some(req) = language {
        let Some(matched) = match_language_tag(&tags, req) else {
            return Err(ScreenError::Ocr(format!("OCR language '{req}' is not installed (available: {tags:?})")));
        };
        let lang = Language::CreateLanguage(&HSTRING::from(matched))?;
        let engine = OcrEngine::TryCreateFromLanguage(&lang)
            .map_err(|e| ScreenError::Ocr(format!("failed to initialize OCR for '{matched}': {e}")))?;
        return Ok((engine, matched.to_string()));
    }

    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        let tag = engine.RecognizerLanguage().and_then(|l| l.LanguageTag()).map(|s| s.to_string()).unwrap_or_default();
        return Ok((engine, tag));
    }

    let fallback = match_language_tag(&tags, "uk")
        .or_else(|| match_language_tag(&tags, "en"))
        .or_else(|| tags.first().map(String::as_str))
        .ok_or_else(|| ScreenError::Ocr("no Windows OCR language packs are installed".into()))?;
    let lang = Language::CreateLanguage(&HSTRING::from(fallback))?;
    let engine = OcrEngine::TryCreateFromLanguage(&lang)
        .map_err(|e| ScreenError::Ocr(format!("failed to initialize OCR for '{fallback}': {e}")))?;
    Ok((engine, fallback.to_string()))
}

pub fn recognize_image(image: &CapturedImage, language: Option<&str>) -> Result<OcrResult, ScreenError> {
    recognize_bgra(image.width, image.height, &image.bgra, language)
}

/// Runs `Windows.Media.Ocr` on premultiplied BGRA pixels. Blocking: call off the UI message pump.
pub fn recognize_bgra(width: u32, height: u32, bgra: &[u8], language: Option<&str>) -> Result<OcrResult, ScreenError> {
    let byte_len = pixel_byte_len(width, height)?;
    if bgra.len() != byte_len {
        return Err(ScreenError::InvalidData(format!(
            "expected {byte_len} pixel bytes for {width}x{height}, got {}",
            bgra.len()
        )));
    }

    crate::windows::ensure_com();
    let max_dim = OcrEngine::MaxImageDimension()?;
    if width > max_dim || height > max_dim {
        return Err(ScreenError::InvalidDimensions(format!(
            "image {width}x{height} exceeds Windows OCR max dimension {max_dim}"
        )));
    }

    let (engine, resolved_language) = create_engine(language)?;

    let buf_len = u32::try_from(byte_len)
        .map_err(|_| ScreenError::InvalidDimensions("image exceeds WinRT buffer limit".into()))?;
    let buffer = Buffer::Create(buf_len)?;
    buffer.SetLength(buf_len)?;
    let interop: IBufferByteAccess = buffer.cast()?;
    // SAFETY: `buffer` has capacity and length `byte_len` and stays alive across the copy.
    let dst = unsafe { interop.Buffer()? };
    if dst.is_null() {
        return Err(ScreenError::Ocr("WinRT buffer returned null pointer".into()));
    }
    // SAFETY: `dst` points to `byte_len` writable bytes owned by `buffer`, disjoint from `bgra`.
    unsafe { std::ptr::copy_nonoverlapping(bgra.as_ptr(), dst, byte_len) };

    let ibuf: IBuffer = buffer.cast()?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &ibuf,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Premultiplied,
    )?;

    let raw = engine.RecognizeAsync(&bitmap)?.join()?;
    let raw_lines = raw.Lines()?;
    let line_count = raw_lines.Size()?;
    let mut lines = Vec::with_capacity(line_count as usize);
    for i in 0..line_count {
        let line = raw_lines.GetAt(i)?;
        let line_text = line.Text()?.to_string();
        let raw_words = line.Words()?;
        let word_count = raw_words.Size()?;
        let mut words = Vec::with_capacity(word_count as usize);
        for j in 0..word_count {
            let w = raw_words.GetAt(j)?;
            let b = w.BoundingRect()?;
            words.push(OcrWord {
                text: w.Text()?.to_string(),
                bounds: OcrRect { x: b.X, y: b.Y, width: b.Width, height: b.Height },
            });
        }
        lines.push(OcrLine { text: line_text, words });
    }

    let text = if lines.is_empty() {
        raw.Text()?.to_string()
    } else {
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    };

    Ok(OcrResult { language: resolved_language, text, lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tag_matching() {
        let tags = vec!["en-US".to_string(), "en-GB".to_string(), "uk-UA".to_string()];
        assert_eq!(match_language_tag(&tags, "en"), Some("en-US"));
        assert_eq!(match_language_tag(&tags, "en-gb"), Some("en-GB"));
        assert_eq!(match_language_tag(&tags, "uk"), Some("uk-UA"));
        assert_eq!(match_language_tag(&tags, "uk-UA"), Some("uk-UA"));
        assert_eq!(match_language_tag(&tags, "fr"), None);
        assert_eq!(match_language_tag(&tags, "  "), None);
    }

    #[test]
    fn recognize_bgra_rejects_bad_inputs() {
        assert!(matches!(recognize_bgra(0, 10, &[], None), Err(ScreenError::InvalidDimensions(_))));
        assert!(matches!(recognize_bgra(2, 2, &[0u8; 4], None), Err(ScreenError::InvalidData(_))));
    }

    #[test]
    fn ocr_available_languages_smoke() {
        // Smoke test querying Windows OCR packs without failing if none are installed in CI.
        let summary = ocr_support_summary().unwrap();
        assert_eq!(summary.has_en, summary.available.iter().any(|l| l.tag.to_ascii_lowercase().starts_with("en")));
        assert_eq!(summary.has_uk, summary.available.iter().any(|l| l.tag.to_ascii_lowercase().starts_with("uk")));
    }
}
