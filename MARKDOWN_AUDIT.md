# markview-markdown: audit of gaps (2026-10-29)

What the engine (`crates/markview-markdown`) gets wrong or leaves out, found by
reading the parser bridge (`edit/markdown.rs`), the block engine (`editor/`),
the renderer (`render/`) and the vendored input (`vendor/gpui-base`), and
checked with tests where a test can show it. Preview and Edit are the same
view, so every rendering gap below shows in both modes.

Status after this round: everything in A, C and D is **fixed** except C5;
B1 and B2 are fixed, B3 and B4 stay open. Tests: `tests/markdown_editing.rs`
(edit UX through the real editor), new cases in `edit/markdown.rs` and
`edit/inline.rs`, and a round trip over 152 README/doc files.

## A. Inline Markdown drawn as its source (Preview and Edit)

The block model keeps inline syntax it has no mark for as source text, so it
survives an edit. Nothing drew it as anything else, so the reader saw raw
Markdown in the middle of rendered text.

| # | Gap | Example |
|---|-----|---------|
| A1 | Inline math shows as source | `$e^{i\pi}+1=0$` |
| A2 | An image inside a line of text shows as source | `Press ![key](k.png) to start` |
| A3 | Footnote references show as source; clicking does nothing | `text[^1]` |
| A4 | Backslash escapes show their backslash | `\*not italic\*`, `a \| b` in a table |
| A5 | HTML entities show as source | `&copy;`, `&nbsp;`, `&rarr;` |
| A6 | Inline HTML the editor has no mark for shows as tags | `<br>`, `<kbd>Ctrl</kbd>`, `<!-- note -->` |
| A7 | Bare URLs are not links (GFM autolink literals) | `see https://example.com` |
| A8 | Emoji shortcodes show as text (GitHub draws them) | `:rocket:` |

**Fixed** (A1–A8): `editor/atoms.rs` + `edit/inline.rs`, drawn by `render::atom_element`.

Root cause: no inline-atom layer. gpui-base already has one (atomic inline
tokens with their own renderer), unused and switched off for the editor kind
of input.

## B. Block structure the editor could not hold (fell back to a Raw source block)

A Raw block is drawn by the older block renderer and edited only as source
in a popover, so these looked and behaved unlike the rest of the document.

| # | Gap |
|---|-----|
| B1 | **Fixed.** A list item holding a code block, a second paragraph, a quote, a heading, an image or a table turned the **whole list** into one Raw block (common in READMEs: install steps with code) |
| B2 | **Fixed** (Tab under an item). No way to put a paragraph or code block under a list item in the editor (Tab only nests list items) |
| B3 | **Open.** A quote holding a list, code or a nested quote is Raw |
| B4 | **Open.** Footnote definitions are Raw |

## C. Fidelity: what an edit changes in the file

| # | Gap |
|---|-----|
| C1 | **Fixed.** Table column alignment (`:---:`, `---:`) is kept in the file but never drawn |
| C2 | **Fixed.** A code fence's info string past the language is dropped on edit (```` ```rust title="a.rs" ````) |
| C3 | **Fixed.** An autolink `<https://x>` is rewritten as `[https://x](https://x)` on edit |
| C4 | **Fixed.** An ordered task item (`1. [ ] x`) is rewritten as `- [ ] x` on edit |
| C5 | **Open.** A link's title (`[a](url "title")`) is dropped on edit |
| C6 | **Fixed.** ```` ```math ```` fences (GitHub's display math) read as code, not math |
| C7 | **Fixed.** `\( … \)` and `\[ … \]` math (common in exported chat answers) reads as escaped brackets |
| C8 | **Fixed.** A single-line paste keeps Markdown as literal text (`**bold**` shows its asterisks, then reads as bold after a reload) |

## D. Editing UX

| # | Gap |
|---|-----|
| D1 | **Fixed.** `---` never makes a divider: the `--` → `–` typing rule fires first |
| D2 | **Fixed.** Typing rules (`->`, `--`, `...`, `!=`, `(c)`) and mark rules fire inside inline code |
| D3 | **Fixed.** No way to undo an automatic conversion with Backspace (Notion, Tiptap and Typora all do) |
| D4 | **Fixed.** No `[text](url)` typing rule |
| D5 | **Fixed.** No `$$` shortcut for a math block; ```` ```mermaid ```` makes a code block that only becomes a diagram after a reload |
| D6 | **Fixed.** Wrapping a selection: typing `` ` ``, `*`, `_`, `~` or `=` over selected text replaces it instead of marking it |
| D7 | **Fixed.** Pasting a URL over selected text replaces the text instead of linking it |
| D8 | **Fixed.** No Ctrl+Enter to tick a to-do |
| D9 | **Fixed.** In-document links (`[see](#usage)`) and footnote references don't scroll anywhere |
| D10 | **Fixed.** `1) ` doesn't start a numbered list |

## Still open, found while fixing

- Footnote references show their label (`[^note]` draws as "note"), not a
  running number as GitHub does.
- An inline image is drawn at line height; a large inline image is small.

## E. Not planned in this round (noted)

- Definition lists, `^sup^`/`~sub~`, wikilinks: need pulldown-cmark 0.13.
- Typed text is not escaped on save (typing `2*3*4` reads back as italic):
  the model keeps unknown syntax as source on purpose; escaping would
  break that promise. Needs its own design.
- Obsidian callout titles and folding (`> [!tip]- Title`).
