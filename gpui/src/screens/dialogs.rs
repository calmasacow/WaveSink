mod elgato;
mod processing;

use ely_gpui_component::{
    forms::{Choice, Input as TextField, InputEvent, Select, TextInput},
    theme::ControlSize,
};
use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, Focusable, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use serde_json::{Value, json};

use super::dialog_button;
use crate::{
    Job, JobState, Saving, WaveSink,
    audio::{AudioApp, Binding, Desktop, Input, Mix},
    ui::*,
};

const COLORS: [&str; 12] = [
    "slate", "gray", "red", "orange", "amber", "yellow", "lime", "green", "teal", "cyan", "blue",
    "purple",
];
const ICONS: [&str; 10] = [
    "generic",
    "game",
    "chat",
    "music",
    "system",
    "mic",
    "broadcast",
    "browser",
    "headphones",
    "public",
];

#[derive(Clone)]
pub enum Dialog {
    Tutorial {
        step: usize,
    },
    Update,
    ResetEngine,
    ResetApp,
    RestorePanel {
        confirm: bool,
    },
    Hotkey {
        id: String,
        label: String,
    },

    NewProfile,
    ProfileTrigger(String),
    DeleteProfile(String),
    NewMix,
    Input {
        id: Option<String>,
        hardware: bool,
        source: Option<String>,
        icon: String,
        color: String,
    },
    Mix {
        id: String,
        icon: String,
        color: String,
        outputs: Vec<Binding>,
    },
    AppOptions(AudioApp),
    Processing {
        id: String,
        hardware: bool,
        config: Value,
    },
    Remove {
        id: String,
        hardware: bool,
        mix: bool,
    },
}

impl Dialog {
    /// Confirms something that cannot be taken back, so Cancel has focus.
    fn destroys(&self) -> bool {
        matches!(
            self,
            Self::ResetEngine
                | Self::ResetApp
                | Self::RestorePanel { .. }
                | Self::DeleteProfile(_)
                | Self::Remove { .. }
        )
    }

    /// Has a text field.
    fn named(&self) -> bool {
        matches!(
            self,
            Self::Hotkey { .. }
                | Self::NewProfile
                | Self::NewMix
                | Self::Input { .. }
                | Self::Mix { .. }
                | Self::AppOptions(_)
        )
    }

    /// What has to be fixed before `name` can be saved.
    fn problem(&self, name: &str) -> Option<&'static str> {
        match self {
            Self::NewMix | Self::Mix { .. } | Self::Input { .. } | Self::NewProfile
                if name.is_empty() =>
            {
                Some("Enter a name.")
            }
            Self::NewMix | Self::Mix { .. } | Self::Input { .. } if name.len() > 24 => {
                Some("That name is too long. Use up to 24 characters.")
            }
            Self::NewProfile if name.len() > 64 => {
                Some("That name is too long. Use up to 64 characters.")
            }
            Self::NewProfile
                if !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')) =>
            {
                Some("Use only letters, digits, spaces, - and _ in a profile name.")
            }
            Self::Input {
                hardware: true,
                source: None,
                ..
            } => Some("Select a hardware source."),
            _ => None,
        }
    }

    pub fn new_input() -> Self {
        Self::Input {
            id: None,
            hardware: false,
            source: None,
            icon: "generic".into(),
            color: "blue".into(),
        }
    }

    pub fn edit_input(input: &Input, desktop: &Desktop) -> Self {
        let hardware = input.kind == "hardware";
        let source = desktop
            .routing
            .inputs
            .iter()
            .find(|item| item.id == input.id)
            .map(|item| item.source_name.clone());
        Self::Input {
            id: Some(input.id.clone()),
            hardware,
            source,
            icon: input
                .icon
                .clone()
                .unwrap_or_else(|| if hardware { "mic" } else { "generic" }.into()),
            color: input.icon_color.clone().unwrap_or_else(|| "blue".into()),
        }
    }

    pub fn edit_mix(mix: &Mix, desktop: &Desktop) -> Self {
        let outputs = desktop
            .routing
            .mixes
            .iter()
            .find(|item| item.id == mix.id)
            .map(|item| item.output_bindings.clone())
            .unwrap_or_default();
        Self::Mix {
            id: mix.id.clone(),
            icon: mix.icon.clone().unwrap_or_else(|| "broadcast".into()),
            color: mix.icon_color.clone().unwrap_or_else(|| "purple".into()),
            outputs,
        }
    }

    pub fn processing(input: &Input, desktop: &Desktop) -> Self {
        let hardware = input.kind == "hardware";
        let config = if hardware {
            desktop
                .routing
                .inputs
                .iter()
                .find(|item| item.id == input.id)
                .map(|item| item.fx.clone())
                .unwrap_or_else(|| json!({}))
        } else {
            desktop
                .eq
                .get(&input.id)
                .cloned()
                .unwrap_or_else(|| json!(crate::equalizer::EqConfig::default()))
        };
        Self::Processing {
            id: input.id.clone(),
            hardware,
            config,
        }
    }
}

impl WaveSink {
    pub fn open_dialog(
        &mut self,
        model: Dialog,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(model, Dialog::Mix { .. }) {
            self.bluetooth_error = None;
            let scan = cx
                .background_executor()
                .spawn(async { crate::bluetooth::paired() });
            cx.spawn(async move |weak, cx| {
                let paired = scan.await.unwrap_or_default();
                let _ = weak.update(cx, |app, cx| {
                    app.paired = paired;
                    cx.notify();
                });
            })
            .detach();
        }
        let input = matches!(model, Dialog::Input { .. });
        let strip = input || matches!(model, Dialog::NewMix | Dialog::Mix { .. });
        let field = cx.new(|cx| {
            let field = TextInput::new(window, cx).label("Name").placeholder("Name");
            if strip { field.max_len(24) } else { field }
        });
        field.update(cx, |field, cx| field.set_text(value, cx));
        cx.subscribe_in(&field, window, |app, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Changed => app.notice = None,
                InputEvent::Submit => app.apply_dialog(window, cx),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        if model.destroys() {
            self.cancel_focus.focus(window, cx);
        } else if model.named() {
            field.focus_handle(cx).focus(window, cx);
        } else {
            self.dialog_focus.focus(window, cx);
        }
        self.notice = None;
        self.saving = None;
        // A finished job has been read by now.
        self.job.take_if(|job| !job.busy());
        // The screen behind may not have been keeping devices fresh.
        self.refresh();
        self.input_editor = None;
        self.elgato_phantom = None;
        if let Dialog::Input {
            id: Some(_),
            hardware: true,
            source: Some(source),
            ..
        } = &model
        {
            self.read_elgato(source);
        }
        self.eq_band = 0;
        if matches!(
            model,
            Dialog::Processing {
                hardware: false,
                ..
            }
        ) && !self.desktop.engine_reset.is_null()
        {
            self.edit("get_eq_presets", json!({}));
        }
        self.dialog = Some(model);
        self.field = Some(field);
        cx.notify();
    }

    pub fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((model, field)) = self.input_editor.take() {
            self.dialog = Some(model);
            field.focus_handle(cx).focus(window, cx);
            self.field = Some(field);
        } else {
            self.dialog = None;
            self.field = None;
            // Edits already sent still land; a failure now shows on top.
            self.saving = None;
            self.notice = None;
        }
        self.elgato_phantom = None;
        cx.notify();
    }

    fn open_input_fx(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .desktop
            .mixer
            .inputs
            .iter()
            .find(|input| input.id == id)
        else {
            return;
        };
        let model = Dialog::processing(input, &self.desktop);
        let parent = self.dialog.clone().zip(self.field.clone());
        self.open_dialog(model, "", window, cx);
        self.input_editor = parent;
    }

    pub fn change_processing(&mut self, edit: impl FnOnce(&mut Value)) {
        let Some(Dialog::Processing {
            id,
            hardware,
            config,
        }) = &mut self.dialog
        else {
            return;
        };
        let before = config.clone();
        edit(config);
        if *config != before {
            let (action, params) = if *hardware {
                ("set_fx", json!({"id":id,"fx":config}))
            } else {
                ("set_eq", json!({"id":id,"config":config}))
            };
            self.edit(action, params);
        }
    }

    fn apply_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .field
            .as_ref()
            .map(|field| field.read(cx).text().trim())
            .unwrap_or("")
            .to_owned();
        // A second press must not send the edits twice.
        let Some(dialog) = self.dialog.clone().filter(|_| self.saving.is_none()) else {
            return;
        };
        if let Some(problem) = dialog.problem(&value) {
            self.notice = Some(problem.into());
            if let Some(field) = &self.field {
                field.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
            return;
        }
        // After a partial save, what failed is sent again even if the engine
        // now reports the value asked for.
        let retrying = self.notice.take().is_some();
        let mut steps = Vec::new();
        match dialog {
            Dialog::ResetEngine => {
                // The engine refuses if this is no longer its command.
                let command = self.desktop.engine_reset["command"].clone();
                self.start_job("reset_engine", json!({"command":command}));
            }
            Dialog::ResetApp => self.start_job("reset_app", json!({})),
            Dialog::RestorePanel { confirm: false } => {
                self.dialog = Some(Dialog::RestorePanel { confirm: true });
                self.cancel_focus.focus(window, cx);
            }
            Dialog::RestorePanel { confirm: true } => {
                steps.push((self.edit("set_panel", json!({"enabled":false})), "panel"));
            }
            Dialog::Hotkey { id, .. } => {
                let sent = self.edit("set_hotkey", json!({"id":id,"trigger":value}));
                steps.push((sent, "shortcut"));
                self.edit("get_hotkeys", json!({}));
            }
            Dialog::NewProfile => {
                steps.push((
                    self.edit("create_profile", json!({"name":value})),
                    "profile",
                ));
            }
            Dialog::DeleteProfile(name) => {
                let sent = self.edit("delete_profile", json!({"name":name}));
                steps.push((sent, "change"));
            }
            Dialog::NewMix => steps.push((self.edit("add_mix", json!({"label":value})), "mix")),
            Dialog::Input {
                id,
                hardware,
                source,
                icon,
                color,
            } => {
                let source = source.filter(|_| hardware);
                let sent = self.edit(
                    if id.is_some() {
                        "edit_input"
                    } else {
                        "add_input"
                    },
                    json!({"id":id,"label":value,"source":source,"icon":icon,"color":color}),
                );
                steps.push((sent, "input"));
            }
            Dialog::Mix {
                id,
                icon,
                color,
                outputs,
            } => {
                let saved = self.desktop.mixer.mixes.iter().find(|mix| mix.id == id);
                // Renaming rebuilds the mix's node, so only when it changed.
                let rename = saved.is_some_and(|mix| mix.label != value);
                let redraw = saved.is_none_or(|mix| {
                    mix.icon.as_deref() != Some(&icon) || mix.icon_color.as_deref() != Some(&color)
                });
                let routes = self.desktop.routing.mixes.iter().find(|mix| mix.id == id);
                let rewire = retrying
                    || self.desktop.mix_issues.contains_key(&id)
                    || routes.is_none_or(|mix| mix.output_bindings != outputs);
                if rename {
                    let sent = self.edit("rename_mix", json!({"id":id,"label":value}));
                    steps.push((sent, "name"));
                }
                if redraw {
                    let params = json!({"id":id,"icon":icon,"color":color});
                    steps.push((self.edit("edit_mix_icon", params), "icon"));
                }
                if rewire {
                    let sent = self.edit("set_mix_outputs", json!({"id":id,"outputs":outputs}));
                    steps.push((sent, "outputs"));
                }
                if steps.is_empty() {
                    self.dialog = None;
                }
            }
            Dialog::AppOptions(app) => {
                let sent = self.edit(
                    "rename_app",
                    json!({"prop":app.match_prop,"value":app.match_value,"alias":value}),
                );
                steps.push((sent, "name"));
            }
            Dialog::Remove { id, hardware, mix } => {
                let sent = self.edit(
                    if mix { "remove_mix" } else { "remove_input" },
                    json!({"id":id,"hardware":hardware}),
                );
                steps.push((sent, "change"));
            }
            _ => return,
        }
        if !steps.is_empty() {
            self.saving = Some(Saving {
                steps,
                failed: Vec::new(),
            });
        }
        cx.notify();
    }

    fn connect_button(&self, key: &str, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let key = key.to_owned();
        let pending = self.connecting.as_ref() == Some(&key);
        text_button(
            format!("connect:{key}"),
            if pending {
                "Connecting…"
            } else {
                "Connect Audio"
            },
        )
        .flex_shrink_0()
        .on_click(cx.listener(move |app, _, _, cx| {
            if app.connecting.is_some() {
                return;
            }
            app.connecting = Some(key.clone());
            app.bluetooth_error = None;
            let key = key.clone();
            let task = cx
                .background_executor()
                .spawn(async move { crate::bluetooth::connect(&key) });
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |app, cx| {
                    app.connecting = None;
                    app.bluetooth_error = result.err();
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
        }))
    }

    /// Where a job stands, for the dialog that started it.
    fn job_status(&self, job: &Job) -> Div {
        match &job.state {
            JobState::Running | JobState::Restarting => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(label(self.job_phase(job), 13., FG))
                .child(label(
                    "This goes on if you close the dialog. The title bar shows when it is done.",
                    12.,
                    MUTED,
                )),
            JobState::Done(message) => label(message.clone(), 13., ONLINE),
            JobState::Failed(error) => label(error.clone(), 13., DANGER),
        }
    }

    fn job_of(&self, actions: &[&str]) -> Option<&Job> {
        self.job
            .as_ref()
            .filter(|job| actions.contains(&job.action))
    }

    pub fn dialog(
        &self,
        model: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let title = match &model {
            Dialog::ResetEngine => "Reset audio engine?",
            Dialog::ResetApp => "Reset WaveSink?",
            Dialog::RestorePanel { confirm: false } => "Restore OS audio panel?",
            Dialog::RestorePanel { confirm: true } => "Are you sure?",
            Dialog::Hotkey { .. } => "Edit shortcut",
            Dialog::Tutorial { step: 0 } => "Your sound, on a board",
            Dialog::Tutorial { step: 1 } => "Sort your apps",
            Dialog::Tutorial { step: 2 } => "Microphone",
            Dialog::Tutorial { .. } => "That's the tour",
            Dialog::Update => "WaveSink update",
            Dialog::NewProfile => "New profile",
            Dialog::ProfileTrigger(_) => "Auto-load when this device connects",
            Dialog::DeleteProfile(_) => "Delete profile?",
            Dialog::NewMix => "New mix",
            Dialog::Input { id: None, .. } => "New input",
            Dialog::Input { .. } => "Edit input",
            Dialog::Mix { .. } => "Edit mix",
            Dialog::AppOptions(_) => "App options",
            Dialog::Processing { hardware: true, .. } => "Audio FX",
            Dialog::Processing { .. } => "Equalizer",
            Dialog::Remove { mix: true, .. } => "Remove mix?",
            Dialog::Remove { .. } => "Remove input?",
        };
        let title: gpui::SharedString = match &model {
            Dialog::Input { id: Some(id), .. } => self
                .desktop
                .mixer
                .inputs
                .iter()
                .find(|input| &input.id == id)
                .map_or_else(
                    || title.into(),
                    |input| format!("Edit {}", input.label).into(),
                ),
            Dialog::Processing { id, hardware, .. } => {
                let label = self
                    .desktop
                    .mixer
                    .inputs
                    .iter()
                    .find(|input| &input.id == id)
                    .map(|input| input.label.as_str());
                match (label, hardware) {
                    (Some(label), true) => format!("{label} Audio FX").into(),
                    (Some(label), false) => format!("{label} - Equalizer").into(),
                    _ => title.into(),
                }
            }
            _ => title.into(),
        };
        let (dialog_width, max_height) = match model {
            Dialog::Processing {
                hardware: false, ..
            } => (860., 0.95),
            Dialog::Processing { hardware: true, .. } => (760., 0.9),
            Dialog::Input { id: Some(_), .. } => (380., 0.95),
            _ => (460., 0.88),
        };
        let processing = matches!(model, Dialog::Processing { .. });
        let edit_input = if let Dialog::Input {
            id: Some(id),
            hardware,
            ..
        } = &model
        {
            Some((id.clone(), *hardware))
        } else {
            None
        };
        let field = self.field.as_ref().map(TextField::new);
        let action = match &model {
            Dialog::NewProfile | Dialog::NewMix | Dialog::Input { id: None, .. } => "Create",
            Dialog::Input { .. } => "Done",
            Dialog::Remove { .. } => "Remove",
            Dialog::DeleteProfile(_) => "Delete",
            Dialog::ResetEngine | Dialog::ResetApp => "Reset",
            Dialog::RestorePanel { confirm: false } => "Continue",
            Dialog::RestorePanel { confirm: true } => "Restore OS panel",
            _ => "Save",
        };
        let has_action = !matches!(
            model,
            Dialog::ProfileTrigger(_)
                | Dialog::Tutorial { .. }
                | Dialog::Update
                | Dialog::Processing { .. }
        );
        let destroys = model.destroys();
        let job = match &model {
            Dialog::Update => self.job_of(&["install_update", "launch_update"]),
            Dialog::ResetEngine => self.job_of(&["reset_engine"]),
            Dialog::ResetApp => self.job_of(&["reset_app"]),
            _ => None,
        };
        // Another slow action is running, or this one is.
        let occupied = self.job.as_ref().is_some_and(Job::busy);
        let finished = job.is_some_and(|job| matches!(job.state, JobState::Done(_)));
        let blocked = occupied && matches!(model, Dialog::ResetEngine | Dialog::ResetApp);
        let status = job.map(|job| self.job_status(job));
        let mut content = div().flex().flex_col().gap_3();
        match model {
            Dialog::Tutorial { step } => {
                let (message, mark) = match step {
                    0 => (
                        "Every app's audio lands on a channel you control. Send each channel to your ears, and tap any group as a recording.",
                        IconName::AudioLines,
                    ),
                    1 => (
                        "New apps appear on their own. Drop each onto a channel and WaveSink keeps it there next time.",
                        IconName::LayoutGrid,
                    ),
                    2 => (
                        "Run your mic through a noise gate, compressor, and limiter. Then choose the mix in Discord or OBS.",
                        IconName::Mic,
                    ),
                    _ => (
                        "Channels, apps and the mic are ready to use.",
                        IconName::Check,
                    ),
                };
                content = content
                    .child(icon(mark, 40., ACCENT_FG))
                    .child(label(message, 13., SECONDARY));
                if step == 0 {
                    content = content.child(div().flex().gap_2().items_center().children(
                        ["Apps", "→", "Channels", "→", "Your ears"].map(|part| {
                            label(part, 12., FG)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(color(SURFACE))
                        }),
                    ));
                    content = content.child(div().flex().justify_center().gap_2().children(
                        ["↳", "Mixes", "→", "OBS / recorder"].map(|part| {
                            label(part, 12., FG)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(color(SURFACE))
                        }),
                    ));
                }
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(step > 0, |row| {
                            row.child(dialog_button("tour-back", "Back", false).on_click(
                                cx.listener(move |app, _, _, cx| {
                                    app.dialog = Some(Dialog::Tutorial { step: step - 1 });
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(div().flex_1())
                        .children((0..4).map(|index| {
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(color(if index == step { ACCENT_FG } else { BORDER }))
                        }))
                        .child(div().flex_1())
                        .child(
                            dialog_button(
                                "tour-next",
                                if step >= 3 { "Done" } else { "Next" },
                                true,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.dialog =
                                        (step < 3).then_some(Dialog::Tutorial { step: step + 1 });
                                    cx.notify();
                                },
                            )),
                        ),
                );
            }
            Dialog::Update => {
                if let Some(update) = self.replies.get("check_update") {
                    if update["checking"] == true {
                        content =
                            content.child(label("Checking GitHub for updates…", 13., SECONDARY));
                    } else if let Some(latest) = update["latest"]
                        .as_str()
                        .filter(|_| update["available"] == true)
                    {
                        let tag = latest.to_owned();
                        content = content.child(label(
                            format!("WaveSink {latest} is available."),
                            13.,
                            FG,
                        ));
                        if let Some(command) = update["command"].as_str() {
                            let command = command.to_owned();
                            content = content
                                .child(
                                    label(command.clone(), 12., SECONDARY)
                                        .p_2()
                                        .bg(color(MAIN))
                                        .rounded_md(),
                                )
                                .child(
                                    dialog_button("copy-update", "Copy command", false).on_click(
                                        move |_, _, cx| {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                command.clone(),
                                            ));
                                        },
                                    ),
                                );
                        }
                        match update_action(update) {
                            Ok(action) => {
                                content = content.child(
                                    dialog_button("install-update", "Install update", true)
                                        .loading(occupied)
                                        .disabled(finished)
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.start_job(action, json!({"tag":tag}));
                                            cx.notify();
                                        })),
                                );
                            }
                            Err(hint) => {
                                content = content.child(label(hint, 13., SECONDARY))
                                    .child(dialog_button("release-page", "Open release downloads", true)
                                        .on_click(|_, _, cx| cx.open_url("https://github.com/calmasacow/WaveSink/releases/latest")));
                            }
                        }
                    } else {
                        content = content.child(label(
                            update["error"]
                                .as_str()
                                .unwrap_or("WaveSink is up to date.")
                                .to_owned(),
                            13.,
                            SECONDARY,
                        ));
                    }
                }
                if self
                    .replies
                    .get("check_update")
                    .is_none_or(|s| s["checking"] != true)
                {
                    content = content.child(
                        dialog_button("check-update", "Check again", false).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.check_update();
                                cx.notify();
                            },
                        )),
                    );
                }
            }

            Dialog::ResetEngine => {
                content = content
                    .child(label(
                        "Audio drops out for a few seconds while PipeWire and WaveSink restart.",
                        13.,
                        SECONDARY,
                    ))
                    .child(label(
                        self.desktop.engine_reset["command"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        12.,
                        MUTED,
                    ));
            }
            Dialog::ResetApp => {
                content = content.child(label(
                    "Erase all channels, mixes, profiles, app history and preferences.",
                    13.,
                    SECONDARY,
                ));
            }
            Dialog::RestorePanel { confirm } => {
                let message = if confirm {
                    "To put this panel back, open Settings › Omarchy and choose Enable WaveSink panel."
                } else {
                    "This will restore the default OS audio panel and preserve previous panel customizations."
                };
                content = content.child(label(message, 13., SECONDARY));
            }
            Dialog::Hotkey {
                label: shortcut, ..
            } => {
                content = content
                    .child(label(shortcut, 12., SECONDARY))
                    .children(field);
            }
            Dialog::NewProfile => {
                content = content.children(field);
            }
            Dialog::DeleteProfile(name) => {
                content = content.child(label(format!("Delete \"{name}\"?"), 13., SECONDARY));
            }
            Dialog::ProfileTrigger(name) => {
                content = content
                    .child(label(name.clone(), 12., MUTED))
                    .child(label(
                        "Happens whenever the device connects, even with this window closed. The profile's routes and microphone settings apply at once. If several profiles match, the first by name loads.",
                        12.,
                        SECONDARY,
                    ));
                let active = self
                    .desktop
                    .profiles
                    .iter()
                    .find(|p| p.name == name)
                    .and_then(|p| p.trigger_device.as_deref())
                    .unwrap_or("");
                let choices = std::iter::once(("", "No auto-switch")).chain(
                    self.desktop
                        .outputs
                        .iter()
                        .map(|device| (device.name.as_str(), device.description.as_str())),
                );
                for (id, title) in choices {
                    let name = name.clone();
                    let device = id.to_owned();
                    content = content.child(
                        text_button(format!("trigger:{id}"), title.to_owned())
                            .justify_start()
                            .when(active == id, |b| b.border_color(color(ACCENT)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.edit(
                                    "set_profile_trigger",
                                    json!({"name":name,"device":device}),
                                );
                                app.dialog = None;
                                cx.notify();
                            })),
                    );
                }
            }
            Dialog::NewMix => {
                content = content.children(field);
            }
            Dialog::Input {
                id,
                hardware,
                source,
                icon: mark,
                color: tint_name,
            } => {
                let editing = id.is_some();
                if let Some(id) = &id {
                    let fx_id = id.clone();
                    let name = self
                        .field
                        .as_ref()
                        .map(|field| field.read(cx).text().to_owned())
                        .filter(|name| !name.is_empty())
                        .or_else(|| {
                            self.desktop
                                .mixer
                                .inputs
                                .iter()
                                .find(|input| input.id == *id)
                                .map(|input| input.label.clone())
                        })
                        .unwrap_or_default();
                    content = content
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .mb_4()
                                .child(chip(
                                    Some(&mark),
                                    Some(&tint_name),
                                    44.,
                                    IconName::AudioLines,
                                ))
                                .child(
                                    label(name, 14., FG)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .flex_1()
                                        .truncate(),
                                )
                                .when(hardware, |row| {
                                    row.child(
                                        dialog_button("input-audio-fx", "Audio FX", false)
                                            .size(ControlSize::Lg)
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.open_input_fx(&fx_id, window, cx);
                                            })),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(label("NAME", 12., SECONDARY))
                                .child(
                                    div().w(px(192.)).children(
                                        self.field.as_ref().map(|field| {
                                            TextField::new(field).size(ControlSize::Lg)
                                        }),
                                    ),
                                ),
                        );
                }
                if id.is_none() {
                    content = content.child(div().flex().gap_2().children(
                        [(false, "Software channel"), (true, "Hardware source")].map(
                            |(kind, title)| {
                                text_button(title, title)
                                    .when(kind == hardware, |b| b.border_color(color(ACCENT)))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        if let Some(Dialog::Input { hardware, .. }) =
                                            &mut app.dialog
                                        {
                                            *hardware = kind;
                                        }
                                        cx.notify();
                                    }))
                            },
                        ),
                    ));
                }
                if hardware {
                    let mut devices = self
                        .desktop
                        .inputs
                        .iter()
                        .filter(|device| !device.name.starts_with("sink_"))
                        .collect::<Vec<_>>();
                    devices.sort_by(|a, b| {
                        a.description.cmp(&b.description).then(a.name.cmp(&b.name))
                    });
                    let unavailable = source
                        .as_ref()
                        .filter(|name| !devices.iter().any(|device| device.name == **name));
                    let options = devices
                        .iter()
                        .map(|device| Choice::new(device.name.clone(), device.description.clone()))
                        .chain(unavailable.map(|name| {
                            Choice::new(name.clone(), format!("{name} (unavailable)"))
                        }));
                    let picker = Select::new("hardware-source", options)
                        .size(if editing {
                            ControlSize::Lg
                        } else {
                            ControlSize::Md
                        })
                        .label("Hardware source")
                        .placeholder(if devices.is_empty() {
                            "No hardware inputs detected"
                        } else {
                            "Select source"
                        })
                        .selected(source.clone().unwrap_or_default())
                        .disabled(devices.is_empty())
                        .on_change(cx.listener(move |app, name: &gpui::SharedString, _, cx| {
                            if let Some(Dialog::Input { source, .. }) = &mut app.dialog {
                                *source = Some(name.to_string());
                            }
                            if editing {
                                app.read_elgato(name.as_ref());
                            }
                            cx.notify();
                        }));
                    content = content.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(label("HARDWARE SOURCE", 12., SECONDARY))
                            .child(picker),
                    );
                    if editing && let Some(source) = &source {
                        content = content.child(elgato::controls(self, source, window, cx));
                    }
                }
                if !editing {
                    content = content.children(field);
                }
                content = content.child(icon_picker(
                    &mark,
                    &tint_name,
                    if editing {
                        IconPicker::EditInput
                    } else {
                        IconPicker::NewInput
                    },
                    cx,
                ));
            }
            Dialog::Mix {
                id,
                icon: mark,
                color: tint_name,
                outputs,
            } => {
                content = content
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(chip(
                                Some(&mark),
                                Some(&tint_name),
                                34.,
                                IconName::AudioLines,
                            ))
                            .child(div().flex_1().min_w_0().children(field)),
                    )
                    .child(icon_picker(&mark, &tint_name, IconPicker::Mix, cx))
                    .child(label("HARDWARE OUTPUTS", 11., MUTED));
                let system = self.desktop.outputs.iter().find(|device| device.is_default);
                let system = system.map_or("System default".into(), |device| {
                    format!("System default · {}", device.description)
                });
                let list = std::iter::once(("@default", system.as_str())).chain(
                    self.desktop
                        .outputs
                        .iter()
                        .map(|device| (device.name.as_str(), device.description.as_str())),
                );
                // Two monitors of one model differ only in their port.
                let twins = |title: &str| {
                    let outputs = &self.desktop.outputs;
                    outputs.iter().filter(|o| o.description == title).count() > 1
                };
                for (name, title) in list {
                    let enabled = outputs
                        .iter()
                        .any(|output| output.device == name && output.enabled);
                    content = content.child(output_row(
                        title,
                        twins(title).then(|| label(name.to_owned(), 11., MUTED)),
                        toggle_output(name.to_owned(), title, enabled, cx),
                    ));
                }
                // Saved outputs that are not connected stay editable.
                let mut offline = Vec::new();
                for binding in outputs.iter().filter(|binding| {
                    binding.device != "@default"
                        && !self
                            .desktop
                            .outputs
                            .iter()
                            .any(|o| o.name == binding.device)
                }) {
                    let paired = self
                        .paired
                        .iter()
                        .find(|(key, _)| binding.device.starts_with(*key));
                    offline.extend(paired.map(|(key, _)| key));
                    let title = paired
                        .map(|(_, alias)| alias)
                        .or(binding.display.as_ref())
                        .unwrap_or(&binding.device);
                    let note = if title == &binding.device {
                        "Disconnected".to_owned()
                    } else {
                        format!("Disconnected · {}", binding.device)
                    };
                    let device = binding.device.clone();
                    let controls = div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .children(paired.map(|(key, _)| self.connect_button(key, cx)))
                        .child(toggle_output(device.clone(), title, binding.enabled, cx))
                        .child(
                            icon_button(
                                format!("forget:{device}"),
                                IconName::X,
                                format!("Remove {title} from this mix"),
                                22.,
                                MUTED,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    if let Some(Dialog::Mix { outputs, .. }) = &mut app.dialog {
                                        outputs.retain(|output| output.device != device);
                                    }
                                    cx.notify();
                                },
                            )),
                        );
                    content =
                        content.child(output_row(title, Some(label(note, 11., WARNING)), controls));
                }
                for (key, alias) in &self.paired {
                    let connected = self.desktop.outputs.iter().any(|d| d.name.starts_with(key));
                    if connected || offline.contains(&key) {
                        continue;
                    }
                    content = content.child(output_row(
                        alias,
                        Some(label("Audio disconnected", 11., MUTED)),
                        self.connect_button(key, cx),
                    ));
                }
                if let Some(issue) = self.desktop.mix_issues.get(&id) {
                    let retry = id.clone();
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                label(format!("This mix is not complete: {issue}"), 12., DANGER)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(text_button("retry-mix", "Retry").on_click(cx.listener(
                                move |app, _, _, _| {
                                    app.edit("retry_mix", json!({"id":retry}));
                                },
                            ))),
                    );
                }
                if let Some(error) = &self.bluetooth_error {
                    content = content.child(label(error.clone(), 12., DANGER));
                }
                content = content.child(remove_button(id, false, true, "Remove", cx));
            }
            Dialog::AppOptions(app) => {
                let ignored = app.clone();
                content=content.child(label(app.display_name.clone(),12.,MUTED)).children(field)
                    .child(dialog_button("ignore",if app.ignored {"Show app"}else{"Ignore app"},false).on_click(cx.listener(move|view,_,_,cx|{
                        view.edit("ignore_app",json!({"prop":ignored.match_prop,"value":ignored.match_value,"ignored":!ignored.ignored}));view.dialog=None;cx.notify();
                    })))
                    .child(dialog_button("forget","Forget app",false).variant(ely_gpui_component::buttons::ButtonVariant::Danger).on_click(cx.listener(move|view,_,_,cx|{
                        view.edit("forget_app",json!({"prop":app.match_prop,"value":app.match_value}));view.dialog=None;cx.notify();
                    })));
            }
            Dialog::Processing {
                hardware: true,
                config,
                ..
            } => {
                content = content.child(processing::hardware_fx(&config, cx));
            }
            Dialog::Processing { config, id, .. } => {
                content = content.child(processing::equalizer(&id, &config, self, window, cx));
            }
            Dialog::Remove { .. } => {
                content = content.child(label(
                    "This removes the strip and its routes.",
                    13.,
                    SECONDARY,
                ));
            }
        }
        let saving = self.saving.is_some();
        let notice = self.notice.clone().map(|notice| label(notice, 12., DANGER));
        ely_gpui_component::primitives::FocusScope::new(&self.dialog_focus)
            .trap()
            .node("dialog", gpui::Role::Dialog, title.clone(), None)
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint(0x000000, 0.6))
            .child(
                div()
                    .id("dialog-backdrop")
                    .absolute()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, window, cx| app.dismiss_dialog(window, cx)),
                    ),
            )
            .child(
                div()
                    .relative()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(px(dialog_width))
                    .max_h(gpui::relative(max_height))
                    .p_5()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(color(0x45454e))
                    .bg(color(POPOVER))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                label(title, 17., FG)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(
                                icon_button(
                                    "close-dialog",
                                    IconName::X,
                                    "Close dialog",
                                    24.,
                                    MUTED,
                                )
                                .when(processing || edit_input.is_some(), |button| {
                                    button.border_0().bg(gpui::transparent_black())
                                })
                                .on_click(
                                    cx.listener(|app, _, window, cx| {
                                        app.dismiss_dialog(window, cx)
                                    }),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("dialog-scroll")
                            .overflow_y_scroll()
                            .min_h_0()
                            .child(content),
                    )
                    .children(status)
                    .children(notice)
                    .when(has_action, |body| {
                        let done = dialog_button("apply-dialog", action, true)
                            .loading(saving || blocked)
                            .disabled(finished)
                            .on_click(
                                cx.listener(|app, _, window, cx| app.apply_dialog(window, cx)),
                            );
                        let close = if finished || blocked {
                            "Close"
                        } else {
                            "Cancel"
                        };
                        let cancel = dialog_button("cancel-dialog", close, false)
                            .when(destroys, |button| button.focus_handle(&self.cancel_focus))
                            .on_click(
                                cx.listener(|app, _, window, cx| app.dismiss_dialog(window, cx)),
                            );
                        let footer = div().flex().justify_end().gap_2();
                        body.child(if let Some((id, hardware)) = edit_input {
                            footer
                                .mt_4()
                                .child(remove_button(id, hardware, false, "Remove input", cx))
                                .child(done.size(ControlSize::Lg))
                                .child(cancel.size(ControlSize::Lg))
                        } else {
                            footer.child(cancel).child(done)
                        })
                    }),
            )
    }
}

fn output_row(title: &str, note: Option<Div>, controls: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(label(title.to_owned(), 12., FG))
                .children(note),
        )
        .child(controls)
}

fn toggle_output(
    device: String,
    name: &str,
    enabled: bool,
    cx: &Context<WaveSink>,
) -> impl IntoElement + use<> {
    let title = format!("{} {name}", if enabled { "Disable" } else { "Enable" });
    button(format!("output:{device}"), title)
        .flex_shrink_0()
        .w(px(35.))
        .h(px(20.))
        .p(px(3.))
        .rounded_full()
        .bg(color(if enabled { ACCENT } else { BORDER }))
        .flex()
        .items_center()
        .when(enabled, |b| b.justify_end())
        .child(div().size(px(14.)).rounded_full().bg(color(FG)))
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(Dialog::Mix { outputs, .. }) = &mut app.dialog {
                match outputs.iter_mut().find(|output| output.device == device) {
                    Some(output) => output.enabled = !enabled,
                    None => outputs.push(Binding {
                        device: device.clone(),
                        enabled: true,
                        display: None,
                    }),
                }
            }
            cx.notify();
        }))
}

#[derive(Clone, Copy)]
enum IconPicker {
    NewInput,
    EditInput,
    Mix,
}

fn icon_picker(mark: &str, tint_name: &str, mode: IconPicker, cx: &Context<WaveSink>) -> Div {
    let (icons, columns, size) = match mode {
        IconPicker::NewInput => (&ICONS[..], 5, 42.),
        IconPicker::EditInput => (&crate::appearance::CHANNEL_ICONS[..], 5, 38.),
        IconPicker::Mix => (&ICONS[..], ICONS.len(), 25.),
    };
    let editing = matches!(mode, IconPicker::EditInput);
    let mix = matches!(mode, IconPicker::Mix);
    let mark = crate::appearance::channel_icon_id(mark);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(label("ICON", 12., SECONDARY))
        .child(
            div()
                .flex()
                .flex_col()
                .when(editing, |grid| grid.pt_4().pb_3().gap_2())
                .when(!editing, |grid| grid.gap_2())
                .children(icons.chunks(columns).map(|row| {
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(editing, |row| row.justify_between())
                        .children(row.iter().map(|&name| {
                            button(format!("icon:{name}"), name)
                                .p_1()
                                .rounded_md()
                                .when(editing, |tile| {
                                    tile.size(px(52.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .border_2()
                                        .border_color(gpui::transparent_black())
                                })
                                .when(mark == name && editing, |tile| {
                                    tile.border_color(color(ACCENT))
                                })
                                .when(mark == name && !editing, |tile| tile.bg(tint(ACCENT, 0.25)))
                                .child(chip(
                                    Some(name),
                                    Some(tint_name),
                                    size,
                                    IconName::AudioLines,
                                ))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if let Some(
                                        Dialog::Input { icon, .. } | Dialog::Mix { icon, .. },
                                    ) = &mut app.dialog
                                    {
                                        *icon = name.into();
                                    }
                                    cx.notify();
                                }))
                        }))
                })),
        )
        .when(editing, |picker| {
            picker.child(label("ICON COLOR", 12., SECONDARY).mt_2().mb_2())
        })
        .children(
            COLORS
                .chunks(if editing { 6 } else { COLORS.len() })
                .map(|row| {
                    div()
                        .flex()
                        .gap(px(if mix { 8. } else { 6. }))
                        .when(editing, |row| row.justify_between())
                        .children(row.iter().map(|&name| {
                            button(format!("color:{name}"), name)
                                .size(px(if mix { 21. } else { 28. }))
                                .flex_shrink_0()
                                .when(editing, |chip| chip.rounded(px(8.)))
                                .when(!editing, |chip| chip.rounded_full())
                                .bg(color(channel_color(Some(name))))
                                .when(name == tint_name, |chip| {
                                    chip.border_2().border_color(color(FG))
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if let Some(
                                        Dialog::Input { color, .. } | Dialog::Mix { color, .. },
                                    ) = &mut app.dialog
                                    {
                                        *color = name.into();
                                    }
                                    cx.notify();
                                }))
                        }))
                }),
        )
}

fn remove_button(
    id: String,
    hardware: bool,
    mix: bool,
    title: &'static str,
    cx: &Context<WaveSink>,
) -> impl IntoElement + use<> {
    dialog_button("remove-strip", title, false)
        .size(if mix {
            ControlSize::Md
        } else {
            ControlSize::Lg
        })
        .variant(ely_gpui_component::buttons::ButtonVariant::Danger)
        .on_click(cx.listener(move |app, _, window, cx| {
            let model = Dialog::Remove {
                id: id.clone(),
                hardware,
                mix,
            };
            app.open_dialog(model, "", window, cx);
        }))
}

pub type NameField = Entity<TextInput>;

fn update_action(status: &Value) -> Result<&'static str, &'static str> {
    if status["can_self_update"] == true {
        Ok("install_update")
    } else if status["can_launch_update"] == true {
        Ok("launch_update")
    } else if status["install"] == "nix" {
        Err("Update WaveSink through your Nix configuration.")
    } else if status["command"].is_string() {
        Err("No terminal found. Run the command above in a terminal.")
    } else {
        Err(
            "This local build can’t update itself. Install the release for your distribution, then launch the installed copy.",
        )
    }
}

#[test]
fn update_dialog_handles_local_and_packaged_installs() {
    assert!(
        update_action(&json!({"install":"unknown","command":null}))
            .unwrap_err()
            .contains("local build")
    );
    assert_eq!(
        update_action(&json!({"can_launch_update":true})),
        Ok("launch_update")
    );
    assert_eq!(
        update_action(&json!({"can_self_update":true})),
        Ok("install_update")
    );
}

#[test]
fn dialogs_say_what_to_fix_before_saving() {
    let input = |source: Option<&str>| Dialog::Input {
        id: None,
        hardware: true,
        source: source.map(str::to_owned),
        icon: String::new(),
        color: String::new(),
    };
    assert_eq!(Dialog::NewMix.problem(""), Some("Enter a name."));
    assert!(Dialog::NewMix.problem(&"x".repeat(25)).is_some());
    assert!(Dialog::NewMix.problem("Stream").is_none());
    assert!(Dialog::NewProfile.problem("a/b").is_some());
    assert!(Dialog::NewProfile.problem("Work_2 -late").is_none());
    assert!(input(None).problem("Mic").is_some());
    assert!(input(Some("alsa")).problem("Mic").is_none());
}
