#!/bin/zsh
# Draws packaging/AppIcon.icns and packaging/wordmark.png again from packaging/logo-art.svg.
# Run it after changing the logo, and commit both: building the app only copies them.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

OUT="target/icon"
ICONSET="$OUT/AppIcon.iconset"
rm -rf "$OUT"
mkdir -p "$ICONSET"
cargo run -q --profile "${PROFILE:-dev}" --example render_icon -- "$OUT"
for s in 16 32 128 256 512; do
  cp "$OUT/icon_$s.png" "$ICONSET/icon_${s}x${s}.png"
  cp "$OUT/icon_$((s * 2)).png" "$ICONSET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$ICONSET" -o packaging/AppIcon.icns
cp "$OUT/wordmark.png" packaging/wordmark.png
echo "✓ packaging/AppIcon.icns and packaging/wordmark.png"
