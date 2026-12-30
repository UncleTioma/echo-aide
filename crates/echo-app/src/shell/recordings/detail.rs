//! The selected recording as a card: header, player, tabs, text and actions.

use echo_core::{
    i18n::tr,
    recordings::{self as core, Rec, RecStatus, Source, SummaryKind},
};
use echo_ui::{Color, Event, Key, Point, Rect, Role, Spec, TextAlign, Ui};
use echo_voice::dictaphone::{ChannelMute, PlayerStatus};

use super::edit::{paint_inline_field, EditOutcome, EditTarget};
use super::frame::{icon_button, speaker_color, state_of};
use super::icons::{self, Icon};
use super::{Confirm, Do, Menu, RecordingsPage, Tab};
use crate::shell::lucide::{self, Icon as Lucide};
use crate::shell::settings_look::{
    aligned, hex, icon, mono_of, put, ring, status_chip, style, style_of, wrap_lines, Look, Mark, Tone,
};

/// Widest the card gets, so lines stay readable on a wide window.
const MAX_W: f32 = 820.0;
const PAD: f32 = 14.0;
/// The line under the header wraps up to this many times.
const NOTE_LINES: usize = 4;
/// The anonymize switch on a line of its own.
const SWITCH_H: f32 = 28.0;

impl RecordingsPage {
    /// Returns true when an inline edit ended.
    pub(super) fn detail<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        area: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) -> bool {
        let margin = if area.w < 460.0 { 6.0 } else { 12.0 };
        let w = (area.w - 2.0 * margin).min(MAX_W);
        let card = Rect::new(area.x + (area.w - w) / 2.0, area.y + margin, w, (area.h - 2.0 * margin).max(0.0));
        ui.fill(card, 14.0, k.card);
        ui.stroke(card, 14.0, 1.0, k.card_line);
        let pad = if w < 460.0 { 10.0 } else { PAD };
        let inner = card.inflate(-pad);
        // A low window gives up the margins between the rows.
        let tight = card.h < 300.0;
        let gap = if tight { 6.0 } else { 12.0 };
        let mut outcome = None;
        let mut y = inner.y;
        ui.clip(card, 14.0, |ui| {
            outcome = self.card_header(ui, k, rec, Rect::new(inner.x, y, inner.w, 40.0), noop, actions);
        });
        y += 40.0;
        let asking = matches!(self.confirm, Some(Confirm::Send(_)));
        if let Some((text, color, alert)) = self.note_line(k, rec) {
            y += 4.0;
            let shift = if alert {
                icons::draw(ui, Icon::Alert, Point::new(inner.x + 7.0, y + 8.0), 12.0, color);
                20.0
            } else {
                0.0
            };
            let mut lines = wrap_lines(ui, &text, inner.w - shift, &style_of(12.0));
            let most = if tight && !asking { 1 } else { NOTE_LINES };
            if lines.len() > most {
                let rest = lines.split_off(most - 1).join(" ");
                lines.push(rest);
            }
            for line in &lines {
                put(ui, line, Rect::new(inner.x + shift, y, inner.w - shift, 16.0), style_of(12.0), color);
                y += 16.0;
            }
        }
        y += gap;

        // A recording in progress has its state in the header and no player yet.
        if rec.status == RecStatus::Transcribing {
            let track = Rect::new(inner.x, y, inner.w, 6.0);
            ui.fill(track, 3.0, k.tint(0.1));
            ui.fill(Rect::new(track.x, track.y, track.w * rec.percent.min(100) as f32 / 100.0, 6.0), 3.0, k.accent);
            y += 6.0 + gap;
        } else if tight && asking {
            // A low card has room for the question or for the player, and the question goes with the next press.
        } else if rec.has_audio && !rec.busy {
            y += self.player(ui, k, rec, Rect::new(inner.x, y, inner.w, 36.0), tight, noop, actions) + gap;
        } else if !rec.has_audio {
            let text = tr("Audio deleted. The transcript stays.");
            put(ui, text, Rect::new(inner.x, y, inner.w, 16.0), style_of(12.0), k.ink4);
            y += 16.0 + gap;
        }

        // Nothing to read and nothing to summarize: say what happened instead.
        if self.turns.is_empty() && self.summary.is_none() && self.spec.is_none() && !rec.busy {
            let rest = Rect::new(inner.x, y, inner.w, (inner.bottom() - y).max(0.0));
            self.problem(ui, k, rec, rest, noop, actions);
        } else {
            let row_h = if tight { 32.0 } else { 36.0 };
            let own_line = !Self::switch_fits(ui, inner.w);
            let row_h = row_h + if own_line { SWITCH_H + 6.0 } else { 0.0 };
            let bottom = Rect::new(inner.x, inner.bottom() - row_h, inner.w, row_h);
            self.tabs(ui, k, Rect::new(inner.x, y, inner.w, 30.0), noop, actions);
            y += 30.0 + 6.0;
            ui.fill(Rect::new(card.x, y, card.w, 1.0), 0.0, k.card_line);
            y += 1.0;
            let view = Rect::new(inner.x, y, inner.w, (bottom.y - 9.0 - y).max(0.0));
            ui.fill(Rect::new(card.x, view.bottom(), card.w, 1.0), 0.0, k.card_line);
            outcome = self.text_area(ui, k, rec, view, noop, actions).or(outcome);
            let mut row = bottom;
            if own_line {
                let w = Self::switch_width(ui).min(row.w);
                self.anonymize_switch(ui, k, Rect::new(row.x, row.y, w, SWITCH_H), noop, actions);
                row = Rect::new(row.x, row.y + SWITCH_H + 6.0, row.w, row.h - SWITCH_H - 6.0);
            }
            self.action_row(ui, k, rec, row, !own_line, noop, actions);
        }
        let ended = outcome.is_some();
        if let Some(outcome) = outcome {
            self.finish_edit(outcome);
        }
        ended
    }

    fn card_header<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        row: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) -> Option<EditOutcome> {
        let sky = speaker_color(k, "mic");
        let tile = if row.w < 340.0 { 0.0 } else { 40.0 };
        if tile > 0.0 {
            ui.fill(Rect::new(row.x, row.y, tile, tile), 12.0, sky.with_alpha(0.14));
            icon(ui, Mark::Record, Point::new(row.x + 20.0, row.y + 20.0), 20.0, sky);
        }
        let x = row.x + if tile > 0.0 { tile + 12.0 } else { 0.0 };
        let more = Rect::new(row.right() - 28.0, row.y + 6.0, 28.0, 28.0);
        if icon_button(ui, k, more, Icon::Dots, tr("More actions"), self.menu == Some(Menu::More), noop) {
            actions.push(Do::Menu(Some(Menu::More)));
        }
        if self.menu == Some(Menu::More) {
            self.anchor = more;
        }
        let mut right = more.x - 8.0;
        let chip = state_of(k, rec).map(|(text, _)| {
            let tone = match rec.status {
                RecStatus::Recording | RecStatus::Failed => Tone::Bad,
                RecStatus::Done => Tone::Neutral,
                _ => Tone::Warn,
            };
            (text, tone)
        });
        let (text, tone) = chip.unwrap_or_else(|| (tr("Done").to_string(), Tone::Ok));
        // The title comes first; a narrow card has the state in the line below.
        let chipped = right - x > 300.0;
        if chipped {
            right -= status_chip(ui, k, right, row.y + 20.0, tone, &text) + 8.0;
        }
        let room = (right - x).max(40.0);
        let title = RecordingsPage::title_of(rec);
        let st = style(15.0, 600);
        let mut outcome = None;
        if let Some(edit) = self.editing.as_mut().filter(|e| e.rec_id == rec.id && e.target == EditTarget::Title) {
            outcome = paint_inline_field(ui, Rect::new(x - 4.0, row.y - 2.0, room, 26.0), tr("Title"), edit);
        } else {
            let tw = (ui.measure(title, &st).x.ceil() + 2.0).min(room - 22.0);
            let rect = Rect::new(x, row.y, tw + 22.0, 22.0);
            let id = ui.make_id("rename-title");
            let mut spec = Spec::clickable(Role::Button, tr("Rename recording"), noop.clone());
            spec.value = Some(title.to_string());
            let r = ui.widget(id, rect, spec);
            put(ui, title, Rect::new(x, row.y + 1.0, tw, 20.0), st, k.ink1);
            if r.hovered || r.focus_visible {
                icons::draw(ui, Icon::Pencil, Point::new(x + tw + 12.0, row.y + 11.0), 12.0, k.ink4);
            }
            ring(ui, &r, 6.0);
            if r.clicked {
                actions.push(Do::EditTitle);
            }
        }
        let mut info = format!("{} · {}", rec.date, core::duration_text(rec.duration_ms));
        if let Some((state, _)) = state_of(k, rec).filter(|_| !chipped) {
            info = format!("{info} · {state}");
        }
        put(ui, &info, Rect::new(x, row.y + 23.0, (more.x - 8.0 - x).max(0.0), 16.0), style_of(12.0), k.ink4);
        outcome
    }

    /// The one line under the header, its colour and whether it warns.
    fn note_line(&self, k: &Look, rec: &Rec) -> Option<(String, Color, bool)> {
        if !self.message.is_empty() {
            let color = if self.bad { k.danger } else { k.ink4 };
            return Some((self.message.clone(), color, self.bad));
        }
        let live = matches!(rec.status, RecStatus::Recording | RecStatus::Paused);
        let text = if !rec.error.is_empty() {
            return Some((rec.error.clone(), k.danger, true));
        } else if rec.live_lagging && live {
            tr("Live draft is lagging — full transcript will be ready after stopping").into()
        } else if !rec.notes.is_empty() {
            rec.notes.join(" · ")
        } else if rec.mic_quiet {
            tr("Microphone sounded quiet during recording").into()
        } else {
            return None;
        };
        Some((text, k.warn, true))
    }

    /// Returns the height used: a narrow card takes a second line, a low one drops the time instead.
    #[allow(clippy::too_many_arguments)]
    fn player<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        row: Rect,
        tight: bool,
        noop: &A,
        actions: &mut Vec<Do>,
    ) -> f32 {
        let player = self.backend.player();
        let playing = player.status == PlayerStatus::Playing;
        let play = Rect::new(row.x, row.y, 36.0, 36.0);
        let name = tr(if playing { "Pause" } else { "Play" });
        let id = ui.make_id("play");
        let r = ui.widget(id, play, Spec::clickable(Role::Button, name, noop.clone()));
        ui.fill(play, 18.0, if r.hovered { k.ink1 } else { k.ink2 });
        icons::draw(ui, if playing { Icon::Pause } else { Icon::Play }, play.center(), 14.0, k.panel);
        ring(ui, &r, 18.0);
        if r.clicked {
            actions.push(Do::Play);
        }

        let total_ms = player.duration_ms.max(rec.duration_ms.max(0) as u64);
        let time =
            format!("{} / {}", core::duration_text(player.position_ms as i64), core::duration_text(total_ms as i64));
        // With the gap before it.
        let mut time_w = ui.measure(&time, &mono_of(11.5)).x.ceil() + 14.0;
        // Left channel is the microphone, right is the PC.
        let mute = player.mute;
        let channels = [
            (tr("Me"), "mic", Icon::Mic, mute.left_mic, ChannelMute { left_mic: !mute.left_mic, ..mute }),
            (
                tr("PC"),
                "system",
                Icon::Monitor,
                mute.right_other,
                ChannelMute { right_other: !mute.right_other, ..mute },
            ),
        ];
        let widths: Vec<f32> = channels.iter().map(|c| ui.measure(c.0, &style(12.0, 500)).x.ceil() + 36.0).collect();
        let toggles = widths.iter().sum::<f32>() + 6.0;
        let mut one_line = row.w - 48.0 - time_w - toggles - 12.0 >= 90.0;
        let timed = one_line || !tight;
        if !timed {
            (one_line, time_w) = (true, 0.0);
        }
        let track_right = if one_line { row.right() - toggles - time_w - 12.0 } else { row.right() };
        let track = Rect::new(row.x + 48.0, row.y + 6.0, (track_right - row.x - 48.0).max(20.0), 24.0);
        self.seek_bar(ui, k, track, player.position_ms, total_ms, noop, actions);

        let (time_x, line_y, used) =
            if one_line { (track.right() + 12.0, row.y + 4.0, 36.0) } else { (row.x, row.y + 42.0, 70.0) };
        if timed {
            put(ui, &time, Rect::new(time_x, line_y + 6.0, time_w - 12.0, 16.0), mono_of(11.5), k.ink4);
        }
        let mut x = row.right() - toggles;
        for ((label, channel, mark, muted, next), w) in channels.into_iter().zip(widths) {
            let chip = Rect::new(x, line_y, w, 28.0);
            x += w + 6.0;
            let id = ui.make_id(channel);
            let mut spec = Spec::clickable(Role::Switch, label, noop.clone());
            spec.checked = Some(!muted);
            spec.tooltip = Some(tr(if muted { "Muted. Press to hear it." } else { "Press to mute." }).to_string());
            let r = ui.widget(id, chip, spec);
            let color = speaker_color(k, channel);
            if !muted {
                ui.fill(chip, 14.0, color.with_alpha(if r.hovered { 0.22 } else { 0.13 }));
                ui.stroke(chip, 14.0, 1.0, color.with_alpha(0.45));
            } else {
                if r.hovered {
                    ui.fill(chip, 14.0, k.surface2);
                }
                ui.stroke(chip, 14.0, 1.0, k.line2);
            }
            let ink = if muted { k.ink5 } else { color };
            let at = Point::new(chip.x + 16.0, chip.center().y);
            icons::draw(ui, mark, at, 13.0, ink);
            if muted {
                ui.line(Point::new(at.x - 7.0, at.y - 7.0), Point::new(at.x + 7.0, at.y + 7.0), 1.5, ink);
            }
            let text = Rect::new(chip.x + 27.0, chip.y + 6.0, w - 30.0, 16.0);
            put(ui, label, text, style(12.0, 500), if muted { k.ink5 } else { k.ink1 });
            ring(ui, &r, 14.0);
            if r.clicked {
                actions.push(Do::Mute(next));
            }
        }
        used
    }

    #[allow(clippy::too_many_arguments)]
    fn seek_bar<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rect: Rect,
        position: u64,
        total: u64,
        noop: &A,
        actions: &mut Vec<Do>,
    ) {
        let id = ui.make_id("position");
        let total = total.max(1);
        let at = |x: f32| (((x - rect.x) / rect.w).clamp(0.0, 1.0) as f64 * total as f64) as u64;
        let mut to = None;
        for e in ui.events() {
            match e {
                Event::Key { id: Some(t), key } if *t == id => match key.key {
                    Key::Left => to = Some(position.saturating_sub(5000)),
                    Key::Right => to = Some((position + 5000).min(total)),
                    Key::Home => to = Some(0),
                    _ => {}
                },
                Event::Click { id: c, pos, keyboard: false, .. } if *c == id => to = Some(at(pos.x)),
                Event::DragMove { id: d, pos, .. } | Event::DragEnd { id: d, pos } if *d == id => to = Some(at(pos.x)),
                _ => {}
            }
        }
        let mut spec = Spec::clickable(Role::Slider, tr("Position"), noop.clone());
        spec.draggable = true;
        spec.range = Some((0.0, total as f32, position as f32));
        let r = ui.widget(id, rect, spec);
        let bar = Rect::new(rect.x, rect.center().y - 3.0, rect.w, 6.0);
        ui.fill(bar, 3.0, k.tint(0.12));
        let done = bar.w * (to.unwrap_or(position).min(total) as f32 / total as f32);
        ui.fill(Rect::new(bar.x, bar.y, done, bar.h), 3.0, k.ink2);
        if r.hovered || r.focused {
            ui.fill(Rect::new(bar.x + done - 6.0, bar.center().y - 6.0, 12.0, 12.0), 6.0, k.ink1);
        }
        ring(ui, &r, 6.0);
        if let Some(ms) = to {
            actions.push(Do::Seek(ms));
        }
    }

    fn tabs<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, row: Rect, noop: &A, actions: &mut Vec<Do>) {
        let tabs: Vec<(&str, Tab)> = [
            (tr("Transcript"), Tab::Transcript),
            (tr("Summary"), Tab::Answer(SummaryKind::Summary)),
            (tr("Specification"), Tab::Answer(SummaryKind::Spec)),
        ]
        .into_iter()
        .filter(|(_, tab)| !matches!(tab, Tab::Answer(kind) if self.answer_of(*kind).is_none()))
        .collect();
        let st = style(12.0, 600);
        let mut widths: Vec<f32> = tabs.iter().map(|t| ui.measure(t.0, &st).x.ceil() + 24.0).collect();
        let room = row.w - 34.0 - 8.0;
        let total: f32 = widths.iter().sum();
        if total > room {
            widths.iter_mut().for_each(|w| *w *= room / total);
        }
        let strip = Rect::new(row.x, row.y, widths.iter().sum::<f32>() + 8.0, row.h);
        ui.fill(strip, 10.0, k.tint(0.05));
        let mut x = strip.x + 4.0;
        ui.push_id("tabs");
        for ((name, tab), w) in tabs.into_iter().zip(widths) {
            let r = Rect::new(x, row.y + 3.0, w, row.h - 6.0);
            x += w;
            let active = tab == self.tab;
            let id = ui.make_id(name);
            let mut spec = Spec::clickable(Role::Tab, name, noop.clone());
            spec.selected = active;
            let hit = ui.widget(id, r, spec);
            if active || hit.hovered {
                ui.fill(r, 8.0, k.tint(if active { 0.12 } else { 0.06 }));
            }
            aligned(ui, name, r, st, if active { k.ink1 } else { k.ink4 }, TextAlign::Center);
            ring(ui, &hit, 8.0);
            if hit.clicked {
                actions.push(Do::Show(tab));
            }
        }
        ui.pop_id();
        let copy = Rect::new(row.right() - 30.0, row.y, 30.0, 30.0);
        let nothing = match self.tab {
            Tab::Transcript => self.transcript.is_empty(),
            Tab::Answer(_) => false,
        };
        ui.disabled(nothing, |ui| {
            if icon_button(ui, k, copy, Icon::Copy, tr("Copy text"), false, noop) {
                actions.push(Do::Copy);
            }
        });
    }

    fn text_area<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        view: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) -> Option<EditOutcome> {
        let mut view = view;
        let chrome = core::draft_chrome(rec.status, !self.transcript.is_empty());
        if let Some((head, foot)) = chrome.filter(|_| self.tab == Tab::Transcript) {
            let foot = wrap_lines(ui, foot, view.w, &style_of(11.5));
            // A very low window keeps the room for the text.
            let foot_h = if view.h > 90.0 { foot.len() as f32 * 15.0 + 4.0 } else { 0.0 };
            put(ui, head, Rect::new(view.x, view.y + 6.0, view.w, 16.0), style(12.0, 600), k.ink1);
            if foot_h > 0.0 {
                for (i, line) in foot.iter().enumerate() {
                    let y = view.bottom() - foot_h + i as f32 * 15.0;
                    put(ui, line, Rect::new(view.x, y, view.w, 15.0), style_of(11.5), k.ink4);
                }
            }
            view = Rect::new(view.x, view.y + 22.0, view.w, (view.h - 26.0 - foot_h).max(0.0));
        }
        if self.tab == Tab::Transcript && self.turns.is_empty() {
            let note = tr(match rec.status {
                RecStatus::Recording | RecStatus::Paused => "Text will appear as you talk",
                RecStatus::Transcribing => "Transcribing",
                _ => "There is no transcript yet.",
            });
            aligned(
                ui,
                note,
                Rect::new(view.x, view.center().y - 9.0, view.w, 18.0),
                style_of(13.0),
                k.ink4,
                TextAlign::Center,
            );
            return None;
        }
        let answer = match self.tab {
            Tab::Answer(kind) => self.answer_of(kind),
            Tab::Transcript => None,
        };
        if answer.is_some_and(|m| m.source == Source::Anonymized) {
            let name = tr("Anonymized");
            let st = style(11.5, 600);
            let row = Rect::new(view.x, view.y + 6.0, ui.measure(name, &st).x.ceil() + 22.0, 16.0);
            let id = ui.make_id("anonymized");
            let mut spec = Spec::new(Role::Text, name);
            spec.tooltip =
                Some(tr("Names, phones and the like were replaced before the text went to the cloud").into());
            ui.widget(id, row, spec);
            lucide::draw(ui, Lucide::ShieldCheck, Rect::new(row.x, row.y + 1.0, 14.0, 14.0), 14.0, k.ok);
            put(ui, name, Rect::new(row.x + 20.0, row.y, row.w - 20.0, 16.0), st, k.ok);
            view = Rect::new(view.x, view.y + 22.0, view.w, (view.h - 22.0).max(0.0));
        }
        let width = view.w - 12.0;
        let name = tr("Transcript");
        let pad = 10.0;
        let mut outcome = None;
        if self.tab == Tab::Transcript {
            let height = self.turns.layout(ui, width);
            let turns = &self.turns;
            let editing = self.editing.as_mut().filter(|e| e.rec_id == rec.id);
            ui.scroll_view(name, view, &mut self.scroll, height + 2.0 * pad, |ui| {
                let r = ui.alloc(echo_ui::Size::FILL, echo_ui::Size::Fixed(height + 2.0 * pad));
                let area = Rect::new(r.x, r.y + pad, width, height);
                outcome = turns.paint(ui, k, area, view, &rec.speakers, editing, noop, actions);
            });
        } else {
            let theme = ui.theme();
            let height = self.body.layout(width, theme, ui.canvas());
            let body = &self.body;
            ui.scroll_view(name, view, &mut self.scroll, height + 2.0 * pad, |ui| {
                let r = ui.alloc(echo_ui::Size::FILL, echo_ui::Size::Fixed(height + 2.0 * pad));
                body.paint_in_ui(ui, Point::new(r.x, r.y + pad), |_| None);
            });
        }
        outcome
    }

    fn switch_width<A: Clone>(ui: &mut Ui<'_, A>) -> f32 {
        ui.measure(tr("Anonymize"), &style(12.0, 600)).x.ceil() + 2.0 + 76.0
    }

    /// Whether the switch has room beside the buttons with their longest captions.
    fn switch_fits<A: Clone>(ui: &mut Ui<'_, A>, width: f32) -> bool {
        let st = style(12.0, 600);
        let busy = ui.measure(tr("Working…"), &st).x.max(ui.measure(tr("Press again"), &st).x);
        let buttons: f32 = [("Summary", true), ("Create spec", true), ("Export", false)]
            .into_iter()
            .map(|(name, asks)| ui.measure(tr(name), &st).x.max(if asks { busy } else { 0.0 }).ceil() + 46.0 + 8.0)
            .sum();
        buttons + Self::switch_width(ui) <= width
    }

    /// Decides for summaries and specs only; the word, the shield's tick and the knob show the state.
    fn anonymize_switch<A: Clone>(&self, ui: &mut Ui<'_, A>, k: &Look, rect: Rect, noop: &A, actions: &mut Vec<Do>) {
        let useful = core::may_reach_cloud(&self.settings);
        let on = useful && core::anonymize(&self.settings);
        let name = tr("Anonymize");
        ui.disabled(!useful, |ui| {
            let id = ui.make_id("anonymize");
            let mut spec = Spec::clickable(Role::Switch, name, noop.clone());
            spec.checked = Some(on);
            let hint = if useful {
                tr("Names, phones and the like are replaced before the text goes to the cloud")
            } else {
                tr("The model runs locally: the text does not go to the cloud")
            };
            spec.tooltip = Some(hint.to_string());
            let r = ui.widget(id, rect, spec);
            let alpha = if r.enabled { 1.0 } else { 0.45 };
            let hot = r.hovered && r.enabled;
            if on {
                ui.fill(rect, 10.0, k.ok.with_alpha(if hot { 0.2 } else { 0.12 }));
                ui.stroke(rect, 10.0, 1.0, k.ok.with_alpha(0.45));
            } else {
                ui.fill(rect, 10.0, k.tint(if hot { 0.08 } else { 0.0 }));
                ui.stroke(rect, 10.0, 1.0, k.tint(0.14 * alpha));
            }
            let mid = rect.center().y;
            let shield = if on { Lucide::ShieldCheck } else { Lucide::Shield };
            let ink = if on { k.ok } else { k.ink2 }.with_alpha(alpha);
            lucide::draw(ui, shield, Rect::new(rect.x + 10.0, mid - 7.0, 14.0, 14.0), 14.0, ink);
            let track = Rect::new(rect.right() - 38.0, mid - 8.0, 28.0, 16.0);
            let text = Rect::new(rect.x + 30.0, rect.y, track.x - 6.0 - rect.x - 30.0, rect.h);
            aligned(ui, name, text, style(12.0, 600), k.ink1.with_alpha(alpha), TextAlign::Start);
            let groove = if on { k.switch_on } else { k.switch_off };
            ui.fill(track, 8.0, groove.with_alpha(groove.a * alpha));
            let knob = if on { track.right() - 14.0 } else { track.x + 2.0 };
            ui.fill(Rect::new(knob, track.y + 2.0, 12.0, 12.0), 6.0, hex(0xffffff).with_alpha(alpha));
            ring(ui, &r, 10.0);
            if r.clicked {
                actions.push(Do::Anonymize);
            }
        });
    }

    /// Summary and spec on the left, then the switch if it is `beside` them, export on the right.
    #[allow(clippy::too_many_arguments)]
    fn action_row<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        row: Rect,
        beside: bool,
        noop: &A,
        actions: &mut Vec<Do>,
    ) {
        let switch_w = if beside { Self::switch_width(ui) + 8.0 } else { 0.0 };
        let ready = !rec.busy && !self.transcript.is_empty() && self.pending.is_none();
        let caption = |kind: SummaryKind, plain: &'static str| {
            if self.pending.as_ref().is_some_and(|(id, k)| *id == rec.id && *k == kind) {
                tr("Working…")
            } else if self.confirm == Some(Confirm::Send(kind)) {
                tr("Press again")
            } else {
                tr(plain)
            }
        };
        let buttons = [
            (tr("Summary"), caption(SummaryKind::Summary, "Summary"), Style::Primary, ready),
            (tr("Create spec"), caption(SummaryKind::Spec, "Create spec"), Style::Secondary, ready),
            (tr("Export"), tr("Export"), Style::Ghost, !self.transcript.is_empty()),
        ];
        let room = row.w - switch_w;
        let st = style(12.0, 600);
        let text: Vec<f32> = buttons.iter().map(|b| ui.measure(b.1, &st).x.ceil()).collect();
        let sum: f32 = text.iter().sum();
        // Icons go first when the row is short, then the padding.
        let icons_on = sum + 3.0 * 46.0 + 16.0 <= room;
        let extra = if icons_on { 22.0 } else { 0.0 };
        let pad = ((room - 16.0 - sum - 3.0 * extra) / 3.0).clamp(8.0, 26.0);
        let mut widths: Vec<f32> = text.iter().map(|t| t + extra + pad).collect();
        let total: f32 = widths.iter().sum();
        if total > room - 16.0 {
            widths.iter_mut().for_each(|w| *w *= (room - 16.0) / total);
        }
        let x = [row.x, row.x + widths[0] + 8.0, row.right() - widths[2]];
        for (i, (name, caption, look, enabled)) in buttons.into_iter().enumerate() {
            // Tab goes in the order of the picture.
            if beside && i == 2 {
                let at = Rect::new(x[1] + widths[1] + 8.0, row.y, switch_w - 8.0, row.h);
                self.anonymize_switch(ui, k, at, noop, actions);
            }
            let rect = Rect::new(x[i], row.y, widths[i], row.h);
            ui.disabled(!enabled, |ui| {
                let id = ui.make_id(&("action", i));
                let r = ui.widget(id, rect, Spec::clickable(Role::Button, name, noop.clone()));
                let hot = r.hovered && r.enabled;
                let (fill, ink) = match look {
                    Style::Primary => (hex(if hot { 0x3b82f6 } else { 0x2563eb }), hex(0xffffff)),
                    Style::Secondary => (k.tint(if hot { 0.12 } else { 0.05 }), k.ink1),
                    Style::Ghost => (k.tint(if hot { 0.08 } else { 0.0 }), k.ink2),
                };
                let alpha = if r.enabled { 1.0 } else { 0.45 };
                ui.fill(rect, 10.0, fill.with_alpha(fill.a * alpha));
                if matches!(look, Style::Secondary) {
                    ui.stroke(rect, 10.0, 1.0, k.tint(0.14 * alpha));
                }
                let ink = ink.with_alpha(alpha);
                let tw = text[i].min(rect.w - extra - 8.0);
                let left = rect.center().x - (extra + tw) / 2.0;
                if icons_on {
                    let at = Point::new(left + 7.0, rect.center().y);
                    match i {
                        0 => icon(ui, Mark::Sparkles, at, 14.0, ink),
                        1 => icons::draw(ui, Icon::File, at, 14.0, ink),
                        _ => icons::draw(ui, Icon::Export, at, 14.0, ink),
                    }
                }
                aligned(ui, caption, Rect::new(left + extra, rect.y, tw + 2.0, rect.h), st, ink, TextAlign::Start);
                ring(ui, &r, 10.0);
                if r.clicked {
                    actions.push(match i {
                        0 => Do::Ask(SummaryKind::Summary),
                        1 => Do::Ask(SummaryKind::Spec),
                        _ => Do::Export,
                    });
                }
            });
        }
    }

    /// Failed, interrupted or silent: what happened and the way on.
    fn problem<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rec: &Rec,
        area: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) {
        let (title, hint, color) = match rec.status {
            RecStatus::Failed => {
                ("Transcription did not finish", "The audio is kept. Try to transcribe it again.", k.danger)
            }
            RecStatus::Interrupted => ("Recording was interrupted", "Transcribe what was saved.", k.warn),
            _ => ("No speech found", "There is no transcript yet.", k.ink4),
        };
        let w = area.w.min(380.0);
        let x = area.center().x - w / 2.0;
        let hint = wrap_lines(ui, tr(hint), w, &style_of(12.0));
        let button = rec.has_audio;
        let text_h = 20.0 + 4.0 + hint.len() as f32 * 17.0 + if button { 46.0 } else { 0.0 };
        let mark = area.h >= text_h + 56.0;
        let h = text_h + if mark { 56.0 } else { 0.0 };
        let mut y = area.y + ((area.h - h) / 2.0).max(0.0);
        if mark {
            let tile = Rect::new(area.center().x - 22.0, y, 44.0, 44.0);
            ui.fill(tile, 12.0, color.with_alpha(0.14));
            let what = if rec.status == RecStatus::Done { Icon::Mic } else { Icon::Alert };
            icons::draw(ui, what, tile.center(), 22.0, color);
            y += 56.0;
        }
        aligned(ui, tr(title), Rect::new(x, y, w, 20.0), style(14.0, 600), k.ink1, TextAlign::Center);
        y += 24.0;
        for line in &hint {
            aligned(ui, line, Rect::new(x, y, w, 17.0), style_of(12.0), k.ink4, TextAlign::Center);
            y += 17.0;
        }
        if button {
            let name = tr("Transcribe again");
            let bw = ui.measure(name, &style(12.0, 500)).x.ceil() + 52.0;
            let rect = Rect::new(area.center().x - bw / 2.0, y + 12.0, bw, 34.0);
            let id = ui.make_id("retranscribe-problem");
            let r = ui.widget(id, rect, Spec::clickable(Role::Button, name, noop.clone()));
            ui.fill(rect, 10.0, hex(if r.hovered { 0x3b82f6 } else { 0x2563eb }));
            icons::draw(ui, Icon::Refresh, Point::new(rect.x + 20.0, rect.center().y), 13.0, hex(0xffffff));
            let label = Rect::new(rect.x + 34.0, rect.y, bw - 38.0, rect.h);
            put(ui, name, Rect::new(label.x, label.y + 9.0, label.w, 16.0), style(12.0, 500), hex(0xffffff));
            ring(ui, &r, 10.0);
            if r.clicked {
                actions.push(Do::Retranscribe);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Style {
    Primary,
    Secondary,
    Ghost,
}
