#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if ! rustup target list --installed | grep -qx "x86_64-pc-windows-msvc"; then
  echo "Installing Rust target x86_64-pc-windows-msvc..."
  rustup target add x86_64-pc-windows-msvc
fi

if ! command -v cargo-xwin >/dev/null 2>&1; then
  echo "Error: cargo-xwin is not installed. Run: cargo install --locked cargo-xwin" >&2
  exit 1
fi

cargo xwin build --release --target x86_64-pc-windows-msvc "$@"

mkdir -p dist
cp target/x86_64-pc-windows-msvc/release/pulsyx.exe dist/pulsyx.exe
ls -lh dist/pulsyx.exe
