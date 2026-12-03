#[cfg(feature = "tauri-ui")]
use tauri::AppHandle;

use crate::host::Host;

use crate::hotkeys::{Action, Backend, HotkeyStatus, ShortcutInfo};

#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub async fn get_hotkeys(app: AppHandle) -> Result<HotkeyStatus, String> {
    get_hotkeys_on(&Host(app)).await
}

pub async fn get_hotkeys_on(app: &Host) -> Result<HotkeyStatus, String> {
    let hotkeys = app.hotkeys();
    let backend = hotkeys.backend();
    let shortcuts: Vec<ShortcutInfo> = match &backend {
        Backend::Portal(handle) => crate::hotkeys::portal::shortcuts(handle).await?,
        Backend::X11(handle) => handle.shortcuts(),
        Backend::None => Vec::new(),
    };
    Ok(HotkeyStatus {
        backend: backend.name(),
        shortcuts,
    })
}

/// Portal: the desktop's binding dialog. X11 binds through set_hotkey_binding.
#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub async fn configure_hotkeys(app: AppHandle) -> Result<(), String> {
    configure_hotkeys_on(&Host(app)).await
}

pub async fn configure_hotkeys_on(app: &Host) -> Result<(), String> {
    match app.hotkeys().backend() {
        Backend::Portal(handle) => crate::hotkeys::portal::configure(&handle).await,
        Backend::X11(_) => Err("bindings are edited per shortcut on X11".into()),
        Backend::None => Err("global hotkeys are not available on this desktop".into()),
    }
}

#[cfg(feature = "tauri-ui")]
#[tauri::command]
pub fn set_hotkey_binding(app: AppHandle, id: String, trigger: String) -> Result<(), String> {
    set_hotkey_binding_on(&Host(app), id, trigger)
}

pub fn set_hotkey_binding_on(app: &Host, id: String, trigger: String) -> Result<(), String> {
    let action = Action::from_id(&id).ok_or_else(|| format!("unknown hotkey: {id}"))?;
    let hotkeys = app.hotkeys();
    let Backend::X11(handle) = hotkeys.backend() else {
        return Err("bindings are edited in the desktop's settings here".into());
    };
    handle.bind(action, &trigger)?;
    hotkeys
        .update_config(|c| {
            c.bindings.insert(id, trigger);
        })
        .save()
        .map_err(|e| e.to_string())
}
