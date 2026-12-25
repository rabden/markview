//! The outline rail, after Notion's table of contents: a short dash per
//! heading in the empty margin beside the document, the current section's
//! dash darker. Hovering the dashes opens the headings as a list; a click
//! jumps there, in Preview and in Edit alike. The rail sits on the right in
//! the sidebar layout and on the left in the top bar layout (whose recent
//! files card docks on the right), and it only shows while the margin is
//! wide enough to hold it without covering the text.
//!
//! A child module of `workspace`, so it reaches the workspace's own state.


use gpui_ce_motion::Motion;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::motion::{self, MotionTarget};
use crate::settings::Layout;
use crate::theme::{Palette, RADIUS_PILL, RADIUS_SHEET};

/// Margin, beside the reading column, the rail needs before it shows.
const RAIL_ROOM: f32 = 64.0;
/// The rail's distance from the body's edge.
const RAIL_INSET: f32 = 20.0;
/// How far into the body, from its right edge, the rail reaches when it
/// sits there (its inset, padding and longest dash).
pub(super) const RAIL_RIGHT_EXTENT: f32 = RAIL_INSET + 8.0 * 2.0 + 16.0;
/// Width of the list that opens on hover.
const PANEL_WIDTH: f32 = 240.0;
/// One heading's row in that list, and the list's inner padding.
const ENTRY_HEIGHT: f32 = 32.0;
const PANEL_PADDING: f32 = 10.0;
/// How long typing has to pause before the outline catches up with it.
const OUTLINE_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

/// One heading in the outline.
pub(super) type OutlineEntry = crate::edit::markdown::Heading;

/// A heading's text as the rail lists it: the editor keeps an escape as its
/// Markdown source (`Q\&A`), which the rail shows as it reads (`Q&A`).
fn label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|next| next.is_ascii_punctuation()) {
            continue;
        }
        out.push(c);
    }
    out
}

impl Workspace {
    /// Keep the outline in step with the document's text.
    pub(super) fn refresh_outline(&mut self) {
        if self.outline_held {
            return;
        }
        let text = self.doc.as_ref().map(|doc| doc.text.as_str()).unwrap_or("");
        let meta = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            (text.len(), hasher.finish())
        };
        if self.outline_source_meta != Some(meta) {
            if text != self.outline_source {
                // The same parse that makes the editor's blocks, so the rail
                // lists exactly the headings the page shows.
                let mut headings = crate::edit::markdown::outline(text);
                for heading in &mut headings {
                    heading.text = label(&heading.text);
                }
                self.outline = headings;
                self.outline_source = text.to_string();
            }
            self.outline_source_meta = Some(meta);
        }
    }

    /// Typing: leave the outline as it is until the typing pauses.
    pub(super) fn hold_outline(&mut self, cx: &mut Context<Self>) {
        self.outline_held = true;
        self.outline_hold = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OUTLINE_PAUSE).await;
            _ = this.update(cx, |this, cx| {
                this.outline_held = false;
                cx.notify();
            });
        });
    }

    /// The heading whose section is at the top of the page.
    pub(super) fn active_outline_entry(&self, cx: &App) -> Option<usize> {
        let ix = self.editor.as_ref()?.read(cx).top_block(cx)?;
        // Before the first heading, the first one stands for the top.
        Some(self.outline.partition_point(|entry| entry.block <= ix).saturating_sub(1))
    }

    /// Jump to the `nth` heading.
    fn reveal_outline_entry(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.outline.get(nth).map(|entry| entry.start) else { return };
        if let Some(editor) = self.editor.clone() {
            let text = self.doc.as_ref().map(|doc| doc.text.clone()).unwrap_or_default();
            editor.update(cx, |editor, cx| editor.scroll_to_source(&text, at, px(0.), window, cx));
        }
        cx.notify();
    }

    /// The rail, for a body `body_width` wide whose right `reserve` pixels
    /// are taken by the recent files card. `None` with no headings, or when
    /// the margin is too narrow.
    pub(super) fn render_outline_rail(
        &mut self,
        body_width: Pixels,
        reserve: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.refresh_outline();
        if self.doc.is_none() || self.outline.is_empty() {
            return None;
        }
        let p = Palette::of(cx).clone();
        let margin = (f32::from(body_width) - reserve - p.content_width) / 2.0;
        if margin < RAIL_ROOM + RAIL_INSET {
            self.outline_hover = false;
            return None;
        }
        let on_right = p.layout == Layout::Sidebar;
        let active = self.active_outline_entry(cx);
        let reduced = motion::reduced_motion(cx);
        let target = if self.outline_hover { 1.0 } else { 0.0 };
        // Separate spatial (slide/width, bouncy) and effects (opacity, critically damped) motion.
        let spatial_frame = self.outline_spatial.sample(
            Motion::new(MotionTarget::default().x(target))
                .initial(MotionTarget::default().x(0.0))
                .transition(motion::spatial()),
            reduced,
        );
        let effects_frame = self.outline_effects.sample(
            Motion::new(MotionTarget::default().opacity(target))
                .initial(MotionTarget::default().opacity(0.0))
                .transition(motion::effects()),
            reduced,
        );
        let raw_spatial = spatial_frame.target().x_px();
        let raw_alpha = effects_frame.target().alpha();
        let spatial_settled = (raw_spatial - target).abs() * 6.0 < 0.5;
        let effects_settled = (raw_alpha - target).abs() <= 0.01;
        let reveal_spatial = if spatial_settled {
            if motion::is_animating(spatial_frame, reduced) {
                let _ = self.outline_spatial.snap(MotionTarget::default().x(target));
            }
            target
        } else {
            raw_spatial
        };
        let reveal_alpha = if effects_settled {
            if motion::is_animating(effects_frame, reduced) {
                let _ = self.outline_effects.snap(MotionTarget::default().opacity(target));
            }
            target
        } else {
            raw_alpha
        };
        if (!spatial_settled && motion::is_animating(spatial_frame, reduced))
            || (!effects_settled && motion::is_animating(effects_frame, reduced))
        {
            window.request_animation_frame();
            cx.notify();
        }

        // The list stays up while it fades out, then the dashes return.
        let panel_shown = self.outline_hover || reveal_alpha > 0.06;
        let content = if panel_shown {
            // Render outline rows directly (without `HoverList`'s cached
            // `FrozenRows`) so native GPUI `.hover(...)` stays live immediately
            // after clicking a heading and teleporting, with zero cache desync.
            let max_h = window.viewport_size().height * 0.7;
            let rows_h = px(self.outline.len() as f32 * ENTRY_HEIGHT + 2. * PANEL_PADDING).min(max_h);
            let rows = self.outline_rows(active, cx);
            let shift = (1.0 - reveal_spatial) * 6.0;
            div()
                .id("outline-panel")
                .relative()
                .opacity(reveal_alpha)
                .map(|this| if on_right { this.mr(px(-shift)) } else { this.ml(px(-shift)) })
                .w(px(PANEL_WIDTH))
                .h(rows_h)
                .rounded(px(RADIUS_SHEET))
                .child(crate::liquid_glass::glass_menu_backdrop(RADIUS_SHEET, p.dark, reveal_alpha))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .rounded(px(RADIUS_SHEET))
                        .overflow_hidden()
                        .child(rows),
                )
                .into_any_element()
        } else {
            // The dashes close up to fit a long outline into the same height
            // as the list; past that, the rail shows the run of dashes
            // around the current section. One canvas paints them all: as
            // elements, the run (up to ~100) was laid out and painted again
            // with every frame the window drew.
            let room = f32::from(window.viewport_size().height) * 0.7 - 16.;
            let count = self.outline.len() as f32;
            let gap = ((room - count * 2.) / count.max(1.)).clamp(3., 9.);
            let fits = (room / (2. + gap)).floor().max(1.) as usize;
            let shown = if self.outline.len() > fits {
                let centre = active.unwrap_or(0);
                let start = centre.saturating_sub(fits / 2).min(self.outline.len() - fits);
                start..start + fits
            } else {
                0..self.outline.len()
            };
            let min_level = self.outline.iter().map(|entry| entry.level).min().unwrap_or(1);
            let dashes: Vec<(f32, Hsla)> = self.outline[shown.clone()]
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let width = match entry.level.saturating_sub(min_level) {
                        0 => 16.,
                        1 => 12.,
                        _ => 8.,
                    };
                    let color = if Some(shown.start + i) == active { p.text } else { p.text_faint.opacity(0.45) };
                    (width, color)
                })
                .collect();
            let height = 16. + dashes.len() as f32 * 2. + dashes.len().saturating_sub(1) as f32 * gap;
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    for (i, (width, color)) in dashes.iter().enumerate() {
                        let x = if on_right { bounds.right() - px(*width) } else { bounds.left() };
                        let y = bounds.top() + px(8. + i as f32 * (2. + gap));
                        window.paint_quad(
                            fill(Bounds::new(point(x, y), size(px(*width), px(2.))), *color)
                                .corner_radii(px(1.)),
                        );
                    }
                },
            )
            .w(px(16.))
            .h(px(height))
            .opacity(1.0 - reveal_alpha)
            .into_any_element()
        };

        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .map(|this| if on_right { this.right_0() } else { this.left_0() })
                .flex()
                .items_center()
                .child(
                    div()
                        .id("outline-rail")
                        .occlude()
                        .min_w(px(56.0))
                        .min_h(px(140.0))
                        .py(px(28.0))
                        .flex()
                        .items_center()
                        .map(|this| {
                            if on_right {
                                this.justify_end().pr(px(RAIL_INSET)).pl(px(12.0))
                            } else {
                                this.justify_start().pl(px(RAIL_INSET)).pr(px(12.0))
                            }
                        })
                        .when(!panel_shown, |this| this.cursor_pointer())
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if this.outline_hover != *hovered {
                                this.outline_hover = *hovered;
                                cx.notify();
                            }
                        }))
                        .child(content),
                )
                .into_any_element(),
        )
    }

    /// The outline list's rows, built inside its hover-cheap list.
    fn outline_rows(&mut self, active: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::of(cx).clone();
        let min_level = self.outline.iter().map(|entry| entry.level).min().unwrap_or(1);
        let depth = |entry: &crate::edit::markdown::Heading| entry.level.saturating_sub(min_level) as f32;
        let hover = if p.dark { hsla(0.0, 0.0, 1.0, 0.08) } else { hsla(0.0, 0.0, 0.0, 0.07) };
        let active_glass = p.accent.opacity(if p.dark { 0.16 } else { 0.12 });
        let rows: Vec<_> = self
            .outline
            .iter()
            .enumerate()
            .map(|(nth, entry)| {
                let current = Some(nth) == active;
                let d = depth(entry);
                let (font_size, weight) = if d < 0.5 {
                    (13.0, FontWeight::SEMIBOLD)
                } else if d < 1.5 {
                    (12.5, FontWeight::MEDIUM)
                } else {
                    (12.0, FontWeight::NORMAL)
                };
                div()
                    .id(("outline-entry", nth))
                    .relative()
                    .flex_none()
                    .h(px(ENTRY_HEIGHT))
                    .flex()
                    .items_center()
                    .pl(px(10. + d * 12.))
                    .pr(px(10.))
                    .rounded(px(RADIUS_PILL))
                    .cursor_pointer()
                    .text_size(px(font_size))
                    .font_weight(if current { FontWeight::SEMIBOLD } else { weight })
                    .text_color(if current { p.text } else { p.text_muted })
                    .when(current, |this| this.bg(active_glass))
                    .when(!current, |this| this.hover(move |s| s.bg(hover)))
                    .child(div().truncate().child(entry.text.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.reveal_outline_entry(nth, window, cx)))
            })
            .collect();
        v_flex()
            .id("outline-scroll")
            .size_full()
            .overflow_y_scroll()
            // The list takes the wheel for itself: the document under it
            // stays where it is. (Its own scrolling runs first.)
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .p(px(PANEL_PADDING))
            .children(rows)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn labels_read_escapes_as_their_characters() {
        assert_eq!(label(r"Q\&A \*not bold\*"), "Q&A *not bold*");
        assert_eq!(label(r"C:\path"), r"C:\path");
    }
}
