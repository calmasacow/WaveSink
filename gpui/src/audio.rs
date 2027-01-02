use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, ErrorKind, Write},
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

/// An app that could not be moved to the channel its rule names.
#[derive(Clone, Deserialize, PartialEq)]
pub struct RouteFailure {
    pub index: u32,
    pub target: String,
    pub error: String,
    /// The engine is still trying on its own.
    pub retrying: bool,
}

/// The profile a device connection loaded.
#[derive(Clone, Deserialize, PartialEq)]
pub struct AutoSwitch {
    pub profile: String,
    pub device: String,
}

fn yes() -> bool {
    true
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
    /// False when systemd could not be asked.
    #[serde(default = "yes")]
    pub autostart_known: bool,
    #[serde(default)]
    pub route_failures: Vec<RouteFailure>,
    /// Mixes that could not be set up, by id.
    #[serde(default)]
    pub mix_issues: BTreeMap<String, String>,
    /// The update or reset running now.
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub auto_switched: Option<AutoSwitch>,
    /// Differs in every engine process.
    #[serde(default)]
    pub instance: u64,
    #[serde(default)]
    pub version: String,
}

/// The engine hung up, which it also does when it restarts.
pub const CLOSED: &str = "WaveSink closed the control connection";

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
        let patience = match params["action"].as_str().filter(|_| method == "desktop") {
            // GitHub requests have a 20-second timeout in the engine.
            Some("check_update") => 25,
            // Three tries of up to ten minutes each.
            Some("install_update") => 3600,
            // Waits for the user to answer their desktop.
            Some("configure_hotkeys") => 600,
            Some("launch_update") => 30,
            Some("reset_engine" | "reset_app") => 120,
            _ => 2,
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(patience)))
            .map_err(|e| e.to_string())?;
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

    /// Levels, mutes, routes and profiles: cheap next to a full snapshot.
    pub fn state(&self) -> Result<Mixer, String> {
        serde_json::from_value(self.call("get_state", json!({}))?).map_err(|e| e.to_string())
    }

    pub fn snapshot(&self) -> Result<Desktop, String> {
        match self.call("desktop", json!({"action": "snapshot"})) {
            Ok(reply) => serde_json::from_value(reply).map_err(|e| e.to_string()),
            Err(error) if error.contains("unknown variant `desktop`") => {
                let mixer = self.state()?;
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

    /// Follow the meters until the connection ends. `connected` gets a handle
    /// to hang up with, and says whether to go on.
    pub fn follow_levels(
        &self,
        connected: impl FnOnce(UnixStream) -> bool,
        mut frame: impl FnMut(Levels),
    ) -> Result<(), String> {
        let stream = self.connect()?;
        // Silence deliberately has no frames. EOF still wakes us when the engine stops.
        stream
            .set_read_timeout(None)
            .map_err(|error| error.to_string())?;
        if !connected(stream.try_clone().map_err(|error| error.to_string())?) {
            return Ok(());
        }
        let mut reader = BufReader::new(stream);
        send(
            reader.get_mut(),
            "subscribe",
            json!({"state": false, "levels": true}),
        )?;
        loop {
            let mut reply = receive(&mut reader)?;
            if let Some(error) = reply["error"].as_str() {
                return Err(error.into());
            }
            if reply["event"] == "levels" {
                frame(serde_json::from_value(reply["data"].take()).map_err(|e| e.to_string())?);
            }
        }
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
    let read = reader.read_line(&mut line).map_err(|e| match e.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "WaveSink did not answer in time".into(),
        ErrorKind::ConnectionReset => CLOSED.into(),
        _ => e.to_string(),
    })?;
    if read == 0 {
        return Err(CLOSED.into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}
