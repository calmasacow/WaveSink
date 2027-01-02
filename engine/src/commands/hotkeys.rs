use std::sync::atomic::{AtomicBool, Ordering};

use crate::host::Host;

use crate::hotkeys::{Action, Backend, HotkeyStatus, ShortcutInfo};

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

pub async fn configure_hotkeys_on(app: &Host) -> Result<(), String> {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Ordering::AcqRel) {
        return Err("the shortcut prompt is already open".into());
    }
    let result = prompt_for_hotkeys(app).await;
    OPEN.store(false, Ordering::Release);
    result
}

async fn prompt_for_hotkeys(app: &Host) -> Result<(), String> {
    match app.hotkeys().backend() {
        Backend::Portal(handle) => crate::hotkeys::portal::configure(&handle).await,
        Backend::X11(_) => Err("bindings are edited per shortcut on X11".into()),
        Backend::None => Err("global hotkeys are not available on this desktop".into()),
    }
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
