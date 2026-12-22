//! zeron's floating scrollbar, ported.
//!
//! A thin thumb over the scroll viewport's right edge: scrolling shows it
//! (wherever the pointer is), it lingers [`LINGER_MS`], fades over
//! [`FADE_MS`], and disappears — but a hover or a drag holds it open, and it
//! never hides under the pointer. The thumb widens and brightens when
//! active. Ports zeron's `MenuScrollbar` from `crates/ui/src/popover.rs`
//! (MIT, (c) 2026 Wing); markview's palette and list APIs stand in for
//! zeron's.
//!
//! Hosts own one [`ScrollbarState`], compute [`Metrics`] from their scroller
//! each render (the virtualized list exposes its geometry through
//! `viewport_bounds` / `max_offset_for_scrollbar` / `set_offset_from_scrollbar`;
//! plain scroll containers go through a tracked [`gpui_kit::ScrollHandle`]),
//! note the frame's position, keep [`schedule_hide`] armed, and attach the
//! six pointer listeners to the strip this module renders.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Pixels, Point, ScrollHandle, Window, div, px};

use crate::theme::Palette;

/// Space between the track's edge and the viewport's.
pub const TRACK_INSET: f32 = 4.0;
/// Width of the (invisible) strip that catches pointer traffic.
pub const HIT_WIDTH: f32 = 10.0;
/// The resting thumb's width.
pub const THUMB_WIDTH: f32 = 3.0;
/// The thumb's width while hovered or dragged.
pub const HOVER_THUMB_WIDTH: f32 = 5.0;
/// Below this the thumb stops shrinking.
pub const MIN_THUMB: f32 = 24.0;
/// How long the rail stays fully visible after scroll motion stops.
pub const LINGER_MS: u64 = 1400;
/// How long the fade out takes after the linger window.
pub const FADE_MS: u64 = 260;
/// Repaint cadence through the fade window.
const FADE_FRAME_MS: u64 = 16;

/// Geometry of the floating thumb for a scroll viewport at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub track_height: f32,
    pub thumb_top: f32,
    pub thumb_height: f32,
    pub max_scroll: f32,
}

impl Metrics {
    /// Distance the thumb itself can travel.
    pub fn travel(self) -> f32 {
        (self.track_height - self.thumb_height).max(0.0)
    }

    /// Pure geometry from the viewport and scroll distances. `None` when the
    /// content fits or the viewport is too small to hold a track.
    pub fn from_viewport(
        viewport_height: f32,
        max_scroll: f32,
        current_scroll: f32,
    ) -> Option<Self> {
        let max_scroll = max_scroll.max(0.0);
        if viewport_height <= 0.0 || max_scroll <= 0.0 {
            return None;
        }
        let track_height = (viewport_height - TRACK_INSET * 2.0).max(0.0);
        if track_height <= 0.0 {
            return None;
        }
        let content_height = viewport_height + max_scroll;
        let thumb_height = (track_height * viewport_height / content_height)
            .max(MIN_THUMB)
            .min(track_height);
        let current_scroll = current_scroll.clamp(0.0, max_scroll);
        let travel = (track_height - thumb_height).max(0.0);
        Some(Self {
            track_height,
            thumb_top: travel * current_scroll / max_scroll,
            thumb_height,
            max_scroll,
        })
    }

    /// [`Self::from_viewport`] from raw viewport/content extents and the
    /// current offset.
    pub fn from_parts(viewport_height: f32, content_height: f32, offset_y: f32) -> Option<Self> {
        Self::from_viewport(viewport_height, content_height - viewport_height, offset_y)
    }

    /// Metrics from a tracked scroll handle's live bounds and offset.
    pub fn from_handle(handle: &ScrollHandle) -> Option<Self> {
        let bounds = handle.bounds();
        // GPUI stores the maximum as a positive distance; the live offset is
        // negative while content moves upward.
        let max_scroll = f32::from(handle.max_offset().y).max(0.0);
        let current_scroll = (-f32::from(handle.offset().y)).clamp(0.0, max_scroll);
        Self::from_viewport(f32::from(bounds.size.height), max_scroll, current_scroll)
    }
}

/// Marker for GPUI's captured drag stream; the grab geometry stays in
/// [`ScrollbarState`] so a track click can center the thumb first.
pub struct ScrollbarDrag;

/// Invisible drag ghost: scrollbar drags manipulate the existing thumb.
pub struct ScrollbarDragGhost;

impl gpui_kit::Render for ScrollbarDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        gpui_kit::Empty
    }
}

/// Hover/drag interaction state for one floating scrollbar, owned by the
/// view that renders the scroller. Scrolling shows the rail with or without
/// hover; hovering alone shows nothing.
#[derive(Default)]
pub struct ScrollbarState {
    list_hovered: bool,
    bar_hovered: bool,
    grab: Option<f32>,
    /// Last seen scroll position — a change marks fresh scroll activity.
    last_scroll_y: Option<f32>,
    /// When that change was seen.
    last_scroll_at: Option<Instant>,
    /// When the in-flight hide wake-up fires; one wake is in flight at a
    /// time, and its render re-arms while the countdown runs.
    hide_wake_at: Option<Instant>,
}

impl ScrollbarState {
    /// Record scroll activity from a tracked handle. Call once per render
    /// before taking metrics; a changed offset marks the rail as recently
    /// scrolled.
    pub fn note_scroll(&mut self, handle: &ScrollHandle) {
        self.note_scroll_offset(-f32::from(handle.offset().y));
    }

    /// The same for owners whose scroll position is not a handle — any value
    /// that changes exactly when the visible scroll position does.
    pub fn note_scroll_offset(&mut self, position: f32) {
        let at = Instant::now();
        match self.last_scroll_y {
            // First observation: establish the baseline only — a fresh mount
            // reporting its initial offset is not scrolling.
            None => self.last_scroll_y = Some(position),
            Some(previous) if previous != position => {
                self.last_scroll_y = Some(position);
                self.last_scroll_at = Some(at);
            }
            Some(_) => {}
        }
    }

    /// Forget the baseline entirely: the next observation settles without
    /// marking motion (e.g. after a programmatic scroll).
    pub fn clear_scroll_baseline(&mut self) {
        self.last_scroll_y = None;
        self.last_scroll_at = None;
    }

    /// Whether the rail paints at all: a drag or a track-hover holds it
    /// open, otherwise recent scroll motion does.
    pub fn visible(&self) -> bool {
        self.grab.is_some() || self.bar_hovered || self.scroll_countdown(Instant::now())
    }

    /// 1 → 0 across the fade window once the scroll motion stops; full while
    /// a drag or a track-hover holds the rail open.
    pub fn fade(&self) -> f32 {
        if self.grab.is_some() || self.bar_hovered {
            return 1.0;
        }
        let Some(at) = self.last_scroll_at else {
            return 0.0;
        };
        let elapsed = at.elapsed().as_millis() as f32;
        let linger = LINGER_MS as f32;
        let fade = FADE_MS as f32;
        (1.0 - (elapsed - linger) / fade).clamp(0.0, 1.0)
    }

    fn scroll_countdown(&self, now: Instant) -> bool {
        self.last_scroll_at.is_some_and(|at| {
            now.duration_since(at) < Duration::from_millis(LINGER_MS + FADE_MS)
        })
    }

    fn animating_at(&self, now: Instant) -> bool {
        self.grab.is_none() && !self.bar_hovered && self.scroll_countdown(now)
    }

    fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        if !self.animating_at(now) {
            return None;
        }
        let linger = Duration::from_millis(LINGER_MS);
        let total = Duration::from_millis(LINGER_MS + FADE_MS);
        let motion = self.last_scroll_at?;
        let elapsed = now.duration_since(motion);
        if elapsed < linger {
            Some(motion + linger)
        } else if elapsed < total {
            Some(now + Duration::from_millis(FADE_FRAME_MS))
        } else {
            None
        }
    }

    fn arm_hide_timer(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let Some(wake) = self.next_wake_at(now) else {
            self.hide_wake_at = None;
            return None;
        };
        if self.hide_wake_at.is_some_and(|pending| pending > now) {
            return None;
        }
        self.hide_wake_at = Some(wake);
        Some(wake - now)
    }

    /// Whether the thumb carries the expanded/stronger treatment.
    pub fn active(&self) -> bool {
        self.bar_hovered || self.grab.is_some()
    }

    /// The pointer entered/left the LIST. Returns whether anything changed.
    pub fn set_list_hovered(&mut self, hovered: bool) -> bool {
        if self.list_hovered == hovered {
            return false;
        }
        self.list_hovered = hovered;
        if !hovered && self.grab.is_none() && self.bar_hovered {
            // Leaving the host straight off the track: restart the linger so
            // the rail doesn't vanish under a departing pointer.
            self.bar_hovered = false;
            self.last_scroll_at = Some(Instant::now());
        }
        true
    }

    /// The pointer entered/left the RAIL. Keeps the active treatment while a
    /// captured drag travels outside. Returns whether anything changed.
    pub fn set_bar_hovered(&mut self, hovered: bool) -> bool {
        let active = hovered || self.grab.is_some();
        if self.bar_hovered == active {
            return false;
        }
        self.bar_hovered = active;
        if !active {
            self.last_scroll_at = Some(Instant::now());
        }
        true
    }

    /// A press landed on the rail at `pointer_y`: pressing the thumb keeps
    /// its relative position, pressing the track centers the thumb under the
    /// pointer first. `track_top` is the window y of the scroller's bounds.
    pub fn begin_press(&mut self, metrics: &Metrics, track_top: Pixels, pointer_y: Pixels) {
        let pointer_in_track = f32::from(pointer_y - track_top) - TRACK_INSET;
        let grab_offset = if (metrics.thumb_top..=metrics.thumb_top + metrics.thumb_height)
            .contains(&pointer_in_track)
        {
            pointer_in_track - metrics.thumb_top
        } else {
            metrics.thumb_height / 2.0
        };
        self.grab = Some(grab_offset);
    }

    /// An engaged drag's target scroll position as a fraction of
    /// `metrics.max_scroll`. `None` when no drag is engaged; a full-track
    /// thumb (zero travel) always targets 0.
    pub fn drag_target(
        &self,
        metrics: &Metrics,
        track_top: Pixels,
        pointer_y: Pixels,
    ) -> Option<f32> {
        let grab_offset = self.grab?;
        let pointer_in_track = f32::from(pointer_y - track_top) - TRACK_INSET;
        let thumb_top = (pointer_in_track - grab_offset).clamp(0.0, metrics.travel());
        Some(if metrics.travel() <= 0.0 {
            0.0
        } else {
            thumb_top / metrics.travel()
        })
    }

    /// The press ended anywhere: drop the drag. Returns whether anything
    /// changed.
    pub fn end_press(&mut self) -> bool {
        self.grab = None;
        // Releasing a drag lingers like a stopped scroll.
        self.last_scroll_at = Some(Instant::now());
        if !self.list_hovered && self.bar_hovered {
            self.bar_hovered = false;
            true
        } else {
            false
        }
    }

    /// The positioned rail visuals: a full-height hit strip on the right
    /// with the thumb inside. `None` while hidden or the content fits.
    /// `.id(...)` and the pointer listeners are the host's to add.
    pub fn render_strip(&self, theme: &Palette, metrics: Metrics) -> Option<Div> {
        self.render_strip_with_inset(theme, metrics, 0.0)
    }

    pub fn render_strip_with_inset(&self, theme: &Palette, metrics: Metrics, top_inset: f32) -> Option<Div> {
        if !self.visible() {
            return None;
        }
        let active = self.active();
        let thumb_width = if active {
            HOVER_THUMB_WIDTH
        } else {
            THUMB_WIDTH
        };
        Some(
            div()
                .absolute()
                .top(px(top_inset))
                .bottom(px(0.0))
                .right(px(0.0))
                .w(px(HIT_WIDTH))
                // Post-scroll fade: full while hovered/held, then 1 → 0
                // across the fade window.
                .opacity(self.fade())
                // The thumb is absolute inside a fixed-width hit rail, so
                // hover expansion never reflows rows.
                .child(
                    div()
                        .id("scrollbar-thumb")
                        .absolute()
                        .top(px(TRACK_INSET + metrics.thumb_top))
                        .right(px(2.0))
                        .w(px(thumb_width))
                        .h(px(metrics.thumb_height))
                        .rounded(px(thumb_width / 2.0))
                        .bg(theme.text_faint.opacity(if active { 0.68 } else { 0.5 }))
                        .hover(|s| s.bg(theme.text_faint.opacity(0.85))),
                ),
        )
    }
}

/// Keep wake-ups scheduled while a linger/fade countdown runs: one wake at
/// the end of the linger, then frame-cadence wakes through the fade. Call
/// once per render after noting the frame's scroll position.
pub fn schedule_hide<T: 'static>(bar: &mut ScrollbarState, cx: &mut Context<T>) {
    let Some(delay) = bar.arm_hide_timer() else {
        return;
    };
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(delay).await;
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
}

/// The view-side halves of one floating rail. Implement on the view that
/// owns the scroller; [`rail`] folds the whole treatment — activity note,
/// hide scheduling, metrics, visuals, and the six pointer listeners — into
/// one call. The defaults cover handle-backed scrollers; virtualized lists
/// override the geometry hooks.
pub trait ScrollRailHost: 'static {
    /// The rail's hover/drag interaction state.
    fn rail_bar(&mut self) -> &mut ScrollbarState;

    /// Top inset (in px) so the scrollbar rail starts below an overlaid header bar.
    fn rail_top_inset(&self) -> f32 {
        0.0
    }

    /// The scroll handle feeding the rail; `None` for handle-less owners,
    /// which override [`Self::rail_metrics`] and the press/drag hooks.
    fn rail_scroll(&self) -> Option<ScrollHandle> {
        None
    }

    /// Record this frame's scroll activity and return the rail geometry.
    /// `None` while the content fits.
    fn rail_metrics(&mut self) -> Option<Metrics> {
        let scroll = self.rail_scroll()?;
        self.rail_bar().note_scroll(&scroll);
        let top_inset = self.rail_top_inset();
        let viewport = (f32::from(scroll.bounds().size.height) - top_inset).max(0.0);
        let max_scroll = f32::from(scroll.max_offset().y);
        let scroll_top = -f32::from(scroll.offset().y);
        Metrics::from_viewport(viewport, max_scroll, scroll_top)
    }

    /// A press landed on the rail at window-y `pointer_y`; `true` when it
    /// engaged a drag.
    fn rail_press(&mut self, pointer_y: Pixels) -> bool {
        let Some(scroll) = self.rail_scroll() else {
            return false;
        };
        let top_inset = self.rail_top_inset();
        let viewport = (f32::from(scroll.bounds().size.height) - top_inset).max(0.0);
        let max_scroll = f32::from(scroll.max_offset().y);
        let scroll_top = -f32::from(scroll.offset().y);
        let Some(metrics) = Metrics::from_viewport(viewport, max_scroll, scroll_top) else {
            return false;
        };
        let track_top = scroll.bounds().top() + px(top_inset);
        self.rail_bar().begin_press(&metrics, track_top, pointer_y);
        self.rail_drag_to(pointer_y)
    }

    /// The press ended anywhere; hosts that hold scroll-drag state release it
    /// by overriding this.
    fn rail_end_press(&mut self) {
        self.rail_bar().end_press();
    }

    /// An engaged drag moved to window-y `pointer_y`; `true` when it moved
    /// the scroll position.
    fn rail_drag_to(&mut self, pointer_y: Pixels) -> bool {
        let Some(scroll) = self.rail_scroll() else {
            return false;
        };
        let top_inset = self.rail_top_inset();
        let viewport = (f32::from(scroll.bounds().size.height) - top_inset).max(0.0);
        let max_scroll = f32::from(scroll.max_offset().y);
        let scroll_top = -f32::from(scroll.offset().y);
        let Some(metrics) = Metrics::from_viewport(viewport, max_scroll, scroll_top) else {
            return false;
        };
        let Some(fraction) = self
            .rail_bar()
            .drag_target(&metrics, scroll.bounds().top() + px(top_inset), pointer_y)
        else {
            return false;
        };
        let offset = scroll.offset();
        scroll.set_offset(Point::new(offset.x, px(-fraction * metrics.max_scroll)));
        true
    }
}

/// The whole floating-scrollbar treatment for any [`ScrollRailHost`] view:
/// note the frame's scroll activity, keep the hide countdown scheduled,
/// render the rail, and wire the six pointer listeners (strip hover, press,
/// drag capture, drag move, and both mouse-up ends) onto it. The drag-move
/// listener rides on the strip itself — gpui dispatches the captured drag
/// stream to it wherever the pointer travels. `None` while the rail is
/// hidden or the content fits; the host keeps only its list-hover listener.
pub fn rail<V: ScrollRailHost>(
    host: &mut V,
    id: &'static str,
    theme: &Palette,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let metrics = host.rail_metrics()?;
    schedule_hide(host.rail_bar(), cx);
    let top_inset = host.rail_top_inset();
    let strip = host.rail_bar().render_strip_with_inset(theme, metrics, top_inset)?;
    Some(
        strip
            .id(id)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.rail_bar().set_bar_hovered(*hovered) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseDownEvent, _, cx| {
                    if this.rail_press(event.position.y) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_drag(ScrollbarDrag, |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| ScrollbarDragGhost)
            })
            .on_drag_move(cx.listener(
                |this, event: &gpui_kit::DragMoveEvent<ScrollbarDrag>, _, cx| {
                    if this.rail_drag_to(event.event.position.y) {
                        cx.notify();
                    }
                },
            ))
            .on_mouse_up_out(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _: &gpui_kit::MouseUpEvent, _, cx| {
                    this.rail_end_press();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _: &gpui_kit::MouseUpEvent, _, cx| {
                    this.rail_end_press();
                    cx.notify();
                }),
            )
            .into_any_element(),
    )
}
