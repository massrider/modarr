"""Collects the licenses of everything inside Modarr.exe into LICENSES.txt.

Run inside the build image: cargo metadata ... | python3 licenses.py
"""
import json
import sys
from pathlib import Path

meta = json.load(sys.stdin)
used = {n["id"] for n in meta["resolve"]["nodes"]}
parts = ["Modarr\nhttps://github.com/massrider/modarr\n\n" + Path("LICENSE").read_text(), "Font: Atkinson Hyperlegible Next\n\n" + Path("assets/OFL.txt").read_text()]
missing = []
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if p["id"] not in used or p["source"] is None:
        continue
    folder = Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE"))]
    text = "\n\n".join(f.read_text(errors="replace").strip() for f in files)
    if not files:
        missing.append(p["name"])
    parts.append(f"{p['name']} {p['version']} ({p['license']})\n{p['repository'] or ''}\n\n{text}")
Path("target/LICENSES.txt").write_text(("\n\n" + "=" * 80 + "\n\n").join(parts) + "\n")
print(len(parts), "parts; only the license name for:", ", ".join(missing) or "none")
