//! New files kept as drafts, in the window: the drafts button and its menu,
//! and the Drafts list on the welcome screen. Opening a draft, like opening
//! a file, replaces what this window shows.
//!
//! A child module of `workspace`, so it reaches the workspace's own state.

use std::time::SystemTime;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Next, Workspace};
use crate::assets::Icons;
use crate::drafts;
use crate::theme::Palette;

pub(super) struct DraftEntry {
    pub id: String,
    pub title: String,
    pub modified: SystemTime,
}

pub(super) fn entries() -> Vec<DraftEntry> {
    drafts::list()
        .into_iter()
        .map(|d| DraftEntry { title: d.title(), id: d.id, modified: d.modified })
        .collect()
}

impl Workspace {
    pub(super) fn refresh_drafts(&mut self, cx: &mut Context<Self>) {
        self.drafts = entries();
        cx.notify();
    }

    /// The draft open in this window, if the document is one.
    pub(super) fn current_draft(&self) -> Option<&str> {
        self.doc.as_ref().filter(|d| d.path.is_none())?.draft.as_deref()
    }

    /// The right-click menu of a draft in the library, at the pointer.
    pub(super) fn open_draft_menu(&mut self, id: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let item = |label: &'static str, discard: bool| {
                let this = this.clone();
                let id = id.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let this = this.clone();
                    let id = id.clone();
                    window.defer(cx, move |window, cx| {
                        _ = this.update(cx, |this, cx| {
                            if discard {
                                this.confirm_discard(id, window, cx)
                            } else {
                                this.show(Next::Draft(id), window, cx)
                            }
                        });
                    });
                })
            };
            menu.label("Draft, kept in markview until saved")
                .item(item("Open", false))
                .separator()
                .item(item("Discard draft…", true))
        });
        let dismiss = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.drafts_menu = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.drafts_menu = Some((menu, dismiss));
        self.drafts_menu_at = at;
        cx.notify();
    }

    pub(super) fn render_drafts_menu(&self) -> Option<AnyElement> {
        let (menu, _) = self.drafts_menu.as_ref()?;
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(self.drafts_menu_at)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().occlude().child(menu.clone())),
            )
            .with_priority(20)
            .into_any_element(),
        )
    }

    /// The library's draft rows, above its files: each called by its
    /// heading (or first line), with a pen for an icon. A click opens the
    /// draft; a right-click offers to discard it.
    pub(super) fn draft_rows(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let p = Palette::of(cx).clone();
        let current = self.current_draft().map(str::to_string);
        self.drafts
            .iter()
            .enumerate()
            .map(|(ix, d)| {
                let is_current = current.as_deref() == Some(d.id.as_str());
                let (open, menu) = (d.id.clone(), d.id.clone());
                super::library_row_shell(("library-draft", ix).into(), is_current, &p)
                    .child(
                        Icon::new(Icons::FilePen)
                            .flex_none()
                            .size(px(15.0))
                            .text_color(if is_current { p.accent } else { p.text_muted }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.0))
                            .text_color(p.text)
                            .when(is_current, |this| this.font_weight(FontWeight::MEDIUM))
                            .child(d.title.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.show(Next::Draft(open.clone()), window, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_draft_menu(menu.clone(), event.position, window, cx)
                        }),
                    )
            })
            .collect()
    }

    /// Throw a draft away, after asking. The draft open here closes with it.
    pub(super) fn confirm_discard(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.drafts.iter().find(|d| d.id == id).map(|d| d.title.clone());
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Discard “{}”?", title.as_deref().unwrap_or("Untitled")),
            Some("The draft was never saved as a file, so it can't be restored."),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                _ = this.update_in(cx, |this, window, cx| {
                    // Every window showing the draft closes it first, so none
                    // writes it back.
                    let close = {
                        let id = id.clone();
                        move |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                            if this.current_draft() == Some(id.as_str()) {
                                this.close_doc(window, cx);
                            }
                            this.refresh_drafts(cx);
                        }
                    };
                    close(this, window, cx);
                    drafts::remove(&id);
                    this.in_other_windows(cx, move |this, window, cx| {
                        close(this, window, cx);
                        // Gone from disk already; a write under way there
                        // could have put it back.
                        drafts::remove(&id);
                    });
                    this.refresh_drafts(cx);
                    window.push_notification(markview_markdown::toast::done("Draft discarded"), cx);
                });
            }
        })
        .detach();
    }

    /// The welcome screen's Drafts list: open with a click, discard with ×.
    pub(super) fn render_welcome_drafts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.drafts.is_empty() {
            return None;
        }
        let p = Palette::of(cx).clone();
        let hover = p.element_hover;
        let rows = self.drafts.iter().take(6).enumerate().map(|(i, d)| {
            let open = d.id.clone();
            let discard = d.id.clone();
            h_flex()
                .id(("draft", i))
                .group("draft-row")
                .h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(Icon::new(Icons::FilePen).size(px(15.)).text_color(p.text_muted))
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.5)).child(d.title.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(p.text_faint)
                        .child(drafts::ago(d.modified)),
                )
                .child(
                    div()
                        .id(("draft-discard", i))
                        .flex_none()
                        .size(px(22.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .invisible()
                        .group_hover("draft-row", |s| s.visible())
                        .hover(move |s| s.bg(hover))
                        .child(Icon::new(Icons::X).size(px(13.)).text_color(p.text_muted))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Discard draft").build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.confirm_discard(discard.clone(), window, cx)
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show(Next::Draft(open.clone()), window, cx)
                }))
        });
        Some(
            v_flex()
                .w(px(440.))
                .max_w_full()
                .gap(px(2.))
                .child(
                    div()
                        .px(px(10.))
                        .pb(px(4.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_faint)
                        .child("Drafts"),
                )
                .children(rows)
                .when(self.drafts.len() > 6, |this| {
                    this.child(
                        div()
                            .px(px(10.))
                            .text_size(px(12.))
                            .text_color(p.text_faint)
                            .child(format!("{} more in the library", self.drafts.len() - 6)),
                    )
                })
                .into_any_element(),
        )
    }
}
