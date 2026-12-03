use ely_gpui_component::{
    forms::{Choice, Input as TextField, InputEvent, Select, Slider, TextInput},
    overlays::Popover,
    theme::ControlSize,
};
use gpui::{Context, Div, Window, div, prelude::*, px};
use serde_json::{Value, json};

use crate::{
    WaveSink,
    screens::{curve, dialog_button, row_shell, tile_icon, toggle},
    ui::*,
};

use super::Dialog;

pub(super) fn hardware_fx(config: &Value, cx: &Context<WaveSink>) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .p_2()
        .rounded(px(12.))
        .border_1()
        .border_color(color(BORDER))
        .bg(color(SURFACE));
    for (key, title, subtitle, mark, sliders) in [
        (
            "gate_enabled",
            "Noise gate",
            "Cuts noise between sounds",
            IconName::AudioLines,
            &[(
                "gate_threshold_db",
                "Threshold",
                -80.,
                -10.,
                1.,
                -40.,
                " dB",
            )][..],
        ),
        (
            "compressor_enabled",
            "Compressor",
            "Evens loud peaks and quiet sound",
            IconName::Minimize2,
            &[
                (
                    "compressor_threshold_db",
                    "Threshold",
                    -60.,
                    0.,
                    1.,
                    -18.,
                    " dB",
                ),
                ("compressor_ratio", "Ratio", 1., 10., 0.5, 3., ":1"),
            ],
        ),
        (
            "limiter_enabled",
            "Limiter",
            "Hard ceiling to prevent clipping",
            IconName::Minimize2,
            &[("limiter_ceiling_db", "Ceiling", -12., 0., 0.5, -1., " dB")],
        ),
    ] {
        let on = config[key].as_bool().unwrap_or_default();
        card = card.child(
            row_shell(title, subtitle, tile_icon(mark).bg(color(ACTIVE)))
                .child(process_toggle(key, on, cx)),
        );
        if on {
            card = card.children(sliders.iter().map(
                |&(key, name, min, max, step, default, unit)| {
                    process_slider(
                        key,
                        name,
                        config[key].as_f64().unwrap_or(default),
                        min..=max,
                        step,
                        default,
                        unit,
                        cx,
                    )
                    .ml(px(64.))
                    .mr(px(14.))
                    .pl(px(14.))
                    .border_l_2()
                    .border_color(color(BORDER))
                },
            ));
        }
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(label(
            "Settings save per input and apply live.",
            13.,
            SECONDARY,
        ))
        .child(card)
        .child(
            div().flex().justify_end().mt_2().child(
                dialog_button("close-fx", "Done", true)
                    .size(ControlSize::Lg)
                    .on_click(cx.listener(|app, _, window, cx| app.dismiss_dialog(window, cx))),
            ),
        )
}

pub(super) fn equalizer(
    id: &str,
    config: &Value,
    app: &WaveSink,
    window: &mut Window,
    cx: &mut Context<WaveSink>,
) -> Div {
    let selected = app.eq_band;
    let mut eq: crate::equalizer::EqConfig =
        serde_json::from_value(config.clone()).unwrap_or_default();
    eq.clamp_ranges();
    let mut body = div().flex().flex_col().gap_3()
        .child(
            div().flex().items_center().gap_2()
                .child(process_toggle("enabled", eq.enabled, cx))
                .child(label(if eq.enabled { "On" } else { "Off" }, 13., SECONDARY))
                .child(div().flex_1())
                .child(eq_presets(&eq, app, cx))
                .child(icon_button("eq-reset", IconName::RotateCcw, "Reset EQ", 32., FG)
                    .bg(color(MAIN))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.eq_band = 0;
                        app.change_processing(|config| {
                            *config = json!(crate::equalizer::EqConfig {
                                enabled: config["enabled"].as_bool().unwrap_or(false),
                                ..Default::default()
                            });
                        });
                        cx.notify();
                    }))),
        )
        .child(curve::curve(eq.clone(), selected, cx))
        .child(label("Drag a point to move it · scroll over it to widen or narrow · double-click to flatten",
            12., MUTED).text_center())
        .child(process_slider("preamp_db", "Preamp", eq.preamp_db.into(), -24. ..=24.,
            0.5, 0., " dB", cx).mb_2());
    let mut rows = div()
        .id("eq-bands")
        .max_h(px(202.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1();
    const KINDS: [(&str, &str); 5] = [
        ("peaking", "Peak"),
        ("low_shelf", "Low shelf"),
        ("high_shelf", "High shelf"),
        ("low_pass", "Low pass"),
        ("high_pass", "High pass"),
    ];
    for (index, band) in eq.bands.iter().enumerate() {
        use crate::equalizer::EqBandKind::*;
        let pass = matches!(band.kind, LowPass | HighPass);
        let shelf = matches!(band.kind, LowShelf | HighShelf);
        let kind = match band.kind {
            Peaking => "peaking",
            LowShelf => "low_shelf",
            HighShelf => "high_shelf",
            LowPass => "low_pass",
            HighPass => "high_pass",
        };
        let weak = cx.weak_entity();
        rows = rows.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(if index == selected {
                    color(BORDER)
                } else {
                    gpui::transparent_black()
                })
                .when(index == selected, |row| row.bg(color(HOVER)))
                .child(
                    div()
                        .size(px(8.))
                        .rounded_full()
                        .bg(gpui::rgb(curve::band_color(index))),
                )
                .child(
                    div().w(px(104.)).flex_shrink_0().child(
                        Select::new(
                            ("band-kind", index),
                            KINDS.map(|(value, label)| Choice::new(value, label)),
                        )
                        .size(ControlSize::Sm)
                        .label(format!("Band {} type", index + 1))
                        .selected(kind)
                        .on_change(move |kind, _, cx| {
                            let _ = weak.update(cx, |app, cx| {
                                app.eq_band = index;
                                app.change_processing(|config| {
                                    config["bands"][index]["kind"] = json!(kind.as_ref())
                                });
                                cx.notify();
                            });
                        }),
                    ),
                )
                .child(band_number(
                    id,
                    index,
                    "freq_hz",
                    "Hz",
                    band.freq_hz.into(),
                    (20., 20000.),
                    false,
                    window,
                    cx,
                ))
                .child(band_number(
                    id,
                    index,
                    "gain_db",
                    "dB",
                    band.gain_db.into(),
                    (-24., 24.),
                    pass,
                    window,
                    cx,
                ))
                .child(band_number(
                    id,
                    index,
                    "q",
                    if shelf { "Slope" } else { "Q" },
                    band.q.into(),
                    (0.1, 10.),
                    false,
                    window,
                    cx,
                ))
                .child(div().flex_1())
                .when(eq.bands.len() > 1, |row| {
                    row.child(
                        icon_button(
                            format!("remove-band:{index}"),
                            IconName::X,
                            "Remove band",
                            22.,
                            SECONDARY,
                        )
                        .bg(gpui::transparent_black())
                        .border_0()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(Dialog::Processing { config, .. }) = &app.dialog
                                && let Some(bands) = config["bands"].as_array()
                            {
                                app.eq_band = (app.eq_band - usize::from(index < app.eq_band))
                                    .min(bands.len().saturating_sub(2));
                            }
                            app.change_processing(|config| {
                                if let Some(bands) = config["bands"].as_array_mut() {
                                    bands.remove(index);
                                }
                            });
                            cx.notify();
                        })),
                    )
                }),
        );
    }
    body = body.child(rows);
    if eq.bands.len() < crate::equalizer::MAX_EQ_BANDS {
        let index = eq.bands.len();
        body = body.child(
            button("add-band", "Add band")
                .self_start()
                .px_3()
                .h(px(31.))
                .flex()
                .items_center()
                .gap_1()
                .border_1()
                .border_dashed()
                .border_color(color(BORDER))
                .rounded_md()
                .child(icon(IconName::Plus, 14., SECONDARY))
                .child(label("Add band", 12., SECONDARY))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.eq_band = index;
                    app.change_processing(|config| {
                        if let Some(bands) = config["bands"].as_array_mut() {
                            bands.push(json!({"kind":"peaking","freq_hz":1000,"gain_db":0,"q":1}));
                        }
                    });
                    cx.notify();
                })),
        );
    }
    body
}

fn eq_presets(eq: &crate::equalizer::EqConfig, app: &WaveSink, cx: &Context<WaveSink>) -> Popover {
    let presets: Vec<_> = app
        .replies
        .get("get_eq_presets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let mut preset = entry["preset"].clone();
            let name = preset["name"].as_str()?.to_owned();
            preset["enabled"] = json!(true);
            Some((
                name,
                serde_json::from_value::<crate::equalizer::EqConfig>(preset).ok()?,
            ))
        })
        .collect();
    let active = presets
        .iter()
        .find(|(_, preset)| preset.preamp_db == eq.preamp_db && preset.bands == eq.bands)
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| {
            let flat = crate::equalizer::EqConfig::default();
            if eq.preamp_db == flat.preamp_db && eq.bands == flat.bands {
                "Flat".into()
            } else {
                "Custom".into()
            }
        });
    let weak = cx.weak_entity();
    Popover::with_opener(
        "eq-presets",
        move |toggle| {
            button("eq-preset-menu", format!("EQ preset: {active}"))
                .h(px(34.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(color(BORDER))
                .bg(color(MAIN))
                .child(icon(IconName::Copy, 14., FG))
                .child(label(active, 13., FG))
                .child(icon(IconName::ChevronDown, 14., MUTED))
                .on_click(move |_, window, cx| toggle(window, cx))
        },
        move |close, _, _| {
            div()
                .id("eq-preset-list")
                .w(px(234.))
                .max_h(px(300.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .when(presets.is_empty(), |list| {
                    list.child(label("No presets available", 12., MUTED))
                })
                .children(presets.into_iter().map(|(name, preset)| {
                    let (weak, close) = (weak.clone(), close.clone());
                    text_button(format!("eq-preset:{name}"), name)
                        .justify_start()
                        .on_click(move |_, window, cx| {
                            close(window, cx);
                            let _ = weak.update(cx, |app, cx| {
                                app.eq_band = 0;
                                app.change_processing(|config| *config = json!(preset));
                                cx.notify();
                            });
                        })
                }))
        },
    )
}

fn band_number(
    id: &str,
    index: usize,
    key: &'static str,
    name: &'static str,
    value: f64,
    (min, max): (f64, f64),
    disabled: bool,
    window: &mut Window,
    cx: &mut Context<WaveSink>,
) -> Div {
    let shown = if key == "freq_hz" {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    let weak = cx.weak_entity();
    let field = window.use_keyed_state(format!("eq:{id}:{index}:{key}"), cx, |window, cx| {
        let mut field = TextInput::new(window, cx).label(format!("Band {} {name}", index + 1));
        field.set_text(shown.clone(), cx);
        cx.subscribe(&cx.entity(), move |field, _, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Blur | InputEvent::Submit) {
                return;
            }
            let value = field
                .text()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite());
            let _ = weak.update(cx, |app, cx| {
                if let Some(value) = value {
                    let value = value.clamp(min, max);
                    app.change_processing(|config| {
                        if let Some(band) = config["bands"].get_mut(index) {
                            band[key] = json!(value);
                        }
                    });
                }
                cx.notify();
            });
        })
        .detach();
        field
    });
    if field.read(cx).is_disabled() != disabled
        || (!field.read(cx).focus().is_focused(window) && field.read(cx).text() != shown)
    {
        field.update(cx, |field, cx| {
            if field.is_disabled() != disabled {
                field.set_disabled(disabled, cx);
            }
            if !field.focus().is_focused(window) && field.text() != shown {
                field.set_text(shown, cx);
            }
        });
    }
    div()
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .child(label(name, 10., SECONDARY))
        .child(
            div()
                .w(px(62.))
                .child(TextField::new(&field).size(ControlSize::Sm)),
        )
}

fn process_toggle(key: &'static str, on: bool, cx: &Context<WaveSink>) -> impl IntoElement {
    toggle(
        key,
        on,
        cx.listener(move |app, _, _, cx| {
            app.change_processing(|config| config[key] = json!(!on));
            cx.notify();
        }),
    )
}

fn process_slider(
    key: &'static str,
    name: &'static str,
    value: f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    default: f64,
    unit: &'static str,
    cx: &Context<WaveSink>,
) -> Div {
    let (min, max) = (*range.start(), *range.end());
    let position = |value: f64| gpui::relative(((value - min) / (max - min)).clamp(0., 1.) as f32);
    let percent = position(value);
    let weak = cx.weak_entity();
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(27.))
        .child(
            label(name.to_uppercase(), 12., SECONDARY)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .w(px(76.)),
        )
        .child(
            div()
                .id((gpui::ElementId::from(key), "track"))
                .relative()
                .h(px(20.))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .absolute()
                        .top(px(7.))
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(color(ACTIVE))
                        .child(div().w(percent).h_full().rounded_full().bg(color(ACCENT))),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .left(position(default))
                        .ml(px(-1.))
                        .w(px(2.))
                        .h(px(12.))
                        .rounded_full()
                        .bg(tint(MUTED, 0.55)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .left(percent)
                        .ml(px(-7.))
                        .size(px(14.))
                        .rounded_full()
                        .bg(color(FG)),
                )
                .child(
                    div().relative().size_full().opacity(0.).child(
                        Slider::new(key, value)
                            .label(name)
                            .range(min, max)
                            .step(step)
                            .on_change(move |value, _, cx| {
                                let _ = weak.update(cx, |app, cx| {
                                    app.change_processing(|config| config[key] = json!(value));
                                    cx.notify();
                                });
                            }),
                    ),
                )
                .on_click(cx.listener(move |app, event: &gpui::ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        app.change_processing(|config| config[key] = json!(default));
                        cx.notify();
                    }
                })),
        )
        .child(
            label(format!("{value}{unit}"), 12., SECONDARY)
                .w(px(64.))
                .text_right(),
        )
}
