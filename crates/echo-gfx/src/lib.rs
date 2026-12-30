//! echo-gfx: compositor bootstrap, D3D11/D2D/DirectWrite devices, drawing surfaces,
//! painting primitives, text, images and offscreen PNG rendering.
//! Knows nothing about Echo. Windows only.
#![cfg(windows)]

pub mod anim;
pub mod golden;
pub mod metrics;
mod effects;
mod gfx;
mod glass;
mod image;
mod lru;
mod math_text;
mod paint;
mod painter;
mod render;
mod surface;
pub mod svg_path;
mod wallpaper;
mod text;
mod window;
pub use anim::{motion_prefs, set_reduced_motion};
pub use effects::{tint_matrix_values, BlendMode, BlurOptimization, BorderMode, CompositeMode, Effect};
pub use gfx::{Gfx, GfxKind};
pub use math_text::{measure_math, MathMetrics, MATH_FONT};
pub use glass::{
    decide_transparency, effective_backdrop, enable_host_backdrop, shadow_layers, system_dark, Appearance, Backdrop,
    Glass,
    GlassStyle,
};
pub use surface::Surface;
pub use wallpaper::Wallpaper;
pub use image::encode_png;
pub use image::{ensure_com, Image, ImageCache};
pub use painter::{release_thread_caches, Brush, Color, GradientStop, Painter, Rect};
pub use render::{render_png, render_raster, Raster};
pub use text::{
    cache_sizes, icon_font, measure_text, Align, TextMetrics, TextStyle, VAlign, FORMAT_CACHE_CAP, ICON_FONT,
    LAYOUT_CACHE_CAP,
};
pub use window::WindowTarget;
pub use windows;
pub use windows::core::Result;
