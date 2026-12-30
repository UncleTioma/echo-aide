//! Pure size / DPI math for surfaces. No Windows calls, so it is unit-tested.

/// Scale factor for a monitor DPI (96 = 1.0).
pub fn dpi_scale(dpi: u32) -> f32 {
    dpi.max(1) as f32 / 96.0
}

/// Device pixels for a length in DIPs. Rounds up so content is never cut; never 0.
pub fn dips_to_px(dips: f32, scale: f32) -> u32 {
    let v = (dips * scale).ceil();
    if v.is_finite() && v >= 1.0 {
        v as u32
    } else {
        1
    }
}

/// Pixel size of a surface for a size in DIPs.
pub fn surface_px(w_dips: f32, h_dips: f32, scale: f32) -> (u32, u32) {
    (dips_to_px(w_dips, scale), dips_to_px(h_dips, scale))
}

/// Transform `[m11, m12, m21, m22, dx, dy]` that maps DIPs to the place inside the
/// shared drawing surface that `BeginDraw` gave us (`offset` is its update offset in px).
pub fn draw_transform(scale: f32, offset: (i32, i32)) -> [f32; 6] {
    [scale, 0.0, 0.0, scale, offset.0 as f32, offset.1 as f32]
}

/// Clip rectangle `[left, top, right, bottom]` in device pixels for the area we may touch.
pub fn draw_clip(size_px: (u32, u32), offset: (i32, i32)) -> [f32; 4] {
    [offset.0 as f32, offset.1 as f32, offset.0 as f32 + size_px.0 as f32, offset.1 as f32 + size_px.1 as f32]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_from_dpi() {
        assert_eq!(dpi_scale(96), 1.0);
        assert_eq!(dpi_scale(144), 1.5);
        assert_eq!(dpi_scale(192), 2.0);
        assert!(dpi_scale(0) > 0.0);
    }

    #[test]
    fn px_rounds_up_and_never_zero() {
        assert_eq!(dips_to_px(100.0, 1.5), 150);
        assert_eq!(dips_to_px(10.2, 1.0), 11);
        assert_eq!(dips_to_px(0.0, 2.0), 1);
        assert_eq!(dips_to_px(-5.0, 2.0), 1);
        assert_eq!(dips_to_px(f32::NAN, 1.0), 1);
        assert_eq!(surface_px(320.0, 120.0, 1.25), (400, 150));
    }

    #[test]
    fn transform_carries_offset() {
        assert_eq!(draw_transform(2.0, (10, -3)), [2.0, 0.0, 0.0, 2.0, 10.0, -3.0]);
    }

    #[test]
    fn clip_is_offset_rect() {
        assert_eq!(draw_clip((100, 50), (8, 4)), [8.0, 4.0, 108.0, 54.0]);
    }
}
