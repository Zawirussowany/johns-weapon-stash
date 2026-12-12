#!/usr/bin/env python3
"""Publish a release to John's Weapon Stash's Nexus page (reddeadredemption2 mod 12007) with the Nexus v3 API.

    python3 -I scripts/publish-nexus.py --check   # read-only: checks everything and says what it would do
    python3 -I scripts/publish-nexus.py           # publishes

For the version in Cargo.toml it:
1. uploads dist/JohnsWeaponStash-<version>-windows-x64.zip and -linux-x86_64.zip as new versions of the
   page's two main files, archives the old versions (they can be restored on the website) and sets the
   mod's version;
2. adds that version's entries from release/CHANGELOG.txt to the page's changelog;
3. replaces the page text with release/NEXUS-PAGE.txt.
Each finished step is noted in dist/nexus-state/, so a rerun after an error carries on instead of
uploading twice.

The API key is read from $NEXUS_API_KEY_FILE (default ~/.config/crumple/nexus_api_key) and sent only to
api.nexusmods.com; the storage URLs the API hands out get the zip's bytes and nothing else.
The upload steps follow Nexus's own GitHub action, https://github.com/Nexus-Mods/upload-action (MIT).
"""
import json, os, sys, time, pathlib, tomllib, urllib.request, urllib.error

APP = pathlib.Path(__file__).resolve().parent.parent
GAME, MOD_ID = "reddeadredemption2", "12007"
# (zip suffix, the page's mod file to add a version to, file name on the page, file description <= 255 chars)
FILES = [
    ("windows-x64", "8495481", "JohnsWeaponStash {v} Windows X64",
     "For Windows 10/11, 64-bit. Unzip the JohnsWeaponStash folder anywhere and run JohnsWeaponStash.exe. Needs Lenny's Mod Loader."),
    ("linux-x86_64", "8495496", "JohnsWeaponStash {v} Linux X86 64",
     "For 64-bit Linux and Steam Deck (Desktop Mode). Unzip, make the .AppImage executable and run it. Needs Lenny's Mod Loader."),
]
API = "https://api.nexusmods.com/"
KEY_FILE = pathlib.Path(os.environ.get("NEXUS_API_KEY_FILE", "~/.config/crumple/nexus_api_key")).expanduser()


def log(*a):
    print(time.strftime("%H:%M:%S"), *a, flush=True)


def call(method, path, body=None):
    """Nexus API call; returns (HTTP status, parsed body)."""
    url = API + path.lstrip("/")
    headers = {"apikey": KEY, "Application-Name": "johns-weapon-stash-release", "Application-Version": VERSION,
               "User-Agent": f"johns-weapon-stash-release/{VERSION}", "Accept": "application/json"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=None if body is None else json.dumps(body).encode(), headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            raw = r.read()
            return r.status, json.loads(raw) if raw.strip() else None
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", "replace")
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, raw[:2000]


def need(step, got, want=(200,)):
    status, body = got
    if status not in want:
        sys.exit(f"{step} failed: HTTP {status}: {body if isinstance(body, str) else json.dumps(body)[:2000]}")
    return body


def storage(method, url, data, headers):
    """A presigned storage URL from the API: no API key goes here."""
    assert not url.startswith(API)
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=600) as r:
                return {k.lower(): v for k, v in r.headers.items()}
        except urllib.error.HTTPError as e:
            sys.exit(f"storage {method} failed: HTTP {e.code}: {e.read()[:800]!r}")
        except (urllib.error.URLError, TimeoutError, ConnectionError) as e:
            log(f"   network error ({e}), trying again")
            time.sleep(5 * (attempt + 1))
    sys.exit(f"storage {method} kept failing")


def state(name, update=None):
    p = STATE / f"{VERSION}-{name}.json"
    d = json.loads(p.read_text()) if p.exists() else {}
    if update:
        d.update(update)
        p.write_text(json.dumps(d, indent=1))
    return d


def upload(suffix, mod_file, name, description):
    zip_path = APP / f"dist/JohnsWeaponStash-{VERSION}-{suffix}.zip"
    st = state(suffix)
    if st.get("version_id"):
        log(f"{zip_path.name}: already published")
        return
    if not st.get("sent"):
        size = zip_path.stat().st_size
        got = call("POST", "v3/uploads/multipart", {"filename": zip_path.name, "size_bytes": size})
        if got[0] in (400, 422):  # Nexus's own action sends the size as a string
            got = call("POST", "v3/uploads/multipart", {"filename": zip_path.name, "size_bytes": str(size)})
        d = need("create upload", got, (201,))["data"]
        st = state(suffix, {"upload_id": d["id"]})
        urls, part = d["part_presigned_urls"], int(d["part_size_bytes"])
        log(f"{zip_path.name}: sending {size / 1e6:.1f} MB in {len(urls)} part(s)")
        parts = []
        with open(zip_path, "rb") as fh:
            for n, url in enumerate(urls, 1):
                chunk = fh.read(part)
                etag = storage("PUT", url, chunk, {"Content-Type": "application/octet-stream", "Content-Length": str(len(chunk))}).get("etag", "")
                if not etag:
                    sys.exit(f"no ETag for part {n}")
                parts.append(f"  <Part>\n    <PartNumber>{n}</PartNumber>\n    <ETag>{etag.strip(chr(34))}</ETag>\n  </Part>")
            if fh.read(1):
                sys.exit("the API asked for fewer bytes than the zip has")
        xml = "<CompleteMultipartUpload>\n" + "\n".join(parts) + "\n</CompleteMultipartUpload>"
        storage("POST", d["complete_presigned_url"], xml.encode(), {"Content-Type": "application/xml"})
        st = state(suffix, {"sent": True})
    if not st.get("finalised"):
        need("finalise upload", call("POST", f"v3/uploads/{st['upload_id']}/finalise"), (200, 201))
        st = state(suffix, {"finalised": True})
    delay = 2.0
    for attempt in range(80):
        if need("upload state", call("GET", f"v3/uploads/{st['upload_id']}"))["data"]["state"] == "available":
            break
        if attempt % 4 == 0:
            log("   Nexus is processing the upload")
        time.sleep(delay)
        delay = min(delay * 1.5, 30)
    else:
        sys.exit(f"{zip_path.name}: Nexus is still processing it; run this again later")
    d = need("add the file version", call("POST", f"v3/mod-files/{mod_file}/versions", {
        "upload_id": st["upload_id"], "name": name.format(v=VERSION), "description": description,
        "version": VERSION, "file_category": "main", "update_mod_version": True, "archive_existing_file": True,
    }), (201,))["data"]
    state(suffix, {"version_id": d["version"]["id"]})
    log(f"{zip_path.name}: published as \"{name.format(v=VERSION)}\"")


def changelog_entries():
    sections, current = {}, None
    for line in (APP / "release/CHANGELOG.txt").read_text().splitlines():
        if line.strip() and not line.startswith("-"):
            current = line.strip()
            sections[current] = []
        elif line.startswith("- ") and current:
            sections[current].append(line[2:].strip())
    return sections.get(VERSION, [])


def main():
    global KEY, VERSION, STATE
    check = "--check" in sys.argv[1:]
    VERSION = tomllib.loads((APP / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    STATE = APP / "dist/nexus-state"
    KEY = KEY_FILE.read_text().strip()

    me = need("check the API key", call("GET", "v1/users/validate.json"))
    mod = need("read the mod page", call("GET", f"v3/games/{GAME}/mods/{MOD_ID}"))["data"]
    files = {f["id"]: f for f in need("list the page's files", call("GET", f"v3/mods/{mod['id']}/files"))["data"]["mod_files"]}
    log(f"signed in as {me['name']}; page \"{mod['name']}\" is at version {mod['version']}")

    entries = changelog_entries()
    page = (APP / "release/NEXUS-PAGE.txt").read_text()
    problems = []
    for suffix, mod_file, name, description in FILES:
        z = APP / f"dist/JohnsWeaponStash-{VERSION}-{suffix}.zip"
        if not z.is_file():
            problems.append(f"missing {z}")
        if mod_file not in files:
            problems.append(f"the page has no file {mod_file}")
        if len(description) > 255:
            problems.append(f"the {suffix} description is over 255 characters")
    if not entries:
        problems.append(f"release/CHANGELOG.txt has no entries for {VERSION}")
    if not page.strip():
        problems.append("release/NEXUS-PAGE.txt is empty")
    if problems:
        sys.exit("not publishing:\n  " + "\n  ".join(problems))

    if check:
        print(f"\nWould publish {VERSION}:")
        for suffix, mod_file, name, _ in FILES:
            z = APP / f"dist/JohnsWeaponStash-{VERSION}-{suffix}.zip"
            print(f"  {z.name} ({z.stat().st_size / 1e6:.1f} MB) as \"{name.format(v=VERSION)}\", "
                  f"a new version of \"{files[mod_file]['name']}\", which goes to the archive")
        print(f"  the mod's version {mod['version']} -> {VERSION}")
        print(f"  changelog for {VERSION}: {len(entries)} entries")
        print(f"  page text: release/NEXUS-PAGE.txt ({len(page)} characters)")
        print("Nothing was changed.")
        return

    STATE.mkdir(parents=True, exist_ok=True)
    for f in FILES:
        upload(*f)

    if not state("page").get("changelog"):
        have = need("read the changelog", call("GET", f"v3/mods/{mod['id']}/changelogs"))["data"]
        if any(c.get("version") == VERSION for c in have):
            log(f"the changelog already has {VERSION}; not adding it twice")
        else:
            need("add the changelog", call("POST", f"v3/mods/{mod['id']}/changelogs", {"version": VERSION, "changelog": "\n".join(entries)}), (200, 201))
            log(f"changelog for {VERSION} added")
        state("page", {"changelog": True})
    if not state("page").get("text"):
        need("update the page text", call("PATCH", f"v3/mods/{mod['id']}", {"description": page}), (200, 204))
        state("page", {"text": True})
        log("page text updated")
    log(f"done: https://www.nexusmods.com/{GAME}/mods/{MOD_ID}?tab=files")


if __name__ == "__main__":
    main()
