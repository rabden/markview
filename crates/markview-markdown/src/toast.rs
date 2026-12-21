//! markview's toasts: small capsules at the bottom centre of the window, sized
//! to their message, with an icon that says what kind of news it is and a
//! close button.
//!
//! A toast is one line. A message too long for it is cut with an ellipsis;
//! a click, or resting the pointer on it for three seconds, opens it up: the
//! icon and close button stay in a header row (with the kind's name between
//! them) and the message moves below them, wrapped across the toast's whole
//! width. The change is one springy morph (the card grows, the text glides
//! from beside the icon to its own row while the one-line copy fades into the
//! full one). Moving the pointer away folds it again.
//!
//! Geometry: the icon and the close button sit `INSET` from the top and from
//! their side, so on the one-line capsule both are centred in its rounded
//! ends.
//!
//! The toasts ride gpui-kit's notification stack (stacking, auto-hide that
//! waits while the pointer is on the stack, slide and fade) with the kit's
//! own card turned off (`Notification::bare`, vendor/gpui-component), so this
//! draws all of it. Push one with
//! `window.push_notification(toast::error("…"), cx)`. [`configure`] places
//! the stack, from the theme.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::Theme;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::spring::Spring as SpringValue;
use crate::theme::Palette;

/// The widest a toast gets, and the width of an opened one.
const MAX_WIDTH: f32 = 400.0;
/// Space between the stack and the bottom of the window.
const BOTTOM_MARGIN: f32 = 22.0;
const TEXT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 20.0;
/// The circular tonal icon disc behind the kind glyph, and the close plate.
const ICON_DISC_SIZE: f32 = 24.0;
const ICON_SIZE: f32 = 13.0;
const CLOSE_GLYPH: f32 = 11.0;
/// From the card's edge to the icon disc, and to the close button.
const INSET: f32 = 6.0;
/// Between the icon disc and the text beside it.
const GAP: f32 = 8.0;
/// The one-line capsule: an icon disc with `INSET` above and below.
const HEIGHT: f32 = INSET * 2.0 + ICON_DISC_SIZE;
/// Where text beside the icons starts and stops, from either edge.
const BESIDE: f32 = INSET + ICON_DISC_SIZE + GAP;
/// The opened toast: the message's own row, inset like the header's icons
/// optically (text needs a little more air than an icon).
const OPEN_PAD_X: f32 = 14.0;
const OPEN_TEXT_TOP: f32 = HEIGHT - 4.0;
const OPEN_PAD_BOTTOM: f32 = 11.0;
const RADIUS: f32 = HEIGHT / 2.0;
/// The card's hairline; pieces are placed inside it.
const BORDER: f32 = 1.0;
const OPEN_RADIUS: f32 = 14.0;
/// Bottom auto-dismiss progress hairline height and horizontal capsule inset.
const PROGRESS_HEIGHT: f32 = 2.0;
const PROGRESS_INSET_X: f32 = 14.0;
/// Matches gpui-component's `NotificationList` autohide timeout (5 seconds).
const AUTO_HIDE_SECS: f32 = 5.0;
/// How long the pointer rests on a cut-off toast before it opens.
const HOVER_OPEN: Duration = Duration::from_secs(3);

/// What a toast reports, which picks its icon and the icon's color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Something happened as asked (a path copied, a draft discarded).
    Done,
    /// A note with no judgement in it.
    Info,
    /// The app did something on its own the user should know about.
    Warning,
    /// What was asked could not be done.
    Error,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Info => "Note",
            Self::Warning => "Heads up",
            Self::Error => "Something went wrong",
        }
    }
}

/// Something happened as asked.
pub fn done(message: impl Into<SharedString>) -> Notification {
    toast(Kind::Done, message)
}

/// A neutral note.
pub fn info(message: impl Into<SharedString>) -> Notification {
    toast(Kind::Info, message)
}

/// The app did something on its own the user should know about.
pub fn warning(message: impl Into<SharedString>) -> Notification {
    toast(Kind::Warning, message)
}

/// What was asked could not be done.
pub fn error(message: impl Into<SharedString>) -> Notification {
    toast(Kind::Error, message)
}

/// A toast's own state, shared by its render and its listeners.
struct State {
    /// Opened, by a click or a long hover.
    open: bool,
    hovered: bool,
    /// Bumped on every hover change, so a stale hover timer does nothing.
    hover_epoch: u64,
    /// 0 for one line, 1 for opened.
    morph: SpringValue,
    /// Active (unhovered) display time elapsed, for the bottom progress hairline.
    elapsed_secs: f32,
    last_tick: Instant,
}

/// A toast of `kind` saying `message`.
pub fn toast(kind: Kind, message: impl Into<SharedString>) -> Notification {
    // One line: line breaks in a message read as spaces until it opens.
    let message: SharedString = message.into();
    let one_line: SharedString = message.split_whitespace().collect::<Vec<_>>().join(" ").into();
    let state = Rc::new(RefCell::new(State {
        open: false,
        hovered: false,
        hover_epoch: 0,
        morph: SpringValue::new(0.0),
        elapsed_secs: 0.0,
        last_tick: Instant::now(),
    }));
    Notification::new()
        .bare(true)
        .content(move |note, window, cx| {
            let p = Palette::current(cx);
            let font = Font {
                family: p.font_sans.clone(),
                weight: FontWeight::MEDIUM,
                ..Font::default()
            };
            let run = |len: usize| TextRun {
                len,
                font: font.clone(),
                color: p.text,
                background_color: None,
                underline: None,
                strikethrough: None,
            };

            // The one-line capsule fits its message, up to the cap.
            let text_w = window
                .text_system()
                .shape_line(one_line.clone(), px(TEXT_SIZE), &[run(one_line.len())], None)
                .width
                .as_f32()
                .ceil()
                + 1.0;
            let cut = BESIDE * 2.0 + text_w > MAX_WIDTH;
            let closed_w = (BESIDE * 2.0 + text_w).min(MAX_WIDTH);
            let line_w = closed_w - BESIDE * 2.0;

            // Opened: the full message wrapped across the card.
            let open_text_w = MAX_WIDTH - OPEN_PAD_X * 2.0;
            let lines: usize = window
                .text_system()
                .shape_text(message.clone(), px(TEXT_SIZE), &[run(message.len())], Some(px(open_text_w)), None)
                .map(|lines| lines.iter().map(|l| 1 + l.wrap_boundaries().len()).sum())
                .unwrap_or(1)
                .max(1);
            let open_h = OPEN_TEXT_TOP + lines as f32 * LINE_HEIGHT + OPEN_PAD_BOTTOM;

            let (t, progress) = {
                let mut s = state.borrow_mut();
                if !cut {
                    s.open = false;
                }
                let now = Instant::now();
                let dt = now.duration_since(s.last_tick).as_secs_f32().min(0.1);
                s.last_tick = now;
                if !s.hovered && !p.reduce_motion {
                    s.elapsed_secs = (s.elapsed_secs + dt).min(AUTO_HIDE_SECS);
                }
                let progress = if p.reduce_motion {
                    1.0
                } else {
                    (1.0 - s.elapsed_secs / AUTO_HIDE_SECS).clamp(0.0, 1.0)
                };
                let target = if s.open { 1.0 } else { 0.0 };
                let t = s.morph.step(target, p.reduce_motion);
                let counting = !s.hovered && !p.reduce_motion && progress > 0.0;
                if s.morph.moving() || counting {
                    window.request_animation_frame();
                    cx.notify();
                }
                (t, progress)
            };
            // Size and position may overshoot a hair with the spring; the
            // fades may not.
            let lerp = |a: f32, b: f32| a + (b - a) * t;
            let fade = t.clamp(0.0, 1.0);

            let (icon, color) = match kind {
                Kind::Done => (IconName::CircleCheck, p.success),
                Kind::Info => (IconName::Info, p.accent),
                Kind::Warning => (IconName::TriangleAlert, p.warning),
                Kind::Error => (IconName::CircleX, p.danger),
            };
            let border_color = match kind {
                Kind::Warning | Kind::Error => color.opacity(if p.dark { 0.34 } else { 0.28 }),
                Kind::Done | Kind::Info => p.floating_border(),
            };

            let card_w = lerp(closed_w, MAX_WIDTH).max(HEIGHT);
            let card_h = lerp(HEIGHT, open_h).max(HEIGHT);
            let radius = lerp(RADIUS, OPEN_RADIUS);
            note.style().refine(
                &Card::default()
                    .w(px(card_w))
                    .h(px(card_h))
                    .mx_auto()
                    .rounded(px(radius))
                    .bg(p.surface_overlay)
                    .border_1()
                    .border_color(border_color)
                    .shadow(p.floating_shadows())
                    .0,
            );
            // The message's path from beside the icon to its own row.
            let text_left = lerp(BESIDE, OPEN_PAD_X);
            let text_top = lerp((HEIGHT - LINE_HEIGHT) / 2.0, OPEN_TEXT_TOP);
            let text = |el: Div, h: f32| {
                layer(el, text_left - BORDER, text_top - BORDER, h)
                    .text_size(px(TEXT_SIZE))
                    .line_height(px(LINE_HEIGHT))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
            };
            let inner_w = (card_w - BORDER * 2.0).max(0.0);
            let progress_w = (inner_w - PROGRESS_INSET_X * 2.0).max(0.0);
            let progress_alpha = if p.reduce_motion { 0.35 } else { 0.65 };

            let hover_state = state.clone();
            let click_state = state.clone();
            let entity = cx.entity().downgrade();
            let click_entity = entity.clone();
            div()
                .id("markview-toast")
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(radius))
                .when(cut, |el| el.cursor_pointer())
                // Overhead specular top-edge rim highlight in dark mode.
                .when(p.dark, |el| {
                    el.child(
                        layer(div(), 0.0, 0.0, 1.0)
                            .w_full()
                            .bg(p.specular_rim()),
                    )
                })
                // The kind's icon in a 24x24 circular tonal disc.
                .child(
                    layer(div(), INSET - BORDER, INSET - BORDER, ICON_DISC_SIZE)
                        .w(px(ICON_DISC_SIZE))
                        .rounded_full()
                        .bg(color.opacity(0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).size(px(ICON_SIZE)).text_color(color)),
                )
                // Opened, the header names the kind between the icons.
                .when(cut && fade > 0.0, |el| {
                    el.child(
                        layer(div(), BESIDE - BORDER, (HEIGHT - LINE_HEIGHT) / 2.0 - BORDER, LINE_HEIGHT)
                            .text_size(px(12.0))
                            .line_height(px(LINE_HEIGHT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_muted)
                            .opacity(((fade - 0.35) / 0.65).clamp(0.0, 1.0))
                            .child(kind.name()),
                    )
                })
                // One line, cut with an ellipsis, fading out as it moves.
                .when(fade < 1.0, |el| {
                    el.child(
                        text(div(), LINE_HEIGHT)
                            .w(px(line_w))
                            .truncate()
                            .opacity((1.0 - fade * 1.8).clamp(0.0, 1.0))
                            .child(one_line.clone()),
                    )
                })
                // The full message, fading in along the same path.
                .when(cut && fade > 0.0, |el| {
                    el.child(
                        text(div(), lines as f32 * LINE_HEIGHT)
                            .w(px(open_text_w))
                            .opacity(((fade - 0.2) / 0.8).clamp(0.0, 1.0))
                            .child(message.clone()),
                    )
                })
                // Close, `INSET` from the top and the right.
                .child(
                    layer(div(), card_w - BORDER - INSET - ICON_DISC_SIZE, INSET - BORDER, ICON_DISC_SIZE)
                        .id("markview-toast-close")
                        .w(px(ICON_DISC_SIZE))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(p.text_muted)
                        .hover(|style| style.bg(p.ink(0.09)).text_color(p.text))
                        .active(|style| style.bg(p.ink(0.14)))
                        .aria_label("Dismiss")
                        .child(Icon::new(IconName::Close).size(px(CLOSE_GLYPH)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.dismiss(window, cx);
                        })),
                )
                // Subtle 2px bottom auto-dismiss progress hairline in normal flow, inset inside capsule ends.
                .child(
                    layer(div(), PROGRESS_INSET_X, card_h - BORDER * 2.0 - PROGRESS_HEIGHT, PROGRESS_HEIGHT)
                        .w(px(progress_w * progress))
                        .rounded_full()
                        .bg(color.opacity(progress_alpha)),
                )
                .on_hover(move |hovered, _, cx| {
                    let epoch = {
                        let mut s = hover_state.borrow_mut();
                        s.hovered = *hovered;
                        s.hover_epoch += 1;
                        if !*hovered {
                            s.open = false;
                        }
                        s.hover_epoch
                    };
                    _ = entity.update(cx, |_, cx| cx.notify());
                    if !*hovered || !cut {
                        return;
                    }
                    let state = hover_state.clone();
                    let entity = entity.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(HOVER_OPEN).await;
                        {
                            let mut s = state.borrow_mut();
                            if s.hover_epoch != epoch || !s.hovered {
                                return;
                            }
                            s.open = true;
                        }
                        _ = entity.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                })
                .when(cut, |el| {
                    el.on_click(move |_, _, cx| {
                        {
                            let mut s = click_state.borrow_mut();
                            s.open = !s.open;
                            s.hover_epoch += 1;
                        }
                        _ = click_entity.update(cx, |_, cx| cx.notify());
                    })
                })
                .into_any_element()
        })
}

/// Put the toast stack at the bottom centre, as wide as the widest toast.
/// Called with the rest of the theme.
pub fn configure(theme: &mut Theme) {
    let n = &mut theme.notification;
    n.placement = Anchor::BottomCenter;
    n.width = px(MAX_WIDTH);
    n.margins.bottom = px(BOTTOM_MARGIN);
}

/// One piece of the card, placed at (`left`, `top`) inside its border.
/// Every piece is in the card's normal flow (a column) and takes no room
/// in it (its negative bottom margin gives its height back): GPUI paints
/// absolutely placed elements after everything in flow, so absolute pieces
/// would show through the toast stacked in front of this one.
fn layer(el: Div, left: f32, top: f32, height: f32) -> Div {
    el.flex_none()
        .ml(px(left))
        .mt(px(top))
        .h(px(height))
        .mb(px(-(top + height)))
}

/// Collects a style refinement with gpui's fluent setters.
#[derive(Default)]
struct Card(StyleRefinement);

impl Styled for Card {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.0
    }
}
