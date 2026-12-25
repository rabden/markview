//! markview: the crop editor. It covers the window's content with the whole
//! picture, the part kept clear and the rest dimmed.
//!
//! * Drag a corner or a side to crop; drag inside to move the crop; drag on
//!   the picture outside it to draw a new one.
//! * Shapes: Free, Original, Square, 4:3, 3:2, 16:9, each turnable between
//!   landscape and portrait. Shift while dragging a free crop holds its
//!   shape.
//! * Arrow keys move the crop by a pixel (Shift: ten). Enter applies,
//!   Escape cancels.
//! * Applied, the part kept stays the size it was on the page: cropping
//!   half away makes the image half as wide, as in a word processor.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, Hsla, ImageSource, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred,
    div, point, px, size,
};

use super::geometry::{self, Handle, Rect};
use super::{IMAGES, handle_cursor, rect_of};
use crate::editor::block::BlockId;
use crate::editor::history::Step;
use crate::editor::view::NotionEditor;
use crate::edit::markdown::image_attrs;
use crate::parse::parser::Length;

/// How far, in screen pixels, a crop handle reaches.
const REACH: f32 = 12.0;
/// The smallest a crop is drawn on screen, so its handles stay usable.
const LEAST_ON_SCREEN: f32 = 24.0;
/// How far a press must travel before it draws a new crop.
const DRAW_THRESHOLD: f32 = 4.0;
const HEADER: f32 = 56.0;
const FOOTER: f32 = 84.0;
const MARGIN: f32 = 32.0;
/// A small picture is shown at most this much larger than it is.
const MAX_ZOOM: f32 = 4.0;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Free,
    Original,
    Ratio(f32, f32),
}

const SHAPES: &[(&str, Shape)] = &[
    ("Free", Shape::Free),
    ("Original", Shape::Original),
    ("Square", Shape::Ratio(1.0, 1.0)),
    ("4:3", Shape::Ratio(4.0, 3.0)),
    ("3:2", Shape::Ratio(3.0, 2.0)),
    ("16:9", Shape::Ratio(16.0, 9.0)),
];

#[derive(Clone, Copy)]
enum DragKind {
    Handle(Handle),
    /// Drawing a new crop from this point of the picture.
    Draw((f32, f32)),
}

#[derive(Clone, Copy)]
struct CropDrag {
    kind: DragKind,
    from: Point<Pixels>,
    start: Rect,
    /// A draw only replaces the crop once the pointer has really moved.
    started: bool,
}

pub(crate) struct CropEditor {
    id: BlockId,
    source: ImageSource,
    /// The crop in picture pixels, once the picture's size is known.
    crop: Option<Rect>,
    /// The crop the image had, in fractions.
    initial: [f32; 4],
    /// The image's size on the page when the editor opened, and its column.
    drawn: Option<((f32, f32), f32)>,
    shape: usize,
    portrait: bool,
    drag: Option<CropDrag>,
    hover: Option<Hover>,
    /// The picture on screen (window coordinates) and its scale, as drawn.
    shown: Option<(Rect, f32)>,
    natural: Option<(f32, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Hover {
    Handle(Handle),
    Picture,
}

/// The window's content, inside the shadow margin a client-drawn frame
/// keeps around it. An overlay the size of the whole viewport would spill
/// into that margin, outside the visible window.
fn content_bounds(window: &Window) -> Bounds<Pixels> {
    let viewport = window.viewport_size();
    let (mut l, mut t, mut r, mut b) = (px(0.), px(0.), px(0.), px(0.));
    if let gpui_kit::Decorations::Client { tiling } = window.window_decorations() {
        let inset = window.client_inset().unwrap_or(px(20.0));
        if !tiling.left {
            l = inset;
        }
        if !tiling.right {
            r = inset;
        }
        if !tiling.top {
            t = inset;
        }
        if !tiling.bottom {
            b = inset;
        }
    }
    Bounds::new(point(l, t), size((viewport.width - l - r).max(px(0.)), (viewport.height - t - b).max(px(0.))))
}

impl CropEditor {
    fn aspect(&self) -> Option<f32> {
        let natural = self.natural?;
        let a = match SHAPES.get(self.shape)?.1 {
            Shape::Free => return None,
            Shape::Original => natural.0 / natural.1,
            Shape::Ratio(w, h) => w / h,
        };
        // Turned: portrait for a wide shape, landscape for a tall one.
        Some(if self.portrait { 1.0 / a } else { a })
    }

    fn can_turn(&self) -> bool {
        match SHAPES.get(self.shape).map(|s| s.1) {
            Some(Shape::Ratio(w, h)) => w != h,
            Some(Shape::Original) => self.natural.is_some_and(|(w, h)| (w - h).abs() > 0.5),
            _ => false,
        }
    }

    /// The least crop size in picture pixels.
    fn least(&self) -> f32 {
        let scale = self.shown.map(|(_, s)| s).unwrap_or(1.0);
        (LEAST_ON_SCREEN / scale).max(1.0)
    }

    fn shape_label(&self, i: usize) -> SharedString {
        match SHAPES[i].1 {
            Shape::Ratio(w, h) if w != h && self.portrait => format!("{}:{}", h, w).into(),
            _ => SHAPES[i].0.into(),
        }
    }
}

impl NotionEditor {
    pub fn open_crop_editor(&mut self, id: BlockId, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable {
            return;
        }
        let Some(source) = self.image_source(id) else { return };
        // An animation is never cropped (it plays whole).
        if crate::render::image::loaded_frames(&source, cx).is_some_and(|n| n > 1) {
            return;
        }
        self.finish_image_resize(cx);
        let initial = self.image_crop(id).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let drawn = IMAGES.with(|images| {
            images.borrow().get(&id).filter(|p| p.frame.size.width > px(0.)).map(|p| {
                let frame = rect_of(p.frame);
                ((frame.w, frame.h), f32::from(p.column))
            })
        });
        self.crop_editor = Some(CropEditor {
            id,
            source,
            crop: None,
            initial,
            drawn,
            shape: 0,
            portrait: false,
            drag: None,
            hover: None,
            shown: None,
            natural: None,
        });
        cx.notify();
    }

    pub fn crop_editor_is_open(&self) -> bool {
        self.crop_editor.is_some()
    }

    pub fn close_crop_editor(&mut self, cx: &mut Context<Self>) {
        self.crop_editor = None;
        cx.notify();
    }

    /// Puts the crop on the image and closes the editor.
    pub fn apply_crop(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.take() else { return };
        cx.notify();
        let (Some(natural), Some(crop)) = (editor.natural, editor.crop) else { return };
        let Some(ix) = self.index_of(editor.id) else { return };
        let whole = crop.is_whole(natural);
        let new = if whole { [0.0, 0.0, 1.0, 1.0] } else { crop.to_fractions(natural) };
        let old = editor.initial;
        let same = old.iter().zip(new.iter()).all(|(a, b)| (a - b).abs() < 1e-4);
        if same {
            return;
        }
        self.record(Step::Structural, cx);
        let extra = &mut self.blocks[ix].attrs.extra;
        if whole {
            extra.remove(image_attrs::CROP);
        } else {
            extra.insert(image_attrs::CROP.into(), image_attrs::write_crop(new).into());
        }
        // The part kept stays the size it was on the page.
        let stretched = extra.contains_key(image_attrs::HEIGHT);
        if let Some((drawn, column)) = editor.drawn {
            let (w, h) = geometry::size_after_crop(drawn, old, new, column);
            let own = (natural.0 * new[2], natural.1 * new[3]);
            if stretched && geometry::is_stretched(w, h, own) {
                extra.insert(image_attrs::WIDTH.into(), format!("{}", w.round()).into());
                extra.insert(image_attrs::HEIGHT.into(), format!("{}", h.round()).into());
            } else {
                extra.remove(image_attrs::HEIGHT);
                if (w - own.0).abs() < 0.5 {
                    extra.remove(image_attrs::WIDTH);
                } else {
                    extra.insert(image_attrs::WIDTH.into(), format!("{}", w.round()).into());
                }
            }
        } else {
            // Never drawn: a stretch made for the old shape no longer fits.
            extra.remove(image_attrs::HEIGHT);
        }
        self.document_changed(cx);
    }

    fn crop_pick_shape(&mut self, shape: usize, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.as_mut() else { return };
        if editor.shape == shape {
            return;
        }
        editor.shape = shape;
        if !editor.can_turn() {
            editor.portrait = false;
        }
        Self::crop_fit_shape(editor);
        cx.notify();
    }

    fn crop_turn(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.as_mut() else { return };
        if !editor.can_turn() {
            return;
        }
        editor.portrait = !editor.portrait;
        Self::crop_fit_shape(editor);
        cx.notify();
    }

    fn crop_fit_shape(editor: &mut CropEditor) {
        if let (Some(aspect), Some(crop), Some(natural)) = (editor.aspect(), editor.crop, editor.natural) {
            editor.crop = Some(geometry::fit_aspect(crop, aspect, natural));
        }
    }

    fn crop_reset(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.as_mut() else { return };
        let Some(natural) = editor.natural else { return };
        editor.shape = 0;
        editor.portrait = false;
        editor.crop = Some(Rect::whole(natural));
        cx.notify();
    }

    /// Keys while the crop editor is open. `true` when the key was used.
    pub(crate) fn crop_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.close_crop_editor(cx),
            "enter" => self.apply_crop(window, cx),
            "left" | "right" | "up" | "down" => {
                let Some(editor) = self.crop_editor.as_mut() else { return true };
                let (Some(crop), Some(natural)) = (editor.crop, editor.natural) else { return true };
                let step = if event.keystroke.modifiers.shift { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    "left" => (-step, 0.0),
                    "right" => (step, 0.0),
                    "up" => (0.0, -step),
                    _ => (0.0, step),
                };
                editor.crop = Some(geometry::drag_crop(crop, Handle::Move, dx, dy, None, natural, 1.0));
                cx.notify();
            }
            // Everything else is swallowed: the page underneath must not
            // take typing while the editor covers it.
            _ => {}
        }
        true
    }

    fn crop_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.as_mut() else { return };
        let (Some((picture, scale)), Some(crop)) = (editor.shown, editor.crop) else { return };
        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
        let on_screen = Rect::new(picture.x + crop.x * scale, picture.y + crop.y * scale, crop.w * scale, crop.h * scale);
        let kind = match geometry::handle_at(on_screen, x, y, REACH) {
            Some(handle) => DragKind::Handle(handle),
            None if picture.contains(x, y) => DragKind::Draw(((x - picture.x) / scale, (y - picture.y) / scale)),
            None => return,
        };
        editor.drag = Some(CropDrag { kind, from: event.position, start: crop, started: matches!(kind, DragKind::Handle(_)) });
        cx.notify();
    }

    fn crop_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(editor) = self.crop_editor.as_mut() else { return };
        let (Some((picture, scale)), Some(natural)) = (editor.shown, editor.natural) else { return };
        let Some(mut drag) = editor.drag else {
            // Only the cursor to keep up with.
            let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
            let hover = editor.crop.and_then(|crop| {
                let on_screen =
                    Rect::new(picture.x + crop.x * scale, picture.y + crop.y * scale, crop.w * scale, crop.h * scale);
                geometry::handle_at(on_screen, x, y, REACH)
                    .map(Hover::Handle)
                    .or_else(|| picture.contains(x, y).then_some(Hover::Picture))
            });
            if hover != editor.hover {
                editor.hover = hover;
                cx.notify();
            }
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            editor.drag = None;
            cx.notify();
            return;
        }
        let (sdx, sdy) = (f32::from(event.position.x - drag.from.x), f32::from(event.position.y - drag.from.y));
        if !drag.started {
            if sdx.abs().max(sdy.abs()) < DRAW_THRESHOLD {
                return;
            }
            drag.started = true;
            editor.drag = Some(drag);
        }
        let (dx, dy) = (sdx / scale, sdy / scale);
        let least = editor.least();
        // Shift holds a free crop to the shape it had.
        let aspect = editor.aspect().or_else(|| {
            (event.modifiers.shift && matches!(drag.kind, DragKind::Handle(h) if h != Handle::Move))
                .then(|| drag.start.w / drag.start.h.max(1e-3))
        });
        editor.crop = Some(match drag.kind {
            DragKind::Handle(handle) => geometry::drag_crop(drag.start, handle, dx, dy, aspect, natural, least),
            DragKind::Draw(from) => geometry::draw_crop(from, dx, dy, aspect, natural, least),
        });
        cx.notify();
    }

    fn crop_up(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.crop_editor.as_mut()
            && editor.drag.take().is_some()
        {
            cx.notify();
        }
    }

    /// The crop editor over the window's content.
    pub(crate) fn render_crop_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.crop_editor.as_ref()?;
        let natural = crate::render::image::natural_size(&editor.source, window, cx);
        let area = content_bounds(window);
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let (ox, oy) = (f32::from(area.origin.x), f32::from(area.origin.y));
        let (cw, ch) = (f32::from(area.size.width), f32::from(area.size.height));
        let entity = cx.entity().downgrade();

        // Where the picture goes: as large as fits between the bars.
        let stage_h = (ch - HEADER - FOOTER).max(1.0);
        let picture = natural.map(|(nw, nh)| {
            let scale = ((cw - 2.0 * MARGIN) / nw).min((stage_h - 2.0 * MARGIN) / nh).min(MAX_ZOOM).max(0.01);
            let (w, h) = (nw * scale, nh * scale);
            (Rect::new((ox + (cw - w) / 2.0).round(), (oy + HEADER + (stage_h - h) / 2.0).round(), w, h), scale)
        });
        // The crop in picture pixels, the image's own the first time.
        let crop = match (editor.crop, natural) {
            (Some(crop), _) => Some(crop),
            (None, Some(n)) => Some(Rect::from_fractions(editor.initial, n)),
            _ => None,
        };
        let (shape, portrait, can_turn) = (editor.shape, editor.portrait, editor.can_turn());
        let labels: Vec<SharedString> = (0..SHAPES.len()).map(|i| editor.shape_label(i)).collect();
        let dragging = editor.drag.filter(|d| d.started).map(|d| d.kind);
        let cursor = match (dragging, editor.hover) {
            (Some(DragKind::Handle(Handle::Move)), _) => CursorStyle::ClosedHand,
            (Some(DragKind::Handle(h)), _) => handle_cursor(h),
            (Some(DragKind::Draw(_)), _) => CursorStyle::Crosshair,
            (None, Some(Hover::Handle(h))) => handle_cursor(h),
            (None, Some(Hover::Picture)) => CursorStyle::Crosshair,
            (None, None) => CursorStyle::Arrow,
        };
        let source = editor.source.clone();
        if let Some(editor) = self.crop_editor.as_mut() {
            editor.crop = crop;
            editor.natural = natural;
            editor.shown = picture;
        }
        let whole = match (crop, natural) {
            (Some(c), Some(n)) => c.is_whole(n),
            _ => true,
        };

        // Positions below are inside the overlay, which starts at the
        // content's origin.
        let at = |x: f32, y: f32, w: f32, h: f32| {
            div().absolute().left(px(x - ox)).top(px(y - oy)).w(px(w.max(0.0))).h(px(h.max(0.0)))
        };
        let mut stage = div().absolute().inset_0();
        match (picture, crop) {
            (Some((pic, scale)), Some(c)) => {
                // Whole pixels, so the dimmed strips meet without seams.
                let (l, t) = ((pic.x + c.x * scale).round(), (pic.y + c.y * scale).round());
                let (r, b) = ((pic.x + c.right() * scale).round(), (pic.y + c.bottom() * scale).round());
                let k = Rect::new(l, t, r - l, b - t);
                let shade: Hsla = gpui_kit::black().opacity(0.62);
                let image = crate::render::image::doc_image(source, Some(Length::Px(pic.w)), Some(Length::Px(pic.h)));
                stage = stage
                    .child(at(pic.x, pic.y, pic.w, pic.h).child(image))
                    // The part cut away, dimmed: above, below, left, right.
                    .child(at(pic.x, pic.y, pic.w, k.y - pic.y).bg(shade))
                    .child(at(pic.x, k.bottom(), pic.w, pic.bottom() - k.bottom()).bg(shade))
                    .child(at(pic.x, k.y, k.x - pic.x, k.h).bg(shade))
                    .child(at(k.right(), k.y, pic.right() - k.right(), k.h).bg(shade))
                    .child(crop_frame(at(k.x, k.y, k.w, k.h), k.w, k.h, dragging.is_some()));
            }
            _ => {
                stage = stage.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(gpui_kit::white().opacity(0.6))
                        .text_size(px(13.))
                        .child("Loading image…"),
                );
            }
        }

        let readout = crop.map(|c| format!("{} × {}", c.w.round(), c.h.round())).unwrap_or_default();
        let header = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER))
            .px(px(20.))
            .flex()
            .items_center()
            .justify_between()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(gpui_kit::white())
                            .child("Crop image"),
                    )
                    .child(div().text_size(px(12.)).text_color(gpui_kit::white().opacity(0.55)).child(readout)),
            )
            .child({
                let (reset, cancel, apply) = (entity.clone(), entity.clone(), entity.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(glass_ghost_button(
                        "crop-reset",
                        "Reset",
                        !whole,
                        window,
                        cx,
                        move |_, _, cx| {
                            _ = reset.update(cx, |this, cx| this.crop_reset(cx));
                        },
                    ))
                    .child(glass_ghost_button(
                        "crop-cancel",
                        "Cancel",
                        true,
                        window,
                        cx,
                        move |_, _, cx| {
                            _ = cancel.update(cx, |this, cx| this.close_crop_editor(cx));
                        },
                    ))
                    .child(glass_primary_white_button(
                        "crop-apply",
                        "Done",
                        window,
                        cx,
                        move |_, window, cx| {
                            _ = apply.update(cx, |this, cx| this.apply_crop(window, cx));
                        },
                    ))
            });

        // The shapes, as one segmented control, and the turn button.
        let mut segments = div()
            .relative()
            .flex()
            .items_center()
            .p(px(3.))
            .gap(px(2.))
            .rounded_full()
            .child(crate::liquid_glass::glass_popover_backdrop(17.0, true));
        for (i, label) in labels.into_iter().enumerate() {
            let entity = entity.clone();
            let on = i == shape;
            segments = segments.child(
                div()
                    .id(SharedString::from(format!("crop-shape-{i}")))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .whitespace_nowrap()
                    .when(on, |el| {
                        el.bg(gpui_kit::white().opacity(0.2))
                            .text_color(gpui_kit::white())
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .shadow_sm()
                    })
                    .when(!on, |el| {
                        el.text_color(gpui_kit::white().opacity(0.65))
                            .hover(|s| s.bg(gpui_kit::white().opacity(0.08)).text_color(gpui_kit::white()))
                    })
                    .child(label)
                    .on_click(move |_, _, cx| {
                        _ = entity.update(cx, |this, cx| this.crop_pick_shape(i, cx));
                    }),
            );
        }
        let turn = {
            let entity = entity.clone();
            let icon = if portrait { "rectangle-vertical" } else { "rectangle-horizontal" };
            let turn_state = window.use_keyed_state(
                SharedString::from("crop-turn-glass-state"),
                cx,
                |_, _| CropButtonGlassState::default(),
            );
            let (turn_hovered, turn_pressed) = turn_state.update(cx, |s, _| (s.hovered, s.pressed));
            let color = gpui_kit::white().opacity(if can_turn {
                if turn_hovered || turn_pressed { 1.0 } else { 0.85 }
            } else {
                0.3
            });
            let hover_st = turn_state.clone();
            let down_st = turn_state.clone();
            let up_st = turn_state.clone();
            let up_out_st = turn_state.clone();
            div()
                .id("crop-turn")
                .relative()
                .size(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(can_turn && (turn_hovered || turn_pressed), |el| {
                    el.child(crate::liquid_glass::glass_ghost_button_backdrop(
                        17.0,
                        true,
                        turn_pressed,
                    ))
                })
                .when(!can_turn || (!turn_hovered && !turn_pressed), |el| {
                    el.child(crate::liquid_glass::glass_popover_backdrop(17.0, true))
                })
                .child(crate::editor::ui::icon(icon, px(16.), color))
                .when(can_turn, |el| {
                    el.cursor_pointer()
                        .on_hover(move |h: &bool, _, cx| {
                            let hovered = *h;
                            hover_st.update(cx, |s, cx| {
                                if s.hovered != hovered {
                                    s.hovered = hovered;
                                    if !hovered {
                                        s.pressed = false;
                                    }
                                    cx.notify();
                                }
                            });
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            down_st.update(cx, |s, cx| {
                                s.pressed = true;
                                cx.notify();
                            });
                        })
                        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                            up_st.update(cx, |s, cx| {
                                s.pressed = false;
                                cx.notify();
                            });
                        })
                        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                            up_out_st.update(cx, |s, cx| {
                                s.pressed = false;
                                cx.notify();
                            });
                        })
                        .on_click(move |_, _, cx| {
                            _ = entity.update(cx, |this, cx| this.crop_turn(cx));
                        })
                })
        };
        let footer = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(FOOTER))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().items_center().gap(px(8.)).child(segments).child(turn));

        // Window-wide while open, so a drag carries on past the picture.
        let listeners = {
            let (moved, up) = (entity.clone(), entity.clone());
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moved = moved.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            _ = moved.update(cx, |this, cx| this.crop_move(event, cx));
                        }
                    });
                    let up = up.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            _ = up.update(cx, |this, cx| this.crop_up(cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        };

        let down = entity;
        let surface = div()
            .id("crop-editor")
            .occlude()
            .relative()
            .w(area.size.width)
            .h(area.size.height)
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .rounded_bl(corners.bottom_left)
            .rounded_br(corners.bottom_right)
            .overflow_hidden()
            .bg(gpui_kit::hsla(0.0, 0.0, 0.07, 1.0))
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                _ = down.update(cx, |this, cx| this.crop_down(event, cx));
            })
            .child(stage)
            .child(header)
            .child(footer)
            .child(listeners);
        let surface = crate::editor::ui::pop_in("crop-editor-in", div().child(surface), 0.0, cx);
        Some(
            deferred(
                anchored()
                    .position_mode(gpui_kit::AnchoredPositionMode::Window)
                    .position(area.origin)
                    .child(surface),
            )
            .with_priority(crate::editor::toolbar::OVERLAY_PRIORITY + 10)
            .into_any_element(),
        )
    }
}

#[derive(Default)]
struct CropButtonGlassState {
    hovered: bool,
    pressed: bool,
}

fn glass_ghost_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let state = window.use_keyed_state(
        SharedString::from(format!("{id}-glass-state")),
        cx,
        |_, _| CropButtonGlassState::default(),
    );
    let (hovered, pressed) = state.update(cx, |s, _| (s.hovered, s.pressed));
    let show_glass = enabled && (hovered || pressed);
    let text_alpha = if !enabled {
        0.30
    } else if show_glass {
        1.0
    } else {
        0.85
    };
    let hover_st = state.clone();
    let down_st = state.clone();
    let up_st = state.clone();
    let up_out_st = state.clone();

    div()
        .id(id)
        .relative()
        .h(px(30.))
        .px(px(13.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_size(px(13.))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(gpui_kit::white().opacity(text_alpha))
        .when(show_glass, |el| {
            el.child(crate::liquid_glass::glass_ghost_button_backdrop(
                15.0,
                true,
                pressed,
            ))
        })
        .when(enabled, |el| {
            el.cursor_pointer()
                .on_hover(move |h: &bool, _, cx| {
                    let hovered = *h;
                    hover_st.update(cx, |s, cx| {
                        if s.hovered != hovered {
                            s.hovered = hovered;
                            if !hovered {
                                s.pressed = false;
                            }
                            cx.notify();
                        }
                    });
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    down_st.update(cx, |s, cx| {
                        s.pressed = true;
                        cx.notify();
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    up_st.update(cx, |s, cx| {
                        s.pressed = false;
                        cx.notify();
                    });
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                    up_out_st.update(cx, |s, cx| {
                        s.pressed = false;
                        cx.notify();
                    });
                })
                .on_click(on_click)
        })
        .child(label)
        .into_any_element()
}

fn glass_primary_white_button(
    id: &'static str,
    label: &'static str,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let state = window.use_keyed_state(
        SharedString::from(format!("{id}-glass-state")),
        cx,
        |_, _| CropButtonGlassState::default(),
    );
    let (hovered, pressed) = state.update(cx, |s, _| (s.hovered, s.pressed));
    let hover_st = state.clone();
    let down_st = state.clone();
    let up_st = state.clone();
    let up_out_st = state.clone();

    div()
        .id(id)
        .relative()
        .h(px(30.))
        .px(px(15.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(gpui_kit::black())
        .child(crate::liquid_glass::glass_primary_white_button_backdrop(
            15.0,
            hovered,
            pressed,
        ))
        .on_hover(move |h: &bool, _, cx| {
            let hovered = *h;
            hover_st.update(cx, |s, cx| {
                if s.hovered != hovered {
                    s.hovered = hovered;
                    if !hovered {
                        s.pressed = false;
                    }
                    cx.notify();
                }
            });
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            down_st.update(cx, |s, cx| {
                s.pressed = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up_st.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            up_out_st.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

/// The crop's frame: a thin border, bold corner brackets, short bars at the
/// middle of each side and, while dragging, the thirds to frame by.
fn crop_frame(frame: gpui_kit::Div, w: f32, h: f32, dragging: bool) -> gpui_kit::Div {
    let white = gpui_kit::white();
    let (arm, thick) = (18.0_f32.min(w / 2.0).min(h / 2.0), 3.0);
    let mut frame = frame.border_1().border_color(white.opacity(0.9));
    if dragging {
        let line = white.opacity(0.4);
        for i in 1..3 {
            let f = i as f32 / 3.0;
            frame = frame
                .child(div().absolute().top_0().bottom_0().left(px(w * f)).w(px(1.)).bg(line))
                .child(div().absolute().left_0().right_0().top(px(h * f)).h(px(1.)).bg(line));
        }
    }
    let bar = |x: f32, y: f32, bw: f32, bh: f32| {
        div().absolute().left(px(x)).top(px(y)).w(px(bw)).h(px(bh)).bg(white).rounded(px(1.))
    };
    let o = -thick;
    // Corner brackets, sitting just outside the border.
    for (cx, cy, sx, sy) in [(0.0, 0.0, 1.0, 1.0), (w, 0.0, -1.0, 1.0), (0.0, h, 1.0, -1.0), (w, h, -1.0, -1.0)] {
        let hx = if sx > 0.0 { cx + o } else { cx - arm };
        let hy = if sy > 0.0 { cy + o } else { cy };
        let vx = if sx > 0.0 { cx + o } else { cx };
        let vy = if sy > 0.0 { cy + o } else { cy - arm };
        frame = frame.child(bar(hx, hy, arm + thick, thick)).child(bar(vx, vy, thick, arm + thick));
    }
    // Side bars.
    let side = 20.0_f32.min(w / 3.0).min(h / 3.0);
    frame
        .child(bar(w / 2.0 - side / 2.0, o, side, thick))
        .child(bar(w / 2.0 - side / 2.0, h, side, thick))
        .child(bar(o, h / 2.0 - side / 2.0, thick, side))
        .child(bar(w, h / 2.0 - side / 2.0, thick, side))
}
