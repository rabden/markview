# What markview changed in gpui-notion

The editing engine in this folder is vendored from https://github.com/rabden/gpui-notion
(MIT, Copyright (c) 2025 orthory; licence in ../../licenses/gpui-notion-LICENSE).
markview changed:

- moved to gpui-kit 0.8 (wrap_line's indent argument, file-path images);
- `editor::Features`, to turn off comments, mentions and text colors;
- Home/End in the `/`, `:` and `@` menus; inline rules on paste;
  `ensure_trailing_paragraph`; key badges on the toolbar's tooltips;
- fit.rs: when the inset starts over the lead is kept, which set the text
  jittering 2px on every frame on 0.8;
- tables: a delete control above each column, DocumentChanged on cell edits
  and row/column changes, and a `columns` attribute kept in step with them;
- row deletes on the left, a full-height add-column bar, drag drop zones over
  the whole page with autoscroll, the block menu opening on click;
- the `/` hint only on the empty line with the caret;
- `EditorTheme::reduce_motion` and `ui::pop_in`, the menus' and toolbar's
  entrance;
- scrolling for hosts: `page_scroll_handle`, `top_visible_block`,
  `scroll_to_block_index`, `focus_near`;
- theme tokens for the host's look: unframed tables (`table_framed`,
  `table_rule`, `table_cell_inset`, `table_min_column`), `list_item_gap`,
  `heading_gap_below`, `list_marker_color`, `quote_background`; table
  columns sized by their text and wide tables reaching into the margins;
  block rows no longer lose the gutter's width from the text column;
- `Features::highlight_colors`, for one plain highlight;
- the selection toolbar stays up while its menus are open, and a press on
  it no longer starts a new selection;
- undo and redo restore only the blocks that changed.
- moved into markview-markdown (2026-10-26), where it draws through markview's own renderer.
- table cells keep inline marks (grid.rs `CellCodec`, set by the host): a
  cell's source is read as text plus marks, drawn like a block's, kept on
  edits, toggled with the mark keys, and written back only once edited;
  columns are measured with the mono and bold runs as drawn;
- the divider sits in a band one text line tall taken from its margins, a
  press on a block with no text (divider, image) selects it whole, and a
  selected block keeps its handle showing;
- reading mode (`Editor::set_editable`, 2026-10-26): Preview is this same
  view with the caret, placeholders, gutter, menus and toolbars hidden and
  only selection and copy keys bound; no block is ever drawn another way, so
  switching modes or moving the caret re-draws nothing. Links emit
  `LinkClicked` (a click while reading, Ctrl+click while editing). Inline
  code is marked with `FontStyle::Oblique` so the patched input draws it in
  the mono font;
- list markers, task checkboxes, toggle chevrons and callouts drawn with the
  shared pieces in `render::markdown`, so both modes match;
- tables: left edge kept on the text column, growing right only (clear of
  `set_right_obstacle`), scrolling sideways past the comfortable column width;
  the block row reaches as far right as the table (`BlockContext::reach_right`)
  so its controls stay while hovering it; the add-column bar sits outside the
  frame.
- long documents (2026-10-28): a frame never lays out the whole document.
  Rows out of sight with unknown heights stand in at a guess and are
  measured a batch per frame, top down (`row_plan`, `MEASURE_BATCH`), with
  their syntax highlighting held off while out of sight; a scroll to a block
  waits until the rows above it are measured. Shown blocks are found in one
  pass (`visible_indices`) instead of one walk back per block.
- rows and widths (2026-10-29): only rows near the screen are laid out
  (`NEAR_ABOVE`/`NEAR_BELOW`, a tenth and a fifth of the viewport). A text
  block (paragraph, heading, list item, quote, code, callout, toggle, rule)
  out of sight stands in at a height worked out without layout: its wrapped
  rows counted with GPUI's line wrapper (`measure_rows`, no shaping) times
  its line height, plus what surrounded the text when it was last measured,
  or what surrounds that type's text (`chrome_hints`) if it never was
  (`row_extents`, `text_estimate`). It is measured exactly as it comes near,
  and `keep_anchor` keeps the row at the top of the view where it was while
  heights above it settle. Only rows that cannot be worked out (images,
  tables, diagrams, HTML) and were never measured are laid out out of sight,
  a table counting one per cell against `MEASURE_BATCH`; one measured at
  another width stands in at that height. So a new column width (the
  window, the sidebar, the reading width) lays out the rows on screen and
  nothing else: on a 1,300-block file one sidebar toggle went from 4 s of
  33–925 ms frames to 0.24 s of 16–24 ms frames, and opening it from 7.9 s
  to 1.4 s of main-thread CPU. The cost is a page height that is right to
  within a line here and there until the rows near it are drawn.
- per frame: `row_key` hashes a row's own text only (the width and type
  scale are `page_key`, hashed once); a block's text height comes from
  gpui-base's `laid_out_text_height` rather than measuring a range to the end
  of its text; the focused block and cell are found without walking every
  block and cell when the focus is not in the document; a block drawn for the
  first time takes the input fit its type learned (`fit_hints`), so it does
  not re-wrap a frame later.

## Markdown engine round (2026-10-29)

- Inline atoms (`atoms.rs`, scanned by `edit/inline.rs`): inline syntax with
  no mark (`$math$`, `\(..\)`, an inline image, `[^ref]`, an escape, an
  entity, `<kbd>`, a comment, an unknown tag, `:emoji:`) stays source text and
  is drawn as one inline token over it, the same in Preview and Edit. The
  caret steps over an atom whole; in Edit a click opens its source in place
  until the caret leaves. Bare URLs are links without a mark (`Block::links`).
  Table cells get the same atoms.
- Nesting: any block nests under a list item (`deepest_indent`); the reader
  maps an item's later paragraphs, code, quotes, tables and HTML to children
  at depth+1, and the writer indents them back under the item and keeps an
  ordered list's numbering going across them.
- Typing rules (`input_rules.rs`): skip inline code; `---` is a divider;
  `[text](url)` makes a link; a delimiter typed over a selection marks it; a
  URL pasted over a selection links it; one pasted line of Markdown arrives
  as marks; Backspace right after a conversion undoes it (`RuleUndo`). `$$ `
  and ```` ```math ```` make a math block, ```` ```mermaid ```` a diagram,
  `1) ` a numbered list; Ctrl+Enter ticks a to-do.
- `#anchor` links and footnote references scroll in the document
  (`edit::anchor_target`, GitHub heading slugs).
- spelling and grammar (2026-11-03, `spell.rs`): underlines in a decoration
  collection of each block's own, checked off the main thread a moment
  after typing stops, shown only while editing; the block input's
  right-click menu is the editor's (fixes, Add to dictionary, Ignore, then
  Cut, Copy, Paste, Select all), set with `Editor::context_menu`. Hooks:
  `NotionEditor::spell`, `spell_changed` in `document_changed` and
  `set_editable`, `spell::subscriptions` in `new`, `ContextMenu::new`.
