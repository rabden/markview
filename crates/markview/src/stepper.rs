//! A stepper for a short ladder of values (the document text size): one
//! joined control, minus, the value, plus.
//!
//! It sits in the same recessed track as the segmented controls. The minus
//! and plus are soft plates that rise on hover and sink when pressed; at
//! either end of the ladder the button goes quiet. The value rolls: a step
//! up slides the old number out the top and the new one in from below (a
//! step down the other way), on a spring.
//!
//! Hold a button to keep stepping (after a short pause, then steadily). The
//! scroll wheel over the control steps too. As one tab stop it takes the
//! arrow keys (Up and Right larger, Down and Left smaller) and Home and End.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::accesskit::Role;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markview_markdown::spring::Spring;

use crate::assets::Icons;
use crate::theme::{Palette, RADIUS_PILL};

actions!(markview_stepper, [StepDown, StepUp, StepMin, StepMax]);

const CONTEXT: &str = "MarkviewStepper";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", StepDown, Some(CONTEXT)),
        KeyBinding::new("down", StepDown, Some(CONTEXT)),
        KeyBinding::new("-", StepDown, Some(CONTEXT)),
        KeyBinding::new("right", StepUp, Some(CONTEXT)),
        KeyBinding::new("up", StepUp, Some(CONTEXT)),
        KeyBinding::new("=", StepUp, Some(CONTEXT)),
        KeyBinding::new("+", StepUp, Some(CONTEXT)),
        KeyBinding::new("home", StepMin, Some(CONTEXT)),
        KeyBinding::new("end", StepMax, Some(CONTEXT)),
    ]);
}

/// The track: as the segmented controls.
const HEIGHT: f32 = 34.0;
const RADIUS: f32 = RADIUS_PILL;
const INSET: f32 = 2.0;
const BUTTON_WIDTH: f32 = HEIGHT - INSET * 2.0;
const VALUE_WIDTH: f32 = 66.0;
const LINE: f32 = 18.0;
/// Holding a button: the pause before it repeats, then the repeat rate.
const HOLD_DELAY: Duration = Duration::from_millis(420);
const HOLD_EVERY: Duration = Duration::from_millis(105);
/// Scroll distance (in pixels) per step.
const WHEEL_STEP: f32 = 36.0;

pub struct Stepper {
    id: SharedString,
    label: SharedString,
    values: Vec<f32>,
    unit: SharedString,
    current: usize,
    on_change: Rc<dyn Fn(usize, &mut App)>,
    focus: FocusHandle,
    /// The value shown before the last step, and which way it went.
    previous: usize,
    direction: f32,
    roll: Spring,
    /// Bumped on every press and release: a hold timer from an older press
    /// stops.
    hold: Rc<Cell<u64>>,
    pressed: Option<isize>,
    hovered: Option<isize>,
    wheel: f32,
}

impl Stepper {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        values: Vec<f32>,
        unit: impl Into<SharedString>,
        on_change: impl Fn(usize, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            values,
            unit: unit.into(),
            current: 0,
            on_change: Rc::new(on_change),
            focus: cx.focus_handle(),
            previous: 0,
            direction: 1.0,
            roll: Spring::with(1.0, 380.0, 0.8),
            hold: Rc::new(Cell::new(0)),
            pressed: None,
            hovered: None,
            wheel: 0.0,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Report the value set now (the app owns the setting). A change from
    /// anywhere (Ctrl+= too) rolls the number.
    pub fn set_current(&mut self, current: usize, cx: &mut Context<Self>) {
        let current = current.min(self.values.len().saturating_sub(1));
        if current != self.current {
            self.previous = self.current;
            self.direction = if current > self.current { 1.0 } else { -1.0 };
            self.current = current;
            self.roll.snap(0.0);
            cx.notify();
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let last = self.values.len() as isize - 1;
        let to = (self.current as isize + delta).clamp(0, last.max(0)) as usize;
        if to == self.current {
            return false;
        }
        self.set_current(to, cx);
        (self.on_change)(to, cx);
        true
    }

    fn press(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.pressed = Some(delta);
        let epoch = self.hold.get() + 1;
        self.hold.set(epoch);
        if !self.step(delta, cx) {
            return;
        }
        let hold = self.hold.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            loop {
                if hold.get() != epoch {
                    return;
                }
                let stepped = this.update(cx, |this, cx| this.step(delta, cx)).unwrap_or(false);
                if !stepped {
                    return;
                }
                cx.background_executor().timer(HOLD_EVERY).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if self.pressed.take().is_some() {
            self.hold.set(self.hold.get() + 1);
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = event.delta.pixel_delta(window.line_height()).y.as_f32();
        self.wheel += dy;
        while self.wheel.abs() >= WHEEL_STEP {
            let up = self.wheel > 0.0;
            self.wheel -= WHEEL_STEP * self.wheel.signum();
            self.step(if up { 1 } else { -1 }, cx);
        }
        cx.stop_propagation();
    }

    fn number(&self, ix: usize) -> SharedString {
        let v = self.values.get(ix).copied().unwrap_or_default();
        if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") }.into()
    }

    fn button(&self, delta: isize, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = if delta < 0 { self.current > 0 } else { self.current + 1 < self.values.len() };
        let held = self.pressed == Some(delta) && enabled;
        let is_hovered = self.hovered == Some(delta) && enabled;
        let btn_scale = if held { 1.12 } else { 1.0 };
        let btn_light = if held { 1.0 } else { 0.0 };
        let height = p.ui_f32(HEIGHT);
        let inset = p.ui_f32(INSET);
        let button_width = p.ui_f32(BUTTON_WIDTH);
        div()
            .id(SharedString::from(format!("{}-{}", self.id, if delta < 0 { "down" } else { "up" })))
            .relative()
            .flex_none()
            .w(px(button_width))
            .h(px(height - inset * 2.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(if enabled { p.text } else { p.text_faint.opacity(0.62) })
            .when(!enabled, |el| el.cursor_default())
            .when(enabled, |el| el.cursor_pointer())
            // Ghost Liquid Glass: completely bare at rest; glass backdrop appears on hover/press.
            .when(is_hovered || held, |el| {
                el.child(crate::liquid_glass::glass_button_backdrop_animated(
                    p.dark,
                    btn_scale,
                    btn_light,
                ))
            })
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                let next = if *h { Some(delta) } else if this.hovered == Some(delta) { None } else { this.hovered };
                if this.hovered != next {
                    this.hovered = next;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(if delta < 0 { Icons::Minus } else { Icons::Plus }).size(p.ui_px(14.0))),
            )
            .when(is_hovered || held, |el| {
                el.when_some(
                    crate::liquid_glass::glass_button_press_lens(p.dark, btn_scale, btn_light),
                    |el, lens| el.child(lens),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press(delta, window, cx)
                }),
            )
    }
}

impl Render for Stepper {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let t = self.roll.step(1.0, p.reduce_motion);
        if self.roll.moving() {
            window.request_animation_frame();
            cx.notify();
        }
        let ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let value = self.values.get(self.current).copied().unwrap_or_default();

        let height = p.ui_f32(HEIGHT);
        let inset = p.ui_f32(INSET);
        let value_width = p.ui_f32(VALUE_WIDTH);
        let line = p.ui_f32(LINE);

        // The roll: the old number leaves one way while the new one arrives
        // from the other; both in flow, each giving its line back.
        let travel = line * 0.9;
        let t_clamped = t.clamp(0.0, 1.0);
        let number = |text: SharedString, y: f32, alpha: f32| {
            div()
                .flex_none()
                .h(px(line))
                .mt(px(y))
                .mb(px(-line - y))
                .w_full()
                .text_center()
                .opacity(alpha.clamp(0.0, 1.0))
                .child(text)
        };
        let rolling = h_flex()
            .w(px(value_width))
            .h_full()
            .justify_center()
            .items_center()
            .gap(p.ui_px(3.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(p.ui_px(34.0))
                    .h(px(line))
                    .overflow_hidden()
                    .font_family(p.font_mono.clone())
                    .text_size(p.ui_px(13.5))
                    .line_height(px(line))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .when(t_clamped < 1.0, |el| {
                        el.child(number(
                            self.number(self.previous),
                            -self.direction * travel * t,
                            (1.0 - t_clamped * 1.4).clamp(0.0, 1.0),
                        ))
                    })
                    .child(number(
                        self.number(self.current),
                        self.direction * travel * (1.0 - t),
                        (t_clamped * 1.4).clamp(0.0, 1.0),
                    )),
            )
            .child(
                div()
                    .h(px(line))
                    .line_height(px(line))
                    .text_size(p.ui_px(12.0))
                    .text_color(p.text_muted)
                    .child(self.unit.clone()),
            );

        div()
            .relative()
            .flex_none()
            .child(
                h_flex()
                    .id(self.id.clone())
                    .track_focus(&self.focus.clone().tab_index(0).tab_stop(true))
                    .key_context(CONTEXT)
                    .role(Role::SpinButton)
                    .aria_label(format!("{}: {} {}", self.label, self.number(self.current), self.unit))
                    .aria_numeric_value(value as f64)
                    .on_action(cx.listener(|this, _: &StepDown, _, cx| {
                        this.step(-1, cx);
                    }))
                    .on_action(cx.listener(|this, _: &StepUp, _, cx| {
                        this.step(1, cx);
                    }))
                    .on_action(cx.listener(|this, _: &StepMin, _, cx| {
                        this.step(-(this.values.len() as isize), cx);
                    }))
                    .on_action(cx.listener(|this, _: &StepMax, _, cx| {
                        this.step(this.values.len() as isize, cx);
                    }))
                    .on_scroll_wheel(cx.listener(Self::on_wheel))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.release(cx)))
                    .h(px(height))
                    .px(px(inset))
                    .rounded(px(RADIUS))
                    .bg(p.ink(0.06))
                    .border_1()
                    .border_color(p.ink(if p.dark { 0.10 } else { 0.08 }))
                    .child(self.button(-1, &p, cx))
                    .child(rolling)
                    .child(self.button(1, &p, cx)),
            )
            .when(ring, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-3.0))
                        .left(px(-3.0))
                        .right(px(-3.0))
                        .bottom(px(-3.0))
                        .rounded(px(RADIUS + 3.0))
                        .border_2()
                        .border_color(p.accent),
                )
            })
    }
}
