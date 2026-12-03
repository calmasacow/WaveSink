#!/usr/bin/env python3
"""Smoke test: dbus-run-session -- python3 scripts/test-native-engine.py"""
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

ENGINE = Path(__file__).resolve().parents[1] / "target/debug/wavesink-engine"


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


def main():
    assert ENGINE.is_file(), f"Build {ENGINE.name} first"
    with tempfile.TemporaryDirectory(prefix="wavesink-engine-test-") as tmp:
        root = Path(tmp)
        config = root / "config"
        config.mkdir(mode=0o700)
        path = root / "control.sock"
        env = os.environ | {
            "XDG_RUNTIME_DIR": str(root),
            "PIPEWIRE_RUNTIME_DIR": str(root),
            "XDG_CONFIG_HOME": str(config),
            "XDG_STATE_HOME": str(root / "state"),
            "WAVESINK_CONTROL_SOCKET": str(path),
        }
        for variable in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE"):
            env.pop(variable, None)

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
                engine = launch(ENGINE, "--headless")
                state = wait_until(lambda: rpc(path, "desktop", action="snapshot"))
                mix = state["mixer"]["mixes"][0]["id"]
                channel = next(item["id"] for item in state["mixer"]["inputs"] if item["kind"] == "software")
                subprocess.run([ENGINE, "--set-mix-volume", mix, "72"], env=env, check=True, timeout=4)
                assert rpc(path, "get_state")["mixes"][0]["volume"] == 72
                rpc(path, "toggle_route", input=channel, mix=mix, field="enabled")
                assert not next(item for item in rpc(path, "get_state")["inputs"]
                                if item["id"] == channel)["routes"][mix]["enabled"]
                rpc(path, "toggle_route", input=channel, mix=mix, field="enabled")

                tone_path = root / "tone.wav"
                with wave.open(str(tone_path), "wb") as tone:
                    tone.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
                    period = [int(4000 * math.sin(2 * math.pi * i / 120)) for i in range(120)]
                    tone.writeframes(array("h", [n for n in period for _ in range(2)] * 2800).tobytes())
                launch("pw-cat", "--playback", "--target", channel, tone_path)
                rpc(path, "desktop", action="set_meters", fps=30)
                fast = measure(path, 20)
                rpc(path, "desktop", action="set_meters", fps=10)
                slow = measure(path, 10)
                assert 25 <= fast <= 33 and 8 <= slow <= 12, (fast, slow)
                assert engine.poll() is None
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
