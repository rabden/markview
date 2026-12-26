//! markview: dragging a selection across table cells, and the page
//! scrolling by itself when a drag reaches its edge, driven with real mouse
//! events in a test window.

use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, point, px, size,
};

use super::block::{BlockContent, BlockId};
use super::grid::{CellPosition, table_content};
use super::view::NotionEditor;

struct Harness {
    editor: Entity<NotionEditor>,
    window: AnyWindowHandle,
}

fn open(content: Vec<BlockContent>, cx: &mut TestAppContext) -> Harness {
    cx.update(gpui_kit::init);
    cx.update(super::init);
    let mut editor = None;
    let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        let view = cx.new(|cx| NotionEditor::with_content(content, window, cx));
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    let harness = Harness { editor: editor.unwrap(), window: handle.into() };
    harness.frame(cx);
    harness.frame(cx);
    harness
}

impl Harness {
    fn frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
    }

    fn send(&self, event: gpui_kit::PlatformInput, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn down(&self, position: Point<Pixels>, shift: bool, cx: &mut TestAppContext) {
        let modifiers = Modifiers { shift, ..Default::default() };
        self.send(MouseMoveEvent { position, modifiers, pressed_button: None }.to_platform_input(), cx);
        self.send(
            MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false }
                .to_platform_input(),
            cx,
        );
    }

    fn drag(&self, position: Point<Pixels>, cx: &mut TestAppContext) {
        self.send(
            MouseMoveEvent { position, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::default() }
                .to_platform_input(),
            cx,
        );
    }

    fn up(&self, position: Point<Pixels>, cx: &mut TestAppContext) {
        self.send(
            MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 }
                .to_platform_input(),
            cx,
        );
    }

    fn table(&self, cx: &mut TestAppContext) -> BlockId {
        cx.update(|cx| {
            let editor = self.editor.read(cx);
            (0..editor.content().len())
                .filter_map(|ix| editor.block_id_at(ix))
                .find(|id| editor.grid(*id).is_some())
                .expect("a table")
        })
    }

    /// The middle of a drawn cell.
    fn cell(&self, block: BlockId, row: usize, column: usize, cx: &mut TestAppContext) -> Point<Pixels> {
        cx.update(|cx| {
            let bounds = self.editor.read(cx).cell_bounds[&(block, CellPosition::new(row, column))];
            bounds.center()
        })
    }

    fn range(&self, cx: &mut TestAppContext) -> Option<(CellPosition, CellPosition)> {
        cx.update(|cx| self.editor.read(cx).cell_range().map(|range| (range.anchor, range.head)))
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn cell_texts(&self, block: BlockId, cx: &mut TestAppContext) -> Vec<Vec<String>> {
        cx.update(|cx| {
            let editor = self.editor.read(cx);
            let grid = editor.grid(block).unwrap();
            (0..grid.rows())
                .map(|row| {
                    (0..grid.columns())
                        .map(|column| grid.cell(CellPosition::new(row, column)).unwrap().text().to_string())
                        .collect()
                })
                .collect()
        })
    }
}

fn table_document() -> Vec<BlockContent> {
    vec![
        BlockContent::paragraph("Above the table"),
        table_content(&[&["Name", "Role", "Team"], &["Ada", "Author", "Core"], &["Grace", "Admiral", "Navy"]]),
        BlockContent::paragraph("Below the table"),
    ]
}

#[gpui_kit::test]
fn dragging_across_cells_selects_a_block_of_them_and_copies_it(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let start = harness.cell(table, 0, 1, cx);
    harness.down(start, false, cx);
    // Still in the first cell: its own text selection, no cells.
    harness.drag(start + point(px(4.), px(0.)), cx);
    assert_eq!(harness.range(cx), None);

    let end = harness.cell(table, 2, 2, cx);
    harness.drag(end, cx);
    assert_eq!(harness.range(cx), Some((CellPosition::new(0, 1), CellPosition::new(2, 2))));
    harness.up(end, cx);
    assert_eq!(harness.range(cx), Some((CellPosition::new(0, 1), CellPosition::new(2, 2))), "kept after release");

    harness.press("ctrl-c", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("Role\tTeam\nAuthor\tCore\nAdmiral\tNavy"));
    // Copying leaves the cells selected.
    assert!(harness.range(cx).is_some());
}

#[gpui_kit::test]
fn dragging_back_into_the_first_cell_gives_its_text_selection_back(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let start = harness.cell(table, 1, 0, cx);
    harness.down(start, false, cx);
    harness.drag(harness.cell(table, 1, 2, cx), cx);
    assert!(harness.range(cx).is_some());
    harness.drag(start, cx);
    assert_eq!(harness.range(cx), None);
    harness.up(start, cx);
}

#[gpui_kit::test]
fn a_drag_past_the_table_keeps_its_last_row_and_column(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let start = harness.cell(table, 0, 0, cx);
    harness.down(start, false, cx);
    let corner = harness.cell(table, 2, 2, cx);
    // Off the right of the last column, still level with the table.
    harness.drag(point(corner.x + px(400.), corner.y), cx);
    assert_eq!(harness.range(cx), Some((CellPosition::new(0, 0), CellPosition::new(2, 2))));
    harness.up(corner, cx);
}

#[gpui_kit::test]
fn shift_click_extends_from_the_cell_with_the_caret(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let first = harness.cell(table, 0, 0, cx);
    harness.down(first, false, cx);
    harness.up(first, cx);
    harness.frame(cx);
    let other = harness.cell(table, 1, 1, cx);
    harness.down(other, true, cx);
    harness.up(other, cx);
    assert_eq!(harness.range(cx), Some((CellPosition::new(0, 0), CellPosition::new(1, 1))));
    // Escape lets the cells go.
    harness.press("escape", cx);
    assert_eq!(harness.range(cx), None);
}

#[gpui_kit::test]
fn delete_empties_the_selected_cells_in_one_undo_step(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let start = harness.cell(table, 1, 0, cx);
    harness.down(start, false, cx);
    let end = harness.cell(table, 2, 1, cx);
    harness.drag(end, cx);
    harness.up(end, cx);
    harness.press("delete", cx);
    let texts = harness.cell_texts(table, cx);
    assert_eq!(texts[1], vec!["", "", "Core"]);
    assert_eq!(texts[2], vec!["", "", "Navy"]);
    assert_eq!(texts[0], vec!["Name", "Role", "Team"]);
    harness.press("ctrl-z", cx);
    // Undo puts the table back as it was (a new block).
    let table = harness.table(cx);
    let texts = harness.cell_texts(table, cx);
    assert_eq!(texts[1], vec!["Ada", "Author", "Core"]);
    assert_eq!(texts[2], vec!["Grace", "Admiral", "Navy"]);
}

#[gpui_kit::test]
fn typing_in_the_cell_lets_the_cell_range_go(cx: &mut TestAppContext) {
    let harness = open(table_document(), cx);
    let table = harness.table(cx);
    let start = harness.cell(table, 1, 0, cx);
    harness.down(start, false, cx);
    let end = harness.cell(table, 1, 2, cx);
    harness.drag(end, cx);
    harness.up(end, cx);
    assert!(harness.range(cx).is_some());
    harness.press("left", cx);
    if harness.range(cx).is_some() {
        harness.press("right", cx);
    }
    assert_eq!(harness.range(cx), None);
}

fn long_document() -> Vec<BlockContent> {
    (0..120).map(|n| BlockContent::paragraph(format!("Paragraph number {n} of a long page."))).collect()
}

#[gpui_kit::test]
fn a_drag_held_past_the_bottom_edge_keeps_scrolling_and_selecting(cx: &mut TestAppContext) {
    let harness = open(long_document(), cx);
    let page = |cx: &mut TestAppContext| cx.update(|cx| harness.editor.read(cx).page_scroll_handle().offset().y);
    let (viewport, first) = cx.update(|cx| {
        let editor = harness.editor.read(cx);
        let id = editor.block_id_at(0).unwrap();
        (editor.page_scroll_handle().bounds(), editor.block_bounds(id).unwrap())
    });
    let start = point(first.left() + px(20.), first.center().y);
    harness.down(start, false, cx);
    // Held still below the page: nothing moves the mouse, yet the page runs.
    let below = point(start.x, viewport.bottom() + px(30.));
    harness.drag(below, cx);
    let before = page(cx);
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        harness.frame(cx);
    }
    let after = page(cx);
    assert!(after < before - px(200.), "the page scrolled down by itself: {before:?} → {after:?}");
    let selected = cx.update(|cx| harness.editor.read(cx).selected_blocks().len());
    assert!(selected > 12, "the selection followed the scroll ({selected} blocks)");

    // Let go: it stops.
    harness.up(below, cx);
    let stopped = page(cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(16));
        harness.frame(cx);
    }
    assert_eq!(page(cx), stopped);
}

#[gpui_kit::test]
fn a_drag_in_the_middle_of_the_page_does_not_scroll(cx: &mut TestAppContext) {
    let harness = open(long_document(), cx);
    let page = |cx: &mut TestAppContext| cx.update(|cx| harness.editor.read(cx).page_scroll_handle().offset().y);
    let first = cx.update(|cx| {
        let editor = harness.editor.read(cx);
        editor.block_bounds(editor.block_id_at(3).unwrap()).unwrap()
    });
    let start = point(first.left() + px(20.), first.center().y);
    harness.down(start, false, cx);
    harness.drag(start + point(px(0.), px(120.)), cx);
    let before = page(cx);
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(16));
        harness.frame(cx);
    }
    assert_eq!(page(cx), before);
    harness.up(start, cx);
}
