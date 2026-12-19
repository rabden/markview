"""Drive markview under Xvfb: launch with a demo profile, send keys/clicks, capture.

Used by the shot scripts; see README notes in /home/user/shots/shots.py.
"""
import json
import os
import signal
import subprocess
import time

DEMO = "/home/user/demo"
HOME = f"{DEMO}/home"
DOCS = f"{DEMO}/docs"
BIN = os.environ.get("MARKVIEW_BIN", "/home/user/work/markview/target/release/markview")
DISPLAY = ":99"
ENV = dict(
    os.environ,
    DISPLAY=DISPLAY,
    HOME=HOME,
    XDG_CONFIG_HOME=f"{HOME}/.config",
    XDG_DATA_HOME=f"{HOME}/.local/share",
    XDG_CACHE_HOME=f"{HOME}/.cache",
    MESA_VK_DEVICE_SELECT_FORCE_DEFAULT_DEVICE="1",
    GPUI_X11_SCALE_FACTOR=os.environ.get("SHOT_SCALE", "2"),
)
LIBRARY = [
    "Welcome to markview.md",
    "Diagrams.md",
    "Photo grid.md",
    "Tables.md",
    "Math notes.md",
    "Release notes.md",
    "Meeting notes.md",
    "Trip planning.md",
    "Reading list.md",
]


def sh(cmd, **kw):
    return subprocess.run(cmd, shell=True, env=ENV, capture_output=True, text=True, **kw)


def xvfb(size):
    sh("pkill -x Xvfb; sleep 0.5")
    subprocess.Popen(
        ["Xvfb", DISPLAY, "-screen", "0", f"{size}x24"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    time.sleep(1.5)


def settings(layout="topBar", dark=False, **extra):
    cfg = {
        "layout_version": 2,
        "dark": dark,
        "layout": layout,
        "sidebar_open": True,
        "library": [f"{DOCS}/{n}" for n in LIBRARY],
        "reduce_motion": True,
    }
    cfg.update(extra)
    path = f"{HOME}/.config/markview/settings.json"
    os.makedirs(os.path.dirname(path), exist_ok=True)
    json.dump(cfg, open(path, "w"), indent=2)
    # No kept edits or drafts from an earlier run.
    sh(f"rm -rf '{HOME}/.local/share/markview'")


class App:
    def __init__(self, size, *args):
        self.size = size
        self.proc = subprocess.Popen(
            [BIN, *args],
            env=ENV,
            stdout=open("/home/user/app.log", "w"),
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        self.win = None
        for _ in range(60):
            time.sleep(0.5)
            out = sh("xdotool search --onlyvisible --class markview").stdout.split()
            if out:
                self.win = out[-1]
                break
        if not self.win:
            raise RuntimeError("no markview window: " + open("/home/user/app.log").read()[-800:])
        w, h = size.split("x")
        sh(f"xdotool windowmove {self.win} 0 0 windowsize {self.win} {w} {h}")
        sh("xdotool mousemove 5 5")
        time.sleep(2.5)

    def key(self, *keys, wait=0.5):
        sh(f"xdotool mousemove 900 500 key --clearmodifiers {' '.join(keys)}")
        time.sleep(wait)

    def type(self, text, wait=0.4):
        sh(f"xdotool type --delay 40 -- '{text}'")
        time.sleep(wait)

    def click(self, x, y, wait=0.6, button=1):
        sh(f"xdotool mousemove {x} {y} click {button}")
        time.sleep(wait)

    def move(self, x, y, wait=0.5):
        sh(f"xdotool mousemove {x} {y}")
        time.sleep(wait)

    def triple(self, x, y, wait=0.7):
        sh(f"xdotool mousemove {x} {y} click --repeat 3 --delay 90 1")
        time.sleep(wait)

    def scroll(self, x, y, clicks, wait=0.8):
        sh(f"xdotool mousemove {x} {y} click --repeat {clicks} --delay 40 5")
        time.sleep(wait)

    def drag(self, x0, y0, x1, y1, wait=0.6):
        sh(f"xdotool mousemove {x0} {y0} mousedown 1 mousemove {x1} {y1} mouseup 1")
        time.sleep(wait)

    def shot(self, path):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        sh(f"import -window root '{path}'")
        return path

    def close(self):
        try:
            os.killpg(self.proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        time.sleep(0.5)
