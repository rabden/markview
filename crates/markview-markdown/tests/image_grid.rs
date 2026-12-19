//! Image grids through the real editor: made from the slash menu, filled
//! with files (only real images get in), rearranged, and saved as a
//! Markdown table of images.

use std::path::{Path, PathBuf};

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use markview_markdown::edit::markdown::{kinds, serialize};
use markview_markdown::editor::{self, NotionEditor};

struct Harness {
    editor: Entity<NotionEditor>,
    window: AnyWindowHandle,
}

fn setup(cx: &mut TestAppContext, dir: &Path) -> Harness {
    cx.update(gpui_kit::init);
    cx.update(editor::init);
    cx.update(markview_markdown::edit::blocks::init);

    let mut editor = None;
    let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        let view = cx.new(|cx| {
            let mut editor = NotionEditor::new(window, cx);
            editor.set_document_dir(Some(dir.to_path_buf()));
            editor
        });
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    let harness = Harness { editor: editor.unwrap(), window: handle.into() };
    harness.ui(cx, |window, cx| window.click(("block", 1usize), cx));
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

    fn type_text(&self, text: &str, cx: &mut TestAppContext) {
        for ch in text.chars() {
            let ch = ch.to_string();
            self.ui(cx, |window, cx| window.input(&ch, cx));
        }
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.ui(cx, |window, cx| window.press(key, cx));
    }

    fn markdown(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| serialize(&self.editor.read(cx).content()))
    }

    fn grid_id(&self, cx: &mut TestAppContext) -> editor::block::BlockId {
        cx.update(|cx| {
            let editor = self.editor.read(cx);
            let ix = editor.content().iter().position(|b| b.ty.as_ref() == kinds::IMAGE_GRID).expect("a grid");
            editor.block_id_at(ix).unwrap()
        })
    }

    fn edit(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut NotionEditor, &mut gpui_kit::Window, &mut gpui_kit::Context<NotionEditor>)) {
        let editor = self.editor.clone();
        self.ui(cx, move |window, cx| editor.update(cx, |editor, cx| f(editor, window, cx)));
    }
}

// A 2×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
    0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D,
    0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn folder(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("markview-grid-{test}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("shots")).unwrap();
    for name in ["a", "b", "c", "d"] {
        std::fs::write(dir.join("shots").join(format!("{name}.png")), PNG).unwrap();
    }
    std::fs::write(dir.join("notes.txt"), "not an image").unwrap();
    dir
}

#[gpui_kit::test]
fn a_grid_is_built_rearranged_and_saved_as_a_table(cx: &mut TestAppContext) {
    let dir = folder("build");
    let harness = setup(cx, &dir);

    harness.type_text("/image grid", cx);
    harness.press("enter", cx);
    let id = harness.grid_id(cx);
    // An empty grid saves nothing yet.
    assert_eq!(harness.markdown(cx).trim(), "");

    // Three images and a text file: the text file is turned away.
    let files = vec![
        dir.join("shots/a.png"),
        dir.join("notes.txt"),
        dir.join("shots/b.png"),
        dir.join("shots/c.png"),
    ];
    harness.edit(cx, |editor, window, cx| editor.add_grid_files(id, files, None, window, cx));
    assert_eq!(
        harness.markdown(cx),
        "| ![a](shots/a.png) | ![b](shots/b.png) | ![c](shots/c.png) |\n| :---: | :---: | :---: |\n"
    );

    // One more wraps onto a second row of three.
    harness.edit(cx, |editor, window, cx| editor.add_grid_files(id, vec![dir.join("shots/d.png")], None, window, cx));
    assert_eq!(
        harness.markdown(cx),
        "| ![a](shots/a.png) | ![b](shots/b.png) | ![c](shots/c.png) |\n| :---: | :---: | :---: |\n| ![d](shots/d.png) | | |\n"
    );

    // Drag d to the front, then two to a row, then drop b.
    harness.edit(cx, |editor, _, cx| editor.move_grid_image(id, 3, 0, cx));
    harness.edit(cx, |editor, _, cx| editor.set_grid_columns(id, 2, cx));
    harness.edit(cx, |editor, _, cx| editor.remove_grid_image(id, 2, cx));
    let saved = harness.markdown(cx);
    assert_eq!(
        saved,
        "| ![d](shots/d.png) | ![a](shots/a.png) |\n| :---: | :---: |\n| ![c](shots/c.png) | |\n"
    );

    // Replacing an image keeps its place.
    harness.edit(cx, |editor, window, cx| editor.add_grid_files(id, vec![dir.join("shots/b.png")], Some(1), window, cx));
    assert!(harness.markdown(cx).starts_with("| ![d](shots/d.png) | ![b](shots/b.png) |"));

    // Undo walks it back.
    harness.edit(cx, |editor, window, cx| editor.undo(window, cx));
    assert_eq!(harness.markdown(cx), saved);

    // What was saved opens as the same grid.
    let reopened = markview_markdown::edit::markdown::parse(&saved);
    assert_eq!(reopened[0].ty.as_ref(), kinds::IMAGE_GRID);
    assert_eq!(serialize(&reopened), saved);

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn reading_hides_the_tools_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = folder("read");
    let harness = setup(cx, &dir);
    harness.type_text("/image grid", cx);
    harness.press("enter", cx);
    let id = harness.grid_id(cx);
    harness.edit(cx, |editor, window, cx| editor.add_grid_files(id, vec![dir.join("shots/a.png")], None, window, cx));
    let before = harness.markdown(cx);

    harness.edit(cx, |editor, window, cx| editor.set_editable(false, window, cx));
    harness.edit(cx, |editor, window, cx| editor.add_grid_files(id, vec![dir.join("shots/b.png")], None, window, cx));
    harness.edit(cx, |editor, _, cx| editor.remove_grid_image(id, 0, cx));
    assert_eq!(harness.markdown(cx), before);
    let _ = std::fs::remove_dir_all(&dir);
}
