#!/usr/bin/env python3
"""Fetch the Wikimedia Commons photos for the ACC and AC Rally launcher cards.

Run by hand, not by the server:

    python3 tools/launchpics-fetch.py          # fetch what map.json names and content.json lacks
    python3 tools/launchpics-fetch.py --all    # fetch everything again

web/public/launchpics/map.json is the hand-made list: card key -> Commons file
name ("File:" prefix optional), or null for "no photo". Correct a wrong photo
by editing it there and running this again. A key left out or null shows the
route the user drove (or a plain card) instead: never a photo of the wrong
car. Keys: track:<ACC id>, car:<ACC id>, car:<AC Rally car folder>,
location:<AC Rally location>.

Writes web/public/launchpics/<game>-<kind>-<id>.webp (640 px wide, via
cwebp) and web/public/launchpics/content.json with each photo's file page,
author and licence. Only freely licensed files are used. Shares its Commons
code with tools/evo-content-fetch.py (#128). The games' own pictures are
never used: they are locked in their packages.
"""
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "web", "public", "launchpics")

_spec = importlib.util.spec_from_file_location("evo_content_fetch", os.path.join(ROOT, "tools", "evo-content-fetch.py"))
commons = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(commons)


def slug(game, key):
    return re.sub(r"[^a-z0-9]+", "-", f"{game}-{key}".lower()).strip("-")


def main():
    every = "--all" in sys.argv
    mapping = json.load(open(os.path.join(OUT, "map.json")))
    path = os.path.join(OUT, "content.json")
    data = json.load(open(path)) if os.path.exists(path) else {}
    for game in ("acc", "rally"):
        want = {k: v for k, v in mapping.get(game, {}).items() if not k.startswith("_")}
        have = data.setdefault(game, {})
        for key in list(have):
            if not want.get(key):
                have.pop(key)
                img = os.path.join(OUT, f"{slug(game, key)}.webp")
                if os.path.exists(img):
                    os.remove(img)
        for key, name in want.items():
            if not name:
                continue
            name = name.split(":", 1)[1] if name.startswith("File:") else name
            old = have.get(key)
            if old and not every and old.get("title") == name:
                continue
            info = commons.file_info(name)
            if not info:
                print(f"{game} {key}: {name} is missing or not free", file=sys.stderr)
                have.pop(key, None)
                continue
            dst = f"{slug(game, key)}.webp"
            with tempfile.TemporaryDirectory() as td:
                src = os.path.join(td, "img")
                with open(src, "wb") as f:
                    f.write(commons.get(info["thumb"]))
                subprocess.run(["cwebp", "-quiet", "-q", "78", "-resize", str(commons.WIDTH), "0", src, "-o", os.path.join(OUT, dst)], check=True)
            have[key] = {"image": f"/launchpics/{dst}", "title": name, **{k: v for k, v in info.items() if k != "thumb"}}
            print(f"{game} {key}: {name} ({info['licence']})")
    data["about"] = ("Display only: photos of the real cars and places from Wikimedia Commons, chosen by hand in map.json "
                     "and fetched by tools/launchpics-fetch.py. Each entry names its file, author and licence.")
    data["fetched"] = time.strftime("%Y-%m-%d")
    with open(path, "w") as f:
        json.dump(data, f, indent=1, ensure_ascii=False, sort_keys=True)
        f.write("\n")


if __name__ == "__main__":
    main()
