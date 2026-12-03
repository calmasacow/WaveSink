use ely_gpui_component::{
    buttons::ButtonVariant,
    forms::{Checkbox, Input, InputEvent, TextInput},
};
use gpui::prelude::*;
use gpui::{Context, Div, ParentElement, Styled, Window, div};
use serde_json::{Value, json};

use crate::{WaveSink, ui::*};

use super::dialog_button;

impl WaveSink {
    pub(super) fn read_elgato(&mut self, source: &str) {
        self.elgato_phantom = None;
        self.elgato_pending = true;
        self.replies.remove("get_elgato");
        self.edit("get_elgato", json!({"source": source}));
    }
}

#[derive(Clone)]
struct Target {
    source: String,
    token: String,
}

impl Target {
    fn set(&self, app: &mut WaveSink, control: &str, value: Value, confirmed: bool) {
        if app.elgato_pending {
            return;
        }
        app.elgato_pending = true;
        app.edit(
            "set_elgato",
            json!({
                "source":self.source, "token":self.token,
                "setting":{"control":control,"value":value},
                "phantom_confirmed":confirmed,
            }),
        );
    }
}

pub(super) fn controls(
    app: &WaveSink,
    source: &str,
    window: &mut Window,
    cx: &mut Context<WaveSink>,
) -> Div {
    let Some(reply) = app
        .replies
        .get("get_elgato")
        .filter(|reply| reply["source"] == source)
    else {
        return div().when(app.elgato_pending, |row| {
            row.child(label("Reading device controls…", 12., MUTED))
        });
    };
    let data = &reply["controls"];
    let error = reply["error"].as_str();
    if data.is_null() && error.is_none() {
        return div();
    }
    let source_id = source.to_owned();
    let model = data["model"].as_str().unwrap_or("Hardware controls");
    let serial = data["serial"].as_str().unwrap_or_default();
    let busy = app.elgato_pending;
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_1()
        .py_3()
        .border_y_1()
        .border_color(color(BORDER))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    label(model.to_owned(), 14., FG)
                        .flex_1()
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(
                    dialog_button("refresh-elgato", "Refresh", false)
                        .disabled(busy)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.read_elgato(&source_id);
                            cx.notify();
                        })),
                ),
        )
        .when_some(error.map(str::to_owned), |panel, error| {
            panel.child(label(error, 12., DANGER))
        });
    let Some(token) = data["token"].as_str() else {
        return panel;
    };
    let target = Target {
        source: source.into(),
        token: token.into(),
    };
    panel = panel
        .when(!serial.is_empty(), |panel| {
            panel.child(label(format!("Serial: {serial}"), 12., MUTED))
        })
        .child(label("Applies immediately to hardware. Shared by all apps, separate from mix levels.", 12., MUTED))
        .child(number(&target, "gain", "Microphone gain", data["gain_db"].as_f64().unwrap_or(0.),
            0. ..=data["max_gain_db"].as_f64().unwrap_or(0.), "dB", busy, window, cx))
        .child(check(&target, "mute", "Hardware mute", data["muted"].as_bool().unwrap_or(false), busy, cx))
        .when_some(data["phantom"].as_bool(), |panel, enabled| {
            let weak = cx.weak_entity();
            panel.child(Checkbox::new("elgato-phantom", enabled)
                .label("48 V phantom power").disabled(busy)
                .on_change(move |enabled, _, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.elgato_phantom = Some(enabled);
                        cx.notify();
                    });
                }))
        })
        .when_some(app.elgato_phantom, |panel, enabled| {
            let verb = if enabled { "Enable" } else { "Disable" };
            let target = target.clone();
            panel.child(div().flex().flex_col().gap_2().p_2().rounded_md().bg(color(ACTIVE))
                .child(label(format!("{verb} 48 V on {model} ({serial})?"), 13., FG))
                .child(label("Check your microphone and cable instructions. Reduce monitoring volume first. Enable 48 V only for equipment that requires and supports it.", 12., SECONDARY))
                .child(div().flex().justify_end().gap_2()
                    .child(dialog_button("cancel-phantom", "Cancel", false)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.elgato_phantom = None;
                            cx.notify();
                        })))
                    .child(dialog_button("confirm-phantom", "Confirm", true).variant(ButtonVariant::Danger)
                        .disabled(busy).on_click(cx.listener(move |app, _, _, cx| {
                            target.set(app, "phantom", json!(enabled), true);
                            app.elgato_phantom = None;
                            cx.notify();
                        })))))
        })
        .child(number(&target, "headphones", "Headphone level", data["headphone_db"].as_f64().unwrap_or(0.),
            data["min_headphone_db"].as_f64().unwrap_or(0.)..=0., "dB", busy, window, cx))
        .when_some(data["low_impedance"].as_bool(), |panel, enabled| {
            panel.child(check(&target, "low_impedance", "Low impedance headphones", enabled, busy, cx))
        })
        .when_some(data["monitor_mix"].as_f64(), |panel, value| {
            panel.child(number(&target, "monitor_mix", "Monitor mix (0 = mic, 100 = PC)",
                value, 0. ..=100., "%", busy, window, cx))
        });
    panel
}

fn check(
    target: &Target,
    control: &'static str,
    title: &'static str,
    value: bool,
    busy: bool,
    cx: &Context<WaveSink>,
) -> Checkbox {
    let target = target.clone();
    let weak = cx.weak_entity();
    Checkbox::new(control, value)
        .label(title)
        .disabled(busy)
        .on_change(move |value, _, cx| {
            let _ = weak.update(cx, |app, cx| {
                target.set(app, control, json!(value), false);
                cx.notify();
            });
        })
}

fn number(
    target: &Target,
    control: &'static str,
    title: &'static str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    unit: &'static str,
    busy: bool,
    window: &mut Window,
    cx: &mut Context<WaveSink>,
) -> Div {
    let weak = cx.weak_entity();
    let key = format!("elgato:{}:{control}:{value}", target.token);
    let read = {
        let target = target.clone();
        let range = range.clone();
        move |app: &mut WaveSink, draft: &str, cx: &mut Context<WaveSink>| {
            let draft = draft.trim().parse::<f64>().ok();
            if let Some(next) = draft.filter(|next| *next != value && range.contains(next)) {
                target.set(app, control, json!(next), false);
                cx.notify();
            }
        }
    };
    let submit = read.clone();
    let field = window.use_keyed_state(key, cx, |window, cx| {
        let mut field = TextInput::new(window, cx).label(title);
        field.set_text(value.to_string(), cx);
        cx.subscribe(&cx.entity(), move |field, _, event: &InputEvent, cx| {
            let _ = weak.update(cx, |app, cx| match event {
                InputEvent::Changed => cx.notify(),
                InputEvent::Submit => submit(app, field.text(), cx),
                _ => {}
            });
        })
        .detach();
        field
    });
    let valid = field
        .read(cx)
        .text()
        .trim()
        .parse::<f64>()
        .is_ok_and(|next| next != value && range.contains(&next));
    let submit_field = field.clone();
    div()
        .flex()
        .items_end()
        .gap_2()
        .py_1()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(label(title, 14., FG))
                .child(Input::new(&field)),
        )
        .child(label(unit, 13., SECONDARY).pb_2())
        .child(
            dialog_button(control, "Set", false)
                .disabled(busy || !valid)
                .on_click(cx.listener(move |app, _, _, cx| {
                    let draft = submit_field.read(cx).text().to_owned();
                    read(app, &draft, cx);
                })),
        )
}
