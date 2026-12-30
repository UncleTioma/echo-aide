//! Screen capture, clipboard text/image/file access, AI prompt presets, and Windows.Media.Ocr.

mod base64;
pub mod capture;
pub mod clipboard;
pub mod ocr;
pub mod rect;
pub mod service;
pub mod types;

pub use capture::{
    capture_active_window, capture_logical_region, capture_monitor, capture_primary_monitor, capture_region,
    capture_region_clamped, capture_region_xywh, capture_screen, capture_virtual_screen, capture_with_options,
    encode_png, primary_monitor_bounds, virtual_screen_bounds, window_rect_below,
};
pub use clipboard::{
    get_clipboard_captured_image, get_clipboard_files, get_clipboard_image, get_clipboard_text, has_clipboard_files,
    has_clipboard_image, has_clipboard_text, set_clipboard_image, set_clipboard_text, set_private_text,
};
pub use ocr::{available_languages, is_language_available, ocr_support_summary, recognize_bgra, recognize_image};
pub use rect::{
    clamp_region, intersection_area, logical_to_physical, logical_to_physical_unclamped, monitor_for_point,
    monitor_for_rect, normalize_rect, rect_from_xywh, scale_dip, virtual_bounds,
};
pub use service::build_screen_prompt;
pub use types::{
    ActionPreset, CaptureOptions, CapturedImage, OcrLanguageInfo, OcrLine, OcrRect, OcrResult, OcrSupport, OcrWord,
    ProcessRequest, ScreenData, ScreenError,
};
