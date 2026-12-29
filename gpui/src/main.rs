mod appearance;
use gpui::prelude::*;
mod audio;
#[path = "../../shared/bluetooth.rs"]
mod bluetooth;
#[path = "../../shared/equalizer.rs"]
mod equalizer;
mod flow;
mod screens;
mod ui;
mod window_signal;

use std::{
    borrow::Cow,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use audio::{Client, Desktop, Levels};
use gpui::{
    App, Bounds, Context, Image, ImageFormat, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, WindowBounds, WindowDecorations,
    WindowOptions, div, img, px, size,
};
use serde_json::{Value, json};
use ui::{IconName, icon, label};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Screen {
    #[default]
    Mixer,
    Apps,
    Flow,
    Settings,
}

impl Screen {
    fn name(self) -> &'static str {
        match self {
            Self::Mixer => "Mixer",
            Self::Apps => "Apps",
            Self::Flow => "WaveFlow",
            Self::Settings => "Settings",
        }
    }
}

struct Action {
    method: &'static str,
    params: Value,
}

pub struct WaveSink {
    desktop: Desktop,
    levels: Levels,
    outbound: mpsc::Sender<Action>,
    engine_error: Option<String>,
    error: Option<String>,
    replies: std::collections::BTreeMap<String, Value>,
    screen: Screen,
    selected: Option<String>,
    show_ignored: bool,
    profile_menu: bool,
    theme_id: Option<&'static str>,
    dialog: Option<screens::Dialog>,
    field: Option<screens::NameField>,
    input_editor: Option<(screens::Dialog, screens::NameField)>,
    paired: std::collections::BTreeMap<String, String>,
    connecting: Option<String>,
    bluetooth_error: Option<String>,
    elgato_pending: bool,
    elgato_phantom: Option<bool>,
    logo: Arc<Image>,
    focus: gpui::FocusHandle,
    window_active: bool,
    eq_band: usize,
    started: std::time::Instant,
}

impl WaveSink {
    fn new(
        window: &mut Window,
        signal: window_signal::WindowSignal,
        cx: &mut Context<Self>,
    ) -> Self {
        let window_handle = window.window_handle();
        cx.observe_window_activation(window, |app, window, _| {
            app.window_active = window.is_window_active();
            if app.window_active && app.screen == Screen::Settings {
                app.refresh_settings();
            }
        })
        .detach();
        let client = Client::new();
        let (outbound, requests) = mpsc::channel::<Action>();
        let (snapshots, inbound) = mpsc::channel();
        let (replies, results) = mpsc::channel();
        let shared_levels = Arc::new(Mutex::new(Levels::default()));
        let meter_client = client.clone();
        let meter_levels = Arc::downgrade(&shared_levels);
        std::thread::spawn(move || {
            while meter_levels.strong_count() > 0 {
                let _ = meter_client.follow_levels(&meter_levels);
                if let Some(levels) = meter_levels.upgrade()
                    && let Ok(mut frame) = levels.lock()
                {
                    *frame = Levels::default();
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        std::thread::spawn(move || {
            if snapshots.send((client.snapshot(), None)).is_err() {
                return;
            }
            let mut checking_update = None::<std::thread::JoinHandle<()>>;
            loop {
                let mut error = None;
                match requests.recv_timeout(Duration::from_secs(1)) {
                    Ok(first) => {
                        for action in std::iter::once(first).chain(requests.try_iter().take(63)) {
                            let key = action.params["action"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            if key == "check_update" {
                                if checking_update
                                    .as_ref()
                                    .is_none_or(|check| check.is_finished())
                                {
                                    let (client, replies) = (client.clone(), replies.clone());
                                    checking_update = Some(std::thread::spawn(move || {
                                        let value = client
                                            .call(action.method, action.params)
                                            .unwrap_or_else(|error| json!({"error":error}));
                                        let _ = replies.send((key, value));
                                    }));
                                }
                                continue;
                            }
                            match client.call(action.method, action.params) {
                                Ok(value) if !value.is_null() => {
                                    if replies.send((key, value)).is_err() {
                                        return;
                                    }
                                }
                                Ok(_) => {}
                                Err(failure) => error = Some(failure),
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                if snapshots.send((client.snapshot(), error)).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |weak, cx| {
            let mut next_meter = Instant::now();
            let mut animate_flow = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(if animate_flow { 33 } else { 16 }))
                    .await;
                let open = cx.update(|cx| {
                    if signal.pending() {
                        let _ = cx
                            .update_window(window_handle, |_, window, _| window.activate_window());
                    }
                    weak.update(cx, |app, cx| {
                        let mut changed = false;
                        for (key, value) in results.try_iter() {
                            let key = match key.as_str() {
                                "set_panel" => "get_panel".into(),
                                "get_elgato" | "set_elgato" => {
                                    changed |= std::mem::take(&mut app.elgato_pending);
                                    "get_elgato".into()
                                }
                                _ => key,
                            };
                            changed |= app.replies.get(&key) != Some(&value);
                            app.replies.insert(key, value);
                        }
                        for (snapshot, error) in inbound.try_iter() {
                            match snapshot {
                                Ok(desktop) => {
                                    changed |=
                                        app.desktop != desktop || app.engine_error.take().is_some();
                                    if !app.desktop.version.is_empty() {
                                        let trigger = desktop.profiles.iter().find(|profile| {
                                            profile.trigger_device.as_ref().is_some_and(|device| {
                                                desktop
                                                    .outputs
                                                    .iter()
                                                    .any(|output| &output.name == device)
                                                    && !app
                                                        .desktop
                                                        .outputs
                                                        .iter()
                                                        .any(|output| &output.name == device)
                                            })
                                        });
                                        if let Some(profile) = trigger {
                                            app.send("load_profile", json!({"name":profile.name}));
                                        }
                                    }
                                    if app.desktop.engine_reset.is_null()
                                        && !desktop.engine_reset.is_null()
                                    {
                                        app.edit("check_update", json!({}));
                                    }
                                    if app.desktop.omarchy.is_none()
                                        && desktop.omarchy.is_some()
                                        && app.screen == Screen::Settings
                                    {
                                        app.edit("get_panel", json!({}));
                                    }
                                    if app.desktop.omarchy != desktop.omarchy
                                        && app.follows_omarchy()
                                    {
                                        if let Some(omarchy) = &desktop.omarchy {
                                            appearance::follow(omarchy).apply(cx);
                                        } else {
                                            appearance::presets()[0].apply(cx);
                                        }
                                    }
                                    app.desktop = desktop;
                                    app.engine_error = None;
                                }
                                Err(error) if app.engine_error.as_ref() != Some(&error) => {
                                    app.engine_error = Some(error);
                                    changed = true;
                                }
                                Err(_) => {}
                            }
                            if error.is_some() {
                                app.elgato_pending = false;
                                app.error = error;
                                changed = true;
                            }
                        }
                        if matches!(app.screen, Screen::Mixer | Screen::Apps) {
                            let fps = app.meter_fps();
                            if fps == 0 {
                                let quiet = Levels::default();
                                if app.levels != quiet {
                                    app.levels = quiet;
                                    changed = true;
                                }
                            } else if Instant::now() >= next_meter
                                && let Ok(levels) = shared_levels.try_lock()
                            {
                                let interval = Duration::from_secs_f64(1. / fps as f64);
                                let now = Instant::now();
                                next_meter = (next_meter + interval).max(now + interval / 2);
                                if app.levels != *levels {
                                    app.levels = levels.clone();
                                    changed = true;
                                }
                            }
                        }
                        animate_flow = app.screen == Screen::Flow && app.selected.is_some();
                        if changed || animate_flow {
                            cx.notify();
                        }
                    })
                    .is_ok()
                });
                if !open {
                    break;
                }
            }
        })
        .detach();
        Self {
            desktop: Desktop::default(),
            levels: Levels::default(),
            outbound,
            engine_error: None,
            error: None,
            replies: Default::default(),
            screen: Screen::Mixer,
            window_active: window.is_window_active(),
            selected: None,
            focus: cx.focus_handle(),
            eq_band: 0,
            logo: Arc::new(Image {
                format: ImageFormat::Png,
                bytes: include_bytes!("../../assets/WaveSinkIcon.png").to_vec(),
                id: 0x5753,
            }),
            show_ignored: false,
            profile_menu: false,
            theme_id: appearance::saved_id(),
            dialog: None,
            field: None,
            input_editor: None,
            paired: Default::default(),
            connecting: None,
            bluetooth_error: None,
            elgato_pending: false,
            elgato_phantom: None,
            started: std::time::Instant::now(),
        }
    }

    fn meter_fps(&self) -> u64 {
        let fps = self.desktop.prefs["meter_fps"]
            .as_u64()
            .unwrap_or(30)
            .clamp(10, 30);
        if self.window_active {
            return fps;
        }
        match self.desktop.prefs["meter_unfocused"].as_str() {
            Some("off") => 0,
            Some("full") => fps,
            _ => 10,
        }
    }

    fn refresh_settings(&mut self) {
        self.edit("get_hotkeys", json!({}));
        if self.desktop.omarchy.is_some() {
            self.edit("get_panel", json!({}));
        }
    }

    fn follows_omarchy(&self) -> bool {
        self.theme_id.is_none_or(|id| id == "omarchy")
    }

    fn select_theme(&mut self, preset: &appearance::Preset, cx: &mut Context<Self>) {
        match appearance::save(preset.id) {
            Ok(()) => {
                self.theme_id = Some(preset.id);
                preset.apply(cx);
                self.dialog = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn send(&mut self, method: &'static str, params: Value) {
        if self.outbound.send(Action { method, params }).is_ok() {
            self.error = None;
        } else {
            self.error = Some("WaveSink audio connection stopped".into());
        }
    }

    fn edit(&mut self, action: &'static str, mut fields: Value) {
        fields["action"] = json!(action);
        self.send("desktop", fields);
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let profile = self
            .desktop
            .mixer
            .active_profile
            .as_deref()
            .unwrap_or("Profiles");
        let status = if self.engine_error.is_some() {
            "Engine error"
        } else if self.desktop.version.is_empty() {
            "Starting…"
        } else {
            "Engine running"
        };
        let status_color = if self.engine_error.is_some() {
            ui::DANGER
        } else {
            ui::ONLINE
        };
        let mut controls = div().flex().items_center().gap_2();
        if self.desktop.omarchy.is_none()
            && ely_gpui_component::desktop::omarchy_current_dir().is_none()
        {
            controls = controls
                .child(
                    ui::icon_button(
                        "window-min",
                        IconName::Minus,
                        "Minimize",
                        26.,
                        ui::SECONDARY,
                    )
                    .rounded_full()
                    .on_click(|_, w, _| w.minimize_window()),
                )
                .child(
                    ui::icon_button(
                        "window-max",
                        IconName::Square,
                        "Maximize",
                        26.,
                        ui::SECONDARY,
                    )
                    .rounded_full()
                    .on_click(|_, w, _| w.zoom_window()),
                );
        }
        let _ = window;
        div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(48.))
            .flex_shrink_0()
            .pl(px(22.))
            .pr_3()
            .bg(ui::color(ui::SIDEBAR))
            .border_b_1()
            .border_color(ui::color(ui::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(img(self.logo.clone()).w(px(32.)).h(px(32.)).rounded_md())
                    .child(label("WaveSink", 14., ui::FG).font_weight(gpui::FontWeight::SEMIBOLD)),
            )
            .child(
                label(self.screen.name(), 12., ui::MUTED)
                    .border_l_1()
                    .border_color(ui::color(ui::BORDER))
                    .pl_3()
                    .ml_1(),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .id("window-drag")
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.start_window_move()
                    }),
            )
            .child(
                div().relative().child(
                    ui::button("profiles", "Profiles")
                        .h(px(28.))
                        .px_3()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(ui::color(ui::BORDER))
                        .bg(ui::color(ui::SURFACE))
                        .flex()
                        .items_center()
                        .child(icon(IconName::Bookmark, 14., ui::MUTED))
                        .child(label(profile, 12., ui::FG))
                        .child(icon(IconName::ChevronDown, 14., ui::MUTED))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.profile_menu = !app.profile_menu;
                            cx.notify();
                        })),
                ),
            )
            .when_some(self.replies.get("check_update"), |header, status| {
                let latest = status["latest"]
                    .as_str()
                    .filter(|_| status["available"] == true);
                let text = latest.map_or_else(
                    || {
                        format!(
                            "v{}",
                            status["current"].as_str().unwrap_or(&self.desktop.version)
                        )
                    },
                    |tag| format!("Update {}", tag.trim_start_matches('v')),
                );
                header.child(
                    ui::text_button("update", text)
                        .rounded_full()
                        .when(latest.is_some(), |pill| {
                            pill.border_color(ui::color(ui::ACCENT))
                        })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.open_dialog(screens::Dialog::Update, "", window, cx)
                        })),
                )
            })
            .child(
                div()
                    .id("engine-status")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(ui::color(ui::SURFACE))
                    .border_1()
                    .border_color(ui::color(ui::BORDER))
                    .child(
                        div()
                            .size(px(13.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(ui::tint(status_color, 0.16))
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(ui::color(status_color)),
                            ),
                    )
                    .child(label(status, 12., ui::SECONDARY))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|app, _, window, cx| {
                            if !app.desktop.engine_reset.is_null() {
                                app.open_dialog(screens::Dialog::ResetEngine, "", window, cx);
                            }
                        }),
                    ),
            )
            .child(
                controls.child(
                    ui::icon_button("window-close", IconName::X, "Close", 26., ui::SECONDARY)
                        .rounded_full()
                        .on_click(|_, w, _| w.remove_window()),
                ),
            )
    }

    fn nav(
        &self,
        screen: Screen,
        symbol: IconName,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selected = self.screen == screen;
        let color = if selected { ui::ACCENT_FG } else { ui::MUTED };
        ui::button(screen.name(), screen.name())
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .rounded(px(10.))
            .h(px(49.))
            .mx_2()
            .gap(px(3.))
            .text_color(ui::color(color))
            .when(selected, |nav| {
                nav.bg(ui::tint(ui::ACCENT, 0.1)).child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(15.))
                        .h(px(20.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(ui::color(ui::ACCENT)),
                )
            })
            .child(icon(symbol, 23., color))
            .child(label(screen.name(), 9.5, color))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.screen = screen;
                if screen == Screen::Flow && !app.focus.contains_focused(window, cx) {
                    app.focus.focus(window, cx);
                }
                app.selected = None;
                app.profile_menu = false;
                if screen == Screen::Settings {
                    app.refresh_settings();
                }
                cx.notify();
            }))
    }
}

impl Render for WaveSink {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let body = match self.screen {
            Screen::Mixer => self.mixer(width, cx).into_any_element(),
            Screen::Apps => self.apps(cx).into_any_element(),
            Screen::Flow => self.waveflow(width, cx).into_any_element(),
            Screen::Settings => self.settings(window, cx).into_any_element(),
        };
        let profiles = self.profile_menu.then(|| self.profiles(cx));
        let dialog = self
            .dialog
            .clone()
            .map(|model| self.dialog(model, window, cx));
        let scope = ely_gpui_component::primitives::FocusScope::new(&self.focus)
            .root()
            .size_full()
            .child(
                div()
                    .id("wavesink")
                    .size_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .bg(ui::color(ui::MAIN))
                    .text_color(ui::color(ui::FG))
                    .font_family("Fira Code")
                    .text_size(px(15.))
                    .child(self.header(window, cx))
                    .when_some(
                        self.error.as_ref().or(self.engine_error.as_ref()),
                        |outer, error| {
                            outer.child(
                                label(format!("Audio error · {error}"), 12., ui::DANGER)
                                    .px_4()
                                    .py_2()
                                    .bg(ui::tint(ui::DANGER, 0.12)),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .w(px(76.))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .py_3()
                                    .gap(px(2.))
                                    .bg(ui::color(ui::SIDEBAR))
                                    .border_r_1()
                                    .border_color(ui::color(ui::BORDER))
                                    .child(self.nav(Screen::Mixer, IconName::AudioLines, cx))
                                    .child(self.nav(Screen::Apps, IconName::LayoutGrid, cx))
                                    .child(self.nav(Screen::Flow, IconName::Network, cx))
                                    .child(div().flex_1())
                                    .child(self.nav(Screen::Settings, IconName::Settings, cx))
                                    .when(!self.desktop.version.is_empty(), |rail| {
                                        rail.child(
                                            label(
                                                format!("v{}", self.desktop.version),
                                                9.,
                                                ui::MUTED,
                                            )
                                            .text_center()
                                            .mt_1(),
                                        )
                                    }),
                            )
                            .child(body),
                    )
                    .children(profiles)
                    .children(dialog),
            );
        div()
            .size_full()
            .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    app.dismiss_dialog(window, cx);
                    app.selected = None;
                    app.profile_menu = false;
                    cx.notify();
                }
            }))
            .child(scope)
    }
}

fn main() {
    let socket = Client::new().socket_path().with_extension("window.sock");
    let signal = match window_signal::WindowSignal::open(socket) {
        Ok(Some(signal)) => signal,
        Ok(None) => return,
        Err(error) => {
            eprintln!("Could not register the WaveSink window: {error}");
            std::process::exit(1);
        }
    };
    gpui_platform::application()
        .with_assets(appearance::WaveSinkAssets)
        .run(move |cx: &mut App| {
            if let Err(error) = ely_gpui_component::init(cx).and_then(|_| {
                cx.text_system().add_fonts(vec![
                    Cow::Borrowed(include_bytes!(
                        "../../src/styles/fonts/FiraCode-Regular.ttf"
                    )),
                    Cow::Borrowed(include_bytes!("../../src/styles/fonts/FiraCode-Medium.ttf")),
                    Cow::Borrowed(include_bytes!(
                        "../../src/styles/fonts/FiraCode-SemiBold.ttf"
                    )),
                    Cow::Borrowed(include_bytes!("../../src/styles/fonts/FiraCode-Bold.ttf")),
                ])
            }) {
                eprintln!("WaveSink UI initialization failed: {error:#}");
                std::process::exit(1);
            }
            let choice = appearance::saved_id();
            appearance::presets()
                .iter()
                .find(|preset| Some(preset.id) == choice)
                .unwrap_or(&appearance::presets()[0])
                .apply(cx);
            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("WaveSink".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    window_min_size: Some(size(px(960.), px(600.))),
                    ..Default::default()
                },
                |window, cx| {
                    window.set_app_id("us.echo.WaveSink");
                    cx.new(|cx| WaveSink::new(window, signal, cx))
                },
            );
            if let Err(error) = result {
                eprintln!("Could not open WaveSink: {error:#}");
                cx.quit();
            } else {
                cx.activate(true);
            }
        });
}
