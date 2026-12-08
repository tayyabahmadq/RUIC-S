#!/usr/bin/env bash
# Unified RUIC launcher (Linux / macOS). See ruic.ps1 for the Windows variant.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${RUIC_TARGET_DIR:-${TMPDIR:-/tmp}/ruic-target}"
CARGO="${CARGO:-$HOME/.cargo/bin/cargo}"
EXE="$TARGET_DIR/debug/ruic"
DECK_EXE="$TARGET_DIR/debug/ruic-deck"
ENGINE_DIR="$ROOT/opus-deck-software"
APP_DIR="$ROOT/app"
BRIDGE_HOST="${RUIC_BRIDGE_HOST:-127.0.0.1}"
BRIDGE_PORT="${RUIC_BRIDGE_PORT:-11435}"

build_rust() {
  if [ ! -x "$EXE" ] || [ ! -x "$DECK_EXE" ] || [ -n "$(find "$ROOT/ruic/src" -type f -newer "$EXE" -print -quit 2>/dev/null)" ]; then
    pkill -f "$EXE" 2>/dev/null || true
    echo "Building RUIC Rust binary..."
    CARGO_TARGET_DIR="$TARGET_DIR" "$CARGO" build --manifest-path "$ROOT/ruic/Cargo.toml"
  fi
}

bridge_up() {
  (echo > "/dev/tcp/$BRIDGE_HOST/$BRIDGE_PORT") >/dev/null 2>&1
}

case "${1:-help}" in
  help)
    echo "RUIC merged system: doctor|init|run|contracts|scaffold|verify|eval|packs|models|memory|serve|status|report|config|crew|deck (native Rust GUI)|engine|build|test"
    ;;
  build)
    build_rust
    (cd "$ENGINE_DIR" && npm run build)
    (cd "$APP_DIR" && npm run build)
    ;;
  test)
    CARGO_TARGET_DIR="$TARGET_DIR" "$CARGO" test --manifest-path "$ROOT/ruic/Cargo.toml"
    (cd "$ENGINE_DIR" && npm test)
    (cd "$APP_DIR" && npm test)
    ;;
  deck)
    build_rust
    echo "Launching RUIC Control Deck (native Rust / egui)..."
    exec "$DECK_EXE"
    ;;
  engine)
    shift
    exec node "$ENGINE_DIR/dist/cli/index.js" "$@"
    ;;
  *)
    build_rust
    exec "$EXE" "$@"
    ;;
esac
