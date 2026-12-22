//! markview: the menu a right-click opens over selected blocks. An input
//! only knows its own text, so a press on one would put its caret there,
//! dropping the selection, and offer to copy that one block; the editor
//! takes the press instead and offers what acts on the whole selection.
//! A right-click inside one block's text is left to that block's input.

use gpui_kit::component::input::{Copy, Cut, Paste};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, BoxShadow, Context, DismissEvent, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, Point,
    Styled as _, Subscription, Window, anchored, deferred, div, hsla, px,
};

use super::actions;
use super::block::BlockContent;
use super::history::Step;
use super::view::{Caret, NotionEditor};

pub(crate) struct ContextMenu {
    pub menu: Entity<PopupMenu>,
    pub at: Point<Pixels>,
    _dismiss: Subscription,
}

impl ContextMenu {
    /// markview: a menu opened elsewhere (the text menu, see `spell`).
    pub(crate) fn new(menu: Entity<PopupMenu>, at: Point<Pixels>, dismiss: Subscription) -> Self {
        Self { menu, at, _dismiss: dismiss }
    }
}

impl NotionEditor {
    /// A right press over the selected blocks: open the selection's menu
    /// and keep the press from the input under it. `false` leaves the press
    /// to whatever is under it.
    pub(crate) fn on_page_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.has_block_selection() {
            return false;
        }
        let over_selection = self
            .selected_blocks()
            .iter()
            .filter_map(|id| self.block_bounds(*id))
            .any(|bounds| bounds.contains(&event.position));
        if !over_selection {
            return false;
        }
        cx.stop_propagation();
        window.prevent_default();
        self.open_context_menu(event.position, window, cx);
        true
    }

    fn open_context_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.focus_handle_for_editor();
        let editable = self.editable;
        let count = self.selected_blocks().len();
        let targets = if editable { self.turn_into_targets() } else { Vec::new() };
        let editor = cx.entity().downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let menu = menu
                .action_context(focus.clone())
                .label(if count == 1 { "1 block".to_string() } else { format!("{count} blocks") });
            if !editable {
                return menu.menu("Copy", Box::new(Copy));
            }
            let menu = menu
                .menu("Cut", Box::new(Cut))
                .menu("Copy", Box::new(Copy))
                .menu("Paste", Box::new(Paste))
                .separator();
            let (editor, targets) = (editor.clone(), targets.clone());
            menu.when(!targets.is_empty(), |menu| {
                menu.submenu("Turn into", window, cx, move |menu, _, _| {
                    super::turn_into::menu_items(menu, editor.clone(), &targets)
                })
            })
            .menu("Duplicate", Box::new(actions::DuplicateBlock))
            .menu("Delete", Box::new(actions::DeleteBlock))
        });
        menu.focus_handle(cx).focus(window, cx);
        let dismiss = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.context_menu = None;
            // Back to the selection, so its keys keep working.
            if this.has_block_selection() {
                this.focus_handle_for_editor().focus(window, cx);
            }
            cx.notify();
        });
        self.context_menu = Some(ContextMenu { menu, at, _dismiss: dismiss });
        cx.notify();
    }

    pub(crate) fn render_context_menu(&self, cx: &App) -> Option<AnyElement> {
        let open = self.context_menu.as_ref()?;
        let p = crate::theme::Palette::current(cx);
        let radius = 14.0;
        Some(
            deferred(
                anchored()
                    .position_mode(gpui_kit::AnchoredPositionMode::Window)
                    .position(open.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .relative()
                            .occlude()
                            .rounded(px(radius))
                            .overflow_hidden()
                            .child(crate::liquid_glass::glass_popover_backdrop(radius, p.dark))
                            .shadow(vec![
                                BoxShadow::new(
                                    px(0.),
                                    px(12.),
                                    hsla(0., 0., 0., if p.dark { 0.40 } else { 0.14 }),
                                )
                                .blur_radius(px(32.)),
                                BoxShadow::new(
                                    px(0.),
                                    px(3.),
                                    hsla(0., 0., 0., if p.dark { 0.24 } else { 0.08 }),
                                )
                                .blur_radius(px(8.)),
                            ])
                            .child(crate::liquid_glass::transparent_popup_menu(
                                open.menu.clone().into_any_element(),
                            )),
                    ),
            )
            .with_priority(super::toolbar::OVERLAY_PRIORITY + 3)
            .into_any_element(),
        )
    }

    /// Paste over selected blocks: they give way to the clipboard's
    /// Markdown, read into blocks.
    pub(crate) fn on_paste_over_blocks(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_block_selection() {
            return;
        }
        cx.stop_propagation();
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        let ids = self.selected_blocks();
        let Some(at) = ids.first().and_then(|id| self.index_of(*id)) else { return };
        let mut blocks = crate::edit::markdown::paste_blocks(&text);
        if blocks.is_empty() {
            blocks.push(BlockContent::paragraph(""));
        }
        self.record(Step::Structural, cx);
        for id in &ids {
            self.remove_block(*id, cx);
        }
        self.selected.clear();
        let mut last = None;
        for (n, block) in blocks.into_iter().enumerate() {
            last = Some(self.insert_block(at + n, block, window, cx));
        }
        if let Some(last) = last {
            self.focus_block(last, Caret::End, window, cx);
        }
        self.document_changed(cx);
        cx.notify();
    }
}
