//! The "Project Launcher" card, as the old ProjectLauncherWidget in the bar drew it. Geometry and
//! state live in `echo_core::bar_projects`; Tailwind colours are kept as literals here.

use super::{button, ghost, text, tool_header};
use crate::shell::{
    bar_tools::ToolMsg,
    lucide::{self, Icon},
    view::{BarData, Msg},
};
use echo_core::{
    bar_projects::{self as card, Badge},
    i18n::tr,
    widgets::ProjectRow,
    workflows::confirm_labels,
};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

/// The `-500` fill and border colour and the `-300` text (the light theme darkens the text).
struct Hue {
    base: Color,
    ink: Color,
}

fn hue(badge: Badge, light: bool) -> Option<Hue> {
    let (base, dark_ink, light_base, light_ink) = match badge {
        Badge::Cyan => (0x06b6d4, 0x67e8f9, 0x0e7490, 0x155e75),
        Badge::Emerald => (0x10b981, 0x6ee7b7, 0x047857, 0x065f46),
        Badge::Amber => (0xf59e0b, 0xfcd34d, 0xb45309, 0x92400e),
        Badge::Blue => (0x3b82f6, 0x93c5fd, 0x1d4ed8, 0x1d4ed8),
        Badge::Indigo => (0x6366f1, 0xa5b4fc, 0x4338ca, 0x4338ca),
        Badge::Purple => (0xa855f7, 0xd8b4fe, 0x7e22ce, 0x7e22ce),
        Badge::Sky => (0x0ea5e9, 0x7dd3fc, 0x0369a1, 0x0369a1),
        Badge::Plain => return None,
    };
    Some(Hue {
        base: Color::hex(if light { light_base } else { base }, 1.0),
        ink: Color::hex(if light { light_ink } else { dark_ink }, 1.0),
    })
}

/// The web theme variables the card uses.
struct Paint {
    ink: Color,
    ink2: Color,
    ink3: Color,
    ink4: Color,
    ink5: Color,
    tint: Color,
    surface1: Color,
    line2: Color,
    cyan: Color,
    cyan_ink: Color,
    cyan_soft: Color,
}

impl Paint {
    fn of(kind: ThemeKind) -> Paint {
        let [ink, ink2, ink3, ink4, ink5, tint, surface1, line2] = match kind {
            ThemeKind::Light => [0x18181b, 0x303034, 0x444448, 0x60605c, 0x6a6a65, 0x18181b, 0xf0f0ed, 0xbfbfb8],
            ThemeKind::Midnight => [0xf2f8ff, 0xd0e4f5, 0xb8d0e5, 0x98b5d0, 0x7893af, 0xd8edff, 0x101c2e, 0x324d69],
            _ => [0xffffff, 0xe5e5e5, 0xd4d4d4, 0xa3a3a3, 0x737373, 0xffffff, 0x171717, 0x404040],
        }
        .map(|c| Color::hex(c, 1.0));
        let light = kind == ThemeKind::Light;
        let cyan = |dark: u32| Color::hex(if light { 0x155e75 } else { dark }, 1.0);
        Paint {
            ink,
            ink2,
            ink3,
            ink4,
            ink5,
            tint,
            surface1,
            line2,
            cyan: Color::hex(if light { 0x0e7490 } else { 0x06b6d4 }, 1.0),
            cyan_ink: cyan(0x22d3ee),
            cyan_soft: cyan(0x67e8f9),
        }
    }
}

fn boxed(ui: &mut Ui<Msg>, r: Rect, radius: f32, fill: Color, line: Color) {
    ui.fill(r, radius, fill);
    ui.stroke(r, radius, 1.0, line);
}

fn icon(ui: &mut Ui<Msg>, i: Icon, x: f32, mid: f32, size: f32, color: Color) {
    lucide::draw(ui, i, Rect::new(x, mid - size / 2.0, size, size), size, color);
}

fn width(ui: &mut Ui<Msg>, s: &str, size: f32, weight: u16) -> f32 {
    ui.measure(s, &TextStyle::new(size, weight)).x.ceil()
}

/// `font-mono` of the old card: paths, slugs, badges and the count.
fn mono(ui: &mut Ui<Msg>, s: &str, r: Rect, size: f32, color: Color, align: TextAlign) {
    let style = TextStyle { mono: true, ..TextStyle::new(size, 400) };
    ui.draw_text(s, r, &style, color, TextOpts { align, ellipsis: true });
}

fn mono_width(ui: &mut Ui<Msg>, s: &str, size: f32) -> f32 {
    ui.measure(s, &TextStyle { mono: true, ..TextStyle::new(size, 400) }).x.ceil()
}

fn small_caps(ui: &mut Ui<Msg>, s: &str, r: Rect, color: Color) {
    text(ui, &s.to_uppercase(), r, 11.0, 600, color, TextAlign::Start);
}

pub fn projects(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let p = Paint::of(t.kind);
    tool_header(ui, r, Icon::Code, tr("Project Launcher"), Msg::Tool(ToolMsg::Close));
    let tools = &data.tools;
    let c = &tools.card;
    let has_banner = tools.flow_confirm.is_some() || tools.flow_progress.is_some() || tools.projects_error.is_some();
    let l = c.layout(tools.projects.len(), has_banner);
    let card_r = Rect::new(r.x + card::PAD, r.y + l.card_y, r.w - 2.0 * card::PAD, l.card_h);
    boxed(ui, card_r, 16.0, p.surface1.with_alpha(0.95), p.cyan.with_alpha(0.2));
    let (x, w) = (card_r.x + card::PAD, card_r.w - 2.0 * card::PAD);

    // IDE button and the number of projects, on the left as in the bar.
    let name = c.ide_name(tr("Select IDE"));
    let name_w = width(ui, &name, 12.0, 600).min(130.0);
    let ide = Rect::new(x, r.y + l.toolbar_y, 10.0 + 22.0 + 6.0 + name_w + 6.0 + 12.0 + 10.0, 26.0);
    let hovered = button(ui, "ide", ide, tr("Change primary IDE"), Msg::Tool(ToolMsg::IdePicker));
    let line = if hovered { p.cyan.with_alpha(0.4) } else { p.tint.with_alpha(0.1) };
    boxed(ui, ide, 8.0, p.tint.with_alpha(if hovered { 0.1 } else { 0.05 }), line);
    text(ui, "IDE:", Rect::new(ide.x + 10.0, ide.y, 24.0, ide.h), 11.0, 400, p.ink4, TextAlign::Start);
    text(ui, &name, Rect::new(ide.x + 38.0, ide.y, name_w + 2.0, ide.h), 12.0, 600, p.cyan_soft, TextAlign::Start);
    icon(ui, Icon::ChevronDown, ide.right() - 22.0, ide.y + 13.0, 12.0, p.ink4);
    let count = if c.loaded { tools.projects.len().to_string() } else { "…".into() };
    mono(ui, &count, Rect::new(ide.right() + 8.0, ide.y, 40.0, ide.h), 11.0, p.ink4, TextAlign::Start);
    ui.fill(Rect::new(x, ide.y + card::TOOLBAR_H - 1.0, w, 1.0), 0.0, p.tint.with_alpha(0.05));

    // Project folders, on the right.
    let label = tr("Project folders");
    let fw = width(ui, label, 12.0, 600).min(160.0) + 40.0;
    let folders = Rect::new(x + w - fw, ide.y, fw, 26.0);
    let hot = button(ui, "roots", folders, label, Msg::Tool(ToolMsg::RootsToggle));
    let line = if hot || c.editing { p.cyan.with_alpha(0.4) } else { p.tint.with_alpha(0.1) };
    boxed(ui, folders, 8.0, p.tint.with_alpha(if hot { 0.1 } else { 0.05 }), line);
    icon(ui, Icon::FolderSearch, folders.x + 10.0, folders.y + 13.0, 14.0, p.cyan_ink);
    let at = Rect::new(folders.x + 30.0, folders.y, folders.w - 36.0, folders.h);
    text(ui, label, at, 12.0, 600, p.cyan_soft, TextAlign::Start);

    if let Some(y) = l.error_y {
        if let Some(confirm) = &tools.flow_confirm {
            let (_, ok_lbl, cancel_lbl) = confirm_labels(confirm.is_command);
            let cancel_w = width(ui, cancel_lbl, 11.0, 600) + 16.0;
            let ok_w = width(ui, ok_lbl, 11.0, 600) + 16.0;
            let cancel_r = Rect::new(x + w - cancel_w, r.y + y - 2.0, cancel_w, card::LABEL_H + 4.0);
            let ok_r = Rect::new(cancel_r.x - 6.0 - ok_w, cancel_r.y, ok_w, cancel_r.h);
            let msg_w = (ok_r.x - x - 8.0).max(40.0);
            let prompt = if confirm.total > 0 {
                format!("({}/{}) {}", confirm.step, confirm.total, confirm.prompt)
            } else {
                confirm.prompt.clone()
            };
            text(ui, &prompt, Rect::new(x, r.y + y, msg_w, card::LABEL_H), 11.5, 500, p.cyan_soft, TextAlign::Start);
            let ok_hot = button(ui, "flow-ok", ok_r, ok_lbl, Msg::Tool(ToolMsg::FlowConfirm(true)));
            boxed(ui, ok_r, 6.0, p.cyan.with_alpha(if ok_hot { 0.35 } else { 0.2 }), p.cyan.with_alpha(0.5));
            text(ui, ok_lbl, ok_r, 11.0, 600, p.cyan_soft, TextAlign::Center);
            let cancel_hot = button(ui, "flow-cancel", cancel_r, cancel_lbl, Msg::Tool(ToolMsg::FlowConfirm(false)));
            boxed(ui, cancel_r, 6.0, p.tint.with_alpha(if cancel_hot { 0.14 } else { 0.08 }), p.tint.with_alpha(0.25));
            text(ui, cancel_lbl, cancel_r, 11.0, 600, p.ink2, TextAlign::Center);
        } else if let Some(progress) = tools.flow_progress.as_deref() {
            text(ui, progress, Rect::new(x, r.y + y, w, card::LABEL_H), 12.0, 500, p.cyan_soft, TextAlign::Start);
        } else if let Some(error) = tools.projects_error.as_deref() {
            let ink = Color::hex(if t.kind == ThemeKind::Light { 0xbe123c } else { 0xfda4af }, 1.0);
            text(ui, error, Rect::new(x, r.y + y, w, card::LABEL_H), 12.0, 400, ink, TextAlign::Start);
        }
    }
    if let Some((y, h)) = l.roots {
        roots(ui, data, &p, Rect::new(x, r.y + y, w, h));
    }
    if let Some((y, h)) = l.setup {
        setup(ui, data, &p, Rect::new(x, r.y + y, w, h));
    }
    if let Some((y, _)) = l.recent {
        recent(ui, &c.recent, &p, x, r.y + y, w);
    }

    let y = r.y + l.all_y;
    small_caps(ui, tr("All projects"), Rect::new(x, y, w, card::LABEL_H), p.ink4);
    list(ui, data, &p, Rect::new(x, r.y + l.list.0, w, l.list.1));

    if let Some((y, h)) = l.picker {
        picker(ui, data, &p, Rect::new(x, r.y + y, card::PICKER_W, h));
    }
}

/// The project folders: each with "Remove", then "Add folder".
fn roots(ui: &mut Ui<Msg>, data: &BarData, p: &Paint, r: Rect) {
    let c = &data.tools.card;
    small_caps(ui, tr("Project folders"), Rect::new(r.x, r.y, r.w, card::LABEL_H), p.ink4);
    let top = |i: usize| r.y + card::LABEL_H + 6.0 + i as f32 * (card::ROOT_ROW_H + card::ROOT_GAP);
    let remove = tr("Remove");
    let remove_w = width(ui, remove, 11.0, 600) + 16.0;
    for (i, root) in c.roots.iter().enumerate() {
        let row = Rect::new(r.x, top(i), r.w, card::ROOT_ROW_H);
        boxed(ui, row, 8.0, p.tint.with_alpha(0.05), p.tint.with_alpha(0.05));
        let name = Rect::new(row.x + 10.0, row.y, row.w - remove_w - 24.0, row.h);
        mono(ui, root, name, 11.0, p.ink2, TextAlign::Start);
        let at = Rect::new(row.right() - remove_w - 6.0, row.y + 4.0, remove_w, row.h - 8.0);
        ui.with_id(&("root", i), |ui| {
            let tip = format!("{remove}: {root}");
            let hot = button(ui, "root-remove", at, &tip, Msg::Tool(ToolMsg::RootRemove(i)));
            boxed(ui, at, 6.0, p.tint.with_alpha(if hot { 0.14 } else { 0.08 }), p.tint.with_alpha(0.25));
            text(ui, remove, at, 11.0, 600, p.ink2, TextAlign::Center);
        });
    }
    let at = Rect::new(r.x, top(c.roots.len()), r.w, card::ROOT_ROW_H);
    let label = tr("Add folder…");
    let hot = button(ui, "root-add", at, label, Msg::Tool(ToolMsg::RootAdd));
    boxed(ui, at, 8.0, p.cyan.with_alpha(if hot { 0.2 } else { 0.1 }), p.cyan.with_alpha(0.3));
    text(ui, label, at, 12.0, 600, p.cyan_soft, TextAlign::Center);
}

/// The first-run block: pick an editor, three to a row.
fn setup(ui: &mut Ui<Msg>, data: &BarData, p: &Paint, r: Rect) {
    let c = &data.tools.card;
    let tone = if ui.theme().kind == ThemeKind::Light { p.cyan.with_alpha(0.08) } else { Color::hex(0x083344, 0.4) };
    boxed(ui, r, 12.0, tone, p.cyan.with_alpha(0.3));
    icon(ui, Icon::Sparkles, r.x + 14.0, r.y + 22.0, 16.0, p.cyan_ink);
    let title = Rect::new(r.x + 38.0, r.y + 14.0, r.w - 52.0, card::LABEL_H);
    text(ui, tr("Choose an IDE to open projects:"), title, 12.0, 700, p.cyan_soft, TextAlign::Start);
    let cell_w = (r.w - 28.0 - 2.0 * card::CHOICE_GAP) / 3.0;
    let cell = |i: usize| {
        Rect::new(
            r.x + 14.0 + (i % 3) as f32 * (cell_w + card::CHOICE_GAP),
            r.y + 40.0 + (i / 3) as f32 * (card::CHOICE_H + card::CHOICE_GAP),
            cell_w,
            card::CHOICE_H,
        )
    };
    for (i, ide) in c.ides.iter().enumerate() {
        let at = cell(i);
        ui.with_id(&("choice", i), |ui| {
            let hot = button(ui, "choice", at, &ide.name, Msg::Tool(ToolMsg::IdeSelect(i)));
            let line = if hot { p.cyan.with_alpha(0.5) } else { p.line2.with_alpha(0.6) };
            boxed(ui, at, 8.0, if hot { p.cyan.with_alpha(0.12) } else { p.surface1.with_alpha(0.8) }, line);
            let ink = if hot { p.cyan_soft } else { p.ink2 };
            let w = at.w - 32.0;
            text(ui, &ide.name, Rect::new(at.x + 9.0, at.y + 8.0, w, 17.0), 12.0, 600, ink, TextAlign::Start);
            mono(ui, &ide.slug, Rect::new(at.x + 9.0, at.y + 26.0, w, 13.0), 9.0, p.ink5, TextAlign::Start);
            icon(ui, Icon::Play, at.right() - 20.0, at.y + at.h / 2.0, 12.0, if hot { p.cyan_ink } else { p.ink5 });
        });
    }
    let at = cell(c.ides.len());
    let hot = button(ui, "setup-browse", at, tr("+ Browse .exe"), Msg::Tool(ToolMsg::IdeBrowse));
    let line = if hot { p.cyan.with_alpha(0.5) } else { p.line2 };
    boxed(ui, at, 8.0, if hot { p.cyan.with_alpha(0.2) } else { p.tint.with_alpha(0.05) }, line);
    let label = tr("+ Browse .exe");
    let w = width(ui, label, 12.0, 500).min(at.w - 30.0);
    let left = at.x + (at.w - w - 20.0) / 2.0;
    icon(ui, Icon::FolderSearch, left, at.y + at.h / 2.0, 14.0, p.cyan_ink);
    text(ui, label, Rect::new(left + 20.0, at.y, w + 2.0, at.h), 12.0, 500, p.ink3, TextAlign::Start);
}

/// Up to four recent projects, two to a row.
fn recent(ui: &mut Ui<Msg>, recent: &[ProjectRow], p: &Paint, x: f32, y: f32, w: f32) {
    icon(ui, Icon::Clock, x, y + 8.0, 12.0, p.ink5);
    small_caps(ui, tr("Recent projects"), Rect::new(x + 16.0, y, w - 16.0, card::LABEL_H), p.ink4);
    let cell_w = (w - 8.0) / 2.0;
    for (i, item) in recent.iter().take(card::RECENT_MAX).enumerate() {
        let at = Rect::new(
            x + (i % 2) as f32 * (cell_w + 8.0),
            y + card::LABEL_H + 6.0 + (i / 2) as f32 * (card::RECENT_H + 8.0),
            cell_w,
            card::RECENT_H,
        );
        ui.with_id(&("recent", i), |ui| {
            let hot = button(ui, "recent", at, &item.name, Msg::Tool(ToolMsg::RecentOpen(i)));
            let line = if hot { p.cyan.with_alpha(0.3) } else { p.tint.with_alpha(0.05) };
            boxed(ui, at, 12.0, p.tint.with_alpha(if hot { 0.1 } else { 0.05 }), line);
            icon(ui, Icon::FolderGit, at.x + 9.0, at.y + 17.0, 14.0, p.cyan_ink);
            let ink = if hot { p.ink } else { p.ink2 };
            let name = Rect::new(at.x + 31.0, at.y, at.w - 56.0, at.h);
            text(ui, &item.name, name, 12.0, 600, ink, TextAlign::Start);
            icon(ui, Icon::Play, at.right() - 21.0, at.y + 17.0, 12.0, if hot { p.cyan_ink } else { p.ink5 });
        });
    }
}

fn list(ui: &mut Ui<Msg>, data: &BarData, p: &Paint, view: Rect) {
    let tools = &data.tools;
    let c = &tools.card;
    if tools.projects.is_empty() {
        let note = tr(if tools.projects_loading { "Loading…" } else { "No projects in the project folders" });
        text(ui, note, Rect::new(view.x, view.y, view.w, 24.0), 12.0, 400, p.ink4, TextAlign::Center);
        // Settings has no folder editor; the card's own one does.
        if !tools.projects_loading && !c.editing {
            let label = tr("Project folders");
            let w = width(ui, label, 12.0, 600).min(view.w - 24.0) + 24.0;
            let at = Rect::new(view.x + (view.w - w) / 2.0, view.y + 28.0, w, 26.0);
            ghost(ui, "add-roots", at, label, Msg::Tool(ToolMsg::RootsToggle));
            text(ui, label, at, 12.0, 600, p.cyan_soft, TextAlign::Center);
        }
        return;
    }
    let total = tools.projects.len() as f32 * (card::ROW_H + card::ROW_GAP) - card::ROW_GAP;
    let scrolls = total > view.h;
    // Room for the scrollbar, as `pr-1` plus the thumb.
    let row_w = view.w - if scrolls { 10.0 } else { 4.0 };
    ui.clip(view, 0.0, |ui| {
        for (i, project) in tools.projects.iter().enumerate() {
            let at =
                Rect::new(view.x, view.y - c.scroll + i as f32 * (card::ROW_H + card::ROW_GAP), row_w, card::ROW_H);
            if at.bottom() <= view.y || at.y >= view.bottom() {
                continue;
            }
            ui.with_id(&("project", i), |ui| row(ui, data, p, at, i, project));
        }
    });
    if scrolls {
        let h = (view.h * view.h / total).max(24.0);
        let y = view.y + (view.h - h) * c.scroll / (total - view.h);
        ui.fill(Rect::new(view.right() - 6.0, y, 6.0, h), 3.0, p.tint.with_alpha(0.18));
    }
}

fn row(ui: &mut Ui<Msg>, data: &BarData, p: &Paint, at: Rect, index: usize, project: &ProjectRow) {
    let c = &data.tools.card;
    let light = ui.theme().kind == ThemeKind::Light;
    let hot = button(ui, "row", at, &project.name, Msg::Tool(ToolMsg::ProjectOpen(index)));
    let line = p.tint.with_alpha(if hot { 0.15 } else { 0.05 });
    boxed(ui, at, 12.0, p.tint.with_alpha(if hot { 0.1 } else { 0.05 }), line);
    let mid = at.y + at.h / 2.0;
    icon(ui, Icon::FolderGit, at.x + 11.0, mid, 16.0, p.cyan_ink);

    // From the right: open button, type badge, workflow.
    let open = Rect::new(at.right() - 11.0 - 22.0, mid - 11.0, 22.0, 22.0);
    if hot {
        ui.fill(open, 8.0, p.cyan.with_alpha(0.1));
    }
    icon(ui, Icon::ExternalLink, open.x + 4.0, mid, 14.0, if hot { p.cyan_ink } else { p.ink4 });
    let mut right = open.x - 8.0;
    if !project.kind.is_empty() {
        let w = mono_width(ui, &project.kind, 10.0) + 18.0;
        let badge = Rect::new(right - w, mid - 10.0, w, 20.0);
        let (fill, line, ink) = match hue(card::badge(&project.kind), light) {
            Some(h) => (h.base.with_alpha(0.15), h.base.with_alpha(0.3), h.ink),
            None => (p.tint.with_alpha(0.1), p.tint.with_alpha(0.1), p.ink3),
        };
        boxed(ui, badge, 10.0, fill, line);
        mono(ui, &project.kind, badge, 10.0, ink, TextAlign::Center);
        right = badge.x - 8.0;
    }
    if let Some(f) = c.flow_of(&project.path) {
        let flow = &c.flows[f];
        let running = c.running.as_deref() == Some(flow.alias.as_str());
        let w = (width(ui, &flow.name, 10.0, 500) + 32.0).min(150.0);
        let pill = Rect::new(right - w, mid - 10.0, w, 20.0);
        let amber = hue(Badge::Amber, light).expect("amber is a colour");
        let tip = format!("{}: {}", tr("Run workflow"), flow.name);
        let over = button(ui, "flow", pill, &tip, Msg::Tool(ToolMsg::FlowRun(f)));
        boxed(ui, pill, 10.0, amber.base.with_alpha(if over { 0.25 } else { 0.15 }), amber.base.with_alpha(0.3));
        if running {
            icon(ui, Icon::RefreshCw, pill.x + 8.0, mid, 10.0, amber.ink);
        } else {
            icon(ui, Icon::Zap, pill.x + 8.0, mid, 10.0, ui.theme().warn);
        }
        let name = Rect::new(pill.x + 22.0, pill.y, pill.w - 28.0, pill.h);
        text(ui, &flow.name, name, 10.0, 500, amber.ink, TextAlign::Start);
        right = pill.x - 8.0;
    }

    let left = at.x + 37.0;
    let w = (right - left).max(0.0);
    let ink = if hot { p.ink } else { p.ink2 };
    text(ui, &project.name, Rect::new(left, at.y + 10.0, w, 17.0), 12.0, 600, ink, TextAlign::Start);
    mono(ui, &project.path, Rect::new(left, at.y + 28.0, w, 15.0), 10.0, p.ink5, TextAlign::Start);
}

/// The editor drop-down under the IDE button.
fn picker(ui: &mut Ui<Msg>, data: &BarData, p: &Paint, r: Rect) {
    let c = &data.tools.card;
    // Takes the clicks that miss a row, so nothing under the drop-down reacts.
    let id = ui.make_id("picker");
    ui.widget(id, r, Spec::new(Role::Pane, tr("Select editor")));
    boxed(ui, r, 12.0, p.surface1.with_alpha(0.98), p.line2.with_alpha(0.8));
    let head = Rect::new(r.x + 14.0, r.y + 6.0, r.w - 28.0, card::PICKER_HEAD_H);
    let title = tr("Select editor").to_uppercase();
    text(ui, &title, head, 10.0, 700, p.ink4, TextAlign::Start);
    let found = format!("{} {}", c.ides.len(), tr("found"));
    text(ui, &found, head, 10.0, 700, p.cyan_ink, TextAlign::End);
    ui.fill(Rect::new(r.x + 6.0, head.bottom(), r.w - 12.0, 1.0), 0.0, p.tint.with_alpha(0.05));
    let view = Rect::new(r.x + 6.0, head.bottom() + 4.0, r.w - 12.0, c.picker_view_h());
    ui.clip(view, 0.0, |ui| {
        for (i, ide) in c.ides.iter().enumerate() {
            let step = card::PICKER_ROW_H + card::PICKER_ROW_GAP;
            let at = Rect::new(view.x, view.y - c.picker_scroll + i as f32 * step, view.w - 4.0, card::PICKER_ROW_H);
            if at.bottom() <= view.y || at.y >= view.bottom() {
                continue;
            }
            ui.with_id(&("pick", i), |ui| {
                let hot = button(ui, "pick", at, &ide.name, Msg::Tool(ToolMsg::IdeSelect(i)));
                let chosen = c.is_selected(ide);
                if chosen {
                    boxed(ui, at, 8.0, p.cyan.with_alpha(0.2), p.cyan.with_alpha(0.3));
                } else if hot {
                    ui.fill(at, 8.0, p.tint.with_alpha(0.1));
                }
                let ink = if chosen {
                    p.cyan_soft
                } else if hot {
                    p.ink
                } else {
                    p.ink3
                };
                let w = at.w - 40.0;
                let weight = if chosen { 600 } else { 400 };
                text(ui, &ide.name, Rect::new(at.x + 10.0, at.y + 6.0, w, 17.0), 12.0, weight, ink, TextAlign::Start);
                mono(ui, &ide.slug, Rect::new(at.x + 10.0, at.y + 23.0, w, 13.0), 9.0, p.ink5, TextAlign::Start);
                if chosen {
                    icon(ui, Icon::Check, at.right() - 24.0, at.y + at.h / 2.0, 14.0, p.cyan_ink);
                }
            });
        }
    });
    let at = Rect::new(r.x + 6.0, r.bottom() - 6.0 - card::PICKER_BROWSE_H, r.w - 12.0, card::PICKER_BROWSE_H);
    let hot = button(ui, "picker-browse", at, tr("Browse another .exe..."), Msg::Tool(ToolMsg::IdeBrowse));
    let base = Color::hex(0x0891b2, if hot { 0.3 } else { 0.2 });
    boxed(ui, at, 8.0, base, p.cyan.with_alpha(0.3));
    icon(ui, Icon::FolderSearch, at.x + 10.0, at.y + at.h / 2.0, 14.0, p.cyan_ink);
    let label = Rect::new(at.x + 32.0, at.y, at.w - 40.0, at.h);
    text(ui, tr("Browse another .exe..."), label, 12.0, 600, p.cyan_soft, TextAlign::Start);
}
