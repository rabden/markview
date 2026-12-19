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

use gpui_kit::*;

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

/// The wash behind the hovered row.
pub struct HoverLayer {
    hovered: Option<usize>,
    rows: RowBounds,
    radius: Pixels,
}

impl HoverLayer {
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wash = Palette::of(cx).element_hover;
        let (hovered, rows, radius) = (self.hovered, self.rows.clone(), self.radius);
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                // Read at paint, after the rows have been placed this frame
                // (a scroll moves them). The row must still be under the
                // pointer: one the pointer left while the list was hidden
                // or scrolled away gets no wash.
                let row = hovered.and_then(|ix| rows.borrow().get(ix).copied());
                let Some(row) = row.filter(|row| row.contains(&window.mouse_position())) else {
                    return;
                };
                // Under the rows and clipped to the list's viewport, as the
                // rows themselves are.
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(fill(row, wash).corner_radii(radius));
                });
            },
        )
        .absolute()
        .inset_0()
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
            .get_or_insert_with(|| cx.new(|_| HoverLayer { hovered: None, rows, radius }))
            .clone()
    }

    /// The hover layer, to place under the rows: absolutely placed over the
    /// box the list scrolls in, which clips the wash.
    pub fn layer_element(&mut self, cx: &mut App) -> AnyElement {
        div().absolute().inset_0().child(self.layer(cx)).into_any_element()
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
            .inset_0(),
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
