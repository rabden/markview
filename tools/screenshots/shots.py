"""Every published screenshot: how it is set up, captured and captioned.

    python3 shots.py            # all
    python3 shots.py 03 07      # only these (by number prefix)

Raw captures land in raw/, finished images in out/ under their final names.
Re-running a shot overwrites its image, which is how screenshots stay current.
"""
import os
import subprocess
import sys

import drive

SIZE = "2640x1640"      # 1320x820 logical at scale 2
DOCS = "/home/user/demo/docs"
OUT = "/home/user/shots/out"
RAW = "/home/user/shots/raw"


def doc(name):
    return f"{DOCS}/{name}.md"


def compose(out, caption, shots, dark=False, title="markview"):
    cmd = ["python3", "/home/user/shots/compose.py", f"{OUT}/{out}", caption, *shots, "--title", "markview"]
    if dark:
        cmd.append("--dark")
    subprocess.run(cmd, check=True)


def single(num, out, caption, layout, dark, args, steps=None, title="markview", **extra):
    if os.environ.get("RECOMPOSE"):  # reuse the raw capture, only redo the scene
        return compose(out, caption, [f"{RAW}/{num}.png"], dark)
    drive.xvfb(SIZE)
    drive.settings(layout, dark, **extra)
    a = drive.App(SIZE, *args)
    try:
        if steps:
            steps(a)
        raw = a.shot(f"{RAW}/{num}.png")
    finally:
        a.close()
    compose(out, caption, [raw], dark, title)


def s01():
    single("01", "01-start-screen-sidebar.png", "Start screen with the library sidebar", "sidebar", False, [])


def s02():
    single("02", "02-sidebar-document.png", "Sidebar layout with a document open", "sidebar", False,
           [doc("Welcome to markview")], title="Welcome to markview.md")


def s03():
    single("03", "03-topbar-library-open.png", "Top bar layout with the library panel open", "topBar", False,
           [doc("Welcome to markview")], lambda a: a.click(2538, 37), title="Welcome to markview.md")


def s04():
    single("04", "04-topbar-library-closed.png", "Top bar layout with the library panel closed", "topBar", False,
           [doc("Welcome to markview")], title="Welcome to markview.md")


def s05():
    single("05", "05-settings-appearance.png", "Settings: Appearance", "topBar", False,
           [doc("Welcome to markview")], lambda a: a.key("ctrl+comma", wait=1.2), title="Settings")


def s06():
    def steps(a):
        a.key("ctrl+comma", wait=1.2)
        a.click(426, 347, wait=1.0)
    single("06", "06-settings-reading.png", "Settings: Reading", "topBar", False,
           [doc("Welcome to markview")], steps, title="Settings")


WIDE = dict(content_width=920, md_font_size=17)


def s07():
    single("07", "07-mermaid-flowchart.png", "Mermaid diagrams: flowchart", "topBar", False,
           [doc("Diagrams")], **WIDE)


def s08():
    single("08", "08-mermaid-sequence.png", "Mermaid diagrams: sequence", "topBar", False,
           [doc("Diagrams")], lambda a: a.scroll(1320, 900, 12), **WIDE)


def s09():
    single("09", "09-mermaid-state.png", "Mermaid diagrams: state", "topBar", False,
           [doc("Diagrams")], lambda a: a.scroll(1320, 900, 21), **WIDE)


def s10():
    single("10", "10-mermaid-pie.png", "Mermaid diagrams: pie chart", "topBar", False,
           [doc("Diagrams")], lambda a: a.scroll(1320, 900, 32), **WIDE)


def s11():
    single("11", "11-mermaid-gantt.png", "Mermaid diagrams: gantt", "topBar", False,
           [doc("Diagrams")], lambda a: a.scroll(1320, 900, 44, wait=2.5), **WIDE)


def s12():
    single("12", "12-image-grid.png", "Image grids render from a plain Markdown table", "topBar", False,
           [doc("Photo grid")])


PAIR = "1760x1720"


def pair(num, out, caption, name, edit_steps, dark=False):
    if os.environ.get("RECOMPOSE"):
        return compose(out, caption, [f"{RAW}/{num}-preview.png=Preview", f"{RAW}/{num}-edit.png=Edit"], dark)
    drive.xvfb(PAIR)
    drive.settings("topBar", dark)
    a = drive.App(PAIR, doc(name))
    try:
        left = a.shot(f"{RAW}/{num}-preview.png")
    finally:
        a.close()
    drive.settings("topBar", dark)
    a = drive.App(PAIR, doc(name))
    try:
        a.key("ctrl+e", wait=1.2)
        edit_steps(a)
        right = a.shot(f"{RAW}/{num}-edit.png")
    finally:
        a.close()
    compose(out, caption, [f"{left}=Preview", f"{right}=Edit"], dark)


def s13():
    pair("13", "13-preview-vs-edit-heading-toolbar.png", "Preview and Edit: select a heading to format it",
         "Welcome to markview", lambda a: a.drag(272, 512, 672, 512))


def s14():
    pair("14", "14-tables-preview-vs-edit.png", "Tables in Preview and in Edit", "Tables",
         lambda a: a.triple(400, 645))


def s15():
    single("15", "15-dark-theme.png", "Dark theme", "topBar", True, [doc("Welcome to markview")])


def s16():
    single("16", "16-math.png", "LaTeX math, rendered in the page", "topBar", False, [doc("Math notes")])


ALL = {f"{i:02d}": globals()[f"s{i:02d}"] for i in range(1, 17)}

if __name__ == "__main__":
    if not os.environ.get("RECOMPOSE"):
        drive.xvfb(SIZE)
    want = sys.argv[1:] or list(ALL)
    for k in want:
        try:
            ALL[k]()
        except Exception as e:  # keep going; one bad shot should not stop the rest
            print("FAILED", k, e)
