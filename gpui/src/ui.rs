pub use ely_gpui_component::primitives::IconName;
use ely_gpui_component::{
    forms::Slider,
    primitives::Icon,
    theme::{IconSize, Theme},
};
use gpui::{
    App, BorderStyle, Bounds, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div,
    fill, point, px, quad, rgb, size, svg, transparent_black,
};

pub const MAIN: u32 = 0x0a0a0b;
pub const SIDEBAR: u32 = 0x0f0f10;
pub const SURFACE: u32 = 0x1c1c1e;
pub const HOVER: u32 = 0x232326;
pub const BORDER: u32 = 0x27272a;
pub const EDGE: u32 = 0x36363d;
pub const ACTIVE: u32 = 0x27272b;
pub const ON_ACCENT: u32 = 0xfffffe;
pub const WARNING: u32 = 0xf59e0b;
pub const POPOVER: u32 = 0x2b2b31;
pub const FG: u32 = 0xededef;
pub const SECONDARY: u32 = 0xababb0;
pub const MUTED: u32 = 0x848490;
pub const ACCENT: u32 = 0x5557e0;
pub const ACCENT_FG: u32 = 0x818cf8;
pub const ONLINE: u32 = 0x22c55e;
pub const DANGER: u32 = 0xef4444;

pub fn color(hex: u32) -> Hsla {
    rgb(crate::appearance::substitute(hex)).into()
}

pub fn tint(hex: u32, alpha: f32) -> Hsla {
    Hsla {
        a: alpha,
        ..color(hex)
    }
}

pub fn theme(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.font_family = "Fira Code".into();
        theme.mono_family = theme.font_family.clone();
        let colors = &mut theme.colors;
        colors.bg = color(MAIN);
        colors.surface = color(SURFACE);
        colors.sunken = color(SIDEBAR);
        colors.overlay = color(POPOVER);
        colors.hover = color(HOVER);
        colors.active = color(ACTIVE);
        colors.border = color(EDGE);
        colors.border_strong = color(0x45454e);
        colors.fg = color(FG);
        colors.fg_muted = color(MUTED);
        colors.fg_subtle = color(SECONDARY);
        colors.accent = color(ACCENT);
        colors.accent_hover = color(ACCENT_FG);
        colors.on_accent = color(ON_ACCENT);
        colors.focus = color(ACCENT_FG);
        colors.success = color(ONLINE);
        colors.danger = color(DANGER);
    });
}

pub fn label(text: impl Into<SharedString>, font: f32, hex: u32) -> Div {
    div()
        .text_size(px(font))
        .text_color(color(hex))
        .child(text.into())
}

pub fn icon(name: IconName, side: f32, hex: u32) -> impl IntoElement {
    div()
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(name)
                .size(IconSize::Md)
                .scale(side / 20.)
                .color(color(hex)),
        )
}

pub fn button(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(color(HOVER)))
        .focus_visible(|style| style.border_1().border_color(color(ACCENT_FG)))
}

pub fn text_button(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    button(id, text.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .h(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(color(EDGE))
        .bg(color(MAIN))
        .child(label(text, 13., FG))
}

pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    description: impl Into<SharedString>,
    side: f32,
    hex: u32,
) -> Stateful<Div> {
    button(id, description)
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(color(EDGE))
        .bg(color(ACTIVE))
        .child(icon(name, if side >= 24. { 16. } else { 14. }, hex))
}

pub fn card(width: f32, height: f32, surface: u32) -> Div {
    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .rounded(px(9.))
        .border_1()
        .border_color(color(BORDER))
        .bg(color(surface))
}

pub fn chip(
    name: Option<&str>,
    tint_name: Option<&str>,
    size: f32,
    fallback: IconName,
) -> impl IntoElement {
    div()
        .size(px(size))
        .rounded(px(8.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(color(channel_color(tint_name)))
        .child(match name {
            Some("public" | "globe") => {
                icon(IconName::Globe, size * 0.65, 0xffffff).into_any_element()
            }
            Some(name) => {
                let name = crate::appearance::channel_icon_id(name);
                svg()
                    .path(format!("wavesink/channel/{name}.svg"))
                    .size(px(size * 0.57))
                    .text_color(rgb(0xffffff))
                    .into_any_element()
            }
            None => icon(fallback, size * 0.57, 0xffffff).into_any_element(),
        })
}

pub fn channel_icon(name: Option<&str>, fallback: IconName) -> IconName {
    match name {
        Some("mic") => IconName::Mic,
        Some("chat" | "forum") => IconName::MessageSquare,
        Some("music") => IconName::Music,
        Some("system" | "browser") => IconName::Monitor,
        Some("public") => IconName::Globe,
        Some("headphones") => IconName::Headphones,
        Some("broadcast") => IconName::AudioLines,
        _ => fallback,
    }
}

pub fn channel_color(name: Option<&str>) -> u32 {
    match name.unwrap_or("purple") {
        "slate" => 0x475569,
        "gray" => 0x6b7280,
        "red" => 0xdc2626,
        "orange" => 0xea580c,
        "amber" => 0xd97706,
        "yellow" => 0xca8a04,
        "lime" => 0x65a30d,
        "green" => 0x16a34a,
        "teal" => 0x0f766e,
        "cyan" => 0x0891b2,
        "blue" => 0x2563eb,
        _ => 0x7c3aed,
    }
}

pub fn panel_header(title: &'static str, subtitle: &'static str) -> Div {
    div()
        .flex()
        .items_end()
        .gap_4()
        .pt_5()
        .pb_3()
        .border_b_1()
        .border_color(color(BORDER))
        .child(label(title, 22., FG).font_weight(gpui::FontWeight::BOLD))
        .child(label(subtitle, 13., MUTED).pb(px(3.)))
}

pub fn rounded_quad(bounds: Bounds<Pixels>, radius: f32, fill: Hsla) -> gpui::PaintQuad {
    quad(
        bounds,
        px(radius),
        fill,
        px(0.),
        transparent_black(),
        BorderStyle::Solid,
    )
}

pub fn dot_grid() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, (), window, _| {
            let width = f32::from(bounds.size.width).ceil() as usize;
            let height = f32::from(bounds.size.height).ceil() as usize;
            for y in (0..height).step_by(17) {
                for x in (0..width).step_by(17) {
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            bounds.origin + point(px(x as f32 + 7.5), px(y as f32 + 7.5)),
                            size(px(2.), px(2.)),
                        ),
                        1.,
                        color(BORDER),
                    ));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

pub fn fader(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    gain: u8,
    peak: f32,
    pro: bool,
    disabled: bool,
    on_change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let opacity = if disabled { 0.1 } else { 1. };
    div()
        .id((id.clone(), "meter"))
        .relative()
        .min_w_0()
        .h(px(17.))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let width = bounds.size.width;
                    let origin = bounds.origin + point(px(0.), px(4.5));
                    window.paint_quad(rounded_quad(
                        Bounds::new(origin, size(width, px(8.))),
                        4.,
                        tint(BORDER, opacity),
                    ));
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
                    let green = color(ONLINE);
                    let amber = color(WARNING);
                    let red = color(DANGER);
                    let meter = gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(green, stops[0]),
                        gpui::linear_color_stop(amber, stops[1]),
                    );
                    if peak > 0. {
                        window.paint_quad(quad(
                            Bounds::new(origin, size(width, px(8.))),
                            px(4.),
                            meter,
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
                                red,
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
                    let center =
                        origin + point((width - px(8.)) * (f32::from(gain) / 100.), px(0.));
                    window.paint_quad(rounded_quad(
                        Bounds::new(center, size(px(8.), px(8.))),
                        4.,
                        tint(FG, opacity),
                    ));
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            div().relative().opacity(0.).size_full().child(
                Slider::new(id, gain.into())
                    .label(name)
                    .disabled(disabled)
                    .on_change(on_change),
            ),
        )
}

pub fn app_fader(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    gain: u8,
    on_change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Div {
    let percent = f32::from(gain) / 100.;
    div()
        .relative()
        .min_w_0()
        .h(px(20.))
        .child(
            div()
                .absolute()
                .top(px(7.))
                .left_0()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(color(BORDER))
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(percent))
                        .rounded_full()
                        .bg(color(ACCENT)),
                ),
        )
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(gpui::relative(percent))
                .ml(px(-7.))
                .size(px(14.))
                .rounded_full()
                .bg(color(FG))
                .shadow_sm(),
        )
        .child(
            div().size_full().opacity(0.).child(
                Slider::new(id, gain.into())
                    .label(name)
                    .on_change(on_change),
            ),
        )
}

pub fn volume(gain: u8, pro: bool) -> String {
    if !pro {
        return format!("{gain}%");
    }
    if gain == 0 {
        return "−∞ dB".into();
    }
    format!("{:.1} dB", 60. * (f32::from(gain) / 100.).log10())
}
