mod appearance;
use gpui::prelude::*;
mod audio;
#[path = "../../shared/bluetooth.rs"]
mod bluetooth;
mod board;
#[path = "../../shared/equalizer.rs"]
mod equalizer;
mod flow;
mod screens;
mod ui;
mod window_signal;
mod worker;

use std::{
    borrow::Cow,
    cell::Cell,
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use audio::{Client, Desktop, Levels};
use board::{MeterLayer, SharedBoard};
use ely_gpui_component::primitives::Tooltip;
use gpui::{
    App, Bounds, Context, Entity, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, StyleRefinement, Styled, Window,
    WindowBounds, WindowDecorations, WindowOptions, div, img, px, size,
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

/// A dialog's edits on their way to the engine.
pub struct Saving {
    /// What each edit saves, by its place in the queue.
    steps: Vec<(u64, &'static str)>,
    failed: Vec<(&'static str, String)>,
}

pub enum JobState {
    Running,
    /// The engine went away, as the job makes it do.
    Restarting,
    Done(String),
    Failed(String),
}

/// An update, reset or permission prompt, which runs beside the mixer.
pub struct Job {
    action: &'static str,
    tag: Option<String>,
    /// The engine process it was given to.
    instance: u64,
    state: JobState,
}

impl Job {
    fn busy(&self) -> bool {
        matches!(self.state, JobState::Running | JobState::Restarting)
    }

    /// Whether it ends with a new engine process.
    fn restarts(&self) -> bool {
        matches!(self.action, "install_update" | "reset_engine" | "reset_app")
    }

    /// The engine answered, or its connection ended.
    fn answered(&mut self, result: Result<Value, String>) {
        self.state = match result {
            _ if !self.busy() => return,
            Ok(_) if !self.restarts() => JobState::Done(
                if self.action == "launch_update" {
                    "The update continues in the terminal window."
                } else {
                    "Your desktop has the shortcuts."
                }
                .into(),
            ),
            Ok(_) => JobState::Restarting,
            Err(error) if error == audio::CLOSED && self.restarts() => JobState::Restarting,
            Err(error) => JobState::Failed(error),
        };
    }

    /// An engine is there; a new process means the restart is over.
    fn reconnected(&mut self, instance: u64, version: &str) {
        if !self.busy() || !self.restarts() || instance == self.instance {
            return;
        }
        self.state = match &self.tag {
            Some(tag) if tag.trim_start_matches('v') != version => JobState::Failed(format!(
                "WaveSink restarted but is still version {version}. Nothing was lost; you can try again."
            )),
            Some(_) => JobState::Done(format!("WaveSink {version} is running.")),
            None => JobState::Done("WaveSink is back.".into()),
        };
    }
}

pub struct WaveSink {
    desktop: Desktop,
    board: SharedBoard,
    meters: Arc<worker::Meters>,
    outbound: mpsc::Sender<worker::Action>,
    /// The newest edit sent, and the newest one the shown state includes.
    sent: u64,
    synced: u64,
    /// Fader positions the engine has not confirmed yet.
    held: BTreeMap<String, (u8, u64)>,
    saving: Option<Saving>,
    /// What to fix in the open dialog.
    notice: Option<String>,
    job: Option<Job>,
    /// Tells the worker the screen shows apps or devices.
    watching: Arc<AtomicBool>,
    scroll: gpui::ScrollHandle,
    flow_moving: Cell<bool>,
    dialog_focus: gpui::FocusHandle,
    cancel_focus: gpui::FocusHandle,
    engine_error: Option<String>,
    error: Option<String>,
    replies: BTreeMap<String, Value>,
    screen: Screen,
    selected: Option<String>,
    show_ignored: bool,
    profile_menu: bool,
    theme_id: Option<&'static str>,
    dialog: Option<screens::Dialog>,
    field: Option<screens::NameField>,
    input_editor: Option<(screens::Dialog, screens::NameField)>,
    paired: BTreeMap<String, String>,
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
        cx.on_app_quit(|app, _| {
            app.meters.close();
            worker::finish();
            async {}
        })
        .detach();
        let client = Client::new();
        let meters = worker::Meters::spawn(client.clone());
        let watching = Arc::new(AtomicBool::new(false));
        let (outbound, inbound) = worker::spawn(client, watching.clone());
        cx.spawn(async move |weak, cx| {
            let mut next_meter = Instant::now();
            let mut pause = 16;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(pause))
                    .await;
                let open = cx.update(|cx| {
                    if signal.pending() {
                        let _ = cx
                            .update_window(window_handle, |_, window, _| window.activate_window());
                    }
                    weak.update(cx, |app, cx| {
                        let mut changed = false;
                        for event in inbound.try_iter() {
                            changed |= app.receive(event, cx);
                        }
                        let fps = if app.screen == Screen::Mixer {
                            app.meter_fps()
                        } else {
                            0
                        };
                        app.meters.want(fps > 0);
                        if fps == 0 {
                            app.show_levels(Levels::default(), cx);
                        } else if Instant::now() >= next_meter {
                            let interval = Duration::from_secs_f64(1. / fps as f64);
                            let now = Instant::now();
                            next_meter = (next_meter + interval).max(now + interval / 2);
                            let levels = app.meters.levels.try_lock().map(|l| l.clone()).ok();
                            if let Some(levels) = levels {
                                app.show_levels(levels, cx);
                            }
                        }
                        let animate = app.screen == Screen::Flow && app.flow_moving.get();
                        if changed || animate {
                            cx.notify();
                        }
                        pause = if animate {
                            33
                        } else if fps > 0 || app.synced < app.sent {
                            16
                        } else {
                            // Nothing moves: only news and tray clicks.
                            60
                        };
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
            board: Default::default(),
            meters,
            outbound,
            sent: 0,
            synced: 0,
            held: Default::default(),
            saving: None,
            notice: None,
            job: None,
            watching,
            scroll: Default::default(),
            flow_moving: Cell::new(false),
            dialog_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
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

    fn show_levels(&mut self, levels: Levels, cx: &mut Context<Self>) {
        if self.board.borrow().levels != levels {
            self.board.borrow_mut().levels = levels;
            board::redraw(&self.board, cx);
        }
    }

    /// Take in what the worker brought. True when the window must redraw.
    fn receive(&mut self, event: worker::Event, cx: &mut Context<Self>) -> bool {
        match event {
            worker::Event::Reply(key, value) => {
                let mut changed = false;
                let key = match key.as_str() {
                    "set_panel" => "get_panel".into(),
                    "get_elgato" | "set_elgato" => {
                        changed = std::mem::take(&mut self.elgato_pending);
                        "get_elgato".into()
                    }
                    _ => key,
                };
                changed |= self.replies.get(&key) != Some(&value);
                self.replies.insert(key, value);
                changed
            }
            worker::Event::Job(name, result) if name == "check_update" => {
                let value = result.unwrap_or_else(|error| json!({"error":error}));
                self.replies.insert(name, value);
                true
            }
            worker::Event::Job(name, result) => {
                if name == "configure_hotkeys" {
                    self.edit("get_hotkeys", json!({}));
                }
                if let Some(job) = self.job.as_mut().filter(|job| job.action == name) {
                    job.answered(result);
                }
                self.refresh();
                true
            }
            worker::Event::Synced {
                seq,
                failures,
                view,
            } => {
                let mut changed = false;
                self.synced = seq;
                match view {
                    Ok(worker::View::Everything(desktop)) => {
                        changed |= self.engine_error.take().is_some() || self.desktop != *desktop;
                        self.adopt(*desktop, cx);
                    }
                    Ok(worker::View::Mixer(mixer)) => {
                        changed |= self.engine_error.take().is_some();
                        if self.desktop.mixer != mixer {
                            self.desktop.mixer = mixer;
                            changed = true;
                        }
                    }
                    Err(error) => {
                        changed |= self.engine_error.as_ref() != Some(&error);
                        self.engine_error = Some(error);
                    }
                }
                // The engine has answered for these, so its value counts now.
                let held = self.held.len();
                self.held.retain(|_, (_, sent)| *sent > seq);
                changed |= self.held.len() != held;
                changed | self.settle(seq, failures)
            }
        }
    }

    /// Report failed edits where they were made, and close a dialog whose
    /// edits all went through.
    fn settle(&mut self, seq: u64, failures: Vec<(u64, String)>) -> bool {
        let mut changed = !failures.is_empty();
        if changed {
            self.elgato_pending = false;
        }
        for (failed, error) in failures {
            let step = self.saving.as_mut().and_then(|saving| {
                let (_, name) = *saving.steps.iter().find(|(sent, _)| *sent == failed)?;
                Some((saving, name))
            });
            match step {
                Some((saving, name)) => saving.failed.push((name, error)),
                None => self.error = Some(error),
            }
        }
        if let Some(saving) = self.saving.take_if(|saving| {
            let last = saving.steps.last();
            last.is_none_or(|(sent, _)| *sent <= seq)
        }) {
            changed = true;
            self.notice = saving.outcome();
            if self.notice.is_none() {
                self.dialog = None;
                self.field = None;
            }
        }
        changed
    }

    fn adopt(&mut self, desktop: Desktop, cx: &mut Context<Self>) {
        let restarted = self.desktop.instance != desktop.instance;
        if let Some(job) = &mut self.job {
            job.reconnected(desktop.instance, &desktop.version);
        }
        if (restarted || self.desktop.engine_reset.is_null()) && !desktop.engine_reset.is_null() {
            self.check_update();
        }
        if self.desktop.omarchy.is_none()
            && desktop.omarchy.is_some()
            && self.screen == Screen::Settings
        {
            self.edit("get_panel", json!({}));
        }
        if self.desktop.omarchy != desktop.omarchy && self.follows_omarchy() {
            if let Some(omarchy) = &desktop.omarchy {
                appearance::follow(omarchy).apply(cx);
            } else {
                appearance::presets()[0].apply(cx);
            }
        }
        self.desktop = desktop;
    }

    fn check_update(&mut self) {
        let checking = &self
            .replies
            .get("check_update")
            .map(|r| r["checking"] == true);
        if *checking != Some(true) {
            self.edit("check_update", json!({}));
            self.replies
                .insert("check_update".into(), json!({"checking": true}));
        }
    }

    /// Start an update, reset or permission prompt, one at a time.
    fn start_job(&mut self, action: &'static str, params: Value) {
        if self.job.as_ref().is_some_and(Job::busy) {
            return;
        }
        self.job = Some(Job {
            action,
            tag: (action == "install_update")
                .then(|| params["tag"].as_str().map(str::to_owned))
                .flatten(),
            instance: self.desktop.instance,
            state: JobState::Running,
        });
        self.edit(action, params);
    }

    /// Ask for everything again, for a screen that was not watching.
    fn refresh(&mut self) {
        self.send(worker::REFRESH, json!({}));
    }

    /// Where a fader stands: under the hand that moves it, else as the engine
    /// has it.
    fn gain(&self, key: &str, confirmed: u8) -> u8 {
        self.held.get(key).map_or(confirmed, |(value, _)| *value)
    }

    fn drag(&mut self, key: &str, value: u8, method: &'static str, params: Value) {
        let sent = self.send(method, params);
        self.held.insert(key.to_owned(), (value, sent));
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
        if self.desktop.instance != 0 {
            self.edit("refresh_system", json!({}));
        }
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

    /// Queue an edit and return its place in the queue.
    fn send(&mut self, method: &'static str, params: Value) -> u64 {
        let seq = worker::next_seq();
        if method == "load_profile" {
            self.held.clear();
        }
        let action = worker::Action {
            seq,
            method,
            params,
        };
        if self.outbound.send(action).is_ok() {
            self.sent = seq;
            if method != worker::REFRESH {
                self.error = None;
            }
        } else {
            self.error = Some("WaveSink audio connection stopped".into());
        }
        seq
    }

    fn edit(&mut self, action: &'static str, mut fields: Value) -> u64 {
        fields["action"] = json!(action);
        self.send("desktop", fields)
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let profile = self
            .desktop
            .mixer
            .active_profile
            .as_deref()
            .unwrap_or("Profiles");
        let working = self.job.as_ref().filter(|job| job.busy());
        let status: gpui::SharedString = if let Some(job) = working {
            self.job_phase(job).into()
        } else if self.engine_error.is_some() {
            "Engine error".into()
        } else if self.desktop.version.is_empty() {
            "Starting…".into()
        } else {
            "Engine running".into()
        };
        let status_color = if working.is_some() {
            ui::WARNING
        } else if self.engine_error.is_some() {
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
            .when_some(self.desktop.mixer.solo.clone(), |header, id| {
                let inputs = &self.desktop.mixer.inputs;
                let name = inputs
                    .iter()
                    .find(|input| input.id == id)
                    .map_or("input", |input| input.label.as_str());
                header.child(
                    ui::text_button("exit-solo", format!("Solo · {name}"))
                        .aria_label(format!("Exit solo of {name}"))
                        .border_color(ui::color(ui::ONLINE))
                        .tooltip(Tooltip::text(
                            "Every other input is muted in all mixes. Click to bring them back.",
                        ))
                        .child(label("Exit Solo", 12., ui::ACCENT_FG))
                        .on_click(cx.listener(move |app, _, _, _| {
                            app.send("toggle_solo", json!({"input":id}));
                        })),
                )
            })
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
            .when_some(
                self.replies
                    .get("check_update")
                    .filter(|r| r["checking"] != true),
                |header, status| {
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
                },
            )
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
                                if app.desktop.instance != 0 {
                                    app.edit("refresh_system", json!({}));
                                }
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

    /// What a running job is doing, as far as the engine has said.
    fn job_phase(&self, job: &Job) -> String {
        if matches!(job.state, JobState::Restarting) {
            return "Restarting…".into();
        }
        let phase = self.desktop.job.as_deref().unwrap_or(match job.action {
            "install_update" => "starting the update",
            "launch_update" => "opening a terminal",
            "configure_hotkeys" => "waiting for your desktop",
            _ => "resetting",
        });
        let mut letters = phase.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string());
        format!("{}{}…", first.unwrap_or_default(), letters.as_str())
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
                app.refresh();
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
        let covered = self.dialog.is_some() || self.profile_menu;
        {
            let mut board = self.board.borrow_mut();
            board.restart();
            board.covered = covered;
            board.pro = self.desktop.mixer.meter_pro;
        }
        if self.screen == Screen::Mixer && !covered {
            // The readout is laid out before the controls record their values.
            let board = self.board.clone();
            window.on_next_frame(move |_, cx| board::redraw(&board, cx));
        }
        self.watching
            .store(self.screen != Screen::Mixer || covered, Ordering::Relaxed);
        let width = f32::from(window.viewport_size().width);
        let body = match self.screen {
            Screen::Mixer => self.mixer(width, cx).into_any_element(),
            Screen::Apps => self.apps(cx).into_any_element(),
            Screen::Flow => self.waveflow(width, cx).into_any_element(),
            Screen::Settings => self.settings(window, cx).into_any_element(),
        };
        let (focused, pressed) = (self.board.clone(), self.board.clone());
        ely_gpui_component::primitives::FocusScope::new(&self.focus)
            .root()
            .size_full()
            .child(
                div()
                    .id("wavesink")
                    .capture_key_up(move |_, _, cx| board::focus(&focused, None, cx))
                    .capture_any_mouse_down(move |_, _, cx| board::focus(&pressed, None, cx))
                    .size_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .bg(ui::color(ui::MAIN))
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
                    ),
            )
    }
}

/// Menus and dialogs, drawn over the meters.
struct Overlays(Entity<WaveSink>);

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.clone().update(cx, |app, cx| {
            let profiles = app.profile_menu.then(|| app.profiles(cx));
            let dialog = app
                .dialog
                .clone()
                .map(|model| app.dialog(model, window, cx).into_any_element());
            div()
                .absolute()
                .size_full()
                .children(profiles)
                .children(dialog)
        })
    }
}

/// The window: controls, meters and dialogs as three layers that redraw
/// separately.
struct Shell {
    app: Entity<WaveSink>,
    meters: Entity<MeterLayer>,
    overlays: Entity<Overlays>,
}

impl Shell {
    fn new(
        window: &mut Window,
        signal: window_signal::WindowSignal,
        cx: &mut Context<Self>,
    ) -> Self {
        let app = cx.new(|cx| WaveSink::new(window, signal, cx));
        let board = app.read(cx).board.clone();
        let meters = cx.new(|_| MeterLayer(board.clone()));
        board.borrow_mut().layer = Some(meters.entity_id());
        let overlays = cx.new(|cx| {
            cx.observe(&app, |_, _, cx| cx.notify()).detach();
            Overlays(app.clone())
        });
        Self {
            app,
            meters,
            overlays,
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = || StyleRefinement::default().absolute().size_full();
        div()
            .size_full()
            .relative()
            .text_color(ui::color(ui::FG))
            .font_family("Fira Code")
            .text_size(px(15.))
            .on_key_down(
                cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        shell.app.update(cx, |app, cx| {
                            app.dismiss_dialog(window, cx);
                            app.selected = None;
                            app.profile_menu = false;
                            cx.notify();
                        });
                    }
                }),
            )
            .child(self.app.clone().cached(layer()))
            .child(self.meters.clone())
            .child(self.overlays.clone().cached(layer()))
    }
}

impl Saving {
    /// What to tell the user, or nothing when everything was saved.
    fn outcome(&self) -> Option<String> {
        let (_, error) = self.failed.first()?;
        let failed: Vec<_> = self.failed.iter().map(|(name, _)| *name).collect();
        let saved: Vec<_> = self
            .steps
            .iter()
            .map(|(_, name)| *name)
            .filter(|name| !failed.contains(name))
            .collect();
        let could_not = format!("Could not save the {}: {error}", failed.join(" and "));
        Some(if saved.is_empty() {
            could_not
        } else {
            format!("Saved the {}. {could_not}", saved.join(" and "))
        })
    }
}

#[test]
fn a_partial_save_says_what_was_saved() {
    let mut saving = Saving {
        steps: vec![(1, "name"), (2, "icon"), (3, "outputs")],
        failed: Vec::new(),
    };
    assert_eq!(saving.outcome(), None);
    saving.failed.push(("outputs", "no such device".into()));
    assert_eq!(
        saving.outcome().unwrap(),
        "Saved the name and icon. Could not save the outputs: no such device"
    );
}

#[test]
fn a_job_ends_when_a_new_engine_answers() {
    let job = |tag: Option<&str>| Job {
        action: "install_update",
        tag: tag.map(str::to_owned),
        instance: 1,
        state: JobState::Running,
    };
    let mut update = job(Some("v1.6.0"));
    update.reconnected(1, "1.5.1");
    assert!(update.busy(), "the old engine is still there");
    update.answered(Err(audio::CLOSED.into()));
    assert!(matches!(update.state, JobState::Restarting));
    update.reconnected(2, "1.6.0");
    assert!(matches!(update.state, JobState::Done(_)));
    let mut stuck = job(Some("v1.6.0"));
    stuck.reconnected(2, "1.5.1");
    assert!(matches!(stuck.state, JobState::Failed(_)));
    let mut refused = job(None);
    refused.answered(Err("checksum mismatch".into()));
    assert!(matches!(refused.state, JobState::Failed(_)));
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
                    Cow::Borrowed(include_bytes!("../../assets/fonts/FiraCode-Regular.ttf")),
                    Cow::Borrowed(include_bytes!("../../assets/fonts/FiraCode-Medium.ttf")),
                    Cow::Borrowed(include_bytes!("../../assets/fonts/FiraCode-SemiBold.ttf")),
                    Cow::Borrowed(include_bytes!("../../assets/fonts/FiraCode-Bold.ttf")),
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
                    cx.new(|cx| Shell::new(window, signal, cx))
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
