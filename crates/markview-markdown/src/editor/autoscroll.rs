//! markview: the page scrolls by itself while a selection is dragged past
//! its top or bottom edge, the way a browser does.
//!
//! How fast depends on how far the pointer is into the edge band, and
//! further still once it is past the page (over the top bar, or out of the
//! window). The speed eases toward that target rather than jumping to it, so
//! the scroll gathers pace and settles smoothly when the pointer comes back.
//!
//! The scroll moves the text under a pointer that holds still, so every
//! frame the last pointer position is sent to the window again as a move:
//! whatever owns the drag (a block's input, a table's cells, the block
//! selection) extends the selection to what is under it now.

use std::time::{Duration, Instant};


use gpui_kit::{
    Bounds, Context, Modifiers, MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point, Task,
    Window, point, px,
};

use super::view::NotionEditor;

/// The band inside the page's top and bottom edges where scrolling starts.
const EDGE_BAND: f32 = 40.;
/// Speed (px/s) at the page's very edge.
const EDGE_SPEED: f32 = 700.;
/// Extra speed for every pixel the pointer is past the page's edge.
const PAST_EDGE_GAIN: f32 = 14.;
/// The fastest the page ever moves (px/s).
const MAX_SPEED: f32 = 5200.;
/// How quickly the speed follows its target: the time it takes to get most
/// of the way there.
const EASE_SECONDS: f32 = 0.11;
/// Below this (px/s), with nothing pulling, the scroll has stopped.
const REST_SPEED: f32 = 8.;
const FRAME: Duration = Duration::from_millis(16);

/// The speed a pointer at `y` asks for, in px/s: negative scrolls toward the
/// top of the document, positive toward the end, zero away from the edges.
pub fn target_speed(y: Pixels, page: Bounds<Pixels>) -> f32 {
    let y = f32::from(y);
    let top = f32::from(page.top());
    let bottom = f32::from(page.bottom());
    // A page shorter than two bands only scrolls once the pointer leaves it.
    let band = EDGE_BAND.min(((bottom - top) / 4.).max(0.));
    let speed = |depth: f32| {
        // Into the band the speed grows gently (squared), so a pointer that
        // only grazes the edge creeps; past the page it grows with distance.
        let inside = (depth / band.max(1.)).min(1.);
        let past = (depth - band).max(0.);
        (EDGE_SPEED * inside * inside + PAST_EDGE_GAIN * past).min(MAX_SPEED)
    };
    if y < top + band {
        -speed(top + band - y)
    } else if y > bottom - band {
        speed(y - (bottom - band))
    } else {
        0.
    }
}

/// One step of the eased speed: `speed` moved toward `target` over `dt`.
pub fn ease(speed: f32, target: f32, dt: f32) -> f32 {
    let follow = 1. - (-dt / EASE_SECONDS).exp();
    speed + (target - speed) * follow
}

/// A running edge scroll.
pub struct EdgeScroll {
    /// Where the pointer was last seen, in window coordinates.
    pub(crate) pointer: Point<Pixels>,
    pub(crate) modifiers: Modifiers,
    pub(crate) target: f32,
    speed: f32,
    last_tick: Instant,
    /// Scroll left over below a whole pixel, carried to the next frame.
    carry: f32,
    _task: Task<()>,
}

impl NotionEditor {
    /// A drag moved to `position`: start, steer or let go of the edge
    /// scroll. Only a selection drag (a press anchored in the document)
    /// scrolls.
    pub(crate) fn steer_edge_scroll(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.page_scroll.bounds();
        if self.mouse_anchor.is_none() || page.size.height <= px(0.) {
            self.stop_edge_scroll();
            return;
        }
        let target = target_speed(position.y, page);
        if let Some(scroll) = self.edge_scroll.as_mut() {
            scroll.pointer = position;
            scroll.modifiers = modifiers;
            scroll.target = target;
            return;
        }
        if target == 0. {
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                // First the pointer, against the page as last painted, so
                // the selection reaches what scrolled under it; then the
                // next bit of scroll.
                let Ok(Some((pointer, modifiers))) = this.update(cx, |this, _| {
                    this.edge_scroll.as_ref().map(|scroll| (scroll.pointer, scroll.modifiers))
                }) else {
                    break;
                };
                let moved = cx.update(|window, cx| {
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: pointer,
                            pressed_button: Some(MouseButton::Left),
                            modifiers,
                        }),
                        cx,
                    );
                });
                if moved.is_err() {
                    break;
                }
                let going = this
                    .update(cx, |this, cx| this.edge_scroll_tick(cx))
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        });
        self.edge_scroll = Some(EdgeScroll {
            pointer: position,
            modifiers,
            target,
            speed: 0.,
            last_tick: cx.background_executor().now(),
            carry: 0.,
            _task: task,
        });
    }

    /// Move the page by one frame of the edge scroll. `false` once it has
    /// come to rest or the drag is over.
    fn edge_scroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mouse_anchor.is_none() {
            self.edge_scroll = None;
            return false;
        }
        let Some(scroll) = self.edge_scroll.as_mut() else {
            return false;
        };
        // The executor's clock: the real one, or a test's.
        let now = cx.background_executor().now();
        let dt = (now - scroll.last_tick).as_secs_f32().min(0.1);
        scroll.last_tick = now;
        scroll.speed = ease(scroll.speed, scroll.target, dt);
        if scroll.target == 0. && scroll.speed.abs() < REST_SPEED {
            self.edge_scroll = None;
            return false;
        }
        let step = scroll.speed * dt + scroll.carry;
        let whole = step.trunc();
        scroll.carry = step - whole;
        if whole != 0. {
            // The page's offset is negative going down.
            let max = self.page_scroll.max_offset().y;
            let mut offset = self.page_scroll.offset();
            let next = (offset.y - px(whole)).clamp(-max, px(0.));
            if next == offset.y {
                // At the top or the end: nothing more to scroll to.
                scroll.speed = 0.;
                scroll.carry = 0.;
            } else {
                offset.y = next;
                self.page_scroll.set_offset(point(offset.x, offset.y));
                cx.notify();
            }
        }
        true
    }

    pub(crate) fn stop_edge_scroll(&mut self) {
        self.edge_scroll = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;

    fn page() -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(100.)), size(px(800.), px(600.)))
    }

    #[test]
    fn still_in_the_middle_of_the_page() {
        assert_eq!(target_speed(px(400.), page()), 0.);
        assert_eq!(target_speed(px(100. + EDGE_BAND + 1.), page()), 0.);
        assert_eq!(target_speed(px(700. - EDGE_BAND - 1.), page()), 0.);
    }

    #[test]
    fn faster_the_further_past_the_edge() {
        let near = target_speed(px(690.), page());
        let edge = target_speed(px(700.), page());
        let past = target_speed(px(760.), page());
        let far = target_speed(px(2000.), page());
        assert!(0. < near && near < edge && edge < past && past <= far);
        assert_eq!(far, MAX_SPEED);
        assert!((edge - EDGE_SPEED).abs() < 0.01);
    }

    #[test]
    fn up_is_the_mirror_of_down() {
        let up = target_speed(px(100. - 30.), page());
        let down = target_speed(px(700. + 30.), page());
        assert!(up < 0.);
        assert!((up + down).abs() < 0.01);
    }

    #[test]
    fn speed_eases_toward_its_target() {
        let mut speed = 0.;
        let mut last = 0.;
        for _ in 0..10 {
            speed = ease(speed, 1000., 0.016);
            assert!(speed > last && speed < 1000.);
            last = speed;
        }
        for _ in 0..200 {
            speed = ease(speed, 0., 0.016);
        }
        assert!(speed.abs() < REST_SPEED);
    }
}
