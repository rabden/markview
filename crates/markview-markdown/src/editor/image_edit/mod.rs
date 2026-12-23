//! markview: sizing, stretching and cropping a single image while editing.
//!
//! On the page, an image shows eight handles while hovered or selected:
//! * a corner resizes it and keeps its shape (Shift stretches it),
//! * a side stretches it one way (Shift keeps the shape),
//! * a drag snaps to the column's width, the picture's own size and, when
//!   stretching, back to the picture's own shape,
//! * its size shows beside it while it is dragged.
//!
//! A selected image also shows a small toolbar: Crop, Fit width, Original
//! size, Unstretch (when stretched) and Reset. A double click crops too.
//! The crop editor ([`crop`]) covers the window.
//!
//! All of it is saved in the file as an `<img>` with a `width`, a `height`
//! only when stretched, and a `data-crop` (fractions of the picture). An
//! image at its own size with no crop stays a plain `![alt](src)`.

mod crop;
pub mod geometry;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, ImageSource, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, canvas, div, px,
};

pub(crate) use crop::CropEditor;
pub use geometry::{Handle, MIN_SIZE, Rect, Snap};

use super::block::BlockId;
use super::history::Step;
use super::view::NotionEditor;
use crate::edit::markdown::image_attrs;

/// How far outside an image's edge a press still takes its handle.
const REACH: f32 = 8.0;

/// Where an image was last drawn.
#[derive(Clone, Copy, Default)]
struct Placed {
    /// The picture, in window coordinates.
    frame: Bounds<Pixels>,
    /// How wide its column is: as wide as it may be made.
    column: Pixels,
}

/// What a resize in progress shows beside the image.
#[derive(Clone, Copy)]
struct Live {
    id: BlockId,
    w: f32,
    h: f32,
    snap: Option<Snap>,
    stretched: bool,
}

thread_local! {
    static IMAGES: RefCell<HashMap<BlockId, Placed>> = RefCell::default();
    /// The toolbar on each selected image, as last drawn.
    static TOOLBARS: RefCell<HashMap<BlockId, Bounds<Pixels>>> = RefCell::default();
    static LIVE: Cell<Option<Live>> = const { Cell::new(None) };
}

fn rect_of(b: Bounds<Pixels>) -> Rect {
    Rect::new(f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
}

fn handle_cursor(handle: Handle) -> CursorStyle {
    match handle {
        Handle::N | Handle::S => CursorStyle::ResizeUpDown,
        Handle::E | Handle::W => CursorStyle::ResizeLeftRight,
        Handle::NW | Handle::SE => CursorStyle::ResizeUpLeftDownRight,
        Handle::NE | Handle::SW => CursorStyle::ResizeUpRightDownLeft,
        Handle::Move => CursorStyle::OpenHand,
    }
}

/// A resize in progress.
pub(crate) struct ImageResize {
    id: BlockId,
    handle: Handle,
    from: Point<Pixels>,
    /// The image's drawn size when the drag began.
    start: (f32, f32),
    /// The picture's own size as shown (after its crop).
    natural: (f32, f32),
    widest: f32,
    /// Whether an undo step was taken; only once the size really changes.
    recorded: bool,
}

/// What the toolbar on a selected image does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageAction {
    Crop,
    FitWidth,
    Original,
    Unstretch,
    Reset,
}

/// The picture's own size as shown: the crop's part of it, unless it is an
/// animation, which is never cropped.
fn shown_natural(source: &ImageSource, crop: Option<[f32; 4]>, cx: &mut App) -> Option<(f32, f32)> {
    let (nw, nh) = crate::render::image::loaded_size(source, cx)?;
    let animated = crate::render::image::loaded_frames(source, cx).is_some_and(|n| n > 1);
    Some(match crop {
        Some([_, _, cw, ch]) if !animated => (nw * cw, nh * ch),
        _ => (nw, nh),
    })
}

impl NotionEditor {
    fn image_crop(&self, id: BlockId) -> Option<[f32; 4]> {
        self.block(id)?.attrs.extra(image_attrs::CROP).and_then(|c| image_attrs::parse_crop(c))
    }

    fn image_source(&self, id: BlockId) -> Option<ImageSource> {
        let src = self.block(id)?.attrs.src.clone()?;
        Some(source_of(&src))
    }

    fn is_image(&self, id: BlockId) -> bool {
        self.block(id).is_some_and(|b| b.ty.as_ref() == super::block::types::IMAGE && b.attrs.src.is_some())
    }

    /// A press on an image's edge or corner starts sizing it; a double
    /// click on it opens the crop editor. `true` when the press was taken.
    pub(crate) fn image_press(&mut self, id: BlockId, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_image(id) {
            return false;
        }
        let Some(placed) = IMAGES.with(|images| images.borrow().get(&id).copied()) else { return false };
        let frame = rect_of(placed.frame);
        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
        let Some(handle) = geometry::handle_at(frame, x, y, REACH) else { return false };
        if handle == Handle::Move {
            if event.click_count == 2 {
                self.open_crop_editor(id, window, cx);
                return true;
            }
            return false;
        }
        let start = (frame.w.max(1.0), frame.h.max(1.0));
        let natural = self
            .image_source(id)
            .and_then(|source| shown_natural(&source, self.image_crop(id), cx))
            // Not loaded yet: take it as drawn, unstretched.
            .unwrap_or(start);
        self.image_resize = Some(ImageResize {
            id,
            handle,
            from: event.position,
            start,
            natural,
            widest: f32::from(placed.column).max(MIN_SIZE),
            recorded: false,
        });
        LIVE.with(|live| live.set(Some(Live { id, w: start.0, h: start.1, snap: None, stretched: false })));
        cx.notify();
        true
    }

    /// Whether `position` is on the toolbar of a selected image, which
    /// takes its own presses.
    pub(crate) fn image_toolbar_at(&self, position: Point<Pixels>) -> bool {
        self.editable
            && TOOLBARS.with(|bars| {
                bars.borrow().iter().any(|(id, bounds)| self.selected.contains(id) && bounds.contains(&position))
            })
    }

    pub(crate) fn image_resize_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        let Some(resize) = self.image_resize.as_ref() else { return false };
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_image_resize(cx);
            return true;
        }
        let dx = f32::from(event.position.x - resize.from.x);
        let dy = f32::from(event.position.y - resize.from.y);
        let r = geometry::resize(resize.start, resize.natural, resize.handle, dx, dy, event.modifiers.shift, resize.widest);
        let (id, natural, start, recorded) = (resize.id, resize.natural, resize.start, resize.recorded);
        let stretched = geometry::is_stretched(r.w, r.h, natural);
        LIVE.with(|live| live.set(Some(Live { id, w: r.w, h: r.h, snap: r.snap, stretched })));
        if !recorded {
            // A press that has not moved the size yet is no change at all.
            if (r.w - start.0).abs() < 0.5 && (r.h - start.1).abs() < 0.5 {
                cx.notify();
                return true;
            }
            self.record(Step::Structural, cx);
            if let Some(resize) = self.image_resize.as_mut() {
                resize.recorded = true;
            }
        }
        let Some(ix) = self.index_of(id) else { return true };
        let extra = &mut self.blocks[ix].attrs.extra;
        // At the picture's own size it needs no width at all.
        if !stretched && (r.w - natural.0).abs() < 0.5 {
            extra.remove(image_attrs::WIDTH);
        } else {
            extra.insert(image_attrs::WIDTH.into(), format!("{}", r.w.round()).into());
        }
        if stretched {
            extra.insert(image_attrs::HEIGHT.into(), format!("{}", r.h.round()).into());
        } else {
            extra.remove(image_attrs::HEIGHT);
        }
        cx.notify();
        true
    }

    pub(crate) fn finish_image_resize(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(resize) = self.image_resize.take() else { return false };
        LIVE.with(|live| live.set(None));
        if resize.recorded {
            self.document_changed(cx);
        }
        cx.notify();
        true
    }

    /// Runs a toolbar button of the image `id`.
    pub fn image_action(&mut self, id: BlockId, action: ImageAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || !self.is_image(id) {
            return;
        }
        if action == ImageAction::Crop {
            self.open_crop_editor(id, window, cx);
            return;
        }
        let Some(ix) = self.index_of(id) else { return };
        let column = IMAGES.with(|images| images.borrow().get(&id).map(|p| f32::from(p.column)));
        let attrs = &self.blocks[ix].attrs;
        let width = attrs.extra(image_attrs::WIDTH).and_then(|w| w.parse::<f32>().ok());
        let height = attrs.extra(image_attrs::HEIGHT).and_then(|h| h.parse::<f32>().ok());
        let has_crop = attrs.extra(image_attrs::CROP).is_some();
        let (mut new_w, mut new_h, mut new_crop) = (width, height, has_crop);
        match action {
            ImageAction::Crop => unreachable!(),
            ImageAction::FitWidth => {
                let Some(column) = column else { return };
                if let (Some(w), Some(h)) = (width, height) {
                    new_h = Some(h * column / w.max(1.0));
                }
                new_w = Some(column);
            }
            ImageAction::Original => {
                new_w = None;
                new_h = None;
            }
            ImageAction::Unstretch => new_h = None,
            ImageAction::Reset => {
                new_w = None;
                new_h = None;
                new_crop = false;
            }
        }
        let round = |v: Option<f32>| v.map(|v| v.round());
        if round(new_w) == round(width) && round(new_h) == round(height) && new_crop == has_crop {
            return;
        }
        self.record(Step::Structural, cx);
        let extra = &mut self.blocks[ix].attrs.extra;
        for (key, value) in [(image_attrs::WIDTH, new_w), (image_attrs::HEIGHT, new_h)] {
            match value {
                Some(v) => extra.insert(key.into(), format!("{}", v.round()).into()),
                None => extra.remove(key),
            };
        }
        if !new_crop {
            extra.remove(image_attrs::CROP);
        }
        self.document_changed(cx);
        cx.notify();
    }
}

pub fn source_of(src: &str) -> ImageSource {
    if src.contains("://") { src.to_string().into() } else { std::path::PathBuf::from(src.to_string()).into() }
}

/// What the page needs to know to draw an image's editing chrome.
pub struct Sizable {
    pub id: BlockId,
    pub picture: AnyElement,
    pub source: ImageSource,
    pub selected: bool,
    pub stretched: bool,
    pub cropped: bool,
    pub sized: bool,
    pub editor: WeakEntity<NotionEditor>,
}

/// An image on the page while editing: the picture with its handles (shown
/// while it is hovered or selected), its toolbar while selected, and its
/// size while it is being dragged.
pub fn sizable(image: Sizable, cx: &mut App) -> AnyElement {
    let Sizable { id, picture, source, selected, stretched, cropped, sized, editor } = image;
    let theme = cx.theme();
    let primary = theme.primary;
    let live = LIVE.with(|l| l.get()).filter(|l| l.id == id);
    let resizing = live.is_some();
    let animated = crate::render::image::loaded_frames(&source, cx).is_some_and(|n| n > 1);
    let shown = selected || resizing;
    let group: SharedString = format!("image-{}", id.0).into();

    // A handle: a white knob ringed in the accent colour.
    let knob = |w: f32, h: f32, cursor: CursorStyle| {
        let group = group.clone();
        div()
            .absolute()
            .w(px(w))
            .h(px(h))
            .rounded(px(w.min(h) / 2.0))
            .bg(gpui_kit::white())
            .border_1()
            .border_color(primary)
            .shadow_sm()
            .cursor(cursor)
            .when(!shown, move |el| el.opacity(0.).group_hover(group, |s| s.opacity(1.)))
    };
    let corner = 11.0;
    let (long, thin) = (24.0, 6.0);
    let off = |size: f32| px(-size / 2.0);
    let handles = vec![
        knob(corner, corner, handle_cursor(Handle::NW)).top(off(corner)).left(off(corner)),
        knob(corner, corner, handle_cursor(Handle::NE)).top(off(corner)).right(off(corner)),
        knob(corner, corner, handle_cursor(Handle::SW)).bottom(off(corner)).left(off(corner)),
        knob(corner, corner, handle_cursor(Handle::SE)).bottom(off(corner)).right(off(corner)),
        // The sides: centred along each edge.
        div().absolute().top_0().bottom_0().left(off(thin)).flex().items_center().child(
            knob(thin, long, handle_cursor(Handle::W)).relative(),
        ),
        div().absolute().top_0().bottom_0().right(off(thin)).flex().items_center().child(
            knob(thin, long, handle_cursor(Handle::E)).relative(),
        ),
        div().absolute().left_0().right_0().top(off(thin)).flex().justify_center().child(
            knob(long, thin, handle_cursor(Handle::N)).relative(),
        ),
        div().absolute().left_0().right_0().bottom(off(thin)).flex().justify_center().child(
            knob(long, thin, handle_cursor(Handle::S)).relative(),
        ),
    ];

    let frame_canvas = {
        let editor = editor.clone();
        canvas(
            move |bounds, _, _| {
                IMAGES.with(|images| images.borrow_mut().entry(id).or_default().frame = bounds);
            },
            move |_, _, window, _| {
                if !resizing {
                    return;
                }
                // While sizing, follow the pointer anywhere in the window,
                // not only over the page.
                let moved = editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        _ = moved.update(cx, |this, cx| this.image_resize_move(event, cx));
                    }
                });
                let up = editor.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        _ = up.update(cx, |this, cx| this.finish_image_resize(cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };

    let badge = live.map(|live| {
        let mut text = format!("{} × {}", live.w.round(), live.h.round());
        if let Some(snap) = live.snap {
            text.push_str(" · ");
            text.push_str(snap.label());
        } else if live.stretched {
            text.push_str(" · Stretched");
        }
        div().absolute().left_0().right_0().bottom(px(10.)).flex().justify_center().child(
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .bg(gpui_kit::black().opacity(0.72))
                .text_color(gpui_kit::white())
                .text_size(px(12.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .whitespace_nowrap()
                .child(text),
        )
    });

    // Inside the top right corner, or under a picture too narrow for it.
    let narrow = IMAGES.with(|images| images.borrow().get(&id).is_some_and(|p| p.frame.size.width < px(TOOLBAR_ROOM)));
    let toolbar = (selected && !resizing).then(|| {
        let state = ImageToolbar { animated, stretched, changed: sized || cropped || stretched, below: narrow };
        image_toolbar(id, state, editor.clone(), cx)
    });
    if toolbar.is_none() {
        TOOLBARS.with(|bars| bars.borrow_mut().remove(&id));
    }

    div()
        .w_full()
        .flex()
        .relative()
        .child(
            div()
                .relative()
                .max_w_full()
                .group(group.clone())
                .child(picture)
                .child(frame_canvas)
                .when(shown, |el| {
                    el.child(div().absolute().inset_0().border_2().border_color(primary).rounded(px(4.)))
                })
                .children(handles)
                .children(badge)
                .children(toolbar),
        )
        .child(
            // The column's width: as wide as the image may be.
            canvas(
                move |bounds, _, _| {
                    IMAGES.with(|images| images.borrow_mut().entry(id).or_default().column = bounds.size.width);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(0.)),
        )
        .into_any_element()
}

struct ImageToolbar {
    animated: bool,
    stretched: bool,
    /// Sized, stretched or cropped: something Reset takes back.
    changed: bool,
    /// Shown under the picture, which is too narrow to hold it.
    below: bool,
}

/// How wide a picture must be to hold its toolbar inside.
const TOOLBAR_ROOM: f32 = 420.0;

/// The small toolbar in the top right corner of a selected image.
fn image_toolbar(id: BlockId, state: ImageToolbar, editor: WeakEntity<NotionEditor>, cx: &App) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let hover_bg = if p.dark {
        gpui_kit::white().opacity(0.12)
    } else {
        gpui_kit::black().opacity(0.08)
    };
    let sep_bg = if p.dark {
        gpui_kit::white().opacity(0.16)
    } else {
        gpui_kit::black().opacity(0.12)
    };
    let button = |key: &'static str, icon: &'static str, label: &'static str, action: ImageAction| {
        let editor = editor.clone();
        div()
            .id(SharedString::from(format!("image-tool-{key}-{}", id.0)))
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(p.text)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .whitespace_nowrap()
            .hover(move |s| s.bg(hover_bg))
            .child(super::ui::icon(icon, px(13.), p.text.opacity(0.92)))
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                _ = editor.update(cx, |this, cx| this.image_action(id, action, window, cx));
            })
    };
    let bar = div()
        .relative()
        .h(px(30.))
        .px(px(3.))
        .flex()
        .items_center()
        .gap(px(2.))
        .rounded_full()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(crate::liquid_glass::glass_popover_backdrop(15.0, p.dark))
        .when(!state.animated, |el| {
            el.child(button("crop", "crop", "Crop", ImageAction::Crop))
                .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(sep_bg))
        })
        .child(button("fit", "move-horizontal", "Fit width", ImageAction::FitWidth))
        .child(button("original", "image", "Original", ImageAction::Original))
        .when(state.stretched, |el| el.child(button("unstretch", "ratio", "Unstretch", ImageAction::Unstretch)))
        .when(state.changed, |el| el.child(button("reset", "rotate-ccw", "Reset", ImageAction::Reset)));
    let below = state.below;
    div()
        .absolute()
        .when(!below, |el| el.top(px(8.)).right(px(8.)))
        .when(below, |el| el.top(gpui_kit::relative(1.)).mt(px(10.)).left_0())
        .child(super::ui::pop_in(SharedString::from(format!("image-toolbar-{}", id.0)), bar, -4.0, cx))
        .child(
            canvas(
                move |bounds, _, _| {
                    TOOLBARS.with(|bars| bars.borrow_mut().insert(id, bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}
