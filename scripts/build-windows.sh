#!/usr/bin/env bash
# Cross-compile the Windows release with MinGW inside an Ubuntu 22.04 container, like the Linux
# AppImage. Building there keeps your home folder and user name out of the exe (a host build embeds
# them in paths that path remapping can't fully reach). Needs podman.
#   output: dist/windows/johns-weapon-stash.exe + WebView2Loader.dll + JohnsWeaponStash.asi
set -euo pipefail
APP="$(cd "$(dirname "$0")/.." && pwd)"
# The game plugin (JohnsWeaponStash.asi) ships next to the exe: build it first.
if command -v x86_64-w64-mingw32-gcc >/dev/null; then "$APP/plugin/build.sh" >/dev/null; fi
[ -f "$APP/plugin/build/JohnsWeaponStash.asi" ] || { echo "Build the game plugin first: plugin/build.sh (needs MinGW-w64)" >&2; exit 1; }
mkdir -p "$APP/dist/windows"
podman run --rm \
  -v "$APP":/src \
  -v jws-cargo-home:/root/.cargo \
  -v jws-rustup:/root/.rustup \
  -v jws-build:/build \
  -e CARGO_TARGET_DIR=/build/target \
  -w /src \
  docker.io/library/ubuntu:22.04 bash -euc '
    export DEBIAN_FRONTEND=noninteractive PATH=/root/.cargo/bin:$PATH
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends build-essential curl ca-certificates pkg-config \
      gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix \
      binutils-mingw-w64-x86-64 >/dev/null
    # MinGW with the posix thread model: with win32 threads, the libgcc of GCC 10 can not link the
    # C++ of UnRAR (it misses __mingwthr_key_dtor). winpthreads is linked in statically (see below).
    export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix \
      CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix
    [ -x /root/.cargo/bin/rustup ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    rustup default stable >/dev/null
    rustup target add x86_64-pc-windows-gnu >/dev/null
    cargo build --release --target x86_64-pc-windows-gnu -p jws-app
    out=/build/target/x86_64-pc-windows-gnu/release
    x86_64-w64-mingw32-strip --strip-all "$out/johns-weapon-stash.exe"
    # players have Windows and WebView2Loader.dll, not the MinGW runtime DLLs
    if x86_64-w64-mingw32-objdump -p "$out/johns-weapon-stash.exe" | grep -iE "DLL Name: (libstdc|libgcc|libwinpthread)"; then
      echo "error: the exe needs a MinGW runtime DLL" >&2; exit 1
    fi
    cp "$out/johns-weapon-stash.exe" "$out/WebView2Loader.dll" /src/dist/windows/
  '
# the game plugin ships next to the exe (the exe reads it from there, see keyread.rs)
cp "$APP/plugin/build/JohnsWeaponStash.asi" "$APP/dist/windows/"
for f in johns-weapon-stash.exe JohnsWeaponStash.asi; do
  BIN="$APP/dist/windows/$f"
  hits=$( { strings -n 6 "$BIN"; strings -el -n 6 "$BIN"; } | grep -ci -e "$HOME" -e "${USER:-$(id -un)}" || true)
  if [ "$hits" != "0" ]; then echo "error: $f mentions $USER $hits times" >&2; exit 1; fi
done
# what antivirus scanners count against a program: another program inside it, and asking for privileges
if x86_64-w64-mingw32-objdump -p "$APP/dist/windows/johns-weapon-stash.exe" | grep -E "AdjustTokenPrivileges|LookupPrivilegeValue|ExitWindowsEx|SetSuspendState|SetFileSecurity"; then
  echo "error: the exe imports privilege functions again (see vendor/unrar_sys/build.rs)" >&2; exit 1
fi
if [ "$(grep -c "This program cannot be run in DOS mode" "$APP/dist/windows/johns-weapon-stash.exe")" != "1" ]; then
  echo "error: the exe holds another program" >&2; exit 1
fi
echo "built: dist/windows/johns-weapon-stash.exe and JohnsWeaponStash.asi (no user name inside)"
