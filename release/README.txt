John's Weapon Stash 0.3.0 (beta)
by kserezz

Add new guns to Red Dead Redemption 2 without replacing any.

Most weapon mods replace a gun: install a Tommy gun and your Springfield is gone. John's Weapon
Stash turns such a mod into a gun of its own. Drop the mod into the app, and it becomes a new gun
next to the original, sold at the gunsmiths and installed through Lenny's Mod Loader.


WHAT YOU NEED
- Red Dead Redemption 2 for PC, Story Mode (tested with game version 1.0.1491.50)
- Lenny's Mod Loader (tested with beta 11)
- Windows 10 or 11 with the Microsoft Edge WebView2 Runtime (built into Windows 11 and kept up to
  date on Windows 10), or 64-bit Linux, including Steam Deck in Desktop Mode
- Only for the AI helper, which is optional: Ollama on your PC, or an Anthropic API key


INSTALL
Windows: unzip the JohnsWeaponStash folder anywhere and run JohnsWeaponStash.exe. Keep
         WebView2Loader.dll and JohnsWeaponStash.asi next to it.
Linux:   make the .AppImage executable (chmod +x, or Properties > Allow executing as program)
         and run it.


HOW TO USE
1. Close the game.
2. Open John's Weapon Stash. It looks for the game in the usual Steam, Rockstar Games Launcher and
   Epic folders; if it can't find it, set the folder in SETTINGS.
3. The first time, press READ THE GAME'S FILES. The game keeps its weapon files in locked
   archives, and their keys only exist while it runs, so the app puts a small reader in your game
   folder, you start the game once and wait at the main menu (about a minute), and the app keeps
   the keys and takes the reader out again.
4. Drop a weapon mod onto the app: the .zip, .7z or .rar from Nexus, or a folder you unpacked.
5. Check what it found and give the gun a name. Keep FAITHFUL TO THE MOD, or pick TUNE IT for
   faster fire, faster reloads or another gun's animations. Press ADD & INSTALL.
6. Start the game and buy the gun from a gunsmith: it has its own page in the catalogue, right
   after the gun it's based on. Once you have it, it stays in your save like any other gun.


TUNE IT
FAITHFUL TO THE MOD keeps the gun exactly as its author made it, with the original gun's
animations, which is what the model was built for. TUNE IT can make it fire up to three times as
fast, reload up to twice as fast, or use another gun's animations. Another gun's animations can
hide parts of some models or put the hands in the wrong place: if the gun looks wrong, press EDIT
on its card, switch back and install again.


THE AI HELPER (OPTIONAL)
It's off until you turn it on in SETTINGS. It reads a mod's readme and file names, then suggests
names for the gun and, when an archive holds several versions, which one to use. You see what it
suggests, and nothing is used until you pick it.
- ON THIS PC: runs with Ollama (ollama.com), so nothing leaves your PC. Get a model first, for
  example with: ollama pull qwen3:4b. Very small models can misread readmes.
- ONLINE: Claude Opus 5.5 by Anthropic, with your own API key (make one at
  platform.claude.com/settings/keys). Your Anthropic account pays, usually a cent or two per mod.
  Only the readme, install.xml and file names are sent, never game files. The key stays in the
  folder below and is only sent to Anthropic.

AI FIX: when the stash can't read a mod, the helper can try to fix it. It only renames and leaves
out the mod's model and texture files, in a copy (your download stays as it is), and you see every
change before you add the gun. The gun's card then says AI EDITION.
Changing someone's mod with AI needs their permission. Tick that you have it, and show it: a
screenshot of the mod page's permissions with AI modification allowed (on Nexus: AI Modification &
Training permission), or the author's message with their name. The helper checks it before it
starts, and the app keeps it in the proofs folder of your stash (the folder below). ONLINE, the
proof goes to Anthropic with the mod's readme, install.xml and file names. ON THIS PC, a pasted
message works with any model, but reading a screenshot needs one that can look at pictures (for
example: ollama pull gemma3:4b).


WHAT IT CHANGES IN YOUR GAME
- It adds one folder, lml\JohnsWeaponStash, and switches it on, last in Lenny's Mod Loader's
  load order. It keeps a copy of your mods.xml from before its first install.
- It only adds: your new guns go into the weapon files your other mods change (or the game's own,
  where no mod changes them), and nothing of theirs is removed.
- Everything it adds to those files sits between two comments that start with WEAPON STASH MOD.
  The folder lml\JohnsWeaponStash\merge-help has a text file for each of them that lists what was
  added and where it goes, if you'd rather merge by hand.
- While it reads the game's keys, the app copies JohnsWeaponStash.asi into your game folder;
  Lenny's Mod Loader starts it with the game. It only reads the keys and writes them to a file
  next to it, and the app removes both once the game is closed.
- Before every install it copies your saves into its own backups folder (you can turn that off).
- Your guns, those backups, the game's keys, the app's copies of the game's weapon files and the
  permissions you showed for AI fixes live in:
    Windows: %APPDATA%\io.github.johnsweaponstash
    Linux:   ~/.local/share/io.github.johnsweaponstash


UNINSTALL
In the app, untick or REMOVE your guns and install. With no guns left, the add-on is taken out of
the game. Then delete the app and the folder above.
Keep a gun installed while one of your saves has it.


TROUBLESHOOTING
- Reading the game's files doesn't finish: Lenny's Mod Loader must be installed, because its ASI
  loader starts the reader. Wait at the main menu for about a minute.
- The app can't find the game: SETTINGS > CHANGE..., then pick the folder that has RDR2.exe in it.
- The window stays blank on Windows: install the Microsoft Edge WebView2 Runtime from Microsoft.
- Nothing new in the game: in Lenny's Mod Loader, John's Weapon Stash must be switched on. Its log,
  ModManager.log in the game folder, lists every file it loaded from lml\JohnsWeaponStash.
- The gun fires but is invisible: the copy in your save is out of date (the gun was changed after
  you got it). Remove it with a trainer, then buy it again.
- After you add or update other mods, open the app once: it notices when they change the files
  your guns are merged into, and rebuilds (unless you turned that off in SETTINGS).
- The AI helper says Ollama isn't running: start Ollama, or set the helper to ONLINE or OFF.
- The AI fix doesn't accept your proof: it says why. A message must come from the mod's author and
  show their name; a screenshot must show this mod's permissions with AI modification allowed.
- A Navy Revolver or Elephant Rifle mod can't be installed: these guns come from Red Dead Online,
  so your game's catalogue has no place for them until a mod brings them to Story Mode. Install
  Catalogue Improvements (Navy Revolver) or Red Dead Online Improvements (Elephant Rifle) first.
- Your antivirus warns about the app: the app isn't code-signed, and some scanners flag new,
  unsigned programs by how they look. 0.2 was flagged that way, as a generic trojan, while
  VirusTotal's sandboxes found nothing harmful in what it does; 0.3 leaves out things such
  scanners count against a program. If yours still complains, you can check each file on
  virustotal.com, or read the app's source code (see CREDITS), and allow the app's folder.
  If JohnsWeaponStash.asi went missing, the app can't read the game's keys: restore
  it or unpack the download again.


COMPATIBILITY
- Story Mode only. Never take a modded game into Red Dead Online.
- Works next to your other Lenny's Mod Loader mods, including Catalogue Improvements and Red Dead
  Online Improvements, which replace the weapon and catalogue files: new guns are merged into their
  copies. A mod that loads after it and replaces the same files wins until the app rebuilds, which
  puts the stash last again.


KNOWN LIMITS IN 0.3
- Mods that add their gun with a script (an .asi or .dll) instead of replacing a gun's model can't
  be converted. The app says so; install those the way their readme says.
- TUNE IT's borrowed animations don't suit every model (see TUNE IT above).
- A mod that replaces only a gun's textures and parts, without a model of its body (like the Colt
  Python), gives the new gun the game's body with its original look; the barrels, grips and
  sights are the mod's.
- Guns from Red Dead Online need a mod that brings them to Story Mode (see TROUBLESHOOTING).
- The app's window runs on a web engine (WebView2 on Windows, WebKit on Linux), which takes most of
  the memory the app uses while it's open.


CHANGES
0.3.0 (2026-12-12)
- Works with mods that replace the weapon and catalogue files, like Catalogue Improvements and
  Red Dead Online Improvements. Fixes "WEAPON_REVOLVER_NAVY is not in this weapons file" and "not
  found: the default parts sets in catalog_sp.ymt".
- New guns based on the guns from the updates (Navy Revolver, M1899 Pistol, Evans Repeater, LeMat
  Revolver, Elephant Rifle) go into those guns' own weapon files.
- Recognises more mods: replacers of the M1899 Pistol, Navy Revolver, Evans Repeater and LeMat
  Revolver, the Marlin 1894 for the Varmint Rifle, and mods that only replace a gun's textures and
  parts, like the Colt Python for the Double-Action Revolver.
- New guns are no longer locked in the catalogue: they unlock with the gun they're based on.
- Marks everything it adds with WEAPON STASH MOD comments, and writes merge notes into
  lml\JohnsWeaponStash\merge-help.
- AI fix: with the mod author's permission, which you show and the AI helper checks, the helper
  can rename and leave out files in a copy of a mod the stash can't read. Guns made this way are
  marked AI EDITION.
- Windows: the game plugin is a file next to the app instead of being packed inside it, and the
  RAR reader no longer carries unused code that asks Windows for privileges or to shut down.
  Antivirus scanners count both against a program; some flagged 0.2.
0.2.0 (2026-12-04)
- Reads the weapon files from the game's own archives, after a one-time key read. Red Dead
  Offline and WhyEm's DLC are no longer needed.
- Gunsmiths sell your new guns, each on its own catalogue page after the gun it's based on, with
  its own customising (a switch in SETTINGS turns this off).
- A new gun shows its own weapon wheel icon and catalogue picture when the mod has them.
- TUNE IT: faster fire, faster reloads, or another gun's animations.
- The AI helper: name suggestions and version picking, on your PC with Ollama or online with your
  own Anthropic API key.
- Opens .7z and .rar archives, and explains when a mod adds its gun with a script.
- Shows the game's own weapon and map icons, and new title artwork.
- Fixes the errors players reported with Realistic Ballistics (ReBAPS) and with the Luger P08 mod.
- Linux: gives memory back to the system after each big job.
0.1.0 (2026-11-30): first release.


CREDITS
- Made by kserezz. The code was written with Claude Code (Anthropic's Claude Opus 5.5).
- Source code, under the MIT license: https://github.com/Zawirussowany/johns-weapon-stash
- Lenny's Mod Loader by Lenny, which installs everything.
- Munitions by Wocky, whose merged weapon files showed that add-on guns are possible.
- The mods the tests were run with: NotBakou's Tommygun, brackenclocks' Marlin Model 1881 and Colt
  1851 Navy Revolver, killu4evr's Smaller M1899, KristianD3's Colt Python and the Marlin Model
  1894; and, for compatibility, Catalogue Improvements by iAbokai and Suika and Red Dead Online
  Improvements by GraphSpider.
- Thanks to everyone who reported problems and ideas on Nexus Mods.
- Reading the game's archives follows librdr3 by Dylan Ascencio (MIT), rage-cli by VIRUXE
  (Unlicense) and rage-parser-dumps by alexguirre (MIT). No game data or keys are included.
- RAR archives are opened with UnRAR by Alexander Roshal.
- App icon: Red Dead Redemption promotional art by Roxie Vizcarra.
- Titles drawn with Chinese Rocks by Typodermic Fonts (artwork only; the font isn't included).
- Fonts: EB Garamond, Oswald and Playfair Display SC, SIL Open Font License 1.1.
- Gun and map icons are read from your own copy of the game.
- Built with Rust and Tauri. The licences of all included libraries are in
  LICENSES\THIRD-PARTY-NOTICES.txt; the MIT licences above are in LICENSES too.
