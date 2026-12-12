#!/usr/bin/env python3
"""Write THIRD-PARTY-NOTICES.txt: the licences of every library compiled into the app for one target.

usage: third-party-notices.py <target triple> <output file>
Walks the normal (not dev or build-only) dependency graph of jws-app from `cargo metadata`, and
copies each crate's licence files (LICENSE*, LICENCE*, COPYING*, NOTICE*, UNLICENSE*), and those of
code a crate bundles under vendor/ (like UnRAR's in unrar_sys). Crates with identical licence texts
are listed together, so the file stays readable.
"""
import glob
import hashlib
import json
import os
import subprocess
import sys

target, out_path = sys.argv[1], sys.argv[2]
app_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", target], cwd=app_dir))
pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
# our own crates; a library patched in from vendor/ is still someone else's
ours = set(meta["workspace_members"])

root = next(p["id"] for p in meta["packages"] if p["name"] == "jws-app")
seen, todo = set(), [root]
while todo:
    pid = todo.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for d in nodes[pid]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]):  # normal dependencies only
            todo.append(d["pkg"])

PREFIXES = ("license", "licence", "copying", "notice", "unlicense")
groups = {}  # text hash -> (text, [crate labels])
no_file = []
for pid in sorted(seen - ours, key=lambda i: (pkgs[i]["name"], pkgs[i]["version"])):
    p = pkgs[pid]
    label = f'{p["name"]} {p["version"]} ({p.get("license") or "see text"})'
    d = os.path.dirname(p["manifest_path"])
    files = sorted(f for f in os.listdir(d) if f.lower().startswith(PREFIXES) and os.path.isfile(os.path.join(d, f)))
    if p.get("license_file"):
        lf = os.path.join(d, p["license_file"])
        if os.path.isfile(lf) and os.path.basename(lf) not in files:
            files.append(os.path.relpath(lf, d))
    for f in sorted(glob.glob(os.path.join(d, "vendor", "*", "*"))):
        if os.path.basename(f).lower().startswith(PREFIXES) and os.path.isfile(f):
            files.append(os.path.relpath(f, d))
    if not files:
        no_file.append(label)
        continue
    text = "\n\n".join(open(os.path.join(d, f), encoding="utf-8", errors="replace").read().strip() for f in files)
    h = hashlib.sha256(text.encode()).hexdigest()
    groups.setdefault(h, (text, []))[1].append(label)

with open(out_path, "w", encoding="utf-8", newline="\r\n" if "windows" in target else "\n") as out:
    out.write("John's Weapon Stash includes the open-source libraries below. Their licences follow.\n")
    out.write(f"Built for {target}. {len(seen - ours)} libraries.\n\n")
    for text, labels in sorted(groups.values(), key=lambda g: g[1][0]):
        out.write("=" * 78 + "\n")
        out.write("Used by: " + ", ".join(labels) + "\n")
        out.write("-" * 78 + "\n")
        out.write(text + "\n\n")
    mpl = [pkgs[i] for i in sorted(seen - ours) if "MPL" in (pkgs[i].get("license") or "")]
    if mpl:
        out.write("=" * 78 + "\n")
        out.write("Source code of the libraries under the Mozilla Public License 2.0 (unchanged by us):\n")
        out.write("\n".join(f'{p["name"]} {p["version"]}: https://crates.io/crates/{p["name"]}/{p["version"]}' for p in mpl) + "\n")
        out.write("MPL-2.0 text: https://mozilla.org/MPL/2.0/\n\n")
    if no_file:
        out.write("=" * 78 + "\n")
        out.write("These libraries ship no licence file; their licence is the SPDX expression shown:\n")
        out.write("\n".join(no_file) + "\n")
print(f"{out_path}: {len(seen - ours)} libraries, {len(groups)} licence texts, {len(no_file)} without a file")
