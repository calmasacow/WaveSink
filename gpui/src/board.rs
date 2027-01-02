//! Meter drawing, kept apart from the controls around it. Faders record
//! where their meter goes; `MeterLayer` paints them all, so a new peak
//! redraws that layer and leaves the matrix, header and dialogs alone.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Element, ElementId, EntityId, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, ScrollHandle, Styled, Window,
    anchored, canvas, div, fill, point, prelude::*, px, quad, size, transparent_black,
};

use crate::{audio::Levels, ui::*};

#[derive(Clone)]
pub enum Source {
    Input(String),
    Mix(String),
}

#[derive(Clone)]
pub struct Meter {
    pub key: String,
    pub title: String,
    pub source: Source,
    /// What the fader does to the source's peak before this point.
    pub scale: f32,
    pub gain: u8,
    /// A send multiplies the sound by its percentage. Volumes are cubic.
    pub send: bool,
    pub peak_name: &'static str,
    pub opacity: f32,
    /// Space pinned over the scroll area's left and top edges.
    pub inset: (f32, f32),
}

struct Painted {
    meter: Meter,
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
}

#[derive(Default)]
pub struct Board {
    meters: Vec<Painted>,
    /// The controls are being drawn again; `meters` is from before.
    stale: bool,
    pub levels: Levels,
    pub pro: bool,
    /// Something is drawn over the board.
    pub covered: bool,
    dragged: Option<String>,
    focused: Option<String>,
    pub layer: Option<EntityId>,
}

pub type SharedBoard = Rc<RefCell<Board>>;

impl Board {
    /// The controls are about to be drawn again and will record themselves.
    pub fn restart(&mut self) {
        self.stale = true;
    }

    fn drop_stale(&mut self) {
        if std::mem::take(&mut self.stale) {
            self.meters.clear();
        }
    }

    pub fn record(&mut self, meter: Meter, bounds: Bounds<Pixels>, mask: Bounds<Pixels>) {
        self.drop_stale();
        let inset = point(px(meter.inset.0), px(meter.inset.1));
        let clip = Bounds::from_corners(mask.origin + inset, mask.bottom_right());
        self.meters.push(Painted {
            meter,
            bounds,
            clip,
        });
    }

    fn peak(&self, meter: &Meter) -> f32 {
        let peak = match &meter.source {
            Source::Input(id) => self.levels.inputs.get(id),
            Source::Mix(id) => self.levels.mixes.get(id),
        };
        peak.copied().unwrap_or_default() * meter.scale
    }

    /// The fader to describe: the one being dragged, else the one under the
    /// pointer, else the one reached by keyboard.
    fn hot(&self, window: &Window, dragging: bool) -> Option<&Painted> {
        let named = |key: &Option<String>| {
            let key = key.as_ref()?;
            self.meters.iter().find(|entry| &entry.meter.key == key)
        };
        if self.covered {
            return None;
        }
        if dragging {
            return named(&self.dragged);
        }
        let mouse = window.mouse_position();
        self.meters
            .iter()
            .find(|entry| entry.bounds.contains(&mouse) && entry.clip.contains(&mouse))
            .or_else(|| named(&self.focused))
    }
}

pub fn redraw(board: &SharedBoard, cx: &mut App) {
    let layer = board.borrow().layer;
    if let Some(layer) = layer {
        cx.notify(layer);
    }
}

pub fn drag(board: &SharedBoard, key: &str, cx: &mut App) {
    board.borrow_mut().dragged = Some(key.into());
    redraw(board, cx);
}

pub fn focus(board: &SharedBoard, key: Option<&str>, cx: &mut App) {
    if board.borrow().focused.as_deref() != key {
        board.borrow_mut().focused = key.map(str::to_owned);
        redraw(board, cx);
    }
}

pub struct MeterLayer(pub SharedBoard);

impl Render for MeterLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.0.borrow_mut().dragged = None;
        }
        let board = self.0.borrow();
        let readout = board.hot(window, cx.has_active_drag()).map(|entry| {
            let text = readout(&entry.meter, board.peak(&entry.meter));
            let at = entry.bounds.bottom_left() + point(px(0.), px(6.));
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(color(0x45454e))
                        .bg(color(POPOVER))
                        .shadow_md()
                        .child(label(entry.meter.title.clone(), 11., FG))
                        .child(label(text, 11., SECONDARY)),
                )
        });
        let shared = self.0.clone();
        div()
            .absolute()
            .size_full()
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        // Painted after the controls, which are all recorded.
                        shared.borrow_mut().drop_stale();
                        let board = shared.borrow();
                        for entry in &board.meters {
                            let mask = gpui::ContentMask { bounds: entry.clip };
                            window.with_content_mask(Some(mask), |window| {
                                paint(entry, board.peak(&entry.meter), board.pro, window)
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(readout)
    }
}

fn paint(entry: &Painted, peak: f32, pro: bool, window: &mut Window) {
    let (bounds, opacity) = (entry.bounds, entry.meter.opacity);
    let width = bounds.size.width;
    let origin = bounds.origin + point(px(0.), px(4.5));
    let track = Bounds::new(origin, size(width, px(8.)));
    window.paint_quad(rounded_quad(track, 4., tint(BORDER, opacity)));
    let peak = if pro {
        (1. + peak.log10() / 3.).clamp(0., 1.)
    } else {
        peak.max(0.).sqrt().min(1.)
    };
    let stops = if pro {
        [0.70, 0.80, 0.95]
    } else {
        [0.40, 0.75, 0.95]
    };
    let shade = |hex| -> Hsla { tint(hex, opacity) };
    if peak > 0. {
        window.paint_quad(quad(
            track,
            px(4.),
            gpui::linear_gradient(
                90.,
                gpui::linear_color_stop(shade(ONLINE), stops[0]),
                gpui::linear_color_stop(shade(WARNING), stops[1]),
            ),
            px(0.),
            transparent_black(),
            BorderStyle::Solid,
        ));
        if peak > stops[2] {
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(width * stops[2], px(0.)),
                    size(width * (peak - stops[2]), px(8.)),
                ),
                shade(DANGER),
            ));
        }
        if peak < 1. {
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(width * peak, px(0.)),
                    size(width * (1. - peak), px(8.)),
                ),
                color(BORDER),
            ));
        }
    }
    let thumb = origin
        + point(
            (width - px(8.)) * (f32::from(entry.meter.gain) / 100.),
            px(0.),
        );
    window.paint_quad(rounded_quad(
        Bounds::new(thumb, size(px(8.), px(8.))),
        4.,
        tint(FG, opacity),
    ));
}

/// The fader's setting and the peak it leads to, in words.
fn readout(meter: &Meter, peak: f32) -> String {
    let decibels = |amplitude: f32| {
        if amplitude <= 0.000_01 {
            "−∞".to_owned()
        } else {
            format!("{:.1}", 20. * amplitude.log10()).replace('-', "−")
        }
    };
    let gain = f32::from(meter.gain) / 100.;
    let gain = if meter.send { gain } else { gain.powi(3) };
    format!(
        "{}% ({} dB) · {} {} dBFS",
        meter.gain,
        decibels(gain),
        meter.peak_name,
        decibels(peak),
    )
}

/// Keeps its child in place along an axis while the area around it scrolls.
/// The offset is read after the area has clamped it, so the child never
/// drifts from the cells it labels.
pub struct Pinned {
    child: AnyElement,
    scroll: ScrollHandle,
    x: bool,
    y: bool,
}

pub fn pinned(child: impl IntoElement, scroll: &ScrollHandle, x: bool, y: bool) -> Pinned {
    Pinned {
        child: child.into_any_element(),
        scroll: scroll.clone(),
        x,
        y,
    }
}

impl Element for Pinned {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let scrolled = self.scroll.offset();
        let hold = |pin: bool, offset: Pixels| if pin { -offset } else { px(0.) };
        let offset = point(hold(self.x, scrolled.x), hold(self.y, scrolled.y));
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The scroll offset that shows `start..start + len` between the pinned edge
/// and the end of the view.
pub fn reveal(offset: f32, start: f32, len: f32, pinned: f32, view: f32) -> f32 {
    if start + offset < pinned {
        pinned - start
    } else if start + len + offset > view {
        // A strip wider than the view shows its beginning.
        (view - start - len).max(pinned - start)
    } else {
        offset
    }
}

#[test]
fn a_send_reads_as_the_linear_gain_it_applies() {
    let mut board = Board::default();
    // −12 dBFS.
    board.levels.inputs.insert("mic".into(), 0.251_19);
    let meter = |gain: u8, level: u8| Meter {
        key: String::new(),
        title: String::new(),
        source: Source::Input("mic".into()),
        scale: f32::from(gain) / 100. * f32::from(level) / 100.,
        gain,
        send: true,
        peak_name: "est. peak",
        opacity: 1.,
        inset: (0., 0.),
    };
    let text = |gain, level| {
        let meter = meter(gain, level);
        readout(&meter, board.peak(&meter))
    };
    assert_eq!(text(50, 100), "50% (−6.0 dB) · est. peak −18.0 dBFS");
    assert_eq!(text(25, 100), "25% (−12.0 dB) · est. peak −24.0 dBFS");
    assert_eq!(text(75, 100), "75% (−2.5 dB) · est. peak −14.5 dBFS");
    // A hardware input's own level counts once more.
    assert_eq!(text(50, 50), "50% (−6.0 dB) · est. peak −24.0 dBFS");
    assert_eq!(text(0, 100), "0% (−∞ dB) · est. peak −∞ dBFS");
}

#[test]
fn a_focused_cell_scrolls_clear_of_the_pinned_edges() {
    assert_eq!(reveal(-300., 400., 100., 200., 900.), -200.);
    assert_eq!(reveal(0., 850., 100., 200., 900.), -50.);
    assert_eq!(reveal(-10., 400., 100., 200., 900.), -10.);
}
