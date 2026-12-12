#!/usr/bin/env bash
# Build the game plugin (JohnsWeaponStash.asi) with MinGW-w64. No CRT beyond msvcrt.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p build
x86_64-w64-mingw32-gcc -O2 -s -shared -static-libgcc -Wall -Wextra -o build/JohnsWeaponStash.asi jws_plugin.c -Wl,--subsystem,windows
ls -la build/JohnsWeaponStash.asi
