use gpui::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use ely_gpui_component::theme::ActiveTheme;
use gpui::{
    Bounds, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    Styled, canvas, div, point, px, size,
};

use crate::{WaveSink, audio::AudioApp, screens::app_image, ui::*};

const TITLES: [&str; 4] = [
    "Inputs",
    "WaveSink channels",
    "WaveSink mixes",
    "Hardware outputs",
];
const WIRE_COLORS: [u32; 3] = [0x02ccfc, 0xffd800, 0xfb1cfb];
const PULSE_GLOW_DIAMETER: f32 = 26.;
const WIRE_TAIL: f32 = 28.;

#[derive(Clone)]
struct Node {
    key: String,
    label: String,
    detail: &'static str,
    mark: IconName,
    shade: Option<String>,
    app: Option<AudioApp>,
}

impl Node {
    fn new(key: String, name: &str, detail: &'static str, mark: IconName) -> Self {
        Self {
            key,
            label: name.into(),
            detail,
            mark,
            shade: None,
            app: None,
        }
    }
}

#[derive(Clone)]
struct Wire {
    from: String,
    to: String,
    stage: usize,
    silent: bool,
}

impl WaveSink {
    pub fn waveflow(&self, width: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let mut columns: [Vec<Node>; 4] = Default::default();
        let mut wires = Vec::new();
        let mut connect = |from: String, to: String, stage, silent: bool| {
            if let Some(wire) = wires
                .iter_mut()
                .find(|wire: &&mut Wire| wire.from == from && wire.to == to)
            {
                wire.silent &= silent;
            } else {
                wires.push(Wire {
                    from,
                    to,
                    stage,
                    silent,
                });
            }
        };
        for device in self.desktop.inputs.iter().filter(|device| {
            !device.is_virtual
                || self
                    .desktop
                    .routing
                    .inputs
                    .iter()
                    .any(|item| item.source_name == device.name)
        }) {
            columns[0].push(Node::new(
                format!("device:{}", device.name),
                device_name(&device.description, &device.name),
                if device.is_virtual {
                    "Virtual input"
                } else {
                    "Hardware input"
                },
                IconName::Mic,
            ));
        }
        let mut seen = BTreeSet::new();
        for app in self
            .desktop
            .apps
            .iter()
            .chain(self.desktop.history.iter().filter(|app| !app.ignored))
        {
            let key = format!("app:{}:{}", app.match_prop, app.match_value);
            let first = seen.insert(key.clone());
            if first {
                let mut node = Node::new(
                    key.clone(),
                    app.label(),
                    if app.index.is_some() {
                        "Application"
                    } else {
                        "Not running"
                    },
                    IconName::AudioLines,
                );
                node.app = Some(app.clone());
                columns[0].push(node);
            }
            if let Some(channel) = &app.assigned_sink
                && (first || app.index.is_some())
            {
                connect(
                    key,
                    format!("channel:{channel}"),
                    0,
                    app.index.is_none() || app.muted || app.volume_percent == Some(0),
                );
            }
        }
        for input in &self.desktop.mixer.inputs {
            let key = format!("channel:{}", input.id);
            let hardware = input.kind == "hardware";
            let mut node = Node::new(
                key.clone(),
                &input.label,
                if input.muted {
                    "Muted"
                } else if hardware {
                    "Hardware channel"
                } else {
                    "App channel"
                },
                channel_icon(
                    input.icon.as_deref(),
                    if hardware {
                        IconName::Mic
                    } else {
                        IconName::AudioLines
                    },
                ),
            );
            node.shade = Some(input.icon_color.clone().unwrap_or_else(|| "blue".into()));
            columns[1].push(node);
            if hardware
                && let Some(binding) = self
                    .desktop
                    .routing
                    .inputs
                    .iter()
                    .find(|item| item.id == input.id)
            {
                connect(
                    format!("device:{}", binding.source_name),
                    key.clone(),
                    0,
                    false,
                );
            }
            for (mix, cell) in &input.routes {
                if cell.enabled {
                    connect(
                        key.clone(),
                        format!("mix:{mix}"),
                        1,
                        input.muted || input.volume == 0 || cell.muted || cell.send == 0,
                    );
                }
            }
        }
        for output in &self.desktop.outputs {
            columns[3].push(Node::new(
                format!("output:{}", output.name),
                device_name(&output.description, &output.name),
                if output.is_default {
                    "System default"
                } else {
                    "Hardware output"
                },
                IconName::Headphones,
            ));
        }
        for mix in &self.desktop.mixer.mixes {
            let key = format!("mix:{}", mix.id);
            let mut node = Node::new(
                key.clone(),
                &mix.label,
                if mix.muted { "Muted" } else { "Mix" },
                channel_icon(mix.icon.as_deref(), IconName::AudioLines),
            );
            node.shade = Some(mix.icon_color.clone().unwrap_or_else(|| "purple".into()));
            columns[2].push(node);
            if let Some(entry) = self
                .desktop
                .routing
                .mixes
                .iter()
                .find(|item| item.id == mix.id)
            {
                for binding in entry
                    .output_bindings
                    .iter()
                    .filter(|binding| binding.enabled)
                {
                    let output = if binding.device == "@default" {
                        self.desktop
                            .outputs
                            .iter()
                            .find(|device| device.is_default)
                            .map(|device| device.name.as_str())
                    } else {
                        Some(binding.device.as_str())
                    };
                    if let Some(output) = output {
                        connect(
                            key.clone(),
                            format!("output:{output}"),
                            2,
                            mix.muted || mix.volume == 0,
                        );
                    }
                }
            }
        }
        let positions: BTreeMap<_, _> = columns
            .iter()
            .flat_map(|column| {
                column
                    .iter()
                    .enumerate()
                    .map(|(row, node)| (node.key.clone(), row as f32 * 60. + 24.))
            })
            .collect();
        wires.retain(|wire| positions.contains_key(&wire.from) && positions.contains_key(&wire.to));
        let selected = self
            .selected
            .as_ref()
            .filter(|key| positions.contains_key(*key));
        let mut active = BTreeSet::new();
        let mut edges = BTreeSet::new();
        if let Some(key) = selected {
            active.insert(key.clone());
            for upstream in [false, true] {
                let mut reached = BTreeSet::from([key.clone()]);
                for index in 0..3 {
                    let stage = if upstream { 2 - index } else { index };
                    for (index, wire) in wires
                        .iter()
                        .enumerate()
                        .filter(|(_, wire)| wire.stage == stage)
                    {
                        let (from, to) = if upstream {
                            (&wire.to, &wire.from)
                        } else {
                            (&wire.from, &wire.to)
                        };
                        if reached.contains(from) {
                            reached.insert(to.clone());
                            active.insert(to.clone());
                            edges.insert(index);
                        }
                    }
                }
            }
        }
        let board = (width - 76. - 48.).clamp(720., 1500.);
        let gap = board * 0.06;
        let card_width = (board - gap * 3.) / 4.;
        let height = columns.iter().map(Vec::len).max().unwrap_or(0).max(1) as f32 * 60.;
        let reduced = cx.theme().reduced_motion;
        let elapsed = self.started.elapsed().as_secs_f32();
        // Only a traced wire that carries sound has anything to animate.
        self.flow_moving
            .set(!reduced && edges.iter().any(|&index| !wires[index].silent));
        let headings = div().flex().gap(px(gap)).children(TITLES.map(|title| {
            label(title, 12., SECONDARY)
                .w(px(card_width))
                .font_weight(FontWeight::SEMIBOLD)
        }));
        let mut rows = div().flex().items_start();
        for (stage, nodes) in columns.into_iter().enumerate() {
            let column = div()
                .w(px(card_width))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_3()
                .when(nodes.is_empty(), |column| {
                    column.child(label("None", 12., MUTED))
                })
                .children(
                    nodes
                        .into_iter()
                        .map(|node| flow_node(node, selected, &active, cx)),
                );
            rows = rows.child(column);
            if stage < 3 {
                let highlighted = selected.is_some();
                let curves: Vec<_> = wires
                    .iter()
                    .enumerate()
                    .filter(|(_, wire)| wire.stage == stage)
                    .map(|(index, wire)| {
                        (
                            positions[&wire.from],
                            positions[&wire.to],
                            wire.silent,
                            edges.contains(&index),
                        )
                    })
                    .collect();
                rows = rows.child(
                    div()
                        .w(px(gap))
                        .h(px(height))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, _| {
                                    for &(start, end, silent, traced) in &curves {
                                        let hex = WIRE_COLORS[stage];
                                        let origin = bounds.origin;
                                        let width = bounds.size.width;
                                        let tail =
                                            px(if traced && !silent { WIRE_TAIL } else { 0. });
                                        let opacity = if traced {
                                            1.
                                        } else if highlighted {
                                            0.1
                                        } else {
                                            0.62
                                        };
                                        let mut line = |thickness: f32, alpha: f32| {
                                            let mut path = PathBuilder::stroke(px(thickness));
                                            if silent {
                                                path = path.dash_array(&[px(3.), px(3.)]);
                                            }
                                            path.move_to(origin + point(-tail, px(start)));
                                            if tail > px(0.) {
                                                path.line_to(origin + point(px(0.), px(start)));
                                            }
                                            path.cubic_bezier_to(
                                                origin + point(width, px(end)),
                                                origin + point(width * 0.48, px(start)),
                                                origin + point(width * 0.52, px(end)),
                                            );
                                            if tail > px(0.) {
                                                path.line_to(origin + point(width + tail, px(end)));
                                            }
                                            if let Ok(path) = path.build() {
                                                window.paint_path(path, tint(hex, alpha));
                                            }
                                        };
                                        if traced {
                                            line(14., 0.10);
                                            line(9., 0.22);
                                            line(6., 0.35);
                                        }
                                        line(if traced { 3.4 } else { 1.7 }, opacity);
                                        if traced && !silent && !reduced {
                                            let progress = (elapsed / 2.).fract();
                                            // Continue along the horizontal Bézier tangents at each end.
                                            let tangent = width * (3. * 0.48);
                                            let extension = tail / tangent;
                                            let t = progress * (1. + 2. * extension) - extension;
                                            let curve_t = t.clamp(0., 1.);
                                            let center = origin
                                                + point(
                                                    width * bezier_x(curve_t)
                                                        + tangent * (t - curve_t),
                                                    px(bezier_y(curve_t, start, end)),
                                                );
                                            for (diameter, alpha) in [
                                                (PULSE_GLOW_DIAMETER, 0.10),
                                                (20., 0.22),
                                                (16., 0.35),
                                                (12., 1.),
                                            ] {
                                                let radius = diameter / 2.;
                                                window.paint_quad(rounded_quad(
                                                    Bounds::new(
                                                        center - point(px(radius), px(radius)),
                                                        size(px(diameter), px(diameter)),
                                                    ),
                                                    radius,
                                                    tint(hex, alpha),
                                                ));
                                            }
                                        }
                                    }
                                },
                            )
                            .size_full(),
                        ),
                );
            }
        }
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                panel_header("WaveFlow", "Select a node to trace its audio route.")
                    .px_6()
                    .when(selected.is_some(), |header| {
                        header.child(div().flex_1()).child(
                            text_button("clear-flow", "Clear selection").on_click(cx.listener(
                                |app, _, _, cx| {
                                    app.selected = None;
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .id("flow-scroll")
                    .on_click(cx.listener(|app, _, _, cx| {
                        if app.selected.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_6()
                    .child(
                        div()
                            .w(px(board))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(headings)
                            .child(rows),
                    ),
            )
    }
}

fn flow_node(
    node: Node,
    selected: Option<&String>,
    active: &BTreeSet<String>,
    cx: &Context<WaveSink>,
) -> impl IntoElement + use<> {
    let chosen = selected == Some(&node.key);
    let dimmed = selected.is_some() && !active.contains(&node.key);
    let mark = if let Some(app) = &node.app {
        app_image(app, 24.).into_any_element()
    } else if let Some(name) = &node.shade {
        chip(None, Some(name), 24., node.mark).into_any_element()
    } else {
        icon(node.mark, 24., SECONDARY).into_any_element()
    };
    let key = node.key.clone();
    button(format!("flow:{}", node.key), node.label.clone())
        .w_full()
        .h(px(48.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded(px(6.))
        .bg(color(SURFACE))
        .border_1()
        .border_color(color(BORDER))
        .when(chosen, |b| {
            b.bg(tint(ACCENT, 0.10)).border_color(color(ACCENT_FG))
        })
        .opacity(if dimmed { 0.42 } else { 1. })
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    label(node.label, 13., FG)
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(node.detail, 12., MUTED).truncate()),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            app.selected = if chosen { None } else { Some(key.clone()) };
            cx.notify();
        }))
}

fn device_name<'a>(description: &'a str, name: &'a str) -> &'a str {
    if description.is_empty() {
        name
    } else {
        description
    }
}
fn bezier_x(t: f32) -> f32 {
    3. * (1. - t).powi(2) * t * 0.48 + 3. * (1. - t) * t * t * 0.52 + t.powi(3)
}
fn bezier_y(t: f32, start: f32, end: f32) -> f32 {
    start + (end - start) * (3. - 2. * t) * t * t
}
