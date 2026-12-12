#!/usr/bin/env python3
"""Draw the app's fixed titles with Chinese Rocks (Typodermic) as finished artwork.

The font's licence (Typodermic desktop EULA, sections 2.2, 4.3 and 4.5) lets us ship fixed artwork made
with the font but not the font itself, nor anything that lets someone set new text with it. So every
title becomes ONE merged SVG path of the whole title: no font file, no single letters. Text that changes
(gun names) stays in the app's free fonts.

The titles are found in the UI's source: art('…') / art("…") calls in ui/app.js and elements with
data-art in ui/index.html. Run this again after adding a title:

    python3 -m venv /tmp/fontenv && /tmp/fontenv/bin/pip install fonttools uharfbuzz
    /tmp/fontenv/bin/python scripts/make-headings.py [--font PATH]

PATH is "chinese rocks rg.otf" or the zip Typodermic ships it in; by default the zip is looked for in
the Downloads folder. The font is read from there and never copied.
"""

import argparse
import glob
import io
import json
import os
import re
import sys
import zipfile

import uharfbuzz as hb
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

HERE = os.path.dirname(os.path.abspath(__file__))
UI = os.path.join(HERE, "..", "crates", "jws-app", "ui")
FONT_FILE = "chinese rocks rg.otf"
# a little room around each title so nothing is cut at the edges
PAD = 12


def font_bytes(path):
    if path is None:
        home = os.path.expanduser("~")
        zips = sorted(glob.glob(os.path.join(home, "Pobrane", "typodermic-free-fonts-*.zip")) +
                      glob.glob(os.path.join(home, "Downloads", "typodermic-free-fonts-*.zip")))
        if not zips:
            sys.exit("Couldn't find typodermic-free-fonts-*.zip in Downloads; pass --font")
        path = zips[-1]
    if path.lower().endswith(".zip"):
        with zipfile.ZipFile(path) as z:
            name = next((n for n in z.namelist() if os.path.basename(n).lower() == FONT_FILE), None)
            if name is None:
                sys.exit(f"{path} has no {FONT_FILE}")
            return z.read(name)
    with open(path, "rb") as f:
        return f.read()


def titles():
    found = []
    with open(os.path.join(UI, "app.js"), encoding="utf-8") as f:
        js = f.read()
    for m in re.finditer(r"""\bart\(\s*(?:'([^'\\]+)'|"([^"\\]+)")""", js):
        found.append(m.group(1) or m.group(2))
    with open(os.path.join(UI, "index.html"), encoding="utf-8") as f:
        html = f.read()
    for m in re.finditer(r"<[^>]*\bdata-art\b[^>]*>([^<]+)<", html):
        found.append(m.group(1).strip())
    out = []
    for t in found:
        if t not in out:
            out.append(t)
    return out


def shaped(font, text):
    buf = hb.Buffer()
    buf.add_str(text)
    buf.guess_segment_properties()
    hb.shape(font, buf, {"kern": True, "liga": True})
    return buf.glyph_infos, buf.glyph_positions


def draw(tt, hbfont, text):
    """One title as one SVG path (y down, baseline at 0), with its horizontal and vertical extent."""
    order = tt.getGlyphOrder()
    glyphs = tt.getGlyphSet()
    shown = text.upper().replace("'", "’")
    infos, positions = shaped(hbfont, shown)
    svg = SVGPathPen(glyphs, ntos=lambda n: str(round(n)))
    bounds = BoundsPen(glyphs)
    x = 0
    for info, pos in zip(infos, positions):
        name = order[info.codepoint]
        at = (1, 0, 0, -1, x + pos.x_offset, -pos.y_offset)
        glyphs[name].draw(TransformPen(svg, at))
        glyphs[name].draw(TransformPen(bounds, at))
        x += pos.x_advance
    if bounds.bounds is None:
        sys.exit(f"nothing drawn for {text!r}")
    x0, y0, x1, y1 = bounds.bounds
    return svg.getCommands(), x0, x1, y0, y1


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--font", help="chinese rocks rg.otf, or the Typodermic zip holding it")
    ap.add_argument("--out", default=os.path.join(UI, "headings.js"))
    args = ap.parse_args()

    data = font_bytes(args.font)
    tt = TTFont(io.BytesIO(data))
    hbfont = hb.Font(hb.Face(hb.Blob(data)))
    upem = tt["head"].unitsPerEm

    drawn = {}
    top, bottom = 0, 0
    for t in titles():
        d, x0, x1, y0, y1 = draw(tt, hbfont, t)
        drawn[t] = (d, x0, x1)
        top, bottom = min(top, y0), max(bottom, y1)
    top, bottom = round(top) - PAD, round(bottom) + PAD

    entries = {}
    for t, (d, x0, x1) in drawn.items():
        x = round(x0) - PAD
        entries[t] = {"x": x, "w": round(x1) + PAD - x, "d": d}
    box = {"upem": upem, "top": top, "height": bottom - top, "below": bottom}
    with open(args.out, "w", encoding="utf-8", newline="\n") as f:
        f.write("// The app's fixed titles, drawn with Chinese Rocks by Typodermic Fonts as finished artwork:\n")
        f.write("// one merged outline per title. The font itself isn't part of the app.\n")
        f.write("// Made by scripts/make-headings.py; don't edit by hand.\n")
        f.write(f"const HEADING_BOX = {json.dumps(box)};\n")
        f.write("const HEADINGS = {\n")
        for t, e in entries.items():
            f.write(f"  {json.dumps(t)}: {json.dumps(e, separators=(',', ':'))},\n")
        f.write("};\n")
    size = os.path.getsize(args.out)
    print(f"{len(entries)} titles, {size // 1024} KiB -> {os.path.relpath(args.out)}")


if __name__ == "__main__":
    main()
