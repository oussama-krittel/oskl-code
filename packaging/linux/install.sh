#!/bin/sh
# Puts OSKL Code in ~/.local for you alone (no administrator needed): the app, its entry in the
# desktop's menu, and the `oskl` command. `./install.sh --remove` takes them away again; your
# settings in ~/.config/oskl stay.
set -eu
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
APP="$DATA/oskl-code"
BIN="$HOME/.local/bin"
MENU="$DATA/applications/dev.oskl.code.desktop"
ICON="$DATA/icons/hicolor/512x512/apps/dev.oskl.code.png"
if [ "${1:-}" = "--remove" ]; then
  rm -rf "$APP"
  rm -f "$MENU" "$ICON" "$BIN/oskl"
  echo "OSKL Code is removed."
  exit 0
fi
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$DATA/applications" "$(dirname "$ICON")" "$BIN"
if [ "$HERE" != "$APP" ]; then
  rm -rf "$APP"
  cp -a "$HERE" "$APP"
fi
sed "s|^Exec=oskl-code|Exec=\"$APP/bin/oskl-code\"|" "$APP/share/applications/dev.oskl.code.desktop" > "$MENU"
cp "$APP/share/icons/hicolor/512x512/apps/dev.oskl.code.png" "$ICON"
ln -sf "$APP/bin/oskl-code" "$BIN/oskl"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$DATA/applications" || true
echo "OSKL Code is installed: open it from your desktop's menu, or run: oskl <folder>"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "(Add $BIN to your PATH for the oskl command.)" ;; esac
