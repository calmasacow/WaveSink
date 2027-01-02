# Testing and manual verification

## Automated checks

```bash
cargo test --locked
cargo test --locked --manifest-path gpui/Cargo.toml
cargo build --locked
dbus-run-session -- python3 scripts/test-native-engine.py
```

`cargo test` exercises the mock backend and persistence; the script runs the real
engine on a private PipeWire server. Neither proves your live PipeWire graph.

The script gives PipeWire a private `HOME`, because a network-speaker module in
`~/.config/pipewire` would otherwise load and could play the test tone aloud.

## Live PipeWire smoke test

Run the app with a working PipeWire and WirePlumber session:

see the [build instructions](../gpui/README.md).

Then verify:

1. Start a game, Discord, browser, and Spotify. Assign each app to a software
   input and restart WaveSink; assignments must persist.
2. Set different Personal and Stream sends. Move the Personal source fader;
   both destinations should change proportionally, but changing a cell send
   must affect only its destination.
3. Bind Personal to your headphones and Stream to nothing. Only Personal must
   be audible; moving Personal's mix slider must change what you hear and
   leave Stream untouched.
4. Select `WaveSink: Stream` in OBS and `WaveSink: Chat` in Discord. Neither should
   require Desktop Audio.
5. Mute Music on Stream and confirm it remains audible in Personal.
6. Add a new app/input and confirm Chat does not receive it automatically.
7. Turn on a hardware input's Audio FX (gate/compressor/limiter) and confirm
   the processed signal reaches every mix that input is routed to, and that
   turning every stage off returns it to a direct link.
8. Destroy a custom mix and inspect the PipeWire graph for orphaned null sinks
   or links.
9. Switch profiles and verify source levels, cell sends/mutes, mix levels and
   output bindings restore together.

Useful inspection commands:

```bash
wpctl status
pw-dump > /tmp/wavesink-pw-dump.json
pw-link -l
```

The UI and command layer can pass without proving realtime routing. Always
run the live checklist before calling a graph milestone complete.
