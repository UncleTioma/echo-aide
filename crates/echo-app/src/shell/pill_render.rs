//! `--render pill` (field with suggestions) and `--render pill-answer`, from the live views.

use std::path::Path;

use echo_core::{
    i18n::{language, tr, Language},
    pill_input::{
        answer::Answer,
        layout::{FIELD_H, GAP, WIDTH},
        PillInput, Sources,
    },
    projects::UserAlias,
    slash::{self, CatalogExtras, WorkflowItem},
    voice::{Phase, View},
};
use echo_gfx::{Color, Painter};
use echo_ui::{Input, Markdown, Rect, Session, Theme, Ui};

use super::{
    canvas::PainterCanvas,
    pill_view::{self, Msg},
};

const MARGIN: f32 = 12.0;

fn color(c: echo_ui::Color, alpha: f32) -> Color {
    Color::rgba(c.r, c.g, c.b, alpha)
}

fn view(
    p: &Painter<'_>,
    theme: &Theme,
    scale: f32,
    size: (f32, f32),
    f: impl FnOnce(&mut Ui<'_, Msg>),
) -> echo_gfx::windows::core::Result<()> {
    let mut canvas = PainterCanvas::new(p);
    Session::<Msg>::new().paint(
        &mut canvas,
        theme,
        scale,
        &Input::default(),
        &[],
        Rect::new(0.0, 0.0, size.0, size.1),
        f,
    );
    canvas.error.map_or(Ok(()), Err)
}

fn card(p: &Painter<'_>, theme: &Theme, w: f32, h: f32, radius: f32) -> echo_gfx::windows::core::Result<()> {
    let r = echo_gfx::Rect::new(0.5, 0.5, w - 1.0, h - 1.0);
    p.fill_rounded_rect(r, radius, color(theme.popup_solid, 1.0))?;
    p.stroke_rounded_rect(r, radius, 1.0, color(theme.line, theme.line.a))
}

/// Draws one glass into its own picture, as the window does with its two surfaces.
fn glass(
    theme: &Theme,
    scale: f32,
    h: f32,
    radius: f32,
    f: impl FnOnce(&mut Ui<'_, Msg>),
) -> Result<echo_gfx::Image, String> {
    let raster = echo_gfx::render_raster(WIDTH, h, scale, None, |p| {
        card(p, theme, WIDTH, h, radius)?;
        view(p, theme, scale, (WIDTH, h), f)
    })
    .map_err(|e| e.to_string())?;
    Ok(echo_gfx::Image::from_pbgra(raster.w, raster.h, raster.pbgra))
}

/// `--render pill-voice`: the field in every voice state, listening on top.
pub fn voice(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let uk = language() == Language::Uk;
    let asked = if uk { "Котра година в Токіо?" } else { "What time is it in Tokyo?" };
    let failed = tr("Voice mode unavailable (models not installed)");
    let states = [
        (Phase::Listening, 0.65, ""),
        (Phase::Transcribing, 0.0, ""),
        (Phase::Thinking, 0.0, asked),
        (Phase::Speaking, 0.0, asked),
        (Phase::Failed, 0.0, failed),
    ];
    let mut fields = Vec::new();
    for (phase, level, text) in states {
        let view = View { phase, level, text: text.into() };
        fields.push(glass(theme, scale, FIELD_H, FIELD_H / 2.0, |ui| pill_view::voice(ui, &view))?);
    }
    let w = WIDTH + 2.0 * MARGIN;
    let h = fields.len() as f32 * (FIELD_H + GAP) - GAP + 2.0 * MARGIN;
    let bytes = echo_gfx::render_png(w, h, scale, Some(color(theme.bar_bg, 1.0)), |p| {
        for (i, field) in fields.iter().enumerate() {
            let y = MARGIN + i as f32 * (FIELD_H + GAP);
            p.draw_image(field, echo_gfx::Rect::new(MARGIN, y, WIDTH, FIELD_H), 1.0)?;
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

pub fn run(answer: bool, fallback: bool, path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let uk = language() == Language::Uk;
    let lang = if uk { "uk" } else { "en" };
    let aliases = [UserAlias {
        alias: "work".into(),
        name: if uk { "Робочий день" } else { "Work day" }.into(),
        target: r"D:\work".into(),
        ..Default::default()
    }];
    let workflows: Vec<_> =
        aliases.iter().map(|a| WorkflowItem { alias: a.alias.clone(), name: a.name.clone() }).collect();
    let commands = slash::full_catalog(None, CatalogExtras { workflows: &workflows, ..Default::default() });

    let mut input = PillInput::default();
    input.open();
    let panel_h;
    let panel;
    if answer {
        let (prompt, text) = if uk {
            (
                "Чому небо блакитне?",
                "Сонячне світло **розсіюється** на молекулах повітря. Коротші хвилі розсіюються сильніше:\n\n\
                 - синє світло летить з усіх боків неба;\n- червоне проходить майже прямо.\n\n\
                 Тому на заході сонця, коли шлях довший, небо стає червоним.",
            )
        } else {
            (
                "Why is the sky blue?",
                "Sunlight **scatters** off the molecules of the air. Shorter waves scatter more:\n\n\
                 - blue light arrives from every part of the sky;\n- red light passes almost straight through.\n\n\
                 That is why the sky turns red at sunset, when the path is longer.",
            )
        };
        let mut live = Answer::new(prompt);
        if fallback {
            live.push(text.split("\n\n").next().unwrap_or_default());
            live.switch(&format!("*↪ {} Ollama*", tr("switched to")));
            live.notice = format!("{} Ollama · Gemini: rate limit (429)", tr("Answered by fallback"));
        }
        live.finish(text.into(), std::time::Duration::ZERO);
        let mut md = Markdown::parse(live.text());
        // The first pass picks the height, the second draws a panel of that size.
        let mut height = 0.0;
        echo_gfx::render_raster(WIDTH, 360.0, scale, None, |p| {
            view(p, theme, scale, (WIDTH, 360.0), |ui| height = pill_view::answer(ui, &mut live, &mut md, theme))
        })
        .map_err(|e| e.to_string())?;
        panel_h = height;
        panel = glass(theme, scale, height, 16.0, |ui| {
            pill_view::answer(ui, &mut live, &mut md, theme);
        })?;
    } else {
        input.text.insert("/w");
        input.refresh(&Sources { commands: &commands, entries: &[], aliases: &aliases, lang });
        panel_h = pill_view::list_height(input.list().len()).min(360.0);
        panel = glass(theme, scale, panel_h, 16.0, |ui| {
            pill_view::list(ui, input.list(), input.selected(), 0.0, panel_h);
        })?;
    }
    let field = glass(&pill_view::field_theme(theme), scale, FIELD_H, FIELD_H / 2.0, |ui| {
        pill_view::field(ui, &mut input, false);
    })?;

    // A bottom bar: the panel hangs above the field.
    let (w, h) = (WIDTH + 2.0 * MARGIN, panel_h + GAP + FIELD_H + 2.0 * MARGIN);
    let bytes = echo_gfx::render_png(w, h, scale, Some(color(theme.bar_bg, 1.0)), |p| {
        p.draw_image(&panel, echo_gfx::Rect::new(MARGIN, MARGIN, WIDTH, panel_h), 1.0)?;
        p.draw_image(&field, echo_gfx::Rect::new(MARGIN, MARGIN + panel_h + GAP, WIDTH, FIELD_H), 1.0)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// `--render pill-widget`: the pill field with a sample widget card in its answer panel.
pub fn widget(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    use echo_core::widgets::Widget;
    let uk = language() == Language::Uk;
    let prompt = if uk { "/currency 100 usd uah" } else { "/currency 100 USD UAH" };
    let sample = super::widgets::sample::all()
        .into_iter()
        .find(|w| matches!(w, Widget::Currency { .. }))
        .unwrap_or(Widget::Calculator { expression: "2+2".into(), result: Some("4".into()) });
    let shown = sample.card(1_000_000_000);
    let mut input = PillInput::default();
    input.open();
    let mut height = 0.0;
    echo_gfx::render_raster(WIDTH, 480.0, scale, None, |p| {
        view(p, theme, scale, (WIDTH, 480.0), |ui| {
            height = pill_view::widget_scrolled(ui, prompt, &shown, 0.0, 480.0, theme);
        })
    })
    .map_err(|e| e.to_string())?;
    let panel_h = height.min(480.0);
    let panel = glass(theme, scale, panel_h, 16.0, |ui| {
        pill_view::widget_scrolled(ui, prompt, &shown, 0.0, panel_h, theme);
    })?;
    let field = glass(&pill_view::field_theme(theme), scale, FIELD_H, FIELD_H / 2.0, |ui| {
        pill_view::field(ui, &mut input, false);
    })?;
    let (w, h) = (WIDTH + 2.0 * MARGIN, panel_h + GAP + FIELD_H + 2.0 * MARGIN);
    let bytes = echo_gfx::render_png(w, h, scale, Some(color(theme.bar_bg, 1.0)), |p| {
        p.draw_image(&panel, echo_gfx::Rect::new(MARGIN, MARGIN, WIDTH, panel_h), 1.0)?;
        p.draw_image(&field, echo_gfx::Rect::new(MARGIN, MARGIN + panel_h + GAP, WIDTH, FIELD_H), 1.0)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// The volume on the pill, at the sizes the bar gives it: every level, muted, half-way through the
/// change, beside a draft, and compact (a short bar on the left, a vertical one on the right).
pub fn volume_levels(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    use super::pill_volume::VolumeMotion;
    use super::view::{self, Msg};
    use echo_core::pill_input::inline::FieldView;
    use std::time::Duration;
    let now = Duration::from_secs(10);
    let volume = |level: f32, muted: bool| {
        let mut data = super::render::sample_data();
        data.now = now;
        data.system.muted = muted;
        data.pill.volume = Some(echo_core::pill::Volume { value: level, changed_at: now });
        data.volume_motion = VolumeMotion::settled(Some(level));
        data
    };
    let levels = [
        (0.0, false),
        (0.02, false),
        (0.09, false),
        (0.2, false),
        (0.64, false),
        (1.0, false),
        (0.2, true),
        (0.64, true),
    ];
    let field = |text: &str| FieldView::of(&echo_core::textbox::TextBox::from_text(text), true, false);
    let (mut idle, mut draft, mut empty, mut half) =
        (volume(0.64, false), volume(0.64, false), volume(0.64, false), volume(0.64, false));
    idle.pill.volume = None;
    idle.volume_motion = VolumeMotion::default();
    draft.ask = field("weather in Lviv");
    empty.ask = field("");
    half.volume_motion = VolumeMotion::default();
    half.volume_motion.tick(now - Duration::from_millis(50), None, Some(0.3), false);
    half.volume_motion.tick(now - Duration::from_millis(50), Some(0.64), Some(0.64), false);
    let mut rows: Vec<_> = levels.iter().map(|&(level, muted)| volume(level, muted)).collect();
    rows.extend([idle, draft, empty, half]);
    let half_rows = rows.len().div_ceil(2);
    let (w, h) = (984.0, half_rows as f32 * 52.0 + 8.0);
    let bg = theme.bar_bg;
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (i, data) in rows.iter().enumerate() {
            let (x, y) = ((i / half_rows) as f32 * 490.0 + 8.0, (i % half_rows) as f32 * 52.0 + 8.0);
            let places = [
                (Rect::new(x, y, 236.0, 44.0), false),
                (Rect::new(x + 244.0, y, 148.0, 44.0), false),
                (Rect::new(x + 400.0, y, 36.0, 44.0), true),
                (Rect::new(x + 442.0, y + 4.0, 48.0, 36.0), true),
            ];
            for (at, compact) in places {
                Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
                    let r = ui.remaining();
                    view::draw_pill(ui, r, data, compact);
                });
            }
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
