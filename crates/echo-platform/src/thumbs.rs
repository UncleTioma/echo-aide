//! Live DWM window previews: register, aspect-fit, update without flicker, and unregister.

use crate::windows::info::{hwnd, is_minimized};
use ::windows::core::{Result, BOOL};
use ::windows::Win32::Foundation::{RECT, SIZE};
use ::windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use ::windows::Win32::UI::HiDpi::GetDpiForWindow;
use ::windows::Win32::UI::WindowsAndMessaging::IsWindow;
use echo_core::apps::WindowId;
use echo_core::screen_side::Rect;
use std::collections::{HashMap, HashSet};

/// Converts DIPs to physical pixels at `dpi` (0 defaults to 96).
pub fn dip_to_px(dip: f32, dpi: u32) -> i32 {
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    (dip * scale).round() as i32
}

/// Converts a DIP `(x, y, width, height)` box into physical pixel [`Rect`].
pub fn rect_dip_to_px(x: f32, y: f32, width: f32, height: f32, dpi: u32) -> Rect {
    let left = dip_to_px(x, dpi);
    let top = dip_to_px(y, dpi);
    let w = dip_to_px(width.max(0.0), dpi).max(0);
    let h = dip_to_px(height.max(0.0), dpi).max(0);
    Rect::new(left, top, left + w, top + h)
}

/// Fits `(src_w, src_h)` inside `dst` while preserving aspect ratio, centered.
/// Does not upscale smaller windows above 1:1 when `allow_upscale` is false.
pub fn fit_aspect(src_w: i32, src_h: i32, dst: Rect, allow_upscale: bool) -> Rect {
    if dst.is_empty() || src_w <= 0 || src_h <= 0 {
        return dst;
    }
    let dw = dst.width() as f64;
    let dh = dst.height() as f64;
    let sw = src_w as f64;
    let sh = src_h as f64;
    let mut scale = (dw / sw).min(dh / sh);
    if !allow_upscale {
        scale = scale.min(1.0);
    }
    let w = ((sw * scale).round() as i32).clamp(1, dst.width());
    let h = ((sh * scale).round() as i32).clamp(1, dst.height());
    let x = dst.left + (dst.width() - w) / 2;
    let y = dst.top + (dst.height() - h) / 2;
    Rect::new(x, y, x + w, y + h)
}

/// Fits `(src_w, src_h)` inside `dst` preserving aspect ratio without upscaling tiny windows.
pub fn aspect_fit(src_w: i32, src_h: i32, dst: Rect) -> Rect {
    fit_aspect(src_w, src_h, dst, false)
}

/// Splits `bounds` horizontally into `count` side-by-side preview slots separated by `gap`.
pub fn layout_row(bounds: Rect, count: usize, gap: i32) -> Vec<Rect> {
    if count == 0 || bounds.is_empty() {
        return Vec::new();
    }
    let gap = gap.max(0);
    let total_gap = i32::try_from(count - 1).unwrap_or(i32::MAX).saturating_mul(gap);
    let avail = (bounds.width() - total_gap).max(0);
    let base_w = avail / count as i32;
    let extra = avail % count as i32;
    let mut out = Vec::with_capacity(count);
    let mut x = bounds.left;
    for i in 0..count {
        let w = base_w + i32::from(i < extra as usize);
        out.push(Rect::new(x, bounds.top, x + w, bounds.bottom));
        x += w + gap;
    }
    out
}

/// DPI of `window`, or 96 when unknown.
pub fn window_dpi(window: WindowId) -> u32 {
    if window == 0 {
        return 96;
    }
    // SAFETY: plain query; invalid handles return 0.
    let dpi = unsafe { GetDpiForWindow(hwnd(window)) };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

fn is_valid_window(window: WindowId) -> bool {
    window != 0
        // SAFETY: plain query on a window handle.
        && unsafe { IsWindow(Some(hwnd(window))) }.as_bool()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbnailProps {
    pub dest: Rect,
    pub opacity: u8,
    pub visible: bool,
    pub client_area_only: bool,
}

/// RAII handle to a DWM thumbnail registration. Unregisters automatically on drop.
pub struct Thumbnail {
    handle: isize,
    dest: WindowId,
    source: WindowId,
    last_props: Option<ThumbnailProps>,
}

impl Thumbnail {
    /// Registers `source` as a live DWM thumbnail inside `dest` (even if `source` is minimized,
    /// DWM retains its last frame).
    pub fn register(dest: WindowId, source: WindowId) -> Result<Self> {
        // SAFETY: both HWNDs are passed to DwmRegisterThumbnail; the returned id is owned by `Self`.
        let handle = unsafe { DwmRegisterThumbnail(hwnd(dest), hwnd(source))? };
        Ok(Self { handle, dest, source, last_props: None })
    }

    pub fn dest(&self) -> WindowId {
        self.dest
    }

    pub fn source(&self) -> WindowId {
        self.source
    }

    pub fn is_minimized(&self) -> bool {
        is_minimized(self.source)
    }

    /// Current thumbnail source dimensions in physical pixels (or last cached frame if minimized).
    pub fn source_size(&self) -> Result<(i32, i32)> {
        // SAFETY: `self.handle` is a live thumbnail handle until Drop.
        let SIZE { cx, cy } = unsafe { DwmQueryThumbnailSourceSize(self.handle)? };
        Ok((cx, cy))
    }

    /// Updates thumbnail properties only when `props` changed, avoiding DWM flicker.
    pub fn update(&mut self, props: ThumbnailProps) -> Result<()> {
        if self.last_props == Some(props) {
            return Ok(());
        }
        let dwm_props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: props.dest.left,
                top: props.dest.top,
                right: props.dest.right,
                bottom: props.dest.bottom,
            },
            rcSource: RECT::default(),
            opacity: props.opacity,
            fVisible: BOOL::from(props.visible),
            fSourceClientAreaOnly: BOOL::from(props.client_area_only),
        };
        // SAFETY: `self.handle` is valid and `dwm_props` lives through the synchronous call.
        unsafe { DwmUpdateThumbnailProperties(self.handle, &dwm_props)? };
        self.last_props = Some(props);
        Ok(())
    }

    /// Queries the window's live source size and aspect-fits it into `slot`.
    pub fn update_fit(&mut self, slot: Rect, opacity: u8, visible: bool, client_area_only: bool) -> Result<()> {
        let fitted = match self.source_size() {
            Ok((w, h)) if w > 0 && h > 0 => aspect_fit(w, h, slot),
            _ => slot,
        };
        self.update(ThumbnailProps { dest: fitted, opacity, visible, client_area_only })
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        if self.handle != 0 {
            // SAFETY: `self.handle` came from `DwmRegisterThumbnail` and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(self.handle) };
            self.handle = 0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewSlot {
    pub source: WindowId,
    pub dest: Rect,
    pub opacity: u8,
    pub client_area_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DipPreviewSlot {
    pub source: WindowId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: u8,
    pub client_area_only: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DiffPlan {
    remove: Vec<WindowId>,
    keep: Vec<WindowId>,
    add: Vec<WindowId>,
}

fn plan_diff(existing: impl Iterator<Item = WindowId>, desired: &[PreviewSlot], dest: WindowId) -> DiffPlan {
    let mut want_ids = HashSet::with_capacity(desired.len());
    for slot in desired {
        if slot.source != 0 && slot.source != dest {
            want_ids.insert(slot.source);
        }
    }
    let existing_set: HashSet<WindowId> = existing.collect();
    let mut remove: Vec<WindowId> = existing_set.difference(&want_ids).copied().collect();
    remove.sort_unstable();

    let mut seen = HashSet::new();
    let mut keep = Vec::new();
    let mut add = Vec::new();
    for slot in desired {
        if slot.source == 0 || slot.source == dest || !seen.insert(slot.source) {
            continue;
        }
        if existing_set.contains(&slot.source) {
            keep.push(slot.source);
        } else {
            add.push(slot.source);
        }
    }
    DiffPlan { remove, keep, add }
}

/// Manages a strip of hover previews on one destination window without flickering on mouse move.
pub struct ThumbnailStrip {
    dest: WindowId,
    thumbs: HashMap<WindowId, Thumbnail>,
}

impl ThumbnailStrip {
    pub fn new(dest: WindowId) -> Self {
        Self { dest, thumbs: HashMap::new() }
    }

    pub fn dest(&self) -> WindowId {
        self.dest
    }

    pub fn set_dest(&mut self, dest: WindowId) {
        if self.dest != dest {
            self.clear();
            self.dest = dest;
        }
    }

    pub fn active_count(&self) -> usize {
        self.thumbs.len()
    }

    pub fn contains(&self, source: WindowId) -> bool {
        self.thumbs.contains_key(&source)
    }

    pub fn clear(&mut self) {
        self.thumbs.clear();
    }

    /// Synchronizes active thumbnails to `slots`. Existing thumbnails stay registered and are only
    /// updated when their fitted destination rectangle, opacity, or flags actually change.
    pub fn sync(&mut self, slots: &[PreviewSlot]) -> usize {
        if !is_valid_window(self.dest) {
            self.clear();
            return 0;
        }
        let plan = plan_diff(self.thumbs.keys().copied(), slots, self.dest);
        for id in plan.remove {
            self.thumbs.remove(&id);
        }

        let mut seen = HashSet::new();
        for slot in slots {
            if slot.source == 0 || slot.source == self.dest || !seen.insert(slot.source) {
                continue;
            }
            if !self.thumbs.contains_key(&slot.source) {
                if !is_valid_window(slot.source) {
                    continue;
                }
                match Thumbnail::register(self.dest, slot.source) {
                    Ok(thumb) => {
                        self.thumbs.insert(slot.source, thumb);
                    }
                    Err(e) => {
                        crate::warn!("dwm thumbnail register ({}) failed: {e}", slot.source);
                        continue;
                    }
                }
            }
            if let Some(thumb) = self.thumbs.get_mut(&slot.source) {
                let visible = !slot.dest.is_empty() && slot.opacity > 0;
                if let Err(e) = thumb.update_fit(slot.dest, slot.opacity, visible, slot.client_area_only) {
                    crate::warn!("dwm thumbnail update ({}) failed: {e}", slot.source);
                    self.thumbs.remove(&slot.source);
                }
            }
        }
        self.thumbs.len()
    }

    /// Converts DIP preview rectangles using the destination window's DPI and syncs.
    pub fn sync_dip(&mut self, slots: &[DipPreviewSlot]) -> usize {
        let dpi = window_dpi(self.dest);
        let px_slots: Vec<PreviewSlot> = slots
            .iter()
            .map(|s| PreviewSlot {
                source: s.source,
                dest: rect_dip_to_px(s.x, s.y, s.width, s.height, dpi),
                opacity: s.opacity,
                client_area_only: s.client_area_only,
            })
            .collect();
        self.sync(&px_slots)
    }

    /// Convenience helper for laying out several window previews side by side in `bounds`.
    pub fn sync_row(
        &mut self,
        bounds: Rect,
        windows: &[WindowId],
        gap: i32,
        opacity: u8,
        client_area_only: bool,
    ) -> usize {
        let rects = layout_row(bounds, windows.len(), gap);
        let slots: Vec<PreviewSlot> = windows
            .iter()
            .zip(rects)
            .map(|(&source, dest)| PreviewSlot { source, dest, opacity, client_area_only })
            .collect();
        self.sync(&slots)
    }
}

impl Drop for ThumbnailStrip {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dip_scaling_rounds_cleanly() {
        assert_eq!(dip_to_px(100.0, 96), 100);
        assert_eq!(dip_to_px(100.0, 144), 150);
        assert_eq!(dip_to_px(100.0, 0), 100);
        assert_eq!(rect_dip_to_px(10.0, 20.0, 200.0, 120.0, 144), Rect::new(15, 30, 315, 210));
    }

    #[test]
    fn aspect_fit_preserves_ratio_and_centers() {
        let dst = Rect::new(0, 0, 200, 200);
        assert_eq!(aspect_fit(1920, 1080, dst), Rect::new(0, 43, 200, 156));
        assert_eq!(aspect_fit(900, 1800, dst), Rect::new(50, 0, 150, 200));
        // Smaller window stays 1:1 centered when upscale is disabled.
        assert_eq!(aspect_fit(80, 60, dst), Rect::new(60, 70, 140, 130));
        assert_eq!(fit_aspect(80, 60, dst, true), Rect::new(0, 25, 200, 175));
        assert_eq!(aspect_fit(0, 100, dst), dst);
    }

    #[test]
    fn layout_row_splits_evenly_with_negative_origin() {
        let b = Rect::new(-100, 10, 110, 110); // width 210
        assert!(layout_row(b, 0, 10).is_empty());
        assert_eq!(layout_row(b, 1, 10), vec![b]);
        // 210 - 2*10 = 190 -> 64, 63, 63
        assert_eq!(
            layout_row(b, 3, 10),
            vec![Rect::new(-100, 10, -36, 110), Rect::new(-26, 10, 37, 110), Rect::new(47, 10, 110, 110),]
        );
    }

    #[test]
    fn diff_plan_preserves_unchanged_slots_without_churn() {
        let slot =
            |id| PreviewSlot { source: id, dest: Rect::new(0, 0, 100, 80), opacity: 255, client_area_only: true };
        let plan = plan_diff([1, 2].into_iter(), &[slot(2), slot(3), slot(99)], 99);
        assert_eq!(plan.remove, vec![1]);
        assert_eq!(plan.keep, vec![2]);
        assert_eq!(plan.add, vec![3]);
    }
}
