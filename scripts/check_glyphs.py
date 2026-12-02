#!/usr/bin/env python3
"""Fail if the UI uses a symbol that egui's bundled fonts cannot draw (shown as a box).

Needs `fc-query` (fontconfig). Fonts are read from the cargo registry copy of
epaint_default_fonts, matching the version locked in Cargo.lock.
"""
import glob
import os
import re
import subprocess
import sys

# Proportional text (most of the UI) falls back through these fonts only; the
# monospace family adds Hack in front of the same list, so this set is the strict one.
PROPORTIONAL = {"Ubuntu-Light.ttf", "NotoEmoji-Regular.ttf", "emoji-icon-font.ttf"}
fonts = [
    f
    for f in glob.glob(os.path.expanduser("~/.cargo/registry/src/*/epaint_default_fonts-*/fonts/*.ttf"))
    if os.path.basename(f) in PROPORTIONAL
]
if not fonts:
    print("epaint_default_fonts not found in the cargo registry (run cargo fetch)")
    sys.exit(1)

covered = set()
for f in fonts:
    out = subprocess.run(["fc-query", "--format=%{charset}\n", f], capture_output=True, text=True, check=True).stdout
    for part in out.split():
        if "-" in part:
            a, b = part.split("-")
            covered |= set(range(int(a, 16), int(b, 16) + 1))
        elif re.fullmatch(r"[0-9a-f]+", part):
            covered.add(int(part, 16))

missing = {}
for path in glob.glob("src/**/*.rs", recursive=True):
    for ch in open(path, encoding="utf-8").read():
        cp = ord(ch)
        if cp > 0x2000 and (cp not in covered or cp == 0xFE0F):
            missing.setdefault(f"U+{cp:04X} {ch}", set()).add(path)

if missing:
    for k, v in sorted(missing.items()):
        print(f"missing glyph {k}: {', '.join(sorted(v))}")
    sys.exit(1)
print(f"ok: all UI symbols are covered ({len(fonts)} fonts)")
