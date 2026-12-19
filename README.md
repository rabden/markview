# markview

A quick Markdown viewer and Notion-style editor for Linux, built with
[GPUI](https://www.gpui.rs) through [gpui-kit](https://gpui-kit.com).

- **One document, two modes**: Preview and Edit are the same view. Preview
  is the editor with its tools hidden and the keyboard set to read only; Edit
  (`Ctrl+E`) reveals the tools: the caret, a selection toolbar, `/` menu,
  drag handles, table controls. Nothing is re-drawn or swapped when you switch
  modes or move the caret, so the text never shifts, flickers or changes
  weight; editing is block by block and shows live, as in Notion. The page
  shows syntax-highlighted code, tables, task lists, LaTeX display math
  (`$$…$$`) and Mermaid diagrams. Display math, diagrams and Markdown the
  editor has no block for keep their rendering in place, and in Edit a click
  opens their source in a popover under them that updates the rendering as
  you type. Links open with a click in Preview and `Ctrl`+click in Edit.
  Saving writes plain Markdown back, and blocks you did not touch are written
  back byte for byte. Scrolling shows zeron's floating scrollbar.
- **HTML in Markdown, as GitHub shows it**: `<div align="center">` and
  `<p align>` / `<center>` (with the Markdown inside them), `<img>` with
  `width`/`height` (pixels or %), `<table>` grids whose cells hold Markdown,
  `<details>`/`<summary>`, `<dl>`/`<dt>`/`<dd>`, `<kbd>`, `<strong>`, `<em>`,
  `<code>`, `<a>`, `<br>`, `<pre>`, lists and quotes; unknown tags show their
  content, not their tags. Badge rows (`[![…](…)](…)`) wrap side by side and
  open their link on a click. Remote images load over HTTP(S) (through the
  proxy your environment sets). In Edit each HTML element is one block whose
  source opens in a popover, and it saves exactly as written.
- **Images keep their shape and GIFs play**: an image's box always follows
  its picture's aspect ratio, whatever width it is given (`width="100%"`, a
  pixel width, or none and capped to the column), so it never runs over
  what follows. Animated GIFs play, redrawing only when the next frame is
  due; they hold still when motion is reduced.
- **Images, large and sized**: in Preview a click on an image (alone or in
  a grid) grows it from its place to the middle of the window; a click or
  Esc puts it back. In Edit a single image shows handles at its corners and
  sides: a drag sizes it and keeps its shape, Shift+drag stretches it. A
  double click opens the crop editor: free, or held to Original, 1:1, 4:3,
  3:2, 16:9 or 9:16, with rule-of-thirds lines; Enter applies, Esc cancels.
  Both save in the file as `<img src alt width height data-crop>`; GitHub
  shows the size, markview shows the crop too.
- **Nothing to save on leaving**: switching files or closing never asks.
  The file on disk stays as it was and markview keeps your changes, as it
  keeps drafts, until you save them (`Ctrl+S`) or discard them from the
  file's right-click menu in the library. Drafts sit in the library,
  named by their first heading (or first line); names show without `.md`.
- **Editing a selection**: a right-click over selected blocks keeps them
  selected and offers Cut, Copy, Paste, Turn into, Duplicate and Delete;
  copied blocks paste back as the same blocks. "Turn into" lists only what
  every selected block can become. Text selected in a table cell gets the
  formatting toolbar.
- **Emoji everywhere**: a color emoji font ships with the app (a bitmap
  build of Noto Color Emoji), so emoji show in documents, diagrams and the
  interface even where the system's emoji font is one GPUI cannot draw
  (Fedora's COLRv1 build, checked with Fedora 44's own font).
- **Mermaid styled for dark pages reads on light ones**: a `style` or
  `classDef` that sets a fill but no text color gets one that reads on that
  fill; an edge label the layout set over a box moves beside it.
- **Long files scroll light**: only the rows within a screen and a half of
  the window lay out each frame; the rest stand in as empty space exactly as
  tall, so the page, the scrollbar and jumps stay where they were.
- **Not yet in the one view**: inline `$…$` math and an image in the middle
  of a paragraph's text show as their source text, and videos no longer get
  a poster.
- **Settings** (`Ctrl+,` or the gear): one dialog with five sections.
  Appearance (color scheme, accent, layout, interface size, motion), Reading
  (a live sample, text size, reading width, body and heading fonts, code
  font, math, and a "Pictures from the web" switch for images a document
  links to online), Writing (spelling and grammar, below), Keyboard (every
  shortcut) and About. Documents use markview's
  own bundled fonts: ten for headings and ten for body text (five serif, five
  sans each) and five for code; headings default to Anthropic Serif Display,
  body text to a sans (Geist); code follows the text size, two pixels
  smaller. The interface is always Geist. Changes apply live; each section
  has one "Restore defaults". Fully keyboard driven: Tab and Shift+Tab walk
  the controls, Up/Down switch sections in the list, Ctrl+Page Up/Down from
  anywhere, arrow keys move a radio choice, Enter and Space press, Esc
  closes; every focused control shows an accent focus ring and the page
  scrolls to it.
- **Spelling and grammar** (Settings → Writing, off until turned on):
  while editing, misspelled words get a red wavy underline and grammar,
  punctuation and style problems a blue one, as in Google Docs. Right-click
  an underlined word for its fixes, Add to dictionary or Ignore; any other
  right-click in the text gives Cut, Copy, Paste and Select all. Everything
  is checked on the computer, nothing is sent anywhere: English (US, UK,
  Canada, Australia, India) with [Harper](https://writewithharper.com),
  other languages for spelling only with the system's Hunspell dictionaries
  (`sudo dnf install hunspell-fr`, then pick French). Code, inline code,
  links, URLs and formulas are never flagged; table cells are not checked
  yet. The personal dictionary is `~/.config/markview/dictionary.txt`, one
  word per line, and Settings lists its words with a remove button each.
  Preview never shows underlines.
- **Two layouts** (Settings → Appearance → Layout): the top bar, with every
  control in one row and recents in a card; or zeron's sidebar, with open and
  new, recent files (right-click for rename, delete and more) and Settings,
  folded away with `Ctrl+\`. Documents are the same size in both.
- **Outline rail**: as in Notion, a dash per heading in the margin beside the
  document (on the right in the sidebar layout, on the left in the top bar
  layout), the current section's dash darker. Hover it for the headings;
  click one to jump there, in either mode. It only shows while the margin is
  wide enough to hold it clear of the text.
- **Wide tables**: a table that needs more room than the
  reading width grows into the margins, evenly, keeping 48px of them clear.
- **Highlight** saves as `<mark>…</mark>`. Markdown keeps no colour for it, so there is one.
- **Toggles**: `<details>` with a `<summary>` line is a toggle list that folds
  open and shut in Edit; toggles made in the editor
  save as `<details>`.
- **Recents panel**: the clock button in the top bar opens the recent-files
  card, after zeron's session card. On a wide window it docks as a floating
  sheet at the right edge and stays until toggled — the reading column shifts
  left just enough to keep its clearance. On a narrow window it floats over
  the document as a popup that a press elsewhere (or choosing a file)
  dismisses; widening the window transforms an open popup into the docked
  sheet. Either way it slides in on a gpui-motion spring and carries the
  floating scrollbar.

## Run it

```bash
cargo run -p markview                      # welcome screen
cargo run -p markview -- notes.md          # open a file in preview
cargo run -p markview -- --new             # start a new file
```

The first build compiles GPUI and takes a few minutes. Later builds take seconds.

markview runs as a single instance: a second `markview FILE` hands its files
to the running app over `$XDG_RUNTIME_DIR/markview.sock`, and a file that is
already open just focuses its window. Set `MARKVIEW_NEW_INSTANCE=1` to start
a separate process instead. Deleting a file from the library moves it to the
Trash with `gio trash` (`libglib2.0-bin` on Debian/Ubuntu, `glib2` on Fedora).

### Build dependencies (Fedora)

```bash
sudo dnf install gcc gcc-c++ clang fontconfig-devel freetype-devel \
  wayland-devel libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel vulkan-loader
```

On Debian/Ubuntu:

```bash
sudo apt install gcc g++ clang libfontconfig-dev libfreetype-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libvulkan1
```

`Cargo.lock` is committed on purpose: it pins `cc` to 1.2.x, which the SQL
grammar bundled with gpui-kit's syntax highlighting requires.

## Keys

| Key | Action |
| --- | --- |
| `Ctrl+O` | Open a Markdown file |
| `Ctrl+N` | New Markdown file |
| `Ctrl+E` | Switch between preview and edit |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / Save as |
| `Ctrl+Shift+L` | Toggle dark mode |
| `Ctrl+,` | Settings |
| `Ctrl+\` | Show or hide the sidebar (sidebar layout) |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Larger / smaller / default text, in both modes |
| `Ctrl+C` in preview | Copy the selected text |
| `Ctrl+W` / `Ctrl+Q` | Close window / Quit |

In the editor:

| Key | Action |
| --- | --- |
| `/` or `Ctrl+/` | Block menu: text, headings, lists, quote, code, table, callout, image, math, diagram, raw Markdown |
| `# `, `## `, `### ` | Heading |
| `- `, `* `, `[] `, `1. `, `> ` | Bulleted, to-do, numbered list, quote |
| ` ``` `, `---` | Code block, divider |
| `**b**`, `*i*`, `` `c` ``, `~~s~~`, `==h==` | Bold, italic, code, strikethrough, highlight (typed or pasted) |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` | Bold / italic / underline |
| ``Ctrl+` `` / `Ctrl+Shift+X` / `Ctrl+Shift+H` | Inline code / strikethrough / highlight |
| `Ctrl+Shift+K` | Link |
| `:` + name | Emoji |
| `Enter` / `Shift+Enter` | New block / line break inside the block |
| `Tab` / `Shift+Tab` | Nest / un-nest a list item; next / previous table cell |
| `Ctrl+Alt+0…3` | Text, Heading 1–3 |
| `Ctrl+D` / `Ctrl+Shift+Up/Down` | Duplicate / move the block |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / redo |

Select text for the formatting toolbar. Hover a block for its `+` (add a
block below) and grip (drag to move, click for Turn into, Highlight,
Duplicate, Move, Delete; menus and tooltips show their keys). In the `/`
menu, `Home` and `End` jump to the first and last item.

Code is ``Ctrl+` `` and strikethrough `Ctrl+Shift+X` rather than gpui-notion's
`Ctrl+E` and `Ctrl+Shift+S`, which markview keeps for switching modes and
Save as. Comments, mentions and text colors are off: Markdown has nowhere
to keep them.

The top bar keeps open, new and save on the left, the file name centered —
hover for its full path, click to copy it — and the Preview / Edit tabs,
recents and settings on the right. The tabs show their names when the window
has room and icons alone when it is narrow. Tooltips hang from the button
they belong to, not from wherever the pointer came in.

## How it is put together

```
crates/markview/src/          the app
├── main.rs        command line, app start-up
├── workspace.rs   one window: start screen with recent files, top bar, open/save, file watching, recents panel
├── theme.rs       resolves the settings into markview-markdown's look
├── sidebar.rs     the sidebar layout: sidebar with open/new and recents, slim header
├── outline.rs     the outline rail beside the document
├── appearance.rs  the Settings dialog: sections, gpui-kit controls, keyboard navigation
├── motion.rs      transitions on gpui-motion (gpui-ce-motion), clock-driven
├── settings.rs    appearance and recent files (~/.config/markview/settings.json)
├── web.rs         HTTP client for remote images (badges, logos), proxy-aware
└── assets.rs      icons

crates/markview-markdown/src/ markview's Markdown: one parser, one look, one renderer for both modes
├── parse/         the block-level Markdown model over pulldown-cmark (from zeron)
│   └── html.rs    HTML in Markdown laid out as GitHub shows it: align, sized <img>,
│                  <table> grids, <details>, <dl>, <kbd>/<strong>/<em>/<a>, badges
├── theme.rs       palette, typography and syntax colors, applied to gpui-kit's theme
├── scrollbar.rs   the floating scrollbar, over the document and recents
├── render/        drawing what the editor keeps as source, and the shared pieces
│   ├── markdown.rs blocks, inline runs, code frames, tables, callouts, list markers,
│   │              checkboxes and toggles
│   ├── mod.rs     math, Mermaid and raw Markdown for the editor's source blocks
│   ├── image.rs   document images: aspect-true boxes, GIFs that play
│   ├── math.rs    LaTeX painted with zatex
│   ├── mermaid.rs Mermaid SVG restyled to the theme
│   └── selection.rs
├── spell/         spelling and grammar off the main thread: Harper for English,
│                  spellbook + system Hunspell dictionaries otherwise; the personal dictionary
├── editor/        the block-editing engine (from gpui-notion; changes in editor/MARKVIEW.md);
│                  editor/spell.rs draws the underlines and the right-click text menu
└── edit/          the document view on that engine, for both modes
    ├── mod.rs     MarkdownEditor: loads and saves a file, switches reading/editing
    ├── markdown.rs Markdown <-> blocks, byte-exact for unedited blocks (unit tested)
    └── blocks.rs  markview's own blocks: raw Markdown, math, Mermaid
crates/markview-markdown/assets/fonts/   Geist and Geist Mono

vendor/gpui-base/        gpui-kit's input, patched: no caret while read-only, mono font for inline code, cheaper per-frame layout
tools/perf/              benchmark scripts behind PERFORMANCE.md
crates/zatex/            LaTeX layout and bundled math fonts (vendored from zeron)
```

## Credits

markview-markdown is markview's own crate, built from two MIT-licensed
projects: the renderer, look, Markdown parser, math and Mermaid code, the
appearance settings and the `zatex` crate come from
[zeron](https://github.com/rabden/zeron), Copyright (c) 2026 Wing; the
block-editing engine comes from [gpui-notion](https://github.com/rabden/gpui-notion),
Copyright (c) 2025 orthory, with markview's changes listed in
`crates/markview-markdown/src/editor/MARKVIEW.md`.
Spelling and grammar use [Harper](https://github.com/automattic/harper)
(`harper-core`, Apache-2.0) and [spellbook](https://github.com/helix-editor/spellbook)
(MPL-2.0). Transitions use [gpui-motion](https://github.com/1bye/gpui-motion) (MIT OR
Apache-2.0). Geist fonts are under the SIL Open Font License. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Performance: what scrolling, resizing, panels and opening files cost, what
was fixed and how to measure it again is in [PERFORMANCE.md](PERFORMANCE.md).

Tests: `cargo test --workspace`. Point
`MARKVIEW_MD_CORPUS` at a folder of `.md` files to check that every one
round-trips through the editor unchanged.

## Packaging

`packaging/linux/build-packages.sh` turns a release build into a `.deb`, an
`.rpm` and an AppImage, each installing a `markview.desktop` entry that
registers for `text/markdown` (so file managers offer **Open with markview**)
and AppStream metadata for software centres. The packages declare the oldest
glibc the binary runs on; release builds are made on Ubuntu 22.04, so they
need glibc 2.35 or newer (Ubuntu 22.04, Mint 21, Debian 12, Fedora 36 and
later). `packaging/macos/build-dmg.sh` builds the Mac app on a Mac, and
`.github/workflows/release.yml` runs the tests and builds all of them on
GitHub; see [packaging/README.md](packaging/README.md). `tools/make-zip.sh`
zips the source for sharing. An `install.sh` is not written yet.
