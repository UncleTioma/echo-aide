use echo_core::screen_side::Rect;

use crate::monitors::Monitor;

pub fn rect_from_xywh(x: i32, y: i32, width: i32, height: i32) -> Option<Rect> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let right = x.checked_add(width)?;
    let bottom = y.checked_add(height)?;
    Some(Rect::new(x, y, right, bottom))
}

pub fn normalize_rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Option<Rect> {
    let r = Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
    (!r.is_empty()).then_some(r)
}

pub fn virtual_bounds(rects: &[Rect]) -> Option<Rect> {
    let mut acc: Option<Rect> = None;
    for &r in rects {
        if r.is_empty() {
            continue;
        }
        acc = Some(match acc {
            None => r,
            Some(cur) => Rect::new(
                cur.left.min(r.left),
                cur.top.min(r.top),
                cur.right.max(r.right),
                cur.bottom.max(r.bottom),
            ),
        });
    }
    acc
}

pub fn clamp_region(region: Rect, bounds: Rect) -> Option<Rect> {
    if region.is_empty() || bounds.is_empty() {
        return None;
    }
    let r = Rect::new(
        region.left.max(bounds.left),
        region.top.max(bounds.top),
        region.right.min(bounds.right),
        region.bottom.min(bounds.bottom),
    );
    (!r.is_empty()).then_some(r)
}

pub fn scale_dip(value: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi } as i64;
    let v = i64::from(value);
    let scaled = if v >= 0 { (v * dpi + 48) / 96 } else { -(((-v) * dpi + 48) / 96) };
    scaled.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub fn logical_to_physical_unclamped(logical: Rect, origin_phys: (i32, i32), dpi: u32) -> Option<Rect> {
    if logical.is_empty() {
        return None;
    }
    let left = origin_phys.0.checked_add(scale_dip(logical.left, dpi))?;
    let top = origin_phys.1.checked_add(scale_dip(logical.top, dpi))?;
    let right = origin_phys.0.checked_add(scale_dip(logical.right, dpi))?;
    let bottom = origin_phys.1.checked_add(scale_dip(logical.bottom, dpi))?;
    let r = Rect::new(left, top, right, bottom);
    (!r.is_empty()).then_some(r)
}

pub fn logical_to_physical(logical: Rect, monitor: &Monitor) -> Option<Rect> {
    let phys = logical_to_physical_unclamped(logical, (monitor.rect.left, monitor.rect.top), monitor.dpi)?;
    clamp_region(phys, monitor.rect)
}

pub fn intersection_area(a: Rect, b: Rect) -> i64 {
    clamp_region(a, b).map_or(0, |r| i64::from(r.width()) * i64::from(r.height()))
}

pub fn monitor_for_point(monitors: &[Monitor], x: i32, y: i32) -> Option<usize> {
    monitors.iter().position(|m| m.rect.contains(x, y))
}

pub fn monitor_for_rect(monitors: &[Monitor], rect: Rect) -> Option<usize> {
    if rect.is_empty() {
        return None;
    }
    monitors
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| {
            let area = intersection_area(m.rect, rect);
            (area > 0).then_some((idx, area))
        })
        .max_by_key(|&(_, area)| area)
        .map(|(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(left: i32, top: i32, right: i32, bottom: i32, dpi: u32, primary: bool) -> Monitor {
        let rect = Rect::new(left, top, right, bottom);
        Monitor { handle: 1, rect, work: rect, dpi, primary }
    }

    #[test]
    fn rect_from_xywh_validates_dimensions_and_overflow() {
        assert_eq!(rect_from_xywh(-1920, 0, 1920, 1080), Some(Rect::new(-1920, 0, 0, 1080)));
        assert_eq!(rect_from_xywh(0, 0, 0, 10), None);
        assert_eq!(rect_from_xywh(0, 0, 10, -5), None);
        assert_eq!(rect_from_xywh(i32::MAX, 0, 1, 10), None);
    }

    #[test]
    fn normalize_rect_handles_reversed_drag() {
        assert_eq!(normalize_rect(200, 300, 50, 100), Some(Rect::new(50, 100, 200, 300)));
        assert_eq!(normalize_rect(10, 10, 10, 20), None);
    }

    #[test]
    fn virtual_bounds_supports_negative_monitors() {
        let rects = [Rect::new(0, 0, 1920, 1080), Rect::new(-1280, 120, 0, 840), Rect::default()];
        assert_eq!(virtual_bounds(&rects), Some(Rect::new(-1280, 0, 1920, 1080)));
        assert_eq!(virtual_bounds(&[]), None);
        assert_eq!(virtual_bounds(&[Rect::new(5, 5, 5, 10)]), None);
    }

    #[test]
    fn clamp_region_clips_and_rejects_disjoint() {
        let bounds = Rect::new(-1920, 0, 1920, 1080);
        assert_eq!(clamp_region(Rect::new(-2000, -50, 100, 200), bounds), Some(Rect::new(-1920, 0, 100, 200)));
        assert_eq!(clamp_region(Rect::new(1920, 0, 2000, 100), bounds), None);
        assert_eq!(clamp_region(Rect::new(10, 10, 10, 20), bounds), None);
    }

    #[test]
    fn dpi_scaling_and_clamping_to_monitor() {
        assert_eq!(scale_dip(100, 96), 100);
        assert_eq!(scale_dip(100, 144), 150);
        assert_eq!(scale_dip(101, 144), 152);
        assert_eq!(scale_dip(-100, 144), -150);
        assert_eq!(scale_dip(100, 0), 100);

        let m = mon(-1920, 0, 0, 1080, 144, false);
        let logical = Rect::new(10, 20, 2000, 220);
        assert_eq!(logical_to_physical(logical, &m), Some(Rect::new(-1905, 30, 0, 330)));
    }

    #[test]
    fn monitor_lookup_by_point_and_overlap() {
        let monitors = [mon(0, 0, 1920, 1080, 96, true), mon(-1920, 0, 0, 1080, 144, false)];
        assert_eq!(monitor_for_point(&monitors, 100, 100), Some(0));
        assert_eq!(monitor_for_point(&monitors, -100, 100), Some(1));
        assert_eq!(monitor_for_point(&monitors, 1920, 100), None);

        assert_eq!(monitor_for_rect(&monitors, Rect::new(-100, 0, 500, 100)), Some(0));
        assert_eq!(monitor_for_rect(&monitors, Rect::new(-500, 0, 50, 100)), Some(1));
        assert_eq!(monitor_for_rect(&monitors, Rect::new(3000, 0, 3100, 100)), None);
    }
}
