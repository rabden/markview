//! markview: the image tools driven through the real editor.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, MouseButton, MouseMoveEvent, TestAppContext, point, px, size};

use super::{ImageAction, ImageResize};
use crate::edit::markdown::image_attrs;
use crate::editor::block::{BlockAttrs, BlockContent, types};
use crate::editor::view::NotionEditor;

struct Harness {
    editor: Entity<NotionEditor>,
    window: AnyWindowHandle,
}

fn open(width: Option<&str>, cx: &mut TestAppContext) -> Harness {
    cx.update(gpui_kit::init);
    cx.update(crate::editor::init);
    let mut attrs = BlockAttrs::default();
    attrs.src = Some("/nowhere/picture.png".into());
    if let Some(width) = width {
        attrs.set_extra(image_attrs::WIDTH, width);
    }
    let content = vec![BlockContent::new(types::PARAGRAPH, "Text"), BlockContent::new(types::IMAGE, "").with_attrs(attrs)];
    let mut editor = None;
    let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
        let view = cx.new(|cx| NotionEditor::with_content(content, window, cx));
        editor = Some(view.clone());
        Root::new(view, window, cx)
    });
    Harness { editor: editor.unwrap(), window: handle.into() }
}

impl Harness {
    fn run(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut NotionEditor, &mut gpui_kit::Window, &mut gpui_kit::Context<NotionEditor>)) {
        let editor = self.editor.clone();
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            editor.update(cx, |editor, cx| f(editor, window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn attr(&self, key: &str, cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| self.editor.read(cx).content()[1].attrs.extra(key).map(|v| v.to_string()))
    }
}

fn drag_to(x: f32, y: f32) -> MouseMoveEvent {
    MouseMoveEvent { position: point(px(x), px(y)), pressed_button: Some(MouseButton::Left), modifiers: Default::default() }
}

#[gpui_kit::test]
fn a_resize_is_one_undo_step(cx: &mut TestAppContext) {
    let h = open(Some("400"), cx);
    h.run(cx, |editor, _, cx| {
        let id = editor.block_id_at(1).unwrap();
        editor.image_resize = Some(ImageResize {
            id,
            handle: super::Handle::E,
            from: point(px(400.), px(100.)),
            start: (400., 200.),
            natural: (800., 400.),
            widest: 700.,
            recorded: false,
        });
        editor.image_resize_move(&drag_to(450., 100.), cx);
        editor.image_resize_move(&drag_to(500., 100.), cx);
        editor.finish_image_resize(cx);
    });
    // A side stretches.
    assert_eq!(h.attr(image_attrs::WIDTH, cx).as_deref(), Some("500"));
    assert_eq!(h.attr(image_attrs::HEIGHT, cx).as_deref(), Some("200"));
    h.run(cx, |editor, window, cx| editor.undo(window, cx));
    assert_eq!(h.attr(image_attrs::WIDTH, cx).as_deref(), Some("400"));
    assert_eq!(h.attr(image_attrs::HEIGHT, cx), None);
}

#[gpui_kit::test]
fn a_press_that_does_not_move_is_no_step(cx: &mut TestAppContext) {
    let h = open(Some("400"), cx);
    h.run(cx, |editor, _, cx| {
        let id = editor.block_id_at(1).unwrap();
        editor.image_resize = Some(ImageResize {
            id,
            handle: super::Handle::SE,
            from: point(px(400.), px(200.)),
            start: (400., 200.),
            natural: (800., 400.),
            widest: 700.,
            recorded: false,
        });
        editor.image_resize_move(&drag_to(400., 200.), cx);
        editor.finish_image_resize(cx);
        assert!(!editor.history.can_undo());
    });
}

#[gpui_kit::test]
fn toolbar_actions_change_the_size_and_undo(cx: &mut TestAppContext) {
    let h = open(Some("400"), cx);
    h.run(cx, |editor, window, cx| {
        let id = editor.block_id_at(1).unwrap();
        editor.image_action(id, ImageAction::Original, window, cx);
    });
    assert_eq!(h.attr(image_attrs::WIDTH, cx), None);
    h.run(cx, |editor, window, cx| editor.undo(window, cx));
    assert_eq!(h.attr(image_attrs::WIDTH, cx).as_deref(), Some("400"));
}
