//! The volume on the Echo pill: speaker, level track and number, and how they move.
//! The motion is sampled from the app's clock; at rest it asks for no frames.
use super::lucide::{self, Icon};
use super::view::{BarData, Msg};
use echo_core::volume_look;
use echo_motion::{linear_fade, Animated, Spring};
use echo_ui::{Color, Point, Rect, TextAlign, TextOpts, TextStyle, Theme, Ui};
use std::time::Duration;

/// The level is with its new value after about 120 ms, without overshoot.
const GLIDE: Spring = Spring::new(50.0, 1.0);
/// Between the ordinary pill and the volume display.
const FADE_SECS: f64 = 0.1;
/// A fifth of a percent: far below a pixel of the track.
const REST: f64 = 0.002;
const TRACK_H: f32 = 6.0;
/// A shorter track says nothing the number does not.
const TRACK_MIN_W: f32 = 24.0;

#[derive(Clone, Copy, Debug)]
pub struct VolumeMotion {
    shown: bool,
    level: Animated,
    gliding: bool,
    /// Opacity it began at, and when.
    fade: Option<(f64, f64)>,
}

impl Default for VolumeMotion {
    fn default() -> Self {
        VolumeMotion { shown: false, level: Animated::new(0.0, GLIDE), gliding: false, fade: None }
    }
}

impl VolumeMotion {
    /// At rest, showing `shown`; for pictures and tests.
    pub fn settled(shown: Option<f32>) -> Self {
        let mut motion = VolumeMotion::default();
        motion.tick(Duration::ZERO, shown, shown, true);
        motion.tick(Duration::from_secs(1), shown, shown, true);
        motion
    }

    /// Tells the motion what the pill shows (`None`: no volume) and the level of the system.
    /// Returns whether the pill has to be painted.
    pub fn tick(&mut self, now: Duration, shown: Option<f32>, system: Option<f32>, reduced: bool) -> bool {
        let at = now.as_secs_f64();
        let (was_moving, target) = (self.moving(), self.level.target());
        let step = |level: f32| f64::from(volume_look::percent(level)) / 100.0;
        if shown.is_some() != self.shown {
            self.fade = Some((self.opacity(now), at));
            self.shown = shown.is_some();
        }
        if self.fade.is_some_and(|(_, start)| linear_fade(start, at, FADE_SECS) >= 1.0) {
            self.fade = None;
        }
        match shown.map(step) {
            Some(to) if reduced => self.level.jump(at, to),
            // From where it is and as fast as it goes: a held key makes one long glide.
            Some(to) if to != self.level.target() => {
                self.level.retarget(at, to);
                self.gliding = true;
            }
            Some(_) => {}
            // Out of sight it follows the system, so the next change starts from the right place.
            None if self.fade.is_none() => self.level.jump(at, step(system.unwrap_or(0.0))),
            None => {}
        }
        if self.gliding && self.level.is_settled(at, REST) {
            self.level.jump(at, self.level.target());
        }
        self.gliding &= self.level.value(at) != self.level.target();
        was_moving || self.moving() || (self.shown && self.level.target() != target)
    }

    /// Whether the next frame will differ from this one.
    pub fn moving(&self) -> bool {
        self.fade.is_some() || self.gliding
    }

    /// 0: the ordinary pill, 1: the volume display.
    pub fn opacity(&self, now: Duration) -> f64 {
        let to = f64::from(u8::from(self.shown));
        self.fade.map_or(to, |(from, start)| from + (to - from) * linear_fade(start, now.as_secs_f64(), FADE_SECS))
    }

    pub fn level(&self, now: Duration) -> f32 {
        self.level.value(now.as_secs_f64()).clamp(0.0, 1.0) as f32
    }

    /// The number: it changes at once, only the track glides.
    fn percent(&self) -> u8 {
        volume_look::percent(self.level.target() as f32)
    }
}

fn speaker(muted: bool, percent: u8) -> Icon {
    if volume_look::silent(f32::from(percent) / 100.0, muted) {
        Icon::VolumeOff
    } else {
        Icon::Speaker(volume_look::waves(percent))
    }
}

/// Icon, level and number colours. Muted dims all three; the level stays readable.
fn colors(t: &Theme, muted: bool) -> (Color, Color, Color) {
    // In high contrast the pill itself has the accent colour.
    let level = if t.accent == t.accent_bg { t.on_accent } else { t.accent };
    if muted {
        (t.text_dim, level.with_alpha(0.4), t.text_dim)
    } else {
        (t.icon, level, t.text)
    }
}

/// The volume display over the pill `r`; the pill's own background is already there.
pub fn draw(ui: &mut Ui<Msg>, r: Rect, data: &BarData, compact: bool) {
    let motion = &data.volume_motion;
    let (level, percent) = (motion.level(data.now), motion.percent());
    let muted = data.system.muted;
    let icon = speaker(muted, percent);
    let t = ui.theme().clone();
    let (ink, bar, number) = colors(&t, muted);
    if compact {
        // The ring is concentric with the round ends of the pill.
        let center = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let radius = r.w.min(r.h) / 2.0 - 4.0;
        ui.arc(center, radius, 0.0, 360.0, 2.5, t.track);
        if level > 0.0 {
            ui.arc(center, radius, -90.0, 360.0 * level, 2.5, bar);
        }
        // A speaker with fewer waves is lighter on its right: moved a little towards the middle.
        let shift = match icon {
            Icon::Speaker(waves) => f32::from(2 - waves.min(2)),
            _ => 0.0,
        };
        return lucide::draw(ui, icon, Rect::new(r.x + shift, r.y, r.w, r.h), 15.0, ink);
    }
    lucide::draw(ui, icon, Rect::new(r.x + 10.0, r.y, 26.0, r.h), 22.0, ink);
    let style = TextStyle::new(13.0, 600);
    // As wide as the widest number, so that nothing moves between 9, 20 and 100.
    let widest = ui.measure("100%", &style).x.ceil();
    // Digits have no descenders: a line centred by its box would sit below the track.
    let text = Rect::new(r.right() - 15.0 - widest, r.y - 1.0, widest, r.h);
    ui.draw_text(&format!("{percent}%"), text, &style, number, TextOpts { align: TextAlign::End, ellipsis: false });
    let x = r.x + 44.0;
    let track = Rect::new(x, ui.snap(r.y + (r.h - TRACK_H) / 2.0), (text.x - 10.0 - x).max(0.0), TRACK_H);
    if track.w < TRACK_MIN_W {
        return;
    }
    ui.fill(track, TRACK_H / 2.0, t.track);
    if let Some((w, h)) = volume_look::fill(level, (track.w, track.h)) {
        ui.fill(Rect::new(track.x + (track.h - h) / 2.0, track.y + (track.h - h) / 2.0, w, h), h / 2.0, bar);
    }
}

#[cfg(test)]
mod tests {
    use super::super::damage::{damage, Damage};
    use super::super::render::sample_data;
    use super::super::view::{self, PanelKind};
    use super::*;
    use echo_core::pill::Volume;
    use echo_core::{pill_input::inline::FieldView, textbox::TextBox};
    use echo_ui::{DrawOp, Frame, Input, RecordingCanvas, Session};

    const NOW: Duration = Duration::from_secs(10);

    fn ms(n: u64) -> Duration {
        NOW + Duration::from_millis(n)
    }

    fn at_volume(level: f32) -> BarData {
        let mut data = sample_data();
        data.now = NOW;
        data.pill.volume = Some(Volume { value: level, changed_at: NOW });
        data.volume_motion = VolumeMotion::settled(Some(level));
        data
    }

    fn paint(r: Rect, f: impl Fn(&mut Ui<Msg>, Rect)) -> (Frame<Msg>, Vec<DrawOp>) {
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| {
            let r = ui.remaining();
            f(ui, r);
        });
        (session.frame().clone(), canvas.ops)
    }

    fn pill(data: &BarData, compact: bool) -> (Frame<Msg>, Vec<DrawOp>) {
        let r = Rect::new(0.0, 0.0, if compact { 36.0 } else { 236.0 }, 44.0);
        paint(r, |ui, r| view::draw_pill(ui, r, data, compact))
    }

    fn texts(ops: &[DrawOp]) -> Vec<(&str, Color)> {
        ops.iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, color, .. } => Some((text.as_str(), *color)),
                _ => None,
            })
            .collect()
    }

    /// The filled part of the track: the last thing drawn at the track's height.
    fn level_fill(ops: &[DrawOp]) -> Option<(f32, Color)> {
        let bars: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::FillRRect { rect, color, .. } if rect.h == TRACK_H => Some((rect.w, *color)),
                _ => None,
            })
            .collect();
        (bars.len() == 2).then(|| bars[1])
    }

    fn acts(frame: &Frame<Msg>, action: &Msg) -> bool {
        frame.hits.iter().any(|h| h.action.as_ref() == Some(action))
    }

    #[test]
    fn the_level_glides_there_and_then_nothing_is_scheduled() {
        let mut m = VolumeMotion::default();
        assert!(!m.tick(NOW, None, Some(0.3), false) && !m.moving());
        assert!(m.tick(NOW, Some(0.4), Some(0.4), false));
        // It starts where the system was, and the number is there at once.
        assert_eq!((m.level(NOW), m.percent()), (0.3, 40));
        let mut last = 0.3;
        for t in (16..=112).step_by(16) {
            m.tick(ms(t), Some(0.4), Some(0.4), false);
            let level = m.level(ms(t));
            assert!(level > last && level <= 0.4, "{t} ms: {level}");
            last = level;
        }
        assert!(last > 0.395, "{last}");
        // The frame that comes to rest is painted, later ones are not.
        assert!(m.tick(ms(200), Some(0.4), Some(0.4), false));
        assert_eq!((m.level(ms(200)), m.moving()), (0.4, false));
        assert!(!m.tick(ms(216), Some(0.4), Some(0.4), false));
        // The key again at the same level (already at the end): still nothing to move.
        assert!(!m.tick(ms(400), Some(0.4), Some(0.4), false) && !m.moving());
    }

    #[test]
    fn a_held_key_is_one_motion() {
        let mut m = VolumeMotion::default();
        m.tick(NOW, None, Some(0.2), false);
        let (mut last, mut steps) = (0.2, Vec::new());
        for frame in 0..40u64 {
            // Two percent every 32 ms, as a repeating key gives.
            let target = 0.22 + 0.02 * (frame / 2) as f32;
            m.tick(ms(frame * 16), Some(target), Some(target), false);
            let level = m.level(ms(frame * 16));
            steps.push(level - last);
            last = level;
        }
        // Once under way every frame moves by about the same; a restart would stall it.
        for step in &steps[12..] {
            assert!((0.006..0.014).contains(step), "{steps:?}");
        }
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut m = VolumeMotion::default();
        m.tick(NOW, None, Some(0.1), true);
        m.tick(NOW, Some(0.9), Some(0.9), true);
        assert_eq!(m.level(NOW), 0.9);
        m.tick(ms(120), Some(0.9), Some(0.9), true);
        assert!(!m.moving());
        assert!(!m.tick(ms(121), Some(0.9), Some(0.9), true));
        assert!(m.tick(ms(130), Some(0.5), Some(0.5), true), "a jump is one repaint");
        assert_eq!(m.level(ms(130)), 0.5);
        assert!(!m.moving());
    }

    #[test]
    fn the_display_fades_out_with_its_last_level() {
        let mut m = VolumeMotion::settled(Some(0.6));
        assert_eq!(m.opacity(NOW), 1.0);
        assert!(m.tick(NOW, None, Some(0.6), false));
        m.tick(ms(50), None, Some(0.6), false);
        assert!((m.opacity(ms(50)) - 0.5).abs() < 1e-6 && m.percent() == 60);
        // A key pressed on the way out turns it round from there.
        m.tick(ms(50), Some(0.62), Some(0.62), false);
        assert!((m.opacity(ms(50)) - 0.5).abs() < 1e-6);
        m.tick(ms(400), None, Some(0.62), false);
        m.tick(ms(600), None, Some(0.62), false);
        assert_eq!((m.opacity(ms(600)), m.moving()), (0.0, false));
    }

    #[test]
    fn the_microphone_is_neither_hit_nor_announced_under_the_number() {
        let data = at_volume(0.2);
        let (frame, ops) = pill(&data, false);
        assert_eq!(texts(&ops).iter().map(|t| t.0).collect::<Vec<_>>(), ["20%"]);
        assert!(!acts(&frame, &Msg::PillVoice));
        assert!(frame.a11y_nodes.iter().all(|n| n.name != echo_core::i18n::tr("Voice mode")));
        // Where it was, a click is a click on the pill.
        let mic = Point::new(236.0 - 23.0, 22.0);
        let top = frame.hits.iter().rev().find(|h| h.rect.contains(mic)).and_then(|h| h.action.clone());
        assert_eq!(top, Some(Msg::Open(PanelKind::Echo)));
        assert!(acts(&frame, &Msg::OpenChat));
        // It is back as soon as the volume goes, already during the fade.
        let mut data = data;
        data.pill.volume = None;
        data.volume_motion.tick(NOW, None, Some(0.2), false);
        assert!(acts(&pill(&data, false).0, &Msg::PillVoice));
    }

    #[test]
    fn muted_dims_the_level_it_will_return_to() {
        let mut data = at_volume(0.2);
        let (loud, loud_ops) = (level_fill(&pill(&data, false).1).unwrap(), pill(&data, false).1);
        data.system.muted = true;
        let ops = pill(&data, false).1;
        let muted = level_fill(&ops).unwrap();
        assert_eq!(muted.0, loud.0);
        assert!(muted.1.a < loud.1.a);
        assert_eq!(texts(&ops), [("20%", Theme::dark().text_dim)]);
        assert_eq!(texts(&loud_ops), [("20%", Theme::dark().text)]);
        assert_eq!(
            (speaker(true, 20), speaker(false, 20), speaker(false, 0)),
            (Icon::VolumeOff, Icon::Speaker(1), Icon::VolumeOff)
        );
    }

    #[test]
    fn silence_draws_an_empty_track() {
        let ops = pill(&at_volume(0.0), false).1;
        assert_eq!(level_fill(&ops), None);
        assert_eq!(texts(&ops)[0].0, "0%");
    }

    #[test]
    fn a_draft_stays_and_the_level_is_only_a_line() {
        let mut data = at_volume(0.5);
        for (text, focused) in [("weather", true), ("weather", false), ("", true)] {
            data.ask = FieldView::of(&TextBox::from_text(text), focused, false);
            let (frame, ops) = pill(&data, false);
            let shown = if text.is_empty() { echo_core::i18n::tr("Ask Echo…") } else { text };
            assert_eq!(texts(&ops).iter().map(|t| t.0).collect::<Vec<_>>(), [shown]);
            assert!(acts(&frame, &Msg::PillVoice));
            let line = |op: &DrawOp| matches!(op, DrawOp::FillRRect { rect, .. } if rect.h == 2.0 && rect.w == 102.0);
            assert_eq!(ops.iter().filter(|op| line(op)).count(), 1);
        }
    }

    #[test]
    fn the_compact_pill_shows_a_ring_without_a_number() {
        let (frame, ops) = pill(&at_volume(0.25), true);
        assert!(texts(&ops).is_empty() && acts(&frame, &Msg::Open(PanelKind::Echo)));
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Arc { sweep, .. } if *sweep == 90.0)));
    }

    /// The whole bar: coming, gliding, fading and going repaint the pill and nothing else.
    #[test]
    fn only_the_pill_is_repainted() {
        let mut data = sample_data();
        data.now = NOW;
        data.volume_motion.tick(NOW, None, Some(0.3), false);
        let bar = |data: &BarData| {
            paint(Rect::new(0.0, 0.0, 1600.0, 64.0), |ui, _| {
                view::bar(ui, data, false, 0.0, 0.0);
            })
        };
        let (frame, mut before) = bar(&data);
        let place = frame.hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Echo))).unwrap().rect.inflate(4.0);
        let mut painted = 0;
        for t in (0..2000).step_by(16) {
            data.now = ms(t);
            data.pill.volume = (t < 1500).then_some(Volume { value: 0.6, changed_at: NOW });
            data.volume_motion.tick(data.now, data.pill.volume.map(|v| v.value), Some(0.6), false);
            let ops = bar(&data).1;
            match damage(&before, &ops) {
                Damage::None => {}
                Damage::Area(a) => {
                    painted += 1;
                    assert!(a.x >= place.x && a.right() <= place.right(), "{t} ms: {a:?} outside {place:?}");
                }
                Damage::All => panic!("{t} ms: the whole bar"),
            }
            before = ops;
        }
        assert!((8..30).contains(&painted), "{painted}");
    }
}
