# WaveSink GPUI

The GPUI window uses Ely GPUI Components. A separate Rust process manages the
PipeWire graph, global hotkeys, profiles, meters, tray, and Omarchy integration.
Closing the GPUI window leaves the audio engine running.

Build both processes:

```sh
cargo build --locked --no-default-features --features native-service --bin wavesink-engine
cargo +1.100.0 build --locked --manifest-path gpui/Cargo.toml
```

Run from your desktop session:

```sh
WAVESINK_UI_EXEC="$PWD/gpui/target/debug/wavesink-gpui" target/debug/wavesink-engine
```

Use `--minimized` to start with the tray and no window, or `--headless` to run
without the tray. You can then open `gpui/target/debug/wavesink-gpui` separately.
Both processes use the existing WaveSink control socket. Set
`WAVESINK_CONTROL_SOCKET` for an isolated instance.

The native runtime does not require Node.js, Tauri, or WebKitGTK. Release builds use the Tauri CLI for packaging only.
Run `dbus-run-session -- python3 scripts/test-native-engine.py` after building
the engine to verify headless startup, routing, CLI forwarding, and meter rates.

To verify a 1.4.0 upgrade and rollback, extract the checksum-verified 1.4.0
Debian package into a temporary directory. Run from the repository root with
WirePlumber 0.5+, Xvfb and both releases' runtime dependencies installed.

```sh
TEST_LEGACY=/path/to/1.4.0/usr/bin/wavesink TEST_ENGINE=target/release/wavesink \
  xvfb-run -a dbus-run-session -- python3 scripts/test-native-engine.py
```

The test uses temporary configuration and a private PipeWire server.
