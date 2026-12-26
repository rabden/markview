//! markview: selecting a block of table cells, the way a spreadsheet does.
//!
//! Each table cell is its own text input, so a drag that starts in one cell
//! used to stay in it. Now, once a drag leaves the cell it started in for
//! another cell of the same table, the selection becomes the rectangle of
//! cells between the two (whole rows and columns included), drawn as a wash
//! over the cells. Shift+click in a table extends from the cell with the
//! caret. Copy puts the cells on the clipboard as tab-separated rows, which
//! spreadsheets paste as cells and text editors as plain lines; in Edit,
//! Delete and Backspace empty the cells and Cut does both.

use std::ops::Range;

use gpui_kit::{
    AnyElement, Bounds, ClipboardItem, Context, IntoElement as _, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Styled as _, Window, canvas,
};

use super::block::BlockId;
use super::grid::{CellGrid, CellPosition};
use super::history::Step;
use super::view::NotionEditor;

/// Cells selected by a drag: every cell between `anchor` (where the press
/// was) and `head` (where the pointer is), corners included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellRange {
    pub block: BlockId,
    pub anchor: CellPosition,
    pub head: CellPosition,
    /// The anchor cell's text selection once the drag ended. When it moves
    /// (typing, arrows, a click) the cell range has given way to the caret.
    pub(crate) settled: Option<Range<usize>>,
}

impl CellRange {
    /// First and last row, first and last column.
    pub fn span(&self) -> (Range<usize>, Range<usize>) {
        span(self.anchor, self.head)
    }

    pub fn contains(&self, at: CellPosition) -> bool {
        contains(self.anchor, self.head, at)
    }
}

/// The rows and columns (end-exclusive) a rectangle with these corners covers.
pub fn span(a: CellPosition, b: CellPosition) -> (Range<usize>, Range<usize>) {
    (
        a.row.min(b.row)..a.row.max(b.row) + 1,
        a.column.min(b.column)..a.column.max(b.column) + 1,
    )
}

pub fn contains(a: CellPosition, b: CellPosition, at: CellPosition) -> bool {
    let (rows, columns) = span(a, b);
    rows.contains(&at.row) && columns.contains(&at.column)
}

/// Which of `ranges` (in order, each `start..end`) a coordinate falls in;
/// between two, or past either end, the nearest one.
pub fn nearest_index(ranges: &[(f32, f32)], v: f32) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for (ix, &(start, end)) in ranges.iter().enumerate() {
        let distance = if v < start {
            start - v
        } else if v >= end {
            v - end
        } else {
            return Some(ix);
        };
        if best.is_none_or(|(d, _)| distance < d) {
            best = Some((distance, ix));
        }
    }
    best.map(|(_, ix)| ix)
}

/// The cells' text as tab-separated rows, as spreadsheets copy them. A tab
/// or line break inside a cell becomes a space so the shape survives.
pub fn cells_as_tsv(grid: &CellGrid, rows: Range<usize>, columns: Range<usize>) -> String {
    let mut out = String::new();
    for row in rows {
        if !out.is_empty() {
            out.push('\n');
        }
        let line: Vec<String> = columns
            .clone()
            .map(|column| {
                grid.cell(CellPosition::new(row, column))
                    .map(|cell| cell.text().replace(['\t', '\n', '\r'], " "))
                    .unwrap_or_default()
            })
            .collect();
        out.push_str(&line.join("\t"));
    }
    out
}

impl NotionEditor {
    /// The cell of grid `block` under `position`: the one it is in, else the
    /// nearest row and column, so a drag past the table's edge keeps its
    /// last row or column. `None` until the table has been drawn.
    pub(crate) fn cell_at(&self, block: BlockId, position: Point<Pixels>) -> Option<CellPosition> {
        let grid = self.grids.get(&block)?;
        let bounds = |at: CellPosition| self.cell_bounds.get(&(block, at)).copied();
        let rows: Vec<(f32, f32)> = (0..grid.rows())
            .map(|row| bounds(CellPosition::new(row, 0)).map(|b| (f32::from(b.top()), f32::from(b.bottom()))))
            .collect::<Option<_>>()?;
        let columns: Vec<(f32, f32)> = (0..grid.columns())
            .map(|column| {
                bounds(CellPosition::new(0, column)).map(|b| (f32::from(b.left()), f32::from(b.right())))
            })
            .collect::<Option<_>>()?;
        Some(CellPosition::new(
            nearest_index(&rows, f32::from(position.y))?,
            nearest_index(&columns, f32::from(position.x))?,
        ))
    }

    /// The cell of grid `block` a press at `position` is inside, if any; a
    /// press on the table's controls is in none.
    pub(crate) fn cell_under(&self, block: BlockId, position: Point<Pixels>) -> Option<CellPosition> {
        let grid = self.grids.get(&block)?;
        grid.positions().find(|at| {
            self.cell_bounds.get(&(block, *at)).is_some_and(|bounds| bounds.contains(&position))
        })
    }

    pub fn cell_range(&self) -> Option<&CellRange> {
        self.cell_range.as_ref()
    }

    pub(crate) fn clear_cell_range(&mut self, cx: &mut Context<Self>) {
        if self.cell_range.take().is_some() {
            cx.notify();
        }
    }

    /// Select the cells between `anchor` and `head` in grid `block`.
    pub fn select_cells(
        &mut self,
        block: BlockId,
        anchor: CellPosition,
        head: CellPosition,
        cx: &mut Context<Self>,
    ) {
        let range = CellRange { block, anchor, head, settled: None };
        if self.cell_range.as_ref() != Some(&range) {
            self.cell_range = Some(range);
            cx.notify();
        }
    }

    /// A press in a table: remember the cell, and with Shift, select from
    /// the cell with the caret to it. `true` when the press was taken.
    pub(crate) fn cell_press_down(
        &mut self,
        block: BlockId,
        position: Point<Pixels>,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.clear_cell_range(cx);
        self.cell_press = None;
        let Some(at) = self.cell_under(block, position) else {
            return false;
        };
        self.cell_press = Some((block, at));
        if shift
            && let Some((focused_block, focused)) = self.focused_cell
            && focused_block == block
            && focused != at
        {
            self.select_cells(block, focused, at, cx);
            self.collapse_cell_text(block, focused, cx);
            self.settle_cell_range(window, cx);
            return true;
        }
        false
    }

    /// A drag inside the grid block it started in. `true` while it selects
    /// cells, `false` while it stays in its first cell, where the cell's own
    /// text selection is in charge.
    pub(crate) fn cell_drag(&mut self, block: BlockId, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((pressed_block, anchor)) = self.cell_press else {
            return false;
        };
        if pressed_block != block {
            return false;
        }
        let Some(head) = self.cell_at(block, position) else {
            return false;
        };
        if head == anchor {
            // Back in the cell it started in: its own text selection again.
            self.clear_cell_range(cx);
            return false;
        }
        self.select_cells(block, anchor, head, cx);
        self.collapse_cell_text(block, anchor, cx);
        true
    }

    /// The anchor cell's input keeps extending its own text selection as the
    /// pointer moves; while cells are selected it shows none, only a caret
    /// where the press was.
    fn collapse_cell_text(&mut self, block: BlockId, at: CellPosition, cx: &mut Context<Self>) {
        let Some(state) = self
            .grids
            .get(&block)
            .and_then(|grid| grid.cell(at))
            .and_then(|cell| cell.state().cloned())
        else {
            return;
        };
        state.update(cx, |state, cx| {
            let range = state.selected_range();
            if range.is_empty() {
                return;
            }
            let anchor = if state.cursor() == range.end { range.start } else { range.end };
            state.set_selected_range(anchor..anchor, cx);
        });
    }

    /// The drag is over: remember the anchor cell's caret, so moving it
    /// later lets the cell range go.
    pub(crate) fn settle_cell_range(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.cell_range.as_ref() else { return };
        let Some(state) = self
            .grids
            .get(&range.block)
            .and_then(|grid| grid.cell(range.anchor))
            .and_then(|cell| cell.state().cloned())
        else {
            self.cell_range = None;
            return;
        };
        let caret = state.read(cx).selected_range();
        if let Some(range) = self.cell_range.as_mut() {
            range.settled = Some(caret);
        }
    }

    /// Run every frame: a settled cell range lasts while the caret stays
    /// where the drag left it, in the cell it started in.
    pub(crate) fn keep_cell_range(&mut self, cx: &mut Context<Self>) {
        let Some(range) = self.cell_range.as_ref() else { return };
        let Some(settled) = range.settled.clone() else { return };
        let grid = self.grids.get(&range.block);
        let still = grid.is_some_and(|grid| {
            let (rows, columns) = range.span();
            rows.end <= grid.rows() && columns.end <= grid.columns()
        }) && self.focused_cell == Some((range.block, range.anchor))
            && grid
                .and_then(|grid| grid.cell(range.anchor))
                .and_then(|cell| cell.state())
                .is_some_and(|state| state.read(cx).selected_range() == settled);
        if !still {
            self.cell_range = None;
        }
    }

    /// The selected cells as tab-separated rows.
    pub fn selected_cells_text(&self) -> Option<String> {
        let range = self.cell_range.as_ref()?;
        let grid = self.grids.get(&range.block)?;
        let (rows, columns) = range.span();
        Some(cells_as_tsv(grid, rows, columns))
    }

    /// Copy the selected cells. `false` when no cells are selected.
    pub(crate) fn copy_selected_cells(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_cells_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /// Empty the selected cells, as one step to undo. `false` when no cells
    /// are selected.
    pub(crate) fn clear_selected_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(range) = self.cell_range.clone() else {
            return false;
        };
        let Some(grid) = self.grids.get(&range.block) else {
            return false;
        };
        let (rows, columns) = range.span();
        let filled: Vec<CellPosition> = rows
            .flat_map(|row| columns.clone().map(move |column| CellPosition::new(row, column)))
            .filter(|at| grid.cell(*at).is_some_and(|cell| !cell.text().is_empty()))
            .collect();
        if !filled.is_empty() {
            self.record(Step::Structural, cx);
            self.while_not_recording(|this| {
                for at in filled {
                    this.set_cell_text(range.block, at, "", window, cx);
                }
            });
        }
        // The anchor cell's caret moved with its text; the range stays.
        self.settle_cell_range(window, cx);
        cx.notify();
        true
    }

    /// An invisible layer the size of the editor that follows a drag once it
    /// leaves the editor: over the top bar, or out of the window. Inside,
    /// the editor's own handlers have it.
    pub(crate) fn drag_follower(&self, cx: &mut Context<Self>) -> AnyElement {
        let editor = cx.entity().downgrade();
        let shared = self.editor_bounds.clone();
        canvas(
            move |bounds, _, _| shared.set(bounds),
            move |bounds: Bounds<Pixels>, _, window, _| {
                let moves = editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() || bounds.contains(&event.position) {
                        return;
                    }
                    let _ = moves.update(cx, |this, cx| this.on_page_mouse_move(event, window, cx));
                });
                let ups = editor;
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if !phase.bubble() || bounds.contains(&event.position) {
                        return;
                    }
                    let _ = ups.update(cx, |this, cx| this.on_page_mouse_up(event, window, cx));
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

/// Whether a table cell `at` is drawn selected.
pub fn cell_is_selected(range: Option<(CellPosition, CellPosition)>, at: CellPosition) -> bool {
    range.is_some_and(|(a, b)| contains(a, b, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_covers_the_rectangle_either_way() {
        let a = CellPosition::new(3, 1);
        let b = CellPosition::new(1, 2);
        assert_eq!(span(a, b), (1..4, 1..3));
        assert_eq!(span(b, a), (1..4, 1..3));
        assert!(contains(a, b, CellPosition::new(2, 2)));
        assert!(!contains(a, b, CellPosition::new(0, 1)));
        assert!(!contains(a, b, CellPosition::new(2, 0)));
    }

    #[test]
    fn nearest_index_inside_between_and_past() {
        let ranges = [(0., 10.), (11., 20.), (21., 30.)];
        assert_eq!(nearest_index(&ranges, 5.), Some(0));
        assert_eq!(nearest_index(&ranges, 10.4), Some(0));
        assert_eq!(nearest_index(&ranges, 10.8), Some(1));
        assert_eq!(nearest_index(&ranges, -50.), Some(0));
        assert_eq!(nearest_index(&ranges, 500.), Some(2));
        assert_eq!(nearest_index(&[], 1.), None);
    }
}
