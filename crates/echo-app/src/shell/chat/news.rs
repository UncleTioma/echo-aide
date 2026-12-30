//! Shared news view (topic chips, search, refresh, article cards) for the drawer and chat messages.

use super::icons::{EXTERNAL, GAMEPAD, SPARKLES};
use super::style::{self, hex, text, Palette, CODE, COINS};
use super::tabs::PanelMsg;
use super::view::Msg;
use echo_core::{
    chat::{feed::wrap_plain, panels},
    i18n::tr,
    textbox::TextBox,
    widgets::{Cmd, Load, NewsArticle, NewsData},
};
use echo_ui::{Canvas, Point, Rect, ScrollModel, TextStyle, ThemeKind, Ui};

const TOP_H: f32 = 90.0;
const STATE_H: f32 = 114.0;
pub const CHAT_LIST_MAX_H: f32 = 384.0;

/// Id, label, icon, dark colour, light colour.
const TOPICS: [(&str, &str, char, u32, u32); 6] = [
    ("it", "IT & Tech", CODE, 0x38bdf8, 0x0369a1),
    ("ai", "Artificial Intelligence", SPARKLES, 0xc084fc, 0x7e22ce),
    ("ua", "Ukraine & World", '\u{E774}', 0x60a5fa, 0x1d4ed8),
    ("science", "Science & Space", '\u{E945}', 0xfacc15, 0x854d0e),
    ("business", "Business & Finance", COINS, 0x34d399, 0x047857),
    ("gaming", "Gaming", GAMEPAD, 0xf472b6, 0xbe185d),
];

#[derive(Default)]
pub struct NewsViewState {
    pub query: TextBox,
    pub scroll: ScrollModel,
    /// Viewport of the article list in window DIPs when scrollable and visible.
    pub list_rect: Rect,
}

pub fn topic_active(chip_id: &str, active_topic: &str) -> bool {
    chip_id == active_topic || (chip_id == "ua" && active_topic == "world")
}

pub struct ArticleLayout<'a> {
    pub article: &'a NewsArticle,
    pub title: Vec<String>,
    pub desc: Vec<String>,
    pub height: f32,
}

pub fn measure_articles<'a>(
    articles: &[&'a NewsArticle],
    list_w: f32,
    mut measure: impl FnMut(&str, &TextStyle) -> f32,
) -> (Vec<ArticleLayout<'a>>, f32) {
    let width = (list_w - 14.0).max(40.0);
    let max_text_w = (width - 26.0).max(20.0);
    let title_style = text(12.0, 600);
    let desc_style = text(11.5, 400);
    let mut items = Vec::with_capacity(articles.len());
    let mut content_h = 0.0;
    for (i, &article) in articles.iter().enumerate() {
        let mut title = wrap_plain(&article.title, max_text_w, |t| measure(t, &title_style));
        title.retain(|line| !line.is_empty());
        title.truncate(2);
        let mut desc = wrap_plain(&article.description, max_text_w, |t| measure(t, &desc_style));
        desc.retain(|line| !line.is_empty());
        desc.truncate(2);
        let height = 80.0 + title.len().max(1) as f32 * 19.0 + desc.len() as f32 * 18.0;
        if i > 0 {
            content_h += 10.0;
        }
        content_h += height;
        items.push(ArticleLayout { article, title, desc, height });
    }
    (items, content_h)
}

pub fn chat_height(state: &Load<NewsData>, query: &str, width: f32, canvas: &mut dyn Canvas) -> f32 {
    let list_h = match state {
        Load::Ready(data) => {
            let articles = panels::filter_news(&data.articles, query);
            if articles.is_empty() {
                STATE_H
            } else {
                let (_, content_h) = measure_articles(&articles, width, |t, st| canvas.measure_text(t, st).x);
                content_h.min(CHAT_LIST_MAX_H)
            }
        }
        Load::Loading | Load::Failed(_) => STATE_H,
    };
    TOP_H + list_h
}

pub fn paint_drawer(
    ui: &mut Ui<'_, Msg>,
    topic: &str,
    state: Option<&Load<NewsData>>,
    query: &mut TextBox,
    scroll: &mut ScrollModel,
    area: Rect,
) -> bool {
    paint(
        ui,
        topic,
        state,
        query,
        scroll,
        area,
        &|id| Msg::Panel(PanelMsg::Topic(id)),
        Msg::Panel(PanelMsg::NewsRefresh),
    )
    .0
}

pub fn paint_widget(
    ui: &mut Ui<'_, Msg>,
    msg_id: &str,
    topic: &str,
    state: &Load<NewsData>,
    view: &mut NewsViewState,
    area: Rect,
    feed_clip: Rect,
) -> bool {
    let (again, list_rect) = paint(
        ui,
        topic,
        Some(state),
        &mut view.query,
        &mut view.scroll,
        area,
        &|id| Msg::Widget(msg_id.to_owned(), Cmd::NewsTopic(id.into())),
        Msg::Widget(msg_id.to_owned(), Cmd::Refresh),
    );
    let clipped = list_rect.intersect(&feed_clip);
    view.list_rect = if clipped.is_empty() { Rect::default() } else { clipped };
    again
}

#[allow(clippy::too_many_arguments)]
fn paint(
    ui: &mut Ui<'_, Msg>,
    topic: &str,
    state: Option<&Load<NewsData>>,
    query: &mut TextBox,
    scroll: &mut ScrollModel,
    area: Rect,
    on_topic: &dyn Fn(&'static str) -> Msg,
    on_refresh: Msg,
) -> (bool, Rect) {
    let p = Palette::of(ui.theme());
    let light = ui.theme().kind == ThemeKind::Light;
    let mut again = false;

    let style_ = text(12.0, 500);
    let mut x = area.x;
    ui.clip(Rect::new(area.x, area.y, area.w, 32.0), 0.0, |ui| {
        for (id, label, glyph, dark_color, light_color) in TOPICS {
            let label = tr(label);
            let w = style::width_of(ui, label, style_) + 42.0;
            let rect = Rect::new(x, area.y + 1.0, w, 29.0);
            x += w + 6.0;
            let active = topic_active(id, topic);
            let r = style::hit(ui, id, rect, label, on_topic(id));
            ui.fill(
                rect,
                12.0,
                p.tint(if active {
                    0.15
                } else if r.hovered {
                    0.07
                } else {
                    0.01
                }),
            );
            ui.stroke(rect, 12.0, 1.0, p.tint(0.08));
            let color = if light { light_color } else { dark_color };
            let icon = if active { hex(color) } else { p.ink5 };
            style::glyph(ui, glyph, Point::new(rect.x + 19.0, rect.center().y), 14.0, icon);
            let inner = Rect::new(rect.x + 32.0, rect.y, w - 34.0, rect.h);
            style::label(ui, label, inner, style_, if active { p.ink1 } else { p.ink4 });
            style::focus_ring(ui, &r, 12.0);
        }
    });

    let refresh_label = tr("Refresh");
    let rw = style::width_of(ui, refresh_label, text(12.0, 600)) + 45.0;
    let refresh = Rect::new(area.right() - rw, area.y + 46.0, rw, 29.0);
    let search = Rect::new(area.x, refresh.y, (area.w - rw - 8.0).max(0.0), 29.0);
    ui.fill(search, 12.0, p.tint(0.02));
    ui.stroke(search, 12.0, 1.0, p.tint(0.07));
    style::glyph(ui, '\u{E721}', Point::new(search.x + 16.0, search.center().y), 13.0, p.ink5);
    let input = Rect::new(search.x + 24.0, search.y, (search.w - 30.0).max(0.0), search.h);
    if ui.text_field_at(input, tr("Search news"), query, "").changed {
        scroll.scroll_to(0.0);
        again = true;
    }
    if query.text().is_empty() {
        let at = Rect::new(input.x + 8.0, input.y, (input.w - 16.0).max(0.0), input.h);
        style::label(ui, tr("Search news..."), at, text(11.5, 400), p.ink5);
    }
    let r = style::hit(ui, "news-refresh", refresh, refresh_label, on_refresh);
    ui.fill(refresh, 12.0, p.tint(if r.hovered { 0.07 } else { 0.02 }));
    ui.stroke(refresh, 12.0, 1.0, p.tint(0.07));
    style::glyph(ui, '\u{E72C}', Point::new(refresh.x + 19.0, refresh.center().y), 13.0, p.ink3);
    let inner = Rect::new(refresh.x + 32.0, refresh.y, rw - 34.0, refresh.h);
    style::label(ui, refresh_label, inner, text(12.0, 600), p.ink3);
    style::focus_ring(ui, &r, 12.0);

    let list = Rect::new(area.x, area.y + TOP_H, area.w, (area.h - TOP_H).max(0.0));
    let data = match state {
        Some(Load::Ready(data)) => data,
        other => {
            let (message, color) = match other {
                Some(Load::Failed(e)) => (e.as_str(), ui.theme().danger),
                _ => (tr("Loading latest news..."), p.ink4),
            };
            style::centered(ui, message, Rect::new(list.x, list.y + 48.0, list.w, 18.0), text(12.0, 400), color);
            return (again, Rect::default());
        }
    };
    let articles = panels::filter_news(&data.articles, query.text());
    if articles.is_empty() {
        let row = Rect::new(list.x, list.y + 48.0, list.w, 18.0);
        style::centered(ui, tr("No news matching the selected filter"), row, text(12.0, 400), p.ink5);
        return (again, Rect::default());
    }
    let (items, content) = measure_articles(&articles, list.w, |t, st| ui.measure(t, st).x);
    let width = (list.w - 14.0).max(40.0);
    let teal = hex(if light { 0x115e59 } else { 0x2dd4bf });
    let teal_bg = hex(if light { 0x0f766e } else { 0x14b8a6 });
    let card_base = if light { ui.theme().widget_bg } else { p.surface0 };
    ui.scroll_view("news-list", list, scroll, content, |ui| {
        let mut y = ui.remaining().y;
        for (i, item) in items.iter().enumerate() {
            let card = Rect::new(list.x, y, width, item.height);
            y += item.height + 10.0;
            if card.bottom() < list.y || card.y > list.bottom() {
                continue;
            }
            let open = Msg::OpenLink(item.article.link.clone());
            let r = style::hit(ui, &format!("news-{i}"), card, &item.article.title, open);
            let card_fill = if light {
                card_base.with_alpha(if r.hovered { 0.45 } else { 0.7 })
            } else {
                card_base.with_alpha(if r.hovered { 0.3 } else { 0.55 })
            };
            ui.fill(card, 12.0, card_fill);
            ui.stroke(card, 12.0, 1.0, if r.hovered { teal.with_alpha(0.3) } else { p.tint(0.07) });
            let bw = style::width_of(ui, &item.article.source, text(10.0, 600)) + 16.0;
            let badge = Rect::new(card.x + 12.0, card.y + 12.0, bw.min(card.w * 0.5), 21.0);
            ui.fill(badge, 4.0, teal_bg.with_alpha(0.1));
            ui.stroke(badge, 4.0, 1.0, teal_bg.with_alpha(0.2));
            style::centered(ui, &item.article.source, badge, text(10.0, 600), teal);
            if !item.article.pub_date.is_empty() {
                let dw = style::width_of(ui, &item.article.pub_date, text(10.0, 400));
                let date = Rect::new(card.right() - 12.0 - dw, badge.y, dw, 21.0);
                style::glyph(ui, '\u{E823}', Point::new(date.x - 10.0, date.center().y), 11.0, p.ink5);
                style::label(ui, &item.article.pub_date, date, text(10.0, 400), p.ink5);
            }
            let mut ty = card.y + 39.0;
            for line in &item.title {
                let at = Rect::new(card.x + 12.0, ty, card.w - 20.0, 19.0);
                style::label(ui, line, at, text(12.0, 600), p.ink1);
                ty += 19.0;
            }
            ty += 3.0;
            for line in &item.desc {
                let at = Rect::new(card.x + 12.0, ty, card.w - 20.0, 18.0);
                style::label(ui, line, at, text(11.5, 400), p.ink4);
                ty += 18.0;
            }
            let more = tr("Read on site");
            let mw = style::width_of(ui, more, text(10.0, 500));
            let row = Rect::new(card.right() - 28.0 - mw, card.bottom() - 28.0, mw, 18.0);
            let color = if r.hovered { teal } else { p.ink5 };
            style::label(ui, more, row, text(10.0, 500), color);
            style::glyph(ui, EXTERNAL, Point::new(row.right() + 10.0, row.center().y), 11.0, color);
            style::focus_ring(ui, &r, 12.0);
        }
    });
    (again, list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::chat::view::{card_width, column, sample, ChatData, ChatView, HEIGHT, WIDTH};
    use echo_core::widgets::Widget;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};
    use std::collections::HashMap;

    fn sample_articles(n: usize) -> Vec<NewsArticle> {
        (0..n)
            .map(|i| NewsArticle {
                title: format!("Article {i} headline about Rust and Windows"),
                link: format!("https://example.com/{i}"),
                source: if i == 0 { "Alpha Source".into() } else { "Beta Wire".into() },
                pub_date: "26.12 10:30".into(),
                description: format!("Summary text for item {i}."),
            })
            .collect()
    }

    #[test]
    fn topic_active_matches_id_and_maps_world_to_ua() {
        assert!(topic_active("it", "it"));
        assert!(topic_active("ua", "ua"));
        assert!(topic_active("ua", "world"));
        assert!(!topic_active("ai", "world"));
    }

    #[test]
    fn chat_height_agrees_with_paint_widget_and_caps_inner_list() {
        let mut canvas = RecordingCanvas::new();
        let w = 800.0;
        let loading = Load::Loading;
        assert_eq!(chat_height(&loading, "", w, &mut canvas), TOP_H + STATE_H);

        let failed = Load::Failed("offline".into());
        assert_eq!(chat_height(&failed, "", w, &mut canvas), TOP_H + STATE_H);

        let empty = Load::Ready(NewsData { topic: "it".into(), stale: false, articles: vec![] });
        assert_eq!(chat_height(&empty, "", w, &mut canvas), TOP_H + STATE_H);

        let five = Load::Ready(NewsData { topic: "it".into(), stale: false, articles: sample_articles(5) });
        let h = chat_height(&five, "", w, &mut canvas);
        assert_eq!(h, TOP_H + CHAT_LIST_MAX_H);

        let mut view_state = NewsViewState::default();
        let mut session = Session::<Msg>::new();
        let area = Rect::new(20.0, 40.0, w, h);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], area, |ui| {
            paint_widget(ui, "n1", "it", &five, &mut view_state, area, Rect::new(0.0, 0.0, 1000.0, 800.0));
        });
        assert_eq!(view_state.list_rect, Rect::new(20.0, 40.0 + TOP_H, w, CHAT_LIST_MAX_H));
        assert!(view_state.scroll.max() > 0.0);

        // Filtering down to 1 match shrinks height and eliminates overflow.
        let filtered_h = chat_height(&five, "Alpha", w, &mut canvas);
        assert!(filtered_h < h);
    }

    #[test]
    fn drawer_and_chat_emit_distinct_actions_for_topics_and_refresh() {
        let widget = sample::news();
        let Widget::News { topic, state } = &widget else { panic!("expected news") };
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        let area = Rect::new(0.0, 0.0, 800.0, 500.0);

        let mut view_state = NewsViewState::default();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], area, |ui| {
            paint_widget(ui, "msg-9", topic, state, &mut view_state, area, area);
        });
        let hits = &session.frame().hits;
        assert!(hits.iter().any(|h| h.action == Some(Msg::Widget("msg-9".into(), Cmd::NewsTopic("ai".into())))));
        assert!(hits.iter().any(|h| h.action == Some(Msg::Widget("msg-9".into(), Cmd::Refresh))));
        assert!(hits.iter().any(|h| h.action == Some(Msg::OpenLink("https://example.com/article".into()))));
        assert!(!hits.iter().any(|h| matches!(h.action, Some(Msg::Panel(_)))));

        let mut query = TextBox::new();
        let mut scroll = ScrollModel::default();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], area, |ui| {
            paint_drawer(ui, topic, Some(state), &mut query, &mut scroll, area);
        });
        let hits = &session.frame().hits;
        assert!(hits.iter().any(|h| h.action == Some(Msg::Panel(PanelMsg::Topic("ai")))));
        assert!(hits.iter().any(|h| h.action == Some(Msg::Panel(PanelMsg::NewsRefresh))));
        assert!(!hits.iter().any(|h| matches!(h.action, Some(Msg::Widget(..)))));
    }

    #[test]
    fn chat_renders_full_width_news_in_both_themes() {
        let mut msg = sample::widget_message("n0");
        let w = sample::news();
        msg.content = serde_json::to_string(&w).unwrap();
        let widgets = HashMap::from([("n0".to_owned(), w)]);
        let data = ChatData {
            messages: vec![&msg],
            headers: &[],
            current: "s0",
            revision: 1,
            streaming: false,
            can_continue: false,
            provider: "gemini",
            model: "m".into(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &widgets,
        };
        for theme in [Theme::dark(), Theme::light()] {
            let mut view = ChatView::default();
            let mut canvas = RecordingCanvas::new();
            view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut canvas);
            let mut session = Session::<Msg>::new();
            session.paint(&mut canvas, &theme, 1.0, &Input::default(), &[], Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
                view.view(ui, &data);
            });
            let expected_card_w = card_width(column(Rect::new(0.0, 0.0, WIDTH, HEIGHT)).1);
            assert!(expected_card_w > 512.0);
            let list_rect = view.news_states.get("n0").map(|s| s.list_rect).unwrap_or_default();
            assert!(list_rect.w > 700.0, "news should span full message width, got {}", list_rect.w);
            assert!(canvas.ops.iter().any(|op| matches!(
                op,
                DrawOp::Text { text, .. } if text == tr("Read on site")
            )));
        }
    }

    #[test]
    fn messages_keep_independent_state_and_wheel_scrolls_list_then_chat() {
        let make_msg = |id: &str, topic: &str| {
            let mut m = sample::widget_message(id);
            let w = Widget::News {
                topic: topic.into(),
                state: Load::Ready(NewsData {
                    topic: topic.into(),
                    stale: false,
                    articles: sample_articles(6),
                }),
            };
            m.content = serde_json::to_string(&w).unwrap();
            (m, w)
        };
        let (m1, w1) = make_msg("n1", "it");
        let (m2, w2) = make_msg("n2", "science");
        let widgets = HashMap::from([("n1".to_owned(), w1), ("n2".to_owned(), w2)]);
        let data = ChatData {
            messages: vec![&m1, &m2],
            headers: &[],
            current: "s0",
            revision: 1,
            streaming: false,
            can_continue: false,
            provider: "gemini",
            model: "m".into(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &widgets,
        };
        let theme = Theme::dark();
        let mut view = ChatView::default();
        let mut session = Session::<Msg>::new();
        let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        let paint = |view: &mut ChatView, session: &mut Session<Msg>, input: Input| {
            let mut canvas = RecordingCanvas::new();
            view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut canvas);
            session.run(&mut canvas, &theme, 1.0, &input, bounds, |ui| {
                view.view(ui, &data);
            });
        };
        paint(&mut view, &mut session, Input::default());
        view.feed.scroll_to(0.0);
        paint(&mut view, &mut session, Input::default());

        let n1_list = view.news_states["n1"].list_rect;
        assert!(n1_list.h > 0.0);
        let inside_n1 = n1_list.center();

        // At top of n1's inner list: wheel down scrolls the inner list (view.wheel returns false).
        assert!(!view.wheel(inside_n1, 1.0, (WIDTH, HEIGHT)));
        paint(&mut view, &mut session, Input::at(inside_n1).with_wheel(0.0, 1.0).at_time(0));
        paint(&mut view, &mut session, Input::at(inside_n1).at_time(500));
        assert!(view.news_states["n1"].scroll.offset() > 0.0);
        assert_eq!(view.feed.offset(), 0.0);
        assert_eq!(view.news_states["n2"].scroll.offset(), 0.0);

        // At the end of n1's inner list: wheel down scrolls the chat feed instead.
        let max = view.news_states["n1"].scroll.max();
        view.news_states.get_mut("n1").unwrap().scroll.scroll_to(max);
        assert!(view.wheel(inside_n1, 1.0, (WIDTH, HEIGHT)));
        for _ in 0..30 {
            view.feed.advance(0.016);
        }
        assert!(view.feed.offset() > 0.0);

        // Typing into n1's search box filters only n1 and leaves n2 untouched.
        view.feed.scroll_to(0.0);
        paint(&mut view, &mut session, Input::default());
        view.news_states.get_mut("n1").unwrap().query.insert("Alpha");
        view.news_states.get_mut("n1").unwrap().scroll.scroll_to(0.0);
        let old_h1 = view.feed.height(0);
        let old_h2 = view.feed.height(1);
        paint(&mut view, &mut session, Input::default());
        assert!(view.feed.height(0) < old_h1);
        assert_eq!(view.feed.height(1), old_h2);
        assert!(view.news_states["n2"].query.text().is_empty());
    }
}
