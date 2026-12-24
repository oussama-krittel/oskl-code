# What OSKL Code is built and tested in on Linux, for `./dev everywhere` (packaging/everywhere.sh).
FROM rust:1-trixie
RUN apt-get update && apt-get install -y --no-install-recommends clang mold cmake pkg-config git libssl-dev libdbus-1-dev \
 libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev libfreetype-dev libvulkan-dev \
 mesa-vulkan-drivers xvfb xauth xdotool imagemagick x11-apps openbox dbus dbus-x11 gnome-keyring libsecret-tools xdg-utils libglib2.0-bin \
 fonts-dejavu fonts-liberation fonts-noto-color-emoji zsh unzip openssh-client procps xclip wl-clipboard && rm -rf /var/lib/apt/lists/*
# The version in rust-toolchain.toml.
ARG RUST
RUN rustup toolchain install "$RUST" --profile minimal && rustup default "$RUST"
RUN useradd -m dev && mkdir -p /build /src && chown dev /build /src && chmod -R a+w /usr/local/cargo /usr/local/rustup
USER dev
WORKDIR /src
