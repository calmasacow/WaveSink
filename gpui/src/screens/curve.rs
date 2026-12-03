use gpui::prelude::*;
use gpui::{
    Context, Div, DragMoveEvent, InteractiveElement, ParentElement, PathBuilder,
    StatefulInteractiveElement, Styled, canvas, div, point, px,
};
use serde_json::json;

use crate::{
    WaveSink,
    equalizer::{BiquadCoeffs, EqBand, EqBandKind, EqConfig, MAX_EQ_BANDS},
    ui::*,
};

const BAND_COLORS: [u32; MAX_EQ_BANDS] = [
    0xa78bfa, 0x6366f1, 0xec4899, 0xef4444, 0xf97316, 0xf59e0b, 0xa3e635, 0x22c55e, 0x2dd4bf,
    0x38bdf8,
];

const REGIONS: [(&str, f32); 6] = [
    ("SUB BASS", 60.),
    ("BASS", 250.),
    ("LOW MIDS", 500.),
    ("MID RANGE", 2000.),
    ("UPPER MIDS", 6000.),
    ("HIGHS", 20000.),
];
const PLOT_HEIGHT: f32 = 218.;

#[derive(Clone, Copy)]
struct BandDrag {
    index: usize,
    gainless: bool,
}

const HZ: [(f32, &str); 10] = [
    (20., "20Hz"),
    (50., "50Hz"),
    (100., "100Hz"),
    (200., "200Hz"),
    (500., "500Hz"),
    (1000., "1kHz"),
    (2000., "2kHz"),
    (5000., "5kHz"),
    (10000., "10kHz"),
    (20000., "20kHz"),
];

pub fn band_color(index: usize) -> u32 {
    BAND_COLORS[index % BAND_COLORS.len()]
}

fn gainless(band: &EqBand) -> bool {
    matches!(band.kind, EqBandKind::LowPass | EqBandKind::HighPass)
}
fn x(freq: f32) -> f32 {
    (freq.clamp(20., 20000.) / 20.).log10() / 3.
}
fn y(db: f32) -> f32 {
    0.5 - db.clamp(-24., 24.) / 48.
}

pub fn curve(mut config: EqConfig, selected: usize, cx: &Context<WaveSink>) -> Div {
    config.clamp_ranges();
    let curve = config.clone();
    let graph = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x: f32, y: f32| {
                bounds.origin + point(bounds.size.width * x, bounds.size.height * y)
            };
            let mut grid = |a: (f32, f32), b: (f32, f32), hex, opacity| {
                let mut path = PathBuilder::stroke(px(1.));
                path.move_to(at(a.0, a.1));
                path.line_to(at(b.0, b.1));
                if let Ok(path) = path.build() {
                    window.paint_path(path, tint(hex, opacity));
                }
            };
            for (freq, _) in HZ {
                grid((x(freq), 0.), (x(freq), 1.), BORDER, 1.);
            }
            for gain in [-18, -12, -6, 0, 6, 12, 18] {
                grid(
                    (0., y(gain as f32)),
                    (1., y(gain as f32)),
                    if gain == 0 { SECONDARY } else { BORDER },
                    if gain % 12 == 0 { 1. } else { 0.4 },
                );
            }
            let coefficients: Vec<_> = curve
                .bands
                .iter()
                .map(|band| {
                    BiquadCoeffs::design(band.kind, band.freq_hz, band.gain_db, band.q, 48000.)
                })
                .collect();
            let mut path = PathBuilder::stroke(px(1.8));
            let mut fill = PathBuilder::fill();
            for step in 0..=128 {
                let t = step as f32 / 128.;
                let freq = 20. * 1000f32.powf(t);
                let w = std::f32::consts::TAU * freq / 48000.;
                let (sin, cos) = w.sin_cos();
                let (sin2, cos2) = (2. * w).sin_cos();
                let db = coefficients.iter().fold(curve.preamp_db, |db, c| {
                    let numerator =
                        (c.b0 + c.b1 * cos + c.b2 * cos2).hypot(c.b1 * sin + c.b2 * sin2);
                    let denominator =
                        (1. + c.a1 * cos + c.a2 * cos2).hypot(c.a1 * sin + c.a2 * sin2);
                    db + 20. * (numerator / denominator).max(1e-10).log10()
                });
                if step == 0 {
                    path.move_to(at(t, y(db)));
                    fill.move_to(at(t, y(db)));
                } else {
                    path.line_to(at(t, y(db)));
                    fill.line_to(at(t, y(db)));
                }
            }
            fill.line_to(at(1., y(0.)));
            fill.line_to(at(0., y(0.)));
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(path, tint(ACCENT, 0.12));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, tint(FG, 0.9));
            }
        },
    );
    let dot = |index: usize, band: &EqBand| {
        let gainless = gainless(band);
        let gain = if gainless { 0. } else { band.gain_db };
        let side = if selected == index { 18. } else { 13. };
        button(
            format!("eq-dot:{index}"),
            format!("Select band {}", index + 1),
        )
        .absolute()
        .left(gpui::relative(x(band.freq_hz)))
        .top(gpui::relative(y(gain)))
        .ml(px(-14.))
        .mt(px(-14.))
        .size(px(28.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(side))
                .rounded_full()
                .border_2()
                .border_color(color(if selected == index { FG } else { MAIN }))
                .bg(gpui::rgb(band_color(index))),
        )
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |app, _, _, cx| {
                app.eq_band = index;
                cx.notify();
            }),
        )
        .on_drag(BandDrag { index, gainless }, |_, _, _, cx| {
            cx.new(|_| gpui::EmptyView)
        })
        .on_scroll(cx.listener(move |app, event: &gpui::ScrollEvent, _, cx| {
            let delta = f32::from(event.delta.pixel_delta(px(18.)).y);
            if delta == 0. {
                return;
            }
            app.eq_band = index;
            app.change_processing(|config| {
                let band = &mut config["bands"][index];
                let q = band["q"].as_f64().unwrap_or(1.);
                let next = (q * if delta > 0. { 1.12 } else { 1. / 1.12 }).clamp(0.1, 10.);
                band["q"] = json!((next * 100.).round() / 100.);
            });
            cx.stop_propagation();
            cx.notify();
        }))
        .on_click(cx.listener(move |app, event: &gpui::ClickEvent, _, cx| {
            app.eq_band = index;
            if event.click_count() == 2 && !gainless {
                app.change_processing(|config| config["bands"][index]["gain_db"] = json!(0));
            }
            cx.notify();
        }))
    };
    let mut from = 20.;
    div()
        .w_full()
        .max_w(px(640.))
        .mx_auto()
        .opacity(if config.enabled { 1. } else { 0.45 })
        .child(
            div()
                .flex()
                .ml(px(48.))
                .mr(px(8.))
                .h(px(26.))
                .children(REGIONS.map(|(name, to)| {
                    let width = x(to) - x(from);
                    from = to;
                    div().w(gpui::relative(width)).px(px(1.)).child(
                        label(name, 9., SECONDARY)
                            .text_center()
                            .truncate()
                            .py_1()
                            .rounded_md()
                            .bg(color(SURFACE)),
                    )
                })),
        )
        .child(
            div()
                .flex()
                .mr(px(8.))
                .child(
                    div()
                        .relative()
                        .w(px(48.))
                        .flex_shrink_0()
                        .h(px(PLOT_HEIGHT))
                        .children([12, 0, -12].map(|gain| {
                            let text = if gain > 0 {
                                format!("+{gain} dB")
                            } else {
                                format!("{gain} dB")
                            };
                            label(text, 9., SECONDARY)
                                .absolute()
                                .right(px(6.))
                                .top(gpui::relative(y(gain as f32)))
                                .mt(px(-6.))
                        })),
                )
                .child(
                    div()
                        .id("eq-plot")
                        .relative()
                        .flex_1()
                        .h(px(PLOT_HEIGHT))
                        .bg(color(MAIN))
                        .border_1()
                        .border_color(color(BORDER))
                        .rounded_md()
                        .child(graph.size_full())
                        .children(
                            config
                                .bands
                                .iter()
                                .enumerate()
                                .map(|(i, band)| dot(i, band)),
                        )
                        .on_drag_move(cx.listener(
                            move |app, event: &DragMoveEvent<BandDrag>, _, cx| {
                                let drag = *event.drag(cx);
                                let position = event.event.position - event.bounds.origin;
                                let freq =
                                    f32::from(position.x) / f32::from(event.bounds.size.width);
                                let gain =
                                    f32::from(position.y) / f32::from(event.bounds.size.height);
                                let hz = (20. * 1000_f32.powf(freq.clamp(0., 1.))).round();
                                let db = ((24. - gain.clamp(0., 1.) * 48.) * 10.).round() / 10.;
                                app.change_processing(|config| {
                                    let band = &mut config["bands"][drag.index];
                                    band["freq_hz"] = json!(hz);
                                    if !drag.gainless {
                                        band["gain_db"] = json!(db);
                                    }
                                });
                                cx.notify();
                            },
                        )),
                ),
        )
        .child(
            div()
                .relative()
                .h(px(20.))
                .ml(px(48.))
                .mr(px(8.))
                .mt(px(4.))
                .children(HZ.map(|(freq, text)| {
                    label(text, 9., SECONDARY)
                        .absolute()
                        .left(gpui::relative(x(freq)))
                        .ml(px(-22.))
                        .w(px(44.))
                        .text_center()
                })),
        )
}
