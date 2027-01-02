use crate::commands::routing::MAX_VOLUME;

use crate::routing_model::{FxChain, InputDef, InputKind, OutputBinding, RouteCell, RoutingModel};
use crate::state::AppState;

trait HasId {
    fn id(&self) -> &str;
}
impl HasId for InputDef {
    fn id(&self) -> &str {
        &self.id
    }
}
impl HasId for crate::routing_model::MixDef {
    fn id(&self) -> &str {
        &self.id
    }
}

fn reorder<T: HasId>(items: &mut [T], order: &[String]) -> Result<(), String> {
    if order.len() != items.len()
        || order
            .iter()
            .any(|id| !items.iter().any(|item| item.id() == id))
        || order.iter().collect::<std::collections::HashSet<_>>().len() != order.len()
    {
        return Err("order must list every item exactly once".into());
    }
    items.sort_by_key(|item| {
        order
            .iter()
            .position(|id| id == item.id())
            .expect("validated")
    });
    Ok(())
}

pub fn reorder_matrix_inputs_on(state: &AppState, order: Vec<String>) -> Result<(), String> {
    let mut mixer = state.lock_mixer()?;
    reorder(&mut mixer.routing.inputs, &order)?;
    mixer.routing.renumber();
    mixer.routing.save().map_err(|e| e.to_string())?;
    crate::commands::profiles::autosave_active(&mixer);
    Ok(())
}

pub fn reorder_matrix_mixes_on(state: &AppState, order: Vec<String>) -> Result<(), String> {
    let mut mixer = state.lock_mixer()?;
    reorder(&mut mixer.routing.mixes, &order)?;
    mixer.routing.renumber();
    mixer.routing.save().map_err(|e| e.to_string())?;
    crate::commands::profiles::autosave_active(&mixer);
    Ok(())
}

pub fn add_hardware_input_on(
    state: &AppState,
    source_name: String,
    label: String,
    icon: Option<String>,
    icon_color: Option<String>,
) -> Result<(), String> {
    let devices = state
        .backend
        .list_input_devices()
        .map_err(|e| e.to_string())?;
    if crate::audio::types::is_own_sink(&source_name) {
        return Err("WaveSink virtual sources cannot be hardware inputs".into());
    }
    if !devices.iter().any(|device| device.name == source_name) {
        return Err("hardware input is no longer available".into());
    }
    let label = label.trim();
    if label.is_empty() || label.len() > 24 {
        return Err("input label must be 1-24 characters".into());
    }
    let mut mixer = state.lock_mixer()?;
    if mixer
        .routing
        .inputs
        .iter()
        .any(|input| input.source_name == source_name)
    {
        return Err("hardware input is already in the matrix".into());
    }
    let id = format!("hardware:{source_name}");
    let order = mixer.routing.inputs.len() as u32;
    // It starts in no mix (an absent cell is off): tick its cells to route it.
    mixer.routing.inputs.push(InputDef {
        id: id.clone(),
        label: label.to_string(),
        icon,
        icon_color,
        kind: InputKind::Hardware,
        source_name,
        volume_percent: 100,
        muted: false,
        fx: FxChain::default(),
        order,
    });
    state
        .backend
        .set_hardware_input(
            &mixer.routing.inputs.last().expect("inserted input").id,
            &mixer
                .routing
                .inputs
                .last()
                .expect("inserted input")
                .source_name,
            100,
            false,
        )
        .map_err(|e| e.to_string())?;
    mixer.routing.save().map_err(|e| e.to_string())?;
    crate::commands::profiles::autosave_active(&mixer);
    Ok(())
}

pub fn set_route_cell_on(
    state: &AppState,
    input_id: &str,
    mix_id: &str,
    cell: RouteCell,
) -> Result<(), String> {
    let RouteCell {
        enabled,
        send_percent,
        muted,
    } = cell;
    let (model, was_enabled) = {
        let mut mixer = state.lock_mixer()?;
        let was_enabled = mixer.routing.cell(input_id, mix_id).enabled;
        mixer
            .routing
            .set_cell(
                input_id,
                mix_id,
                RouteCell {
                    enabled,
                    send_percent: send_percent.min(MAX_VOLUME),
                    muted,
                },
            )
            .map_err(|e| e.to_string())?;
        mixer.routing.save().map_err(|e| e.to_string())?;
        crate::commands::profiles::autosave_active(&mixer);
        (mixer.routing.clone(), was_enabled)
    };
    if enabled != was_enabled {
        return crate::commands::graph::apply_mix_routes(state, &model, mix_id)
            .map_err(|e| e.to_string());
    }
    if enabled {
        // Same members: only this send moved.
        state
            .backend
            .set_bus_member_gain(mix_id, input_id, model.member_gain(input_id, mix_id))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn toggle_solo_on(state: &AppState, input_id: &str) -> Result<(), String> {
    let (model, changed) = {
        let mut mixer = state.lock_mixer()?;
        let changed = mixer
            .routing
            .toggle_solo(input_id)
            .map_err(|e| e.to_string())?;
        mixer.routing.save().map_err(|e| e.to_string())?;
        crate::commands::profiles::autosave_active(&mixer);
        (mixer.routing.clone(), changed)
    };
    for id in changed {
        let Some(input) = model.input(&id) else {
            continue;
        };
        let applied = match input.kind {
            InputKind::Software => state.backend.set_sink_mute(&input.id, input.muted),
            InputKind::Hardware => state.backend.set_hardware_input(
                &input.id,
                &input.source_name,
                input.volume_percent,
                input.muted,
            ),
        };
        applied.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Leave solo before its input goes, or the others would stay muted with
/// nothing left to un-solo.
pub fn end_solo_of(state: &AppState, input_id: &str) -> Result<(), String> {
    let soloed = state
        .lock_mixer()?
        .routing
        .solo
        .as_ref()
        .is_some_and(|solo| solo.input == input_id);
    if soloed {
        toggle_solo_on(state, input_id)?;
    }
    Ok(())
}

pub fn set_input_level_on(
    state: &AppState,
    input_id: &str,
    volume_percent: u8,
    muted: bool,
) -> Result<(), String> {
    let volume_percent = volume_percent.min(MAX_VOLUME);
    let (source_name, kind) = {
        let mut mixer = state.lock_mixer()?;
        let input = mixer
            .routing
            .inputs
            .iter_mut()
            .find(|input| input.id == input_id)
            .ok_or_else(|| format!("unknown input {input_id}"))?;
        input.volume_percent = volume_percent;
        input.muted = muted;
        let source_name = input.source_name.clone();
        let kind = input.kind.clone();
        mixer.routing.save().map_err(|e| e.to_string())?;
        crate::commands::profiles::autosave_active(&mixer);
        (source_name, kind)
    };
    if kind == InputKind::Hardware {
        state
            .backend
            .set_hardware_input(input_id, &source_name, volume_percent, muted)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn update_hardware_input_on(
    state: &AppState,
    input_id: String,
    label: String,
    icon: Option<String>,
    icon_color: Option<String>,
    source_name: String,
) -> Result<(), String> {
    let devices = state
        .backend
        .list_input_devices()
        .map_err(|e| e.to_string())?;
    if crate::audio::types::is_own_sink(&source_name) {
        return Err("WaveSink virtual sources cannot be hardware inputs".into());
    }
    if !devices.iter().any(|device| device.name == source_name) {
        return Err("hardware input is no longer available".into());
    }
    let label = label.trim();
    if label.is_empty() || label.len() > 24 {
        return Err("input label must be 1-24 characters".into());
    }
    let (volume, muted) = {
        let mut mixer = state.lock_mixer()?;
        if mixer.routing.inputs.iter().any(|input| {
            input.id != input_id
                && input.kind == InputKind::Hardware
                && input.source_name == source_name
        }) {
            return Err("hardware input is already in the matrix".into());
        }
        let input = mixer
            .routing
            .inputs
            .iter_mut()
            .find(|input| input.id == input_id)
            .filter(|input| input.kind == InputKind::Hardware)
            .ok_or_else(|| format!("unknown hardware input {input_id}"))?;
        input.label = label.to_string();
        input.icon = icon;
        input.icon_color = icon_color;
        input.source_name = source_name.clone();
        let level = (input.volume_percent, input.muted);
        mixer.routing.save().map_err(|e| e.to_string())?;
        crate::commands::profiles::autosave_active(&mixer);
        level
    };
    state
        .backend
        .set_hardware_input(&input_id, &source_name, volume, muted)
        .map_err(|e| e.to_string())
}

pub fn remove_hardware_input_on(state: &AppState, input_id: String) -> Result<(), String> {
    end_solo_of(state, &input_id)?;
    let mut mixer = state.lock_mixer()?;
    mixer
        .routing
        .inputs
        .iter()
        .find(|input| input.id == input_id)
        .filter(|input| input.kind == InputKind::Hardware)
        .cloned()
        .ok_or_else(|| format!("unknown hardware input {input_id}"))?;
    mixer
        .routing
        .remove_input(&input_id)
        .map_err(|e| e.to_string())?;
    mixer.routing.save().map_err(|e| e.to_string())?;
    crate::commands::profiles::autosave_active(&mixer);
    drop(mixer);
    state
        .backend
        .remove_hardware_input(&input_id)
        .map_err(|e| e.to_string())
}

pub fn set_mix_outputs_on(
    state: &AppState,
    mix_id: String,
    mut outputs: Vec<OutputBinding>,
) -> Result<(), String> {
    if state.lock_mixer()?.routing.mix(&mix_id).is_none() {
        return Err(format!("unknown mix {mix_id}"));
    }
    let mut probe = RoutingModel::default();
    probe.mixes.push(crate::routing_model::MixDef {
        output_bindings: std::mem::take(&mut outputs),
        ..state
            .lock_mixer()?
            .routing
            .mix(&mix_id)
            .cloned()
            .ok_or("mix vanished")?
    });
    crate::audio::hdmi::stamp(&mut probe);
    outputs = probe.mixes.remove(0).output_bindings;
    state
        .backend
        .set_mix_outputs(&mix_id, &outputs)
        .map_err(|e| e.to_string())?;
    let mut mixer = state.lock_mixer()?;
    mixer
        .routing
        .mix_mut(&mix_id)
        .map_err(|e| e.to_string())?
        .output_bindings = outputs;
    crate::state::lock(&state.mix_issues).remove(&mix_id);
    mixer.routing.save().map_err(|e| e.to_string())?;
    crate::commands::profiles::autosave_active(&mixer);
    Ok(())
}

pub fn set_input_fx_on(state: &AppState, input_id: String, fx: FxChain) -> Result<(), String> {
    // Clamped before it is stored, so the file never holds what the DSP
    // would refuse.
    let fx = fx.clamped();
    let hardware = {
        let mut mixer = state.lock_mixer()?;
        let input = mixer
            .routing
            .inputs
            .iter_mut()
            .find(|input| input.id == input_id)
            .ok_or_else(|| format!("unknown input {input_id}"))?;
        input.fx = fx.clone();
        let hardware = input.kind == InputKind::Hardware;
        mixer.routing.save().map_err(|e| e.to_string())?;
        crate::commands::profiles::autosave_active(&mixer);
        hardware
    };
    // Audio FX runs on hardware inputs; software channels have their EQ.
    if hardware {
        state
            .backend
            .set_input_fx(&input_id, &fx)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::mock::{Call, MockBackend};
    use crate::persistence::testing::TempConfig;
    use crate::persistence::{eq::ChannelEq, profiles};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    fn setup(backend: &Arc<MockBackend>) -> (AppState, String) {
        let state = AppState::new(backend.clone());
        let mut mixer = state.lock_mixer().unwrap();
        mixer.init_test_defaults();
        let mix = mixer.routing.mixes[0].id.clone();
        drop(mixer);
        (state, mix)
    }

    #[test]
    fn a_send_drag_touches_only_its_own_gain() {
        let _cfg = TempConfig::new("matrix-send");
        let backend = Arc::new(MockBackend::default());
        let (state, mix) = setup(&backend);
        let cell = |enabled, send_percent| RouteCell {
            enabled,
            send_percent,
            muted: false,
        };
        set_route_cell_on(&state, "sink_game", &mix, cell(true, 70)).unwrap();
        let before = backend.calls().len();
        set_route_cell_on(&state, "sink_game", &mix, cell(true, 60)).unwrap();
        assert_eq!(
            backend.calls()[before..],
            [Call::SetGain(mix.clone(), "sink_game".into(), 60)]
        );
        // Adding or removing a route still pushes the whole mix.
        set_route_cell_on(&state, "sink_game", &mix, cell(false, 60)).unwrap();
        assert!(backend.calls()[before + 1..].contains(&Call::SetMembers(mix.clone())));
        // A send that is off changes nothing audible.
        let before = backend.calls().len();
        set_route_cell_on(&state, "sink_game", &mix, cell(false, 20)).unwrap();
        assert_eq!(backend.calls().len(), before);
    }

    #[test]
    fn a_channel_without_saved_eq_is_restored_flat() {
        let _cfg = TempConfig::new("matrix-eq");
        let backend = Arc::new(MockBackend::default());
        let (state, _) = setup(&backend);
        let mut eq = ChannelEq::default();
        eq.set(
            "sink_game",
            crate::audio::types::EqConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let (model, prefs) = {
            let mixer = state.lock_mixer().unwrap();
            (mixer.routing.clone(), mixer.prefs.clone())
        };
        crate::commands::graph::bring_up(&state, &model, &eq, &prefs).unwrap();
        crate::commands::graph::bring_up(&state, &model, &ChannelEq::default(), &prefs).unwrap();
        let game: Vec<_> = backend
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::SetEq(id, _) if id == "sink_game"))
            .collect();
        assert_eq!(
            game,
            [
                Call::SetEq("sink_game".into(), true),
                Call::SetEq("sink_game".into(), false)
            ]
        );
    }

    #[test]
    fn fx_edits_reach_the_active_profile() {
        let _cfg = TempConfig::new("matrix-fx");
        let (state, _) = setup(&Arc::new(MockBackend::default()));
        state.lock_mixer().unwrap().active_profile = Some("Calls".into());
        let fx = FxChain {
            gate_enabled: true,
            ..Default::default()
        };
        set_input_fx_on(&state, "sink_game".into(), fx).unwrap();
        let saved = profiles::load("Calls").unwrap();
        assert!(saved.routing.input("sink_game").unwrap().fx.gate_enabled);
    }

    #[test]
    fn removing_the_soloed_input_brings_the_others_back() {
        let _cfg = TempConfig::new("matrix-solo");
        let (state, _) = setup(&Arc::new(MockBackend::default()));
        toggle_solo_on(&state, "sink_game").unwrap();
        crate::commands::channels::remove_channel_on(&state, "sink_game".into()).unwrap();
        let mixer = state.lock_mixer().unwrap();
        assert!(mixer.routing.solo.is_none());
        assert!(mixer.routing.inputs.iter().all(|input| !input.muted));
    }

    #[test]
    fn a_failed_mix_is_reported_until_a_retry_works() {
        let _cfg = TempConfig::new("matrix-issue");
        let backend = Arc::new(MockBackend::default());
        let (state, mix) = setup(&backend);
        backend.fail_outputs.store(true, Ordering::Relaxed);
        assert!(crate::commands::graph::retry_mix(&state, &mix).is_err());
        assert!(crate::state::lock(&state.mix_issues)[&mix].contains("outputs"));
        backend.fail_outputs.store(false, Ordering::Relaxed);
        crate::commands::graph::retry_mix(&state, &mix).unwrap();
        assert!(crate::state::lock(&state.mix_issues).is_empty());
    }

    #[test]
    fn only_one_slow_job_runs_at_a_time() {
        let _cfg = TempConfig::new("matrix-job");
        let (state, _) = setup(&Arc::new(MockBackend::default()));
        let job = state.begin_job("downloading the update").unwrap();
        assert!(state.begin_job("resetting the audio engine").is_err());
        drop(job);
        assert!(state.begin_job("resetting the audio engine").is_ok());
    }
}
