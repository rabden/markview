//! The floating toolbar shown over a text selection, and the popovers it
//! opens: turn into, link and color.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::ManagedTooltipExt as _;
use gpui_kit::component::{ActiveTheme, Disableable as _, Placement, Sizable as _, h_flex};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    IntoElement, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, deferred, div, px,
};

use super::actions;
use super::block::{BlockId, BlockRegistry};
use super::mark::{HighlightColor, MarkKind, TextColor};
use super::theme::ActiveEditorTheme;
use super::ui::{self, Lucide};

/// Stacking order of the editor's own overlays.
pub(crate) const OVERLAY_PRIORITY: usize = 100;

/// The link editor opened from the toolbar.
pub struct LinkEditor {
    pub block: BlockId,
    pub range: std::ops::Range<usize>,
    pub input: Entity<InputState>,
    pub _subscription: gpui_kit::Subscription,
}

impl super::view::NotionEditor {
    /// Whether the selection toolbar should be on screen.
    pub fn selection_toolbar_visible(&self, cx: &App) -> bool {
        // markview: nor over the block menu.
        if self.suggestion_is_open() || self.drop_target.is_some() || self.block_menu.is_some() {
            return false;
        }
        // A comment box or a link card owns the selection while it is open;
        // two surfaces over one range is one too many, and they hang at the
        // same point.
        if self.comment_draft_is_open() || self.link_editor_is_open() {
            return false;
        }
        // While the button is still down the selection is still being made;
        // the toolbar waits for it to be let go rather than flickering along
        // with the pointer.
        if self.press_in_progress() {
            return false;
        }
        // markview: text selected in a table cell, which takes marks too.
        if self.focused_cell().is_some() {
            return self.cell_selection(cx).is_some();
        }
        if self.has_block_selection() {
            // markview: only when there is something to do to them.
            return self.selection_takes_marks(cx) || !self.turn_into_targets().is_empty();
        }
        // A selection belongs to the block that holds the caret; with the
        // caret elsewhere — a table cell, another window — there is nothing
        // for the toolbar to act on.
        if self.focused_id().is_none() {
            return false;
        }
        let Some((id, range)) = self.selection(cx) else {
            return false;
        };
        if range.is_empty() || !self.block_is_on_screen(id) {
            return false;
        }
        self.index_of(id)
            .map(|ix| BlockRegistry::global(cx).get(&self.blocks[ix].ty).caps().marks)
            .unwrap_or(false)
    }

    /// The toolbar, anchored above the selection.
    pub(crate) fn render_selection_toolbar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.selection_toolbar_visible(cx) {
            return None;
        }
        let selection_bounds = self.toolbar_selection_bounds(cx)?;

        let focus = self.focus_handle_for_editor();
        let code_active = self.is_mark_active(&MarkKind::Code, cx);
        let turn_into = self.render_turn_into(&focus, cx);
        let in_cell = self.focused_cell().is_some();
        let marks = in_cell || self.selection_takes_marks(cx);
        // A cell is turned into nothing and links and colors act on blocks:
        // in a cell the toolbar holds the marks alone.
        let turn_into = turn_into.filter(|_| !in_cell);
        let has_turn_into = turn_into.is_some();

        let p = crate::theme::Palette::current(cx);
        let toolbar = div()
            .relative()
            .h(p.ui_px(38.))
            .rounded_full()
            .child(crate::liquid_glass::glass_popover_backdrop(p.ui_f32(19.0), p.dark))
            .text_color(p.text)
            .flex()
            .flex_row()
            .items_center()
            .gap(p.ui_px(2.))
            .px(p.ui_px(5.))
            .children(turn_into.map(|el| {
                div()
                    .h(p.ui_px(28.))
                    .flex()
                    .items_center()
                    .rounded(p.ui_px(7.0))
                    .text_color(p.text)
                    .child(el)
            }))
            .when(has_turn_into && marks, |this| this.child(toolbar_separator(cx)))
            // markview: blocks whose text takes no marks (code, math, a
            // divider) get only "Turn into".
            .when(marks, |this| this.child(self.mark_button("bold", "Bold", MarkKind::Bold, &actions::ToggleBold, cx))
            .child(self.mark_button("italic", "Italic", MarkKind::Italic, &actions::ToggleItalic, cx))
            .child(self.mark_button(
                "underline",
                "Underline",
                MarkKind::Underline,
                &actions::ToggleUnderline,
                cx,
            ))
            .child(self.mark_button(
                "strikethrough",
                "Strikethrough",
                MarkKind::Strike,
                &actions::ToggleStrike,
                cx,
            ))
            .child(self.mark_button("code", "Code", MarkKind::Code, &actions::ToggleCode, cx))
            .when(!in_cell, |this| this.child(toolbar_separator(cx))
            .when(super::Features::of(cx).comments, |this| {
                this.child(
                    ui::toolbar_button("comment", false, cx)
                        .child(ui::icon("message-square-plus", p.ui_px(15.), p.text.opacity(0.85)))
                        .managed_tooltip_at(Placement::Top, |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Comment").build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.add_comment(window, cx))),
                )
            })
            .child(self.render_link_button(cx))
            .child(self.render_color_menu(&focus, cx))
            .when_not(code_active, |this| {
                this.child(toolbar_separator(cx))
                    .child(
                        div()
                            .h(p.ui_px(28.))
                            .flex()
                            .items_center()
                            .rounded(p.ui_px(7.0))
                            .text_color(p.text)
                            .child(self.render_more_menu(&focus, cx)),
                    )
            })));

        let toolbar_offset = if in_cell { p.ui_px(14.) } else { p.ui_px(10.) };
        let placement = if selection_bounds.top() < px(172.) {
            gpui_kit::base::Placement::Bottom
        } else {
            gpui_kit::base::Placement::Top
        };
        Some(
            deferred(
                gpui_kit::base::Positioner::side(selection_bounds)
                    .placement(placement)
                    .align(gpui_kit::base::Align::Start)
                    .offset(toolbar_offset)
                    .margin(cx.editor_theme().ui_rems(0.5))
                    .occlude()
                    .child(ui::pop_in("toolbar-enter", div().child(toolbar), 4., cx))
                    // markview: note where the toolbar is, so a press on it
                    // is not taken for the start of a new selection.
                    .child({
                        let editor = cx.entity().downgrade();
                        gpui_kit::canvas(
                            move |bounds, _, cx| {
                                let _ = editor.update(cx, |this, _| this.toolbar_bounds = Some(bounds));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    }),
            )
            .with_priority(OVERLAY_PRIORITY)
            .into_any_element(),
        )
    }

    /// Where the toolbar hangs, for tests that check it lines up with what it
    /// acts on.
    pub fn toolbar_anchor_for_test(&self, cx: &App) -> Option<Point<Pixels>> {
        self.toolbar_anchor(cx)
    }

    /// The selection bounds the toolbar positions itself relative to.
    fn toolbar_selection_bounds(&self, cx: &App) -> Option<gpui_kit::Bounds<Pixels>> {
        if let Some((state, range)) = self.cell_selection(cx) {
            return state.read(cx).range_to_bounds(&range);
        }
        if self.has_block_selection() {
            // Ask the block where its text is; the block's own box is inset
            // from the glyphs by whatever the input keeps for itself.
            let id = self.selected_blocks().first().copied()?;
            let ix = self.index_of(id)?;
            let origin = self
                .block_text_origin(id, cx)
                .or_else(|| self.block_bounds(id).map(|bounds| bounds.origin))?;
            let line_h = self.blocks[ix]
                .state
                .as_ref()
                .and_then(|s| s.read(cx).line_height())
                .unwrap_or_else(|| self.layout_at(ix, cx).line_height_px());
            let width = self.block_bounds(id).map(|b| b.size.width).unwrap_or(px(0.));
            return Some(gpui_kit::Bounds::new(origin, gpui_kit::size(width, line_h)));
        }
        let (id, range) = self.selection(cx)?;
        let ix = self.index_of(id)?;
        self.blocks[ix].state.as_ref()?.read(cx).range_to_bounds(&range)
    }

    /// Where the toolbar hangs: over the selected text, or over the first
    /// block when whole blocks are selected.
    fn toolbar_anchor(&self, cx: &App) -> Option<Point<Pixels>> {
        self.toolbar_selection_bounds(cx)
            .map(|bounds| bounds.origin + Point::new(px(0.), -px(10.)))
    }

    fn mark_button(
        &self,
        icon: &'static str,
        label: &'static str,
        kind: MarkKind,
        _action: &dyn gpui_kit::Action,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.is_mark_active(&kind, cx);
        let p = crate::theme::Palette::current(cx);
        let fg = if active {
            p.on_secondary_container
        } else {
            p.text.opacity(0.85)
        };
        ui::toolbar_button(SharedString::from(format!("mark-{icon}")), active, cx)
            .child(ui::icon(icon, p.ui_px(15.), fg))
            .managed_tooltip_at(Placement::Top, move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_mark(kind.clone(), window, cx);
            }))
    }

    /// Tiptap's "Turn into" dropdown. markview: listing only what the
    /// selection can become (see `turn_into`); none at all when that is
    /// nothing.
    fn render_turn_into(&self, focus: &FocusHandle, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _ = focus;
        let targets = self.turn_into_targets();
        if targets.is_empty() {
            return None;
        }
        let mixed = self.has_block_selection() && {
            let ids = self.selected_blocks();
            let first = ids.first().and_then(|id| self.block(*id)).map(|b| (b.ty.clone(), b.attrs.level));
            ids.iter().filter_map(|id| self.block(*id)).any(|b| Some((b.ty.clone(), b.attrs.level)) != first)
        };
        let label = if mixed { "Turn into".into() } else { self.active_block_label(cx) };
        let editor = cx.entity().downgrade();
        let p = crate::theme::Palette::current(cx);
        Some(
            Button::new("turn-into")
                .custom(toolbar_ghost_variant(&p, cx))
                .small()
                .px_0()
                .child(
                    h_flex()
                        .items_center()
                        .gap(p.ui_px(4.))
                        .pl(p.ui_px(10.))
                        .pr(p.ui_px(7.))
                        .child(label)
                        .child(ui::icon("chevron-down", p.ui_px(13.), p.text.opacity(0.65))),
                )
                .dropdown_menu(move |menu, _window, _cx| {
                    super::turn_into::menu_items(menu, editor.clone(), &targets)
                })
                .on_open_change(self.track_toolbar_menu(cx))
                .into_any_element(),
        )
    }

    /// markview: note a toolbar menu opening and closing. While one is open
    /// it holds the focus, and the toolbar — which the menu hangs from —
    /// must not take that for the selection going away.
    fn track_toolbar_menu(&self, cx: &mut Context<Self>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let editor = cx.entity().downgrade();
        move |open, window, cx| {
            let _ = editor.update(cx, |this, cx| {
                this.toolbar_menu_open = *open;
                // Closed: give the focus back to the block, selection and
                // all, so the toolbar is there for the next change.
                if !*open
                    && let Some(ix) = this.focused.and_then(|id| this.index_of(id))
                    && let Some(state) = this.blocks[ix].state.as_ref()
                {
                    use gpui_kit::Focusable as _;
                    let handle = state.focus_handle(cx);
                    window.focus(&handle, cx);
                }
                cx.notify();
            });
        }
    }

    /// markview: whether any block the toolbar acts on takes inline marks.
    fn selection_takes_marks(&self, cx: &App) -> bool {
        let ids = if self.has_block_selection() {
            self.selected_blocks()
        } else {
            self.focused_id().into_iter().collect()
        };
        let registry = BlockRegistry::global(cx);
        ids.iter().filter_map(|id| self.block(*id)).any(|block| registry.get(&block.ty).caps().marks)
    }

    /// Label of the active block's node type, for the turn-into trigger.
    pub fn active_block_label(&self, cx: &App) -> SharedString {
        let Some(ix) = self.active_index() else {
            return "Text".into();
        };
        let block = &self.blocks[ix];
        BlockRegistry::global(cx)
            .get(&block.ty)
            .label(&block.attrs)
    }

    fn render_more_menu(&self, focus: &FocusHandle, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = focus.clone();
        let p = crate::theme::Palette::current(cx);
        Button::new("more-marks")
            .custom(toolbar_ghost_variant(&p, cx))
            .small()
            .icon(Lucide("ellipsis"))
            .tooltip("More formatting")
            .tooltip_placement(Placement::Top)
            .dropdown_menu(move |menu, _window, _cx| {
                menu.action_context(focus.clone())
                    .menu("Superscript", Box::new(actions::ToggleSuperscript))
                    .menu("Subscript", Box::new(actions::ToggleSubscript))
                    .separator()
                    .menu("Reset formatting", Box::new(actions::ClearMarks))
            })
            .on_open_change(self.track_toolbar_menu(cx))
    }

    fn render_link_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.link_at_caret(cx).is_some();
        let p = crate::theme::Palette::current(cx);
        let fg = if active {
            p.on_secondary_container
        } else {
            p.text.opacity(0.85)
        };
        ui::toolbar_button("link", active, cx)
            .child(ui::icon("link", p.ui_px(15.), fg))
            .managed_tooltip_at(Placement::Top, |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Link").build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.open_link_editor(window, cx)))
    }

    /// Text and highlight swatches, as the template's color popover.
    fn render_color_menu(&self, focus: &FocusHandle, cx: &mut Context<Self>) -> AnyElement {
        let focus = focus.clone();
        let features = super::Features::of(cx);
        let text_colors = features.text_colors;
        let p = crate::theme::Palette::current(cx);
        if !text_colors && !features.highlight_colors {
            // markview: one highlight, on or off.
            let active = self.active_marks(cx).iter().any(|kind| matches!(kind, MarkKind::Highlight(_)));
            let fg = if active {
                p.on_secondary_container
            } else {
                p.text.opacity(0.85)
            };
            return ui::toolbar_button("highlight", active, cx)
                .child(ui::icon("highlighter", p.ui_px(15.), fg))
                .managed_tooltip_at(Placement::Top, |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Highlight").build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_highlight(None, window, cx)))
                .into_any_element();
        }
        toolbar_pill_wrap(&p)
            .size(p.ui_px(28.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Button::new("color")
                    .custom(toolbar_ghost_variant(&p, cx))
                    .small()
                    .icon(Lucide(if text_colors { "palette" } else { "highlighter" }))
                    .tooltip(if text_colors { "Color" } else { "Highlight" })
                    .tooltip_placement(Placement::Top)
                    .dropdown_menu(move |menu, _window, _cx| {
                        let mut menu = menu.action_context(focus.clone());
                        if !text_colors {
                            return highlight_rows(menu.label("Highlight color"));
                        }
                        menu = menu.label("Text color");
                        for color in TextColor::ALL {
                            menu = menu.menu_element(Box::new(actions::ApplyColor::Text(color)), move |_, cx| {
                                swatch_row(
                                    color.label(),
                                    cx.editor_theme()
                                        .text_color(color)
                                        .unwrap_or(cx.theme().foreground),
                                    cx,
                                )
                            });
                        }
                        highlight_rows(menu.separator().label("Highlight color"))
                    })
                    .on_open_change(self.track_toolbar_menu(cx)),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ link editor

    /// Open the link editor over the selection, seeded with any existing href.
    pub fn open_link_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, selection)) = self.selection(cx) else {
            return;
        };
        let existing = self.link_at_caret(cx);
        let range = existing
            .as_ref()
            .map(|(range, _)| range.clone())
            .unwrap_or(selection);
        if range.is_empty() {
            return;
        }
        let href = existing.map(|(_, href)| href).unwrap_or_default();

        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Paste a link...")
                .default_value(href)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_link_editor(window, cx);
                }
            },
        );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });

        self.link_editor = Some(LinkEditor {
            block: id,
            range,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub fn close_link_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.link_editor.take() else {
            return;
        };
        // Escape returns focus to the text it was opened from.
        self.focus_block(editor.block, super::view::Caret::At(editor.range.end), window, cx);
        cx.notify();
    }

    pub fn apply_link_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.link_editor.take() else {
            return;
        };
        let href = editor.input.read(cx).value().to_string();
        let Some(ix) = self.index_of(editor.block) else {
            return;
        };
        if href.trim().is_empty() {
            self.blocks[ix]
                .marks
                .remove(&MarkKind::Link(SharedString::default()), &editor.range);
        } else {
            self.blocks[ix]
                .marks
                .add(MarkKind::Link(normalize_href(&href)), editor.range.clone());
        }
        self.apply_decorations(editor.block, cx);
        self.focus_block(
            editor.block,
            super::view::Caret::At(editor.range.end),
            window,
            cx,
        );
        cx.notify();
    }

    pub fn link_editor_is_open(&self) -> bool {
        self.link_editor.is_some()
    }

    pub(crate) fn render_link_editor(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.link_editor.as_ref()?;
        let ix = self.index_of(editor.block)?;
        let bounds = self.blocks[ix]
            .state
            .as_ref()?
            .read(cx)
            .range_to_bounds(&editor.range)?;
        let theme = cx.editor_theme().clone();
        let position = bounds.origin + Point::new(px(0.), -theme.ui_rems(0.5));
        let has_link = !editor.input.read(cx).value().is_empty();

        let p = crate::theme::Palette::current(cx);
        let card = ui::popover_surface(cx)
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.ui_rems(0.25))
            .p(theme.ui_rems(0.375))
            // markview: the card is the field, as in Notion and Safari's
            // address bar: a link glyph, then bare text, no box inside the
            // box. Apply lights up in the accent once there is a link.
            .pl(theme.ui_rems(0.625))
            .child(ui::icon(
                "link",
                theme.ui_text_size,
                if has_link { p.accent } else { cx.theme().muted_foreground },
            ))
            .child(
                Input::new(&editor.input)
                    .id("link-input")
                    .appearance(false)
                    .w(theme.ui_rems(15.5)),
            )
            .child(
                Button::new("apply-link")
                    .map(|this| if has_link { this.primary() } else { this.ghost() })
                    .small()
                    .icon(Lucide("corner-down-left"))
                    .tooltip("Apply link")
                    .tooltip_placement(Placement::Top)
                    .disabled(!has_link)
                    .on_click(cx.listener(|this, _, window, cx| this.apply_link_editor(window, cx))),
            )
            .child(separator(cx))
            .child(
                Button::new("remove-link")
                    .ghost()
                    .small()
                    .icon(Lucide("unlink"))
                    .tooltip("Remove link")
                    .tooltip_placement(Placement::Top)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(editor) = this.link_editor.as_ref() {
                            let (block, range) = (editor.block, editor.range.clone());
                            if let Some(ix) = this.index_of(block) {
                                this.blocks[ix]
                                    .marks
                                    .remove(&MarkKind::Link(SharedString::default()), &range);
                                this.apply_decorations(block, cx);
                            }
                        }
                        this.close_link_editor(window, cx);
                    })),
            );

        Some(
            deferred(
                gpui_kit::base::Positioner::corner(Anchor::BottomLeft, position)
                    .margin(theme.ui_rems(0.5))
                    .occlude()
                    .child(ui::pop_in("link-editor-enter", div().child(card), 4., cx)),
            )
            .with_priority(OVERLAY_PRIORITY + 1)
            .into_any_element(),
        )
    }
}

fn separator(cx: &App) -> impl IntoElement {
    let theme = cx.editor_theme();
    let p = crate::theme::Palette::current(cx);
    div()
        // A hairline is a device boundary, not a spacing value: it stays one
        // pixel however the document is scaled.
        .w(px(1.))
        .h(theme.ui_rems(1.125))
        .mx(theme.ui_rems(0.125))
        .bg(p.border.opacity(0.65))
}

fn toolbar_separator(cx: &App) -> impl IntoElement {
    let p = crate::theme::Palette::current(cx);
    div()
        .w(px(1.))
        .h(p.ui_px(16.))
        .mx(p.ui_px(3.))
        .bg(p.border.opacity(0.55))
}

fn toolbar_ghost_variant(p: &crate::theme::Palette, cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(gpui_kit::transparent_black())
        .foreground(p.text)
        .hover(p.element_hover)
        .active(p.element_active)
        .shadow(false)
}

fn toolbar_pill_wrap(p: &crate::theme::Palette) -> gpui_kit::Div {
    div()
        .h(p.ui_px(28.))
        .rounded(p.ui_px(7.0))
        .text_color(p.text)
}

/// A palette entry: the color, then its name.
fn swatch_row(label: &'static str, color: gpui_kit::Hsla, cx: &App) -> gpui_kit::Div {
    let theme = cx.editor_theme();
    h_flex()
        .gap(theme.ui_rems(0.5))
        .child(
            div()
                .size(theme.ui_rems(0.875))
                .rounded(theme.radius_sm)
                .bg(color),
        )
        .child(label)
}

/// Give a bare host name a scheme, the way the template's link input does.
pub fn normalize_href(href: &str) -> SharedString {
    let href = href.trim();
    if href.contains("://") || href.starts_with("mailto:") || href.starts_with('#') {
        return href.to_string().into();
    }
    format!("https://{href}").into()
}

/// `when_not`, the inverse of `FluentBuilder::when`, kept local.
trait WhenNot: Sized {
    fn when_not(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if condition { self } else { then(self) }
    }
}

impl<T: Sized> WhenNot for T {}

/// The highlight swatches of the color menu.
fn highlight_rows(mut menu: PopupMenu) -> PopupMenu {
    for color in HighlightColor::ALL {
        menu = menu.menu_element(Box::new(actions::ApplyColor::Highlight(color)), move |_, cx| {
            swatch_row(color.label(), cx.editor_theme().highlight_fill(Some(color)), cx)
        });
    }
    menu
}
