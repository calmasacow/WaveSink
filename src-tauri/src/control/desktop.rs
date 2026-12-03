use crate::host::{runtime, Host};
use serde::Deserialize;
use serde_json::{json, Value};

use super::protocol::{Effect, Snapshot};
use crate::audio::types::EqConfig;
use crate::commands::{
    apps, buses, channels, devices, elgato, engine, eq, hotkeys, matrix, profiles, routing,
    settings,
};
use crate::persistence::prefs::MeterUnfocused;
use crate::routing_model::{FxChain, OutputBinding};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DesktopCall {
    Snapshot,
    GetHotkeys,
    GetEqPresets,
    GetElgato {
        source: String,
    },
    SetElgato {
        source: String,
        token: String,
        setting: crate::audio::elgato::Setting,
        #[serde(default)]
        phantom_confirmed: bool,
    },
    ConfigureHotkeys,
    SetHotkey {
        id: String,
        trigger: String,
    },
    GetPanel,
    SetPanel {
        enabled: bool,
    },
    SetEngineReset {
        command: Option<String>,
    },
    ResetEngine,
    ResetApp,
    CheckUpdate,
    InstallUpdate {
        tag: String,
    },
    LaunchUpdate {
        tag: String,
    },

    CreateProfile {
        name: String,
    },
    DeleteProfile {
        name: String,
    },
    SetProfileTrigger {
        name: String,
        device: String,
    },
    ReorderInputs {
        order: Vec<String>,
    },
    ReorderMixes {
        order: Vec<String>,
    },
    AddMix {
        label: String,
    },
    AddInput {
        label: String,
        source: Option<String>,
        icon: Option<String>,
        color: Option<String>,
    },
    RenameMix {
        id: String,
        label: String,
    },
    RemoveMix {
        id: String,
    },
    EditMixIcon {
        id: String,
        icon: String,
        color: String,
    },
    SetMixOutputs {
        id: String,
        outputs: Vec<OutputBinding>,
    },
    EditInput {
        id: String,
        label: String,
        source: Option<String>,
        icon: String,
        color: String,
    },
    RemoveInput {
        id: String,
        hardware: bool,
    },
    SetEq {
        id: String,
        config: EqConfig,
    },
    SetFx {
        id: String,
        fx: FxChain,
    },
    RouteApp {
        index: Option<u32>,
        prop: String,
        value: String,
        sink: String,
    },
    SetAppVolume {
        indices: Vec<u32>,
        volume: u8,
    },
    RenameApp {
        prop: String,
        value: String,
        alias: String,
    },
    IgnoreApp {
        prop: String,
        value: String,
        ignored: bool,
    },
    ForgetApp {
        prop: String,
        value: String,
    },
    SetAutostart {
        enabled: bool,
    },
    SetStartMinimized {
        minimized: bool,
    },
    SetMeters {
        pro: Option<bool>,
        fps: Option<u8>,
        unfocused: Option<MeterUnfocused>,
    },
}

pub(super) fn dispatch(app: &Host, call: DesktopCall) -> Result<(Value, Effect), String> {
    let state = app.state();
    let result = |value| Ok((value, Effect::None));

    match call {
        DesktopCall::GetEqPresets => return result(json!(eq::list_eq_presets()?)),
        DesktopCall::GetElgato { source } => {
            let controls = elgato::read_controls(state, &source);
            return result(elgato_result(source, controls));
        }
        DesktopCall::SetElgato {
            source,
            token,
            setting,
            phantom_confirmed,
        } => {
            let controls =
                elgato::write_control(state, &source, &token, setting, phantom_confirmed);
            return result(elgato_result(source, controls));
        }
        DesktopCall::GetHotkeys => {
            return result(json!(runtime::block_on(hotkeys::get_hotkeys_on(app))?))
        }
        DesktopCall::ConfigureHotkeys => runtime::block_on(hotkeys::configure_hotkeys_on(app))?,
        DesktopCall::SetHotkey { id, trigger } => hotkeys::set_hotkey_binding_on(app, id, trigger)?,
        DesktopCall::GetPanel => return result(crate::omarchy::get_omarchy_panel()?),
        DesktopCall::SetPanel { enabled } => {
            return result(crate::omarchy::set_omarchy_panel(enabled)?)
        }
        DesktopCall::SetEngineReset { command } => {
            engine::set_engine_reset_command_on(state, command)?;
        }
        DesktopCall::ResetEngine => runtime::block_on(engine::reset_audio_engine_on(app))?,
        DesktopCall::ResetApp => settings::reset_app_on(app)?,
        DesktopCall::InstallUpdate { tag } => {
            runtime::block_on(crate::commands::update::perform_update_on(app, tag))?
        }
        DesktopCall::LaunchUpdate { tag } => crate::commands::update::launch_update(tag)?,
        DesktopCall::CheckUpdate => {
            return result(json!(runtime::block_on(
                crate::commands::update::check_for_update()
            )))
        }
        DesktopCall::Snapshot => {
            if !state.lock_mixer()?.initialized {
                devices::initialize_graph(state)?;
                app.refresh_tray();
            }
            let apps = devices::refresh_streams(state)?;
            let history = apps::get_seen_apps_on(state)?;
            let inputs = state
                .backend
                .list_input_devices()
                .map_err(|e| e.to_string())?;
            let outputs = state
                .backend
                .list_output_devices()
                .map_err(|e| e.to_string())?;
            let profile_details = profiles::list_profiles()?;
            let mixer = Snapshot::current(
                state,
                Some(
                    profile_details
                        .iter()
                        .map(|profile| profile.name.clone())
                        .collect(),
                ),
            )?;
            let (routing, configs, prefs) = {
                let data = state.lock_mixer()?;
                (
                    data.routing.clone(),
                    data.eq.configs.clone(),
                    data.prefs.clone(),
                )
            };
            let reset_command = engine::resolve(prefs.pipewire_reset_command.as_deref());
            return Ok((
                json!({
                    "mixer": mixer, "profiles": profile_details, "routing": routing, "apps": apps, "history": history,
                    "inputs": inputs, "outputs": outputs, "eq": configs, "prefs": prefs, "engine_reset": reset_command,
                    "autostart": settings::get_autostart(), "omarchy": settings::get_omarchy_theme(), "version": env!("CARGO_PKG_VERSION"),
                }),
                Effect::None,
            ));
        }
        DesktopCall::CreateProfile { name } => profiles::create_blank_profile_on(name)?,
        DesktopCall::DeleteProfile { name } => profiles::delete_profile_on(state, name)?,
        DesktopCall::SetProfileTrigger { name, device } => {
            profiles::set_profile_trigger_on(state, name, device)?
        }
        DesktopCall::ReorderInputs { order } => matrix::reorder_matrix_inputs_on(state, order)?,
        DesktopCall::ReorderMixes { order } => matrix::reorder_matrix_mixes_on(state, order)?,
        DesktopCall::AddMix { label } => buses::add_bus_on(state, label)?,
        DesktopCall::AddInput {
            label,
            source: Some(source),
            icon,
            color,
        } => matrix::add_hardware_input_on(state, source, label, icon, color)?,
        DesktopCall::AddInput {
            label,
            source: None,
            icon,
            color,
        } => channels::add_channel_on(state, label, icon, color)?,
        DesktopCall::RenameMix { id, label } => buses::rename_bus_on(state, id, label)?,
        DesktopCall::RemoveMix { id } => buses::remove_bus_on(state, id)?,
        DesktopCall::EditMixIcon { id, icon, color } => {
            buses::set_bus_icon_on(state, id.clone(), icon)?;
            buses::set_bus_icon_color_on(state, id, color)?;
        }
        DesktopCall::SetMixOutputs { id, outputs } => {
            matrix::set_mix_outputs_on(state, id, outputs)?
        }
        DesktopCall::EditInput {
            id,
            label,
            source: Some(source),
            icon,
            color,
        } => matrix::update_hardware_input_on(state, id, label, Some(icon), Some(color), source)?,
        DesktopCall::EditInput {
            id,
            label,
            source: None,
            icon,
            color,
        } => {
            channels::rename_channel_on(state, id.clone(), label)?;
            channels::set_channel_icon_on(state, id.clone(), icon)?;
            channels::set_channel_icon_color_on(state, id, color)?;
        }
        DesktopCall::RemoveInput { id, hardware: true } => {
            matrix::remove_hardware_input_on(state, id)?
        }
        DesktopCall::RemoveInput {
            id,
            hardware: false,
        } => channels::remove_channel_on(state, id)?,
        DesktopCall::SetEq { id, config } => eq::set_channel_eq_on(state, id, config)?,
        DesktopCall::SetFx { id, fx } => matrix::set_input_fx_on(state, id, fx)?,
        DesktopCall::RouteApp {
            index: Some(index),
            sink,
            ..
        } => routing::route_app(state, index, &sink)?,
        DesktopCall::RouteApp {
            index: None,
            prop,
            value,
            sink,
        } => apps::set_app_assignment_on(state, prop, value, sink)?,
        DesktopCall::SetAppVolume { indices, volume } => {
            for index in indices {
                routing::set_app_volume_on(state, index, volume)?;
            }
        }
        DesktopCall::RenameApp { prop, value, alias } => {
            routing::rename_app_on(state, prop, value, alias)?
        }
        DesktopCall::IgnoreApp {
            prop,
            value,
            ignored,
        } => apps::set_app_ignored_on(state, prop, value, ignored)?,
        DesktopCall::ForgetApp { prop, value } => apps::forget_app_on(state, prop, value)?,
        DesktopCall::SetAutostart { enabled } => {
            settings::set_autostart(enabled)?;
        }
        DesktopCall::SetStartMinimized { minimized } => {
            settings::set_start_minimized_on(state, minimized)?
        }
        DesktopCall::SetMeters {
            pro,
            fps,
            unfocused,
        } => settings::update_meter_prefs(state, pro, fps, unfocused)?,
    }
    Ok((Value::Null, Effect::Mixer))
}

fn elgato_result(source: String, controls: Result<impl serde::Serialize, String>) -> Value {
    match controls {
        Ok(controls) => json!({"source":source,"controls":controls}),
        Err(error) => json!({"source":source,"error":error}),
    }
}
