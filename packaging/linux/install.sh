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
# The one library it needs that a desktop may not have. Without it the app wouldn't open, or say why.
if ldd "$APP/bin/oskl-code" 2>/dev/null | grep -q "libxkbcommon.*not found"; then
  if command -v apt-get >/dev/null 2>&1; then GET="sudo apt install libxkbcommon-x11-0"
  elif command -v dnf >/dev/null 2>&1; then GET="sudo dnf install libxkbcommon-x11"
  elif command -v pacman >/dev/null 2>&1; then GET="sudo pacman -S libxkbcommon-x11"
  elif command -v zypper >/dev/null 2>&1; then GET="sudo zypper install libxkbcommon-x11-0"
  else GET="install libxkbcommon-x11 with your system's package manager"; fi
  echo
  echo "One system library is missing, and OSKL Code can't open without it. To add it:"
  echo "  $GET"
fi
