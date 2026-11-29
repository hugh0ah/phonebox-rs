#!/usr/bin/env bash
# Run on CachyOS/Arch from the phonebox-rs workspace root.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

echo "==> Installing runtime dependencies"
sudo pacman -S --needed android-tools libpulse playerctl xdotool ca-certificates

echo "==> Building release agent"
cd "$ROOT"
cargo build --release --locked

echo "==> Installing files"
sudo install -Dm755 target/release/phonebox-agent /usr/bin/phonebox-agent
sudo install -Dm644 packaging/cachyos/phonebox-agent.service \
  /usr/lib/systemd/user/phonebox-agent.service
sudo install -Dm644 packaging/cachyos/phonebox-agent.desktop \
  /usr/share/applications/phonebox-agent.desktop

echo "==> Enabling the user service"
systemctl --user daemon-reload
systemctl --user enable --now phonebox-agent

echo "==> Done"
echo "Settings: http://127.0.0.1:8765"
echo "Status:   systemctl --user status phonebox-agent"
