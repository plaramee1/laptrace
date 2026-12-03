"""Real-car driving is off unless asked for (#259).

The virtual pad (uinput) is what lets the RL driver drive the car in the game.
It is experimental and only for the maintainer's own setup, so no pad is made
unless LAPTRACE_REAL_DRIVER=1. The server sets it for the processes it starts
when it was built with the `real-driver` feature (crates/server/src/realdriver.rs);
from a terminal, set it yourself. Training, ghosts, replay and shadow mode
never make a pad and need nothing.
"""

import os

ENV = "LAPTRACE_REAL_DRIVER"
REFUSED = (f"refused: real-car driving is off. The virtual pad is only made with {ENV}=1 "
           "(the server sets it when built with --features real-driver; #259).")


class RealDriverOff(SystemExit):
    """Raised instead of making a pad. A SystemExit, so a command-line run ends with the reason."""

    def __init__(self):
        super().__init__(REFUSED)


def enabled(env=None) -> bool:
    return (os.environ if env is None else env).get(ENV, "").strip() == "1"


def require() -> None:
    """Before anything that makes a pad."""
    if not enabled():
        raise RealDriverOff()
