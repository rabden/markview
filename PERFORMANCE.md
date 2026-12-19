# Performance

How markview spends CPU and memory, what was fixed on 2026-10-29, and how to
measure it again. The code comments marked `markview:` say the same things
where they apply.

## Before and after

Measured in a cloud container (4 cores, Xvfb, software Vulkan through
llvmpipe), original build against this one, both `cargo build --release`
(thin LTO) with line tables, same window (980×760 unless noted), same files.
The test document is 362 KB of zeron's docs, 1,303 blocks, many tables and
code blocks. Software rendering caps the frame rate near 15–20 per second and
its render threads take a core and a half of their own, so the numbers that
matter are the app's **main thread** CPU and the **time one frame takes to
draw** (a uprobe on `gpui::Window::draw`). On a real GPU the frame rate is
higher and the render threads nearly free; the ratios carry over.

| What | Before | After |
| --- | --- | --- |
| Open the big file: main-thread CPU until idle | 10.7 s | 1.75 s |
| Big file open, idle: memory (RSS) | 384 MB | 260 MB |
| Scroll text not seen yet (60 wheel steps/s): main thread | 49–55 % | 36 % |
| …time to draw one frame (median) | 29.6 ms | 15.8 ms |
| Scroll back over text already seen: main thread | 50–52 % | 29–30 % |
| …time to draw one frame (median) | 30 ms | 11 ms |
| Toggle the sidebar when that changes the column width (860 px window): frames | 6 frames, median 450–470 ms, worst 1.3–1.4 s | 13–18 frames, median 6–20 ms, worst 20–29 ms |
| …total drawing time, main thread during it | 3.8–4.0 s, 79–94 % | 0.18–0.23 s, 8–9 % |
| Toggle the sidebar 4× (column width unchanged): frame median / worst tenth | 37–41 / 67–76 ms | 19–20 / 28–30 ms |
| Open and close the library card (top bar): frame median / worst tenth | 36–41 / 194–232 ms | 5–9 / 19–24 ms |
| …main thread | 60 % | 12–13 % |
| Open all 12 test files in turn, three rounds | 440 MB after round 1 | 220 MB after round 1 |
| Big file, then a small one | 604 MB | 247 MB |
| Image-heavy file (16 screenshots), then a small one | 375 MB (328 MB even after forcing `malloc_trim`) | 230 MB |
| Welcome screen, idle | 175 MB, ~1 % CPU | 177 MB, ~1 % CPU |

Rendering is unchanged: screenshots of the same states before and after are
pixel-identical (editing, the `/` menu, the image grid, a Mermaid diagram, the
library card); a page scrolled by the same wheel steps lands a few pixels
apart, because rows far off now stand in at an estimated height (below).
`screenshots/performance/` had them (kept outside the source tree and the
zip, so these paths may not exist in your copy).

## What was wrong, and what changed

**Every width change laid out the whole document again.** The column width
changes when the sidebar opens or closes in a narrow window, when the reading
width changes, when the window is resized. The editor then threw away every
row's height and laid every block out again, sixty per frame, out of sight,
twice each (a height counts once it comes out the same two frames running).
Laying out a block shapes all of its text, so a 1,300-block file spent 3–4
seconds of 100–900 ms frames after each change: the CPU surge and the janky
sidebar. Opening a file did the same, once.

Now only rows near the screen are laid out (a tenth of a viewport above, a
fifth below). A text block out of sight (paragraph, heading, list item,
quote, code, callout, toggle, rule) stands in at a height worked out without
laying it out: its wrapped rows counted with GPUI's line wrapper, which
looks up cached glyph widths and shapes nothing, times its line height, plus
what surrounded its text when it was last measured (or what surrounds text of
its type, if it never was). It is measured exactly when it comes near, and
the row at the top of the view stays where it is while heights above it
settle. Only images, tables, diagrams and HTML that were never measured are
laid out out of sight (a table counting as one row per cell); one measured
at another width stands in at that height. The page height is right to
within a line here and there until those rows are drawn. See
`editor/view.rs` (`row_extents`, `row_plan`) and `editor/MARKVIEW.md`.

**The sidebar spring rewrapped the document on every frame.** While the
sidebar animates, the document is now laid out at the width it will end at,
centred in the room it has and clipped to it, so the text wraps once when
the spring starts and only slides after (`workspace.rs`, `render`). This is
zeron's approach: its sidebar content also keeps a fixed width inside an
animated, clipped column.

**The whole window was rebuilt for every animation frame of the chrome.**
The document is now a cached GPUI view (`AnyView::cached`, gpui-kit's "View
Cache"). When the library card, the header, the dialog scrim or a hover
changes and the document has not, GPUI reuses the document's last frame
instead of laying it out and painting it again. A cached view is not redrawn
for a change it is told of while the window draws, so the one value the
workspace passes into the document each frame (how much of its right edge
the card or the outline rail covers) now goes over after the frame.

**Frame cost while scrolling.** Measured with frame-pointer builds and
`perf`. Fixed: hashing each near row's text together with the width on every
frame (`row_key` and `page_key` split); measuring a block's text height by
walking a range to the end of its text (gpui-base
`laid_out_text_height`); walking every block and every table cell for the
focus when the focus is not in the document; a new block re-wrapping a frame
after its first draw (it now starts from the input fit its type learned);
and in gpui-base, the text element notifying its state whenever it moved,
which during a scroll marked the window dirty for an extra frame per step.
`vendor/gpui-base/MARKVIEW.md` lists the two gpui-base changes.

**Memory grew with every file opened.** Not a leak of documents: tracing
showed each closed document's editor and all of its inputs (2,506 for the
big file) dropped. What stayed was:

- Images: GPUI keeps every decoded image and its texture until it is removed
  by hand. markview now records which open documents drew each picture and,
  two seconds after a document closes, drops the pictures (decoded frames and
  textures on every window) and Mermaid diagrams no open document drew
  (`render/image.rs`, `view_closed`). Image grids use the same loader as
  other images, so one picture is decoded once.
- Freed heap: glibc's allocator keeps freed memory; after a big document
  closed, ~110 MB stayed with the process. markview now calls `malloc_trim`
  after a document closes (`trim_heap` in `lib.rs`, Linux with glibc only).
- Laying out the whole file at open set GPUI's per-frame high-water marks
  (element arena, layout tree, text layout caches), which never shrink; with
  only near rows laid out they stay low.
- Mermaid's font database copied the 16 MB of bundled fonts into the heap;
  it now reads them where they sit in the binary.

## Tables beside the library card (2026-10-29, later)

**A wide table grew back late after the library closed.** Opening the card
narrows a wide table at once; closing it widened the table only once the
card's closing spring had come fully to rest, a second or more after the
card had faded (here 1.0–1.6 s; 2–4 s on Ring's machine). The workspace
counted the card as covering the page's right edge for as long as it was
mounted. It now stops counting the moment the card starts to close, so the
table widens in the same frame the card begins to fade, under it
(`workspace.rs`, the `obstacle`). Recorded at 30 fps:
`screenshots/performance/library-close-table-regrow-before-after.png`. No
other work was needed: with the document a cached view, the frames of the
closing card cost about 3 ms each before and after, and the one frame that
widens the table about 15 ms.

**Scrolling sideways over a wide table also scrolled the page.** GPUI's
vertical scroll container turns sideways input into vertical scrolling when
it cannot scroll sideways itself, so a trackpad swipe, a horizontal wheel or
Shift + wheel over a wide table moved the table and the page down at once.
The page now keeps to its own axis (`restrict_scroll_to_axis` on the page in
`editor/view.rs`, and on the code and math lines of HTML blocks in
`render/markdown.rs`). A trackpad gesture locks to the axis it starts on, in
the table and the page alike, so a sideways swipe moves only the table and
an upward swipe only the page; a plain wheel over a table scrolls the page,
as before. Checked in the app with a mouse's horizontal wheel and Shift +
wheel (`screenshots/performance/table-sideways-wheel-before.png`, `-after`)
and by `a_wide_table_scrolls_sideways_without_moving_the_page` in
`tests/markdown_editing.rs`, which sends trackpad-style pixel swipes with a
little drift and mouse-style line steps, and fails without the change.

## Hovering long lists (2026-11-03)

**Every row the pointer crossed redrew the window's chrome.** A hover style
makes GPUI notify the view that built the hovered element, and GPUI builds
every view around a notified one again. The library rows (card and sidebar)
and the outline list were built by the workspace, so each crossing rebuilt,
laid out and painted the header, all library rows and the outline rail's
dashes; only the cached document was reused. A fast sweep down the library
drew a full frame of all of that per row.

markview runs on gpui-pre (Zed's GPUI), where this is how views work: Zed
itself only narrowed hover from a whole-window refresh to the owning view
(zed#25009), and the parent is still rebuilt with it. Giving each row's wash
a view of its own was tried and measured: no gain, since the workspace
around it is rebuilt anyway. gpui-kit's other backend, gpui-fast, can draw
one nested view again without its parents (`fast::splice`), but markview
does not use it (`cargo tree -i gpui-fast` is empty).

What changed (`src/hover.rs`): the library and the outline list are each a
`HoverList`. Their rows are built by the workspace as before, but inside a
cached view that is drawn again from the last frame until a key of what the
rows show changes (files, drafts, the open file, the drop line; headings and
the current one) or the list scrolls. The hover wash is one small layer under
the rows; rows report hover through a listener that notifies only that
layer. The rail's dashes are one canvas instead of up to ~100 elements.
Library rows are also `flex_none`: in a long list they had shrunk from 32 to
21 px.

| Fast pointer sweep over the library, main thread (cloud, llvmpipe) | Before | After |
|---|---|---|
| Top bar, 63 rows: work per frame, median | 7.0 ms | 3.1 ms |
| Top bar: total over the sweep | 503 ms | 228 ms |
| Sidebar layout: work per frame, median | 6.4 ms | 2.6 ms |

The frame count stays the same: each row crossed still needs one frame, and
GPUI presents the whole window for it. Measured with `tools/perf/hoversweep.sh BIN TAG [topBar|sidebar]` (xdotool
moves in 12 px steps for 8 s, with `drawtime.sh` and `sample.py`).

## Ruled out

- **A document or input leak**: closed editors and their inputs are freed
  (traced with drop counters, then confirmed by memory going flat across
  rounds of opening every test file).
- **GPUI copying the bundled fonts**: it borrows them from the binary.
- **The `gpui-fast` patch** (tooltip anchoring) did nothing: no crate in the
  build depends on `gpui-fast` (`cargo tree -i gpui-fast` finds nothing); the
  GPUI in use is `gpui-pre` 0.3.9 through gpui-kit 0.8. The patch line was
  removed from `Cargo.toml` on 2026-11-02; `vendor/gpui-fast` is no longer
  built and can be deleted, or its tooltip change ported to `gpui-pre`.
- **The 175 MB welcome screen** in this container is mostly not markview's
  heap: llvmpipe's LLVM (57 MB, absent on a real GPU), the binary's resident
  pages (~40 MB: 61 MB of read-only data, 16 MB of it bundled fonts, plus
  tree-sitter grammars), ~25 MB of heap and ~15 MB of driver memory. The
  100–120 MB seen on a desktop with a real GPU fits that.
- **gpui-kit's virtual list** for the document: it needs every row's size up
  front, which is the cost this replaces; the editor's own row model with
  estimates gets the same effect.

- **gpui-kit's gpui-fast backend** (tried 2026-11-04 on gpui-kit 0.9,
  `features = ["gpui-fast"]`): it renders correctly but was slower in every
  markview workload measured. A hover sweep took 7.7–9.4 ms per frame, against
  4.4–5.1 ms. Scrolling was the same or slower, and it used 20–40 MB more
  memory. markview already caches by hand (the cached document view, and
  `HoverList`), so its retained mode finds little left to skip. Its scroll
  layers can't engage because the editor reads its scroll offset while
  rendering. Numbers and the patch that turns it on are in the project's
  `markview-gpui-fast/` folder.

## Still open

- Every drawn block's input registers about 45 action listeners and a tab
  stop each frame (`InputBaseState::render` in gpui-base), roughly a tenth of
  a scroll frame. Registering them only on the focused input would save
  that, but a key pressed in the same frame that focus moves could then be
  lost; it needs its own careful change.
- The first scroll through a part of a file costs more than scrolling back
  over it (15.8 vs 11 ms per frame here), since blocks are laid out as they
  arrive instead of all at open.
- gpui-component builds a code block's tree-sitter query once per block
  instead of once per language (about 1 % of a scroll frame).
- GPUI's sprite atlas and per-frame buffers grow and never shrink (GPU
  memory; in software Vulkan, driver memory went from 15 to 51 MB after
  opening every test file).

## Measuring again

The scripts used are in `tools/perf/`. They expect Xvfb on `:99`, `xdotool`,
ImageMagick and `perf`, the binaries to compare as `$BINS/markview-<tag>`,
and the documents in `$DOCS`: `big.md` (zeron's `docs/*.md` run together),
`images.md` with its `img/` folder, and any small ones for the library.

- `bench2.sh BIN TAG`: scroll the big file for 7 s; prints frames drawn,
  draw time per frame (median, 90th percentile) and main-thread CPU.
- `bench3.sh`: the same over text already seen.
- `sidetl.sh` (with `W=860`), `sidebench.sh`, `libtl.sh`: sidebar and library
  card toggles, with each frame's draw time.
- `opencost.sh`: CPU spent opening a file; `cycle.sh`, `trimtest.sh`:
  memory across file switches.
- `drawtime.sh BIN PID SECONDS`: per-frame draw time of a running app, from
  uprobes on `Window::draw`.

Build for profiling with line tables, unstripped, and for call stacks with
frame pointers:

```sh
RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_STRIP=false \
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release -p markview
perf record -F 999 -g -t <main thread id> -- sleep 8
perf report --no-children --no-inline -g none
```

`MARKVIEW_FRAME_STATS=1` makes the app print its frames per second.
