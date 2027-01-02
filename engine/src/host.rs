//! Shared process services.
use crate::{control::Hub, hotkeys::Hotkeys, state::AppState};

pub struct NativeHost {
    pub state: AppState,
    pub hub: Hub,
    pub hotkeys: Hotkeys,
    pub shutdown: tokio::sync::Notify,
    pub tray: tokio::sync::OnceCell<ksni::Handle<crate::service::Tray>>,
}

#[derive(Clone)]
pub struct Host(pub std::sync::Arc<NativeHost>);

impl Host {
    pub fn state(&self) -> &AppState {
        &self.0.state
    }

    pub fn hub(&self) -> &Hub {
        &self.0.hub
    }

    pub fn hotkeys(&self) -> &Hotkeys {
        &self.0.hotkeys
    }

    pub fn refresh_tray(&self) {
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
        self.hub().mark_dirty();
    }

    pub fn profile_changed(&self) {
        self.state().invalidate_streams();
        self.refresh_tray();
        self.hub().mark_dirty();
    }

    pub fn show_window(&self) -> Result<(), String> {
        crate::service::show_window()
    }

    pub fn restart(&self) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        let path = launch_path().map_err(|error| error.to_string())?;
        Err(std::process::Command::new(path)
            .arg("--minimized")
            .exec()
            .to_string())
    }
}

/// What to run to start WaveSink again. Inside an AppImage our own path is a
/// mount that is gone after a restart, and holds the old version after an
/// update.
pub(crate) fn launch_path() -> std::io::Result<std::path::PathBuf> {
    match std::env::var_os("APPIMAGE") {
        Some(image) if crate::commands::update::install_kind().self_updates() => Ok(image.into()),
        _ => std::env::current_exe(),
    }
}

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
