//! markview: the arithmetic behind sizing and cropping an image, kept apart
//! from the UI so it can be tested without a window.
//!
//! Everything here works in plain `f32` pixels. A crop is a [`Rect`] in the
//! picture's own pixels; the file stores it as fractions of the picture.

/// The smallest an image is sized to on the page, either side.
pub const MIN_SIZE: f32 = 32.0;
/// The tallest a stretched image may be made.
pub const MAX_HEIGHT: f32 = 4096.0;
/// The narrowest a crop leaves an image on the page, unless it was
/// narrower already.
pub const MIN_CROPPED: f32 = 240.0;
/// How close a drag comes to a size before it snaps to it.
pub const SNAP: f32 = 8.0;

/// Clamp that never panics: when `lo > hi`, `hi` wins.
pub fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn whole(bounds: (f32, f32)) -> Self {
        Self::new(0.0, 0.0, bounds.0, bounds.1)
    }
    fn from_edges(l: f32, t: f32, r: f32, b: f32) -> Self {
        Self::new(l, t, r - l, b - t)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
    /// This rect, a crop of a picture `bounds` big, as the fractions the
    /// file stores.
    pub fn to_fractions(&self, bounds: (f32, f32)) -> [f32; 4] {
        [self.x / bounds.0, self.y / bounds.1, self.w / bounds.0, self.h / bounds.1]
    }
    pub fn from_fractions(f: [f32; 4], bounds: (f32, f32)) -> Self {
        Self::new(f[0] * bounds.0, f[1] * bounds.1, f[2] * bounds.0, f[3] * bounds.1)
    }
    /// Covers the whole picture, give or take rounding.
    pub fn is_whole(&self, bounds: (f32, f32)) -> bool {
        let tol = 0.5;
        self.x <= tol && self.y <= tol && self.right() >= bounds.0 - tol && self.bottom() >= bounds.1 - tol
    }
    /// Kept inside a picture `bounds` big, moved rather than shrunk.
    fn moved_inside(self, bounds: (f32, f32)) -> Self {
        let w = self.w.min(bounds.0);
        let h = self.h.min(bounds.1);
        Self::new(clampf(self.x, 0.0, bounds.0 - w), clampf(self.y, 0.0, bounds.1 - h), w, h)
    }
}

/// Which part of a frame a drag holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
    /// Inside the frame: moves it (crop only).
    Move,
}

impl Handle {
    pub fn left(self) -> bool {
        matches!(self, Handle::W | Handle::NW | Handle::SW)
    }
    pub fn right(self) -> bool {
        matches!(self, Handle::E | Handle::NE | Handle::SE)
    }
    pub fn top(self) -> bool {
        matches!(self, Handle::N | Handle::NE | Handle::NW)
    }
    pub fn bottom(self) -> bool {
        matches!(self, Handle::S | Handle::SE | Handle::SW)
    }
    pub fn horizontal(self) -> bool {
        self.left() || self.right()
    }
    pub fn vertical(self) -> bool {
        self.top() || self.bottom()
    }
    pub fn corner(self) -> bool {
        self.horizontal() && self.vertical()
    }
    /// -1, 0 or 1: which way a positive x drag grows the frame.
    fn sx(self) -> f32 {
        if self.left() {
            -1.0
        } else if self.right() {
            1.0
        } else {
            0.0
        }
    }
    fn sy(self) -> f32 {
        if self.top() {
            -1.0
        } else if self.bottom() {
            1.0
        } else {
            0.0
        }
    }
    /// The corner a drag from a point toward `dx`, `dy` pulls out.
    pub fn toward(dx: f32, dy: f32) -> Handle {
        match (dx < 0.0, dy < 0.0) {
            (false, false) => Handle::SE,
            (true, false) => Handle::SW,
            (false, true) => Handle::NE,
            (true, true) => Handle::NW,
        }
    }
}

/// The handle of `frame` under (`x`, `y`): corners first, then edges, then
/// the inside. `reach` is how far outside the frame a handle can be caught;
/// inside, the edges give way so a small frame can still be moved.
pub fn handle_at(frame: Rect, x: f32, y: f32, reach: f32) -> Option<Handle> {
    let (l, t, r, b) = (frame.x, frame.y, frame.right(), frame.bottom());
    if x < l - reach || x > r + reach || y < t - reach || y > b + reach {
        return None;
    }
    let inner_x = reach.min(frame.w / 4.0);
    let inner_y = reach.min(frame.h / 4.0);
    let near_l = x <= l + inner_x;
    let near_r = x >= r - inner_x;
    let near_t = y <= t + inner_y;
    let near_b = y >= b - inner_y;
    // Corners are caught a little further in, being the handles most used.
    let corner_x = (reach * 1.5).min(frame.w / 3.0);
    let corner_y = (reach * 1.5).min(frame.h / 3.0);
    let cl = x <= l + corner_x;
    let cr = x >= r - corner_x;
    let ct = y <= t + corner_y;
    let cb = y >= b - corner_y;
    Some(match () {
        _ if cl && ct => Handle::NW,
        _ if cr && ct => Handle::NE,
        _ if cl && cb => Handle::SW,
        _ if cr && cb => Handle::SE,
        _ if near_l => Handle::W,
        _ if near_r => Handle::E,
        _ if near_t => Handle::N,
        _ if near_b => Handle::S,
        _ => Handle::Move,
    })
}

// ------------------------------------------------------------------ resize

/// What a resize snapped to, shown beside its size while dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snap {
    /// As wide as the column.
    FullWidth,
    /// The picture's own size.
    Natural,
    /// A stretch brought back to the picture's own shape.
    Shape,
}

impl Snap {
    pub fn label(self) -> &'static str {
        match self {
            Snap::FullWidth => "Full width",
            Snap::Natural => "Original size",
            Snap::Shape => "Original shape",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resized {
    pub w: f32,
    pub h: f32,
    pub snap: Option<Snap>,
}

/// The size an image on the page takes when `handle` is dragged `dx`, `dy`
/// from `start` (its drawn width and height).
///
/// * A corner keeps the image's current shape; with `shift` it stretches.
/// * A side stretches that one direction; with `shift` it keeps the shape.
///
/// `natural` is the picture's own size as shown (after its crop), used to
/// snap to it and to tell a stretch from a plain resize. The width stays
/// within [`MIN_SIZE`] and `widest` (the column).
pub fn resize(start: (f32, f32), natural: (f32, f32), handle: Handle, dx: f32, dy: f32, shift: bool, widest: f32) -> Resized {
    let widest = widest.max(MIN_SIZE);
    let (w0, h0) = (start.0.max(1.0), start.1.max(1.0));
    let natural_ratio = natural.0 / natural.1.max(1.0);
    let keep_shape = if handle.corner() { !shift } else { shift };
    if keep_shape {
        let ratio = w0 / h0;
        let w = if handle.corner() {
            // Follow the pointer along the diagonal, so the corner tracks
            // it smoothly whichever way it goes.
            let diag = (w0 * w0 + h0 * h0).sqrt();
            let along = (handle.sx() * dx * w0 + handle.sy() * dy * h0) / diag;
            w0 * (diag + along) / diag
        } else if handle.horizontal() {
            w0 + handle.sx() * dx
        } else {
            (h0 + handle.sy() * dy) * ratio
        };
        let least = MIN_SIZE.max(MIN_SIZE * ratio).min(widest);
        let mut w = clampf(w, least, widest);
        let mut snap = None;
        let unstretched = (ratio - natural_ratio).abs() <= natural_ratio * 0.01;
        if (w - widest).abs() <= SNAP {
            w = widest;
            snap = Some(Snap::FullWidth);
        } else if unstretched && natural.0 <= widest && (w - natural.0).abs() <= SNAP {
            w = natural.0;
            snap = Some(Snap::Natural);
        }
        return Resized { w, h: w / ratio, snap };
    }
    let w = if handle.horizontal() { w0 + handle.sx() * dx } else { w0 };
    let h = if handle.vertical() { h0 + handle.sy() * dy } else { h0 };
    let mut w = clampf(w, MIN_SIZE, widest);
    let mut h = clampf(h, MIN_SIZE, MAX_HEIGHT);
    let mut snap = None;
    if handle.horizontal() && (w - widest).abs() <= SNAP {
        w = widest;
        snap = Some(Snap::FullWidth);
    }
    // Dragged back near the picture's own shape: take it exactly.
    if handle.vertical() && (h - w / natural_ratio).abs() <= SNAP {
        h = w / natural_ratio;
        snap = Some(Snap::Shape);
    } else if !handle.vertical() && (w - h * natural_ratio).abs() <= SNAP && w < widest {
        w = h * natural_ratio;
        snap = Some(Snap::Shape);
    }
    Resized { w, h, snap }
}

/// Whether a `w` × `h` image is stretched off a picture of `natural`
/// shape, beyond what rounding to whole pixels explains.
pub fn is_stretched(w: f32, h: f32, natural: (f32, f32)) -> bool {
    let ratio = natural.0 / natural.1.max(1.0);
    (h - w / ratio).abs() > 1.0
}

// -------------------------------------------------------------------- crop

/// `start` dragged by `handle` over `dx`, `dy` picture pixels, inside a
/// picture `bounds` big, held to `aspect` (width over height) when given.
/// The crop never gets smaller than `least` either side.
pub fn drag_crop(start: Rect, handle: Handle, dx: f32, dy: f32, aspect: Option<f32>, bounds: (f32, f32), least: f32) -> Rect {
    let (bw, bh) = bounds;
    let least = least.min(bw).min(bh).max(1.0);
    if handle == Handle::Move {
        return Rect::new(start.x + dx, start.y + dy, start.w, start.h).moved_inside(bounds);
    }
    let (l, t, r, b) = (start.x, start.y, start.right(), start.bottom());
    let Some(a) = aspect.filter(|a| a.is_finite() && *a > 0.0) else {
        let l2 = if handle.left() { clampf(l + dx, 0.0, r - least) } else { l };
        let r2 = if handle.right() { clampf(r + dx, l + least, bw) } else { r };
        let t2 = if handle.top() { clampf(t + dy, 0.0, b - least) } else { t };
        let b2 = if handle.bottom() { clampf(b + dy, t + least, bh) } else { b };
        let mut rect = Rect::from_edges(l2, t2, r2, b2);
        // Squeezed against the picture's edge: grow back the other way.
        if rect.w < least {
            if handle.left() {
                rect.x = rect.right() - least;
            }
            rect.w = least;
        }
        if rect.h < least {
            if handle.top() {
                rect.y = rect.bottom() - least;
            }
            rect.h = least;
        }
        return rect.moved_inside(bounds);
    };
    // Held to a shape. The side (or corner) across from the handle stays
    // put; an edge handle grows the other direction about the middle.
    let least_w = least.max(least * a);
    let (cx, cy) = start.center();
    let (w, h) = if handle.corner() {
        let ax = if handle.left() { r } else { l };
        let ay = if handle.top() { b } else { t };
        let room_x = if handle.left() { ax } else { bw - ax };
        let room_y = if handle.top() { ay } else { bh - ay };
        let wanted = (start.w + handle.sx() * dx).max((start.h + handle.sy() * dy) * a);
        let w = clampf(wanted, least_w, room_x.min(room_y * a));
        let h = w / a;
        let x = if handle.left() { ax - w } else { ax };
        let y = if handle.top() { ay - h } else { ay };
        return Rect::new(x, y, w, h).moved_inside(bounds);
    } else if handle.horizontal() {
        let ax = if handle.left() { r } else { l };
        let room_x = if handle.left() { ax } else { bw - ax };
        let room_y = 2.0 * cy.min(bh - cy);
        let w = clampf(start.w + handle.sx() * dx, least_w, room_x.min(room_y * a));
        (w, w / a)
    } else {
        let ay = if handle.top() { b } else { t };
        let room_y = if handle.top() { ay } else { bh - ay };
        let room_x = 2.0 * cx.min(bw - cx);
        let h = clampf(start.h + handle.sy() * dy, least_w / a, room_y.min(room_x / a));
        (h * a, h)
    };
    let x = if handle.left() {
        r - w
    } else if handle.right() {
        l
    } else {
        cx - w / 2.0
    };
    let y = if handle.top() {
        b - h
    } else if handle.bottom() {
        t
    } else {
        cy - h / 2.0
    };
    Rect::new(x, y, w, h).moved_inside(bounds)
}

/// A new crop drawn from `from` toward `dx`, `dy` (picture pixels).
pub fn draw_crop(from: (f32, f32), dx: f32, dy: f32, aspect: Option<f32>, bounds: (f32, f32), least: f32) -> Rect {
    let seed = Rect::new(clampf(from.0, 0.0, bounds.0), clampf(from.1, 0.0, bounds.1), 0.0, 0.0);
    drag_crop(seed, Handle::toward(dx, dy), dx, dy, aspect, bounds, least)
}

/// The largest crop of shape `aspect` in a picture `bounds` big, centred
/// where `around` is as far as the picture allows.
pub fn fit_aspect(around: Rect, aspect: f32, bounds: (f32, f32)) -> Rect {
    let (bw, bh) = bounds;
    let (w, h) = if bw / bh > aspect { (bh * aspect, bh) } else { (bw, bw / aspect) };
    let (cx, cy) = around.center();
    Rect::new(cx - w / 2.0, cy - h / 2.0, w, h).moved_inside(bounds)
}

/// The size an image on the page should have after its crop changes from
/// `old` to `new` (fractions), so the part still shown keeps its scale on
/// the page. `drawn` is its size on the page now; the result is kept within
/// `widest`, scaled down as a whole if it would be wider.
pub fn size_after_crop(drawn: (f32, f32), old: [f32; 4], new: [f32; 4], widest: f32) -> (f32, f32) {
    let mut w = drawn.0 * new[2] / old[2].max(1e-4);
    let mut h = drawn.1 * new[3] / old[3].max(1e-4);
    // A small part of a picture is not left a speck on the page: it stays
    // at least as wide as [`MIN_CROPPED`] (or as it was, when narrower).
    let floor = MIN_CROPPED.min(drawn.0);
    if w < floor {
        h *= floor / w.max(1e-4);
        w = floor;
    }
    if w > widest && widest > 0.0 {
        h *= widest / w;
        w = widest;
    }
    (w.max(1.0), h.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn handles_are_found_at_the_edges() {
        let frame = Rect::new(100., 100., 200., 100.);
        assert_eq!(handle_at(frame, 300., 200., 10.), Some(Handle::SE));
        assert_eq!(handle_at(frame, 95., 95., 10.), Some(Handle::NW));
        assert_eq!(handle_at(frame, 101., 150., 10.), Some(Handle::W));
        assert_eq!(handle_at(frame, 200., 150., 10.), Some(Handle::Move));
        assert_eq!(handle_at(frame, 200., 100., 10.), Some(Handle::N));
        assert_eq!(handle_at(frame, 50., 150., 10.), None);
        // A tiny frame can still be moved from its middle.
        let tiny = Rect::new(0., 0., 24., 24.);
        assert_eq!(handle_at(tiny, 12., 12., 10.), Some(Handle::Move));
    }

    #[test]
    fn a_corner_keeps_the_shape_and_follows_the_diagonal() {
        let natural = (800., 400.);
        let r = resize((400., 200.), natural, Handle::SE, 100., 50., false, 1000.);
        assert!(close(r.w, 500.) && close(r.h, 250.), "{r:?}");
        // The top-left corner grows toward the top left.
        let r = resize((400., 200.), natural, Handle::NW, -100., -50., false, 1000.);
        assert!(close(r.w, 500.) && close(r.h, 250.), "{r:?}");
        // Shift on a corner stretches both ways.
        let r = resize((400., 200.), natural, Handle::SE, 100., 100., true, 1000.);
        assert_eq!((r.w, r.h), (500., 300.));
    }

    #[test]
    fn a_side_stretches_and_shift_keeps_the_shape() {
        let natural = (800., 400.);
        let r = resize((400., 200.), natural, Handle::S, 0., 60., false, 1000.);
        assert_eq!((r.w, r.h), (400., 260.));
        let r = resize((400., 200.), natural, Handle::E, 100., 0., true, 1000.);
        assert_eq!((r.w, r.h), (500., 250.));
        // The left side grows to the left.
        let r = resize((400., 200.), natural, Handle::W, -60., 0., false, 1000.);
        assert_eq!((r.w, r.h), (460., 200.));
    }

    #[test]
    fn resizing_snaps_and_stays_in_bounds() {
        let natural = (300., 150.);
        // Near the column's width: exactly it.
        let r = resize((400., 200.), natural, Handle::E, 195., 0., true, 600.);
        assert_eq!((r.w, r.snap), (600., Some(Snap::FullWidth)));
        // Near the picture's own width: exactly it.
        let r = resize((400., 200.), natural, Handle::SE, -96., -48., false, 600.);
        assert_eq!((r.w, r.snap), (300., Some(Snap::Natural)));
        // A stretch dragged back near the picture's shape loses it.
        let r = resize((400., 260.), natural, Handle::S, 0., -57., false, 600.);
        assert_eq!((r.h, r.snap), (200., Some(Snap::Shape)));
        // Never wider than the column, never under the least.
        let r = resize((400., 200.), natural, Handle::E, 900., 0., true, 600.);
        assert_eq!(r.w, 600.);
        let r = resize((400., 200.), natural, Handle::SE, -900., -900., false, 600.);
        assert_eq!((r.w, r.h), (64., 32.));
        let r = resize((400., 200.), natural, Handle::S, 0., -900., false, 600.);
        assert_eq!(r.h, MIN_SIZE);
    }

    #[test]
    fn stretched_is_told_from_rounding() {
        assert!(!is_stretched(333., 167., (1000., 500.)));
        assert!(is_stretched(333., 200., (1000., 500.)));
    }

    #[test]
    fn a_free_crop_moves_the_dragged_edges_inside_the_picture() {
        let start = Rect::new(100., 100., 200., 100.);
        let b = (400., 300.);
        assert_eq!(drag_crop(start, Handle::SE, 50., 20., None, b, 10.), Rect::new(100., 100., 250., 120.));
        assert_eq!(drag_crop(start, Handle::NW, -500., -500., None, b, 10.), Rect::new(0., 0., 300., 200.));
        assert_eq!(drag_crop(start, Handle::Move, 500., 0., None, b, 10.), Rect::new(200., 100., 200., 100.));
        // Dragged past the opposite edge, it stops at the least size.
        assert_eq!(drag_crop(start, Handle::E, -500., 0., None, b, 10.), Rect::new(100., 100., 10., 100.));
    }

    #[test]
    fn a_held_crop_keeps_its_shape() {
        let b = (400., 300.);
        let start = Rect::new(0., 0., 100., 100.);
        let c = drag_crop(start, Handle::SE, 50., 0., Some(1.0), b, 10.);
        assert_eq!((c.w, c.h), (150., 150.));
        // As far as the picture lets it.
        let c = drag_crop(start, Handle::SE, 900., 0., Some(1.0), b, 10.);
        assert_eq!((c.w, c.h), (300., 300.));
        // An edge grows the other way about the middle.
        let start = Rect::new(100., 100., 100., 100.);
        let c = drag_crop(start, Handle::E, 40., 0., Some(1.0), b, 10.);
        assert_eq!(c, Rect::new(100., 80., 140., 140.));
        let c = fit_aspect(Rect::whole(b), 16.0 / 9.0, b);
        assert_eq!(c, Rect::new(0., 37.5, 400., 225.));
    }

    #[test]
    fn a_crop_can_be_drawn_any_way() {
        let b = (400., 300.);
        assert_eq!(draw_crop((100., 100.), 50., 40., None, b, 10.), Rect::new(100., 100., 50., 40.));
        assert_eq!(draw_crop((100., 100.), -50., -40., None, b, 10.), Rect::new(50., 60., 50., 40.));
        let c = draw_crop((100., 100.), 80., 10., Some(2.0), b, 10.);
        assert_eq!((c.w, c.h), (80., 40.));
        // Started at the very edge, it never panics and stays inside.
        let c = draw_crop((400., 300.), 30., 30., None, b, 10.);
        assert!(c.right() <= 400. && c.bottom() <= 300. && c.w >= 1.0);
    }

    #[test]
    fn a_crop_keeps_the_scale_on_the_page() {
        // Half the width kept: half as wide on the page.
        assert_eq!(size_after_crop((600., 300.), [0., 0., 1., 1.], [0., 0., 0.5, 1.], 600.), (300., 300.));
        // A tiny part is kept readable.
        assert_eq!(size_after_crop((400., 200.), [0., 0., 1., 1.], [0., 0., 0.1, 0.2], 600.), (240., 240.));
        // Uncropped again from a half: twice as wide, but held to the column.
        assert_eq!(size_after_crop((400., 200.), [0., 0., 0.5, 1.], [0., 0., 1., 1.], 600.), (600., 150.));
    }

    #[test]
    fn fractions_round_trip() {
        let b = (800., 600.);
        let r = Rect::new(80., 60., 400., 300.);
        assert_eq!(Rect::from_fractions(r.to_fractions(b), b), r);
        assert!(Rect::whole(b).is_whole(b));
        assert!(!r.is_whole(b));
    }
}
