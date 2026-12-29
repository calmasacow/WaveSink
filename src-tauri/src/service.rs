//! Standalone Linux service. The GPUI client may come and go without owning audio.
use std::{
    io::ErrorKind,
    process::{Command, Stdio},
    sync::Arc,
};

use crate::{
    commands, control,
    host::{runtime, Host, NativeHost},
    persistence,
    state::AppState,
};

pub fn run() {
    if let Err(error) = start() {
        eprintln!("wavesink: {error}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), Box<dyn std::error::Error>> {
    let argv: Vec<String> = std::env::args().collect();
    if let Some(at) = argv.iter().position(|arg| arg == "--omarchy-panel") {
        let action = argv.get(at + 1).map(String::as_str).unwrap_or("");
        if !matches!(action, "install" | "remove" | "status") {
            return Err("Usage: wavesink --omarchy-panel install|remove|status".into());
        }
        println!("{}", crate::omarchy::configure(action, false)?);
        return Ok(());
    }

    let path = control::socket_path().ok_or("No WaveSink runtime directory")?;
    let headless = argv.iter().any(|arg| arg == "--headless");
    let show = !headless && !argv.iter().any(|arg| arg == "--minimized");
    let volume = crate::parse_set_mix_volume(&argv);
    if argv.iter().any(|arg| arg == "--set-mix-volume") && volume.is_none() {
        return Err("Usage: wavesink --set-mix-volume <mix> <percent>".into());
    }
    let (_lock, listener) = match control::claim(&path) {
        Ok(claim) => claim,
        Err(error) if matches!(error.kind(), ErrorKind::AddrInUse | ErrorKind::WouldBlock) => {
            return control::forward_launch(&path, volume, show);
        }
        Err(error) => return Err(error.into()),
    };

    let backend = crate::connect_pipewire()?;
    let levels = backend.levels.clone();
    let state = AppState::new(Arc::new(backend));
    persistence::wireplumber::remove_stale();
    commands::devices::initialize_graph(&state)?;
    if let Some((mix, volume)) = &volume {
        commands::buses::set_bus_volume_on(&state, mix, *volume)?;
    }
    let prefs = state.lock_mixer()?.prefs.clone();
    crate::set_meter_rates(prefs.meter_fps, prefs.meter_unfocused);
    let app = Host(Arc::new(NativeHost {
        state,
        hub: Default::default(),
        hotkeys: Default::default(),
        shutdown: Default::default(),
        #[cfg(feature = "native-service")]
        tray: Default::default(),
    }));
    crate::hotkeys::start(app.clone());
    crate::spawn_level_emitter(app.clone(), levels);
    crate::spawn_route_enforcer(app.clone());
    control::serve_listener(app.clone(), listener);
    #[cfg(feature = "native-service")]
    if !headless {
        let tray_app = app.clone();
        runtime::spawn(async move {
            use ksni::TrayMethods;
            match (Tray {
                app: tray_app.clone(),
            })
            .assume_sni_available(true)
            .spawn()
            .await
            {
                Ok(tray) => {
                    let _ = tray_app.0.tray.set(tray);
                }
                Err(error) => eprintln!("wavesink: tray unavailable: {error}"),
            }
        });
    }
    if show && volume.is_none() {
        if let Err(error) = show_window() {
            eprintln!("wavesink: {error}");
        }
    }

    runtime::block_on(async {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
            _ = app.0.shutdown.notified() => {}
        }
        Ok::<_, std::io::Error>(())
    })?;
    // This process owns the listener and the lock until exit.
    let _ = std::fs::remove_file(path);
    Ok(())
}

pub(crate) fn show_window() -> Result<(), String> {
    let executable = std::env::var_os("WAVESINK_UI_EXEC")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let neighbor = std::env::current_exe()
                .ok()?
                .with_file_name("wavesink-gpui");
            neighbor.is_file().then_some(neighbor)
        })
        .unwrap_or_else(|| "wavesink-gpui".into());
    let mut child = Command::new(executable)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not open WaveSink GPUI: {error}"))?;
    // Reap processes launched by the desktop's Show Window command.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(feature = "native-service")]
pub struct Tray {
    app: Host,
}

#[cfg(feature = "native-service")]
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "us.echo.WaveSink".into()
    }

    fn title(&self) -> String {
        "WaveSink".into()
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        if let Err(error) = show_window() {
            eprintln!("wavesink: {error}");
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let png = include_bytes!("../../assets/WaveSinkTray.png");
        let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(png)).read_info() else {
            return Vec::new();
        };
        let Some(size) = reader.output_buffer_size() else {
            return Vec::new();
        };
        let mut data = vec![0; size];
        let Ok(info) = reader.next_frame(&mut data) else {
            return Vec::new();
        };
        if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
            return Vec::new();
        }
        data.truncate(info.buffer_size());
        for pixel in data.chunks_exact_mut(4) {
            pixel.rotate_right(1);
        }
        vec![ksni::Icon {
            width: info.width as i32,
            height: info.height as i32,
            data,
        }]
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, StandardItem, Submenu};
        let active = self
            .app
            .state()
            .lock_mixer()
            .ok()
            .and_then(|state| state.active_profile.clone());
        let profiles = persistence::profiles::list().unwrap_or_default();
        vec![
            StandardItem {
                label: "Show Window".into(),
                activate: Box::new(|tray: &mut Self, token| {
                    ksni::Tray::activate(tray, 0, 0, token)
                }),
                ..Default::default()
            }
            .into(),
            Submenu {
                label: "Profiles".into(),
                submenu: profiles
                    .into_iter()
                    .map(|profile| {
                        let name = profile.name;
                        CheckmarkItem {
                            label: name.clone(),
                            checked: active.as_ref() == Some(&name),
                            activate: Box::new(move |tray: &mut Self, _| {
                                let app = tray.app.clone();
                                let name = name.clone();
                                runtime::spawn_blocking(move || {
                                    match commands::profiles::load_profile_on(
                                        app.state(),
                                        name.clone(),
                                    ) {
                                        Ok(()) => app.profile_changed(name),
                                        Err(error) => eprintln!("wavesink: {error}"),
                                    }
                                });
                            }),
                            ..Default::default()
                        }
                        .into()
                    })
                    .collect(),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|tray: &mut Self, _| tray.app.0.shutdown.notify_one()),
                ..Default::default()
            }
            .into(),
        ]
    }
}
