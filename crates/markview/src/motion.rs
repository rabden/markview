//! Transitions and animation, powered by gpui-motion (`gpui-ce-motion`).
//!
//! markview's gpui-kit 0.8 window stack is a different GPUI build than the
//! one gpui-motion's native adapters target, so we use the library's portable
//! core: it owns the springs, tweens, and interruption math, and we drive the
//! clock ourselves — sampling during render with an `Instant` epoch and
//! requesting the next animation frame while a transition is still moving.
//! Reduced motion snaps straight to the final state, as gpui-motion does
//! natively.

use std::time::{Duration, Instant};

use gpui_ce_motion::{Easing, Frame, Motion, MotionState, Spring, Target, Transition};
use gpui_kit::{App, Styled, px};

use crate::theme::Palette;

/// Re-export so callers can build ad-hoc declarations without importing the
/// crate directly.
pub use gpui_ce_motion::Target as MotionTarget;

/// One logical object's retained motion history plus the clock it samples.
pub struct Animator {
    state: MotionState,
    epoch: Instant,
}

impl Default for Animator {
    fn default() -> Self {
        Self::new()
    }
}

impl Animator {
    pub fn new() -> Self {
        Self {
            state: MotionState::default(),
            epoch: Instant::now(),
        }
    }

    /// Sample `motion` at the time this animator has been alive. Identical
    /// targets do not restart; changed ones interrupt from the current
    /// presentation, springs keeping their velocity.
    pub fn sample(&mut self, motion: Motion, reduced_motion: bool) -> Frame {
        self.state.sample(motion, self.epoch.elapsed(), reduced_motion)
    }
}

/// The resolved reduced-motion preference, from the palette (settings, with
/// the system preference standing in when unset).
pub fn reduced_motion(cx: &App) -> bool {
    Palette::of(cx).reduce_motion
}

/// gpui-motion's default feel: a spring with a 320 ms visual duration and a
/// hint of bounce, close to motion/react's default spring.
pub fn spring() -> Transition {
    Transition::Spring(
        Spring::visual(Duration::from_millis(320), 0.15)
            .expect("positive duration and bounce in -1..=1"),
    )
}

/// Critically damped spring for structural drawers and sidebars: settles in
/// ~240 ms with zero overshoot.
pub fn drawer() -> Transition {
    Transition::Spring(
        Spring::visual(Duration::from_millis(240), 0.0)
            .expect("positive duration and bounce in -1..=1"),
    )
}

/// A gentle 200 ms ease-out tween, for fades.
pub fn fade() -> Transition {
    Transition::Tween(Duration::from_millis(200), Easing::EaseOut)
}

/// Fade-and-settle entrance for one panel or section: starts 8 px low and
/// transparent, then rises into place after `delay_ms`.
pub fn enter(delay_ms: u64) -> Motion {
    Motion::new(Target::default().y(0.0).opacity(1.0))
        .initial(Target::default().y(8.0).opacity(0.0))
        .transition(fade())
        .delay(Duration::from_millis(delay_ms))
}

/// Apply a sampled frame's presentation to element styling: the vertical
/// settle rides on the top margin (this GPUI has no translate on divs) and
/// the alpha on opacity. Values come back already clamped.
pub fn apply_settle<E: Styled>(element: E, frame: Frame) -> E {
    element.mt(px(frame.target().y_px())).opacity(frame.target().alpha())
}
