use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Cell {
    pub enabled: bool,
    pub send: u8,
    pub muted: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Input {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub volume: u8,
    pub muted: bool,
    pub routes: BTreeMap<String, Cell>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Mix {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Mixer {
    pub inputs: Vec<Input>,
    pub mixes: Vec<Mix>,
    pub profiles: Vec<String>,
    pub active_profile: Option<String>,
    pub solo: Option<String>,
    pub meter_pro: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_virtual: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct AudioApp {
    pub index: Option<u32>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub muted: bool,
    pub last_seen: Option<u64>,
    #[serde(alias = "app_name")]
    pub display_name: String,
    pub alias: Option<String>,
    pub match_prop: String,
    pub match_value: String,
    pub icon_path: Option<String>,
    pub assigned_sink: Option<String>,
    pub volume_percent: Option<u8>,
    #[serde(default)]
    pub ignored: bool,
}

impl AudioApp {
    pub fn label(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.display_name)
    }
}

#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Routing {
    pub inputs: Vec<InputDef>,
    pub mixes: Vec<MixDef>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct InputDef {
    pub id: String,
    pub source_name: String,
    pub fx: Value,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct MixDef {
    pub id: String,
    pub output_bindings: Vec<Binding>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Binding {
    pub device: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Levels {
    pub inputs: BTreeMap<String, f32>,
    pub mixes: BTreeMap<String, f32>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub trigger_device: Option<String>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct OmarchyTheme {
    pub name: String,
    pub colors: BTreeMap<String, String>,
}

#[derive(Clone, Default, Deserialize, PartialEq)]
pub struct Desktop {
    pub mixer: Mixer,
    pub omarchy: Option<OmarchyTheme>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub routing: Routing,
    #[serde(default)]
    pub inputs: Vec<Device>,
    #[serde(default)]
    pub outputs: Vec<Device>,
    #[serde(default)]
    pub apps: Vec<AudioApp>,
    #[serde(default)]
    pub history: Vec<AudioApp>,
    #[serde(default)]
    pub eq: BTreeMap<String, Value>,
    #[serde(default)]
    pub prefs: Value,
    #[serde(default)]
    pub engine_reset: Value,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub version: String,
}

#[derive(Clone)]
pub struct Client(PathBuf);

impl Client {
    pub fn new() -> Self {
        let socket = std::env::var_os("WAVESINK_CONTROL_SOCKET")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(|dir| PathBuf::from(dir).join("wavesink/control.sock"))
            })
            .unwrap_or_else(|| {
                let uid = std::fs::metadata("/proc/self").map_or(0, |meta| meta.uid());
                std::env::temp_dir().join(format!("wavesink-{uid}/control.sock"))
            });
        Self(socket)
    }

    pub fn socket_path(&self) -> &std::path::Path {
        &self.0
    }

    fn connect(&self) -> Result<UnixStream, String> {
        let stream = UnixStream::connect(&self.0).map_err(|error| {
            // The AppImage opens this window when the engine cannot load.
            std::env::var("WAVESINK_STARTUP_ERROR")
                .unwrap_or_else(|_| format!("Cannot reach the WaveSink audio engine: {error}"))
        })?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        Ok(stream)
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let stream = self.connect()?;
        if method == "desktop" && params["action"] == "check_update" {
            // GitHub requests have a 20-second timeout in the engine.
            stream
                .set_read_timeout(Some(Duration::from_secs(25)))
                .map_err(|e| e.to_string())?;
        }
        let mut reader = BufReader::new(stream);
        send(reader.get_mut(), method, params)?;
        let reply = receive(&mut reader)?;
        if let Some(error) = reply.get("error").and_then(Value::as_str) {
            return Err(error.into());
        }
        reply
            .get("result")
            .cloned()
            .ok_or_else(|| "Invalid control socket reply".into())
    }

    pub fn snapshot(&self) -> Result<Desktop, String> {
        match self.call("desktop", json!({"action": "snapshot"})) {
            Ok(reply) => serde_json::from_value(reply).map_err(|e| e.to_string()),
            Err(error) if error.contains("unknown variant `desktop`") => {
                let mixer = serde_json::from_value(self.call("get_state", json!({}))?)
                    .map_err(|e| e.to_string())?;
                let devices = self.call("get_devices", json!({}))?;
                let about = self.call("hello", json!({}))?;
                Ok(Desktop {
                    mixer,
                    inputs: serde_json::from_value(devices["inputs"].clone())
                        .map_err(|e| e.to_string())?,
                    outputs: serde_json::from_value(devices["outputs"].clone())
                        .map_err(|e| e.to_string())?,
                    version: about["version"].as_str().unwrap_or_default().into(),
                    ..Desktop::default()
                })
            }
            Err(error) => Err(error),
        }
    }

    pub fn follow_levels(
        &self,
        levels: &std::sync::Weak<std::sync::Mutex<Levels>>,
    ) -> Result<(), String> {
        let stream = self.connect()?;
        // Silence deliberately has no frames. EOF still wakes us when the engine stops.
        stream
            .set_read_timeout(None)
            .map_err(|error| error.to_string())?;
        let mut reader = BufReader::new(stream);
        send(
            reader.get_mut(),
            "subscribe",
            json!({"state": false, "levels": true}),
        )?;
        while levels.strong_count() > 0 {
            let reply = receive(&mut reader)?;
            if let Some(error) = reply["error"].as_str() {
                return Err(error.into());
            }
            if reply["event"] == "levels" {
                let next =
                    serde_json::from_value(reply["data"].clone()).map_err(|e| e.to_string())?;
                if let Some(levels) = levels.upgrade()
                    && let Ok(mut frame) = levels.lock()
                {
                    *frame = next;
                }
            }
        }
        Ok(())
    }
}

fn send(stream: &mut UnixStream, method: &str, params: Value) -> Result<(), String> {
    serde_json::to_writer(
        &mut *stream,
        &json!({"id": 1, "method": method, "params": params}),
    )
    .map_err(|e| e.to_string())?;
    stream.write_all(b"\n").map_err(|e| e.to_string())
}

fn receive(reader: &mut BufReader<UnixStream>) -> Result<Value, String> {
    let mut line = String::new();
    if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
        return Err("WaveSink closed the control connection".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}
