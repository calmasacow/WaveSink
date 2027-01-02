mod audio;
mod commands;
mod control;
#[path = "../../shared/equalizer.rs"]
mod equalizer;
mod error;
mod host;
mod hotkeys;
mod mixer;
mod omarchy;
mod persistence;
pub(crate) mod routing_model;
mod service;
mod state;
mod triggers;
pub use service::run;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use audio::pw_native::levels::LevelStore;
use audio::pw_native::PipeWireBackend;
use host::Host;

const SET_MIX_VOLUME_FLAG: &str = "--set-mix-volume";

/// Meter rate for the level emitter, set from prefs at startup and by
/// `set_meter_prefs`.
pub(crate) static METER_FPS: AtomicU8 = AtomicU8::new(30);

/// `--set-mix-volume <mix> <percent>` from a forwarded argv, percent clamped
/// to the mix range.
fn parse_set_mix_volume(argv: &[String]) -> Option<(String, u8)> {
    let at = argv.iter().position(|a| a == SET_MIX_VOLUME_FLAG)?;
    let name = argv.get(at + 1)?;
    let percent: u16 = argv.get(at + 2)?.parse().ok()?;
    let volume = percent.min(u16::from(commands::routing::MAX_VOLUME)) as u8;
    Some((name.clone(), volume))
}

/// How long startup waits for PipeWire before giving up.
const PIPEWIRE_CONNECT_ATTEMPTS: u32 = 20;
const PIPEWIRE_CONNECT_RETRY: Duration = Duration::from_millis(500);

fn connect_pipewire() -> Result<PipeWireBackend, error::SinkError> {
    let mut attempt = 1;
    loop {
        match PipeWireBackend::new() {
            Ok(backend) => return Ok(backend),
            Err(e) if attempt >= PIPEWIRE_CONNECT_ATTEMPTS => return Err(e),
            Err(_) => {
                attempt += 1;
                std::thread::sleep(PIPEWIRE_CONNECT_RETRY);
            }
        }
    }
}

/// The gap before a new stream lands on its channel is audible, and a
/// native check is cheap enough to run this often.
const ROUTE_ENFORCE_INTERVAL: Duration = Duration::from_millis(200);

/// Enforces assignments from the backend; the window may be closed.
fn spawn_route_enforcer(handle: Host) {
    std::thread::spawn(move || {
        let interval = ROUTE_ENFORCE_INTERVAL;
        let mut last_error: Option<String> = None;
        let mut failures: u32 = 0;
        loop {
            let pause = if failures >= 3 {
                interval * 10
            } else {
                interval
            };
            std::thread::sleep(pause);
            let state = handle.state();
            match commands::devices::refresh_streams(state) {
                Ok(_) => {
                    last_error = None;
                    failures = 0;
                }
                Err(e) => {
                    failures = failures.saturating_add(1);
                    if last_error.as_deref() != Some(e.as_str()) {
                        eprintln!("wavesink: auto-route enforcement failed: {e}");
                        last_error = Some(e);
                    }
                }
            }
        }
    });
}

/// Streams peak levels to control-socket subscribers at the meter rate.
/// Peaks are drained (read-and-reset), so silence decays to zero.
fn spawn_level_emitter(handle: Host, levels: Arc<LevelStore>) {
    std::thread::spawn(move || {
        let mut prev_all_zero = false;
        let mut meters_on: Option<bool> = None;
        loop {
            // Pause the meter streams themselves while nobody is watching, so
            // metering costs nothing then.
            let active = handle.hub().wants_levels();
            if meters_on != Some(active) {
                match handle.state().backend.set_meters_active(active) {
                    Ok(()) => meters_on = Some(active),
                    Err(e) => eprintln!("wavesink: set_meters_active: {e}"),
                }
            }
            if !active {
                // Force a fresh frame when metering resumes.
                prev_all_zero = false;
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            let fps = METER_FPS.load(Ordering::Relaxed).max(1);
            std::thread::sleep(Duration::from_millis(1000 / u64::from(fps)));
            // The meter registry is dynamic (user-defined channels + mic).
            let payload: HashMap<String, [f32; 2]> = levels
                .names()
                .into_iter()
                .map(|(name, slot)| (name, [levels.drain(slot, 0), levels.drain(slot, 1)]))
                .collect();
            // Emit the first all-zero frame so the meters settle to zero, then
            // go quiet until sound returns instead of pushing silence.
            let all_zero = payload.values().all(|[l, r]| *l < 1e-4 && *r < 1e-4);
            if all_zero && prev_all_zero {
                continue;
            }
            prev_all_zero = all_zero;
            handle.hub().publish_levels(&payload);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::parse_set_mix_volume;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_set_mix_volume() {
        let argv = args(&["wavesink", "--set-mix-volume", "sink_bus_stream", "80"]);
        assert_eq!(
            parse_set_mix_volume(&argv),
            Some(("sink_bus_stream".to_string(), 80))
        );
    }

    #[test]
    fn clamps_set_mix_volume() {
        let argv = args(&["wavesink", "--set-mix-volume", "sink_bus_chat", "400"]);
        assert_eq!(
            parse_set_mix_volume(&argv),
            Some(("sink_bus_chat".to_string(), 100))
        );
    }

    #[test]
    fn rejects_incomplete_set_mix_volume() {
        assert_eq!(parse_set_mix_volume(&args(&["wavesink"])), None);
        assert_eq!(
            parse_set_mix_volume(&args(&["wavesink", "--set-mix-volume", "sink_bus_chat"])),
            None
        );
        assert_eq!(
            parse_set_mix_volume(&args(&["wavesink", "--set-mix-volume", "x", "-5"])),
            None
        );
    }
}
