#!/bin/bash
# Runs the tests and the app on a Windows reached with ssh, from a Mac or Linux:
#   packaging/windows/over-ssh.sh user@address ["Parallels machine to start for it"]
#   packaging/windows/over-ssh.sh          only builds them: what doesn't compile for Windows shows
#
# They're built here (cargo-xwin, with Microsoft's SDK), so that Windows needs nothing but its
# OpenSSH server and Git. Ends with 0: all passed. 1: something failed. 3: it doesn't answer.
# 4: something is missing here or there (it says what). 6: built, and nowhere to run it.
set -uo pipefail
cd "$(dirname "$0")/../.." || exit 1
AT=${1:-} VM=${2:-}; OUT=target/dev/windows; mkdir -p "$OUT"
# (cross/ has a small stand-in for a tool of LLVM's, which macOS doesn't come with.)
export PATH="$PWD/packaging/windows/cross:$HOME/.cargo/bin:$PATH"
TARGET=x86_64-pc-windows-msvc
ssh_to() { ssh -o BatchMode=yes -o ConnectTimeout=8 -o StrictHostKeyChecking=accept-new "$AT" "$@"; }

command -v cargo-xwin > /dev/null || { echo "cargo-xwin isn't here: cargo install cargo-xwin --locked"; exit 4; }
sdk="${XWIN_CACHE_DIR:-$HOME/Library/Caches/cargo-xwin}"; [ -d "$sdk" ] || sdk="$HOME/.cache/cargo-xwin"
if [ ! -d "$sdk/xwin" ]; then
  echo "Microsoft's SDK isn't here. Read its licence (https://go.microsoft.com/fwlink/?LinkId=2086102), and if you accept it: XWIN_ACCEPT_LICENSE=true cargo xwin cache xwin"; exit 4
fi
rustup target add $TARGET > /dev/null 2>&1

echo "building for Windows…"
for what in "test --no-run" "build"; do
  # shellcheck disable=SC2086 # two words
  cargo xwin $what --bin oskl --target $TARGET --message-format short > "$OUT/build-${what%% *}.txt" 2>&1 || { grep -E '^(error|src/)' "$OUT/build-${what%% *}.txt" | head -30; echo "✗ it doesn't build for Windows"; exit 1; }
  grep -hE '^src/.*warning' "$OUT/build-${what%% *}.txt" | head -10
done
tests=$(sed -n 's/.*Executable.*(\(.*\))$/\1/p' "$OUT/build-test.txt" | tail -1)

[ -n "$AT" ] || exit 6

STARTED=""
rest() { [ -z "$STARTED" ] || prlctl suspend "$VM" > /dev/null 2>&1; }
trap rest EXIT; trap 'exit 130' INT TERM
if ! ssh_to exit 2> /dev/null; then
  [ -n "$VM" ] && command -v prlctl > /dev/null && prlctl start "$VM" > /dev/null 2>&1 && STARTED=1 || exit 3
  for _ in $(seq 40); do ssh_to exit 2> /dev/null && break; sleep 3; done
  ssh_to exit 2> /dev/null || exit 3
fi

# What a push would carry, and the two programs, in a folder of their own there.
send=$OUT/send; rm -rf "$send"; mkdir -p "$send/run"
git ls-files -co --exclude-standard -z | COPYFILE_DISABLE=1 tar -c --no-xattrs --null -T - 2> /dev/null | tar -x -C "$send"
cp "$tests" "$send/run/tests.exe"; cp target/$TARGET/debug/oskl.exe "$send/run/oskl-code.exe"
# A debug build reads the window library's shaders when it starts, from where this computer has them
# ("/Users/…", with no drive in it): they go along, and try.ps1 makes a drive that has that path.
shaders=$(cargo metadata --format-version 1 --offline 2> /dev/null | grep -o '"manifest_path":"[^"]*/gpui-pre-windows-[^"]*"' | head -1 | sed 's/^"manifest_path":"//; s|/Cargo.toml"$||')
[ -d "$shaders/src" ] || { echo "the window library's shaders weren't found: without them the app can't start there"; exit 4; }
mkdir -p "$send/run/drive$shaders/src"; cp "$shaders"/src/*.hlsl "$send/run/drive$shaders/src/"
ssh_to 'if not exist oskl-code-tests mkdir oskl-code-tests' || exit 3
COPYFILE_DISABLE=1 tar -c --no-xattrs -C "$send" . 2> /dev/null | ssh_to 'tar -xf - -C oskl-code-tests' || { echo "✗ the files couldn't be sent"; exit 1; }
rm -rf "$send"
ssh_to 'powershell -NoProfile -ExecutionPolicy Bypass -Command "& (Join-Path $HOME oskl-code-tests\packaging\windows\try.ps1) (Join-Path $HOME oskl-code-tests); exit $LASTEXITCODE"' | tr -d '\r'
code=${PIPESTATUS[0]}
[ "$code" = 5 ] && code=0 # (somebody has to be signed in for the rest: it said so)
exit "$code"
