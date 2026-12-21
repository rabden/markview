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
use gpui_kit::component::{h_flex, v_flex};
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
pub(super) const RAIL_RIGHT_EXTENT: f32 = RAIL_INSET + 8.0 * 2.0 + 18.0;
/// Width of the list that opens on hover.
const PANEL_WIDTH: f32 = 240.0;
/// Height of the expanded outline header bar.
const HEADER_HEIGHT: f32 = 28.0;
/// One heading's row in that list, and the list's inner padding.
const ENTRY_HEIGHT: f32 = 28.0;
const PANEL_PADDING: f32 = 8.0;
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
    fn active_outline_entry(&self, cx: &App) -> Option<usize> {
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
        if spatial_frame.is_animating() || effects_frame.is_animating() {
            window.request_animation_frame();
            cx.notify();
        }
        let reveal_spatial = spatial_frame.target().x_px();
        let reveal_alpha = effects_frame.target().alpha();

        // The list stays up while it fades out, then the dashes return.
        let panel_shown = self.outline_hover || reveal_alpha > 0.06;
        let progress_pct = match (active, self.outline.len()) {
            (Some(ix), len) if len > 0 => (((ix + 1) as f32 / len as f32) * 100.0).round() as u32,
            _ => 0,
        };
        let content = if panel_shown {
            // The rows sit in a hover-cheap list (`crate::hover`): built
            // once, drawn again from the last frame while the headings and
            // the current one stay, with the hover wash on a layer of its
            // own. Rows are a fixed height, so the panel sizes to them.
            let max_h = window.viewport_size().height * 0.7;
            let header_total = HEADER_HEIGHT + 1.0;
            let rows_h = px(self.outline.len() as f32 * ENTRY_HEIGHT + 2. * PANEL_PADDING + header_total).min(max_h);
            let key = crate::hover::key((
                self.outline.iter().map(|entry| (entry.level, entry.text.as_str())).collect::<Vec<_>>(),
                active,
            ));
            let rows = self.outline_list.rows(key, StyleRefinement::default().size_full(), cx, |this, _, cx| {
                this.outline_rows(cx)
            });
            let shift = (1.0 - reveal_spatial) * 10.0;
            let header = h_flex()
                .flex_none()
                .h(px(HEADER_HEIGHT))
                .px(px(14.0))
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.border.opacity(0.65))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .child("Outline"),
                )
                .child(
                    div()
                        .min_w(px(30.))
                        .text_right()
                        .font_family(p.font_mono.clone())
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_faint)
                        .child(format!("{progress_pct}%")),
                );
            v_flex()
                .id("outline-panel")
                .relative()
                .opacity(reveal_alpha)
                .map(|this| if on_right { this.mr(px(-shift)) } else { this.ml(px(-shift)) })
                .w(px(PANEL_WIDTH))
                .h(rows_h)
                // Tonal floating surface with concentric RADIUS_SHEET corners and dark specular rim.
                .rounded(px(RADIUS_SHEET))
                .bg(p.surface_overlay)
                .shadow(vec![
                    BoxShadow::new(px(0.), px(10.), hsla(0., 0., 0., if p.dark { 0.42 } else { 0.11 })).blur_radius(px(28.)),
                    BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., if p.dark { 0.28 } else { 0.06 })).blur_radius(px(6.)),
                    BoxShadow::new(px(0.), px(0.), hsla(0., 0., 0., if p.dark { 0.16 } else { 0.04 })).blur_radius(px(2.)),
                ])
                .overflow_hidden()
                .when(p.dark, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(RADIUS_SHEET))
                            .right(px(RADIUS_SHEET))
                            .h(px(1.0))
                            .bg(hsla(0.0, 0.0, 1.0, 0.16)),
                    )
                })
                .child(header)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(self.outline_list.layer_element(cx))
                        .child(rows),
                )
                .into_any_element()
        } else {
            // The dashes close up to fit a long outline into the same height
            // as the list; past that, the rail shows the run of dashes
            // around the current section. One canvas paints the track,
            // accent progress fill, and depth-stepped ticks.
            let room = f32::from(window.viewport_size().height) * 0.7 - 16.;
            let count = self.outline.len() as f32;
            let gap = ((room - count * 2.5) / count.max(1.)).clamp(4., 10.);
            let step = 2.5 + gap;
            let fits = (room / step).floor().max(1.) as usize;
            let shown = if self.outline.len() > fits {
                let centre = active.unwrap_or(0);
                let start = centre.saturating_sub(fits / 2).min(self.outline.len() - fits);
                start..start + fits
            } else {
                0..self.outline.len()
            };
            let min_level = self.outline.iter().map(|entry| entry.level).min().unwrap_or(1);
            let active_in_shown = active.and_then(|ix| {
                if shown.contains(&ix) {
                    Some(ix - shown.start)
                } else if ix >= shown.end && !shown.is_empty() {
                    Some(shown.len() - 1)
                } else {
                    None
                }
            });
            let dashes: Vec<(f32, f32, Hsla, f32)> = self.outline[shown.clone()]
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let is_active = Some(shown.start + i) == active;
                    let rel_depth = entry.level.saturating_sub(min_level);
                    let (width, thickness, alpha) = if is_active {
                        (18., 3., 1.0)
                    } else {
                        match rel_depth {
                            0 => (16., 2.5, 0.62),
                            1 => (12., 2.0, 0.48),
                            _ => (8., 1.5, 0.36),
                        }
                    };
                    let color = if is_active { p.accent } else { p.text_faint.opacity(alpha) };
                    let radius = thickness * 0.5;
                    (width, thickness, color, radius)
                })
                .collect();
            let height = 16. + dashes.len() as f32 * 2.5 + dashes.len().saturating_sub(1) as f32 * gap;
            let track_color = p.border.opacity(0.45);
            let fill_color = p.accent;
            let tick_count = dashes.len();
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if tick_count == 0 {
                        return;
                    }
                    let rail_w = 1.5_f32;
                    let rail_x = if on_right {
                        bounds.right() - px(rail_w)
                    } else {
                        bounds.left()
                    };
                    let first_cy = 8. + 1.25;
                    let last_cy = 8. + (tick_count - 1) as f32 * step + 1.25;
                    let track_h = (last_cy - first_cy).max(0.);
                    if track_h > 0. {
                        window.paint_quad(
                            fill(
                                Bounds::new(point(rail_x, bounds.top() + px(first_cy)), size(px(rail_w), px(track_h))),
                                track_color,
                            )
                            .corner_radii(px(0.75)),
                        );
                        if let Some(act_i) = active_in_shown {
                            let act_cy = 8. + act_i as f32 * step + 1.25;
                            let fill_h = (act_cy - first_cy).max(0.);
                            if fill_h > 0. {
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(rail_x, bounds.top() + px(first_cy)),
                                            size(px(rail_w), px(fill_h)),
                                        ),
                                        fill_color,
                                    )
                                    .corner_radii(px(0.75)),
                                );
                            }
                        }
                    }
                    for (i, (width, thickness, color, radius)) in dashes.iter().enumerate() {
                        let x = if on_right { bounds.right() - px(*width) } else { bounds.left() };
                        let cy = 8. + i as f32 * step + 1.25;
                        let y = bounds.top() + px(cy - thickness * 0.5);
                        window.paint_quad(
                            fill(Bounds::new(point(x, y), size(px(*width), px(*thickness))), *color)
                                .corner_radii(px(*radius)),
                        );
                    }
                },
            )
            .w(px(18.))
            .h(px(height))
            .opacity(1.0 - reveal_alpha)
            .into_any_element()
        };

        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .map(|this| if on_right { this.right(px(RAIL_INSET)) } else { this.left(px(RAIL_INSET)) })
                .flex()
                .items_center()
                .child(
                    div()
                        .id("outline-rail")
                        .when(!panel_shown, |this| this.p(px(8.)).cursor_pointer())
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
    fn outline_rows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::of(cx).clone();
        let active = self.active_outline_entry(cx);
        let min_level = self.outline.iter().map(|entry| entry.level).min().unwrap_or(1);
        let depth = |entry: &crate::edit::markdown::Heading| entry.level.saturating_sub(min_level) as f32;
        let guide_color = p.border.opacity(0.65);
        let rows: Vec<_> = self
            .outline
            .iter()
            .enumerate()
            .map(|(nth, entry)| {
                let current = Some(nth) == active;
                let d = depth(entry);
                let (font_size, weight, base_color) = if d < 0.5 {
                    (13.0, FontWeight::SEMIBOLD, p.text)
                } else if d < 1.5 {
                    (12.5, FontWeight::MEDIUM, p.text_muted)
                } else {
                    (12.0, FontWeight::NORMAL, p.text_faint)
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
                    .text_color(if current { p.on_secondary_container } else { base_color })
                    .when(d >= 1.0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(10. + (d - 1.0) * 12. + 3.0))
                                .w(px(1.0))
                                .bg(guide_color),
                        )
                    })
                    .when(current, |this| this.bg(p.secondary_container))
                    .child(div().truncate().child(entry.text.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.reveal_outline_entry(nth, window, cx)))
            })
            .collect();
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(nth, row)| self.outline_list.row(nth, row, cx))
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
