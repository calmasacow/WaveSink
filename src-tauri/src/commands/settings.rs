use std::collections::BTreeMap;
use std::fs;

use serde::Serialize;
#[cfg(feature = "tauri-ui")]
use tauri::State;

use crate::persistence::autostart;
#[cfg(feature = "tauri-ui")]
use crate::persistence::prefs::Prefs;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct OmarchyTheme {
    pub name: String,
    pub colors: BTreeMap<String, String>,
}

fn parse_omarchy_colors(raw: &str) -> Option<BTreeMap<String, String>> {
    let colors: BTreeMap<_, _> = raw
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let value = value.trim().trim_matches('"');
            (value.len() == 7
                && value.starts_with('#')
                && value[1..].chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| (key.trim().to_owned(), value.to_owned()))
        })
        .collect();
    [
        "accent",
        "background",
        "foreground",
        "bright_foreground",
        "red",
        "yellow",
        "green",
    ]
    .iter()
    .all(|key| colors.contains_key(*key))
    .then_some(colors)
}

#[cfg_attr(feature = "tauri-ui", tauri::command)]
pub fn get_omarchy_theme() -> Option<OmarchyTheme> {
    if !crate::commands::engine::on_path("omarchy")
        && !std::path::Path::new("/usr/share/omarchy/bin/omarchy").is_file()
    {
        return None;
    }
    let state = dirs::home_dir()?.join(".local/state/omarchy/current");
    let name = fs::read_to_string(state.join("theme.name")).ok()?;
    let name = name.trim();
    (!name.is_empty()
        && name.len() <= 80
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .then_some(OmarchyTheme {
        name: name.to_owned(),
        colors: parse_omarchy_colors(&fs::read_to_string(state.join("theme/colors.toml")).ok()?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::parse_omarchy_colors;

    #[test]
    fn parses_a_complete_omarchy_palette() {
        let colors = parse_omarchy_colors(
            "accent = \"#7aa2f7\"\nbackground = \"#1a1b26\"\nforeground = \"#a9b1d6\"\nbright_foreground = \"#c0caf5\"\nred = \"#f7768e\"\nyellow = \"#e0af68\"\ngreen = \"#9ece6a\"",
        )
        .expect("palette");
        assert_eq!(colors["accent"], "#7aa2f7");
    }

    #[test]
    fn rejects_incomplete_or_invalid_palettes() {
        assert!(parse_omarchy_colors("accent = \"#nothex\"").is_none());
    }
}

#[cfg_attr(feature = "tauri-ui", tauri::command)]
pub fn get_autostart() -> bool {
    autostart::is_enabled()
}

/// Enable/disable the systemd user unit for autostart on login.
#[cfg_attr(feature = "tauri-ui", tauri::command)]
pub fn set_autostart(enabled: bool) -> Result<bool, String> {
    let result = if enabled {
        autostart::enable()
    } else {
        autostart::disable()
    };
    result.map_err(|e| e.to_string())?;
    Ok(autostart::is_enabled())
}

#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn get_prefs(state: State<'_, AppState>) -> Result<Prefs, String> {
    Ok(state.lock_mixer()?.prefs.clone())
}

/// Toggle "start minimized" (boot to tray when autostarting); rewrites the
/// systemd unit when autostart is already enabled so the flag stays in sync.
#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn set_start_minimized(state: State<'_, AppState>, minimized: bool) -> Result<(), String> {
    set_start_minimized_on(state.inner(), minimized)
}

pub fn set_start_minimized_on(state: &AppState, minimized: bool) -> Result<(), String> {
    let prefs = {
        let mut mixer = state.lock_mixer()?;
        mixer.prefs.start_minimized = minimized;
        mixer.prefs.clone()
    };
    prefs.save().map_err(|e| e.to_string())?;
    if autostart::is_enabled() {
        autostart::enable().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Save the meter settings and apply the rates to the level emitter now.
#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn set_meter_prefs(
    state: State<'_, AppState>,
    pro: bool,
    fps: u8,
    unfocused: crate::persistence::prefs::MeterUnfocused,
) -> Result<(), String> {
    update_meter_prefs(state.inner(), Some(pro), Some(fps), Some(unfocused))
}

pub(crate) fn update_meter_prefs(
    state: &AppState,
    pro: Option<bool>,
    fps: Option<u8>,
    unfocused: Option<crate::persistence::prefs::MeterUnfocused>,
) -> Result<(), String> {
    use crate::persistence::prefs::METER_FPS_CHOICES;
    if let Some(fps) = fps.filter(|fps| !METER_FPS_CHOICES.contains(fps)) {
        return Err(format!("unsupported meter rate: {fps} fps"));
    }
    let prefs = {
        let mut mixer = state.lock_mixer()?;
        mixer.prefs.meter_pro = pro.unwrap_or(mixer.prefs.meter_pro);
        mixer.prefs.meter_fps = fps.unwrap_or(mixer.prefs.meter_fps);
        mixer.prefs.meter_unfocused = unfocused.unwrap_or(mixer.prefs.meter_unfocused);
        mixer.prefs.clone()
    };
    crate::set_meter_rates(prefs.meter_fps, prefs.meter_unfocused);
    prefs.save().map_err(|e| e.to_string())
}

/// Mark the first-run tutorial as completed (never shown again, until a
/// factory reset).
#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn set_onboarded(state: State<'_, AppState>) -> Result<(), String> {
    let prefs = {
        let mut mixer = state.lock_mixer()?;
        mixer.prefs.onboarded = true;
        mixer.prefs.clone()
    };
    prefs.save().map_err(|e| e.to_string())
}

/// Factory reset: tear down our audio nodes, wipe every saved file, undo
/// autostart, and relaunch as if freshly installed.
#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn reset_app(app: tauri::AppHandle) -> Result<(), String> {
    reset_app_on(&crate::host::Host(app))
}

pub fn reset_app_on(app: &crate::host::Host) -> Result<(), String> {
    // Restore desktop integration before deleting its rollback record.
    crate::omarchy::configure("remove", false)?;
    // Best-effort teardown - the relaunch recreates everything anyway.
    for err in app.state().teardown_virtual_sinks() {
        eprintln!("wavesink: reset teardown: {err}");
    }
    let _ = autostart::disable();
    crate::persistence::wipe_all().map_err(|e| e.to_string())?;
    crate::commands::engine::relaunch(app)
}
