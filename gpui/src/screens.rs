use gpui::prelude::*;
mod curve;
mod dialogs;

pub use dialogs::{Dialog, NameField};

use ely_gpui_component::{
    buttons::{Button, ButtonVariant},
    forms::{Choice, Input as TextField, InputEvent, Select, TextInput},
    overlays::Popover,
    primitives::Tooltip,
    theme::ControlSize,
};
use gpui::{
    App, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use serde_json::json;
use std::{collections::BTreeSet, path::PathBuf};

use crate::{
    WaveSink,
    audio::{AudioApp, Input, Mix},
    board::{self, Meter, Source, pinned, reveal},
    ui::*,
};

/// The matrix starts this far into its scroll area.
const EDGE_X: f32 = 24.;
const EDGE_Y: f32 = 20.;
const GAP: f32 = 8.;
const HEADER: f32 = 70.;
const ROW: f32 = 48.;
/// The narrowest an input strip can be and still show its name.
const STRIP: f32 = 320.;

struct StripDrag {
    id: String,
    mix: bool,
}

impl WaveSink {
    fn reorder(&mut self, drag: &StripDrag, target: &str, mix: bool) {
        if drag.mix != mix || drag.id == target {
            return;
        }
        let mut order: Vec<_> = if mix {
            self.desktop
                .mixer
                .mixes
                .iter()
                .map(|item| item.id.clone())
                .collect()
        } else {
            self.desktop
                .mixer
                .inputs
                .iter()
                .map(|item| item.id.clone())
                .collect()
        };
        let Some(from) = order.iter().position(|id| id == &drag.id) else {
            return;
        };
        let Some(to) = order.iter().position(|id| id == target) else {
            return;
        };
        let item = order.remove(from);
        order.insert(to, item);
        self.edit(
            if mix {
                "reorder_mixes"
            } else {
                "reorder_inputs"
            },
            json!({"order":order}),
        );
    }

    pub fn mixer(&self, width: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let model = &self.desktop.mixer;
        let count = model.mixes.len();
        let available =
            (width - 76. - 48. - 52. - GAP * (count + 1) as f32).max(STRIP + 188. * count as f32);
        let source_width = (available * 1.25 / (count as f32 + 1.25))
            .clamp(STRIP, available - 188. * count as f32);
        let mix_width = if count == 0 {
            188.
        } else {
            (available - source_width) / count as f32
        };
        // Everything left of the sends and above the strips stays in view.
        let column = source_width + GAP;
        let inset = (EDGE_X + column - GAP / 2., EDGE_Y + HEADER + GAP / 2.);
        let board_width = available + 52. + GAP * (count + 1) as f32;
        let board_height = HEADER + GAP + (ROW + GAP) * model.inputs.len() as f32 + ROW;
        let scrolled = self.scroll.offset();
        let (over_x, over_y) = (scrolled.x < px(0.), scrolled.y < px(0.));
        let backing = |shown: bool, width: f32, height: f32| {
            div()
                .absolute()
                .left(px(-EDGE_X))
                .top(px(-EDGE_Y))
                .w(px(width))
                .h(px(height))
                .block_mouse_except_scroll()
                .when(shown, |back| back.bg(color(MAIN)))
        };

        let sends = div()
            .absolute()
            .left(px(column))
            .top(px(HEADER + GAP))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(model.inputs.iter().enumerate().map(|(row, input)| {
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(model.mixes.iter().enumerate().map(|(index, mix)| {
                        let cell = self.send_cell(input, mix, mix_width, inset, cx);
                        let key = format!("{}:{}:send", input.id, mix.id);
                        let left = EDGE_X + column + (mix_width + GAP) * index as f32;
                        cell.on_key_up(cx.listener(move |app, _, _, cx| {
                            board::focus(&app.board, Some(&key), cx);
                            app.show_cell(Some((left, mix_width)), Some(row), column, cx);
                        }))
                    }))
            }));
        let header = div()
            .absolute()
            .left(px(column))
            .top_0()
            .flex()
            .gap(px(GAP))
            .child(backing(over_y, board_width, EDGE_Y + HEADER + GAP / 2.))
            .children(model.mixes.iter().enumerate().map(|(index, mix)| {
                let key = format!("{}:mix-gain", mix.id);
                let left = EDGE_X + column + (mix_width + GAP) * index as f32;
                div()
                    .relative()
                    .child(self.mix_header(mix, mix_width, inset.0, cx))
                    .on_key_up(cx.listener(move |app, _, _, cx| {
                        board::focus(&app.board, Some(&key), cx);
                        app.show_cell(Some((left, mix_width)), None, column, cx);
                    }))
            }))
            .child(
                icon_button("add-mix", IconName::Plus, "Add mix", 52., MUTED)
                    .relative()
                    .h(px(HEADER))
                    .border_1()
                    .border_dashed()
                    .border_color(color(BORDER))
                    .bg(color(MAIN))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.open_dialog(Dialog::NewMix, "", window, cx)
                    })),
            );
        let strips = div()
            .absolute()
            .left_0()
            .top(px(HEADER + GAP))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(backing(
                over_x,
                EDGE_X + column - GAP / 2.,
                EDGE_Y + board_height,
            ))
            .children(model.inputs.iter().enumerate().map(|(row, input)| {
                let key = format!("{}:gain", input.id);
                div()
                    .relative()
                    .child(self.input_strip(input, source_width, inset.1, cx))
                    .on_key_up(cx.listener(move |app, _, _, cx| {
                        board::focus(&app.board, Some(&key), cx);
                        app.show_cell(None, Some(row), column, cx);
                    }))
            }))
            .child(
                button("add-input", "Add input")
                    .relative()
                    .w(px(source_width))
                    .h(px(ROW))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_1()
                    .border_dashed()
                    .border_color(color(BORDER))
                    .rounded(px(9.))
                    .bg(color(MAIN))
                    .child(icon(IconName::Plus, 18., ACCENT_FG))
                    .child(label("Add input", 11., SECONDARY))
                    .child(div().flex_1())
                    .child(label("Software or hardware", 9., MUTED))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.open_dialog(Dialog::new_input(), "", window, cx)
                    })),
            );
        let corner = div()
            .absolute()
            .left_0()
            .top_0()
            .child(backing(
                over_x || over_y,
                EDGE_X + column - GAP / 2.,
                EDGE_Y + HEADER + GAP / 2.,
            ))
            .child(
                div()
                    .relative()
                    .w(px(source_width))
                    .h(px(HEADER))
                    .flex()
                    .items_center()
                    .px_3()
                    .child(label("MIXER", 18., ACCENT_FG).font_weight(FontWeight::BOLD)),
            );

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(dot_grid())
            .child(
                div()
                    .id("mixer-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(EDGE_X))
                    .pt(px(EDGE_Y))
                    .pb(px(28.))
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .w(px(board_width))
                            .h(px(board_height))
                            .child(sends)
                            .child(pinned(strips, &self.scroll, true, false))
                            .child(pinned(header, &self.scroll, false, true))
                            .child(pinned(corner, &self.scroll, true, true)),
                    ),
            )
    }

    /// Scroll a cell reached by keyboard out from under the pinned edges.
    fn show_cell(
        &self,
        across: Option<(f32, f32)>,
        row: Option<usize>,
        column: f32,
        cx: &mut Context<Self>,
    ) {
        let view = self.scroll.bounds().size;
        let old = self.scroll.offset();
        let mut offset = old;
        if let Some((left, width)) = across {
            let pin = EDGE_X + column;
            offset.x = px(reveal(offset.x.into(), left, width, pin, view.width.into()));
        }
        if let Some(row) = row {
            let pin = EDGE_Y + HEADER + GAP;
            let top = pin + (ROW + GAP) * row as f32;
            offset.y = px(reveal(offset.y.into(), top, ROW, pin, view.height.into()));
        }
        if offset != old {
            self.scroll.set_offset(offset);
            cx.notify();
        }
    }

    fn mix_header(
        &self,
        mix: &Mix,
        width: f32,
        inset: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = mix.id.clone();
        let edit = mix.clone();
        let (outputs, missing) = self.mix_outputs(&id);
        let issue = self.desktop.mix_issues.contains_key(&id);
        // A mix without outputs is for recording: nothing to report.
        let status = if issue {
            Some("Setup failed · open to retry".to_owned())
        } else {
            let connected = format!("{outputs} Output{}", if outputs == 1 { "" } else { "s" });
            match (outputs, missing) {
                (0, 0) => None,
                (_, 0) => Some(connected),
                (0, _) => Some(format!("{missing} disconnected")),
                _ => Some(format!("{outputs} of {} connected", outputs + missing)),
            }
        };
        let key = format!("{id}:mix-gain");
        let gain = self.gain(&key, mix.volume);
        let tint_name = if mix.muted {
            Some("gray")
        } else {
            mix.icon_color.as_deref()
        };
        let muted = mix.muted;
        let mute_id = id.clone();
        card(width, 70., SURFACE)
            .id(format!("{id}:strip"))
            .on_drop(cx.listener({
                let id = id.clone();
                move |app, drag: &StripDrag, _, _| app.reorder(drag, &id, true)
            }))
            .opacity(if muted { 0.56 } else { 1. })
            .relative()
            .flex()
            .flex_col()
            .px(px(9.))
            .py(px(7.))
            .gap(px(3.))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(5.))
                    .right(px(5.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(color(channel_color(tint_name))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        button(format!("{id}:edit"), format!("Edit {}", mix.label))
                            .rounded(px(8.))
                            .on_drag(
                                StripDrag {
                                    id: id.clone(),
                                    mix: true,
                                },
                                |_, _, _, cx| cx.new(|_| gpui::EmptyView),
                            )
                            .child(chip(
                                mix.icon.as_deref(),
                                tint_name,
                                34.,
                                IconName::AudioLines,
                            ))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.open_dialog(
                                    Dialog::edit_mix(&edit, &app.desktop),
                                    &edit.label,
                                    window,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                label(mix.label.clone(), 11., FG)
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .when_some(status, |body, status| {
                                let shade = if issue {
                                    DANGER
                                } else if missing > 0 {
                                    WARNING
                                } else {
                                    MUTED
                                };
                                body.child(label(status, 10., shade).truncate())
                            }),
                    )
                    .child(
                        icon_button(
                            format!("{id}:mute"),
                            volume_icon(muted),
                            if muted { "Unmute mix" } else { "Mute mix" },
                            24.,
                            SECONDARY,
                        )
                        .bg(gpui::transparent_black())
                        .border_0()
                        .on_click(cx.listener(move |app, _, _, _| {
                            app.send("set_mix_mute", json!({"mix":mute_id}));
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        fader(
                            &self.board,
                            Meter {
                                key: key.clone(),
                                title: format!("{} mix volume", mix.label),
                                source: Source::Mix(id.clone()),
                                scale: if muted { 0. } else { 1. },
                                gain,
                                send: false,
                                peak_name: "peak",
                                opacity: if muted { 0.56 } else { 1. },
                                inset: (inset, 0.),
                            },
                            format!("{} mix volume", mix.label),
                            false,
                            {
                                let weak = cx.weak_entity();
                                move |volume, _, cx| {
                                    let _ = weak.update(cx, |app, cx| {
                                        let volume = volume as u8;
                                        let params = json!({"mix":id,"volume":volume});
                                        app.drag(&key, volume, "set_mix_volume", params);
                                        cx.notify();
                                    });
                                }
                            },
                        )
                        .flex_1(),
                    )
                    .child(
                        label(volume(gain, self.desktop.mixer.meter_pro), 10., MUTED)
                            .min_w(px(34.))
                            .text_right(),
                    ),
            )
    }

    fn input_strip(
        &self,
        input: &Input,
        width: f32,
        inset: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = format!("{}:gain", input.id);
        let gain = self.gain(&key, input.volume);
        let id = input.id.clone();
        let edit = input.clone();
        let process = input.clone();
        let hardware = input.kind == "hardware";
        let muted = input.muted;
        let solo = self.desktop.mixer.solo.as_ref() == Some(&id);
        let solo_id = id.clone();
        let mute_id = id.clone();
        card(width, 48., HOVER)
            .id(format!("{id}:strip"))
            .on_drop(cx.listener({
                let id = id.clone();
                move |app, drag: &StripDrag, _, _| app.reorder(drag, &id, false)
            }))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(7.))
            .pr(px(11.))
            .opacity(if muted { 0.55 } else { 1. })
            .child(
                button(format!("{id}:edit"), format!("Edit {}", input.label))
                    .rounded(px(8.))
                    .on_drag(
                        StripDrag {
                            id: id.clone(),
                            mix: false,
                        },
                        |_, _, _, cx| cx.new(|_| gpui::EmptyView),
                    )
                    .flex_shrink_0()
                    .when(solo, |button| button.border_2().border_color(color(ONLINE)))
                    .child(chip(
                        input.icon.as_deref(),
                        input.icon_color.as_deref().or(Some("blue")),
                        35.,
                        if hardware {
                            IconName::Mic
                        } else {
                            IconName::AudioLines
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, _, _, _| {
                            app.send("toggle_solo", json!({"input":solo_id}));
                        }),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.open_dialog(
                            Dialog::edit_input(&edit, &app.desktop),
                            &edit.label,
                            window,
                            cx,
                        )
                    })),
            )
            .child(
                label(input.label.clone(), 12., FG)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                button(
                    format!("{id}:solo"),
                    if solo {
                        format!("Exit solo of {}", input.label)
                    } else {
                        format!("Solo {}", input.label)
                    },
                )
                .size(px(25.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(color(if solo { ONLINE } else { EDGE }))
                .bg(color(ACTIVE))
                .child(
                    // Filled here, above the button's own hover shade.
                    label("S", 12., if solo { MAIN } else { SECONDARY })
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .when(solo, |mark| mark.bg(color(ONLINE)))
                        .font_weight(FontWeight::BOLD),
                )
                .tooltip(Tooltip::text(if solo {
                    "Exit solo and bring the other inputs back"
                } else {
                    "Solo: unmute this input and mute the others, in every mix"
                }))
                .on_click(cx.listener({
                    let id = id.clone();
                    move |app, _, _, _| {
                        app.send("toggle_solo", json!({"input":id}));
                    }
                })),
            )
            .child(
                icon_button(
                    format!("{id}:mute"),
                    volume_icon(muted),
                    if muted { "Unmute input" } else { "Mute input" },
                    25.,
                    SECONDARY,
                )
                .border_0()
                .on_click(cx.listener(move |app, _, _, _| {
                    app.send("set_input_mute", json!({"input":mute_id}));
                })),
            )
            .child(
                fader(
                    &self.board,
                    Meter {
                        key: key.clone(),
                        title: format!("{} source volume", input.label),
                        source: Source::Input(id.clone()),
                        scale: if muted { 0. } else { 1. },
                        gain,
                        // A hardware level multiplies its sends directly.
                        send: hardware,
                        peak_name: if hardware {
                            "peak before level"
                        } else {
                            "peak"
                        },
                        opacity: if muted { 0.55 } else { 1. },
                        inset: (0., inset),
                    },
                    format!("{} source volume", input.label),
                    false,
                    {
                        let weak = cx.weak_entity();
                        let id = id.clone();
                        move |volume, _, cx| {
                            let _ = weak.update(cx, |app, cx| {
                                let volume = volume as u8;
                                let params = json!({"input":id,"volume":volume});
                                app.drag(&key, volume, "set_input_volume", params);
                                cx.notify();
                            });
                        }
                    },
                )
                .w(px(64.))
                .flex_shrink_0(),
            )
            .child(
                icon_button(
                    format!("{id}:process"),
                    IconName::SlidersHorizontal,
                    if hardware { "Audio FX" } else { "Equalizer" },
                    25.,
                    ACCENT_FG,
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.open_dialog(Dialog::processing(&process, &app.desktop), "", window, cx)
                })),
            )
    }

    fn send_cell(
        &self,
        input: &Input,
        mix: &Mix,
        width: f32,
        inset: (f32, f32),
        cx: &Context<Self>,
    ) -> Div {
        let cell = input.routes.get(&mix.id).cloned().unwrap_or_default();
        let key = format!("{}:{}", input.id, mix.id);
        let enabled = cell.enabled;
        let muted = cell.muted;
        let (input_id, mix_id) = (input.id.clone(), mix.id.clone());
        let (gain_input, gain_mix) = (input_id.clone(), mix_id.clone());
        let (mute_input, mute_mix) = (input_id.clone(), mix_id.clone());
        let fader_key = format!("{key}:send");
        let gain = self.gain(&fader_key, cell.send);
        // The engine multiplies the sound by the send. Hardware meters read
        // before the input's own level, which the send then also carries.
        let scale = if !enabled || muted || input.muted {
            0.
        } else if input.kind == "hardware" {
            let level = self.gain(&format!("{}:gain", input.id), input.volume);
            f32::from(gain) / 100. * f32::from(level) / 100.
        } else {
            f32::from(gain) / 100.
        };
        card(width, 48., if enabled { SURFACE } else { MAIN })
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(9.))
            .child(
                icon_button(
                    format!("{key}:toggle"),
                    if enabled {
                        IconName::Check
                    } else {
                        IconName::Plus
                    },
                    if enabled { "Remove route" } else { "Add route" },
                    23.,
                    ACCENT_FG,
                )
                .on_click(cx.listener(move |app, _, _, _| {
                    app.send(
                        "toggle_route",
                        json!({"input":input_id,"mix":mix_id,"field":"enabled"}),
                    );
                })),
            )
            .child(
                fader(
                    &self.board,
                    Meter {
                        key: fader_key.clone(),
                        title: format!("{} → {}", input.label, mix.label),
                        source: Source::Input(input.id.clone()),
                        scale,
                        gain,
                        send: true,
                        peak_name: "est. peak",
                        opacity: if enabled { 1. } else { 0.1 },
                        inset,
                    },
                    format!("{} to {} send level", input.label, mix.label),
                    !enabled,
                    {
                        let weak = cx.weak_entity();
                        move |send, _, cx| {
                            let _ = weak.update(cx, |app, cx| {
                                let send = send as u8;
                                let params = json!({"input":gain_input,"mix":gain_mix,"send":send});
                                app.drag(&fader_key, send, "set_route", params);
                                cx.notify();
                            });
                        }
                    },
                )
                .flex_1(),
            )
            .child(
                icon_button(
                    format!("{key}:mute"),
                    volume_icon(muted),
                    if muted { "Unmute route" } else { "Mute route" },
                    23.,
                    if muted { MAIN } else { ACCENT_FG },
                )
                .when(muted, |button| {
                    button.bg(color(DANGER)).border_color(color(DANGER))
                })
                .when(!enabled, |button| {
                    button.opacity(0.1).tab_index(-1).cursor_default()
                })
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |app, _, _, _| {
                        app.send(
                            "toggle_route",
                            json!({"input":mute_input,"mix":mute_mix,"field":"muted"}),
                        );
                    }))
                }),
            )
    }

    /// A mix's saved outputs that are switched on: connected, and missing.
    fn mix_outputs(&self, id: &str) -> (usize, usize) {
        let mixes = &self.desktop.routing.mixes;
        let on = mixes
            .iter()
            .filter(|mix| mix.id == id)
            .flat_map(|mix| &mix.output_bindings)
            .filter(|binding| binding.enabled);
        let (here, gone): (Vec<_>, Vec<_>) = on.partition(|binding| {
            let outputs = &self.desktop.outputs;
            binding.device == "@default" || outputs.iter().any(|o| o.name == binding.device)
        });
        (here.len(), gone.len())
    }

    /// What a channel is called, for an app that plays on it.
    fn channel_name(&self, id: Option<&str>) -> String {
        let inputs = &self.desktop.mixer.inputs;
        id.map_or("the default output".into(), |id| {
            inputs
                .iter()
                .find(|input| input.id == id)
                .map_or(id, |input| &input.label)
                .to_owned()
        })
    }

    pub fn apps(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut groups = Vec::new();
        let mut seen = BTreeSet::new();
        for input in &self.desktop.mixer.inputs {
            let rows: Vec<_> = self
                .desktop
                .apps
                .iter()
                .filter(|app| app.assigned_sink.as_deref() == Some(&input.id))
                .filter(|app| {
                    seen.insert((&app.match_prop, &app.match_value, app.assigned_sink.clone()))
                })
                .map(|app| self.app_row(app, cx))
                .collect();
            if !rows.is_empty() {
                groups.push(section(format!("{} · {}", input.label, rows.len()), rows));
            }
        }
        let unrouted: Vec<_> = self
            .desktop
            .apps
            .iter()
            .filter(|app| app.assigned_sink.is_none())
            .filter(|app| seen.insert((&app.match_prop, &app.match_value, None)))
            .map(|app| self.app_row(app, cx))
            .collect();
        if !unrouted.is_empty() {
            groups.push(section(format!("Unrouted · {}", unrouted.len()), unrouted));
        }
        let live: BTreeSet<_> = self
            .desktop
            .apps
            .iter()
            .map(|app| (&app.match_prop, &app.match_value))
            .collect();
        let inactive: Vec<_> = self
            .desktop
            .history
            .iter()
            .filter(|app| !app.ignored && !live.contains(&(&app.match_prop, &app.match_value)))
            .map(|app| self.app_row(app, cx))
            .collect();
        if !inactive.is_empty() {
            groups.push(section(
                format!("Not running · {}", inactive.len()),
                inactive,
            ));
        }
        let ignored: Vec<_> = self
            .desktop
            .history
            .iter()
            .filter(|app| app.ignored)
            .map(|app| self.app_row(app, cx))
            .collect();
        let ignored_count = ignored.len();
        column_screen(
            "Applications",
            "Route each app's audio to a channel",
            "apps-scroll",
            div()
                .flex()
                .flex_col()
                .gap_5()
                .when(self.desktop.apps.is_empty(), |body| {
                    body.child(
                        label("No apps are playing audio.", 13., MUTED)
                            .p_6()
                            .text_center(),
                    )
                })
                .children(groups)
                .when(ignored_count > 0, |body| {
                    body.child(
                        text_button("ignored", format!("{} ignored apps", ignored_count)).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.show_ignored = !app.show_ignored;
                                cx.notify();
                            }),
                        ),
                    )
                })
                .when(self.show_ignored && ignored_count > 0, |body| {
                    body.child(section("Ignored", ignored))
                }),
        )
    }

    fn app_row(&self, app: &AudioApp, cx: &Context<Self>) -> Div {
        let id = format!(
            "{}:{}:{:?}",
            app.match_prop, app.match_value, app.assigned_sink
        );
        let menu = app.clone();
        let manage = app.clone();
        let siblings: Vec<_> = self
            .desktop
            .apps
            .iter()
            .filter(|item| item.match_prop == app.match_prop && item.match_value == app.match_value)
            .collect();
        let streams: Vec<_> = siblings
            .iter()
            .filter(|item| item.assigned_sink == app.assigned_sink)
            .filter_map(|item| item.index)
            .collect();
        let failure = self
            .desktop
            .route_failures
            .iter()
            .find(|failure| streams.contains(&failure.index))
            .cloned();
        let retry = app.clone();
        let active = siblings
            .iter()
            .any(|item| item.assigned_sink == app.assigned_sink && item.active);
        let title = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .when(app.index.is_some(), |title| {
                title.child(
                    div()
                        .w(px(14.))
                        .h(px(12.))
                        .flex_shrink_0()
                        .flex()
                        .items_end()
                        .gap(px(2.))
                        .children([5., 10., 7.].map(|height| {
                            div()
                                .w(px(3.))
                                .h(px(if active { height } else { 3. }))
                                .rounded(px(1.))
                                .bg(if active {
                                    color(ONLINE)
                                } else {
                                    tint(MUTED, 0.45)
                                })
                        })),
                )
            })
            .child(label(app.label(), 15., FG).truncate())
            .when_some(
                app.alias.as_ref().map(|_| app.display_name.clone()),
                |title, original| {
                    title.child(
                        label(original, 10., MUTED)
                            .px_2()
                            .rounded_full()
                            .bg(color(BORDER))
                            .truncate(),
                    )
                },
            );
        let detail = if let Some(seen) = app.last_seen.filter(|_| app.index.is_none()) {
            Some(format!("last seen {}", relative_time(seen)))
        } else if streams.len() < siblings.len() {
            Some(format!("{} of {} streams", streams.len(), siblings.len()))
        } else if streams.len() > 1 {
            Some(format!("{} streams", streams.len()))
        } else {
            None
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .p_3()
            .rounded(px(10.))
            .hover(|style| style.bg(color(HOVER)))
            .child(app_image(app, 40.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .when_some(detail, |row, detail| row.child(label(detail, 12., MUTED)))
                    .when_some(failure.as_ref(), |row, failure| {
                        let text = format!(
                            "Playing on {}, not {}. {}",
                            self.channel_name(app.assigned_sink.as_deref()),
                            self.channel_name(Some(&failure.target)),
                            if failure.retrying {
                                "Trying again…"
                            } else {
                                &failure.error
                            },
                        );
                        row.child(label(text, 12., WARNING))
                    }),
            )
            .when_some(
                failure.filter(|failure| !failure.retrying),
                |row, failure| {
                    row.child(
                        text_button(format!("{id}:retry"), "Retry").on_click(cx.listener(
                            move |app, _, _, _| {
                                app.edit(
                                    "route_app",
                                    json!({
                                        "index":failure.index, "prop":retry.match_prop,
                                        "value":retry.match_value, "sink":failure.target,
                                    }),
                                );
                            },
                        )),
                    )
                },
            )
            .when_some(app.index.zip(app.volume_percent), |row, (_, gain)| {
                let key = format!("{id}:volume");
                let gain = self.gain(&key, gain);
                row.child(
                    div()
                        .w(px(180.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            app_fader(
                                format!("{id}:volume"),
                                format!("{} volume", app.label()),
                                gain,
                                {
                                    let weak = cx.weak_entity();
                                    move |volume, _, cx| {
                                        let _ = weak.update(cx, |app, cx| {
                                            let volume = volume as u8;
                                            app.drag(
                                                &key,
                                                volume,
                                                "desktop",
                                                json!({
                                                    "action":"set_app_volume",
                                                    "indices":streams, "volume":volume,
                                                }),
                                            );
                                            cx.notify();
                                        });
                                    }
                                },
                            )
                            .flex_1(),
                        )
                        .child(label(
                            volume(gain, self.desktop.mixer.meter_pro),
                            10.,
                            MUTED,
                        )),
                )
            })
            .when(!app.ignored, |row| {
                let options = std::iter::once(Choice::new("", "Unassigned")).chain(
                    self.desktop
                        .mixer
                        .inputs
                        .iter()
                        .filter(|input| input.kind == "software")
                        .map(|input| {
                            Choice::new(input.id.clone(), input.label.clone())
                                .icon(channel_icon(input.icon.as_deref(), IconName::AudioLines))
                        }),
                );
                row.child(
                    div().w(px(150.)).flex_shrink_0().child(
                        Select::new(format!("{id}:channel"), options)
                            .size(ControlSize::Sm)
                            .label(format!("Route {}", app.label()))
                            .selected(app.assigned_sink.clone().unwrap_or_default())
                            .on_change(cx.listener(
                                move |view, sink: &gpui::SharedString, _, _| {
                                    view.edit(
                                        "route_app",
                                        json!({
                                            "index":menu.index, "prop":menu.match_prop,
                                            "value":menu.match_value, "sink":sink.as_ref(),
                                        }),
                                    );
                                },
                            )),
                    ),
                )
            })
            .child(
                icon_button(
                    format!("{id}:options"),
                    IconName::Settings,
                    "App options",
                    26.,
                    SECONDARY,
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.open_dialog(
                        Dialog::AppOptions(manage.clone()),
                        manage.alias.as_deref().unwrap_or(""),
                        window,
                        cx,
                    )
                })),
            )
    }

    pub fn profiles(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .absolute()
            .top(px(43.))
            .right(px(153.))
            .w(px(260.))
            .p_1()
            .rounded(px(9.))
            .bg(color(POPOVER))
            .shadow_lg()
            .border_1()
            .border_color(color(0x45454e))
            .children(self.desktop.mixer.profiles.iter().map(|profile| {
                let active = self.desktop.mixer.active_profile.as_ref() == Some(profile);
                let trigger = self
                    .desktop
                    .profiles
                    .iter()
                    .find(|entry| &entry.name == profile)
                    .and_then(|entry| entry.trigger_device.as_ref())
                    .map(|id| {
                        self.desktop
                            .outputs
                            .iter()
                            .find(|device| &device.name == id)
                            .map_or(id, |device| &device.description)
                            .clone()
                    });
                let loaded = self
                    .desktop
                    .auto_switched
                    .as_ref()
                    .filter(|auto| active && &auto.profile == profile)
                    .and(trigger.as_ref())
                    .map(|device| format!("loaded when {device} connected"));
                let trigger = loaded.or(trigger.map(|device| format!("auto-loads with {device}")));
                let (name, bind, remove) = (profile.clone(), profile.clone(), profile.clone());
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        button(format!("profile:{profile}"), profile.clone())
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .p_2()
                            .child(icon(
                                if active {
                                    IconName::Check
                                } else {
                                    IconName::Bookmark
                                },
                                15.,
                                if active { ACCENT_FG } else { MUTED },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(label(profile.clone(), 12., FG).truncate())
                                    .when_some(trigger, |row, note| {
                                        row.child(label(note, 9., MUTED).truncate())
                                    }),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !active {
                                    app.send("load_profile", json!({"name":name}));
                                }
                                app.profile_menu = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        icon_button(
                            format!("trigger:{profile}"),
                            IconName::Zap,
                            "Auto-load when a device connects",
                            25.,
                            MUTED,
                        )
                        .on_click(cx.listener(
                            move |app, _, window, cx| {
                                app.profile_menu = false;
                                app.open_dialog(
                                    Dialog::ProfileTrigger(bind.clone()),
                                    "",
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            format!("delete:{profile}"),
                            IconName::Trash2,
                            "Delete profile",
                            25.,
                            MUTED,
                        )
                        .on_click(cx.listener(
                            move |app, _, window, cx| {
                                app.profile_menu = false;
                                app.open_dialog(
                                    Dialog::DeleteProfile(remove.clone()),
                                    "",
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
            }))
            .child(
                div()
                    .border_t_1()
                    .border_color(color(BORDER))
                    .p_1()
                    .mt_1()
                    .child(
                        text_button("create-profile", "New blank profile")
                            .child(icon(IconName::Plus, 14., ACCENT_FG))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.profile_menu = false;
                                app.open_dialog(Dialog::NewProfile, "", window, cx);
                            })),
                    ),
            )
    }

    pub fn settings(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let prefs = &self.desktop.prefs;
        let minimized = prefs["start_minimized"].as_bool().unwrap_or(false);
        let autostart = self.desktop.autostart;
        let pro = prefs["meter_pro"].as_bool().unwrap_or(false);
        let fps = prefs["meter_fps"].as_u64().unwrap_or(30);
        let unfocused = prefs["meter_unfocused"]
            .as_str()
            .unwrap_or("reduced")
            .to_owned();
        let menu = div()
            .flex()
            .flex_col()
            .gap_5()
            .child(section(
                "Appearance",
                [row_shell(
                    "Theme",
                    "Match the app to your desktop",
                    tile_icon(IconName::Palette),
                )
                .child(self.theme_picker(window, cx))],
            ))
            .child(section(
                "Preferences",
                [
                    Some(
                        row_shell(
                            "Start at login",
                            if self.desktop.autostart_known {
                                "systemd user service, starts with your desktop session"
                            } else {
                                "Status unavailable: systemd did not answer"
                            },
                            tile_icon(IconName::Monitor),
                        )
                        .child(toggle(
                            "autostart",
                            autostart,
                            cx.listener(move |app, _, _, _| {
                                app.edit("set_autostart", json!({"enabled":!autostart}));
                            }),
                        )),
                    ),
                    autostart.then(|| {
                        row_shell(
                            "Start minimized",
                            "Boot to the tray instead of opening the window",
                            tile_icon(IconName::Minus).opacity(0.7),
                        )
                        .ml(px(38.))
                        .child(toggle(
                            "start-minimized",
                            minimized,
                            cx.listener(move |app, _, _, _| {
                                app.edit("set_start_minimized", json!({"minimized":!minimized}));
                            }),
                        ))
                    }),
                ]
                .into_iter()
                .flatten(),
            ))
            .child(section(
                "Meters",
                [
                    row_shell(
                        "Pro Audio Metering",
                        "Meters in dBFS with standard color zones, levels in dB, peak readout on hover",
                        tile_icon(IconName::AudioLines),
                    )
                    .child(toggle(
                        "meter-pro",
                        pro,
                        cx.listener(move |app, _, _, _| {
                            app.edit("set_meters", json!({"pro":!pro}));
                        }),
                    )),
                    row_shell(
                        "Meter frame rate",
                        "Smoother meters cost a little more CPU while the window is open",
                        tile_icon(IconName::Gauge),
                    )
                    .child(
                        div().w(px(108.)).flex_shrink_0().child(
                            Select::new("meter-fps", [10, 20, 30].map(|rate| {
                                Choice::new(rate.to_string(), format!("{rate} fps"))
                            }))
                            .label("Meter frame rate")
                            .size(ControlSize::Sm)
                            .selected(fps.to_string())
                            .on_change(cx.listener(|app, rate: &gpui::SharedString, _, _| {
                                if let Ok(rate) = rate.parse::<u8>() {
                                    app.edit("set_meters", json!({"fps":rate}));
                                }
                            })),
                        ),
                    ),
                    row_shell(
                        "When WaveSink isn't focused",
                        "E.g. open on a second monitor while you game",
                        tile_icon(IconName::Monitor),
                    )
                    .child(
                        div().w(px(120.)).flex_shrink_0().child(
                            Select::new("meter-unfocused", [
                                Choice::new("reduced", "10 fps"),
                                Choice::new("full", "Full rate"),
                                Choice::new("off", "Off"),
                            ])
                            .label("When WaveSink isn't focused")
                            .size(ControlSize::Sm)
                            .selected(unfocused)
                            .on_change(cx.listener(|app, value: &gpui::SharedString, _, _| {
                                app.edit("set_meters", json!({"unfocused":value.as_ref()}));
                            })),
                        ),
                    ),
                ],
            ))
            .when(!self.desktop.engine_reset.is_null(), |menu| {
                menu.child(self.engine_settings(window, cx))
            })
            .when_some(
                self.replies
                    .get("get_panel")
                    .filter(|panel| panel["supported"] == true),
                |menu, panel| {
                    let enabled = panel["enabled"] == true;
                    menu.child(section(
                        "Omarchy",
                        [row_shell(
                            "WaveSink audio panel",
                            if enabled {
                                "WaveSink panel is currently active in the bar."
                            } else {
                                "WaveSink panel is not active. Enable it without reinstalling."
                            },
                            tile_icon(IconName::Volume2),
                        )
                        .child(
                            text_button(
                                "enable-panel",
                                if enabled {
                                    "Reapply panel"
                                } else {
                                    "Enable WaveSink panel"
                                },
                            )
                            .on_click(cx.listener(|app, _, _, _| {
                                app.edit("set_panel", json!({"enabled":true}));
                            })),
                        )]
                        .into_iter()
                        .chain(enabled.then(|| {
                            div().flex().items_center().gap_3().p_3().ml(px(38.))
                                .child(label("Switch back to your OS audio panel", 12., MUTED).flex_1())
                                .child(settings_action("restore-panel", "Restore OS panel…", Dialog::RestorePanel { confirm: false }, cx))
                        })),
                    ))
                },
            )
            .when_some(self.replies.get("get_hotkeys"), |menu, settings| {
                let backend = settings["backend"].as_str().unwrap_or("none");
                let rows = settings["shortcuts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|shortcut| {
                        let id = shortcut["id"].as_str()?.to_owned();
                        let label = shortcut["description"].as_str()?.to_owned();
                        let trigger = shortcut["trigger"].as_str().unwrap_or_default().to_owned();
                        let key = if trigger.is_empty() { "Not bound".into() } else { trigger.clone() };
                        let glyph = match id.as_str() {
                            "profile.next" => IconName::SkipForward,
                            "profile.prev" => IconName::SkipBack,
                            _ => IconName::Keyboard,
                        };
                        Some(
                            div().flex().items_center().gap_3().px_4().py_2()
                                .child(icon(glyph, 20., MUTED))
                                .child(crate::ui::label(label.clone(), 14., FG).flex_1())
                                .when(backend == "x11", |row| {
                                    row.child(text_button(format!("hotkey:{id}"), key.clone())
                                        .h(px(24.))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.open_dialog(Dialog::Hotkey {
                                                id: id.clone(),
                                                label: label.clone(),
                                            }, &trigger, window, cx);
                                        })))
                                })
                                .when(backend != "x11", |row| {
                                    row.child(crate::ui::label(key, 12., MUTED).px_2().py_1()
                                        .rounded_md().border_1().border_color(color(EDGE)).bg(color(ACTIVE)))
                                }),
                        )
                    });
                menu.child(section(
                    "Hotkeys",
                    (backend == "none").then(|| row_shell(
                        "Global hotkeys aren’t available here",
                        "Requires the GlobalShortcuts portal or an X11 session",
                        tile_icon(IconName::Keyboard),
                    )).into_iter().chain(rows).chain((backend == "portal").then(|| {
                        row_shell(
                            "Key bindings",
                            "Kept by your desktop. Also under System Settings › Shortcuts",
                            tile_icon(IconName::Settings),
                        ).child(text_button("configure-hotkeys", "Set up hotkeys").on_click(
                            cx.listener(|app, _, _, _| {
                                app.start_job("configure_hotkeys", json!({}));
                            }),
                        ))
                    })),
                ))
            })
            .child(section(
                "About",
                [
                    row_shell(
                        "Audio engine",
                        "Native PipeWire graph (pipewire-rs)",
                        tile_icon(IconName::AudioLines),
                    ),
                    row_shell(
                        format!("WaveSink {}", self.desktop.version),
                        "GPL-3.0 · config in ~/.config/wavesink",
                        tile_icon(IconName::Settings),
                    ),
                    row_shell(
                        "Tutorial",
                        "Replay the first-run tour",
                        tile_icon(IconName::LayoutGrid),
                    )
                    .child(text_button("replay", "Replay").on_click(
                        cx.listener(|app, _, window, cx| {
                            app.open_dialog(Dialog::Tutorial { step: 0 }, "", window, cx);
                        }),
                    )),
                    row_shell(
                        "Reset WaveSink",
                        "Erase all channels, mixes, profiles, app history and preferences",
                        tile_icon(IconName::Settings),
                    )
                    .child(settings_action(
                        "factory-reset",
                        "Reset…",
                        Dialog::ResetApp,
                        cx,
                    )),
                ],
            ));
        column_screen("Settings", "", "settings-scroll", menu)
    }

    fn theme_picker(&self, window: &Window, cx: &Context<Self>) -> Div {
        use crate::appearance::{follow, presets};

        let options = self
            .desktop
            .omarchy
            .as_ref()
            .map(follow)
            .into_iter()
            .chain(presets().iter().cloned())
            .collect::<Vec<_>>();
        let active = if self.follows_omarchy() && self.desktop.omarchy.is_some() {
            "omarchy"
        } else {
            self.theme_id.unwrap_or("original")
        };
        let selected = options
            .iter()
            .find(|preset| preset.id == active)
            .unwrap_or(&presets()[0]);
        let (active, name, colors) = (selected.id, selected.label, selected.swatch());
        let description = selected.description.clone();
        let narrow = window.viewport_size().width <= px(780.);
        let weak = cx.weak_entity();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .when(narrow, |row| row.flex_col())
            .when(!narrow, |row| row.items_center())
            .child(Popover::with_opener(
                "theme-picker",
                move |toggle| {
                    button("select-theme", format!("Theme: {name}"))
                        .w(px(if narrow { 192. } else { 230. }))
                        .h(px(32.))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(color(EDGE))
                        .bg(color(MAIN))
                        .child(swatch(colors))
                        .child(label(name, 12., FG).flex_1().truncate().text_right())
                        .child(icon(IconName::ChevronDown, 14., MUTED))
                        .on_click(move |_, window, cx| toggle(window, cx))
                },
                move |close, _, _| {
                    div()
                        .id("themes-scroll")
                        .w(px(274.))
                        .max_h(px(440.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(options.into_iter().map(|preset| {
                            let (close, weak) = (close.clone(), weak.clone());
                            button(format!("theme:{}", preset.id), preset.label)
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_2()
                                .rounded_md()
                                .when(preset.id == active, |row| row.bg(tint(ACCENT, 0.15)))
                                .child(swatch(preset.swatch()))
                                .child(label(preset.label, 12., FG).flex_1().text_right())
                                .on_click(move |_, window, cx| {
                                    close(window, cx);
                                    let _ =
                                        weak.update(cx, |app, cx| app.select_theme(&preset, cx));
                                })
                        }))
                },
            ))
            .child(label(description, 11., MUTED).min_w(px(if narrow { 0. } else { 180. })))
    }

    fn engine_settings(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let detected = self.desktop.engine_reset["detected"]
            .as_str()
            .unwrap_or_default();
        let saved = self.desktop.prefs["pipewire_reset_command"]
            .as_str()
            .unwrap_or_default();
        let weak = cx.weak_entity();
        let input = window.use_keyed_state(format!("engine-reset:{saved}"), cx, |window, cx| {
            let mut field = TextInput::new(window, cx)
                .placeholder(detected.to_owned())
                .label("PipeWire reset command");
            field.set_text(saved, cx);
            let saved = saved.to_owned();
            cx.subscribe(&cx.entity(), move |field, _, event: &InputEvent, cx| {
                if *event == InputEvent::Changed {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
                let command = field.text().trim().to_owned();
                if *event == InputEvent::Submit && command != saved {
                    let _ = weak.update(cx, |app, _| {
                        app.edit("set_engine_reset", json!({"command":command}));
                    });
                }
            })
            .detach();
            field
        });
        let dirty = input.read(cx).text().trim() != saved;
        let save = input.clone();
        section(
            "Audio engine",
            [
                row_shell(
                    "PipeWire reset command",
                    "Runs from the title bar (right-click the engine status), then WaveSink relaunches. Leave empty to use the detected command.",
                    tile_icon(IconName::RotateCcw),
                ),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .ml(px(38.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(TextField::new(&input).size(ControlSize::Sm)),
                    )
                    .child(
                        dialog_button("save-reset-command", "Save", false)
                            .size(ControlSize::Sm)
                            .disabled(!dirty)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let command = save.read(cx).text().trim();
                                if command
                                    != app.desktop.prefs["pipewire_reset_command"]
                                        .as_str()
                                        .unwrap_or_default()
                                {
                                    app.edit("set_engine_reset", json!({"command":command}));
                                }
                            })),
                    )
                    .when(self.desktop.engine_reset["custom"] == true, |row| {
                        row.child(
                            text_button("reset-command-detected", "Use detected").on_click(
                                cx.listener(|app, _, _, _| {
                                    app.edit("set_engine_reset", json!({"command":null}));
                                }),
                            ),
                        )
                    }),
            ],
        )
    }
}

fn settings_action(
    id: &'static str,
    name: impl Into<gpui::SharedString>,
    dialog: Dialog,
    cx: &Context<WaveSink>,
) -> gpui::Stateful<Div> {
    text_button(id, name).on_click(cx.listener(move |app, _, window, cx| {
        app.open_dialog(dialog.clone(), "", window, cx);
    }))
}

fn relative_time(timestamp: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let ago = now.saturating_sub(timestamp);
    match ago {
        0..90 => "just now".into(),
        90..3600 => format!("{}m ago", (ago + 30) / 60),
        3600..86400 => format!("{}h ago", (ago + 1800) / 3600),
        _ => format!("{}d ago", (ago + 43200) / 86400),
    }
}

pub fn app_image(app: &AudioApp, side: f32) -> Div {
    let tile = div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(9.))
        .bg(color(BORDER))
        .flex()
        .items_center()
        .justify_center();
    match app
        .icon_path
        .as_ref()
        .filter(|path| std::path::Path::new(path).is_absolute())
    {
        Some(path) => tile.child(img(PathBuf::from(path)).size(px(side * 0.6))),
        None => tile.child(icon(IconName::AudioLines, side * 0.55, SECONDARY)),
    }
}

fn swatch(colors: [u32; 3]) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .rounded(px(4.))
        .overflow_hidden()
        .children(colors.map(|hex| {
            div()
                .size(px(16.))
                .bg(gpui::rgb(hex))
                .border_1()
                .border_color(tint(0x000001, 0.35))
        }))
}

fn tile_icon(name: IconName) -> Div {
    div()
        .size(px(40.))
        .rounded(px(10.))
        .bg(color(BORDER))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, 22., SECONDARY))
}

fn row_shell(
    title: impl Into<gpui::SharedString>,
    subtitle: impl Into<gpui::SharedString>,
    mark: Div,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .p_3()
        .rounded(px(10.))
        .hover(|style| style.bg(color(HOVER)))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    label(title, 15., FG)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                )
                .when_some(
                    {
                        let subtitle = subtitle.into();
                        (!subtitle.is_empty()).then_some(subtitle)
                    },
                    |row, subtitle| row.child(label(subtitle, 12., MUTED)),
                ),
        )
}

fn section(title: impl AsRef<str>, rows: impl IntoIterator<Item = Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(label(title.as_ref().to_uppercase(), 12., MUTED).font_weight(FontWeight::SEMIBOLD))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p_2()
                .border_1()
                .border_color(color(BORDER))
                .rounded(px(12.))
                .bg(color(SURFACE))
                .children(rows),
        )
}

fn column_screen(title: &'static str, subtitle: &'static str, id: &'static str, body: Div) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div().border_b_1().border_color(color(BORDER)).px_6().child(
                panel_header(title, subtitle)
                    .max_w(px(900.))
                    .w_full()
                    .mx_auto()
                    .border_0(),
            ),
        )
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_6()
                .py_5()
                .child(body.max_w(px(900.)).w_full().mx_auto()),
        )
}

fn volume_icon(muted: bool) -> IconName {
    if muted {
        IconName::VolumeX
    } else {
        IconName::Volume2
    }
}

fn toggle(
    id: &'static str,
    on: bool,
    handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button(id, id.replace('-', " "))
        .w(px(35.))
        .h(px(20.))
        .p(px(3.))
        .rounded_full()
        .bg(color(if on { ACCENT } else { BORDER }))
        .flex()
        .items_center()
        .when(on, |button| button.justify_end())
        .child(div().size(px(14.)).rounded_full().bg(color(FG)))
        .on_click(handler)
}

fn dialog_button(id: &'static str, title: &'static str, primary: bool) -> Button {
    Button::new(id, title).variant(if primary {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    })
}
