//! The bar's quota rings and their popup, as the old `QuotaWidget.tsx`.

use echo_core::{
    i18n::tr,
    quota_view::{self as quota, Quota, Tier, Window, IDS, NAMES},
};
use echo_ui::{Color, Point, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Theme, Ui};

use super::view::{BarData, Msg, PanelKind};

// Official brand marks (Simple Icons, CC0), single-colour, 24x24 view box.
const CLAUDE: &str = "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z";
const OPENAI: &str = "M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z";
const GEMINI: &str = "M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81";
const ICONS: [&str; 3] = [CLAUDE, OPENAI, GEMINI];

const RING: f32 = 32.0;
const RADIUS: f32 = 14.0;
const STROKE: f32 = 2.0;
const ICON: f32 = 18.0;

/// The two-ring look: 5 hours outside, the week inside and a little thinner, a clear gap between.
const OUTER: (f32, f32) = (16.0, 2.5);
const INNER_RING: (f32, f32) = (12.0, 2.0);
const SMALL_ICON: f32 = 14.0;

/// Card width and padding of the popup.
const WIDTH: f32 = 340.0;
const PAD: f32 = 18.0;
const INNER: f32 = WIDTH - 2.0 * PAD;
const HEADER: f32 = 24.0;
const ROW: f32 = 78.0;
const ROW_GAP: f32 = 14.0;
const LINE: f32 = 18.0;
const FOOTER: f32 = 28.0;

/// What the open popup needs besides the readings.
#[derive(Clone, Copy, Debug, Default)]
pub struct QuotaCard {
    /// Unix seconds the reset times are counted from.
    pub now: i64,
    pub tz_offset: i64,
    /// Refresh was pressed and the answer is not in yet.
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum QuotaMsg {
    /// Show this window of the provider on the bar.
    Select(u8, String),
    Refresh(u8),
    /// Claude's limits: the settings where they are connected.
    Connect,
    Close,
}

fn saved_window(data: &BarData, provider: usize) -> &str {
    data.layout.entries.iter().find(|e| e.id == IDS[provider]).map_or("", |e| &e.window)
}

fn tier_color(t: &Theme, tier: Tier) -> Color {
    match tier {
        Tier::Accent => t.accent,
        Tier::Amber => t.warn,
        Tier::Red => t.danger,
        Tier::Unavailable => t.text_faint,
    }
}

/// A track and, over it, the used share of `window` in its tier's colour.
fn gauge(ui: &mut Ui<Msg>, center: Point, radius: f32, stroke: f32, window: Option<&Window>) {
    let t = ui.theme();
    ui.arc(center, radius, 0.0, 360.0, stroke, t.track);
    if let Some(w) = window {
        let used = w.used();
        if used > 0.0 {
            let sweep = 3.6 * used.min(100.0) as f32;
            let color = tier_color(t, quota::tier(Some(w.remaining)));
            ui.arc(center, radius, -90.0, sweep, stroke, color);
        }
    }
}

/// The provider's mark; faint when there is nothing to show around it.
fn mark(ui: &mut Ui<Msg>, center: Point, size: f32, provider: usize, known: bool, ink: Color) {
    let ink = if known { ink } else { ui.theme().text_faint };
    ui.path(ICONS[provider], Rect::new(center.x - size / 2.0, center.y - size / 2.0, size, size), ink);
}

fn ring(ui: &mut Ui<Msg>, center: Point, provider: usize, window: Option<&Window>, ink: Color) {
    gauge(ui, center, RADIUS, STROKE, window);
    mark(ui, center, ICON, provider, window.is_some(), ink);
}

fn two_rings(ui: &mut Ui<Msg>, center: Point, provider: usize, q: &Quota, ink: Color) {
    let [five, week] = quota::ring_pair(provider, q);
    gauge(ui, center, OUTER.0, OUTER.1, five);
    gauge(ui, center, INNER_RING.0, INNER_RING.1, week);
    mark(ui, center, SMALL_ICON, provider, q.available, ink);
}

/// Whether the bar shows the provider as two rings, so no single window is "the shown one".
fn shows_two(data: &BarData, provider: usize) -> bool {
    quota::has_two_rings(provider) && data.layout.entries.iter().any(|e| e.id == IDS[provider] && e.variant == "rings")
}

/// The widget on the bar: a ring with the provider's mark, `chip` adds the percentage, `rings`
/// shows the 5-hour and the weekly limit around the mark.
pub fn face(ui: &mut Ui<Msg>, data: &BarData, provider: usize, variant: &str, r: Rect, compact: bool) {
    let t = ui.theme();
    let q = &data.readings.quota[provider];
    let saved = saved_window(data, provider);
    let window = q.selected(saved);
    let open = PanelKind::Quota(provider as u8);
    let name = format!("{} {}", tr("Quota"), quota::hover(provider, q, variant, saved));
    let response = ui.widget(ui.peek_id(IDS[provider]), r, Spec::clickable(Role::Button, name, Msg::Open(open)));
    let lit = response.hovered || response.pressed;
    if lit || data.actions.open == Some(open) {
        ui.fill(r, t.radius_md, t.accent_bg);
    }
    let ink = if lit || data.actions.open == Some(open) { t.text } else { t.icon };
    let center_y = r.y + r.h / 2.0;
    if variant == "rings" && quota::has_two_rings(provider) {
        two_rings(ui, Point::new(r.x + r.w / 2.0, center_y), provider, q, ink);
        return;
    }
    if variant != "chip" || compact {
        ring(ui, Point::new(r.x + r.w / 2.0, center_y), provider, window, ink);
        return;
    }
    let text = window.map_or_else(|| tr("N/A").into(), |w| format!("{}%", quota::used_percent(w.used())));
    let width = ui.measure(&text, &t.font_label).x;
    let x = r.x + (r.w - RING - 6.0 - width).max(0.0) / 2.0;
    ring(ui, Point::new(x + RING / 2.0, center_y), provider, window, ink);
    let color = if window.is_none() { t.text_faint } else { ink };
    let at = Rect::new(x + RING + 6.0, r.y, width + 1.0, r.h);
    ui.draw_text(&text, at, &t.font_label, color, TextOpts { align: TextAlign::Start, ellipsis: false });
}

fn text(ui: &mut Ui<Msg>, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &TextStyle::new(size, weight), color, TextOpts { align, ellipsis: true });
}

fn hover_fill(ui: &mut Ui<Msg>, key: &str, r: Rect, radius: f32, name: &str, action: Msg) -> bool {
    let t = ui.theme();
    let response = ui.widget(ui.peek_id(key), r, Spec::clickable(Role::Button, name, action));
    let lit = response.hovered || response.pressed;
    if lit {
        ui.fill(r, radius, t.fill_hover);
    }
    lit
}

/// Greedy word wrap; returns the height used.
fn paragraph(ui: &mut Ui<Msg>, s: &str, at: Point, size: f32, color: Color, lines: usize) -> f32 {
    let style = TextStyle::new(size, 400);
    let mut rows = vec![String::new()];
    for word in s.split_whitespace() {
        let last = rows.len() - 1;
        let joined = if rows[last].is_empty() { word.to_string() } else { format!("{} {word}", rows[last]) };
        if rows[last].is_empty() || rows.len() == lines || ui.measure(&joined, &style).x <= INNER {
            rows[last] = joined;
        } else {
            rows.push(word.to_string());
        }
    }
    for (i, row) in rows.iter().enumerate() {
        text(ui, row, Rect::new(at.x, at.y + i as f32 * LINE, INNER, LINE), size, 400, color, TextAlign::Start);
    }
    rows.len() as f32 * LINE
}

/// Lines `s` takes at 13 px, guessed before anything can be measured.
fn lines_of(s: &str) -> usize {
    (s.chars().count() as f32 * 7.0 / INNER).ceil().clamp(1.0, 3.0) as usize
}

fn no_data(provider: usize, q: &Quota) -> String {
    format!("{} · {}", tr("N/A"), quota::reason(provider, q))
}

/// Claude's limits are not connected: the card leads to the button that does it.
fn unconnected(provider: usize, q: &Quota) -> bool {
    provider == 0 && !q.available && q.error.is_empty()
}

pub fn size(data: &BarData, provider: usize) -> (i32, i32) {
    let q = &data.readings.quota[provider];
    let body = if q.available {
        let n = quota::groups(provider, q).len() as f32;
        16.0 + n * ROW + (n - 1.0).max(0.0) * ROW_GAP + 16.0
    } else {
        6.0 + lines_of(&no_data(provider, q)) as f32 * LINE + 12.0
    };
    (WIDTH as i32, (2.0 * PAD + HEADER + body + FOOTER).ceil() as i32)
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, provider: u8, r: Rect) {
    let t = ui.theme();
    let i = usize::from(provider).min(2);
    let q = &data.readings.quota[i];
    let card = data.quota;
    let x = r.x + PAD;
    let mut y = r.y + PAD;

    let plan = if q.plan.is_empty() { String::new() } else { format!(" · {}", q.plan) };
    let title = Rect::new(x, y, INNER - 30.0, HEADER);
    text(ui, &format!("{}{plan}", NAMES[i]), title, 14.0, 700, t.text, TextAlign::Start);
    let close = Rect::new(x + INNER - HEADER, y, HEADER, HEADER);
    hover_fill(ui, "quota-close", close, 6.0, tr("Close"), Msg::Quota(QuotaMsg::Close));
    text(ui, "×", close, 16.0, 400, t.text, TextAlign::Center);
    y += HEADER;

    if q.available {
        y += 16.0;
        // With two rings the bar has no chosen window: the rows are only readings.
        let pick = !shows_two(data, i);
        let selected = q.selected(saved_window(data, i)).filter(|_| pick).map(|w| w.id.as_str());
        for (n, group) in quota::groups(i, q).iter().enumerate() {
            let active = selected.is_some_and(|s| group.ids.contains(&s));
            let row = Rect::new(x, y, INNER, ROW);
            let labels = group.labels.join(" · ");
            let used = group.window.used();
            let pct = quota::used_percent(used);
            let hint = tr(if active { "Shown on bar" } else { "Show on bar" });
            let action = Msg::Quota(QuotaMsg::Select(provider, group.window.id.clone()));
            let value = format!("{pct}% {}{}", tr("used"), if active { " ✓" } else { "" });
            if !pick {
                ui.a11y_text(ui.peek_id(&("quota-row", n)), Role::Text, &format!("{labels} {value}"), row);
            } else if active {
                ui.fill(row, 6.0, t.fill);
                ui.stroke(row, 6.0, 1.0, t.accent);
                ui.a11y_text(ui.peek_id(&("quota-row", n)), Role::Text, &format!("{labels} {value} · {hint}"), row);
            } else {
                hover_fill(ui, &format!("quota-row-{n}"), row, 6.0, &format!("{labels} {value} · {hint}"), action);
            }
            let line = |dy: f32, h: f32| Rect::new(row.x + 8.0, row.y + dy, row.w - 16.0, h);
            text(ui, &labels, line(8.0, 16.0), 12.0, 400, t.text, TextAlign::Start);
            text(ui, &value, line(28.0, 16.0), 12.0, 700, t.text, TextAlign::Start);
            let track = line(48.0, 4.0);
            ui.fill(track, 2.0, t.track);
            if used > 0.0 {
                let width = track.w * (used / 100.0) as f32;
                let color = tier_color(t, quota::tier(Some(group.window.remaining)));
                ui.fill(Rect::new(track.x, track.y, width, track.h), 2.0, color);
            }
            let reset = quota::reset_label(group.window.resets_at, card.now);
            text(ui, &reset, line(56.0, 14.0), 11.0, 400, t.text_dim, TextAlign::Start);
            y += ROW + ROW_GAP;
        }
        y += 16.0 - ROW_GAP;
    } else {
        y += 6.0;
        let why = no_data(i, q);
        paragraph(ui, &why, Point::new(x, y), 13.0, t.text, lines_of(&why));
        y += lines_of(&why) as f32 * LINE + 12.0;
    }

    let updated = q.updated_at.map_or_else(
        || tr("Not updated yet").to_string(),
        |at| format!("{} {}", tr("Updated"), quota::moment(at, card.now, card.tz_offset)),
    );
    text(ui, &updated, Rect::new(x, y, INNER / 2.0, FOOTER), 11.0, 400, t.text_dim, TextAlign::Start);
    let (label, action) = match (unconnected(i, q), card.busy) {
        (true, _) => (tr("Open Settings"), QuotaMsg::Connect),
        (_, true) => (tr("Refreshing…"), QuotaMsg::Refresh(provider)),
        _ => (tr("Refresh"), QuotaMsg::Refresh(provider)),
    };
    let style = TextStyle::new(13.0, 400);
    let w = ui.measure(label, &style).x.ceil() + 18.0;
    let button = Rect::new(x + INNER - w, y + 1.0, w, FOOTER - 2.0);
    ui.fill(button, 6.0, t.fill);
    ui.stroke(button, 6.0, 1.0, t.line);
    ui.disabled(card.busy, |ui| {
        hover_fill(ui, "quota-refresh", button, 6.0, label, Msg::Quota(action));
        let color = ui.tint(t.text);
        let color = if card.busy { color.mul_alpha(0.5) } else { color };
        text(ui, label, button, 13.0, 400, color, TextAlign::Center);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_gfx::svg_path::{parse, Segment};
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session};

    fn paint_face(remaining: Option<f64>) -> (RecordingCanvas, String) {
        let mut data = BarData::default();
        if let Some(remaining) = remaining {
            data.readings.quota[0] = Quota {
                available: true,
                windows: vec![Window { id: "five_hour".into(), remaining, ..Window::default() }],
                ..Quota::default()
            };
        }
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        let bounds = Rect::new(0.0, 0.0, 80.0, 40.0);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            face(ui, &data, 0, "chip", bounds, false);
        });
        (canvas, session.frame().hits[0].name.clone())
    }

    fn arcs(canvas: &RecordingCanvas) -> Vec<(f32, f32, Color)> {
        canvas
            .ops
            .iter()
            .filter_map(|op| match *op {
                DrawOp::Arc { start, sweep, color, .. } => Some((start, sweep, color)),
                _ => None,
            })
            .collect()
    }

    fn texts(canvas: &RecordingCanvas) -> Vec<&str> {
        canvas
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn brand_marks_parse_to_their_end() {
        for (icon, figures) in ICONS.iter().zip([1, 8, 1]) {
            let segments = parse(icon);
            let moves = segments.iter().filter(|s| matches!(s, Segment::Move(_))).count();
            assert_eq!(moves, figures);
            let text_closes = icon.matches(['z', 'Z']).count();
            assert_eq!(segments.iter().filter(|s| **s == Segment::Close).count(), text_closes);
        }
    }

    #[test]
    fn popup_controls_fit_the_card_it_asks_for() {
        for available in [true, false] {
            let mut data = BarData::default();
            if available {
                data.readings.quota[0] = Quota {
                    available,
                    windows: ["five_hour", "seven_day"]
                        .map(|id| Window { id: id.into(), remaining: 50.0, ..Window::default() })
                        .into(),
                    ..Quota::default()
                };
            }
            let (w, h) = size(&data, 0);
            let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
            let mut session = Session::<Msg>::new();
            session.paint(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
                panel(ui, &data, 0, bounds);
            });
            let hits = &session.frame().hits;
            let button = if available { QuotaMsg::Refresh(0) } else { QuotaMsg::Connect };
            let refresh = hits.iter().find(|h| h.action == Some(Msg::Quota(button.clone()))).unwrap();
            assert!(refresh.rect.bottom() <= h as f32 - PAD + 0.5, "{:?} in {h}", refresh.rect);
            // The shown window is not a button; the other one selects itself.
            let selects = hits.iter().filter(|h| matches!(h.action, Some(Msg::Quota(QuotaMsg::Select(..)))));
            assert_eq!(selects.count(), usize::from(available));
        }
    }

    #[test]
    fn ring_arc_sweeps_by_used_from_top_and_uses_plain_track() {
        let t = Theme::dark();

        // 0% used: plain track only, no sweep arc.
        let (canvas, name) = paint_face(Some(100.0));
        let a = arcs(&canvas);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].2, t.track);
        assert_eq!(texts(&canvas), ["0%"]);
        assert_eq!(name, "Quota Claude · All models · 5 hr: 0% used");

        // 30% used: 108 deg clockwise from top (-90 deg).
        let (canvas, name) = paint_face(Some(70.0));
        let a = arcs(&canvas);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].2, t.track);
        assert!((a[1].0 + 90.0).abs() < 0.01 && (a[1].1 - 108.0).abs() < 0.01);
        assert_eq!(a[1].2, t.accent);
        assert_eq!(texts(&canvas), ["30%"]);
        assert_eq!(name, "Quota Claude · All models · 5 hr: 30% used");

        // 100% used: plain track (no red-track special case) under a full red ring.
        let (canvas, name) = paint_face(Some(0.0));
        let a = arcs(&canvas);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].2, t.track);
        assert!((a[1].0 + 90.0).abs() < 0.01 && (a[1].1 - 360.0).abs() < 0.01);
        assert_eq!(a[1].2, t.danger);
        assert_eq!(texts(&canvas), ["100%"]);
        assert_eq!(name, "Quota Claude · All models · 5 hr: 100% used");

        // No data: plain track and N/A.
        let (canvas, _) = paint_face(None);
        assert_eq!(arcs(&canvas).len(), 1);
        assert_eq!(arcs(&canvas)[0].2, t.track);
        assert_eq!(texts(&canvas), ["N/A"]);
    }

    #[test]
    fn ring_colour_at_85_percent_used_is_danger() {
        let t = Theme::dark();
        let (canvas, name) = paint_face(Some(15.0));
        let a = arcs(&canvas);
        assert_eq!(a.len(), 2);
        assert!((a[1].0 + 90.0).abs() < 0.01 && (a[1].1 - 306.0).abs() < 0.01);
        assert_eq!(a[1].2, t.danger);
        assert_eq!(texts(&canvas), ["85%"]);
        assert_eq!(name, "Quota Claude · All models · 5 hr: 85% used");
    }

    #[test]
    fn two_rings_draw_each_window_in_its_own_colour() {
        let t = Theme::dark();
        let mut data = BarData::default();
        data.readings.quota[0] = Quota {
            available: true,
            windows: vec![
                Window { id: "seven_day".into(), remaining: 15.0, ..Window::default() },
                Window { id: "five_hour".into(), remaining: 70.0, ..Window::default() },
            ],
            ..Quota::default()
        };
        let bounds = Rect::new(0.0, 0.0, 38.0, 40.0);
        let paint = |data: &BarData| {
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::<Msg>::new();
            session.paint(&mut canvas, &t, 1.0, &Input::default(), &[], bounds, |ui| {
                face(ui, data, 0, "rings", bounds, false);
            });
            (arcs(&canvas), session.frame().hits[0].clone())
        };
        let (a, hit) = paint(&data);
        // Outer track and 30%, then inner track and 85%.
        assert_eq!(a.iter().map(|a| a.2).collect::<Vec<_>>(), [t.track, t.accent, t.track, t.danger]);
        assert!((a[1].1 - 108.0).abs() < 0.01 && (a[3].1 - 306.0).abs() < 0.01);
        assert_eq!(hit.name, "Quota Claude · 5 hr: 30% used · 7 days: 85% used");
        assert_eq!(hit.action, Some(Msg::Open(PanelKind::Quota(0))));

        data.readings.quota[0].windows.pop();
        assert_eq!(paint(&data).0.iter().map(|a| a.2).collect::<Vec<_>>(), [t.track, t.track, t.danger]);
        data.readings.quota[0] = Quota::default();
        assert_eq!(paint(&data).0.iter().map(|a| a.2).collect::<Vec<_>>(), [t.track, t.track]);
    }

    #[test]
    fn popup_offers_no_window_choice_with_two_rings() {
        let mut data = BarData::default();
        data.layout.entries =
            vec![echo_core::settings::BarEntry { id: IDS[0].into(), variant: "rings".into(), ..Default::default() }];
        data.readings.quota[0] = Quota {
            available: true,
            windows: ["five_hour", "seven_day"]
                .map(|id| Window { id: id.into(), remaining: 50.0, ..Window::default() })
                .into(),
            ..Quota::default()
        };
        let (w, h) = size(&data, 0);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            panel(ui, &data, 0, bounds);
        });
        let hits = &session.frame().hits;
        assert!(!hits.iter().any(|h| matches!(h.action, Some(Msg::Quota(QuotaMsg::Select(..))))));
        assert!(texts(&canvas).iter().all(|s| !s.contains('✓')));
    }

    #[test]
    fn popup_rows_and_bars_show_used() {
        let mut data = BarData::default();
        data.readings.quota[0] = Quota {
            available: true,
            windows: vec![
                Window { id: "five_hour".into(), remaining: 70.0, ..Window::default() },
                Window { id: "seven_day".into(), remaining: 15.0, ..Window::default() },
            ],
            ..Quota::default()
        };
        let t = Theme::dark();
        let (w, h) = size(&data, 0);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        session.paint(&mut canvas, &t, 1.0, &Input::default(), &[], bounds, |ui| {
            panel(ui, &data, 0, bounds);
        });
        let text_ops = texts(&canvas);
        assert!(text_ops.contains(&"30% used ✓"));
        assert!(text_ops.contains(&"85% used"));

        let track_w = INNER - 16.0;
        let bars: Vec<(f32, Color)> = canvas
            .ops
            .iter()
            .filter_map(|op| match *op {
                DrawOp::FillRRect { rect, color, .. } if (rect.h - 4.0).abs() < 0.01 && color != t.track => {
                    Some((rect.w, color))
                }
                _ => None,
            })
            .collect();
        assert_eq!(bars.len(), 2);
        assert!((bars[0].0 - track_w * 0.30).abs() < 0.01);
        assert_eq!(bars[0].1, t.accent);
        assert!((bars[1].0 - track_w * 0.85).abs() < 0.01);
        assert_eq!(bars[1].1, t.danger);

        let select_hit = session
            .frame()
            .hits
            .iter()
            .find(|h| h.action == Some(Msg::Quota(QuotaMsg::Select(0, "seven_day".into()))))
            .unwrap();
        assert!(select_hit.name.contains("85% used"), "{}", select_hit.name);
    }
}
