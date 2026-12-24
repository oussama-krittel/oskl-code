#!/bin/bash
# Installs the Linux download on clean systems (in Docker) and starts it there, to notice a library
# that only the machine it's built on has: try.sh <OSKL-Code-Linux-*.tar.gz> [the tests' program]
# With the tests' program it also checks that each system's certificates are found. SYSTEMS="debian
# fedora" tries only those: a download built on a system runs there and on newer ones, so one built
# anywhere but on Ubuntu 22.04 doesn't start on Ubuntu 22.04.
set -eu
FILE=$(realpath "$1"); TESTS=$(realpath "${2:-/dev/null}")
APT="apt-get update -q && apt-get install -yq --no-install-recommends curl ca-certificates xvfb xauth dbus mesa-vulkan-drivers libfontconfig1 libfreetype6"
# (Beside the download: where Docker is in a machine of its own, it may not see this one's /tmp.)
IN=$(mktemp "$(dirname "$FILE")/in.XXXXXX"); trap 'rm -f "$IN"' EXIT
SAID=$(mktemp -d); trap 'rm -rf "$IN" "$SAID"' EXIT
cat > "$IN" <<'S'
(eval "$GET") > /tmp/get 2>&1 || (sleep 20; eval "$GET") > /tmp/get 2>&1 || { tail -20 /tmp/get; exit 1; }
cd /tmp && tar -xzf /file.tar.gz && ./oskl-code/install.sh > said; cat said
app=$HOME/.local/share/oskl-code/bin/oskl-code
if ldd "$app" | grep "not found"; then
  add=$(sed -n 's/^  sudo //p' said) # what the installer says to run
  (yes | $add) > /tmp/get 2>&1 || { tail -20 /tmp/get; exit 1; }
fi
if ldd "$app" | grep "not found"; then exit 1; fi
if [ -s /tests ]; then OSKL_NET=1 /tests -q github_answers_over_https || exit 1; fi
export ZED_ALLOW_EMULATED_GPU=1
code=0; timeout 15 xvfb-run -a dbus-run-session -- "$HOME/.local/bin/oskl" /tmp > out 2>&1 || code=$?
[ $code = 124 ] || { cat out; echo "it ended: $code"; exit 1; } # still running when its time was up
S
# All at the same time: they mostly wait for their packages.
try() {
  local name=${1%%:*}
  [[ " ${SYSTEMS:-$name} " == *" $name "* ]] || return 0
  if docker run --rm -e "GET=$2" -v "$FILE:/file.tar.gz:ro" -v "$TESTS:/tests:ro" -v "$IN:/in.sh:ro" "$1" bash /in.sh > "$SAID/$name" 2>&1; then
    echo "$1: fine" >> "$SAID/$name"
  else
    echo "$1: FAILED" >> "$SAID/$name"; touch "$SAID/bad"
  fi
}
try ubuntu:22.04 "$APT" &
try debian:stable "$APT" &
try fedora:latest "dnf install -yq tar gzip which xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon mesa-vulkan-drivers vulkan-loader fontconfig freetype" &
try archlinux:latest "pacman -Syu --noconfirm --needed which xorg-server-xvfb xorg-xauth dbus vulkan-swrast vulkan-icd-loader fontconfig freetype2" &
wait
for f in "$SAID"/*; do [ "${f##*/}" = bad ] || { echo "=== ${f##*/}"; cat "$f"; }; done
[ ! -e "$SAID/bad" ]
