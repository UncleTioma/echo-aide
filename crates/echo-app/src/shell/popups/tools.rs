//! Utility cards matching the old ToolPopup sizes.
use super::{field, ghost, text, tool_header};
use crate::shell::{
    bar_tools::ToolMsg,
    lucide::Icon,
    view::{BarData, Msg, PanelKind},
};
use echo_core::{bar_tools::Calculator, i18n::tr};
use echo_ui::{Rect, TextAlign, TextStyle, Ui};

fn copy(ui: &mut Ui<Msg>, copied: bool, r: Rect, value: &str) {
    let t = ui.theme();
    let name = tr(if copied { "Copied!" } else { "Copy result" });
    ghost(ui, "copy", r, name, Msg::Tool(ToolMsg::Copy(value.into())));
    crate::shell::lucide::draw(ui, if copied { Icon::Check } else { Icon::Copy }, r, 14.0, t.text_dim);
}

fn button(ui: &mut Ui<Msg>, name: &str, r: Rect, msg: ToolMsg) {
    let t = ui.theme();
    let op = matches!(&msg, ToolMsg::CalcKey(k) if ["+","-","*","/","%"].contains(&k.as_str()));
    let clear = matches!(&msg, ToolMsg::CalcKey(k) if k == "C");
    let hovered = ui.with_id(&(name, r.y.to_bits()), |ui| ghost(ui, name, r, name, Msg::Tool(msg)));
    let ink = if op {
        t.ok
    } else if clear {
        t.danger
    } else {
        t.text
    };
    ui.fill(
        r,
        8.0,
        if hovered {
            t.hover
        } else if op || clear {
            ink.with_alpha(0.15)
        } else {
            t.fill
        },
    );
    text(ui, name, r, 12.0, 600, ink, TextAlign::Center);
}

pub fn calculator(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut calc = Calculator { input: data.tools.calculator.input.clone() };
    paint_calculator(ui, &mut calc, data.tools.copied, r);
}

pub fn calculator_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    paint_calculator(ui, &mut data.tools.calculator, data.tools.copied, r);
}

fn paint_calculator(ui: &mut Ui<Msg>, calc: &mut Calculator, copied: bool, r: Rect) {
    let t = ui.theme();
    let body = tool_header(ui, r, Icon::Calculator, tr("Calculator"), Msg::Tool(ToolMsg::Close));
    let card = Rect::new(body.x + 16.0, body.y + 16.0, body.w - 32.0, 112.0);
    ui.fill(card, 16.0, t.fill);
    ui.stroke(card, 16.0, 1.0, t.line);
    let input = Rect::new(card.x + 12.0, card.y + 12.0, card.w - 24.0, 36.0);
    ui.fill(input, 10.0, t.surface_pressed);
    field(
        ui,
        input.inflate(-6.0),
        tr("Expression to calculate"),
        &mut calc.input,
        tr("Enter expression (e.g., 145 * 12 / 4)"),
        TextStyle::new(13.0, 400),
    );
    text(
        ui,
        tr("Result:"),
        Rect::new(card.x + 12.0, card.y + 60.0, 80.0, 36.0),
        12.0,
        400,
        t.text_dim,
        TextAlign::Start,
    );
    let result = calc.result();
    text(
        ui,
        result.as_deref().unwrap_or("—"),
        Rect::new(card.x + 90.0, card.y + 60.0, card.w - 140.0, 36.0),
        24.0,
        700,
        t.ok,
        TextAlign::End,
    );
    if let Some(result) = result {
        copy(ui, copied, Rect::new(card.right() - 38.0, card.y + 64.0, 28.0, 30.0), &result);
    }
    let keys = ["(", ")", "%", "C", "7", "8", "9", "/", "4", "5", "6", "*", "1", "2", "3", "-", "0", ".", "sqrt", "+"];
    let w = (body.w - 50.0) / 4.0;
    for (i, key) in keys.into_iter().enumerate() {
        let at = Rect::new(
            body.x + 16.0 + (i % 4) as f32 * (w + 6.0),
            card.bottom() + 14.0 + (i / 4) as f32 * 38.0,
            w,
            32.0,
        );
        button(ui, key, at, ToolMsg::CalcKey(key.into()));
    }
    let y = card.bottom() + 218.0;
    text(
        ui,
        tr("Example expressions"),
        Rect::new(body.x + 16.0, y, body.w - 32.0, 20.0),
        11.0,
        600,
        t.text_dim,
        TextAlign::Start,
    );
    for (i, example) in ["sqrt(256)", "15% of 2400", "((145 * 12) / 4)"].into_iter().enumerate() {
        let at = Rect::new(body.x + 16.0, y + 26.0 + i as f32 * 32.0, body.w - 32.0, 27.0);
        button(ui, example, at, ToolMsg::CalcExample(example.into()));
    }
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, kind: PanelKind, r: Rect) {
    match kind {
        PanelKind::Calculator => calculator(ui, data, r),
        PanelKind::IpCalc => super::ipcalc::ipcalc_panel(ui, data, r),
        PanelKind::Projects => super::projects::projects(ui, data, r),
        _ => {}
    }
}
