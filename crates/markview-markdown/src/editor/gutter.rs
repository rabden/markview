//! The left gutter: the `+` insert button and the drag handle, plus the
//! drag-to-reorder machinery they drive.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::Sizable as _;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, DismissEvent, DragMoveEvent, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window, anchored,
    deferred, div, px,
};


use super::block::BlockId;
use super::actions;
use super::block::BlockRegistry;
use super::theme::ActiveEditorTheme;
use super::ui::Lucide;
use super::view::{Caret, NotionEditor, group_name};

/// The payload carried while dragging a block.
#[derive(Clone, Debug)]
pub struct DraggedBlock {
    pub id: BlockId,
}

/// What the pointer carries during a drag.
pub struct DragPreview {
    pub text: String,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.editor_theme();
        let p = crate::theme::Palette::current(cx);
        div()
            .px(theme.ui_rems(0.625))
            .py(theme.ui_rems(0.375))
            .rounded(px(crate::theme::RADIUS_CARD))
            .bg(p.surface_overlay)
            .border_1()
            .border_color(p.border.opacity(0.75))
            .text_size(theme.ui_text_size)
            .text_color(p.text)
            .shadow_md()
            .child(if self.text.is_empty() {
                "Empty block".to_string()
            } else {
                self.text.chars().take(48).collect::<String>()
            })
    }
}

/// Where a dragged block would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub index: usize,
    pub below: bool,
}

impl NotionEditor {
    /// The `+` and drag handle, shown while the pointer is over the block.
    pub(crate) fn render_gutter(
        &self,
        ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block = &self.blocks[ix];
        let id = block.id;
        let text = block.text.clone();
        let layout = self.layout_at(ix, cx);
        let label = BlockRegistry::global(cx)
            .get(&block.ty)
            .label(&block.attrs);
        let focus = self.focus_handle_for_editor();
        let caps = BlockRegistry::global(cx).get(&block.ty).caps();
        let is_table = caps.grid;
        // markview: highlight and reset only where text takes marks.
        let marks = caps.marks;
        // Centre the controls on the block's first line, using the line
        // height the input laid out with rather than the asked-for one.
        // Source blocks (math, mermaid, raw) centre on their rendered midline.
        let line_height = if caps.multiline && !caps.marks {
            self.block_bounds(id)
                .map(|bounds| bounds.size.height)
                .filter(|h| *h > px(0.))
        } else {
            None
        }
        .or_else(|| block.state.as_ref().and_then(|s| s.read(cx).line_height()))
        .unwrap_or_else(|| layout.line_height_px());
        // The controls are as tall as a marker slot and centred on the first
        // line of text, whatever size that line turned out to be.
        let theme = cx.editor_theme().clone();
        let controls_height = theme.marker_width;
        let top = (line_height - controls_height).max(px(0.)) / 2.;

        let p = crate::theme::Palette::current(cx);
        let mut controls = div()
            .absolute()
            // The controls track the block's indentation, so they stay the
            // same distance from its text however deeply it is nested.
            .left(theme.rems(0.25) + theme.indent_width * block.indent() as f32)
            .top(top)
            .h(controls_height)
            .flex()
            .items_center()
            .gap(p.ui_px(3.));
        let menu = self
            .block_menu
            .as_ref()
            .filter(|(block, _, _)| *block == id)
            .map(|(_, menu, _)| menu.clone());
        // markview: a selected block keeps its handle showing, as in Notion.
        if !self.always_show_gutter && menu.is_none() && !self.selected.contains(&id) {
            // markview: the controls come up quiet while the pointer is on
            // the block (slightly stronger for centered multiline source
            // blocks), and full strength once it reaches them, so a page
            // read with the mouse resting on it is not dotted with handles.
            let hover_opacity = if caps.multiline && !caps.marks { 0.78 } else { 0.72 };
            controls = controls
                .invisible()
                .group_hover(group_name(id), move |this| this.visible().opacity(hover_opacity))
                .hover(|this| this.opacity(1.));
        }

        let menu_dx = p.ui_px(12.);
        let menu_dy = p.ui_px(14.);
        let menu_margin = p.ui_px(8.);
        controls
            .child(
                div()
                    .rounded(px(crate::theme::RADIUS_PILL))
                    .text_color(p.text.opacity(0.9))
                    .hover(move |this| {
                        this.bg(p.secondary_container)
                            .text_color(p.on_secondary_container)
                    })
                    .child(
                        Button::new(("insert", id.0 as usize))
                            .ghost()
                            .xsmall()
                            .child(super::ui::icon("plus", p.ui_px(14.), p.text.opacity(0.9)))
                            .tooltip("Insert block")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.insert_block_below(id, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .rounded(px(crate::theme::RADIUS_PILL))
                    .hover(move |this| {
                        this.bg(p.secondary_container)
                            .text_color(p.on_secondary_container)
                    })
                    .child(draggable(
                        Button::new(("drag", id.0 as usize))
                            .ghost()
                            .xsmall()
                            .icon(Lucide("grip-vertical"))
                            .tooltip("Click for options, hold for drag")
                            .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                                this.select_block_as_node(id, window, cx);
                                // Hang the menu just under the pointer that
                                // clicked the handle.
                                let at = event.position();
                                this.block_menu_at = gpui_kit::point(at.x - menu_dx, at.y + menu_dy);
                                let (label, focus) = (label.clone(), focus.clone());
                                let targets = this.turn_into_targets();
                                let editor = cx.entity().downgrade();
                                this.open_block_menu(id, window, cx, move |menu, window, cx| {
                                    let turn = (editor.clone(), targets.clone());
                                    block_menu(id, label.clone(), focus.clone(), (is_table, marks), turn, menu, window, cx)
                                });
                            })),
                        id,
                        text,
                    )),
            )
            .children(menu.map(|menu| {
                let placed = anchored()
                    .position_mode(gpui_kit::AnchoredPositionMode::Window)
                    .position(self.block_menu_at);
                deferred(
                    placed
                        .snap_to_window_with_margin(menu_margin)
                        .child(super::ui::pop_in(
                            "block-menu-enter",
                            div().occlude().child(menu),
                            -4.,
                            cx,
                        )),
                )
                .with_priority(super::toolbar::OVERLAY_PRIORITY + 2)
            }))
            .into_any_element()
    }

    /// Open the block menu under the handle. It opens on click, not on
    /// press, so holding the handle to drag never opens it.
    fn open_block_menu(
        &mut self,
        id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) {
        let menu = PopupMenu::build(window, cx, build);
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.block_menu = None;
            cx.notify();
        });
        self.block_menu = Some((id, menu, subscription));
        cx.notify();
    }

    /// Insert an empty paragraph under `id` and put the caret in it, the way
    /// the template's `+` button does.
    pub fn insert_block_below(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let new_id = self.insert_block(ix + 1, super::block::BlockContent::paragraph(""), window, cx);
        self.focus_block(new_id, Caret::Start, window, cx);
        self.open_slash_menu(window, cx);
        if let Some(new_ix) = self.index_of(new_id)
            && let Some(state) = self.blocks[new_ix].state.as_ref()
        {
            let handle = state.focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// Select a block as a node, as clicking the drag handle does.
    pub fn select_block_as_node(
        &mut self,
        id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = vec![id];
        self.take_focus_from_blocks(window, cx);
        cx.notify();
    }

    /// Track where a dragged block would land, from anywhere on the page.
    ///
    /// markview: the pointer picks the first block whose row reaches below
    /// it, so the space between two blocks drops above the lower one, and
    /// below the last block drops at the end. Near the page's top or bottom
    /// edge the page scrolls, so a block can travel further than a screen.
    pub(crate) fn on_drag_over_page(
        &mut self,
        event: &DragMoveEvent<DraggedBlock>,
        cx: &mut Context<Self>,
    ) {
        let y = event.event.position.y;
        let mut target = None;
        let mut last = None;
        for ix in 0..self.blocks.len() {
            if !self.is_visible(ix) {
                continue;
            }
            let Some(bounds) = self.block_bounds(self.blocks[ix].id) else {
                continue;
            };
            last = Some(ix);
            if y < bounds.bottom() {
                target = Some(DropTarget { index: ix, below: y > bounds.center().y });
                break;
            }
        }
        let target = target.or(last.map(|index| DropTarget { index, below: true }));
        if self.drop_target != target {
            self.drop_target = target;
            cx.notify();
        }

        let page = event.bounds;
        let edge = cx.editor_theme().ui_rems(3.);
        let push = if y < page.top() + edge {
            page.top() + edge - y
        } else if y > page.bottom() - edge {
            -(y - (page.bottom() - edge))
        } else {
            px(0.)
        };
        if push != px(0.) {
            let max = self.page_scroll.max_offset().y;
            let mut offset = self.page_scroll.offset();
            offset.y = (offset.y + push * 0.5).clamp(-max, px(0.));
            self.page_scroll.set_offset(offset);
            cx.notify();
        }
    }

    /// Complete a drag, moving the block to the tracked position.
    pub(crate) fn on_drop_block(&mut self, dragged: &DraggedBlock, cx: &mut Context<Self>) {
        let Some(target) = self.drop_target.take() else {
            return;
        };
        let to = if target.below {
            target.index + 1
        } else {
            target.index
        };

        // Dragging one of several selected blocks moves the whole selection,
        // which is what having selected them was for.
        let moving: Vec<BlockId> = if self.selected_blocks().contains(&dragged.id) {
            self.selected_blocks()
        } else {
            vec![dragged.id]
        };
        self.reorder_blocks(&moving, to, cx);
        cx.notify();
    }

    /// Whether the block menu is open.
    pub fn block_menu_is_open(&self) -> bool {
        self.block_menu.is_some()
    }

    /// The drop target, for tests that check a drag cleaned up after itself.
    pub fn drop_target_for_test(&self) -> Option<DropTarget> {
        self.drop_target
    }

    pub(crate) fn drop_indicator(&self, ix: usize, cx: &App) -> Option<impl IntoElement> {
        let target = self.drop_target?;
        if target.index != ix {
            return None;
        }
        // The row reaches into the gutter and is padded back out of it, and
        // an absolutely positioned child is placed against the border edge —
        // so the line starts where the block's own content starts.
        let indent = self.blocks.get(ix).map(|block| block.indent()).unwrap_or(0);
        let left = cx.editor_theme().gutter_controls_width
            + cx.editor_theme().indent_width * indent as f32;
        Some(
            div()
                .absolute()
                .left(left)
                .right(px(0.))
                .when_else(
                    target.below,
                    |this| this.bottom(px(-1.)),
                    |this| this.top(px(-1.)),
                )
                .h(cx.editor_theme().ui_rems(0.125))
                .rounded(px(crate::theme::RADIUS_PILL))
                // markview: luminous accent pill bar.
                .bg(crate::theme::Palette::current(cx).accent_luminous),
        )
    }
}

/// `FluentBuilder::when` with both branches, kept local to this module.
trait WhenElse: Sized {
    fn when_else(self, condition: bool, then: impl FnOnce(Self) -> Self, other: impl FnOnce(Self) -> Self) -> Self {
        if condition { then(self) } else { other(self) }
    }
}

impl<T: Sized> WhenElse for T {}

/// The block options menu, opened from the drag handle.
fn block_menu(
    id: BlockId,
    label: gpui_kit::SharedString,
    focus: gpui_kit::FocusHandle,
    (is_table, marks): (bool, bool),
    (editor, targets): (gpui_kit::WeakEntity<NotionEditor>, Vec<super::turn_into::Target>),
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let _ = id;
    let color_focus = focus.clone();
    let table_focus = focus.clone();
    let mut menu = menu.action_context(focus).label(label);
    if is_table {
        menu = menu.submenu("Table", window, cx, {
            let focus = table_focus.clone();
            move |menu, _, _| {
                menu.action_context(focus.clone())
                    .menu("Insert row above", Box::new(actions::InsertRowAbove))
                    .menu("Insert row below", Box::new(actions::InsertRowBelow))
                    .menu("Insert column left", Box::new(actions::InsertColumnLeft))
                    .menu("Insert column right", Box::new(actions::InsertColumnRight))
                    .separator()
                    .menu("Delete row", Box::new(actions::DeleteRow))
                    .menu("Delete column", Box::new(actions::DeleteColumn))
            }
        });
    }
    let features = super::Features::of(cx);
    if features.comments {
        menu = menu.menu("Comment", Box::new(actions::AddComment));
    }
    let menu = if !marks {
        menu
    } else if !features.text_colors && !features.highlight_colors {
        // markview: one highlight, so no submenu of one.
        menu.menu(
            "Highlight",
            Box::new(actions::ApplyColor::Highlight(super::mark::HighlightColor::Yellow)),
        )
    } else {
        menu.submenu(if features.text_colors { "Color" } else { "Highlight" }, window, cx, {
            let focus = color_focus.clone();
            move |menu, _, _| color_menu(focus.clone(), features, menu)
        })
    };
    // markview: only what this block can become (see `turn_into`), and no
    // submenu at all for a block that can become nothing.
    let menu = if targets.is_empty() {
        menu
    } else {
        menu.submenu("Turn into", window, cx, move |menu, _, _| {
            super::turn_into::menu_items(menu, editor.clone(), &targets)
        })
    };
    let menu = if marks { menu.menu("Reset formatting", Box::new(actions::ClearMarks)) } else { menu };
    menu
        .separator()
        .menu("Duplicate", Box::new(actions::DuplicateBlock))
        .menu("Copy to clipboard", Box::new(actions::CopyBlock))
        .separator()
        .menu("Move up", Box::new(actions::MoveBlockUp))
        .menu("Move down", Box::new(actions::MoveBlockDown))
        .separator()
        .menu("Delete", Box::new(actions::DeleteBlock))
}

/// Give the drag handle its drag, through the imperative `Interactivity` API:
/// the styled `Button` is interactive but not stateful-interactive, so the
/// builder-style `on_drag` is not available on it.
fn draggable(mut button: Button, id: BlockId, text: String) -> Button {
    button
        .interactivity()
        .on_drag(DraggedBlock { id }, move |_, _, _, cx| {
            cx.new(|_| DragPreview { text: text.clone() })
        });
    button
}

/// The text and highlight palettes, shared with the selection toolbar.
fn color_menu(focus: gpui_kit::FocusHandle, features: super::Features, menu: PopupMenu) -> PopupMenu {
    use super::mark::{HighlightColor, TextColor};

    let mut menu = menu.action_context(focus);
    if features.text_colors {
        menu = menu.label("Text color");
        for color in TextColor::ALL {
            menu = menu.menu(color.label(), Box::new(actions::ApplyColor::Text(color)));
        }
        menu = menu.separator();
    }
    menu = menu.label("Highlight color");
    for color in HighlightColor::ALL {
        menu = menu.menu(color.label(), Box::new(actions::ApplyColor::Highlight(color)));
    }
    menu
}
