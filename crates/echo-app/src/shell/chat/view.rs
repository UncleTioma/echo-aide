//! The chat's picture: command bar, message feed, popups. Shared by the window and `--render chat`.
//! `prepare` lays out what is near the screen; `view` paints and records it.

use super::style::{self, Palette};
use super::{card, feed as feed_view, provider};
use super::{drawer, history, models::ModelMenu, tabs::PanelMsg};
use crate::shell::alias_form_view::AliasesPanel;
use crate::shell::recordings::RecordingsPage;
use crate::shell::row_icons::RowIcons;
use crate::shell::settings_ui::SettingsPage;
use echo_brain::providers::chatgpt::USAGE_URL;
use echo_core::textbox::TextBox;
use echo_core::widgets::{Cmd, Widget};
use echo_core::{
    chat::{
        attach::PlaceholderRotator,
        feed::{estimate_height, wrap_plain, Feed},
        suggest::Suggestions,
        ChatMessage, ChatSessionHeader, FileAttachment,
    },
    i18n::tr,
};
use echo_ui::{Canvas, EditorResponse, EditorState, ImageId, Markdown, Point, Rect, Theme, Ui};
use std::collections::{HashMap, HashSet};

/// The old window's size.
pub const WIDTH: f32 = 976.0;
pub const HEIGHT: f32 = 700.0;
pub(super) const GAP: f32 = 14.0;
const LINE_H: f32 = 20.0;
const EDITOR_LINE: f32 = 19.0;
const MARGIN: f32 = 12.0;
const BAR_H: f32 = 57.0;
/// The field keeps this width while the model chip has any to give.
const FIELD_MIN: f32 = 140.0;
/// A narrower chip says nothing: it is hidden instead.
const CHIP_MIN: f32 = 56.0;
/// Laid out beyond the viewport so a wheel step never shows an estimate.
const OVERSCAN: f32 = 200.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    NewChat,
    Select(String),
    Favorite(String, bool),
    /// First press arms, the second deletes.
    Delete(String),
    Stop,
    Continue,
    ToggleModels,
    /// Right click on the model chip.
    ToggleProviders,
    RefreshModels,
    PickModel(String),
    AiSettings,
    ToggleHistory,
    /// The history footer: the open chat as a DOCX file.
    Export,
    ToggleQuick,
    PickProvider(&'static str),
    Capture,
    Attach,
    Voice,
    Settings,
    /// A row of the list under the bar.
    Suggest(usize),
    /// A card of the empty chat.
    OpenWidget(&'static str),
    Prompt(String),
    HubCustomize,
    HubChooseRates,
    HubChoosePlayer,
    HubPlayerPick(usize),
    HubPlayerEcho,
    HubPlayerNothing,
    HubPlayerOther,
    HubPlayerBack,
    HubPlayerClose,
    HubEdit(echo_core::hub::Edit),
    HubOpen(&'static str),
    HubOpenDownload(usize),
    HubMedia(echo_core::bar_actions::MediaCommand),
    RemoveAttachment(usize),
    Copy(String),
    OpenLink(String),
    ToEnd,
    /// A button of the widget with this id (a message id or a companion tab).
    Widget(String, Cmd),
    /// The companion panel; true opens it on the left.
    ToggleSide(bool),
    /// A click inside the settings panel, which handles it itself.
    Inside,
    HistoryTab(bool),
    Rename(String, String),
    RenameSave,
    RenameCancel,
    /// A recording of the history, by id.
    OpenRecordings(String),
    Panel(PanelMsg),
}

pub struct ChatData<'a> {
    pub messages: Vec<&'a ChatMessage>,
    pub headers: &'a [ChatSessionHeader],
    pub current: &'a str,
    pub revision: u64,
    pub streaming: bool,
    pub can_continue: bool,
    pub provider: &'a str,
    pub model: String,
    pub attachments: &'a [FileAttachment],
    /// UTC nanoseconds and the local zone, for the history groups.
    pub now: i128,
    pub zone_secs: i64,
    /// Widgets alive in this run; others are read back from their message.
    pub widgets: &'a HashMap<String, Widget>,
}

fn is_widget(m: &ChatMessage) -> bool {
    m.kind == "widget"
}

fn saved_widget(m: &ChatMessage) -> Widget {
    let mut widget = serde_json::from_str::<Widget>(&m.content)
        .unwrap_or_else(|_| Widget::Text { title: String::new(), body: m.content.clone() });
    widget.settle();
    widget
}

pub(super) enum Body {
    Markdown(Box<Markdown>),
    /// Wrapped plain text and the width it was wrapped to.
    Lines(Vec<String>, f32),
    /// Parsed from the message; a live widget wins over it.
    Widget(Box<Widget>),
}

pub(super) struct Item {
    pub(super) body: Body,
    content_len: usize,
    pub(super) body_h: f32,
}

impl Item {
    pub(super) fn lines(&self) -> usize {
        match &self.body {
            Body::Lines(lines, _) => lines.len(),
            _ => 0,
        }
    }
}

#[derive(Default)]
pub struct ChatView {
    pub feed: Feed,
    /// Only what is near the viewport; heights of the rest stay in `feed`.
    pub(super) cache: HashMap<String, Item>,
    revision: u64,
    feed_w: f32,
    pub editor: EditorState,
    pub models_open: bool,
    pub models: ModelMenu,
    /// Where the model chip was last drawn; no width while it is hidden.
    pub chip: Rect,
    pub history_open: bool,
    /// The aliases popup while the lightning menu is open.
    pub quick: Option<AliasesPanel>,
    pub dragging_files: bool,
    pub confirm_delete: Option<String>,
    pub history_scroll: f32,
    /// Short message under the bar, such as a refused file.
    pub notice: String,
    /// The settings panel shown instead of the feed.
    pub settings: Option<Box<SettingsPage>>,
    /// The recordings panel shown instead of the feed; never together with the settings.
    pub recordings_page: Option<Box<RecordingsPage>>,
    pub history_recordings: bool,
    pub history_search: TextBox,
    /// The search words and the chats they were found in.
    pub history_found: Option<(String, std::collections::HashSet<String>)>,
    /// Text picked with the mouse in an answer.
    pub selection: Option<feed_view::Selection>,
    /// `(id, title, detail)` of the recordings tab.
    pub recordings: Vec<(String, String, String)>,
    pub rename: Option<(String, TextBox)>,
    /// The fields of the calculator and file search drawers.
    pub calc: TextBox,
    /// A drawer just opened: its field takes the keyboard once.
    pub focus_field: bool,
    pub find: TextBox,
    /// The companion panel and its tab, when open.
    pub side: Option<drawer::PanelTab>,
    pub panel: drawer::Panel,
    pub side_left: bool,
    pub(super) news_states: HashMap<String, super::news::NewsViewState>,
    pub sudoku: echo_core::widgets::sudoku::SudokuState,
    pub map: crate::shell::widgets::map::State,
    pub tile_ids: HashMap<echo_core::widgets::map::TileKey, echo_ui::ImageId>,
    pub suggestions: Suggestions,
    pub row_icons: RowIcons,
    pub selected: usize,
    /// The text whose suggestions Esc closed.
    pub dismissed: String,
    pub hub: super::hub::State,
    pub placeholder: PlaceholderRotator,
    pub thumbnails: HashMap<String, ImageId>,
    bar_bottom: f32,
    pub(super) thumb_start: f32,
}

#[derive(Default)]
pub struct Painted {
    pub editor: EditorResponse,
    /// The top of the window: it moves it, except where a control is.
    pub drag_zone: Rect,
    pub close_settings: bool,
    pub close_recordings: bool,
    pub history: history::Outcome,
    pub drawer: drawer::Outcome,
    /// The feed moved while painting, so another pass is due.
    pub again: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Areas {
    pub bar: Rect,
    pub feed: Rect,
    pub editor: Rect,
    /// Zero while the chip is hidden.
    pub chip_w: f32,
}

pub(super) fn key_of(i: usize, message: &ChatMessage) -> String {
    if message.id.is_empty() {
        format!("#{i}")
    } else {
        message.id.clone()
    }
}

/// Where the messages sit in the feed: left edge and width.
pub(super) fn column(feed: Rect) -> (f32, f32) {
    (feed.x + 18.0, (feed.w - 48.0).max(80.0))
}

/// Assistant cards take a little less than the column, as in the old chat.
pub(super) fn card_width(column: f32) -> f32 {
    column * 0.96
}

impl ChatView {
    pub fn suggesting(&self) -> bool {
        !self.suggestions.rows.is_empty() && self.dismissed != self.editor.editor.text()
    }

    fn areas(&self, data: &ChatData<'_>, size: (f32, f32), theme: &Theme, canvas: &mut dyn Canvas) -> Areas {
        let (w, h) = size;
        let model = if data.model.is_empty() { provider::label(data.provider) } else { &data.model };
        // No provider, no chip: an invented model name would promise an answer.
        let stacked = w < 460.0;
        let wanted = if data.provider.is_empty() || stacked {
            0.0
        } else {
            (canvas.measure_text(model, &style::mono(11.0, 400)).x.ceil() + 18.0).min(w * 0.25)
        };
        let bar_w = w - 2.0 * MARGIN;
        // Seven buttons and the search icon leave the rest to the field and the chip.
        let room = bar_w - 16.0 - 7.0 * 38.0 - 12.0 - 8.0 - 38.0;
        let fits = wanted.min(room - FIELD_MIN);
        let chip_w = if fits < wanted.min(CHIP_MIN) { 0.0 } else { fits };
        // Without a chip its gap goes to the field too.
        let editor_w =
            if stacked { bar_w - 53.0 } else { (room + if chip_w > 0.0 { -chip_w } else { 12.0 }).max(80.0) };
        let body = chat_body(theme);
        let rows = wrap_plain(&self.editor.editor.text(), editor_w - 24.0, |s| canvas.measure_text(s, &body).x)
            .len()
            .clamp(1, 6);
        let editor_h = rows as f32 * EDITOR_LINE + 16.0;
        let header = super::top::attachment_bar_layout(MARGIN, MARGIN - 1.0, bar_w, data.attachments, &mut |s, st| {
            canvas.measure_text(s, &st).x.ceil() + 1.0
        });
        let header_h = header.chips_h + header.actions_h;
        let toolbar_h = if stacked { 38.0 } else { 0.0 };
        let input_h = (editor_h + 22.0).max(BAR_H) + toolbar_h;
        let bar = Rect::new(MARGIN, MARGIN - 1.0, bar_w, header_h + input_h);
        let notice = if self.notice.is_empty() { 0.0 } else { 22.0 };
        let gap = if data.messages.is_empty() { 16.0 } else { 24.0 };
        let top = bar.bottom() + gap + plan_h(data) + notice;
        Areas {
            bar,
            feed: Rect::new(0.0, top, w, (h - top - MARGIN).max(0.0)),
            editor: Rect::new(
                bar.x + 37.0,
                bar.y + header_h + (input_h - toolbar_h - editor_h) / 2.0,
                editor_w,
                editor_h,
            ),
            chip_w,
        }
    }

    /// Brings the feed up to date with `data` and lays out the messages near the viewport.
    pub fn prepare(&mut self, data: &ChatData<'_>, size: (f32, f32), theme: &Theme, canvas: &mut dyn Canvas) {
        let areas = self.areas(data, size, theme, canvas);
        let width = column(areas.feed).1;
        let count = data.messages.len();
        let switched = data.revision != self.revision;
        if switched || width != self.feed_w || count < self.feed.len() {
            if switched {
                self.feed = Feed::new([]);
                self.cache.clear();
                self.news_states.clear();
            }
            self.revision = data.revision;
            self.feed_w = width;
            self.feed.reset(data.messages.iter().map(|m| estimate_height(&m.content, width)));
        }
        for m in &data.messages[self.feed.len()..] {
            self.feed.push(estimate_height(&m.content, width));
        }
        self.feed.set_viewport(areas.feed.h);
        // Measured heights can change which messages are visible; settle in a few passes.
        for _ in 0..3 {
            let range = self.feed.visible(OVERSCAN);
            for i in range.clone() {
                let height = self.measure_item(data, i, width, theme, canvas);
                self.feed.set_height(i, height);
            }
            if self.feed.visible(OVERSCAN) == range {
                break;
            }
        }
        let keep: HashSet<String> = self.feed.visible(OVERSCAN * 3.0).map(|i| key_of(i, data.messages[i])).collect();
        self.cache.retain(|k, _| keep.contains(k));
    }

    fn measure_item(
        &mut self,
        data: &ChatData<'_>,
        i: usize,
        width: f32,
        theme: &Theme,
        canvas: &mut dyn Canvas,
    ) -> f32 {
        let m = data.messages[i];
        if is_widget(m) {
            let key = key_of(i, m);
            let item = self.cache.entry(key.clone()).or_insert_with(|| Item {
                body: Body::Widget(Box::new(saved_widget(m))),
                content_len: m.content.len(),
                body_h: 0.0,
            });
            // A tool answer replaces the streamed text under the same message id.
            if !matches!(item.body, Body::Widget(_)) {
                item.body = Body::Widget(Box::new(saved_widget(m)));
                item.content_len = m.content.len();
            }
            if let Body::Widget(saved) = &mut item.body {
                if item.content_len != m.content.len() {
                    **saved = saved_widget(m);
                    item.content_len = m.content.len();
                }
                let widget = data.widgets.get(&m.id).unwrap_or(saved);
                item.body_h = match widget {
                    Widget::News { state, .. } => {
                        let query = self.news_states.get(&key).map_or("", |s| s.query.text());
                        super::news::chat_height(state, query, feed_view::body_width(card_width(width)), canvas)
                    }
                    _ => card::height(widget, &widget.card((data.now / 1_000_000) as i64)),
                };
            }
            return feed_view::height(item, m, false, false);
        }
        let user = m.role == "user";
        let markdown = !user && m.kind != "error";
        let inner = feed_view::body_width(card_width(width));
        let plain_w = if user { width * 0.85 - 34.0 } else { inner };
        let style = if user { feed_view::BUBBLE_STYLE } else { chat_body(theme) };
        let key = key_of(i, m);
        let item = self.cache.entry(key).or_insert_with(|| Item {
            body: if markdown {
                Body::Markdown(Box::new(Markdown::parse(&m.content)))
            } else {
                Body::Lines(Vec::new(), 0.0)
            },
            content_len: if markdown { m.content.len() } else { usize::MAX },
            body_h: 0.0,
        });
        match &mut item.body {
            Body::Markdown(md) => {
                // A streamed answer only grows: parse the new tail, not the whole message.
                if m.content.len() != item.content_len {
                    match m.content.strip_prefix(md.source()) {
                        Some(more) => md.append(more),
                        None => **md = Markdown::parse(&m.content),
                    }
                    item.content_len = m.content.len();
                }
                item.body_h = if m.content.is_empty() { LINE_H } else { md.layout(inner, theme, canvas) };
            }
            Body::Widget(_) => {}
            Body::Lines(lines, used) => {
                if item.content_len != m.content.len() || *used != plain_w {
                    *lines = if m.content.is_empty() {
                        Vec::new()
                    } else {
                        wrap_plain(&m.content, plain_w, |s| canvas.measure_text(s, &style).x)
                    };
                    *used = plain_w;
                    item.content_len = m.content.len();
                }
                item.body_h = lines.len() as f32 * LINE_H;
            }
        }
        feed_view::height(item, m, user, data.can_continue && i + 1 == data.messages.len())
    }

    pub(super) fn news_scrolling(&self) -> bool {
        self.news_states.values().any(|s| s.scroll.is_moving())
    }

    fn news_can_scroll(&self, at: Point, notches: f32) -> bool {
        if notches == 0.0 {
            return false;
        }
        self.news_states.values().any(|s| {
            if !s.list_rect.contains(at) || s.scroll.max() <= 0.0 {
                return false;
            }
            let effective = (s.scroll.offset() + s.scroll.velocity() / echo_ui::DECAY).clamp(0.0, s.scroll.max());
            if notches > 0.0 {
                effective < s.scroll.max() - 0.5
            } else {
                effective > 0.5
            }
        })
    }

    /// Wheel over the history list, the feed or (handled by the editor itself) the input.
    pub fn wheel(&mut self, at: Point, notches: f32, _size: (f32, f32)) -> bool {
        // Settings, the panel and the popups scroll themselves.
        let panel = self.settings.is_some() || self.recordings_page.is_some();
        if panel || self.quick.is_some() || self.side.is_some() || self.models_open {
            return false;
        }
        if self.history_open {
            self.history_scroll = (self.history_scroll + notches * 68.0).max(0.0);
        } else if at.y > self.bar_bottom.max(MARGIN + BAR_H) {
            if self.news_can_scroll(at, notches) {
                return false;
            }
            // The feed counts notches away from the user, like Win32.
            if self.hub.visible {
                if self.hub.player_picker.open {
                    self.hub.player_picker.scroll(notches);
                    return true;
                }
                if self.hub.rate_select.iter().any(|s| s.open) {
                    return false;
                }
                if self.hub.drag.is_none() && !self.hub.viewport.contains(at) {
                    return false;
                }
                self.hub.offset = (self.hub.offset + notches * 68.0).clamp(0.0, self.hub.max_scroll);
            } else {
                self.feed.wheel(-notches);
            }
        } else {
            return false;
        }
        true
    }

    pub fn view(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>) -> Painted {
        let t = ui.theme();
        self.hub.visible = data.messages.is_empty()
            && !(self.side.is_some() && self.panel.companion)
            && self.settings.is_none()
            && self.recordings_page.is_none();
        let p = if self.hub.visible { super::hub::window_palette(ui) } else { Palette::of(t) };
        let bounds = ui.remaining();
        let areas = self.areas(data, (bounds.w, bounds.h), t, ui.canvas());
        self.bar_bottom = areas.bar.bottom();
        ui.set_static_carets(true);
        ui.fill(bounds, 0.0, p.surface0);
        let before = self.feed.offset();
        let mut close_settings = false;
        let mut feed_again = false;
        let mut close_recordings = false;
        let paneled = self.settings.is_some() || self.recordings_page.is_some();
        if !paneled && !(self.side.is_some() && self.panel.companion) {
            feed_again = self.paint_feed(ui, data, areas.feed);
        } else {
            for state in self.news_states.values_mut() {
                state.list_rect = Rect::default();
            }
        }
        if data.provider == "chatgpt" && !paneled && self.side.is_none() {
            paint_plan(ui, Rect::new(areas.bar.x + 8.0, areas.bar.bottom() + 6.0, areas.bar.w - 16.0, 16.0));
        }
        if !self.notice.is_empty() {
            let row = Rect::new(areas.bar.x + 8.0, areas.bar.bottom() + 8.0 + plan_h(data), areas.bar.w - 16.0, 18.0);
            style::label(ui, &self.notice, row, style::text(12.0, 400), t.warn);
        }
        let editor = self.paint_bar(ui, data, &areas);
        let y = areas.bar.bottom() + 14.0;
        let panel = Rect::new(areas.bar.x, y, areas.bar.w, (bounds.h - y - MARGIN).max(0.0));
        if let Some(page) = &mut self.settings {
            ui.with_id("settings-panel", |ui| close_settings = page.panel(ui, panel, Msg::Inside));
        }
        let mut panel_again = false;
        if let Some(page) = &mut self.recordings_page {
            ui.with_id("recordings-panel", |ui| {
                let painted = page.panel(ui, panel, bounds, Msg::Inside);
                close_recordings = painted.close;
                panel_again = painted.again;
            });
        }
        self.paint_arrows(ui, bounds);
        self.paint_suggestions(ui, &areas);
        let (history, quick_again) = self.paint_popups(ui, data, &areas, bounds);
        let drawer = match self.side {
            Some(tab) => {
                // A tile's view takes the feed's place; a drawer covers the whole window.
                let top = if self.panel.companion { areas.bar.bottom() + 12.0 } else { MARGIN };
                let rect = Rect::new(MARGIN, top, bounds.w - 2.0 * MARGIN, (bounds.h - top - MARGIN).max(0.0));
                self.paint_drawer(ui, data, tab, rect, bounds)
            }
            None => Default::default(),
        };
        // The edge tabs stay above the drawer and the history.
        if self.side.is_some() || self.history_open {
            ui.with_id("over", |ui| self.paint_arrows(ui, bounds));
        }
        if self.dragging_files {
            ui.fill(bounds, 0.0, t.scrim);
            let card = Rect::new(bounds.w / 2.0 - 170.0, bounds.h / 2.0 - 50.0, 340.0, 100.0);
            ui.fill(card, t.radius_lg, t.popup_solid);
            ui.stroke(card, t.radius_lg, 2.0, t.accent);
            style::centered(ui, tr("Drop files to attach"), card, t.font_subtitle, t.text);
        }
        let drawer_again = drawer.again;
        Painted {
            editor,
            drag_zone: Rect::new(0.0, 0.0, bounds.w, areas.bar.bottom()),
            close_settings,
            close_recordings,
            history,
            drawer,
            again: self.feed.offset() != before || feed_again || quick_again || drawer_again || panel_again,
        }
    }
}

/// Room under the bar for [`paint_plan`].
fn plan_h(data: &ChatData<'_>) -> f32 {
    if data.provider == "chatgpt" {
        12.0
    } else {
        0.0
    }
}

/// Whose limits the chat uses, and where to see what is left of them.
fn paint_plan(ui: &mut Ui<'_, Msg>, row: Rect) {
    let p = Palette::of(ui.theme());
    let st = style::text(11.0, 400);
    let said = tr("Using ChatGPT plan");
    let w = style::width_of(ui, said, st);
    style::label(ui, said, Rect::new(row.x, row.y, w, row.h), st, p.ink4);
    let name = tr("Manage usage");
    let link = Rect::new(row.x + w + 10.0, row.y, style::width_of(ui, name, st), row.h);
    let r = style::hit(ui, "plan-usage", link, name, Msg::OpenLink(USAGE_URL.into()));
    style::label(ui, name, link, st, if r.hovered { p.ink1 } else { p.ink3 });
    let line = Rect::new(link.x, link.bottom() - 2.0, link.w, 1.0);
    ui.fill(line, 0.0, p.tint(if r.hovered { 0.5 } else { 0.2 }));
    style::focus_ring(ui, &r, 4.0);
}

/// The old web view's `title` bubble under the pointer, drawn over everything else.
pub fn paint_tooltip(
    canvas: &mut dyn echo_ui::Canvas,
    theme: &Theme,
    at: echo_ui::Point,
    size: (f32, f32),
    text: &str,
) {
    use crate::shell::popups::tooltip;
    let (w, h) = tooltip::size(canvas.measure_text(text, &echo_ui::TextStyle::new(12.0, 400)).x);
    let (x, y) = echo_core::bar_tooltip::place((at.x, at.y), (w, h), (0.0, 0.0, size.0, size.1), true, 1.0);
    tooltip::paint(canvas, Rect::new(x, y, w, h), text, theme.kind);
}

fn chat_body(theme: &Theme) -> echo_ui::TextStyle {
    style::chat_theme(theme).font_body
}

/// Fake chats for `--render chat` and tests.
#[path = "sample.rs"]
pub mod sample;

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, RecordingCanvas, Session};

    fn data<'a>(messages: &'a [ChatMessage], streaming: bool) -> ChatData<'a> {
        ChatData {
            messages: messages.iter().collect(),
            headers: &[],
            current: "s",
            revision: 1,
            streaming,
            can_continue: false,
            provider: "gemini",
            model: "m".into(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: Box::leak(Box::default()),
        }
    }

    fn many(n: usize) -> Vec<ChatMessage> {
        (0..n)
            .map(|i| ChatMessage {
                id: i.to_string(),
                role: if i % 2 == 0 { "user".into() } else { "assistant".into() },
                content: format!("message {i} with **bold** text"),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn a_streamed_reply_becomes_a_live_currency_card_without_reopening() {
        use crate::shell::{
            chat::measure::visible_ops,
            damage::{damage, Damage},
        };
        use echo_core::widgets::{Load, Rates, Update};
        let theme = Theme::midnight();
        let mut view = ChatView::default();
        let mut messages = many(2);
        messages[1].content.clear();
        let mut widgets = HashMap::new();
        let paint = |view: &mut ChatView, messages: &[ChatMessage], widgets: &HashMap<String, Widget>, streaming| {
            let data = ChatData { widgets, ..data(messages, streaming) };
            let mut canvas = RecordingCanvas::new();
            view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut canvas);
            let mut session = Session::<Msg>::new();
            session.run(&mut canvas, &theme, 1.0, &Input::default(), Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
                view.view(ui, &data);
            });
            visible_ops(canvas.ops)
        };
        let text = |ops: &[echo_ui::DrawOp], wanted: &str| {
            ops.iter().any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == wanted))
        };
        paint(&mut view, &messages, &widgets, true);
        let mut widget =
            Widget::Currency { crypto: false, query: (1526.0, "USD".into(), "UAH".into()), state: Load::Loading };
        messages[1].kind = "widget".into();
        messages[1].content = serde_json::to_string(&widget).unwrap();
        widgets.insert("1".into(), widget.clone());
        let loading = paint(&mut view, &messages, &widgets, false);
        assert!(text(&loading, tr("Loading…")));
        let loading_height = view.feed.height(1);
        widget.apply(Update::Rates(Ok(Rates {
            headline: "1526.00 USD = 63329.00 UAH".into(),
            rows: vec![("USD".into(), "41.50 UAH".into())],
            ..Default::default()
        })));
        widgets.insert("1".into(), widget.clone());
        messages[1].content = serde_json::to_string(&widget).unwrap();
        let ready = paint(&mut view, &messages, &widgets, false);
        assert!(text(&ready, tr("Currency")));
        assert!(text(&ready, "63329.00"));
        assert!(view.feed.height(1) > loading_height);
        assert_ne!(damage(&loading, &ready), Damage::None);
        let reopened = paint(&mut ChatView::default(), &messages, &HashMap::new(), false);
        assert_eq!(ready, reopened);
    }

    #[test]
    fn a_thousand_messages_lay_out_only_the_visible_ones() {
        let messages = many(1000);
        let mut view = ChatView::default();
        let mut canvas = RecordingCanvas::new();
        let theme = Theme::dark();
        let size = (WIDTH, HEIGHT);
        view.prepare(&data(&messages, false), size, &theme, &mut canvas);
        assert_eq!(view.feed.len(), 1000);
        assert!(view.cache.len() < 40, "{} cached", view.cache.len());
        for _ in 0..20 {
            view.feed.wheel(40.0);
            while view.feed.advance(0.016) {}
            view.prepare(&data(&messages, false), size, &theme, &mut canvas);
        }
        assert!(view.cache.len() < 60, "{} cached", view.cache.len());
        let mut session = Session::<Msg>::new();
        let mut painted = RecordingCanvas::new();
        session.run(&mut painted, &theme, 1.0, &Input::default(), Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
            view.view(ui, &data(&messages, false));
        });
        assert!(painted.ops.len() < 600, "{} draw ops", painted.ops.len());
    }

    #[test]
    fn an_empty_finished_reply_explains_why_the_card_is_empty() {
        let mut messages = many(2);
        messages[1].content.clear();
        let data = data(&messages, false);
        let theme = Theme::dark();
        let mut view = ChatView::default();
        let mut canvas = RecordingCanvas::new();
        view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut canvas);
        Session::<Msg>::new().run(
            &mut canvas,
            &theme,
            1.0,
            &Input::default(),
            Rect::new(0.0, 0.0, WIDTH, HEIGHT),
            |ui| {
                view.view(ui, &data);
            },
        );
        assert!(canvas
            .ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == tr("No reply received."))));
    }

    #[test]
    fn the_chatgpt_plan_is_named_with_the_way_to_its_usage() {
        let mut messages = many(2);
        messages[1].kind = "error".into();
        messages[1].extra.insert(crate::shell::chat::conversation::PLAN_LIMIT_KEY.into(), true.into());
        let theme = Theme::dark();
        let links = |provider: &str, messages: &[ChatMessage]| {
            let data = ChatData { provider, ..data(messages, false) };
            let mut view = ChatView::default();
            view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut RecordingCanvas::new());
            let mut session = Session::<Msg>::new();
            let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
            let mut canvas = RecordingCanvas::new();
            session.run(&mut canvas, &theme, 1.0, &Input::default(), bounds, |ui| {
                view.view(ui, &data);
            });
            let open = Msg::OpenLink(USAGE_URL.into());
            session.frame().hits.iter().filter(|h| h.action.as_ref() == Some(&open)).count()
        };
        assert_eq!(links("gemini", &messages[..1]), 0);
        assert_eq!(links("chatgpt", &messages[..1]), 1);
        assert_eq!(links("chatgpt", &messages), 2);
    }

    #[test]
    fn streaming_grows_only_the_last_message() {
        let mut messages = many(4);
        let mut view = ChatView::default();
        let mut canvas = RecordingCanvas::new();
        let theme = Theme::dark();
        view.prepare(&data(&messages, true), (WIDTH, HEIGHT), &theme, &mut canvas);
        let before: Vec<f32> = (0..4).map(|i| view.feed.height(i)).collect();
        messages[3].content.push_str("\n\n- one\n- two\n- three");
        view.prepare(&data(&messages, true), (WIDTH, HEIGHT), &theme, &mut canvas);
        assert!(view.feed.height(3) > before[3]);
        assert!((0..3).all(|i| view.feed.height(i) == before[i]));
        let Some(Item { body: Body::Markdown(md), .. }) = view.cache.get("3") else { panic!("not cached") };
        assert!(md.last_reparse_offset() == 0 && md.source() == messages[3].content);
        assert!(view.feed.following());
    }

    /// The action under the middle of the widget that sends `wanted`, after one paint.
    fn reachable(view: &mut ChatView, data: &ChatData<'_>, wanted: &Msg) -> bool {
        let theme = Theme::dark();
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        session.run(&mut canvas, &theme, 1.0, &Input::default(), Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
            view.view(ui, data);
        });
        let hits = &session.frame().hits;
        hits.iter().filter(|h| h.action.as_ref() == Some(wanted)).any(|h| {
            let at = h.rect.center();
            let top = hits.iter().rev().find(|h| h.rect.contains(at) && h.clip.is_none_or(|c| c.contains(at)));
            top.and_then(|h| h.action.as_ref()) == Some(wanted)
        })
    }

    #[test]
    fn the_bar_the_cards_and_the_popups_take_clicks() {
        let empty = data(&[], false);
        let mut view = ChatView::default();
        for msg in [Msg::NewChat, Msg::ToggleHistory, Msg::Attach, Msg::Capture, Msg::ToggleQuick, Msg::Voice] {
            assert!(reachable(&mut view, &empty, &msg), "{msg:?}");
        }
        assert!(reachable(&mut view, &empty, &Msg::OpenWidget("timer")));
        assert!(!reachable(&mut view, &empty, &Msg::ToggleSide(true)));
        assert!(!reachable(&mut view, &empty, &Msg::ToggleSide(false)));
        let messages = many(2);
        let chat = data(&messages, false);
        let mut chat_view = ChatView::default();
        chat_view.prepare(&chat, (WIDTH, HEIGHT), &Theme::dark(), &mut RecordingCanvas::new());
        assert!(reachable(&mut chat_view, &chat, &Msg::ToggleSide(true)));
        assert!(reachable(&mut chat_view, &chat, &Msg::ToggleSide(false)));
        view.history_open = true;
        assert!(reachable(&mut view, &empty, &Msg::HistoryTab(true)));
        view.history_open = false;
        view.editor = EditorState::from_text("2+2");
        let rows = echo_core::spotlight::search("2+2", &[], &[], "en");
        view.suggestions = echo_core::chat::suggest::sections("2+2", rows);
        assert!(view.suggesting());
        assert!(reachable(&mut view, &empty, &Msg::Suggest(0)));
        view.dismissed = "2+2".into();
        assert!(!reachable(&mut view, &empty, &Msg::Suggest(0)));
    }

    #[test]
    fn suggested_apps_and_files_show_their_icons() {
        use crate::shell::{row_icons, spotlight_worker};
        let query = spotlight_worker::sample_query();
        let mut view = ChatView { editor: EditorState::from_text(query), ..Default::default() };
        view.suggestions = echo_core::chat::suggest::sections(query, spotlight_worker::sample(query));
        let pictures = |view: &mut ChatView| {
            let mut canvas = RecordingCanvas::new();
            let bounds = Rect::new(0.0, 0.0, 980.0, 820.0);
            Session::<Msg>::new().run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), bounds, |ui| {
                view.view(ui, &data(&[], false));
            });
            let shown = |id: &echo_ui::ImageId| view.row_icons.images.contains_key(id);
            canvas.ops.iter().filter(|op| matches!(op, echo_ui::DrawOp::Image { id, .. } if shown(id))).count()
        };
        assert_eq!(pictures(&mut view), 0);
        let wanted = row_icons::wanted(&view.suggestions.rows);
        let icon = echo_platform::icons::IconBitmap { width: 1, height: 1, bgra: vec![255; 4] };
        let icon = std::sync::Arc::new(icon);
        let found = wanted.iter().map(|w| (w.clone(), icon.clone())).collect();
        view.row_icons.add(found, &view.suggestions.rows);
        // Two apps, a folder and a file.
        assert_eq!((wanted.len(), pictures(&mut view)), (4, 4));
    }

    /// The bar at `w`: the field, the chip if drawn, the first button and the texts with their clips.
    fn bar_at(view: &mut ChatView, data: &ChatData<'_>, w: f32) -> (Rect, Option<Rect>, Rect) {
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        session.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), Rect::new(0.0, 0.0, w, 420.0), |ui| {
            view.view(ui, data);
        });
        let hits = &session.frame().hits;
        let of = |m: &Msg| hits.iter().find(|h| h.action.as_ref() == Some(m)).map(|h| h.rect);
        let field = hits.iter().find(|h| h.role == echo_ui::Role::Edit).expect("field").rect;
        (field, of(&Msg::ToggleModels), of(&Msg::NewChat).expect("buttons"))
    }

    #[test]
    fn a_narrow_bar_keeps_the_field_the_chip_and_the_buttons_apart() {
        let long = "gemini-3.5-flash-lite-preview-with-a-very-long-name";
        for model in [long, "m"] {
            let data = ChatData { model: model.into(), ..data(&[], false) };
            for typed in ["", "typed words that need more room than there is"] {
                let mut view = ChatView { editor: EditorState::from_text(typed), ..Default::default() };
                let mut last = f32::MAX;
                for w in (480..=1000).rev().step_by(4) {
                    let (field, chip, button) = bar_at(&mut view, &data, w as f32);
                    let end = chip.map_or(button.x, |c| c.x);
                    assert!(field.right() <= end, "{model} at {w}: field {field:?}, then {end}");
                    assert!(field.w >= 120.0, "{model} at {w}: {field:?}");
                    let chip_w = chip.map_or(0.0, |c| c.w);
                    assert!(chip.is_none_or(|c| c.right() < button.x));
                    assert!(chip_w <= last, "{model} at {w}: the chip grew");
                    last = chip_w;
                }
                if model == long {
                    assert_eq!(last, 0.0, "hidden at the window's smallest width");
                }
            }
        }
    }

    #[test]
    fn very_narrow_windows_keep_the_existing_toolbar_below_the_field() {
        for w in [320.0, 400.0, 450.0] {
            let (field, chip, button) = bar_at(&mut ChatView::default(), &data(&[], false), w);
            assert!(chip.is_none());
            assert!(field.bottom() <= button.y && field.right() <= w - 12.0);
            assert!(button.x >= 12.0 && button.right() <= w - 12.0);
        }
    }

    #[test]
    fn a_hidden_chip_takes_no_clicks_and_still_holds_the_menu() {
        let data = data(&[], false);
        let data = ChatData { model: "gemini-3.5-flash-lite".into(), ..data };
        let mut view = ChatView::default();
        let (_, chip, button) = bar_at(&mut view, &data, 480.0);
        assert_eq!(chip, None);
        assert!(!view.chip.contains(view.chip.center()), "a right click must not find it");
        assert!(view.chip.right() < button.x && view.chip.right() > 100.0 && view.chip.y > 0.0, "{:?}", view.chip);
        // Shrunk with the menu open: it stays inside the window, under the bar.
        view.models_open = true;
        view.models.list = Some(Ok(vec!["other".into()]));
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        session.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), Rect::new(0.0, 0.0, 480.0, 420.0), |ui| {
            view.view(ui, &data);
        });
        let pick = Msg::PickModel("other".into());
        let row = session.frame().hits.iter().find(|h| h.action.as_ref() == Some(&pick)).expect("a model").rect;
        assert!(row.x >= 8.0 && row.right() <= 472.0 && row.y > 40.0, "{row:?}");
    }

    #[test]
    fn drawers_history_and_close_take_clicks() {
        let headers = sample::headers();
        let messages = Vec::new();
        let data = data(&messages, false);
        let data = ChatData { headers: &headers, ..data };
        let mut view = ChatView::default();
        let tab = |id| drawer::PanelTab::from_id(id).expect("known");
        view.side = Some(tab("calculator"));
        view.side_left = true;
        assert!(reachable(&mut view, &data, &Msg::Panel(PanelMsg::Tab(tab("sudoku")))));
        assert!(reachable(&mut view, &data, &Msg::ToggleSide(true)));
        view.side = None;
        view.history_open = true;
        assert!(reachable(&mut view, &data, &Msg::HistoryTab(true)));
        assert!(reachable(&mut view, &data, &Msg::Export));
        assert!(reachable(&mut view, &data, &Msg::Favorite(headers[0].id.clone(), !headers[0].favorite)));
    }

    #[test]
    fn attachment_chips_and_quick_actions_are_clickable_and_show_thumbnail() {
        use echo_core::chat::attach::{ATTACHMENTS_PLACEHOLDER, QUICK_ACTIONS};
        let files = vec![
            FileAttachment {
                name: "screen-1.png".into(),
                path: "C:\\captures\\screen-1.png".into(),
                size: 248_576,
                mime_type: "image/png".into(),
            },
            FileAttachment {
                name: "notes.txt".into(),
                path: "C:\\docs\\notes.txt".into(),
                size: 12_840,
                mime_type: "text/plain".into(),
            },
        ];
        let empty = data(&[], false);
        let with_files = ChatData { attachments: &files, ..data(&[], false) };
        let mut view = ChatView::default();
        view.thumbnails.insert(files[0].path.clone(), ImageId(42));
        let theme = Theme::dark();
        let mut canvas = RecordingCanvas::new();
        let bare = view.areas(&empty, (WIDTH, HEIGHT), &theme, &mut canvas);
        let expanded = view.areas(&with_files, (WIDTH, HEIGHT), &theme, &mut canvas);
        assert!(expanded.bar.h > bare.bar.h + 60.0);

        for i in 0..files.len() {
            assert!(reachable(&mut view, &with_files, &Msg::RemoveAttachment(i)), "remove {i}");
        }
        for act in QUICK_ACTIONS {
            assert!(reachable(&mut view, &with_files, &Msg::Prompt(act.prompt_key.to_owned())), "{}", act.id);
        }

        let mut session = Session::<Msg>::new();
        let mut ops_canvas = RecordingCanvas::new();
        session.run(&mut ops_canvas, &theme, 1.0, &Input::default(), Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
            view.view(ui, &with_files);
        });
        assert!(ops_canvas.ops.iter().any(|op| matches!(op, echo_ui::DrawOp::Image { id, .. } if *id == ImageId(42))));
        assert!(ops_canvas
            .ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == ATTACHMENTS_PLACEHOLDER)));
        assert!(ops_canvas.ops.iter().any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == "12.5 KB")));
    }

    #[test]
    fn the_wheel_scrolls_the_open_settings_and_leaves_the_feed_alone() {
        use crate::shell::{dialogs, host::wheel_notches};
        let messages = many(40);
        let mut view = ChatView { settings: Some(Box::new(dialogs::sample_settings_page())), ..Default::default() };
        let theme = Theme::dark();
        let mut session = Session::<Msg>::new();
        let mut frame = |view: &mut ChatView, input: Input| {
            let mut canvas = RecordingCanvas::new();
            session.run(&mut canvas, &theme, 1.0, &input, Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
                view.view(ui, &data(&messages, false));
            });
            canvas.ops
        };
        let before = frame(&mut view, Input::default());
        // One notch towards the user: HIWORD(wParam) = -120.
        let notches = wheel_notches(usize::from(-120i16 as u16) << 16);
        assert_eq!(notches, 1.0);
        let at = Point::new(WIDTH * 0.7, HEIGHT * 0.6);
        assert!(!view.wheel(at, notches, (WIDTH, HEIGHT)), "the hidden feed must not take the wheel");
        assert!(!view.feed.is_moving());
        let after = frame(&mut view, Input::at(at).with_wheel(0.0, notches));
        assert!(before != after, "the settings did not move");
    }

    #[test]
    fn wheel_scrolls_open_rate_select_popup_and_leaves_hub_still_inside_and_outside_popup() {
        use crate::shell::host::wheel_notches;
        use echo_ui::{Key, KeyPress};
        let mut view = ChatView::default();
        view.hub.editing = true;
        view.hub.rates_choosing = true;
        let empty = data(&[], false);
        let bounds = Rect::new(0.0, 0.0, 480.0, 500.0);
        let theme = Theme::dark();
        let mut session = Session::<Msg>::new();
        let frame = |session: &mut Session<Msg>, view: &mut ChatView, input: Input| {
            let mut canvas = RecordingCanvas::new();
            session.run(&mut canvas, &theme, 1.0, &input, bounds, |ui| {
                view.view(ui, &empty);
            });
            canvas.ops
        };
        frame(&mut session, &mut view, Input::default());
        assert!(view.hub.max_scroll > 0.0);

        let from_hit = session
            .frame()
            .hits
            .iter()
            .find(|h| h.name == format!("{}: {}", tr("Main pair"), tr("From")))
            .unwrap()
            .clone();
        session.focus(from_hit.id);
        frame(&mut session, &mut view, Input::default().with_key(KeyPress::plain(Key::Enter)));
        assert!(view.hub.rate_select[0].open);

        let list_rect = session.frame().hits.iter().find(|h| h.role == echo_ui::Role::List && h.scroll).unwrap().rect;
        let inside_popup = list_rect.center();
        let outside_popup = Point::new(bounds.right() - 20.0, bounds.bottom() - 70.0);
        assert!(view.hub.viewport.contains(outside_popup));
        assert!(!list_rect.contains(outside_popup));

        let notches = wheel_notches(usize::from(-120i16 as u16) << 16);
        assert_eq!(notches, 1.0);

        assert!(!view.wheel(outside_popup, notches, (bounds.w, bounds.h)));
        assert_eq!(view.hub.offset, 0.0);
        assert!(!view.wheel(inside_popup, notches, (bounds.w, bounds.h)));
        assert_eq!(view.hub.offset, 0.0);

        let before = frame(&mut session, &mut view, Input::at(inside_popup).at_time(0));
        frame(&mut session, &mut view, Input::at(inside_popup).with_wheel(0.0, notches).at_time(100));
        let after = frame(&mut session, &mut view, Input::at(inside_popup).at_time(250));
        assert_ne!(before, after);
        assert_eq!(view.hub.offset, 0.0);
    }
}
