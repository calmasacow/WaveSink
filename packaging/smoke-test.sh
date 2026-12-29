#!/usr/bin/env bash
set -euo pipefail
unset WAVESINK_CONTROL_SOCKET WAVESINK_UI_EXEC WAYLAND_DISPLAY
export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" PIPEWIRE_RUNTIME_DIR="$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME"
trap 'kill "$pw" 2>/dev/null || true; rm -rf "$XDG_RUNTIME_DIR"' EXIT
pipewire &
pw=$!
xvfb-run -a -s "-screen 0 1280x800x24" bash -eu -c '
  "$@" &
  engine=$!
  trap "kill $engine 2>/dev/null || true" EXIT
  for i in {1..60}; do
    kill -0 "$engine"
    if [[ -S "$XDG_RUNTIME_DIR/wavesink/control.window.sock" ]]; then
      sleep 5
      kill -0 "$engine"
      grep -Fq "$XDG_RUNTIME_DIR/wavesink/control.window.sock" /proc/net/unix
      exit 0
    fi
    sleep 0.5
  done
  echo "GPUI window did not start" >&2
  exit 1
' bash "${@:-/usr/bin/wavesink}"
