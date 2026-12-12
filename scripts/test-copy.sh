#!/usr/bin/env bash
# Make a throwaway copy of the game folder for testing installs: a fake RDR2.exe and vfs.asi, a copy
# of lml/mods.xml, and links to the real mod folders (the app only reads those). Installing into the
# copy writes only inside it. Also makes Tommygun.zip, shaped like the Nexus download.
#   usage: test-copy.sh <out dir>        prints the fake game folder
set -euo pipefail
REAL="${JWS_GAME_DIR:-$HOME/.local/share/Steam/steamapps/common/Red Dead Redemption 2}"
OUT="$1"
G="$OUT/steamapps/common/Red Dead Redemption 2"
rm -rf "$OUT/steamapps" "$OUT/Tommygun.zip"
mkdir -p "$G/lml"
touch "$G/RDR2.exe" "$G/vfs.asi"
cp "$REAL/lml/mods.xml" "$G/lml/mods.xml"
for d in "$REAL"/lml/*/; do
  d="${d%/}"; n="$(basename -- "$d")"
  case "$n" in JohnsWeaponStash*) continue ;; esac   # never link our own output
  ln -s -- "$d" "$G/lml/$n"
done
[ -d "$REAL/lml-disabled" ] && ln -s -- "$REAL/lml-disabled" "$G/lml-disabled"
python3 -I - "$REAL/lml/Tommygun" "$OUT/Tommygun.zip" <<'PY'
import os, sys, zipfile
src, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for root, _, files in os.walk(src):
        for f in sorted(files):
            p = os.path.join(root, f)
            z.write(p, os.path.join("Tommygun", os.path.relpath(p, src)))
PY
echo "$G"
