#!/usr/bin/env bash
set -euo pipefail

cargo build --release --no-default-features --features native-service --bin wavesink-engine
export CARGO_PROFILE_RELEASE_STRIP=debuginfo
cargo build --locked --release --manifest-path gpui/Cargo.toml
# Preserve the executable used by desktop entries, systemd, and older updaters.
install -m755 target/release/wavesink-engine target/release/wavesink
install -m755 gpui/target/release/wavesink-gpui target/release/wavesink-gpui
npm run tauri bundle -- --config packaging/native.json
