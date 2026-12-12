#!/usr/bin/env bash
# Build the Linux AppImage inside Ubuntu 22.04 (glibc 2.35), so it runs on Ubuntu 22.04+, SteamOS,
# Fedora, Arch and the like. A build on a rolling distro would only run on equally new systems.
# Needs podman. Caches (cargo, rustup, build) live in podman volumes named jws-*.
#   output: dist/linux/JohnsWeaponStash-<version>-linux-x86_64.AppImage
set -euo pipefail
APP="$(cd "$(dirname "$0")/.." && pwd)"
# The game plugin (JohnsWeaponStash.asi) is compiled into the app: build it first.
if command -v x86_64-w64-mingw32-gcc >/dev/null; then "$APP/plugin/build.sh" >/dev/null; fi
[ -f "$APP/plugin/build/JohnsWeaponStash.asi" ] || { echo "Build the game plugin first: plugin/build.sh (needs MinGW-w64)" >&2; exit 1; }
VERSION="$(grep -m1 '^version' "$APP/Cargo.toml" | cut -d'"' -f2)"
mkdir -p "$APP/dist/linux"
podman run --rm \
  -v "$APP":/src \
  -v jws-cargo-home:/root/.cargo \
  -v jws-rustup:/root/.rustup \
  -v jws-build:/build \
  -e CARGO_TARGET_DIR=/build/target \
  -e APPIMAGE_EXTRACT_AND_RUN=1 \
  -e VERSION="$VERSION" \
  -w /src/crates/jws-app \
  docker.io/library/ubuntu:22.04 bash -euc '
    export DEBIAN_FRONTEND=noninteractive PATH=/root/.cargo/bin:$PATH
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends build-essential curl wget file ca-certificates pkg-config \
      libssl-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev patchelf xdg-utils >/dev/null
    [ -x /root/.cargo/bin/rustup ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    rustup default stable >/dev/null
    command -v cargo-tauri >/dev/null || cargo install tauri-cli --version "^2" --locked
    cargo tauri build --bundles appimage
    cp /build/target/release/bundle/appimage/*.AppImage "/src/dist/linux/JohnsWeaponStash-$VERSION-linux-x86_64.AppImage"
    echo "built: dist/linux/JohnsWeaponStash-$VERSION-linux-x86_64.AppImage"
  '
