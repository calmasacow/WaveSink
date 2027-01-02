//! Loads the profile bound to an output device when that device connects,
//! whether or not the window is open.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::host::Host;
use crate::persistence::profiles::ProfileInfo;
use crate::state::lock;

const POLL: Duration = Duration::from_secs(1);
/// Devices still turning up this soon after startup were already connected.
const STARTUP: Duration = Duration::from_secs(5);
/// A device back within this time never really left (a Bluetooth dropout).
const RECONNECT: Duration = Duration::from_secs(5);

/// Tells new connections from devices that were there all along.
struct Watch {
    started: Instant,
    /// Every device seen, and when it was last present.
    seen: BTreeMap<String, Instant>,
    /// New devices, which must still be there at the next look.
    arriving: Vec<String>,
}

impl Watch {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            seen: BTreeMap::new(),
            arriving: Vec::new(),
        }
    }

    /// Devices that connected and stayed.
    fn connected(&mut self, now: Instant, present: &[String]) -> Vec<String> {
        let settled: Vec<String> = std::mem::take(&mut self.arriving)
            .into_iter()
            .filter(|name| present.contains(name))
            .collect();
        // Present at the last look counts however long ago that was.
        let looked = self.seen.values().max().copied();
        self.seen
            .retain(|_, last| Some(*last) == looked || now.duration_since(*last) < RECONNECT);
        if now.duration_since(self.started) >= STARTUP {
            self.arriving = present
                .iter()
                .filter(|name| !self.seen.contains_key(*name))
                .cloned()
                .collect();
        }
        for name in present {
            self.seen.insert(name.clone(), now);
        }
        settled
    }
}

/// The first profile, in name order, bound to one of these devices.
fn bound(profiles: &[ProfileInfo], devices: &[String]) -> Option<(String, String)> {
    profiles.iter().find_map(|profile| {
        let device = profile.trigger_device.as_ref()?;
        devices
            .contains(device)
            .then(|| (profile.name.clone(), device.clone()))
    })
}

pub fn spawn(app: Host) {
    std::thread::spawn(move || {
        let mut watch = Watch::new(Instant::now());
        let mut active = None;
        loop {
            // A failed listing says nothing about what is connected.
            if let Ok(outputs) = app.state().backend.list_output_devices() {
                let names: Vec<String> = outputs.into_iter().map(|d| d.name).collect();
                let connected = watch.connected(Instant::now(), &names);
                let current = app
                    .state()
                    .lock_mixer()
                    .ok()
                    .and_then(|mixer| mixer.active_profile.clone());
                // Someone chose a profile since the device appeared: theirs
                // stands.
                let chosen = std::mem::replace(&mut active, current.clone()) != current;
                if !connected.is_empty() && !chosen {
                    if let Err(e) = switch(&app, &connected, current) {
                        eprintln!("wavesink: device profile switch failed: {e}");
                    }
                    active = app
                        .state()
                        .lock_mixer()
                        .ok()
                        .and_then(|mixer| mixer.active_profile.clone());
                }
            }
            std::thread::sleep(POLL);
        }
    });
}

fn switch(app: &Host, connected: &[String], current: Option<String>) -> Result<(), String> {
    let profiles = crate::commands::profiles::list_profiles()?;
    let Some((name, device)) = bound(&profiles, connected) else {
        return Ok(());
    };
    if current.as_ref() == Some(&name) {
        return Ok(());
    }
    eprintln!("wavesink: {device} connected, loading profile {name}");
    crate::commands::profiles::load_profile_on(app.state(), name.clone())?;
    *lock(&app.state().auto_switched) = Some((name, device));
    app.profile_changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_a_device_that_connects_and_stays_counts() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut watch = Watch::new(start);
        assert!(watch.connected(at(0), &names(&["dac"])).is_empty());
        // Still enumerating at login.
        assert!(watch.connected(at(3), &names(&["dac", "hdmi"])).is_empty());
        assert!(watch.connected(at(6), &names(&["dac", "hdmi"])).is_empty());
        // Connects, and is acted on once.
        let headset = names(&["dac", "hdmi", "headset"]);
        assert!(watch.connected(at(7), &headset).is_empty());
        assert_eq!(watch.connected(at(8), &headset), names(&["headset"]));
        assert!(watch.connected(at(9), &headset).is_empty());
        // A dropout is not a connection; neither is a flicker.
        assert!(watch.connected(at(10), &names(&["dac", "hdmi"])).is_empty());
        assert!(watch.connected(at(12), &headset).is_empty());
        assert!(watch.connected(at(13), &headset).is_empty());
        assert!(watch.connected(at(14), &names(&["dac", "usb"])).is_empty());
        assert!(watch.connected(at(15), &names(&["dac"])).is_empty());
        // Gone for good, then back.
        assert!(watch.connected(at(20), &names(&["dac"])).is_empty());
        assert!(watch.connected(at(21), &headset).is_empty());
        assert!(watch
            .connected(at(22), &headset)
            .contains(&"headset".to_string()));
    }

    #[test]
    fn the_first_bound_profile_by_name_wins() {
        let profile = |name: &str, device: Option<&str>| ProfileInfo {
            name: name.into(),
            trigger_device: device.map(str::to_string),
        };
        let profiles = [
            profile("Calls", Some("headset")),
            profile("Default", None),
            profile("Music", Some("dac")),
        ];
        assert_eq!(
            bound(&profiles, &names(&["dac", "headset"])),
            Some(("Calls".into(), "headset".into()))
        );
        assert_eq!(bound(&profiles, &names(&["hdmi"])), None);
    }
}
