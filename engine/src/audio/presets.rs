//! Community EQ presets: a versioned JSON schema, with the "community
//! approved" set living in the repo's `presets/eq/` directory and embedded
//! into the binary at build time (see build.rs).

use serde::{Deserialize, Serialize};

use crate::audio::types::EqBand;

/// The shareable preset file format (schema 1). Deliberately has no
/// `enabled` flag: applying a preset sets bands + preamp and enables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqPreset {
    pub schema: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub preamp_db: f32,
    pub bands: Vec<EqBand>,
}

pub const PRESET_SCHEMA: u32 = 1;

include!(concat!(env!("OUT_DIR"), "/eq_presets_generated.rs"));

/// Parse one bundled source, or explain why it's unusable.
fn parse_bundled(stem: &str, raw: &str) -> Result<EqPreset, String> {
    let preset: EqPreset = serde_json::from_str(raw).map_err(|e| format!("preset {stem}: {e}"))?;
    if preset.schema != PRESET_SCHEMA {
        return Err(format!(
            "preset {stem}: unsupported schema {}",
            preset.schema
        ));
    }
    if preset.bands.is_empty() {
        return Err(format!("preset {stem}: no bands"));
    }
    Ok(preset)
}

/// All bundled presets, sorted by name. Malformed entries are logged and
/// skipped, so a bad community preset degrades one entry, not the whole menu.
pub fn bundled_presets() -> Vec<EqPreset> {
    let mut presets: Vec<EqPreset> = BUNDLED_EQ_PRESET_SOURCES
        .iter()
        .filter_map(|(stem, raw)| match parse_bundled(stem, raw) {
            Ok(preset) => Some(preset),
            Err(e) => {
                eprintln!("wavesink: skipping bundled eq {e}");
                None
            }
        })
        .collect();
    presets.sort_by(|a, b| a.name.cmp(&b.name));
    presets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_presets_parse_and_sort_by_name() {
        let presets = bundled_presets();
        assert!(
            presets.iter().any(|p| p.name == "Flat"),
            "the Flat reference preset must ship"
        );
        let names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        for p in &presets {
            assert_eq!(p.schema, PRESET_SCHEMA);
            assert!(!p.bands.is_empty());
        }
    }

    #[test]
    fn flat_preset_is_numerically_flat() {
        let presets = bundled_presets();
        let flat = presets.iter().find(|p| p.name == "Flat").expect("shipped");
        assert_eq!(flat.preamp_db, 0.0);
        assert!(flat.bands.iter().all(|b| b.gain_db == 0.0));
    }

    #[test]
    fn malformed_bundled_entry_is_skipped_not_panicked() {
        assert!(parse_bundled("bad", "{not json").is_err());
        assert!(parse_bundled("bad", r#"{"schema":2,"name":"x","bands":[]}"#).is_err());
        assert!(
            parse_bundled("bad", r#"{"schema":1,"name":"x","bands":[]}"#).is_err(),
            "zero bands is rejected"
        );
    }
}
