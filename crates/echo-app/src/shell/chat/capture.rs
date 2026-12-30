//! `/screen` and `/ocr`: a picture of the screen, or the text read from it, as an attachment.

use echo_core::{chat::FileAttachment, i18n::tr, slash::ScreenMode};
use echo_platform::{
    monitors::Monitor,
    screen::{self, CapturedImage},
};
use std::path::Path;

/// Where the pixels and the text come from; tests use a fake.
pub trait Source {
    fn screen(&self) -> Result<CapturedImage, String>;
    /// All monitors together.
    fn desktop(&self) -> Result<CapturedImage, String>;
    /// The window the user was in before the chat; the screen when there is none.
    fn window(&self) -> Result<CapturedImage, String>;
    fn clipboard(&self) -> Option<CapturedImage>;
    fn read_text(&self, image: &CapturedImage) -> Result<String, String>;
}

/// The real screen, clipboard and Windows OCR. `region` is the monitor to capture.
pub struct System {
    pub monitor: Option<Monitor>,
    /// Where the window under the chat is.
    pub below: Option<echo_core::screen_side::Rect>,
}

impl Source for System {
    fn screen(&self) -> Result<CapturedImage, String> {
        match &self.monitor {
            Some(monitor) => screen::capture_monitor(monitor),
            None => screen::capture_primary_monitor(),
        }
        .map_err(|e| e.to_string())
    }

    fn desktop(&self) -> Result<CapturedImage, String> {
        screen::capture_virtual_screen().map_err(|e| e.to_string())
    }

    fn window(&self) -> Result<CapturedImage, String> {
        match self.below {
            Some(rect) => screen::capture_region_clamped(rect).map_err(|e| e.to_string()),
            None => self.screen(),
        }
    }

    fn clipboard(&self) -> Option<CapturedImage> {
        screen::get_clipboard_captured_image().ok().flatten()
    }

    fn read_text(&self, image: &CapturedImage) -> Result<String, String> {
        screen::recognize_image(image, None).map(|r| r.text).map_err(|e| e.to_string())
    }
}

/// `/screen` or `/ocr` with whatever was typed after it.
pub fn command(line: &str) -> Option<(ScreenMode, String)> {
    let line = line.trim();
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let mode = match word.to_lowercase().as_str() {
        "/screen" | "/capture" | "/скріншот" => ScreenMode::Screen,
        "/ocr" => ScreenMode::Ocr,
        _ => return None,
    };
    Some((mode, rest.trim().to_owned()))
}

/// Saves what `mode` asks for under `dir` and describes it as an attachment.
/// `/ocr` reads a picture on the clipboard first, the screen otherwise.
pub fn take(source: &dyn Source, mode: ScreenMode, dir: &Path, now_ms: i64) -> Result<FileAttachment, String> {
    let (name, mime, bytes) = if mode == ScreenMode::Ocr {
        let image = match source.clipboard() {
            Some(image) => image,
            None => source.screen()?,
        };
        let text = source.read_text(&image)?;
        if text.trim().is_empty() {
            return Err(tr("No text was recognized.").into());
        }
        (format!("ocr-{now_ms}.txt"), "text/plain", text.into_bytes())
    } else {
        let png = source.screen()?.encode_png().map_err(|e| e.to_string())?;
        (format!("screen-{now_ms}.png"), "image/png", png)
    };
    save_attachment(dir, &name, mime, &bytes)
}

pub fn save_image(image: &CapturedImage, dir: &Path, now_ms: i64) -> Result<FileAttachment, String> {
    save_png(&image.encode_png().map_err(|e| e.to_string())?, dir, now_ms)
}

pub fn save_png(png: &[u8], dir: &Path, now_ms: i64) -> Result<FileAttachment, String> {
    save_attachment(dir, &format!("screen-{now_ms}.png"), "image/png", png)
}

fn save_attachment(dir: &Path, name: &str, mime: &str, bytes: &[u8]) -> Result<FileAttachment, String> {
    let folder = dir.join("captures");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(name);
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(FileAttachment {
        name: name.to_owned(),
        size: bytes.len() as i64,
        path: path.to_string_lossy().into_owned(),
        mime_type: mime.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        clipboard: bool,
        text: &'static str,
    }

    impl Source for Fake {
        fn screen(&self) -> Result<CapturedImage, String> {
            CapturedImage::new(2, 2, vec![255; 16], "screen").map_err(|e| e.to_string())
        }
        fn desktop(&self) -> Result<CapturedImage, String> {
            self.screen()
        }
        fn window(&self) -> Result<CapturedImage, String> {
            self.screen()
        }
        fn clipboard(&self) -> Option<CapturedImage> {
            self.clipboard.then(|| CapturedImage::new(1, 1, vec![0; 4], "clipboard").ok()).flatten()
        }
        fn read_text(&self, image: &CapturedImage) -> Result<String, String> {
            Ok(format!("{}{}", self.text, if self.text.is_empty() { String::new() } else { image.width.to_string() }))
        }
    }

    #[test]
    fn commands_keep_the_question() {
        assert_eq!(command("/screen what is it"), Some((ScreenMode::Screen, "what is it".into())));
        assert_eq!(command("/ocr"), Some((ScreenMode::Ocr, String::new())));
        assert_eq!(command("/screens"), None);
    }

    #[test]
    fn screen_gives_a_png_and_ocr_prefers_the_clipboard() {
        let dir = std::env::temp_dir().join(format!("echo-capture-{}", std::process::id()));
        let shot = take(&Fake { clipboard: false, text: "" }, ScreenMode::Screen, &dir, 1).unwrap();
        assert_eq!(shot.mime_type, "image/png");
        assert!(std::fs::read(&shot.path).unwrap().starts_with(b"\x89PNG"));
        let read = |clipboard| {
            let file = take(&Fake { clipboard, text: "w" }, ScreenMode::Ocr, &dir, 2).unwrap();
            std::fs::read_to_string(file.path).unwrap()
        };
        assert_eq!((read(true).as_str(), read(false).as_str()), ("w1", "w2"));
        assert!(take(&Fake { clipboard: false, text: "" }, ScreenMode::Ocr, &dir, 3).is_err());
        let img = CapturedImage::new(2, 2, vec![255; 16], "clipboard").unwrap();
        let pasted = save_image(&img, &dir, 4).unwrap();
        assert_eq!(pasted.name, "screen-4.png");
        assert_eq!(pasted.mime_type, "image/png");
        assert!(pasted.size > 0);
        assert!(std::fs::read(&pasted.path).unwrap().starts_with(b"\x89PNG"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
