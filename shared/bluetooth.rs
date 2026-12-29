use serde_json::Value;
use std::{collections::BTreeMap, process::Command};

const SINK: &str = "0000110b-0000-1000-8000-00805f9b34fb";

fn bluez(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("busctl")
        .args([
            "--system",
            "--json=short",
            "--timeout=12s",
            "call",
            "org.bluez",
        ])
        .args(args)
        .output()
        .map_err(|e| format!("Bluetooth unavailable: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(output.stdout)
}

fn devices() -> Result<Value, String> {
    let bytes = bluez(&[
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
    ])?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn sinks(objects: &Value) -> impl Iterator<Item = (&str, String, &str)> {
    objects["data"][0]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(path, interfaces)| {
            let d = &interfaces["org.bluez.Device1"];
            if d["Paired"]["data"] != true
                || !d["UUIDs"]["data"].as_array()?.iter().any(|id| id == SINK)
            {
                return None;
            }
            let address = d["Address"]["data"].as_str()?;
            Some((
                path.as_str(),
                format!("bluez_output.{}", address.replace(':', "_")),
                d["Alias"]["data"].as_str().unwrap_or(address),
            ))
        })
}

pub fn paired() -> Result<BTreeMap<String, String>, String> {
    Ok(sinks(&devices()?)
        .map(|(_, key, alias)| (key, alias.to_owned()))
        .collect())
}

pub fn connect(key: &str) -> Result<(), String> {
    connect_profile(key).map_err(|error| {
        format!("Couldn’t connect audio. Check that the headphones are on and available. {error}")
    })
}

fn connect_profile(key: &str) -> Result<(), String> {
    let objects = devices()?;
    let (path, _, _) = sinks(&objects)
        .find(|(_, id, _)| id == key)
        .ok_or("Bluetooth headphones no longer paired")?;
    let request = || bluez(&[path, "org.bluez.Device1", "ConnectProfile", "s", SINK]);
    match request() {
        Err(e) if e.contains("br-connection-busy") => {
            bluez(&[path, "org.bluez.Device1", "Disconnect"])?;
            std::thread::sleep(std::time::Duration::from_secs(2));
            request()?;
        }
        result => {
            result?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_paired_audio_sinks() {
        let mut device = serde_json::json!({"org.bluez.Device1":{
            "Address":{"data":"AA:BB"}, "Alias":{"data":"Headphones"},
            "Paired":{"data":true}, "UUIDs":{"data":[SINK]}
        }});
        let mut objects = serde_json::json!({"data":[{"stereo":device}]});
        device["org.bluez.Device1"]["Paired"]["data"] = false.into();
        objects["data"][0]["nearby"] = device.clone();
        device["org.bluez.Device1"]["Paired"]["data"] = true.into();
        device["org.bluez.Device1"]["UUIDs"]["data"] = serde_json::json!(["00001800"]);
        objects["data"][0]["le"] = device;
        assert_eq!(
            sinks(&objects).collect::<Vec<_>>(),
            [("stereo", "bluez_output.AA_BB".into(), "Headphones")]
        );
    }
}
