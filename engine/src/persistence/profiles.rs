use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::audio::types::VirtualSink;
use crate::error::SinkError;
use crate::persistence::assignments::Assignments;

/// A named snapshot of the mixer, stored as JSON in
/// `$XDG_CONFIG_HOME/wavesink/profiles/<name>.json`: the routing model plus
/// app assignments and channel EQ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// Inputs, mixes, cells, levels and outputs; absent in profiles written
    /// before the routing model existed.
    #[serde(default)]
    pub routing: crate::routing_model::RoutingModel,
    #[serde(default)]
    pub assignments: Assignments,
    /// Per-channel parametric EQ; default keeps older profile files loadable.
    #[serde(default)]
    pub eq: crate::persistence::eq::ChannelEq,
    /// Output device (node.name) whose appearance auto-loads this profile -
    /// Sonar-style hardware profile switching.
    #[serde(default)]
    pub trigger_device: Option<String>,
    /// The original Sink layout, read from older profiles only to build their
    /// routing model; never written.
    #[serde(default, skip_serializing)]
    pub channels: Vec<VirtualSink>,
    #[serde(default, skip_serializing)]
    pub buses: crate::persistence::buses::Buses,
    #[serde(default, skip_serializing)]
    pub outputs: crate::persistence::outputs::ChannelOutputs,
}

impl Profile {
    /// The live mixer as a profile.
    pub fn snapshot(
        name: &str,
        mixer: &crate::mixer::state::MixerState,
        trigger_device: Option<String>,
    ) -> Self {
        Self {
            name: name.to_string(),
            routing: mixer.routing.clone(),
            assignments: mixer.assignments.clone(),
            eq: mixer.eq.clone(),
            trigger_device,
            channels: Vec::new(),
            buses: Default::default(),
            outputs: Default::default(),
        }
    }

    /// This profile's routing model, built from its original Sink layout
    /// when it predates the model (see `RoutingModel::load_or_migrate`).
    fn migrate_routing(&mut self) {
        use crate::routing_model::{RoutingModel, ROUTING_VERSION};
        let legacy = || {
            let channels = crate::persistence::channels::Channels {
                channels: self
                    .channels
                    .iter()
                    .map(|c| crate::persistence::channels::ChannelDef {
                        name: c.name.clone(),
                        label: c.label.clone(),
                        icon: c.icon.clone(),
                        icon_color: c.icon_color.clone(),
                        volume_percent: c.volume_percent,
                        muted: c.muted,
                    })
                    .collect(),
            };
            RoutingModel::from_legacy(&channels, &self.buses, &self.outputs)
        };
        if self.routing.inputs.is_empty() {
            self.routing = legacy();
        } else if self.routing.version < ROUTING_VERSION && !self.channels.is_empty() {
            let legacy = legacy();
            self.routing.fold_legacy(&legacy);
        }
        self.routing.version = ROUTING_VERSION;
        self.routing.clamp_levels();
        self.routing.ensure_an_output();
    }
}

/// Listing entry: name plus trigger metadata for the UI/auto-switcher.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileInfo {
    pub name: String,
    pub trigger_device: Option<String>,
}

fn profiles_dir() -> Result<PathBuf, SinkError> {
    Ok(crate::persistence::app_config_dir()?.join("profiles"))
}

/// Profile names become file names: restrict to a safe charset so a name
/// can never traverse out of the profiles directory.
pub fn sanitize_name(name: &str) -> Result<String, SinkError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(SinkError::Config(
            "profile name must be 1-64 characters".into(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
    {
        return Err(SinkError::Config(
            "profile name may only contain letters, digits, spaces, '-' and '_'".into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn profile_path(name: &str) -> Result<PathBuf, SinkError> {
    Ok(profiles_dir()?.join(format!("{}.json", sanitize_name(name)?)))
}

pub fn list() -> Result<Vec<ProfileInfo>, SinkError> {
    let dir = profiles_dir()?;
    let mut infos = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(infos),
        Err(e) => return Err(e.into()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                infos.push(ProfileInfo {
                    name: stem.to_string(),
                    trigger_device: trigger_of(&path),
                });
            }
        }
    }
    infos.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(infos)
}

/// A profile's trigger device, parsed again only when its file was replaced
/// (every save renames a new file into place, so the inode changes).
fn trigger_of(path: &std::path::Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    type Stamp = (u64, i64, i64, u64);
    static CACHE: Mutex<BTreeMap<PathBuf, (Stamp, Option<String>)>> = Mutex::new(BTreeMap::new());

    let meta = fs::metadata(path).ok()?;
    let stamp = (meta.ino(), meta.mtime(), meta.mtime_nsec(), meta.len());
    let mut cache = crate::state::lock(&CACHE);
    if let Some((seen, trigger)) = cache.get(path) {
        if *seen == stamp {
            return trigger.clone();
        }
    }
    let trigger = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Profile>(&raw).ok())
        .and_then(|p| p.trigger_device);
    cache.insert(path.to_owned(), (stamp, trigger.clone()));
    cache.retain(|path, _| path.exists());
    trigger
}

/// Save a new profile. Never replaces a file, readable or not.
pub fn create(profile: &Profile) -> Result<(), SinkError> {
    let path = profile_path(&profile.name)?;
    // Not `exists()`, which reports an unreadable path as free.
    if fs::symlink_metadata(&path).is_ok() {
        return Err(SinkError::Config(format!(
            "profile \"{}\" already exists",
            profile.name
        )));
    }
    save(profile)
}

/// Set or clear the trigger device on an existing profile file.
pub fn set_trigger(name: &str, trigger_device: Option<String>) -> Result<(), SinkError> {
    let mut profile = load(name)?;
    profile.trigger_device = trigger_device;
    save(&profile)
}

pub fn save(profile: &Profile) -> Result<(), SinkError> {
    let path = profile_path(&profile.name)?;
    if let Some(parent) = path.parent() {
        crate::persistence::ensure_private_dir(parent)?;
    }
    let json = serde_json::to_string_pretty(profile)
        .map_err(|e| SinkError::Config(format!("serialize profile: {e}")))?;
    super::write_atomic(&path, &json)?;
    Ok(())
}

pub fn load(name: &str) -> Result<Profile, SinkError> {
    let path = profile_path(name)?;
    let raw = fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SinkError::Config(format!("no such profile: {name}"))
        } else {
            e.into()
        }
    })?;
    let mut profile: Profile = serde_json::from_str(&raw)
        .map_err(|e| SinkError::Config(format!("malformed profile {name}: {e}")))?;
    let max = crate::commands::routing::MAX_VOLUME;
    for channel in &mut profile.channels {
        channel.volume_percent = channel.volume_percent.min(max);
    }
    profile.buses.clamp_loaded();
    profile.migrate_routing();
    Ok(profile)
}

pub fn delete(name: &str) -> Result<(), SinkError> {
    let path = profile_path(name)?;
    fs::remove_file(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SinkError::Config(format!("no such profile: {name}"))
        } else {
            e.into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_a_profile_keeps_an_unreadable_one() {
        let _cfg = crate::persistence::testing::TempConfig::new("profile-create");
        let path = profile_path("Calls").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ not json").unwrap();
        assert!(crate::commands::profiles::create_blank_profile_on("Calls".into()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        crate::commands::profiles::create_blank_profile_on("Music".into()).unwrap();
        assert!(load("Music").is_ok());
    }

    #[test]
    fn listing_follows_a_changed_trigger() {
        let _cfg = crate::persistence::testing::TempConfig::new("profile-trigger");
        crate::commands::profiles::create_blank_profile_on("Calls".into()).unwrap();
        assert_eq!(list().unwrap()[0].trigger_device, None);
        set_trigger("Calls", Some("headset".into())).unwrap();
        assert_eq!(
            list().unwrap()[0].trigger_device.as_deref(),
            Some("headset")
        );
    }

    #[test]
    fn sanitize_accepts_reasonable_names() {
        assert_eq!(sanitize_name("Gaming").expect("valid"), "Gaming");
        assert_eq!(
            sanitize_name("  Work_2 -late ").expect("valid"),
            "Work_2 -late"
        );
    }

    #[test]
    fn sanitize_rejects_traversal_and_garbage() {
        assert!(sanitize_name("../etc/passwd").is_err());
        assert!(sanitize_name("a/b").is_err());
        assert!(sanitize_name("").is_err());
        assert!(sanitize_name("   ").is_err());
        assert!(sanitize_name(&"x".repeat(65)).is_err());
        assert!(sanitize_name("nul\0byte").is_err());
    }
}
