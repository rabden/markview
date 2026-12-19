//! Markdown through the real editor, with markview's block types and inline
//! atoms installed: typing shortcuts and their undo, marks made from a
//! selection, pasted Markdown, inline atoms laid over the source, and
//! blocks nested in list items.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use markview_markdown::edit::markdown::{kinds, parse, serialize};
use markview_markdown::editor::view::Caret;
use markview_markdown::editor::{self, MarkKind, NotionEditor, types};
use markview_markdown::theme::{Appearance, Palette};

struct Harness {
    editor: Entity<NotionEditor>,
    window: AnyWindowHandle,
}

fn setup_with(cx: &mut TestAppContext, markdown: Option<&str>) -> Harness {
    cx.update(gpui_kit::init);
    cx.update(editor::init);
    cx.update(markview_markdown::edit::blocks::init);
    cx.update(|cx| cx.set_global(Palette::light(&Appearance::default())));
    let content = markdown.map(parse);
    let mut editor = None;
    let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        let view = cx.new(|cx| match content {
            Some(content) => NotionEditor::with_content(content, window, cx),
            None => NotionEditor::new(window, cx),
        });
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    let harness = Harness { editor: editor.unwrap(), window: handle.into() };
    let editor = harness.editor.clone();
    harness.ui(cx, |window, cx| {
        editor.update(cx, |editor, cx| {
            let id = editor.block_id_at(0).unwrap();
            editor.focus_block(id, Caret::End, window, cx)
        })
    });
    harness
}

fn setup(cx: &mut TestAppContext) -> Harness {
    setup_with(cx, None)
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

    fn types(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| self.editor.read(cx).content().into_iter().map(|b| b.ty.to_string()).collect())
    }

    fn marks(&self, ix: usize, cx: &mut TestAppContext) -> Vec<(MarkKind, std::ops::Range<usize>)> {
        cx.update(|cx| {
            self.editor.read(cx).content()[ix].marks.iter().map(|m| (m.kind.clone(), m.range.clone())).collect()
        })
    }

    fn select(&self, ix: usize, range: std::ops::Range<usize>, cx: &mut TestAppContext) {
        let editor = self.editor.clone();
        self.ui(cx, |window, cx| editor.update(cx, |editor, cx| editor.select_text_in_block(ix, range, window, cx)));
    }

    fn markdown(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| serialize(&self.editor.read(cx).content()))
    }
}

#[gpui_kit::test]
fn three_dashes_make_a_divider(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("---", cx);
    assert_eq!(harness.types(cx)[0], types::HORIZONTAL_RULE);
}

#[gpui_kit::test]
fn typing_rules_leave_inline_code_alone(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("`ab`", cx);
    assert_eq!(harness.marks(0, cx), vec![(MarkKind::Code, 0..2)]);
    // Back inside the code, a typed arrow stays two characters.
    harness.press("left", cx);
    harness.type_text("->", cx);
    assert_eq!(harness.texts(cx)[0], "a->b");
    // Outside it, it is an arrow.
    harness.press("end", cx);
    harness.type_text(" ->", cx);
    assert_eq!(harness.texts(cx)[0], "a->b →");
}

#[gpui_kit::test]
fn backspace_right_after_a_conversion_undoes_it(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("- ", cx);
    assert_eq!(harness.types(cx)[0], types::BULLET_LIST);
    harness.press("backspace", cx);
    assert_eq!((harness.types(cx)[0].as_str(), harness.texts(cx)[0].as_str()), (types::PARAGRAPH, "- "));

    harness.press("backspace", cx);
    harness.press("backspace", cx);
    harness.type_text("**b**", cx);
    assert_eq!(harness.marks(0, cx), vec![(MarkKind::Bold, 0..1)]);
    harness.press("backspace", cx);
    assert_eq!(harness.texts(cx)[0], "**b**");
    assert!(harness.marks(0, cx).is_empty());

    // Only right after it: typed on, Backspace deletes a character.
    harness.type_text(" ->x", cx);
    harness.press("backspace", cx);
    assert_eq!(harness.texts(cx)[0], "**b** →");
}

#[gpui_kit::test]
fn a_typed_link_becomes_a_link(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("see [docs](https://x.io) ok", cx);
    assert_eq!(harness.texts(cx)[0], "see docs ok");
    assert_eq!(harness.marks(0, cx), vec![(MarkKind::Link("https://x.io".into()), 4..8)]);
    // An image stays as written, for its atom.
    harness.press("enter", cx);
    harness.type_text("![a](b.png)", cx);
    assert_eq!(harness.texts(cx)[1], "![a](b.png)");
}

#[gpui_kit::test]
fn a_delimiter_typed_over_a_selection_marks_it(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("make this code", cx);
    harness.select(0, 10..14, cx);
    harness.type_text("`", cx);
    assert_eq!(harness.texts(cx)[0], "make this code");
    assert_eq!(harness.marks(0, cx), vec![(MarkKind::Code, 10..14)]);
    harness.select(0, 5..9, cx);
    harness.type_text("~", cx);
    assert!(harness.marks(0, cx).contains(&(MarkKind::Strike, 5..9)));
}

#[gpui_kit::test]
fn a_url_pasted_over_a_selection_links_it(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("read the docs", cx);
    harness.select(0, 9..13, cx);
    harness.ui(cx, |window, cx| window.input("https://docs.rs/x", cx));
    assert_eq!(harness.texts(cx)[0], "read the docs");
    assert_eq!(harness.marks(0, cx), vec![(MarkKind::Link("https://docs.rs/x".into()), 9..13)]);
}

#[gpui_kit::test]
fn one_pasted_line_of_markdown_arrives_as_its_marks(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("x ", cx);
    harness.ui(cx, |window, cx| window.input("a **bold** [link](https://a.io)", cx));
    assert_eq!(harness.texts(cx)[0], "x a bold link");
    assert_eq!(
        harness.marks(0, cx),
        vec![(MarkKind::Bold, 4..8), (MarkKind::Link("https://a.io".into()), 9..13)]
    );
}

#[gpui_kit::test]
fn ctrl_enter_ticks_a_todo(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("[] buy milk", cx);
    assert_eq!(harness.types(cx)[0], types::TASK_LIST);
    harness.press("ctrl-enter", cx);
    assert!(cx.update(|cx| harness.editor.read(cx).content()[0].attrs.checked));
    assert_eq!(harness.texts(cx), vec!["buy milk"]);
}

#[gpui_kit::test]
fn shortcuts_make_math_diagrams_and_numbered_lists(cx: &mut TestAppContext) {
    let harness = setup(cx);
    harness.type_text("$$ ", cx);
    assert_eq!(harness.types(cx)[0], kinds::MATH);

    let harness = setup(cx);
    harness.type_text("```mermaid ", cx);
    assert_eq!(harness.types(cx)[0], kinds::MERMAID);

    let harness = setup(cx);
    harness.type_text("```rust ", cx);
    assert_eq!(harness.types(cx)[0], types::CODE_BLOCK);

    let harness = setup(cx);
    harness.type_text("1) one", cx);
    assert_eq!(harness.types(cx)[0], types::ORDERED_LIST);
}

#[gpui_kit::test]
fn inline_syntax_is_laid_over_as_atoms(cx: &mut TestAppContext) {
    let src = "Euler $e^{i\\pi}$ and \\* and &copy; [^1] `$not$`\n";
    let harness = setup_with(cx, Some(src));
    harness.ui(cx, |window, cx| window.render_frame(cx));
    let ranges = cx.update(|cx| {
        let editor = harness.editor.read(cx);
        let id = editor.block_id_at(0).unwrap();
        editor.atom_ranges(id, cx)
    });
    let text = harness.texts(cx)[0].clone();
    let atoms: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(atoms, vec!["$e^{i\\pi}$", "\\*", "&copy;", "[^1]"]);
    // The file keeps its source.
    assert_eq!(harness.markdown(cx), src);
}

#[gpui_kit::test]
fn tab_nests_a_paragraph_under_a_list_item(cx: &mut TestAppContext) {
    let harness = setup_with(cx, Some("1. Install\n2. Run\n"));
    harness.press("enter", cx);
    harness.press("enter", cx);
    // The empty item became a paragraph; Tab puts it under "Install".
    assert_eq!(harness.types(cx)[1], types::PARAGRAPH);
    harness.press("tab", cx);
    harness.type_text("with cargo", cx);
    let indents: Vec<usize> = cx.update(|cx| harness.editor.read(cx).content().iter().map(|b| b.indent).collect());
    assert_eq!(&indents[..3], &[0, 1, 0]);
    assert_eq!(harness.markdown(cx), "1. Install\n\n   with cargo\n2. Run\n");
}

/// A swipe across a table too wide for the window moves the table, never
/// the page; a vertical swipe or wheel over it moves the page, never the
/// table. A trackpad sends both axes at once, a little of the one it is not
/// going along, and a mouse sends lines.
#[gpui_kit::test]
fn a_wide_table_scrolls_sideways_without_moving_the_page(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, ScrollDelta, point};
    let header = (0..10).map(|c| format!("Column {c} heading")).collect::<Vec<_>>().join(" | ");
    let rule = vec!["---"; 10].join(" | ");
    let row = (0..10).map(|c| format!("support{c}@a-long-company-example.com")).collect::<Vec<_>>().join(" | ");
    let filler = "A paragraph to give the page some height below the table.\n\n".repeat(60);
    let markdown = format!("Intro\n\n| {header} |\n| {rule} |\n| {row} |\n| {row} |\n\n{filler}");
    let harness = setup_with(cx, Some(&markdown));
    let id = cx.update(|cx| harness.editor.read(cx).block_id_at(1)).expect("the table");
    let page = |cx: &mut TestAppContext| cx.update(|cx| harness.editor.read(cx).page_scroll_handle().offset());
    let table_x = |cx: &mut TestAppContext| harness.ui(cx, |window, _| window.find(("table", id.0 as usize)).bounds().origin.x);
    // Over the table, near the text column's left edge: the table runs on
    // far past the window's right edge.
    let start = harness.ui(cx, |window, _| window.find(("table", id.0 as usize)).bounds().origin);
    let scroll = |delta: ScrollDelta, cx: &mut TestAppContext| {
        harness.ui(cx, |window, cx| {
            let table = window.find(("table", id.0 as usize)).bounds();
            let position = point(start.x + px(60.), table.origin.y + px(40.));
            window.dispatch_event(gpui_kit::MouseMoveEvent { position, ..Default::default() }.to_platform_input(), cx);
            window.render_frame(cx);
            window.dispatch_event(gpui_kit::ScrollWheelEvent { position, delta, ..Default::default() }.to_platform_input(), cx);
        });
        // Gestures more than a moment apart are separate gestures.
        std::thread::sleep(std::time::Duration::from_millis(250));
    };

    let (page0, x0) = (page(cx), table_x(cx));
    // A trackpad swipe left, drifting a little down.
    scroll(ScrollDelta::Pixels(point(px(-80.), px(-12.))), cx);
    let (page1, x1) = (page(cx), table_x(cx));
    assert!(x1 < x0, "the table moved sideways: {x0:?} → {x1:?}");
    assert_eq!(page1, page0, "the page stayed put");

    // A mouse's horizontal wheel (or Shift + wheel).
    scroll(ScrollDelta::Lines(point(-3., 0.)), cx);
    let (page2, x2) = (page(cx), table_x(cx));
    assert!(x2 < x1, "the table moved sideways again: {x1:?} → {x2:?}");
    assert_eq!(page2, page0, "the page stayed put");

    // A trackpad swipe up the page over the table, drifting a little sideways.
    scroll(ScrollDelta::Pixels(point(px(10.), px(-90.))), cx);
    let (page3, x3) = (page(cx), table_x(cx));
    assert!(page3.y < page2.y, "the page scrolled: {page2:?} → {page3:?}");
    assert_eq!(x3, x2, "the table did not move sideways");

    // A plain mouse wheel over the table.
    scroll(ScrollDelta::Lines(point(0., -3.)), cx);
    let (page4, x4) = (page(cx), table_x(cx));
    assert!(page4.y < page3.y, "the page scrolled: {page3:?} → {page4:?}");
    assert_eq!(x4, x3, "the table did not move sideways");
}
