#!/bin/sh
# Builds the Linux download, on Linux: OSKL-Code-Linux-<arch>.tar.gz in $1 (default: target/linux).
# OSKL_BINARY=path packages a binary that is already built.
set -eu
cd "$(dirname "$0")/../.."
case "$(uname -m)" in aarch64 | arm64) ARCH=arm64 ;; *) ARCH=x64 ;; esac
OUT="${1:-target/linux}"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
if [ -z "${OSKL_BINARY:-}" ]; then
  cargo build --release --locked --bin oskl
  OSKL_BINARY="${CARGO_TARGET_DIR:-target}/release/oskl"
fi
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
APP="$WORK/oskl-code"
mkdir -p "$APP/bin" "$APP/share/applications" "$APP/share/icons/hicolor/512x512/apps" "$APP/share/licenses"
install -m 755 "$OSKL_BINARY" "$APP/bin/oskl-code"
strip "$APP/bin/oskl-code"
install -m 755 packaging/linux/install.sh "$APP/install.sh"
cp packaging/linux/dev.oskl.code.desktop "$APP/share/applications/"
cp packaging/linux/icon.png "$APP/share/icons/hicolor/512x512/apps/dev.oskl.code.png"
cp LICENSE "$APP/share/licenses/OSKL-Code.txt"
cp assets/fonts/SymbolsNerdFont-LICENSE.txt assets/fonts/linux/DejaVu-LICENSE.txt packaging/linux/OpenSSL-LICENSE.txt "$APP/share/licenses/"
echo "$VERSION" > "$APP/VERSION"
mkdir -p "$OUT"
tar -C "$WORK" --owner=0 --group=0 -czf "$OUT/OSKL-Code-Linux-$ARCH.tar.gz" oskl-code
ls -l "$OUT/OSKL-Code-Linux-$ARCH.tar.gz"
