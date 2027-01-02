//! Floating glass notification card that springs out of the Echo pill and shrinks back into it.

use std::time::{Duration, Instant};

use echo_core::{
    chat::feed::wrap_plain,
    i18n::tr,
    notifications::{is_own_aumid, WindowsNotification},
    screen_side::Rect as PxRect,
};
use echo_gfx::{
    motion_prefs,
    windows::{
        core::{Interface, Result, HSTRING},
        Foundation::TimeSpan,
        UI::Composition::{AnimationDelayBehavior, Compositor, ContainerVisual, SpriteVisual, Visual},
    },
    Gfx, Glass, Surface,
};
use echo_motion::{Spring, REDUCED_FADE_SECS};
use echo_ui::{
    Button, Event, ImageId, Input, Rect, Role, Session, Spec, TextAlign, TextOpts, TextStyle, Theme, Topics, Ui,
};
use windows_numerics::{Vector2, Vector3};

use super::{
    canvas::MeasuredCanvas,
    damage::Drawn,
    geometry::NotifPlan,
    lucide::{self, Icon},
    popups::NotifMsg,
    screen::Context,
    view::Msg,
};

pub const WIDTH: i32 = 360;
pub const HEIGHT_SHORT: i32 = 76;
pub const HEIGHT_TALL: i32 = 86;
pub const RADIUS: f32 = 16.0;

const PAD_X: f32 = 14.0;
const LOGO_SIZE: f32 = 36.0;
const TEXT_X: f32 = PAD_X + LOGO_SIZE + 12.0;

const OPEN_SPRING: Spring = Spring::new(26.0, 0.74);
const CLOSE_SPRING: Spring = Spring::new(28.0, 0.94);
const REPLACE_BOUNCE: Spring = Spring::new(28.0, 0.52);
const CLOSE_MS: u64 = 260;
const REDUCED_CLOSE_MS: u64 = 130;
const MOVE_KEYS: u32 = 16;

fn body_lines(text: &str, width: f32, measure: impl FnMut(&str) -> f32) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut wrapped = wrap_plain(trimmed, width, measure);
    wrapped.retain(|s| !s.is_empty());
    if wrapped.len() > 2 {
        let rest = wrapped[1..].join(" ");
        wrapped.truncate(1);
        wrapped.push(rest);
    }
    wrapped
}

pub fn height_for(notif: &WindowsNotification, mut measure: impl FnMut(&str, &TextStyle) -> f32) -> i32 {
    if notif.title.trim().is_empty() || notif.body.trim().is_empty() {
        return HEIGHT_SHORT;
    }
    let body_w = (WIDTH as f32 - PAD_X - TEXT_X).max(40.0);
    let style = TextStyle::new(12.5, 400);
    if body_lines(&notif.body, body_w, |s| measure(s, &style)).len() >= 2 {
        HEIGHT_TALL
    } else {
        HEIGHT_SHORT
    }
}

pub fn size_dip(notif: &WindowsNotification, gfx: &Gfx) -> (i32, i32) {
    let mut canvas = MeasuredCanvas::new(gfx);
    let h = height_for(notif, |s, st| echo_ui::Canvas::measure_text(&mut canvas, s, st).x);
    (WIDTH, h)
}

pub fn draw(ui: &mut Ui<Msg>, r: Rect, notif: &WindowsNotification, logo: Option<ImageId>) {
    let t = ui.theme().clone();
    let mut a11y_parts = Vec::new();
    if !notif.app_name.trim().is_empty() {
        a11y_parts.push(notif.app_name.trim().to_string());
    }
    if !notif.title.trim().is_empty() {
        a11y_parts.push(notif.title.trim().to_string());
    }
    if !notif.body.trim().is_empty() {
        a11y_parts.push(notif.body.trim().to_string());
    }
    let open_label = if a11y_parts.is_empty() { tr("Notifications").to_string() } else { a11y_parts.join(". ") };

    let open_id = ui.make_id(&("win-notif-card", notif.id));
    let open_resp =
        ui.widget(open_id, r, Spec::clickable(Role::Button, &open_label, Msg::Notif(NotifMsg::Open(notif.id))));

    let close_r = Rect::new(r.right() - 32.0, r.y + 8.0, 24.0, 24.0);
    let cid = ui.make_id(&("win-notif-close", notif.id));
    let mut cspec = Spec::clickable(Role::Button, tr("Hide from pill"), Msg::Notif(NotifMsg::DismissPill));
    cspec.tooltip = Some(tr("Hide from pill").into());
    let close_resp = ui.widget(cid, close_r, cspec);
    let close_hovered = close_resp.hovered || close_resp.pressed;

    ui.fill(r, RADIUS, t.popup_bg);
    if open_resp.pressed && !close_hovered {
        ui.fill(r, RADIUS, t.surface_pressed);
    } else if open_resp.hovered && !close_hovered {
        ui.fill(r, RADIUS, t.hover);
    }
    ui.stroke(r, RADIUS, 1.0, if open_resp.hovered && !close_hovered { t.accent_line } else { t.line });

    let logo_r = Rect::new(r.x + PAD_X, r.y + (r.h - LOGO_SIZE) / 2.0, LOGO_SIZE, LOGO_SIZE);
    if let Some(id) = logo {
        ui.clip(logo_r, 8.0, |ui| ui.image(id, logo_r));
    } else {
        ui.fill(logo_r, 8.0, t.accent_bg);
        let icon = if is_own_aumid(&notif.aumid) { Icon::Sparkles } else { Icon::Bell };
        lucide::draw(ui, icon, logo_r, 20.0, t.accent);
    }

    let tx = logo_r.right() + 12.0;
    let row1_w = (close_r.x - 6.0 - tx).max(0.0);
    let body_w = (r.right() - PAD_X - tx).max(0.0);
    let ellipsis = TextOpts { align: TextAlign::Start, ellipsis: true };

    let app_style = TextStyle::new(11.0, 500);
    let app = if notif.app_name.trim().is_empty() { tr("Notifications") } else { notif.app_name.trim() };
    let extra_text = (notif.extra > 0).then(|| format!("+{}", notif.extra));
    let extra_style = TextStyle::new(9.5, 700);
    let extra_w = extra_text.as_ref().map_or(0.0, |s| (ui.measure(s, &extra_style).x + 8.0).max(18.0));
    let badge = extra_text.as_deref().filter(|_| row1_w > extra_w + 24.0);
    let app_avail = if badge.is_some() { (row1_w - extra_w - 6.0).max(0.0) } else { row1_w };
    let app_w = ui.measure(app, &app_style).x.ceil().min(app_avail);
    ui.draw_text(app, Rect::new(tx, r.y + 10.0, app_avail, 15.0), &app_style, t.accent, ellipsis);

    if let Some(badge) = badge {
        let badge_r = Rect::new(tx + app_w + 6.0, r.y + 10.5, extra_w, 14.0);
        ui.fill(badge_r, 7.0, t.accent.with_alpha(0.18));
        ui.draw_text(badge, badge_r, &extra_style, t.accent, TextOpts { align: TextAlign::Center, ellipsis: false });
    }

    let title_style = TextStyle::new(13.5, 600);
    let body_style = TextStyle::new(12.5, 400);
    let title = notif.title.trim();
    let body = notif.body.trim();

    if !title.is_empty() {
        ui.draw_text(title, Rect::new(tx, r.y + 26.0, row1_w, 19.0), &title_style, t.text_strong, ellipsis);
        let lines = body_lines(body, body_w, |s| ui.measure(s, &body_style).x);
        for (i, line) in lines.into_iter().take(2).enumerate() {
            let y = r.y + 46.0 + i as f32 * 15.0;
            ui.draw_text(&line, Rect::new(tx, y, body_w, 15.0), &body_style, t.text_dim, ellipsis);
        }
    } else if !body.is_empty() {
        let lines = body_lines(body, body_w, |s| ui.measure(s, &body_style).x);
        for (i, line) in lines.into_iter().take(2).enumerate() {
            let y = r.y + 28.0 + i as f32 * 16.0;
            ui.draw_text(&line, Rect::new(tx, y, body_w, 16.0), &body_style, t.text_dim, ellipsis);
        }
    }

    if close_hovered {
        ui.fill(close_r, close_r.h / 2.0, t.hover);
    }
    lucide::draw(ui, Icon::X, close_r, 13.0, if close_hovered { t.text_strong } else { t.text_dim });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingAnim {
    Open,
    Replace,
}

fn span(seconds: f64) -> TimeSpan {
    TimeSpan { Duration: (seconds.max(0.001) * 1e7).round().max(1.0) as i64 }
}

fn px_rect(r: PxRect) -> echo_gfx::Rect {
    echo_gfx::Rect::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32)
}

fn spring_offset(
    compositor: &Compositor,
    visual: &Visual,
    (from, to): (Vector3, Vector3),
    spring: Spring,
    delay: f64,
) -> Result<()> {
    let settle = spring.settle_time(1.0, 0.0, 0.005).max(0.05);
    let a = compositor.CreateVector3KeyFrameAnimation()?;
    for i in 0..=MOVE_KEYS {
        let k = i as f32 / MOVE_KEYS as f32;
        let left = if i == MOVE_KEYS { 0.0 } else { spring.displacement(1.0, 0.0, settle * f64::from(k)).0 as f32 };
        let at = |f: f32, t: f32| t + (f - t) * left;
        a.InsertKeyFrame(k, Vector3 { X: at(from.X, to.X), Y: at(from.Y, to.Y), Z: 0.0 })?;
    }
    a.SetDuration(span(settle))?;
    if delay > 0.0 {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    visual.StartAnimation(&HSTRING::from("Offset"), &a)
}

fn fade_visual(
    compositor: &Compositor,
    visual: &Visual,
    from: Option<f32>,
    to: f32,
    secs: f64,
    delay: f64,
) -> Result<()> {
    let a = compositor.CreateScalarKeyFrameAnimation()?;
    if let Some(from) = from {
        a.InsertKeyFrame(0.0, from)?;
    }
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(span(secs))?;
    if delay > 0.0 {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    visual.StartAnimation(&HSTRING::from("Opacity"), &a)
}

pub struct NotifIsland {
    glass: Glass,
    content: ContainerVisual,
    visual: Option<SpriteVisual>,
    surface: Option<Surface>,
    drawn: Drawn,
    pub session: Session<Msg>,
    pending_input: Input,
    pending_events: Vec<Event<Msg>>,
    pub rect: PxRect,
    pub shown: bool,
    pub closing: bool,
    pub pointer_inside: bool,
    pub repainted: bool,
    shown_id: Option<u32>,
    pill_rect: PxRect,
    pill_radius: f32,
    enter_dir: (f32, f32),
    close_at: Option<Instant>,
    pending_anim: Option<PendingAnim>,
}

impl NotifIsland {
    pub fn new(gfx: &Gfx, parent: &ContainerVisual, theme: &Theme, scale: f32) -> Result<Self> {
        let style = super::look::glass_style(theme, 0.55);
        let glass = Glass::new(gfx, parent, style, echo_gfx::Rect::new(0.0, 0.0, 1.0, 1.0), RADIUS * scale, scale)?;
        let content = gfx.compositor().CreateContainerVisual()?;
        glass.content().Children()?.InsertAtTop(&content)?;
        glass.visual().cast::<Visual>()?.SetIsVisible(false)?;
        Ok(Self {
            glass,
            content,
            visual: None,
            surface: None,
            drawn: Drawn::default(),
            session: Session::new(),
            pending_input: Input::default(),
            pending_events: Vec::new(),
            rect: PxRect::default(),
            shown: false,
            closing: false,
            pointer_inside: false,
            repainted: false,
            shown_id: None,
            pill_rect: PxRect::default(),
            pill_radius: 0.0,
            enter_dir: (0.0, 1.0),
            close_at: None,
            pending_anim: None,
        })
    }

    pub fn set_transparency(&mut self, on: bool) -> Result<()> {
        self.glass.set_transparency(on)
    }

    pub fn on_devices_changed(&mut self, gfx: &Gfx) -> Result<()> {
        let _ = self.glass.on_devices_changed(gfx)?;
        self.surface = None;
        Ok(())
    }

    pub fn arrange(
        &mut self,
        plan: Option<NotifPlan>,
        notif: Option<&WindowsNotification>,
        scale: f32,
    ) -> Result<bool> {
        let reduced = motion_prefs().reduced;
        let (Some(plan), Some(notif)) = (plan, notif) else {
            if self.shown && !self.closing {
                self.start_close(scale, reduced)?;
                return Ok(true);
            }
            return Ok(false);
        };

        let was_active = self.shown && !self.closing;
        let was_closing = self.closing;
        self.pill_rect = plan.from;
        self.pill_radius = plan.from_radius;
        self.enter_dir = plan.enter_dir;
        self.close_at = None;
        self.closing = false;

        if !was_active {
            self.shown = true;
            self.shown_id = Some(notif.id);
            self.rect = plan.to;
            self.repainted = true;
            self.glass.reset_scale()?;
            self.glass.visual().cast::<Visual>()?.SetIsVisible(true)?;
            if reduced {
                self.glass.put(px_rect(plan.to), plan.to_radius)?;
                self.glass.fade(Some(0.0), 1.0, REDUCED_FADE_SECS)?;
            } else {
                if !was_closing {
                    self.glass.put(px_rect(plan.from), plan.from_radius)?;
                    self.glass.fade(Some(0.0), 1.0, 0.07)?;
                } else {
                    self.glass.fade(None, 1.0, 0.09)?;
                }
                self.glass.animate_to(px_rect(plan.to), plan.to_radius, OPEN_SPRING)?;
            }
            self.pending_anim = Some(PendingAnim::Open);
            return Ok(true);
        }

        let moved = self.rect != plan.to;
        if moved {
            self.rect = plan.to;
            self.repainted = true;
            if reduced {
                self.glass.put(px_rect(plan.to), plan.to_radius)?;
            } else {
                self.glass.animate_to(px_rect(plan.to), plan.to_radius, Spring::GENTLE)?;
            }
        }
        let replaced = self.shown_id != Some(notif.id);
        if replaced {
            self.shown_id = Some(notif.id);
            self.pending_anim = Some(PendingAnim::Replace);
            self.repainted = true;
        }
        Ok(moved || replaced)
    }

    fn start_close(&mut self, scale: f32, reduced: bool) -> Result<()> {
        self.closing = true;
        self.shown_id = None;
        self.pending_anim = None;
        self.pointer_inside = false;
        self.repainted = true;
        let compositor = self.glass.visual().Compositor()?;
        let content_v: Visual = self.content.cast()?;
        if reduced {
            self.glass.fade(None, 0.0, REDUCED_FADE_SECS)?;
            self.close_at = Some(Instant::now() + Duration::from_millis(REDUCED_CLOSE_MS));
        } else {
            let leave = Vector3 { X: self.enter_dir.0 * 6.0 * scale, Y: self.enter_dir.1 * 6.0 * scale, Z: 0.0 };
            fade_visual(&compositor, &content_v, None, 0.0, 0.11, 0.0)?;
            spring_offset(&compositor, &content_v, (Vector3::default(), leave), CLOSE_SPRING, 0.0)?;
            self.glass.animate_to(px_rect(self.pill_rect), self.pill_radius, CLOSE_SPRING)?;
            self.glass.fade(None, 0.0, 0.18)?;
            self.close_at = Some(Instant::now() + Duration::from_millis(CLOSE_MS));
        }
        Ok(())
    }

    pub fn close_wait(&self) -> Option<Duration> {
        let at = self.close_at?;
        Some(at.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)))
    }

    pub fn poll_close(&mut self) -> Result<bool> {
        let Some(at) = self.close_at else { return Ok(false) };
        if Instant::now() < at {
            return Ok(false);
        }
        self.finish_hide()?;
        Ok(true)
    }

    pub fn finish_hide(&mut self) -> Result<()> {
        self.close_at = None;
        self.shown = false;
        self.closing = false;
        self.shown_id = None;
        self.pending_anim = None;
        self.pointer_inside = false;
        self.rect = PxRect::default();
        self.session = Session::new();
        self.pending_input = Input::default();
        self.pending_events.clear();
        self.drawn.clear();
        self.surface = None;
        self.visual = None;
        self.content.Children()?.RemoveAll()?;
        self.glass.visual().cast::<Visual>()?.SetIsVisible(false)?;
        self.repainted = true;
        Ok(())
    }

    pub fn paint(&mut self, cx: &Context<'_>, notif: Option<&WindowsNotification>, scale: f32) -> Result<()> {
        if !self.shown || self.closing || self.rect.is_empty() {
            return Ok(());
        }
        let Some(notif) = notif else { return Ok(()) };
        let (w, h) = (self.rect.width() as f32 / scale, self.rect.height() as f32 / scale);
        let bounds = Rect::new(0.0, 0.0, w, h);
        let mut canvas = MeasuredCanvas::new(cx.gfx);
        let input = std::mem::take(&mut self.pending_input);
        let events = std::mem::take(&mut self.pending_events);
        let logo = cx.data.notifications.card_logo(&notif.aumid);
        self.session.paint(&mut canvas, cx.theme, scale, &input, &events, bounds, |ui| {
            draw(ui, bounds, notif, logo);
        });
        self.repainted = true;

        let size = echo_gfx::metrics::surface_px(w, h, scale);
        let resized = self.surface.as_ref().is_none_or(|s| s.size_px() != size || s.is_stale(cx.gfx));
        if resized {
            let surface = Surface::new(cx.gfx, w, h, scale)?;
            let visual = match &self.visual {
                Some(v) => v.clone(),
                None => {
                    let v = cx.gfx.compositor().CreateSpriteVisual()?;
                    self.content.Children()?.InsertAtTop(&v)?;
                    self.visual = Some(v.clone());
                    v
                }
            };
            visual.SetBrush(&surface.brush(cx.gfx)?)?;
            visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            self.surface = Some(surface);
        }
        if let Some(surface) = &mut self.surface {
            let _ = self.drawn.paint(cx.gfx, surface, (w, h), canvas.rec.ops, &cx.data.images, resized)?;
        }

        if let Some(anim) = self.pending_anim.take() {
            self.play_content_anim(anim, scale)?;
        }
        Ok(())
    }

    fn play_content_anim(&mut self, anim: PendingAnim, scale: f32) -> Result<()> {
        let reduced = motion_prefs().reduced;
        let compositor = self.glass.visual().Compositor()?;
        let content_v: Visual = self.content.cast()?;
        match anim {
            PendingAnim::Open => {
                if reduced {
                    content_v.SetOpacity(1.0)?;
                    content_v.SetOffset(Vector3::default())?;
                } else {
                    let from =
                        Vector3 { X: self.enter_dir.0 * 10.0 * scale, Y: self.enter_dir.1 * 10.0 * scale, Z: 0.0 };
                    fade_visual(&compositor, &content_v, Some(0.0), 1.0, 0.18, 0.04)?;
                    spring_offset(&compositor, &content_v, (from, Vector3::default()), Spring::GENTLE, 0.02)?;
                }
            }
            PendingAnim::Replace => {
                if reduced {
                    content_v.SetOffset(Vector3::default())?;
                    fade_visual(&compositor, &content_v, Some(0.2), 1.0, REDUCED_FADE_SECS, 0.0)?;
                } else {
                    self.glass.bounce(0.95, REPLACE_BOUNCE)?;
                    let from = Vector3 { X: self.enter_dir.0 * 6.0 * scale, Y: self.enter_dir.1 * 6.0 * scale, Z: 0.0 };
                    fade_visual(&compositor, &content_v, Some(0.2), 1.0, 0.16, 0.0)?;
                    spring_offset(&compositor, &content_v, (from, Vector3::default()), Spring::SNAPPY, 0.0)?;
                }
            }
        }
        Ok(())
    }

    pub fn input(&mut self, input: &Input, changed: &mut Topics, topic: Topics) -> Vec<Msg> {
        let events = self.session.step(input);
        if input.pointer.is_some() {
            self.pending_input.pointer = input.pointer;
        }
        if input.pressed(Button::Left) {
            self.pending_input = std::mem::take(&mut self.pending_input).press(Button::Left);
        }
        if input.is_down(Button::Left) {
            self.pending_input = std::mem::take(&mut self.pending_input).hold(Button::Left);
        }
        if input.released(Button::Left) {
            self.pending_input = std::mem::take(&mut self.pending_input).release(Button::Left);
        }
        self.pending_input.time_ms = input.time_ms;
        if !events.is_empty() {
            *changed |= topic;
        }
        self.pending_events.extend(events.iter().cloned());
        if !self.session.interaction.take_changed().is_empty() {
            *changed |= topic;
        }
        events
            .into_iter()
            .filter_map(|e| match e {
                Event::Click { action, button: Button::Left, .. } => action,
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Color, DrawOp, Input, RecordingCanvas, Session, Theme};

    fn notif(id: u32, title: &str, body: &str, extra: usize) -> WindowsNotification {
        WindowsNotification {
            id,
            aumid: "Sample.Mail".into(),
            app_name: "Mail".into(),
            title: title.into(),
            body: body.into(),
            extra,
        }
    }

    fn paint_card(n: &WindowsNotification, r: Rect) -> (echo_ui::Frame<Msg>, Vec<DrawOp>) {
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| {
            let area = ui.remaining();
            draw(ui, area, n, Some(ImageId(1)));
        });
        (session.frame().clone(), canvas.ops)
    }

    fn text_ops(ops: &[DrawOp]) -> Vec<(&str, Rect, TextStyle, Color)> {
        ops.iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, rect, style, color, .. } => Some((text.as_str(), *rect, *style, *color)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn card_emits_open_and_close_hits_and_uses_expected_typography_and_logo_size() {
        let n = notif(42, "March statement is ready", "Click to open your monthly spending summary.", 3);
        let r = Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT_TALL as f32);
        let (frame, ops) = paint_card(&n, r);
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::Notif(NotifMsg::Open(42)))));
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::Notif(NotifMsg::DismissPill))));

        let logo = ops.iter().find_map(|op| match op {
            DrawOp::Image { id: ImageId(1), rect } => Some(*rect),
            _ => None,
        });
        assert_eq!(logo.map(|l| (l.w, l.h)), Some((36.0, 36.0)));

        let texts = text_ops(&ops);
        let (_, _, app_st, _) = texts.iter().find(|(t, ..)| *t == "Mail").copied().unwrap();
        let (_, _, badge_st, _) = texts.iter().find(|(t, ..)| *t == "+3").copied().unwrap();
        let (_, _, title_st, _) = texts.iter().find(|(t, ..)| *t == "March statement is ready").copied().unwrap();
        assert_eq!(app_st, TextStyle::new(11.0, 500));
        assert_eq!(badge_st, TextStyle::new(9.5, 700));
        assert_eq!(title_st, TextStyle::new(13.5, 600));
        let body_count = texts.iter().filter(|(_, _, st, _)| *st == TextStyle::new(12.5, 400)).count();
        assert!((1..=2).contains(&body_count));
    }

    #[test]
    fn body_wraps_to_at_most_two_lines_and_height_adapts_within_bounds() {
        let short = notif(1, "Invoice", "Ready", 0);
        let long = notif(
            2,
            "Invoice",
            "First sentence of a very long notification message that continues onto a second and third line easily.",
            0,
        );
        let fake_measure = |s: &str, st: &TextStyle| s.chars().count() as f32 * st.size * 0.5;
        let h_short = height_for(&short, fake_measure);
        let h_long = height_for(&long, fake_measure);
        assert_eq!(h_short, HEIGHT_SHORT);
        assert_eq!(h_long, HEIGHT_TALL);
        assert!((76..=92).contains(&h_short) && (76..=92).contains(&h_long));

        let (_, ops) = paint_card(&long, Rect::new(0.0, 0.0, WIDTH as f32, h_long as f32));
        let body_lines = text_ops(&ops).into_iter().filter(|(_, _, st, _)| *st == TextStyle::new(12.5, 400)).count();
        assert_eq!(body_lines, 2);
    }
}
