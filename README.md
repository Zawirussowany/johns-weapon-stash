# John's Weapon Stash

By kserezz. Players: get it from Nexus Mods, https://www.nexusmods.com/reddeadredemption2/mods/12007.

Turns Red Dead Redemption 2 weapon *replacement* mods into *add-on* guns that sit next to the
originals. Everything is installed as one Lenny's Mod Loader mod, `lml/JohnsWeaponStash`, loaded last.

## Crates

- `crates/jws-core`: the engine.
  - The LML resolver reads `mods.xml` and each `install.xml` to find the active file per game path, matching names without regard to case, like Wine.
  - `rdr2/` reads the game's own RPF8 archives (with keys `keyread.rs` gets from the running game through the plugin), converts their binary `.ymt`/`.meta` files to XML, and decodes `.ytd` textures for the app's pictures. `vanilla.rs` keeps the copies it extracts.
  - Mod reading and detection work out the base gun from the mod's main model and the catalogue. `.zip`, `.7z` and `.rar` open.
  - The add-on recipe is ported from the proof of concept whose build was verified in game (not in this repository). It also adds the gunsmith pages (`merge_shops`), the gun's own wheel icon dictionary, and TUNE IT (`Tune`).
  - `ai/` is the optional AI helper: `ollama.rs` (local) and `claude.rs` (the Messages API over HTTPS with the player's own key; there's no Rust SDK).
    `mod.rs` checks every answer against what the model was shown, because small local models (3B) copy names,
    make up readme notes and shorten folder names: names must use words from the mod, a note is shown only as the
    readme's own words, and a version folder can be named by its own part of the path. serde_json's `preserve_order`
    is on so the answer schema keeps its field order, which is the order a model writes the fields in.
    `fix.rs` is the AI fix: when detection fails, the model proposes a plan (the base gun, renames to that gun's
    file names, files to leave out, a version folder), which is checked against the mod and the game's guns, applied
    to a copy and detected again, up to three rounds. It only renames and removes files, never writes into one.
    `proof.rs` checks the author's permission first (a picture or a pasted message, with the model's verdict
    double-checked in code: a pasted message must be signed by the mod's author and not name another mod), and keeps
    accepted proofs in the stash's `proofs/`. `Permission` can only come from there or from `debug.rs`.
  - The stash keeps your guns, and the installer writes the mod folder and registers it in `mods.xml`.
- `vendor/unrar_sys`: unrar_sys 0.5.8, patched in through `[patch.crates-io]`, with a build script
  that looks at the target instead of the build machine, so the Windows release can be built on
  Linux (the top of its `build.rs` says what changed). For Windows it also compiles `extinfo.cpp`
  with `jws-stubs/` standing in for UnRAR's ACL and link restoring, and `system.cpp` without
  `Shutdown()`: code the app never runs, which asks Windows for privileges and to shut down, and
  which antivirus scanners count against the app (MinGW's linker keeps it even unused). UnRAR's own
  sources in it are unchanged.
- `plugin/`: `JohnsWeaponStash.asi`, the key reader. Build it first: `plugin/build.sh` (MinGW-w64); the release scripts do.
  Without it the app still builds, but can't read the game's keys until you build the plugin and then the app again.
  On Linux it's compiled into the app (`include_bytes!`). On Windows it ships as a file next to the exe, which
  reads it from there: an exe with another program inside looks like a dropper to scanners.
- `crates/jws-cli`: `jws`, the same engine from the command line.
- `crates/jws-app`: the desktop app (Tauri 2). Its screens are in `ui/` (HTML, CSS and JS, no build step).

## The debug switch

Developer builds can skip the AI fix's proof check, for testing. The switch needs a password, and only its
salted PBKDF2-SHA256 hash is kept, in `private/debug-password.txt` (git-ignored):

    python3 scripts/set-debug-password.py     # asks for the password twice and writes the hash

`crates/jws-core/build.rs` embeds the hash (masked) when that file exists; a build without it has no switch at
all, so release builds made by anyone else have none. From the command line: `jws ai-fix ... --skip-proof`, with
the password from `JWS_DEBUG_PASSWORD` or a prompt.

## Run

    cargo run -p jws-app                                   # debug build
    cargo build --release -p jws-app && target/release/johns-weapon-stash

On Linux, `scripts/install-linux.sh` builds the release app and installs it for your user (into `~/.local/bin`, plus the icon and a launcher entry), so it shows up in the app grid. `--remove` takes it out again. The GTK app ID is `io.github.johnsweaponstash`, so only one copy of the app runs at a time.

## Test

    cargo test --workspace

The golden tests in `jws-core/tests/golden.rs` need the local game and the proof of concept's verified output
(`JWS_GOLDEN_DIR`, not published). They skip when either is missing.
- One rebuilds the game-tested Tommy gun and must match it byte for byte.
- One checks that the resolver finds the same files the POC used.
- One goes from a dropped .zip all the way to the same build.

The engine from the command line, for example:

    target/debug/jws ai mod.zip --local qwen3:4b        # ask the AI helper (or --online, with the key saved by the app)
    target/debug/jws ai mod.zip --local qwen3:4b -v     # ... and print the question sent and the raw answer
    target/debug/jws ai-fix broken.zip --out /tmp/fixed --permission --proof-text "<the author's message>" --local qwen3:4b
                                                        # let the AI fix a mod detection fails on, into a copy
    target/debug/jws tune <token> --fire-rate 1.5       # TUNE IT; no options = back to as made

To test installs without touching the game:

    G=$(scripts/test-copy.sh /tmp/jws-e2e)                 # fake RDR2.exe + links to the real mods
    target/debug/jws --game "$G" --stash /tmp/jws-e2e/stash add /tmp/jws-e2e/Tommygun.zip --label "Tommy Gun"
    target/debug/jws --game "$G" --stash /tmp/jws-e2e/stash install

UI tests on Linux. Synthetic input doesn't reach WebKitGTK under GNOME on Wayland, so debug builds run
any JavaScript written to the file named in `JWS_DEV_BRIDGE`:

    GDK_BACKEND=x11 XDG_DATA_HOME=/tmp/jws-ui JWS_DEV_BRIDGE=/tmp/jws-ui/bridge.js target/debug/johns-weapon-stash
    echo "document.querySelector('[data-view=settings]').click()" > /tmp/jws-ui/bridge.js

## Merged files and other mods

New guns go into the active copy of each shared file: another mod's (Catalogue Improvements and Red Dead Online
Improvements replace weapons.ymt, catalog_sp.ymt and the update guns' own weapon files) or the game's own. A gun based
on an update gun (Navy, M1899, Evans, LeMat, Elephant) goes into that gun's own weapon file
(`update:/x64/pack_patch/<pack>/data/ai/<weapon>.ymt`, written as `merged/<pack>/<weapon>.ymt`), and its parts come
from the packs' `weaponcomponents.meta` files (`vanilla::PACK_COMPONENTS`). Binary (PSO) files from other mods are
converted to XML with names from the other files. Every insertion is wrapped in `WEAPON STASH MOD` comments, and
`merge-help/<file>.txt` lists each one with where it goes (`xml::places`).

The new gun keeps the base gun's `UnlockWeaponHash`, and its gunsmith stock keeps the base gun's unlock requirement:
pointed at itself (0.2), the gun stayed locked in the catalogue (UNLOCK_IS_UNLOCKED is 0 for a new weapon).

## Limits in 0.3

- Needs the player to start the game once so the plugin can read the archive keys.
- Mods that add a gun with a script (.asi/.dll) can't be converted; they get a message saying so.
- A mod with no main `.ydr` (only the body's textures and parts, like the Colt Python) keeps the game's body model,
  with its original textures: a vanilla drawable can't be copied out of the archives as a loose file yet.
- Guns from Red Dead Online need a catalogue mod that brings them to single player; the build says which.
- TUNE IT's borrowed animations can hide parts of a model, so it's opt-in and FAITHFUL is the default.
- The new gun keeps the base gun's `CoverReloadVariationTypeHash` (`UNK_MEMBER_0x239BF1C9`): emptying it
  lost both the icon and the model in game test 7b.
- Most of the app's memory is the web view (WebKitGTK on Linux, WebView2 on Windows).

Fonts: EB Garamond, Oswald and Playfair Display SC, under the SIL Open Font License 1.1 (licences in
`crates/jws-app/ui/fonts`). The titles are artwork drawn with Chinese Rocks by `scripts/make-headings.py`
(one merged outline per title): Typodermic's licence doesn't allow shipping the font itself.

## Release (Nexus Mods)

    scripts/build-windows.sh              # MinGW cross-build from Linux; builds the plugin first; source paths are scrubbed
    scripts/build-linux-appimage.sh       # AppImage built in Ubuntu 22.04 (podman), so it runs on older distros
    python3 scripts/package-release.py    # dist/JohnsWeaponStash-<version>-{windows-x64,linux-x86_64}.zip
    um publish check dist/stage/windows/JohnsWeaponStash --game "<game folder>"
    python3 -I scripts/publish-nexus.py --check   # read-only; without --check it uploads the zips, changelog and page text

The text players read lives in `release/README.txt` (shipped in both zips) and `release/NEXUS-PAGE.txt`
(the mod page, in Nexus BBCode); `release/CHANGELOG.txt` holds each version's changelog for the page. Library licences are collected per platform by
`scripts/third-party-notices.py`; the MIT licences of librdr3 and rage-parser-dumps
(`crates/jws-core/src/rdr2/LICENSE.*`) go into `LICENSES/` too.

## Credits

Made by kserezz ([@Zawirussowany](https://github.com/Zawirussowany)). The code was written with Claude Code, by
Anthropic's Claude Opus 5.5 ([@claude](https://github.com/claude)).

## License

The code is under the MIT license (`LICENSE`), by kserezz. These parts have their own terms:

- `vendor/unrar_sys`: UnRAR by Alexander Roshal, under the UnRAR licence (`vendor/unrar_sys/vendor/unrar/license.txt`).
- `crates/jws-core/src/rdr2/`: follows librdr3 by Dylan Ascencio and rage-parser-dumps by alexguirre, both MIT
  (`LICENSE.librdr3`, `LICENSE.rage-parser-dumps` there).
- `crates/jws-app/ui/fonts`: EB Garamond, Oswald and Playfair Display SC, under the SIL Open Font License 1.1.
- `crates/jws-app/icons`: the app icon, Red Dead Redemption promotional art by Roxie Vizcarra (Rockstar Games).
- `crates/jws-app/ui/headings.js`: title artwork drawn with Chinese Rocks by Typodermic Fonts (the font isn't included).

Red Dead Redemption 2 is Rockstar Games' game. This project isn't made or endorsed by Rockstar Games or Take-Two
Interactive, and it holds no game files or keys: the app reads them from the player's own copy.
