# gpui-base, patched for markview

A copy of gpui-base 0.9.0 from crates.io (Apache-2.0, see LICENSE-APACHE),
wired in through `[patch.crates-io]` in the workspace Cargo.toml.

markview shows a document in one view for both Preview and Edit; in Preview
every block's input is read-only. Upstream keeps a blinking caret in a
focused read-only input. Here `InputBaseState::show_cursor` is false for a
read-only input, so selecting text in Preview shows the selection and no
caret. Search for `markview:` to find the edits.

Second change: inline code in the code font. `HighlightStyle` has no font
family, so a decoration marks a code run with `font_style: Oblique` (which
markview never uses for anything else) and the input element draws that run
upright in the family set with `input::set_code_font_family`.

Third change: `InputBaseState::set_highlighting_deferred`. markview lays out
far-off blocks once, a batch per frame, only to learn their heights; while
deferred, an input skips building its syntax highlighter (compiling a
grammar's tree-sitter queries was a quarter of opening a long file) and
builds it on its first render after.

Fourth change (2026-10-29), for scrolling: the text element told its state
that its geometry changed, and notified it, whenever the input's bounds
moved. While a page scrolls every input moves each frame, so every scroll
step marked the window dirty for one more frame. It now compares sizes only;
a move alone is not news to the input.

Fifth change (2026-10-29): `InputBaseState::laid_out_text_height`, the
height of the text as last laid out (wrapped rows times the line height).
markview asks it for every drawn block on every frame; measuring the range
from the start of the text to its end gave the same answer by walking the
whole text.

Sixth change (2026-10-29), for inline atoms: `InputBaseState::set_derived_tokens`
replaces an input's inline tokens with spans worked out from its text (by
the host, after every edit) without touching the text, the undo history or
the caret, and `derived_tokens` reads them back. `pin_token_presentation`
installs a token renderer and click listener that the styled `Input` and
`Editor` no longer overwrite with their default chip on every render. markview
draws inline math, images, footnote references, escapes and the like this
way while their Markdown source stays the block's text.

`ElementExt::on_prepaint` (2026-11-03): its measuring canvas is pinned to the
top left. Without an inset an absolute child sits at its static position,
which in a block parent is below the in-flow children, so the bounds it
reported were shifted down by the element's own height (tooltips anchored
to the wrong place, menu rows measured at their bottom edge).
