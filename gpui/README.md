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

The native build does not require Node.js, Tauri, or WebKitGTK. The original
release packaging still builds the legacy app with the default Cargo features.
Run `dbus-run-session -- python3 scripts/test-native-engine.py` after building
the engine to verify headless startup, routing, CLI forwarding, and meter rates.
