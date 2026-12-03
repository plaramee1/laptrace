"""A game running on the PC (#202), from process names only.

`pgrep -f 'AssettoCorsaEVO.exe|…'` matches any process whose *arguments* name
the game — on 2026-12-02 it matched its own ssh shell and reported a game when
none ran. Here a process is the game only when its name says so:
/proc/<pid>/comm (cut to 15 characters) or the file name of argv[0] (Wine
shows the Windows path there). Same rules as crates/server/src/rigbusy.rs and
ml/rigbusy.sh.
"""

from __future__ import annotations

import os
from pathlib import Path


def game_of_name(name: str) -> str | None:
    n = name.strip().replace("\\", "/").rsplit("/", 1)[-1].lower()
    if not n:
        return None

    def cut(full: str) -> bool:
        return n == full or (len(n) == 15 and full.startswith(n))

    if cut("assettocorsaevo.exe"):
        return "evo"
    if cut("ac2-win64-shipping.exe"):
        return "acc"
    if n in ("acs.exe", "acs_x86.exe"):
        return "ac"
    if n == "acr.exe":
        return "rally"
    return None


def running(proc: str | Path = "/proc") -> tuple[str, int] | None:
    """(game, pid) of a running AC / EVO / ACC / AC Rally, or None. EVO, ACC or
    Rally win over AC (Content Manager's acs.exe may linger beside them)."""
    found = None
    for d in Path(proc).iterdir():
        if not d.name.isdigit():
            continue
        try:
            g = game_of_name((d / "comm").read_text(errors="replace"))
            if g is None:
                arg0 = (d / "cmdline").read_bytes().split(b"\0", 1)[0]
                g = game_of_name(arg0.decode(errors="replace"))
        except OSError:
            continue
        if g is None or int(d.name) == os.getpid():
            continue
        found = (g, int(d.name))
        if g != "ac":
            break
    return found
