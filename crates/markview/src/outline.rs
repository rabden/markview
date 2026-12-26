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
use crate::motion::{self, Animator, MotionTarget};
use crate::settings::Layout;
use crate::theme::{Palette, RADIUS_PILL, RADIUS_SHEET};

/// Margin, beside the reading column, the rail needs before it shows.
pub(super) const RAIL_ROOM: f32 = 64.0;
/// The rail's distance from the body's edge.
pub(super) const RAIL_INSET: f32 = 20.0;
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
                self.outline_rev = self.outline_rev.wrapping_add(1);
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
    pub(super) fn reveal_outline_entry(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.outline.get(nth).map(|entry| entry.start) else { return };
        if let Some(editor) = self.editor.clone() {
            let text = self.doc.as_ref().map(|doc| doc.text.clone()).unwrap_or_default();
            editor.update(cx, |editor, cx| editor.scroll_to_source(&text, at, px(0.), window, cx));
        }
        cx.notify();
    }
}

/// Standalone GPUI view for the outline rail and its hover popover.
/// Isolating hover, row hover, and open/close animation frames here ensures
/// interacting with the outline never re-renders `Workspace`.
pub(super) struct OutlineRail {
    entries: Vec<OutlineEntry>,
    active: Option<usize>,
    visible: bool,
    hover: bool,
    spatial: Animator,
    effects: Animator,
    workspace: WeakEntity<Workspace>,
}

impl OutlineRail {
    pub(super) fn new(workspace: WeakEntity<Workspace>) -> Self {
        Self {
            entries: Vec::new(),
            active: None,
            visible: false,
            hover: false,
            spatial: Animator::new(),
            effects: Animator::new(),
            workspace,
        }
    }

    pub(super) fn sync(
        &mut self,
        entries: &[OutlineEntry],
        entries_changed: bool,
        active: Option<usize>,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let dirty = entries_changed || self.active != active || self.visible != visible;
        if entries_changed {
            self.entries = entries.to_vec();
        }
        self.active = active;
        self.visible = visible;
        if !visible {
            self.hover = false;
        }
        if dirty {
            cx.notify();
        }
    }

    pub(super) fn set_active(&mut self, active: Option<usize>, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            cx.notify();
        }
    }

    /// The outline list's rows, built inside `OutlineRail` so native `.hover(...)`
    /// only notifies this entity.
    fn outline_rows(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let entry_height = p.ui_px(ENTRY_HEIGHT);
        let panel_padding = p.ui_px(PANEL_PADDING);
        let min_level = self.entries.iter().map(|entry| entry.level).min().unwrap_or(1);
        let depth = |entry: &crate::edit::markdown::Heading| entry.level.saturating_sub(min_level) as f32;
        let hover = if p.dark { hsla(0.0, 0.0, 1.0, 0.08) } else { hsla(0.0, 0.0, 0.0, 0.07) };
        let active_glass = p.accent.opacity(if p.dark { 0.16 } else { 0.12 });
        let active = self.active;
        let rows: Vec<_> = self
            .entries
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
                let workspace = self.workspace.clone();
                div()
                    .id(("outline-entry", nth))
                    .relative()
                    .flex_none()
                    .h(entry_height)
                    .flex()
                    .items_center()
                    .pl(p.ui_px(10. + d * 12.))
                    .pr(p.ui_px(10.))
                    .rounded(px(RADIUS_PILL))
                    .cursor_pointer()
                    .text_size(p.ui_px(font_size))
                    .font_weight(if current { FontWeight::SEMIBOLD } else { weight })
                    .text_color(if current { p.text } else { p.text_muted })
                    .when(current, |this| this.bg(active_glass))
                    .when(!current, |this| this.hover(move |s| s.bg(hover)))
                    .child(div().truncate().child(entry.text.clone()))
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |this, cx| {
                            this.reveal_outline_entry(nth, window, cx);
                        });
                    })
            })
            .collect();
        v_flex()
            .id("outline-scroll")
            .size_full()
            .overflow_y_scroll()
            // The list takes the wheel for itself: the document under it
            // stays where it is. (Its own scrolling runs first.)
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .p(panel_padding)
            .children(rows)
            .into_any_element()
    }
}

impl Render for OutlineRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible || self.entries.is_empty() {
            return div().into_any_element();
        }
        let p = Palette::of(cx).clone();
        let on_right = p.layout == Layout::Sidebar;
        let active = self.active;
        let reduced = motion::reduced_motion(cx);
        let target = if self.hover { 1.0 } else { 0.0 };
        // Separate spatial (slide/width, bouncy) and effects (opacity, critically damped) motion.
        let spatial_frame = self.spatial.sample(
            Motion::new(MotionTarget::default().x(target))
                .initial(MotionTarget::default().x(0.0))
                .transition(motion::spatial()),
            reduced,
        );
        let effects_frame = self.effects.sample(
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
                let _ = self.spatial.snap(MotionTarget::default().x(target));
            }
            target
        } else {
            raw_spatial
        };
        let reveal_alpha = if effects_settled {
            if motion::is_animating(effects_frame, reduced) {
                let _ = self.effects.snap(MotionTarget::default().opacity(target));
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
        let panel_shown = self.hover || reveal_alpha > 0.06;
        let panel_width = p.ui_px(PANEL_WIDTH);
        let entry_height = p.ui_f32(ENTRY_HEIGHT);
        let panel_padding = p.ui_f32(PANEL_PADDING);
        let content = if panel_shown {
            // Render outline rows directly (without `HoverList`'s cached
            // `FrozenRows`) so native GPUI `.hover(...)` stays live immediately
            // after clicking a heading and teleporting, with zero cache desync.
            let max_h = window.viewport_size().height * 0.7;
            let rows_h = px(self.entries.len() as f32 * entry_height + 2. * panel_padding).min(max_h);
            let rows = self.outline_rows(&p, cx);
            let shift = (1.0 - reveal_spatial) * 6.0;
            div()
                .id("outline-panel")
                .relative()
                .opacity(reveal_alpha)
                .map(|this| if on_right { this.mr(px(-shift)) } else { this.ml(px(-shift)) })
                .w(panel_width)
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
            let count = self.entries.len() as f32;
            let gap = ((room - count * 2.) / count.max(1.)).clamp(3., 9.);
            let fits = (room / (2. + gap)).floor().max(1.) as usize;
            let shown = if self.entries.len() > fits {
                let centre = active.unwrap_or(0);
                let start = centre.saturating_sub(fits / 2).min(self.entries.len() - fits);
                start..start + fits
            } else {
                0..self.entries.len()
            };
            let min_level = self.entries.iter().map(|entry| entry.level).min().unwrap_or(1);
            let dashes: Vec<(f32, Hsla)> = self.entries[shown.clone()]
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
                        if this.hover != *hovered {
                            this.hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .child(content),
            )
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
