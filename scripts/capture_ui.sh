#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p screenshots
rm -f screenshots/pc_*.png screenshots/web_*.png

echo "==> Rendering PC GUI screenshots via egui_kittest (lavapipe)..."
export VK_ICD_FILENAMES="${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.x86_64.json}"
cargo test --test gui_visual -- --nocapture

echo "==> Building pulsyx binary for web UI screenshot capture..."
cargo build --bin pulsyx

PORT=18765
./target/debug/pulsyx --headless --test-tone --bind localhost --port "$PORT" --http-only --no-qr >/tmp/pulsyx-ui-server.log 2>&1 &
SERVER_PID=$!
trap 'kill "$SERVER_PID" 2>/dev/null || true' EXIT

for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:${PORT}/api/info" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done

echo "==> Capturing mobile & desktop web client screenshots via headless Chromium..."
chromium --headless --no-sandbox --disable-gpu --disable-dev-shm-usage \
  --hide-scrollbars --virtual-time-budget=2000 \
  --window-size=390,844 \
  --screenshot=screenshots/web_mobile.png \
  "http://127.0.0.1:${PORT}/"

chromium --headless --no-sandbox --disable-gpu --disable-dev-shm-usage \
  --hide-scrollbars --virtual-time-budget=2000 \
  --window-size=1280,800 \
  --screenshot=screenshots/web_desktop.png \
  "http://127.0.0.1:${PORT}/"

echo "==> Captured screenshots:"
ls -lh screenshots/
