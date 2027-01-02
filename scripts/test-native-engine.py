#!/usr/bin/env python3
"""Run under dbus-run-session. For upgrade and rollback, also use xvfb-run
and set TEST_LEGACY to the extracted 1.4.0 executable and TEST_ENGINE to 1.5.0.
"""
import json
import math
import os
from pathlib import Path
import socket
import statistics
import subprocess
import tempfile
import time
import wave
from array import array

ENGINE = Path(os.getenv("TEST_ENGINE", Path(__file__).resolve().parents[1] / "target/debug/wavesink"))
LEGACY = os.getenv("TEST_LEGACY")


def wait_until(check, timeout=5):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        try:
            if value := check():
                return value
        except (OSError, KeyError, ValueError):
            pass
        time.sleep(0.05)
    raise RuntimeError("Expected WaveSink state did not become available")


def rpc(path, method, **params):
    with socket.socket(socket.AF_UNIX) as stream:
        stream.settimeout(3)
        stream.connect(str(path))
        stream.sendall(json.dumps(dict(id=1, method=method, params=params)).encode() + b"\n")
        result = json.loads(stream.makefile().readline())
        if "error" in result:
            raise RuntimeError(result["error"])
        return result["result"]


def measure(path, count):
    with socket.socket(socket.AF_UNIX) as subscriber:
        subscriber.settimeout(3)
        subscriber.connect(str(path))
        subscriber.sendall(b'{"id":1,"method":"subscribe","params":{"state":false,"levels":true}}\n')
        samples = []
        until = time.monotonic() + 5
        with subscriber.makefile() as lines:
            while len(samples) < count and time.monotonic() < until:
                event = json.loads(lines.readline())
                if event.get("event") == "levels" and any(event["data"]["inputs"].values()):
                    samples.append(time.monotonic())
        assert len(samples) == count, samples
    return 1 / statistics.median(b - a for a, b in zip(samples, samples[1:]))


def mix_peak(path, mix):
    """The loudest a mix gets over half a second."""
    with socket.socket(socket.AF_UNIX) as subscriber:
        subscriber.settimeout(3)
        subscriber.connect(str(path))
        subscriber.sendall(b'{"id":1,"method":"subscribe","params":{"state":false,"levels":true}}\n')
        peak = 0
        until = time.monotonic() + 0.5
        with subscriber.makefile() as lines:
            while time.monotonic() < until:
                event = json.loads(lines.readline())
                if event.get("event") == "levels":
                    peak = max(peak, event["data"]["mixes"].get(mix, 0))
    return peak

def check_sends(path, env, launch, mix, channel, tone_path):
    """What a mix plays must match its sends, however they were reached."""
    def send(input, percent, **fields):
        # A drag, ending on the value under test.
        for step in (70, 60, percent):
            rpc(path, "set_route", input=input, mix=mix, send=step, **fields)
        time.sleep(0.4)
        return mix_peak(path, mix)

    def expect(peak, wanted, what):
        assert abs(peak - wanted) < 0.03 * full + 0.0005, (what, peak / full, wanted / full)

    full = send(channel, 100, enabled=True)
    assert full > 0.05, full
    for percent in (50, 0, 25, 100, 99, 50):
        expect(send(channel, percent), full * percent / 100, f"channel at {percent}%")
    rpc(path, "set_route", input=channel, mix=mix, enabled=False)

    subprocess.run(["pw-cli", "create-node", "adapter", "{ factory.name=support.null-audio-sink "
                    "node.name=test.mic media.class=Audio/Source/Virtual object.linger=true "
                    "audio.position=[FL FR] }"], env=env, check=True, stdout=subprocess.DEVNULL, timeout=5)
    launch("pw-cat", "--playback", "--target", "0", "-P", "node.name=mic.tone", tone_path)
    for side in ("FL", "FR"):
        wait_until(lambda: subprocess.run(
            ["pw-link", f"mic.tone:output_{side}", f"test.mic:input_{side}"],
            env=env, capture_output=True, timeout=5).returncode == 0)
    wait_until(lambda: any(d["name"] == "test.mic" for d in rpc(path, "get_devices")["inputs"]))
    rpc(path, "desktop", action="add_input", label="Mic", source="test.mic")
    mic = next(i["id"] for i in rpc(path, "get_state")["inputs"] if i["kind"] == "hardware")
    rpc(path, "set_input_volume", input=mic, volume=100)
    full = send(mic, 100, enabled=True)
    assert full > 0.05, full
    rpc(path, "set_input_volume", input=mic, volume=50)
    for percent in (50, 0, 100, 50):
        expect(send(mic, percent), full * percent / 200, f"mic at 50%, send at {percent}%")
    rpc(path, "set_input_volume", input=mic, volume=80)
    time.sleep(0.4)
    expect(mix_peak(path, mix), full * 0.4, "mic raised to 80%, send at 50%")
    rpc(path, "set_input_mute", input=mic, muted=True)
    expect(send(mic, 60), 0, "muted mic")
    rpc(path, "set_input_mute", input=mic, muted=False)
    time.sleep(0.4)
    expect(mix_peak(path, mix), full * 0.48, "mic unmuted")

def check_device_profile(path, env):
    """A device loads its profile with no window open."""
    home = rpc(path, "get_state")["active_profile"]
    rpc(path, "desktop", action="create_profile", name="Headset")
    rpc(path, "load_profile", name=home)
    rpc(path, "desktop", action="set_profile_trigger", name="Headset", device="test.headset")
    time.sleep(1.5)
    assert rpc(path, "get_state")["active_profile"] == home
    subprocess.run(["pw-cli", "create-node", "adapter", "{ factory.name=support.null-audio-sink "
                    "node.name=test.headset media.class=Audio/Sink object.linger=true "
                    "audio.position=[FL FR] }"], env=env, check=True, stdout=subprocess.DEVNULL, timeout=5)
    wait_until(lambda: rpc(path, "get_state")["active_profile"] == "Headset", 8)
    time.sleep(0.2)
    auto = rpc(path, "desktop", action="snapshot")["auto_switched"]
    assert auto == {"profile": "Headset", "device": "test.headset"}, auto

def main():
    assert ENGINE.is_file(), f"Build {ENGINE.name} first"
    with tempfile.TemporaryDirectory(prefix="wavesink-engine-test-") as tmp:
        root = Path(tmp)
        config = root / "config"
        config.mkdir(mode=0o700)
        path = root / "control.sock"
        env = os.environ | {
            # PipeWire also reads ~/.config/pipewire, where the user may load
            # network speakers. Nothing here may reach a real device.
            "HOME": str(root),
            "XDG_RUNTIME_DIR": str(root),
            "PIPEWIRE_RUNTIME_DIR": str(root),
            "XDG_CONFIG_HOME": str(config),
            "XDG_STATE_HOME": str(root / "state"),
            "WAVESINK_CONTROL_SOCKET": str(path),
        }
        for variable in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE"):
            env.pop(variable, None)

        # Counts what WaveSink asks systemd, and answers nothing.
        probes = root / "systemctl.log"
        shim = root / "bin/systemctl"
        shim.parent.mkdir()
        shim.write_text(f'#!/bin/sh\necho "$@" >> "{probes}"\nexit 1\n')
        shim.chmod(0o755)
        env["PATH"] = f"{shim.parent}:{env['PATH']}"

        processes = []
        with (root / "engine.log").open("w+") as log:

            def launch(*args):
                process = subprocess.Popen(args, env=env, stdout=log, stderr=log)
                processes.append(process)
                return process

            try:
                launch("pipewire")
                wait_until(lambda: (root / "pipewire-0").is_socket())
                launch("wireplumber", "--profile=policy")
                if LEGACY:
                    env["DISPLAY"] = os.environ["DISPLAY"]
                    old = launch(LEGACY, "--minimized")
                    wait_until(lambda: (config / "wavesink/active_profile").exists(), 15)
                    time.sleep(0.5)
                    before = wait_until(lambda: rpc(path, "get_state"), 15)
                    mix = before["mixes"][0]["id"]
                    channel = next(i["id"] for i in before["inputs"] if i["kind"] == "software")
                    rpc(path, "set_mix_volume", mix=mix, volume=62)
                    rpc(path, "set_route", input=channel, mix=mix, enabled=True, send=79)
                    subprocess.run([ENGINE, "--set-mix-volume", mix, "63"], env=env, check=True, timeout=5)
                    assert old.poll() is None and rpc(path, "get_state")["mixes"][0]["volume"] == 63
                    old.terminate()
                    old.wait(timeout=6)
                    env.pop("DISPLAY")
                    data = config / "wavesink"
                    (data / "assignments.json").write_text(json.dumps({"assignments": [
                        {"match_prop": "application.name", "match_value": "Test Player", "sink_name": channel}
                    ]}))
                    (data / "prefs.json").write_text(json.dumps({"start_minimized": True}))
                    (data / "eq.json").write_text(json.dumps({"configs": {channel: {"preamp_db": -3.0}}}))
                    unit = config / "systemd/user/wavesink.service"
                    unit.parent.mkdir(parents=True, exist_ok=True)
                    unit.write_text("[Service]\nExecStart=/usr/bin/wavesink --minimized\n")
                    saved = {f: f.read_bytes() for f in data.rglob("*") if f.is_file()}
                    saved[unit] = unit.read_bytes()
                    assert data / "routing.json" in saved and data / "active_profile" in saved
                engine = launch(ENGINE, "--headless")
                state = wait_until(lambda: rpc(path, "desktop", action="snapshot"))
                if LEGACY:
                    assert state["mixer"]["mixes"][0]["volume"] == 63
                    assert state["mixer"]["active_profile"] == before["active_profile"]
                    assert state["prefs"]["start_minimized"]
                    assert state["eq"][channel]["preamp_db"] == -3.0
                    assert next(i for i in state["mixer"]["inputs"] if i["id"] == channel)["routes"][mix]["send"] == 79
                    for f, contents in saved.items():
                        assert f.read_bytes() == contents, f.name
                    print("Upgrade preserved", len(saved), "files and restored the 1.4.0 mix and route.")
                mix = state["mixer"]["mixes"][0]["id"]
                channel = next(item["id"] for item in state["mixer"]["inputs"] if item["kind"] == "software")
                subprocess.run([ENGINE, "--set-mix-volume", mix, "72"], env=env, check=True, timeout=4)
                assert rpc(path, "get_state")["mixes"][0]["volume"] == 72
                rpc(path, "toggle_route", input=channel, mix=mix, field="enabled")
                assert not next(item for item in rpc(path, "get_state")["inputs"]
                                if item["id"] == channel)["routes"][mix]["enabled"]
                rpc(path, "toggle_route", input=channel, mix=mix, field="enabled")

                devices = [d["name"] for d in rpc(path, "get_devices")["outputs"]]
                assert not devices, f"The test session is not isolated: {devices}"
                tone_path = root / "tone.wav"
                with wave.open(str(tone_path), "wb") as tone:
                    tone.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
                    period = [int(4000 * math.sin(2 * math.pi * i / 120)) for i in range(120)]
                    tone.writeframes(array("h", [n for n in period for _ in range(2)] * 20000).tobytes())
                launch("pw-cat", "--playback", "--target", channel, tone_path)
                rpc(path, "desktop", action="set_meters", fps=30)
                fast = measure(path, 20)
                rpc(path, "desktop", action="set_meters", fps=10)
                slow = measure(path, 10)
                assert 25 <= fast <= 33 and 8 <= slow <= 12, (fast, slow)
                rpc(path, "desktop", action="set_meters", fps=30)
                if not LEGACY:
                    asked = probes.read_text() if probes.exists() else ""
                    for volume in range(10, 15):
                        rpc(path, "set_mix_volume", mix=mix, volume=volume)
                        rpc(path, "desktop", action="snapshot")
                    assert (probes.read_text() if probes.exists() else "") == asked
                    rpc(path, "set_mix_volume", mix=mix, volume=100)
                    check_sends(path, env, launch, mix, channel, tone_path)
                    check_device_profile(path, env)
                    print("Sends, hardware scaling, device profile and quiet snapshots hold.")
                assert engine.poll() is None
                if LEGACY:
                    engine.terminate()
                    engine.wait(timeout=5)
                    env["DISPLAY"] = os.environ["DISPLAY"]
                    launch(LEGACY, "--minimized")
                    restored = wait_until(lambda: rpc(path, "get_state"), 15)
                    assert restored["mixes"][0]["volume"] == 72
                    assert restored["active_profile"] == before["active_profile"]
                    print("1.4.0 reopened the updated profile.")
                print(f"Headless engine: socket, forwarded volume, routing, {fast:.1f}/{slow:.1f} FPS.")
            except BaseException:
                log.seek(0)
                print(log.read()[-5000:])
                raise
            finally:
                for process in reversed(processes):
                    if process.poll() is None:
                        process.terminate()
                    try:
                        process.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


if __name__ == "__main__":
    main()
