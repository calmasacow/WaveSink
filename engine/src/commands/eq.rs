use serde::Serialize;

use crate::audio::presets::{bundled_presets, EqPreset};
use crate::audio::types::EqConfig;
use crate::persistence::eq_presets;
use crate::state::AppState;

pub fn set_channel_eq_on(
    state: &AppState,
    sink_name: String,
    mut config: EqConfig,
) -> Result<(), String> {
    config.clamp_ranges();
    state
        .backend
        .set_channel_eq(&sink_name, &config)
        .map_err(|e| e.to_string())?;
    let eq = {
        let mut mixer = state.lock_mixer()?;
        mixer.eq.set(&sink_name, config);
        crate::commands::profiles::autosave_active(&mixer);
        mixer.eq.clone()
    };
    eq.save().map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize)]
pub struct EqPresetEntry {
    /// "bundled" (ships in the binary) or "user" (local library).
    pub source: String,
    pub preset: EqPreset,
}

/// Bundled presets first, then the user's library, each sorted by name.
pub fn list_eq_presets() -> Result<Vec<EqPresetEntry>, String> {
    let mut entries: Vec<EqPresetEntry> = bundled_presets()
        .into_iter()
        .map(|preset| EqPresetEntry {
            source: "bundled".into(),
            preset,
        })
        .collect();
    entries.extend(
        eq_presets::list()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|preset| EqPresetEntry {
                source: "user".into(),
                preset,
            }),
    );
    Ok(entries)
}
