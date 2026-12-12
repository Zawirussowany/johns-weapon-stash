#!/usr/bin/env bash
# Install John's Weapon Stash for this user on Linux, so it shows up in the app grid:
# the app in ~/.local/bin, its icon, and a launcher entry. Run it again after changes to update.
#   usage: install-linux.sh            build and install
#          install-linux.sh --remove   take it out again (your stash and the game stay as they are)
set -euo pipefail
ID=io.github.johnsweaponstash
APP="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HOME/.local/bin/johns-weapon-stash"
DESKTOP="$HOME/.local/share/applications/$ID.desktop"
ICONS="$HOME/.local/share/icons/hicolor"

if [ "${1:-}" = "--remove" ]; then
  rm -f "$BIN" "$DESKTOP" "$ICONS"/{32x32,128x128,256x256}/apps/$ID.png
  update-desktop-database -q "$HOME/.local/share/applications" 2>/dev/null || true
  echo "Removed the app. Your stash is still in ~/.local/share/$ID."
  exit 0
fi

cargo build --release -p jws-app --manifest-path "$APP/Cargo.toml"
install -Dm755 "$APP/target/release/johns-weapon-stash" "$BIN"
install -Dm644 "$APP/crates/jws-app/icons/32x32.png" "$ICONS/32x32/apps/$ID.png"
install -Dm644 "$APP/crates/jws-app/icons/128x128.png" "$ICONS/128x128/apps/$ID.png"
install -Dm644 "$APP/crates/jws-app/icons/128x128@2x.png" "$ICONS/256x256/apps/$ID.png"
mkdir -p "$(dirname "$DESKTOP")"
cat > "$DESKTOP" <<ENTRY
[Desktop Entry]
Type=Application
Name=John's Weapon Stash
GenericName=Add-on weapons for RDR2
Comment=Add new guns to Red Dead Redemption 2 without replacing any
Exec=$BIN
Icon=$ID
Terminal=false
Categories=Game;
Keywords=RDR2;Red Dead;mods;weapons;guns;LML;
StartupWMClass=johns-weapon-stash
StartupNotify=true
ENTRY
update-desktop-database -q "$HOME/.local/share/applications" 2>/dev/null || true
gtk-update-icon-cache -q -t -f "$ICONS" 2>/dev/null || true
echo "Installed. Look for John's Weapon Stash in your apps."
