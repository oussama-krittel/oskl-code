#!/bin/bash
# The Mac's part of a release (GitHub builds the rest: .github/workflows/release.yml).
#
#   packaging/release.sh start             GitHub builds its part (a branch named release, nothing public), and
#                                          meanwhile the tests run on every system (./dev everywhere). If
#                                          nothing failed the commit goes to main; else GitHub is stopped
#   packaging/release.sh mac [folder]      builds both halves of the Mac app, joins them: the .dmg and the .zip
#   packaging/release.sh finish [notes.md] after that: builds the Mac files, waits for GitHub's, checks
#                                          them all, and puts them in the draft release. Nothing is public yet
#   packaging/release.sh publish           makes that draft the newest release, and checks its links
#
# Before: `version` in Cargo.toml, the docs built again, a commit titled "OSKL Code X.Y.Z" with what
# changed in its description.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); TAG="v$VERSION"
FILES="OSKL-Code-macOS.dmg OSKL-Code-macOS.zip OSKL-Code-Windows-x64.zip OSKL-Code-Linux-x64.tar.gz OSKL-Code-Linux-arm64.tar.gz"
WORK=target/release-$VERSION

mac() {
  local out; mkdir -p "${1:-$WORK}"; out=$(cd "${1:-$WORK}" && pwd)
  local app="target/mac/OSKL Code.app" bin=target/mac/oskl
  mkdir -p target/mac
  rustup target add aarch64-apple-darwin x86_64-apple-darwin > /dev/null 2>&1
  (
    # The oldest macOS it runs on (Info.plist says so too), and no folder of this computer in the app.
    export MACOSX_DEPLOYMENT_TARGET=13.0
    # (With \x1f between them: a folder may have a space in its name.)
    CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f' "--remap-path-prefix=$HOME/.cargo=/cargo" "--remap-path-prefix=$(rustc --print sysroot)=/rust" "--remap-path-prefix=$ROOT=/oskl")
    export CARGO_ENCODED_RUSTFLAGS=${CARGO_ENCODED_RUSTFLAGS%$'\x1f'}
    export CFLAGS="-ffile-prefix-map=$HOME=/home"; export CXXFLAGS=$CFLAGS OBJCFLAGS=$CFLAGS
    # Stripped below: Rust's own tool for it fails on some Macs.
    export CARGO_PROFILE_RELEASE_STRIP=none
    cargo build --release --locked --bin oskl --target aarch64-apple-darwin --target x86_64-apple-darwin
  )
  lipo -create -output "$bin" target/aarch64-apple-darwin/release/oskl target/x86_64-apple-darwin/release/oskl
  strip -x "$bin" 2> /dev/null
  if strings -a "$bin" | grep -qF "$HOME/"; then echo "✗ a folder of this computer is named in the app"; strings -a "$bin" | grep -F "$HOME/" | head -3; exit 1; fi
  OSKL_BINARY=$bin ./packaging/build-app.sh "$ROOT/target/mac" > /dev/null
  [[ "$(lipo -archs "$app/Contents/MacOS/oskl-code")" == *x86_64*arm64* ]]
  codesign --verify --deep --strict "$app"
  rm -rf target/mac/dmg; mkdir -p target/mac/dmg
  cp -R "$app" target/mac/dmg/; ln -s /Applications target/mac/dmg/Applications
  # The same names every time, so …/releases/latest/download/OSKL-Code-macOS.dmg is always the newest.
  hdiutil create -quiet -volname "OSKL Code" -srcfolder target/mac/dmg -ov -format UDZO "$out/OSKL-Code-macOS.dmg"
  rm -f "$out/OSKL-Code-macOS.zip"; ditto -c -k --norsrc --noextattr --keepParent "$app" "$out/OSKL-Code-macOS.zip"
  echo "✓ the Mac files are in $out"
}

# Every file, as people get it: complete, of this version, and the Mac app opens as both kinds.
check() {
  (cd "$WORK" && shasum -a 256 -c SHA256SUMS.txt)
  local un=$WORK/un kind; rm -rf "$un"; mkdir -p "$un"/{mac,win,x64,arm64}
  ditto -x -k "$WORK/OSKL-Code-macOS.zip" "$un/mac"; unzip -q "$WORK/OSKL-Code-Windows-x64.zip" -d "$un/win"
  for kind in x64 arm64; do tar -xzf "$WORK/OSKL-Code-Linux-$kind.tar.gz" -C "$un/$kind"; [ "$(cat "$un/$kind/oskl-code/VERSION")" = "$VERSION" ]; done
  [ "$(cat "$un/win/oskl-code/VERSION")" = "$VERSION" ]
  local app="$un/mac/OSKL Code.app"
  [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$app/Contents/Info.plist")" = "$VERSION" ]
  codesign --verify --deep --strict "$app"; hdiutil verify -quiet "$WORK/OSKL-Code-macOS.dmg"
  # With settings of its own: this person's aren't touched.
  local home; home=$(mktemp -d); mkdir -p "$home/.config/oskl"; echo "updates = off" > "$home/.config/oskl/settings"
  local both=""
  for kind in arm64 x86_64; do
    # (An Apple Silicon Mac runs the other half with Rosetta, which it may not have.)
    arch -$kind /usr/bin/true 2> /dev/null || { both="; NOT TRIED: its $kind half can't run on this Mac"; continue; }
    HOME=$home arch -$kind "$app/Contents/MacOS/oskl-code" "$home" > "$WORK/opened-$kind.txt" 2>&1 & local p=$!
    sleep 8; kill -0 $p 2> /dev/null || { echo "✗ the $kind app ended"; tail -5 "$WORK/opened-$kind.txt"; exit 1; }
    kill $p; wait $p 2> /dev/null || true
  done
  rm -rf "$un" "$home"
  echo "✓ every file is right, and the Mac app opens$both"
}

# The commit is the release's, and what's tested and built is what's in it.
ready() {
  [ "$(git log -1 --format=%s)" = "OSKL Code $VERSION" ] || { echo "✗ the last commit isn't titled OSKL Code $VERSION"; exit 1; }
  [ -z "$(git status --porcelain)" ] || { echo "✗ there are changes that aren't committed"; exit 1; }
}

# What GitHub builds for a release that isn't one yet: stopped.
stop() {
  local run
  for run in $(gh run list -w Release -b release -L 10 --json databaseId,status --jq '.[]|select(.status!="completed")|.databaseId'); do gh run cancel "$run" || true; done
}

start() {
  ready
  # (Again after something failed: the branch moves to the new commit, and that stops the old build.)
  git push --force origin HEAD:refs/heads/release
  ./dev everywhere || { stop; echo "✗ something failed: GitHub is stopped and main is as it was. Fix it, make the release's commit again, and start again"; exit 1; }
  ready
  git push origin HEAD:main
  echo "✓ the tests passed, and it's on main. Next: packaging/release.sh finish"
}

finish() {
  ready
  [ "$(gh release view "$TAG" --json isDraft --jq .isDraft 2> /dev/null || echo true)" = true ] || { echo "✗ $TAG is published already"; exit 1; }
  local sha run; sha=$(git rev-parse HEAD)
  run=$(gh run list -w Release -L 20 --json databaseId,headSha --jq ".[]|select(.headSha==\"$sha\")|.databaseId" | head -1)
  [ -n "$run" ] || { echo "✗ GitHub isn't building this commit: packaging/release.sh start"; exit 1; }
  mac "$WORK"
  echo "waiting for GitHub's part…"; gh run watch "$run" --exit-status --interval 20 > /dev/null || { gh run view "$run"; exit 1; }
  gh release download "$TAG" -D "$WORK" -p 'OSKL-Code-Windows-*' -p 'OSKL-Code-Linux-*' --clobber
  # shellcheck disable=SC2086 # the names are words
  (cd "$WORK" && shasum -a 256 $FILES > SHA256SUMS.txt)
  check
  { if [ -n "${1:-}" ]; then cat "$1"; else git log -1 --format=%b; fi; echo; sed "s/{VERSION}/$VERSION/g" packaging/release-notes.md; } > "$WORK/notes.md"
  (cd "$WORK" && gh release upload "$TAG" OSKL-Code-macOS.dmg OSKL-Code-macOS.zip SHA256SUMS.txt --clobber)
  # (Its tag goes on this commit, also when the draft was made for an earlier try.)
  gh release edit "$TAG" --target "$sha" --title "OSKL Code $VERSION" --notes-file "$WORK/notes.md" > /dev/null
  echo "✓ $TAG is a draft with every file: packaging/release.sh publish makes it public"
}

publish() {
  # It gets to main only when the tests passed.
  git fetch -q origin main; git merge-base --is-ancestor "$(gh release view "$TAG" --json targetCommitish --jq .targetCommitish)" origin/main || { echo "✗ its commit isn't on main: packaging/release.sh start"; exit 1; }
  [ "$(gh release view "$TAG" --json assets --jq '.assets|length')" = 6 ] || { echo "✗ the draft doesn't have its six files"; exit 1; }
  gh release edit "$TAG" --draft=false --latest > /dev/null
  local repo f; repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
  for f in $FILES SHA256SUMS.txt; do
    [ "$(curl -sIL --retry 5 --retry-all-errors -o /dev/null -w '%{http_code}' "https://github.com/$repo/releases/latest/download/$f")" = 200 ] || { echo "✗ $f can't be downloaded"; exit 1; }
  done
  cmp <(curl -sL "https://github.com/$repo/releases/latest/download/SHA256SUMS.txt") "$WORK/SHA256SUMS.txt"
  git push -q origin --delete release 2> /dev/null || true
  echo "✓ OSKL Code $VERSION is published, and every download works"
}

case "${1:-}" in
  start | stop | mac | check | publish) "$@" ;;
  finish) shift; finish "$@" ;;
  *) sed -n '2,15p' "$0" | cut -c3-; exit 2 ;;
esac
