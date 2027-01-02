//! The user's local EQ preset library: named JSON files (the same schema
//! as the bundled presets) under `$XDG_CONFIG_HOME/wavesink/eq_presets/`,
//! modeled on the profiles store, including its name sanitization.

use std::fs;
use std::path::PathBuf;

use crate::audio::presets::{EqPreset, PRESET_SCHEMA};
use crate::error::SinkError;

fn presets_dir() -> Result<PathBuf, SinkError> {
    Ok(crate::persistence::app_config_dir()?.join("eq_presets"))
}

/// All user presets, sorted by name. Unreadable files are skipped (one
/// corrupt preset must not hide the rest).
pub fn list() -> Result<Vec<EqPreset>, SinkError> {
    let dir = presets_dir()?;
    let mut presets = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(presets), // no library yet
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        match fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| serde_json::from_str::<EqPreset>(&raw).map_err(|e| e.to_string()))
        {
            Ok(preset) if preset.schema == PRESET_SCHEMA && !preset.bands.is_empty() => {
                presets.push(preset);
            }
            Ok(_) => eprintln!(
                "wavesink: skipping eq preset {}: bad schema",
                path.display()
            ),
            Err(e) => eprintln!("wavesink: skipping eq preset {}: {e}", path.display()),
        }
    }
    presets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(presets)
}
