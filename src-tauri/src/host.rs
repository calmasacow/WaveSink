//! Process services used by both the standalone engine and the legacy window.
use crate::{control::Hub, hotkeys::Hotkeys, state::AppState};

#[cfg(feature = "tauri-ui")]
use tauri::{Emitter, Manager};

#[cfg(not(feature = "tauri-ui"))]
pub struct NativeHost {
    pub state: AppState,
    pub hub: Hub,
    pub hotkeys: Hotkeys,
    pub shutdown: tokio::sync::Notify,
    #[cfg(feature = "native-service")]
    pub tray: tokio::sync::OnceCell<ksni::Handle<crate::service::Tray>>,
}

#[derive(Clone)]
pub struct Host(
    #[cfg(feature = "tauri-ui")] pub tauri::AppHandle,
    #[cfg(not(feature = "tauri-ui"))] pub std::sync::Arc<NativeHost>,
);

impl Host {
    pub fn state(&self) -> &AppState {
        #[cfg(feature = "tauri-ui")]
        return self.0.state::<AppState>().inner();
        #[cfg(not(feature = "tauri-ui"))]
        &self.0.state
    }

    pub fn hub(&self) -> &Hub {
        #[cfg(feature = "tauri-ui")]
        return self.0.state::<Hub>().inner();
        #[cfg(not(feature = "tauri-ui"))]
        &self.0.hub
    }

    pub fn hotkeys(&self) -> &Hotkeys {
        #[cfg(feature = "tauri-ui")]
        return self.0.state::<Hotkeys>().inner();
        #[cfg(not(feature = "tauri-ui"))]
        &self.0.hotkeys
    }

    pub fn refresh_tray(&self) {
        #[cfg(feature = "tauri-ui")]
        crate::refresh_tray(&self.0);
        #[cfg(all(not(feature = "tauri-ui"), feature = "native-service"))]
        if self.0.tray.get().is_some() {
            let app = self.clone();
            runtime::spawn(async move {
                if let Some(tray) = app.0.tray.get() {
                    tray.update(|_| ()).await;
                }
            });
        }
    }

    pub fn mixer_changed(&self) {
        #[cfg(feature = "tauri-ui")]
        let _ = self.0.emit("control-changed", ());
        self.hub().mark_dirty();
    }

    pub fn profile_changed(&self, name: String) {
        self.refresh_tray();
        #[cfg(feature = "tauri-ui")]
        let _ = self.0.emit("profile-changed", name);
        #[cfg(not(feature = "tauri-ui"))]
        let _ = name;
        self.hub().mark_dirty();
    }

    pub fn hotkeys_changed(&self) {
        #[cfg(feature = "tauri-ui")]
        let _ = self.0.emit("hotkeys-changed", ());
    }

    pub fn show_window(&self) -> Result<(), String> {
        #[cfg(feature = "tauri-ui")]
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        #[cfg(not(feature = "tauri-ui"))]
        crate::service::show_window()?;
        Ok(())
    }

    pub fn restart(&self) -> Result<(), String> {
        #[cfg(feature = "tauri-ui")]
        self.0.restart();
        #[cfg(not(feature = "tauri-ui"))]
        {
            use std::os::unix::process::CommandExt;
            let path = std::env::current_exe().map_err(|error| error.to_string())?;
            Err(std::process::Command::new(path)
                .arg("--minimized")
                .exec()
                .to_string())
        }
    }
}

#[cfg(feature = "tauri-ui")]
pub(crate) use tauri::async_runtime as runtime;

#[cfg(not(feature = "tauri-ui"))]
pub(crate) mod runtime {
    use std::{future::Future, sync::LazyLock};

    static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .expect("start WaveSink async runtime")
    });

    pub fn spawn<F>(task: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        RUNTIME.spawn(task)
    }

    pub fn spawn_blocking<F, T>(task: F) -> tokio::task::JoinHandle<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        RUNTIME.spawn_blocking(task)
    }

    pub fn block_on<F: Future>(task: F) -> F::Output {
        RUNTIME.block_on(task)
    }
}
