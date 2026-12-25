//! Grids of child text areas, which is what a table block is made of.
//!
//! A block owns one input. A table needs one per cell, so the editor keeps a
//! [`CellGrid`] beside any block whose spec asks for one, and hands it to the
//! spec at render time. markview: a cell keeps inline marks too, read from
//! and written back to its source through the host's [`CellCodec`].

use std::ops::Range;

use gpui_kit::component::input::{EditorState, InputEvent, TextDecoration, TextDecorationCollection};
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, Global, Pixels, SharedString, Subscription, Window, px};

use super::mark::{MarkKind, MarkList, diff_edit};

use super::fit::InputFit;
use super::theme::ActiveEditorTheme;

use super::block::{BlockContent, BlockId};
use super::view::NotionEditor;

/// markview: how a cell's stored source becomes text with marks, and back.
/// Without one, cells are plain text.
#[derive(Clone, Copy)]
pub struct CellCodec {
    pub decode: fn(&str) -> (String, MarkList),
    pub encode: fn(&str, &MarkList) -> String,
}

impl Global for CellCodec {}

/// One cell: a lightweight text/marks holder that lazily allocates its own
/// `EditorState` only when focused/edited.
pub struct Cell {
    state: Option<Entity<EditorState>>,
    text: String,
    shared_text: SharedString,
    /// What the document stores for the cell: its source as written until
    /// the cell is edited, then the text and marks written out again.
    source: String,
    marks: MarkList,
    decorations: Option<TextDecorationCollection>,
    /// Height the text in this cell needs, as the input lays it out.
    needed: Pixels,
    /// How much of its height this cell's input keeps for itself.
    fit: InputFit,
    _subscription: Option<Subscription>,
}

impl Cell {
    pub fn state(&self) -> Option<&Entity<EditorState>> {
        self.state.as_ref()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn shared_text(&self) -> SharedString {
        self.shared_text.clone()
    }

    /// What the document stores for this cell.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn marks(&self) -> &MarkList {
        &self.marks
    }

    /// Height the text in the cell needs, at least one row.
    pub fn text_height(&self) -> Pixels {
        self.needed
    }

    /// Height to give this cell's input so `text` pixels of text fit in it.
    pub fn height(&self, text: Pixels) -> Pixels {
        self.fit.height(text)
    }

    /// Height to give this cell's static (unfocused) rendering.
    pub fn fallback_height(&self, fallback: Pixels) -> Pixels {
        if self.needed > px(0.) {
            self.needed
        } else {
            fallback
        }
    }
}

/// Where a cell sits in its grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPosition {
    pub row: usize,
    pub column: usize,
}

impl CellPosition {
    pub fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

/// A rectangular grid of cells. The first row is the header row.
pub struct CellGrid {
    rows: Vec<Vec<Cell>>,
    /// Cached `(text_size_bits, framed, widths)` so `column_widths` does not
    /// re-shape every cell on every frame.
    cached_widths: std::cell::RefCell<Option<(u32, bool, Vec<(Pixels, Pixels)>)>>,
}

impl CellGrid {
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    pub fn columns(&self) -> usize {
        self.rows.first().map(Vec::len).unwrap_or(0)
    }

    pub fn cell(&self, at: CellPosition) -> Option<&Cell> {
        self.rows.get(at.row)?.get(at.column)
    }

    pub fn row(&self, row: usize) -> Option<&[Cell]> {
        self.rows.get(row).map(Vec::as_slice)
    }

    /// Return cached column widths when the table text size and framed mode
    /// match, otherwise compute them once and cache the result.
    pub(crate) fn cached_column_widths(
        &self,
        text_size: Pixels,
        framed: bool,
        compute: impl FnOnce() -> Vec<(Pixels, Pixels)>,
    ) -> Vec<(Pixels, Pixels)> {
        let key = (f32::from(text_size).to_bits(), framed);
        if let Some((k_size, k_framed, ref widths)) = *self.cached_widths.borrow()
            && k_size == key.0
            && k_framed == key.1
        {
            return widths.clone();
        }
        let widths = compute();
        *self.cached_widths.borrow_mut() = Some((key.0, key.1, widths.clone()));
        widths
    }

    /// Clear cached column widths after cell content, marks, or structure changes.
    pub(crate) fn invalidate_widths(&self) {
        self.cached_widths.borrow_mut().take();
    }

    /// Height the tallest text in a row needs; every cell in the row is laid
    /// out to it, so the row reads as one line of the table.
    pub fn row_text_height(&self, row: usize) -> Pixels {
        self.rows
            .get(row)
            .map(|cells| {
                cells
                    .iter()
                    .map(Cell::text_height)
                    .fold(px(0.), |tallest, height| tallest.max(height))
            })
            .unwrap_or(px(0.))
    }

    /// Height of the row's box, which the controls beside it match.
    pub fn row_height(&self, row: usize) -> Pixels {
        let text = self.row_text_height(row);
        self.rows
            .get(row)
            .map(|cells| {
                cells
                    .iter()
                    .map(|cell| cell.height(text))
                    .fold(px(0.), |tallest, height| tallest.max(height))
            })
            .unwrap_or(text)
    }

    /// Every position, reading order, which is what Tab walks.
    pub fn positions(&self) -> impl Iterator<Item = CellPosition> + '_ {
        self.rows.iter().enumerate().flat_map(|(row, cells)| {
            (0..cells.len()).map(move |column| CellPosition::new(row, column))
        })
    }

    /// The grid as a markdown table, header row included.
    pub fn to_markdown(&self) -> String {
        let mut lines = Vec::new();
        for (ix, row) in self.rows.iter().enumerate() {
            let cells: Vec<&str> = row.iter().map(|cell| cell.source()).collect();
            lines.push(format!("| {} |", cells.join(" | ")));
            if ix == 0 {
                let rule: Vec<&str> = row.iter().map(|_| "---").collect();
                lines.push(format!("| {} |", rule.join(" | ")));
            }
        }
        lines.join("\n")
    }
}

/// Cell text is kept on the block as one attribute so that undo, redo and
/// any host that stores `BlockContent` round-trip a table without knowing
/// anything about grids. Rows and cells are split by control characters no
/// keyboard produces.
const ROW_SEPARATOR: char = '\u{1e}';
const CELL_SEPARATOR: char = '\u{1f}';
const CELLS_ATTRIBUTE: &str = "cells";

/// markview: a block attribute holding one value per column, separated by
/// `|`, that column inserts and removals keep in step with the columns (a
/// host keeps per-column data there, such as alignment).
pub const COLUMNS_ATTRIBUTE: &str = "columns";

/// What a table starts as when nothing says otherwise.
const DEFAULT_ROWS: usize = 3;
const DEFAULT_COLUMNS: usize = 3;

impl NotionEditor {
    /// The grid beside a block, if it has one.
    pub fn grid(&self, block: BlockId) -> Option<&CellGrid> {
        self.grids.get(&block)
    }

    /// Give a block a fresh grid, replacing any it already had.
    pub(crate) fn create_grid(
        &mut self,
        block: BlockId,
        rows: usize,
        columns: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = vec![vec![String::new(); columns]; rows];
        self.build_grid(block, text, window, cx);
    }

    /// Build the grid a block's `cells` attribute describes, which is how a
    /// table survives undo, redo and reloading a document.
    pub(crate) fn restore_grid(
        &mut self,
        block: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stored = self
            .block(block)
            .and_then(|block| block.attrs.extra(CELLS_ATTRIBUTE).cloned());
        let text = match stored {
            Some(stored) => decode_cells(&stored),
            None => vec![vec![String::new(); DEFAULT_COLUMNS]; DEFAULT_ROWS],
        };
        self.build_grid(block, text, window, cx);
    }

    fn build_grid(
        &mut self,
        block: BlockId,
        text: Vec<Vec<String>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let codec = cx.try_global::<CellCodec>().copied();
        let theme = cx.editor_theme().clone();
        let fallback_line_height = theme.table_text_size * theme.table_line_height;
        let mut grid = CellGrid {
            rows: Vec::with_capacity(text.len()),
            cached_widths: std::cell::RefCell::new(None),
        };
        for cells in &text {
            let mut built = Vec::with_capacity(cells.len());
            for source in cells {
                let (decoded_text, marks) = if source.is_empty() {
                    (String::new(), MarkList::new())
                } else {
                    match codec {
                        Some(codec) => (codec.decode)(source),
                        None => (source.clone(), MarkList::new()),
                    }
                };
                let lines = decoded_text.lines().count().max(1);
                let shared_text = SharedString::from(decoded_text.clone());
                built.push(Cell {
                    state: None,
                    text: decoded_text,
                    shared_text,
                    source: source.clone(),
                    marks,
                    decorations: None,
                    needed: fallback_line_height * lines as f32,
                    fit: InputFit::new(&theme),
                    _subscription: None,
                });
            }
            grid.rows.push(built);
        }
        self.grids.insert(block, grid);
        self.store_cells(block, cx);
        cx.notify();
    }

    /// Copy the grid's text back onto the block, where the document keeps it.
    fn store_cells(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(grid) = self.grids.get(&block) else {
            return;
        };
        let encoded = encode_cells(grid);
        if let Some(block) = self.block_mut(block) {
            block.attrs.set_extra(CELLS_ATTRIBUTE, encoded);
        }
        cx.notify();
    }

    /// Keep the per-column attribute in step with a column change.
    fn shift_column_attribute(&mut self, block: BlockId, change: impl FnOnce(&mut Vec<String>)) {
        let Some(block) = self.block_mut(block) else { return };
        let Some(stored) = block.attrs.extra(COLUMNS_ATTRIBUTE) else { return };
        let mut values: Vec<String> = stored.split('|').map(str::to_string).collect();
        change(&mut values);
        block.attrs.set_extra(COLUMNS_ATTRIBUTE, values.join("|"));
    }

    fn make_empty_cell(&self, cx: &App) -> Cell {
        let theme = cx.editor_theme();
        let fallback_line_height = theme.table_text_size * theme.table_line_height;
        Cell {
            state: None,
            text: String::new(),
            shared_text: SharedString::default(),
            source: String::new(),
            marks: MarkList::new(),
            decorations: None,
            needed: fallback_line_height,
            fit: InputFit::new(theme),
            _subscription: None,
        }
    }

    /// Lazily mount an `EditorState` for a cell only when it is focused/edited.
    pub(crate) fn ensure_cell_state(
        &mut self,
        block: BlockId,
        at: CellPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorState>> {
        if let Some(existing) = self
            .grids
            .get(&block)
            .and_then(|grid| grid.cell(at))
            .and_then(|cell| cell.state.clone())
        {
            return Some(existing);
        }
        let readonly = !self.editable;
        let initial_text = self
            .grids
            .get(&block)
            .and_then(|grid| grid.cell(at))
            .map(|cell| cell.text.clone())?;
        let state = cx.new(|cx| {
            let mut state = super::fit::document_text_state(window, cx);
            state.set_readonly(readonly, cx);
            if !initial_text.is_empty() {
                state.set_value(initial_text, window, cx);
            }
            state
        });
        super::atoms::present(&state, None, self.atom_base.clone(), cx);
        let subscription = cx.subscribe_in(&state, window, move |this: &mut Self, state, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                this.set_cell_mirror(block, at, text, cx);
            }
        });
        let Some(cell) = self
            .grids
            .get_mut(&block)
            .and_then(|grid| grid.rows.get_mut(at.row))
            .and_then(|row| row.get_mut(at.column))
        else {
            return None;
        };
        cell.state = Some(state.clone());
        cell._subscription = Some(subscription);
        paint_cell_marks(cell, cx);
        Some(state)
    }

    /// Unmount an inactive cell's `EditorState` so at most the focused cell
    /// keeps a heavy editor entity in memory.
    fn release_cell_state(&mut self, block: BlockId, at: CellPosition) {
        if let Some(cell) = self
            .grids
            .get_mut(&block)
            .and_then(|grid| grid.rows.get_mut(at.row))
            .and_then(|row| row.get_mut(at.column))
        {
            cell.state = None;
            cell.decorations = None;
            cell._subscription = None;
        }
    }

    /// Measure what mounted cell inputs did with the height they were given,
    /// the way blocks are measured, so a cell never scrolls inside itself.
    pub(crate) fn sync_cell_insets(&mut self, cx: &mut Context<Self>) {
        let theme = cx.editor_theme().clone();
        let fallback_line_height = theme.table_text_size * theme.table_line_height;
        // markview: tables standing in out of sight did not lay out.
        let placeheld = &self.placeheld;
        let mut to_reset: Vec<(Entity<EditorState>, Pixels)> = Vec::new();
        for (id, grid) in self.grids.iter_mut() {
            if placeheld.contains(id) {
                continue;
            }
            // Fast path: skip grids with zero mounted EditorState entities.
            let mut active_rows: Vec<(usize, usize)> = Vec::new();
            for (r, row) in grid.rows.iter_mut().enumerate() {
                for (c, cell) in row.iter_mut().enumerate() {
                    if let Some(ref state) = cell.state {
                        cell.needed = super::fit::text_height(state, fallback_line_height, cx);
                        active_rows.push((r, c));
                    }
                }
            }
            if active_rows.is_empty() {
                continue;
            }
            for (r, c) in active_rows {
                let target = grid.row_text_height(r);
                let cell = &mut grid.rows[r][c];
                if let Some(ref state) = cell.state {
                    let area = state.read(cx).text_bounds().map(|bounds| bounds.size.height);
                    if let Some(area) = area {
                        cell.fit.observe(target, area, &theme);
                    }
                    to_reset.push((state.clone(), target));
                }
            }
        }
        for (state, needed) in to_reset {
            super::fit::reset_scroll_when_text_fits(&state, needed, cx);
        }
    }

    /// Whether every mounted cell of a table holds all of its text.
    pub fn cells_fit_their_text(&self, block: BlockId, cx: &App) -> bool {
        let Some(grid) = self.grids.get(&block) else {
            return true;
        };
        grid.positions().all(|at| {
            let Some(cell) = grid.cell(at) else {
                return true;
            };
            let Some(state) = cell.state.as_ref() else {
                return true;
            };
            let area = state
                .read(cx)
                .text_bounds()
                .map(|bounds| bounds.size.height);
            InputFit::fits(grid.row_text_height(at.row), area)
        })
    }

    /// What a cell's input did with its height: text needed, text area it
    /// got, its line height, and how far it scrolled.
    pub fn cell_metrics(
        &self,
        block: BlockId,
        at: CellPosition,
        cx: &App,
    ) -> Option<(f32, f32, f32, f32)> {
        let grid = self.grids.get(&block)?;
        let cell = grid.cell(at)?;
        let state = cell.state.as_ref()?.read(cx);
        Some((
            f32::from(grid.row_text_height(at.row)),
            f32::from(
                state
                    .text_bounds()
                    .map(|bounds| bounds.size.height)
                    .unwrap_or_default(),
            ),
            f32::from(state.line_height().unwrap_or_default()),
            f32::from(state.scroll_offset().y),
        ))
    }

    /// How far a cell's input has scrolled inside itself; zero is the point.
    pub fn cell_scroll_offset(&self, block: BlockId, at: CellPosition, cx: &App) -> Option<f32> {
        let cell = self.grids.get(&block)?.cell(at)?;
        let state = cell.state.as_ref()?;
        Some(f32::from(state.read(cx).scroll_offset().y))
    }

    fn set_cell_mirror(&mut self, block: BlockId, at: CellPosition, text: String, cx: &mut Context<Self>) {
        let Some(grid) = self.grids.get_mut(&block) else {
            return;
        };
        let Some(cell) = grid.rows.get_mut(at.row).and_then(|row| row.get_mut(at.column)) else {
            return;
        };
        if cell.text == text {
            return;
        }
        // markview: typing in a cell is a step in the document's history,
        // like typing in a block; without it Ctrl+Z in a cell jumped back
        // past everything typed there. Recorded before the mirror moves, so
        // the step holds the cell as it was.
        self.record(super::history::Step::Typing, cx);
        let Some(grid) = self.grids.get_mut(&block) else {
            return;
        };
        grid.invalidate_widths();
        let Some(cell) = grid.rows.get_mut(at.row).and_then(|row| row.get_mut(at.column)) else {
            return;
        };
        // Marks follow the edit, and typed text takes the marks it was typed
        // inside, as in a block.
        if let Some(edit) = diff_edit(&cell.text, &text) {
            let at = edit.range.start..edit.range.start;
            let inherited: Vec<MarkKind> =
                cell.marks.active(&at).into_iter().filter(MarkKind::is_inclusive).collect();
            cell.marks.remap(&edit);
            if edit.new_len > 0 {
                let range = edit.range.start..edit.range.start + edit.new_len;
                for kind in inherited {
                    cell.marks.add(kind, range.clone());
                }
            }
        }
        cell.marks.clamp(text.len());
        cell.shared_text = SharedString::from(text.clone());
        cell.text = text;
        reencode(cell, cx);
        paint_cell_marks(cell, cx);
        self.store_cells(block, cx);
        // markview: a host saves on this; upstream never sent it for tables.
        self.document_changed(cx);
    }

    /// markview: toggle a mark over the selection in the focused cell.
    /// `false` when no cell has the caret.
    pub(crate) fn toggle_cell_mark(&mut self, kind: MarkKind, cx: &mut Context<Self>) -> bool {
        let Some((block, at)) = self.focused_cell else { return false };
        let Some(grid) = self.grids.get_mut(&block) else {
            return false;
        };
        let Some(cell) = grid.rows.get_mut(at.row).and_then(|row| row.get_mut(at.column)) else {
            return false;
        };
        let Some(state) = cell.state.as_ref() else {
            return false;
        };
        let range: Range<usize> = state.read(cx).selected_range();
        if range.is_empty() {
            return true;
        }
        cell.marks.toggle(kind, range);
        reencode(cell, cx);
        paint_cell_marks(cell, cx);
        grid.invalidate_widths();
        self.store_cells(block, cx);
        self.document_changed(cx);
        true
    }

    /// markview: the focused cell's text input and the text selected in
    /// it, when a cell has the caret and some of its text is selected.
    pub(crate) fn cell_selection(&self, cx: &App) -> Option<(Entity<EditorState>, Range<usize>)> {
        let (block, at) = self.focused_cell?;
        let cell = self.grids.get(&block)?.cell(at)?;
        let state = cell.state.as_ref()?;
        let range = state.read(cx).selected_range();
        (!range.is_empty()).then(|| (state.clone(), range))
    }

    /// markview: whether the selection in the focused cell carries `kind`.
    pub(crate) fn cell_mark_active(&self, kind: &MarkKind, cx: &App) -> Option<bool> {
        let (block, at) = self.focused_cell?;
        let cell = self.grids.get(&block)?.cell(at)?;
        let state = cell.state.as_ref()?;
        Some(cell.marks.has(kind, &state.read(cx).selected_range()))
    }

    /// markview: repaint every mounted cell's marks, after the theme changed.
    pub(crate) fn repaint_cell_marks(&mut self, cx: &mut Context<Self>) {
        let mut grids = std::mem::take(&mut self.grids);
        for grid in grids.values_mut() {
            grid.invalidate_widths();
            for cell in grid.rows.iter_mut().flatten() {
                if cell.state.is_some() {
                    paint_cell_marks(cell, cx);
                }
            }
        }
        self.grids = grids;
    }

    /// Put text in a cell, keeping the mirror the editor measures from and
    /// the document's copy of the table in step — what a host loading a
    /// document calls.
    pub fn set_cell_text(
        &mut self,
        block: BlockId,
        at: CellPosition,
        text: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        let state = self
            .grids
            .get(&block)
            .and_then(|grid| grid.cell(at))
            .and_then(|cell| cell.state.clone());
        if let Some(state) = state {
            state.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        }
        self.set_cell_mirror(block, at, text, cx);
    }

    /// Put the caret in a cell, lazily mounting its `EditorState` and
    /// releasing any previously focused cell's `EditorState`.
    pub fn focus_cell(
        &mut self,
        block: BlockId,
        at: CellPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.focused_cell
            && prev != (block, at)
        {
            self.release_cell_state(prev.0, prev.1);
        }
        let Some(state) = self.ensure_cell_state(block, at, window, cx) else {
            return;
        };
        self.clear_block_selection(cx);
        // Through the state, not the handle: focusing the state also starts
        // the blink cursor, which is what paints the caret.
        state.update(cx, |state, cx| state.focus(window, cx));
        self.focused_cell = Some((block, at));
        cx.notify();
    }

    /// Which cell has the caret, refreshed from the window every frame.
    pub fn focused_cell(&self) -> Option<(BlockId, CellPosition)> {
        self.focused_cell
    }

    /// Track which cell the window is focused on. `in_a_block` says a block's
    /// own input holds the caret, which is what takes it out of the table.
    pub(crate) fn refresh_focused_cell(
        &mut self,
        in_a_block: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // markview: the caret is in a block, or not in this document at
        // all: no cell has it, and the (many) cells need not be asked.
        let elsewhere = in_a_block || !self.focus_handle.contains_focused(window, cx);
        let found = if elsewhere {
            None
        } else if let Some((block, at)) = self.focused_cell
            && self
                .grids
                .get(&block)
                .and_then(|g| g.cell(at))
                .and_then(|c| c.state.as_ref())
                .is_some_and(|s| s.focus_handle(cx).is_focused(window))
        {
            Some((block, at))
        } else {
            self.grids.iter().find_map(|(block, grid)| {
                grid.positions().find_map(|at| {
                    let cell = grid.cell(at)?;
                    let state = cell.state.as_ref()?;
                    state
                        .focus_handle(cx)
                        .is_focused(window)
                        .then_some((*block, at))
                })
            })
        };
        match found {
            Some(found) => self.focused_cell = Some(found),
            // Nothing in a grid holds the caret. A popover that was opened
            // from a cell keeps it; anything else means the caret left.
            None if self.link_editor_is_open() || self.comment_draft_is_open() => {}
            None if in_a_block || self.has_block_selection() => self.focused_cell = None,
            None => self.focused_cell = None,
        }
    }

    /// Add a row under `row`, or at the end when it is the last one.
    pub fn insert_row(
        &mut self,
        block: BlockId,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = self.grids.get(&block).map(CellGrid::columns).unwrap_or(0);
        if columns == 0 {
            return;
        }
        let at = (row + 1).min(self.grids.get(&block).map(CellGrid::rows).unwrap_or(0));
        let cells: Vec<Cell> = (0..columns).map(|_| self.make_empty_cell(cx)).collect();
        if let Some(grid) = self.grids.get_mut(&block) {
            grid.rows.insert(at, cells);
            grid.invalidate_widths();
        }
        self.rebind_cells(block, window, cx);
        self.store_cells(block, cx);
        self.document_changed(cx);
        cx.notify();
    }

    /// Add a column to the right of `column`.
    pub fn insert_column(
        &mut self,
        block: BlockId,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.grids.get(&block).map(CellGrid::rows).unwrap_or(0);
        let columns = self.grids.get(&block).map(CellGrid::columns).unwrap_or(0);
        if rows == 0 {
            return;
        }
        let at = (column + 1).min(columns);
        for row in 0..rows {
            let cell = self.make_empty_cell(cx);
            if let Some(grid) = self.grids.get_mut(&block) {
                grid.rows[row].insert(at, cell);
            }
        }
        if let Some(grid) = self.grids.get(&block) {
            grid.invalidate_widths();
        }
        self.shift_column_attribute(block, |values| {
            if at <= values.len() {
                values.insert(at, String::new());
            }
        });
        self.rebind_cells(block, window, cx);
        self.store_cells(block, cx);
        self.document_changed(cx);
        cx.notify();
    }

    /// Take a row out; the header row stays unless it is the only one left.
    pub fn remove_row(
        &mut self,
        block: BlockId,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(grid) = self.grids.get_mut(&block) else {
            return;
        };
        if grid.rows.len() <= 1 || row >= grid.rows.len() {
            return;
        }
        grid.rows.remove(row);
        grid.invalidate_widths();
        self.rebind_cells(block, window, cx);
        self.store_cells(block, cx);
        self.document_changed(cx);
        cx.notify();
    }

    pub fn remove_column(
        &mut self,
        block: BlockId,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(grid) = self.grids.get_mut(&block) else {
            return;
        };
        if grid.columns() <= 1 {
            return;
        }
        for row in &mut grid.rows {
            if column < row.len() {
                row.remove(column);
            }
        }
        grid.invalidate_widths();
        self.shift_column_attribute(block, |values| {
            if column < values.len() {
                values.remove(column);
            }
        });
        self.rebind_cells(block, window, cx);
        self.store_cells(block, cx);
        self.document_changed(cx);
        cx.notify();
    }

    /// Cell subscriptions carry their own position, so any insert or removal
    /// re-subscribes mounted cells to keep those positions true.
    fn rebind_cells(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut grid) = self.grids.remove(&block) else { return };
        let states: Vec<Vec<Cell>> = std::mem::take(&mut grid.rows);

        let mut rows = Vec::with_capacity(states.len());
        for (row, cells) in states.into_iter().enumerate() {
            let mut rebound = Vec::with_capacity(cells.len());
            for (column, cell) in cells.into_iter().enumerate() {
                let at = CellPosition::new(row, column);
                let subscription = cell.state.as_ref().map(|state| {
                    cx.subscribe_in(
                        state,
                        window,
                        move |this: &mut Self, state, event, _window, cx| {
                            if matches!(event, InputEvent::Change) {
                                let text = state.read(cx).value().to_string();
                                this.set_cell_mirror(block, at, text, cx);
                            }
                        },
                    )
                });
                // The input entity survives the rebuild, so what it taught us
                // about its inset survives with it.
                rebound.push(Cell { _subscription: subscription, ..cell });
            }
            rows.push(rebound);
        }
        self.grids.insert(
            block,
            CellGrid {
                rows,
                cached_widths: std::cell::RefCell::new(None),
            },
        );
    }

    /// Move the caret one cell forward or back, adding a row when Tab runs off
    /// the end of the table, the way Tiptap's `goToNextCell` does.
    pub fn move_cell(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((block, at)) = self.focused_cell else {
            return false;
        };
        let Some(grid) = self.grids.get(&block) else {
            return false;
        };
        let (rows, columns) = (grid.rows(), grid.columns());
        if columns == 0 {
            return false;
        }

        let flat = at.row * columns + at.column;
        let next = flat as isize + delta;
        if next < 0 {
            return false;
        }
        let next = next as usize;
        if next >= rows * columns {
            let last = rows.saturating_sub(1);
            self.insert_row(block, last, window, cx);
            self.focus_cell(block, CellPosition::new(last + 1, 0), window, cx);
            return true;
        }
        self.focus_cell(
            block,
            CellPosition::new(next / columns, next % columns),
            window,
            cx,
        );
        true
    }

    /// Row and column edits aimed at whichever cell has the caret, which is
    /// what the block menu's Table entries call.
    pub fn insert_row_at_caret(
        &mut self,
        below: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((block, at)) = self.focused_cell else {
            return;
        };
        let row = if below { at.row } else { at.row.saturating_sub(1) };
        // Inserting "above" the header row still lands under it: the header
        // is part of the table's shape, not a row to push down.
        self.insert_row(block, row, window, cx);
    }

    pub fn insert_column_at_caret(
        &mut self,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((block, at)) = self.focused_cell else {
            return;
        };
        let column = if right {
            at.column
        } else {
            at.column.saturating_sub(1)
        };
        self.insert_column(block, column, window, cx);
    }

    pub fn delete_row_at_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((block, at)) = self.focused_cell else {
            return;
        };
        self.remove_row(block, at.row, window, cx);
    }

    pub fn delete_column_at_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((block, at)) = self.focused_cell else {
            return;
        };
        self.remove_column(block, at.column, window, cx);
    }

    /// Markdown for a table block.
    #[allow(dead_code)] // markview: the clipboard writes through the file's serializer.
    pub(crate) fn grid_markdown(&self, block: BlockId) -> Option<String> {
        self.grids.get(&block).map(CellGrid::to_markdown)
    }
}

/// The block a document carries for a table of `rows`.
///
/// Cell text travels on the block like any other attribute, so a table needs
/// nothing but [`BlockContent`] to be loaded, copied, undone or stored.
pub fn table_content(rows: &[&[&str]]) -> BlockContent {
    let cells = rows
        .iter()
        .map(|row| row.join(&CELL_SEPARATOR.to_string()))
        .collect::<Vec<_>>()
        .join(&ROW_SEPARATOR.to_string());

    let mut attrs = super::block::BlockAttrs::default();
    attrs.set_extra(CELLS_ATTRIBUTE, cells);
    BlockContent::new(super::block::types::TABLE, String::new()).with_attrs(attrs)
}

/// Write an edited cell's text and marks back out as its source.
fn reencode(cell: &mut Cell, cx: &App) {
    cell.source = match cx.try_global::<CellCodec>() {
        Some(codec) => (codec.encode)(&cell.text, &cell.marks),
        None => cell.text.clone(),
    };
}

/// Push a cell's marks into its input's decoration layer.
fn paint_cell_marks(cell: &mut Cell, cx: &mut App) {
    let Some(state) = cell.state.clone() else {
        return;
    };
    // markview: a cell's inline atoms and bare links, as a block's.
    let mut marks = cell.marks.clone();
    if let Some(atoms) = super::atoms::InlineAtoms::of(cx) {
        let scan = (atoms.scan)(&cell.text, &cell.marks);
        for (range, url) in scan.links {
            marks.add(MarkKind::Link(url), range);
        }
        state.update(cx, |state, cx| {
            if state.set_derived_tokens(scan.tokens) {
                cx.notify();
            }
        });
    }
    let decorations: Vec<_> = marks
        .runs()
        .into_iter()
        .map(|(range, kinds)| TextDecoration::new(range, super::view::highlight_style(&kinds, cx)))
        .collect();
    if decorations.is_empty() && cell.decorations.is_none() {
        return;
    }
    let collection = match cell.decorations.clone() {
        Some(collection) => collection,
        None => {
            let collection = state.update(cx, |state, cx| state.create_decorations_collection(Vec::new(), cx));
            cell.decorations = Some(collection.clone());
            collection
        }
    };
    collection.set(decorations, cx);
}

fn encode_cells(grid: &CellGrid) -> String {
    grid.rows
        .iter()
        .map(|row| {
            row.iter()
                .map(Cell::source)
                .collect::<Vec<_>>()
                .join(&CELL_SEPARATOR.to_string())
        })
        .collect::<Vec<_>>()
        .join(&ROW_SEPARATOR.to_string())
}

fn decode_cells(stored: &str) -> Vec<Vec<String>> {
    let rows: Vec<Vec<String>> = stored
        .split(ROW_SEPARATOR)
        .map(|row| {
            row.split(CELL_SEPARATOR)
                .map(ToString::to_string)
                .collect()
        })
        .collect();
    if rows.is_empty() || rows.iter().all(Vec::is_empty) {
        return vec![vec![String::new(); DEFAULT_COLUMNS]; DEFAULT_ROWS];
    }
    rows
}
