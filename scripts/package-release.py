#!/usr/bin/env python3
"""Assemble the Nexus Mods downloads from finished builds.

Run scripts/build-windows.sh and scripts/build-linux-appimage.sh first. Writes:
  dist/JohnsWeaponStash-<version>-windows-x64.zip
  dist/JohnsWeaponStash-<version>-linux-x86_64.zip
  dist/NEXUS-PAGE.txt
Each zip holds a JohnsWeaponStash folder with the program, README.txt and LICENSES/.
"""
import os
import re
import shutil
import subprocess
import sys
import zipfile

APP = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
DIST = os.path.join(APP, "dist")
VERSION = re.search(r'^version = "([^"]+)"', open(os.path.join(APP, "Cargo.toml")).read(), re.M).group(1)
FONTS = os.path.join(APP, "crates/jws-app/ui/fonts")
# MIT licences of the projects the archive and format code follows (LICENSE.<project>)
FORMAT_LICENSES = os.path.join(APP, "crates/jws-core/src/rdr2")


def stage(platform, files, crlf):
    """files: {name in the folder: source path}. Returns the staging folder."""
    root = os.path.join(DIST, "stage", platform, "JohnsWeaponStash")
    shutil.rmtree(os.path.dirname(root), ignore_errors=True)
    os.makedirs(os.path.join(root, "LICENSES"))
    for name, src in files.items():
        shutil.copy2(src, os.path.join(root, name))
    readme = open(os.path.join(APP, "release/README.txt"), encoding="utf-8").read()
    with open(os.path.join(root, "README.txt"), "w", encoding="utf-8", newline="\r\n" if crlf else "\n") as f:
        f.write(readme)
    for f in sorted(os.listdir(FONTS)):
        if f.startswith("OFL-"):
            shutil.copy2(os.path.join(FONTS, f), os.path.join(root, "LICENSES", f))
    for f in sorted(os.listdir(FORMAT_LICENSES)):
        if f.startswith("LICENSE."):
            shutil.copy2(os.path.join(FORMAT_LICENSES, f), os.path.join(root, "LICENSES", f"LICENSE-{f.split('.', 1)[1]}.txt"))
    target = "x86_64-pc-windows-gnu" if platform == "windows" else "x86_64-unknown-linux-gnu"
    subprocess.check_call([sys.executable, "-I", os.path.join(APP, "scripts/third-party-notices.py"), target,
                           os.path.join(root, "LICENSES", "THIRD-PARTY-NOTICES.txt")])
    return root


def zip_folder(root, out):
    base = os.path.dirname(root)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for dirpath, _, names in sorted(os.walk(root)):
            for n in sorted(names):
                p = os.path.join(dirpath, n)
                info = zipfile.ZipInfo.from_file(p, os.path.relpath(p, base))
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = (0o755 if os.access(p, os.X_OK) and not n.endswith((".txt", ".dll", ".asi")) else 0o644) << 16
                with open(p, "rb") as fh:
                    z.writestr(info, fh.read())
    print(f"{out}: {os.path.getsize(out) / 1e6:.1f} MB")


win_rel = os.path.join(DIST, "windows")  # from scripts/build-windows.sh
appimage = os.path.join(DIST, "linux", f"JohnsWeaponStash-{VERSION}-linux-x86_64.AppImage")
for need in (os.path.join(win_rel, "johns-weapon-stash.exe"), os.path.join(win_rel, "WebView2Loader.dll"),
             os.path.join(win_rel, "JohnsWeaponStash.asi"), appimage):
    if not os.path.isfile(need):
        sys.exit(f"missing {need}: build it first")

# the game plugin ships next to the exe on Windows instead of inside it (see keyread.rs)
w = stage("windows", {"JohnsWeaponStash.exe": os.path.join(win_rel, "johns-weapon-stash.exe"),
                      "WebView2Loader.dll": os.path.join(win_rel, "WebView2Loader.dll"),
                      "JohnsWeaponStash.asi": os.path.join(win_rel, "JohnsWeaponStash.asi")}, crlf=True)
zip_folder(w, os.path.join(DIST, f"JohnsWeaponStash-{VERSION}-windows-x64.zip"))
os.chmod(appimage, 0o755)
l = stage("linux", {f"JohnsWeaponStash-{VERSION}-x86_64.AppImage": appimage}, crlf=False)
zip_folder(l, os.path.join(DIST, f"JohnsWeaponStash-{VERSION}-linux-x86_64.zip"))
shutil.copy2(os.path.join(APP, "release/NEXUS-PAGE.txt"), os.path.join(DIST, "NEXUS-PAGE.txt"))
print("staged in", os.path.join(DIST, "stage"))
