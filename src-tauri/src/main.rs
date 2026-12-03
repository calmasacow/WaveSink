// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // WebKitGTK's DMABUF renderer crashes with a Wayland protocol error on some
    // GPU/driver combinations; disable it unless the user set it.
    #[cfg(all(target_os = "linux", feature = "tauri-ui"))]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    wavesink_lib::run()
}
