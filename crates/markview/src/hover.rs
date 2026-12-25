//! Long lists whose hover does not rebuild the window: the library (card
//! and sidebar) and the outline list.
//!
//! GPUI redraws a hover by notifying the view that built the hovered
//! element, and every view around it is built again with it. The library
//! rows were built by the workspace, so each row the pointer crossed rebuilt,
//! laid out and painted the whole window's chrome: the header, every library
//! row, the outline rail. Sweeping the pointer down a long list cost a full
//! frame of all of that per row, at the mouse's rate.
//!
//! A [`HoverList`] splits a list in two:
//!
//! - the rows, built by the workspace as before but inside a cached view of
//!   their own ([`FrozenRows`]), drawn again from the last frame until what
//!   they show changes (the caller passes a key of everything they show; a
//!   new key builds them afresh), or until the list itself scrolls;
//! - one small hover layer ([`HoverLayer`]) under them that paints the wash
//!   behind the row under the pointer. Rows report hover through a listener
//!   that notifies only this layer, so a hover redraws the layer and the
//!   workspace around it, while the rows and the document are reused.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gpui_ce_motion::Motion;
use gpui_kit::*;

use crate::motion::{self, Animator, MotionTarget};
use crate::theme::Palette;

/// Where each row was last laid out, in window coordinates, by index.
type RowBounds = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// Builds a list's rows. Runs inside the owner's update, so rows can use its
/// listeners.
type BuildRows<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>) -> AnyElement>;

/// The cached view holding a list's rows.
pub struct FrozenRows<V: 'static> {
    owner: WeakEntity<V>,
    build: BuildRows<V>,
}

impl<V: 'static> Render for FrozenRows<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let build = self.build.clone();
        self.owner
            .update(cx, |owner, cx| build(owner, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// The wash behind the hovered row, animated smoothly between rows on a
/// spatial spring and faded in/out with an effects tween.
pub struct HoverLayer {
    hovered: Option<usize>,
    rows: RowBounds,
    radius: Pixels,
    spatial_y: Animator,
    spatial_h: Animator,
    effects_opacity: Animator,
    last_rect: Option<Bounds<Pixels>>,
}

impl HoverLayer {
    fn new(rows: RowBounds, radius: Pixels) -> Self {
        Self {
            hovered: None,
            rows,
            radius,
            spatial_y: Animator::new(),
            spatial_h: Animator::new(),
            effects_opacity: Animator::new(),
            last_rect: None,
        }
    }

    fn set(&mut self, row: usize, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some(row)
        } else if self.hovered == Some(row) {
            None
        } else {
            self.hovered
        };
        if next != self.hovered {
            self.hovered = next;
            cx.notify();
        }
    }
}

impl Render for HoverLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = motion::reduced_motion(cx);
        let wash = Palette::of(cx).element_hover;
        let mouse = window.mouse_position();
        let active_row = self
            .hovered
            .and_then(|ix| self.rows.borrow().get(ix).copied())
            .filter(|row| row.contains(&mouse));

        let was_visible = self.last_rect.is_some();
        if let Some(row) = active_row {
            self.last_rect = Some(row);
        }

        let target_opacity = if active_row.is_some() { 1.0 } else { 0.0 };
        let opacity_motion = Motion::new(MotionTarget::default().opacity(target_opacity))
            .transition(motion::effects());
        let opacity_motion = if !was_visible && active_row.is_some() {
            opacity_motion.initial(MotionTarget::default().opacity(1.0))
        } else {
            opacity_motion.initial(MotionTarget::default().opacity(0.0))
        };
        let opacity_frame = self.effects_opacity.sample(opacity_motion, reduced);
        let raw_alpha = opacity_frame.target().alpha();
        let opacity_settled = (raw_alpha - target_opacity).abs() <= 0.01;
        let opacity_animating = !opacity_settled && motion::is_animating(opacity_frame, reduced);
        let alpha = if opacity_settled {
            if motion::is_animating(opacity_frame, reduced) {
                let _ = self.effects_opacity.snap(MotionTarget::default().opacity(target_opacity));
            }
            target_opacity
        } else {
            raw_alpha
        };

        let Some(anchor) = self.last_rect else {
            if opacity_animating {
                window.request_animation_frame();
                cx.notify();
            }
            return canvas(|_, _, _| {}, |_, _, _, _| {})
                .absolute()
                .inset_0()
                .size_full();
        };

        let target_y = f32::from(anchor.origin.y);
        let target_h = f32::from(anchor.size.height);

        let y_motion = Motion::new(MotionTarget::default().y(target_y))
            .transition(motion::spatial());
        let h_motion = Motion::new(MotionTarget::default().y(target_h))
            .transition(motion::spatial());
        // First appearance snaps position/height so the wash fades in place
        // instead of flying from y=0.
        let y_motion = if !was_visible { y_motion.initial(MotionTarget::default().y(target_y)) } else { y_motion };
        let h_motion = if !was_visible { h_motion.initial(MotionTarget::default().y(target_h)) } else { h_motion };

        let y_frame = self.spatial_y.sample(y_motion, reduced);
        let h_frame = self.spatial_h.sample(h_motion, reduced);

        let raw_y = y_frame.target().y_px();
        let raw_h = h_frame.target().y_px().max(0.0);
        let spatial_settled = (raw_y - target_y).abs() < 0.5 && (raw_h - target_h).abs() < 0.5;
        let spatial_animating = !spatial_settled
            && (motion::is_animating(y_frame, reduced) || motion::is_animating(h_frame, reduced));
        let (draw_y_f32, draw_h_f32) = if spatial_settled {
            if motion::is_animating(y_frame, reduced) {
                let _ = self.spatial_y.snap(MotionTarget::default().y(target_y));
            }
            if motion::is_animating(h_frame, reduced) {
                let _ = self.spatial_h.snap(MotionTarget::default().y(target_h));
            }
            (target_y, target_h.max(0.0))
        } else {
            (raw_y, raw_h)
        };

        if opacity_animating || spatial_animating {
            window.request_animation_frame();
            cx.notify();
        }

        if active_row.is_none() && alpha <= 0.005 {
            self.last_rect = None;
        }

        let draw_y = px(draw_y_f32);
        let draw_h = px(draw_h_f32);
        let draw_x = anchor.origin.x;
        let draw_w = anchor.size.width;
        let radius = self.radius;

        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                if alpha <= 0.005 || draw_h <= px(0.0) {
                    return;
                }
                let rect = Bounds::new(point(draw_x, draw_y), size(draw_w, draw_h));
                let color = wash.opacity(alpha);
                // Under the rows and clipped to the list's viewport, as the
                // rows themselves are.
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(fill(rect, color).corner_radii(radius));
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

/// One hover-cheap list. Kept by the view that owns the rows.
pub struct HoverList {
    radius: Pixels,
    key: Option<u64>,
    rows_view: Option<AnyView>,
    layer: Option<Entity<HoverLayer>>,
    rows: RowBounds,
}

impl HoverList {
    pub fn new(radius: Pixels) -> Self {
        Self { radius, key: None, rows_view: None, layer: None, rows: Default::default() }
    }

    fn layer(&mut self, cx: &mut App) -> Entity<HoverLayer> {
        let (rows, radius) = (self.rows.clone(), self.radius);
        self.layer
            .get_or_insert_with(|| cx.new(|_| HoverLayer::new(rows, radius)))
            .clone()
    }

    /// The hover layer, to place under the rows: absolutely placed over the
    /// box the list scrolls in, which clips the wash.
    pub fn layer_element(&mut self, cx: &mut App) -> AnyElement {
        div().absolute().inset_0().size_full().child(self.layer(cx)).into_any_element()
    }

    /// The rows, drawn again from the last frame while `key` is the key they
    /// were built for. `style` is the layout the rows' box takes in its
    /// parent.
    pub fn rows<V: 'static>(
        &mut self,
        key: u64,
        style: StyleRefinement,
        cx: &mut Context<V>,
        build: impl Fn(&mut V, &mut Window, &mut Context<V>) -> AnyElement + 'static,
    ) -> AnyElement {
        if self.key != Some(key) || self.rows_view.is_none() {
            self.key = Some(key);
            self.rows.borrow_mut().clear();
            let owner = cx.weak_entity();
            let build: BuildRows<V> = Rc::new(build);
            self.rows_view = Some(cx.new(|_| FrozenRows { owner, build }).into());
        }
        self.rows_view.clone().unwrap().cached(style).into_any_element()
    }

    /// Hooks row `ix` up to the hover layer: it records where it is laid
    /// out and reports the pointer entering and leaving it. The row must be
    /// relatively positioned.
    pub fn row(&mut self, ix: usize, row: Stateful<Div>, cx: &mut App) -> Stateful<Div> {
        let layer = self.layer(cx);
        let rows = self.rows.clone();
        row.child(
            canvas(
                move |bounds, _, _| {
                    let mut rows = rows.borrow_mut();
                    if rows.len() <= ix {
                        rows.resize(ix + 1, Bounds::default());
                    }
                    rows[ix] = bounds;
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .on_hover(move |hovered, _, cx| {
            layer.update(cx, |layer, cx| layer.set(ix, *hovered, cx));
        })
    }
}

/// A key for [`HoverList::rows`] from anything hashable.
pub fn key(value: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}
