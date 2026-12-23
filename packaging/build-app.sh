#!/bin/zsh
# Builds "OSKL Code.app" and installs it to /Applications (or $1).
# Usage: packaging/build-app.sh [install-dir]
# PROFILE=local skips LTO and rebuilds only what changed: much faster, for installs while working.
# OSKL_UNIVERSAL=1 builds one binary for Apple Silicon and Intel, like the releases.
# OSKL_BINARY=path packages a binary that is already built (the release workflow does).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

APP_NAME="OSKL Code"
BIN_NAME="oskl-code"
DEST="${1:-/Applications}"
BUILD="target/app"
APP="$BUILD/$APP_NAME.app"
PROFILE="${PROFILE:-release}"
VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)"/\1/')

if [[ -n "${OSKL_BINARY:-}" ]]; then
  echo "→ using $OSKL_BINARY"
  BIN_PATH="$OSKL_BINARY"
elif [[ -n "${OSKL_UNIVERSAL:-}" ]]; then
  echo "→ building release binary (Apple Silicon + Intel)"
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  mkdir -p target/universal
  lipo -create -output target/universal/oskl \
    target/aarch64-apple-darwin/release/oskl target/x86_64-apple-darwin/release/oskl
  BIN_PATH="target/universal/oskl"
else
  echo "→ building ($PROFILE profile)"
  cargo build --profile "$PROFILE" --bin oskl
  BIN_PATH="target/$PROFILE/oskl"
fi

echo "→ assembling $APP_NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN_PATH" "$APP/Contents/MacOS/$BIN_NAME"
# Drawn once by packaging/render-icon.sh, after a change to the logo.
cp packaging/AppIcon.icns "$APP/Contents/Resources/"
# The terminal's icon font is in the binary; its license goes with it.
cp assets/fonts/SymbolsNerdFont-LICENSE.txt "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>dev.oskl.code</string>
  <key>CFBundleExecutable</key><string>$BIN_NAME</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.folder</string><string>public.directory</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Source file</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.source-code</string><string>public.plain-text</string><string>public.json</string><string>public.data</string></array>
    </dict>
  </array>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

echo "→ signing (ad-hoc, for this Mac)"
codesign --force --deep --sign - "$APP"

echo "→ installing to $DEST"
mkdir -p "$DEST"
rm -rf "$DEST/$APP_NAME.app"
cp -R "$APP" "$DEST/"
touch "$DEST/$APP_NAME.app"
echo "✓ installed: $DEST/$APP_NAME.app"
