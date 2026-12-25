#!/bin/bash
# Before a release: runs the tests and the app, for real, on every system this machine can reach.
#
#   ./dev everywhere                     all of them
#   ./dev everywhere linux windows       only these (this, intel, linux, windows)
#
# One after the other: two virtual machines at once are too much for most computers. Nothing is
# pushed or published. It ends with what passed, what failed and what couldn't be tried, and why.
#
# Linux needs Docker (with Colima, a machine named oskl-linux is started for it, and stopped after).
# Windows is built here (packaging/windows/over-ssh.sh says what that needs) and run on a Windows
# reached with ssh: `git config oskl.windows user@address`, and if it's a Parallels machine that may
# be started for this, `git config oskl.windowsvm "Windows 11"`.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD; OUT=$ROOT/target/dev; mkdir -p "$OUT"
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
SYSTEM=$(uname -s)
PASSED=(); FAILED=(); NOT=()

note() { printf '\n\033[1m== %s\033[0m\n' "$1"; }
cant() { NOT+=("$1: $2"); echo "couldn't be tried: $2"; }
# ended <result> <system>: the result first, so that naming the system can't change it.
ended() { if [ "$1" = 0 ]; then PASSED+=("$2"); else FAILED+=("$2"); fi; }

# Runs a command for so many seconds at most (macOS has no `timeout`).
within() {
  local secs=$1; shift
  "$@" & local p=$!
  while kill -0 $p 2> /dev/null; do
    [ "$secs" -gt 0 ] || { kill $p 2> /dev/null; wait $p 2> /dev/null; return 124; }
    sleep 1; secs=$((secs - 1))
  done
  wait $p
}

# The Linux machine is put back to sleep however this ends, when it was started here.
STARTED=""
rest() { [ -z "$STARTED" ] || colima stop -p oskl-linux > /dev/null 2>&1; STARTED=""; }
trap rest EXIT; trap 'exit 130' INT TERM

start_colima() { colima start -p oskl-linux --cpu 6 --memory 7 --disk 40 --activate=false > "$OUT/colima.txt" 2>&1; }

# The files Git knows, and new ones it would: what a push would carry, and nothing private beside it.
sources() { git ls-files -co --exclude-standard -z | COPYFILE_DISABLE=1 tar -c --no-xattrs --null -T - 2>/dev/null; }

this() {
  note "This machine"
  ./dev --all --no-install; ended $? "this machine ($(uname -sm))"
}

# The Intel half of the Mac app, on an Apple Silicon Mac: Rosetta runs it.
intel() {
  [ "$SYSTEM" = Darwin ] && [ "$(uname -m)" = arm64 ] || return 0
  note "Mac with Intel (Rosetta)"
  arch -x86_64 /usr/bin/true 2>/dev/null || { cant "Mac with Intel" "Rosetta isn't installed (softwareupdate --install-rosetta)"; return; }
  rustup target list --installed 2>/dev/null | grep -q x86_64-apple-darwin || { cant "Mac with Intel" "Rust can't build for it yet (rustup target add x86_64-apple-darwin)"; return; }
  if ! cargo test --no-run --target x86_64-apple-darwin --message-format short > "$OUT/intel-build.txt" 2>&1; then
    grep -E '^(error|src/)' "$OUT/intel-build.txt" | head -30; ended 1 "Mac with Intel (Rosetta)"; return
  fi
  local bin; bin=$(sed -n 's/.*Executable.*(\(.*\))$/\1/p' "$OUT/intel-build.txt" | tail -1)
  "$bin" -q > "$OUT/intel-tests.txt" 2>&1; local ok=$?
  grep -E '^test result' "$OUT/intel-tests.txt"; [ $ok = 0 ] || sed -n '/^failures:/,$p' "$OUT/intel-tests.txt" | head -80
  ended $ok "Mac with Intel (Rosetta)"
}

linux() {
  [ "$SYSTEM" = Linux ] && return 0 # this machine is one
  note "Linux"
  command -v docker > /dev/null || { cant "Linux" "there's no docker command"; return; }
  local had_host=${DOCKER_HOST-unset}
  # Public images only: this person's saved sign-ins aren't asked for (macOS would ask them first).
  # (Without any sign-in at all Docker looks in the Keychain by itself: hence one for nowhere.)
  mkdir -p "$OUT/docker"; echo "{\"auths\": {\"none.invalid\": {}}, \"cliPluginsExtraDirs\": [\"$HOME/.docker/cli-plugins\"]}" > "$OUT/docker/config.json"
  export DOCKER_CONFIG=$OUT/docker
  # An engine with enough memory to build in; else Colima's own machine for it.
  # (With no engine it says 0, or nothing, as its versions go.)
  local memory; memory=$(docker info --format '{{.MemTotal}}' 2> /dev/null | head -1)
  if [ "${memory:-0}" -lt 5000000000 ]; then
    command -v colima > /dev/null || { cant "Linux" "Docker isn't running, or has less than 5 GB of memory"; return; }
    if ! colima status -p oskl-linux > /dev/null 2>&1; then
      echo "starting the Linux machine (Colima, oskl-linux)…"
      STARTED=1
      # (It takes some twenty seconds. Now and then its machine never finishes starting: again, then.)
      local up=""
      for _ in 1 2 3; do
        within 60 start_colima && { up=1; break; }
        colima stop -f -p oskl-linux > /dev/null 2>&1
      done
      [ -n "$up" ] || { STARTED=""; cant "Linux" "Colima didn't start (target/dev/colima.txt)"; return; }
    fi
    export DOCKER_HOST="unix://$HOME/.colima/oskl-linux/docker.sock"
  fi
  on_linux; ended $? "Linux ($(docker info --format '{{.Architecture}}' 2>/dev/null): the tests on Debian, the app also on Fedora)"
  unset DOCKER_CONFIG
  if [ "$had_host" = unset ]; then unset DOCKER_HOST; else export DOCKER_HOST=$had_host; fi
  rest
}

on_linux() {
  docker build -q -t oskl-linux --build-arg "RUST=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" packaging/linux > "$OUT/image.txt" 2>&1 || { tail -5 "$OUT/image.txt"; return 1; }
  local v=(-v oskl-src:/src -v oskl-build:/src/target -v oskl-cargo:/usr/local/cargo/registry)
  sources | docker run --rm -i -u root "${v[@]}" oskl-linux sh -c 'find /src -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} + ; tar -x -C /src 2>/dev/null; chown dev /src /src/target /usr/local/cargo/registry; find /src -mindepth 1 -maxdepth 1 ! -name target -exec chown -R dev {} +' || return 1
  rm -rf "$OUT/linux"; mkdir -p "$OUT/linux"
  # The same command as here, there; then the password store, and the download.
  # (Its files are copied out: the machine Docker is in may only read this computer's folders.)
  docker rm -f oskl-linux-tests > /dev/null 2>&1
  docker run --name oskl-linux-tests --init "${v[@]}" oskl-linux bash -c '
    git config --global user.name "Sam Lee"; git config --global user.email sam@example.com; git config --global init.defaultBranch main
    ./dev --all --no-install || exit 1
    bin=$(sed -n "s/.*Executable.*(\(.*\))$/\1/p" target/dev/tests-build.txt | tail -1)
    dbus-run-session -- bash -c "echo -n test | gnome-keyring-daemon --unlock --components=secrets > /dev/null 2>&1; sleep 1; OSKL_DB_LIVE=1 \"$bin\" -q keychain" | grep "test result" | grep -q " 0 failed" || { echo "the password store failed"; exit 1; }
    OSKL_BINARY=target/local/oskl ./packaging/linux/build.sh /tmp/out > /dev/null && cp "$bin" /tmp/out/tests'
  local ok=$?
  [ $ok = 0 ] && { docker cp -q oskl-linux-tests:/tmp/out/. "$OUT/linux"; ok=$?; }
  docker rm -f oskl-linux-tests > /dev/null 2>&1
  [ $ok = 0 ] || return 1
  # (Built on Debian here. On Ubuntu 22.04 and Arch, GitHub tries the very file of the release.)
  SYSTEMS="debian fedora" ./packaging/linux/try.sh "$OUT"/linux/*.tar.gz "$OUT/linux/tests" > "$OUT/linux-systems.txt" 2>&1; ok=$?
  grep -E ': (fine|FAILED)$' "$OUT/linux-systems.txt"; [ $ok = 0 ] || tail -30 "$OUT/linux-systems.txt"
  return $ok
}

windows() {
  case "$SYSTEM" in Darwin | Linux) ;; *) return 0 ;; esac # this machine is one
  note "Windows"
  local at vm; at=$(git config oskl.windows); vm=$(git config oskl.windowsvm)
  ./packaging/windows/over-ssh.sh "$at" "$vm"; local ok=$?
  case $ok in
    3) cant "Windows" "it builds, but $at doesn't answer" ;;
    4) cant "Windows" "something is missing (above)" ;;
    6) cant "Windows" "it builds, but there's no Windows to run it on (git config oskl.windows user@address)" ;;
    *) ended $ok "Windows ($at)" ;;
  esac
}

[ $# -gt 0 ] || set -- this intel linux windows
for system in "$@"; do
  case $system in this | intel | linux | windows) "$system" ;; *) echo "not one of: this, intel, linux, windows: $system"; exit 2 ;; esac
done

note "Before a release"
for x in ${PASSED[@]+"${PASSED[@]}"}; do echo "  ✓ $x"; done
for x in ${FAILED[@]+"${FAILED[@]}"}; do echo "  ✗ $x"; done
for x in ${NOT[@]+"${NOT[@]}"}; do echo "  – not tried: $x"; done
[ ${#FAILED[@]} = 0 ]
