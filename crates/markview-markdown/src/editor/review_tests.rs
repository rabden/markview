//! markview: tests for the editor review fixes (2026-11-02): undo steps,
//! block selection, nested blocks and typing rules, driven through the
//! real editor in a test window.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};

use super::block::BlockContent;
use super::view::{Caret, NotionEditor};
use super::types;

struct Harness {
    editor: Entity<NotionEditor>,
    window: AnyWindowHandle,
}

fn open(content: Option<Vec<BlockContent>>, cx: &mut TestAppContext) -> Harness {
    cx.update(gpui_kit::init);
    cx.update(super::init);
    let mut editor = None;
    let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        let view = match content {
            Some(content) => cx.new(|cx| NotionEditor::with_content(content, window, cx)),
            None => cx.new(|cx| NotionEditor::new(window, cx)),
        };
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    let harness = Harness { editor: editor.unwrap(), window: handle.into() };
    harness.focus(0, cx);
    harness
}

impl Harness {
    fn ui<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
        let result = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                let result = f(window, cx);
                window.render_frame(cx);
                result
            })
            .unwrap();
        cx.run_until_parked();
        result
    }

    fn focus(&self, ix: usize, cx: &mut TestAppContext) {
        let editor = self.editor.clone();
        self.ui(cx, |window, cx| {
            editor.update(cx, |editor, cx| {
                let id = editor.block_id_at(ix).unwrap();
                editor.focus_block(id, Caret::End, window, cx);
            })
        });
    }

    fn type_text(&self, text: &str, cx: &mut TestAppContext) {
        for ch in text.chars() {
            let ch = ch.to_string();
            self.ui(cx, |window, cx| window.input(&ch, cx));
        }
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.ui(cx, |window, cx| window.press(key, cx));
    }

    fn texts(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| self.editor.read(cx).content().into_iter().map(|b| b.text).collect())
    }

    fn selected(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let editor = self.editor.read(cx);
            let texts: Vec<String> = editor.content().into_iter().map(|b| b.text).collect();
            editor
                .selected_blocks()
                .into_iter()
                .filter_map(|id| editor.index_of(id))
                .map(|ix| texts[ix].clone())
                .collect()
        })
    }
}

fn item(text: &str, indent: usize) -> BlockContent {
    let mut block = BlockContent::paragraph(text);
    block.ty = types::BULLET_LIST.into();
    block.indent = indent;
    block
}

#[gpui_kit::test]
fn shift_up_keeps_growing_the_selection(cx: &mut TestAppContext) {
    let content = ["one", "two", "three", "four"].map(BlockContent::paragraph).to_vec();
    let harness = open(Some(content), cx);
    harness.focus(3, cx);
    harness.press("shift-up", cx);
    assert_eq!(harness.selected(cx), vec!["three", "four"]);
    harness.press("shift-up", cx);
    assert_eq!(harness.selected(cx), vec!["two", "three", "four"]);
    harness.press("shift-up", cx);
    assert_eq!(harness.selected(cx), vec!["one", "two", "three", "four"]);
    // Back down shrinks from the moving end.
    harness.press("shift-down", cx);
    assert_eq!(harness.selected(cx), vec!["two", "three", "four"]);
}

#[gpui_kit::test]
fn a_key_that_changes_nothing_is_no_undo_step(cx: &mut TestAppContext) {
    let harness = open(None, cx);
    harness.type_text("one", cx);
    harness.press("enter", cx);
    harness.type_text("two", cx);
    // A paragraph under a paragraph cannot nest: Tab moves nothing.
    harness.press("tab", cx);
    let before_undo = harness.texts(cx);
    harness.press("secondary-z", cx);
    assert_ne!(harness.texts(cx), before_undo, "Ctrl+Z after a no-op Tab undoes the typing");
    assert_eq!(harness.texts(cx), vec!["one", ""]);
}

#[gpui_kit::test]
fn enter_on_an_empty_nested_item_is_one_undo_step(cx: &mut TestAppContext) {
    let harness = open(Some(vec![item("parent", 0), item("", 1)]), cx);
    harness.focus(1, cx);
    harness.press("enter", cx);
    let indents = cx.update(|cx| harness.editor.read(cx).content().iter().map(|b| b.indent).collect::<Vec<_>>());
    assert_eq!(indents, vec![0, 0]);
    harness.press("secondary-z", cx);
    let indents = cx.update(|cx| harness.editor.read(cx).content().iter().map(|b| b.indent).collect::<Vec<_>>());
    assert_eq!(indents, vec![0, 1], "one Ctrl+Z puts the item back");
}

#[gpui_kit::test]
fn moving_a_block_up_takes_its_children_and_passes_a_whole_sibling(cx: &mut TestAppContext) {
    let content = vec![item("a", 0), item("a1", 1), item("b", 0), item("b1", 1)];
    let harness = open(Some(content), cx);
    harness.focus(2, cx);
    let editor = harness.editor.clone();
    harness.ui(cx, |_, cx| editor.update(cx, |editor, cx| editor.move_block(-1, cx)));
    assert_eq!(harness.texts(cx), vec!["b", "b1", "a", "a1"]);
    let indents = cx.update(|cx| harness.editor.read(cx).content().iter().map(|b| b.indent).collect::<Vec<_>>());
    assert_eq!(indents, vec![0, 1, 0, 1]);
}

#[gpui_kit::test]
fn shift_tab_brings_children_out_with_their_item(cx: &mut TestAppContext) {
    let content = vec![item("a", 0), item("b", 1), item("c", 2)];
    let harness = open(Some(content), cx);
    harness.focus(1, cx);
    harness.press("shift-tab", cx);
    let indents = cx.update(|cx| harness.editor.read(cx).content().iter().map(|b| b.indent).collect::<Vec<_>>());
    assert_eq!(indents, vec![0, 0, 1]);
}

#[gpui_kit::test]
fn smart_punctuation_leaves_comments_and_math_alone(cx: &mut TestAppContext) {
    let harness = open(None, cx);
    harness.type_text("<!-- note -->", cx);
    assert_eq!(harness.texts(cx), vec!["<!-- note -->"]);
    harness.press("enter", cx);
    harness.type_text("$a <= b$ -> ok", cx);
    assert_eq!(harness.texts(cx)[1], "$a <= b$ → ok");
}

#[gpui_kit::test]
fn undo_of_typing_puts_the_caret_where_typing_began(cx: &mut TestAppContext) {
    let harness = open(Some(vec![BlockContent::paragraph("world")]), cx);
    let editor = harness.editor.clone();
    harness.ui(cx, |window, cx| {
        editor.update(cx, |editor, cx| {
            let id = editor.block_id_at(0).unwrap();
            editor.focus_block(id, Caret::Start, window, cx);
        })
    });
    harness.type_text("hello ", cx);
    harness.press("secondary-z", cx);
    assert_eq!(harness.texts(cx), vec!["world"]);
    let caret = cx.update(|cx| {
        let editor = harness.editor.read(cx);
        let id = editor.focused_id()?;
        editor.caret_offset(id, cx)
    });
    assert_eq!(caret, Some(0));
}

#[gpui_kit::test]
fn undo_in_a_table_cell_takes_back_only_the_typing(cx: &mut TestAppContext) {
    let harness = open(None, cx);
    harness.type_text("/table", cx);
    harness.press("enter", cx);
    harness.type_text("Kept", cx);
    harness.press("secondary-z", cx);
    cx.update(|cx| {
        let editor = harness.editor.read(cx);
        let id = editor.block_id_at(0).expect("a block");
        let grid = editor.grid(id).expect("the table is still there");
        assert_eq!(grid.cell(super::grid::CellPosition::new(0, 0)).unwrap().text(), "");
    });
}
