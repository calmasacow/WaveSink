//! Local control socket for stream controllers and other surfaces (the
//! OpenDeck plugin): `$XDG_RUNTIME_DIR/wavesink/control.sock`, private to
//! the user. The protocol is in [`protocol`].
//!
//! Each connection is served on its own thread, one request at a time, so a
//! client's relative changes (dial ticks) apply in order. A broadcaster
//! thread pushes the state to subscribers whenever it changes, whoever
//! changed it; the level emitter pushes meter frames through [`Hub`].

mod desktop;
pub mod protocol;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::host::Host;
use protocol::{Effect, Levels, MeterKey, Snapshot};

/// Overrides the socket path, for tests and unusual sessions.
pub const SOCKET_ENV: &str = "WAVESINK_CONTROL_SOCKET";

/// How often the broadcaster looks for changes made elsewhere (the UI, the
/// tray, hotkeys) while someone is subscribed.
const STATE_POLL: Duration = Duration::from_millis(100);
/// With nobody subscribed there is nothing to look for.
const IDLE_POLL: Duration = Duration::from_secs(1);
/// The profile list is a directory read; it changes rarely.
const PROFILE_POLL: Duration = Duration::from_secs(1);
/// A client that stops reading is dropped rather than stalling the others.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

pub fn socket_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(SOCKET_ENV) {
        return Some(PathBuf::from(path));
    }
    let base = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("wavesink"),
        None => {
            use std::os::unix::fs::MetadataExt;
            let uid = std::fs::metadata("/proc/self").ok()?.uid();
            std::env::temp_dir().join(format!("wavesink-{uid}"))
        }
    };
    Some(base.join("control.sock"))
}

struct Client {
    id: u64,
    writer: Arc<Mutex<UnixStream>>,
    state: bool,
    levels: bool,
}

/// Subscribers, and the wake-up for the broadcaster.
#[derive(Default)]
pub struct Hub {
    clients: Mutex<Vec<Client>>,
    next_id: AtomicU64,
    /// Set when this socket changed something, so the next push is
    /// immediate instead of waiting for the poll.
    dirty: Mutex<bool>,
    wake: Condvar,
    meter_keys: Mutex<Vec<MeterKey>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn send_line(writer: &Mutex<UnixStream>, line: &str) -> std::io::Result<()> {
    let mut stream = lock(writer);
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")
}

impl Hub {
    fn add(&self, writer: Arc<Mutex<UnixStream>>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        lock(&self.clients).push(Client {
            id,
            writer,
            state: false,
            levels: false,
        });
        id
    }

    fn remove(&self, id: u64) {
        lock(&self.clients).retain(|c| c.id != id);
    }

    fn subscribe(&self, id: u64, state: bool, levels: bool) {
        if let Some(client) = lock(&self.clients).iter_mut().find(|c| c.id == id) {
            client.state = state;
            client.levels = levels;
        }
    }

    fn wants_state(&self) -> bool {
        lock(&self.clients).iter().any(|c| c.state)
    }

    /// Whether any surface is showing meters, so they must keep running even
    /// while WaveSink sits in the tray.
    pub fn wants_levels(&self) -> bool {
        lock(&self.clients).iter().any(|c| c.levels)
    }

    pub(crate) fn mark_dirty(&self) {
        *lock(&self.dirty) = true;
        self.wake.notify_all();
    }

    /// Send to every client the filter picks; drop the ones that fail.
    fn broadcast(&self, line: &str, pick: impl Fn(&Client) -> bool) {
        let targets: Vec<(u64, Arc<Mutex<UnixStream>>)> = lock(&self.clients)
            .iter()
            .filter(|c| pick(c))
            .map(|c| (c.id, c.writer.clone()))
            .collect();
        for (id, writer) in targets {
            if send_line(&writer, line).is_err() {
                self.remove(id);
            }
        }
    }

    /// One meter frame from the level emitter.
    pub fn publish_levels(&self, raw: &HashMap<String, [f32; 2]>) {
        let levels = Levels::from_raw(&lock(&self.meter_keys), raw);
        self.broadcast(&protocol::event("levels", &levels), |c| c.levels);
    }
}

pub(crate) fn claim(path: &std::path::Path) -> std::io::Result<(std::fs::File, UnixListener)> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        prepare_parent(parent)?;
    }
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    let listener = bind(path)?;
    Ok((lock, listener))
}

/// Forward an explicit launch or CLI gain edit to whichever engine owns the socket.
pub(crate) fn forward_launch(
    path: &std::path::Path,
    volume: Option<(String, u8)>,
    show: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use serde_json::{json, Value};
    let (method, params) = if let Some((mix, volume)) = volume {
        ("set_mix_volume", json!({"mix":mix,"volume":volume}))
    } else if show {
        ("show_window", json!({}))
    } else {
        return Ok(());
    };
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    serde_json::to_writer(
        &mut stream,
        &json!({"id":1,"method":method,"params":params}),
    )?;
    stream.write_all(b"\n")?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    let reply: Value = serde_json::from_str(&line)?;
    if let Some(error) = reply["error"].as_str() {
        return Err(error.to_owned().into());
    }
    Ok(())
}

pub(crate) fn serve_listener(app: Host, listener: UnixListener) {
    let broadcaster = app.clone();
    std::thread::spawn(move || broadcast_state(broadcaster));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let app = app.clone();
                    std::thread::spawn(move || serve(app, stream));
                }
                Err(e) => eprintln!("wavesink: control socket accept: {e}"),
            }
        }
    });
}

pub(crate) fn prepare_parent(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = std::fs::metadata(dir)?;
    let uid = std::fs::metadata("/proc/self")?.uid();
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "WaveSink socket parent must be private and owned by the current user",
        ));
    }
    Ok(())
}

pub(crate) fn bind(path: &std::path::Path) -> std::io::Result<UnixListener> {
    use std::{
        io::ErrorKind,
        os::unix::fs::{FileTypeExt, PermissionsExt},
    };
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        prepare_parent(dir)?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => match UnixStream::connect(path) {
            Ok(_) => {
                return Err(std::io::Error::new(
                    ErrorKind::AddrInUse,
                    "WaveSink is already running",
                ))
            }
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                std::fs::remove_file(path)?
            }
            Err(error) => return Err(error),
        },
        Ok(_) => {
            return Err(std::io::Error::new(
                ErrorKind::AlreadyExists,
                "control socket path is occupied",
            ))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn serve(app: Host, stream: UnixStream) {
    let hub = app.hub();
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let writer = Arc::new(Mutex::new(stream));
    let id = hub.add(writer.clone());
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        match reader
            .by_ref()
            .take(protocol::MAX_LINE)
            .read_line(&mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) if !line.ends_with('\n') => break, // over-long line
            Ok(_) => {}
        }
        if line.trim().is_empty() {
            continue;
        }
        let request = protocol::parse(&line);
        let result = request.call.and_then(|call| {
            let tray_changed = matches!(
                &call,
                protocol::Call::Desktop(
                    desktop::DesktopCall::CreateProfile { .. }
                        | desktop::DesktopCall::DeleteProfile { .. }
                )
            );
            let (value, effect) = match call {
                protocol::Call::Desktop(call) => desktop::dispatch(&app, call)?,
                call => protocol::dispatch(app.state(), call)?,
            };
            if tray_changed {
                app.refresh_tray();
            }
            apply(&app, hub, id, &writer, effect)?;
            Ok(value)
        });
        if send_line(&writer, &protocol::reply(&request.id, result)).is_err() {
            break;
        }
    }
    hub.remove(id);
}

/// Tell the UI and the other subscribers what a call changed.
fn apply(
    app: &Host,
    hub: &Hub,
    id: u64,
    writer: &Mutex<UnixStream>,
    effect: Effect,
) -> Result<(), String> {
    match effect {
        Effect::None => {}
        Effect::Mixer => app.mixer_changed(),
        Effect::Profile(name) => app.profile_changed(name),
        Effect::ShowWindow => app.show_window()?,
        Effect::Subscribe { state, levels } => {
            hub.subscribe(id, state, levels);
            if levels {
                if let Ok(mixer) = app.state().lock_mixer() {
                    *lock(&hub.meter_keys) = protocol::meter_keys(&mixer.routing);
                }
            }
            hub.mark_dirty();
            if state {
                // The first frame goes out before the reply, so a client
                // never acts on a subscription it has no state for.
                if let Ok(snapshot) = Snapshot::current(app.state(), None) {
                    let _ = send_line(writer, &protocol::event("state", &snapshot));
                }
            }
        }
    }
    Ok(())
}

/// Push the state whenever it changes. Changes from this socket wake it at
/// once; changes from anywhere else are found by the poll.
fn broadcast_state(app: Host) {
    let hub = app.hub();
    let mut last: Option<Snapshot> = None;
    let mut profiles: Vec<String> = Vec::new();
    let mut profiles_read: Option<Instant> = None;
    loop {
        let (wants_state, wants_levels) = (hub.wants_state(), hub.wants_levels());
        let poll = if wants_state || wants_levels {
            STATE_POLL
        } else {
            IDLE_POLL
        };
        let forced = {
            let dirty = lock(&hub.dirty);
            let (mut dirty, _) = hub
                .wake
                .wait_timeout_while(dirty, poll, |d| !*d)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *dirty)
        };
        let state = app.state();
        // Meter keys follow Audio FX and new inputs, with or without a
        // state subscriber.
        if wants_levels {
            if let Ok(mixer) = state.lock_mixer() {
                *lock(&hub.meter_keys) = protocol::meter_keys(&mixer.routing);
            }
        }
        if !wants_state {
            last = None;
            continue;
        }
        if forced || profiles_read.is_none_or(|at| at.elapsed() >= PROFILE_POLL) {
            if let Ok(names) = protocol::profile_names() {
                profiles = names;
            }
            profiles_read = Some(Instant::now());
        }
        let Ok(snapshot) = Snapshot::current(state, Some(profiles.clone())) else {
            continue;
        };
        if last.as_ref() != Some(&snapshot) {
            hub.broadcast(&protocol::event("state", &snapshot), |c| c.state);
            last = Some(snapshot);
        }
    }
}
