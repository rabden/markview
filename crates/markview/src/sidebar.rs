//! The sidebar layout, after zeron's: a sidebar with open and new and the
//! library, beside a slim header that holds
//! the file name and the Preview / Edit switch. Chosen in Settings →
//! Appearance → Layout; the document itself is laid out exactly as in the top
//! bar layout.
//!
//! A child module of `workspace`, so it reaches the workspace's own state.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Doc, HEADER_HEIGHT, NewFile, Save, ToggleSidebar, Workspace};
use crate::assets::Icons;
use crate::motion::{self, MotionTarget};
use crate::settings::Settings;
use crate::theme::Palette;
use gpui_ce_motion::Motion;

/// zeron's sidebar width.
pub(super) const SIDEBAR_WIDTH: f32 = 260.0;

impl Workspace {
    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        let mut settings = Settings::load();
        settings.sidebar_open = self.sidebar_open;
        settings.save();
        cx.notify();
    }

    pub(super) fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        if Palette::of(cx).layout == crate::settings::Layout::Sidebar {
            self.toggle_sidebar(cx);
        }
    }

    /// The sidebar as it opens or folds: its width rides one spring, its
    /// content keeps its width and is clipped, so nothing rewraps mid-way.
    pub(super) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let reduced = motion::reduced_motion(cx);
        let frame = self.sidebar_motion.sample(
            Motion::new(MotionTarget::default().opacity(1.0))
                .initial(MotionTarget::default().opacity(0.0))
                .exit(MotionTarget::default().opacity(0.0))
                .present(self.sidebar_open)
                .transition(motion::spring()),
            reduced,
        );
        self.sidebar_animating = frame.is_mounted() && frame.is_animating();
        if !frame.is_mounted() {
            return None;
        }
        if frame.is_animating() {
            window.request_animation_frame();
            cx.notify();
        }
        let reveal = frame.target().alpha();
        let p = Palette::of(cx).clone();

        let row = |id: SharedString, icon: Icons, label: &'static str| {
            let hover = p.element_hover;
            h_flex()
                .id(id)
                .h(px(32.))
                .px(px(8.))
                .gap(px(10.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(13.5))
                .text_color(p.text)
                .hover(move |style| style.bg(hover))
                .child(Icon::new(icon).size(px(16.)).text_color(p.text_muted))
                .child(label)
        };
        let library = (!self.library.is_empty() || !self.drafts.is_empty()).then(|| self.library_list(false, cx));

        let top = h_flex()
            .id("sidebar-top")
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .px(px(8.))
            .justify_between()
            // Empty room here moves the window, like the title bar: only
            // once the pointer drags, so a press on the button below is
            // never taken by the compositor's move grab.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.sidebar_drag = event.click_count == 1;
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.sidebar_drag = false))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                if this.sidebar_drag && event.pressed_button == Some(MouseButton::Left) {
                    this.sidebar_drag = false;
                    window.start_window_move();
                }
            }))
            .child(Self::icon_button(
                "sidebar-hide",
                Icons::PanelLeftClose,
                "Hide sidebar",
                Some(Box::new(ToggleSidebar)),
                cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)),
                false,
            ));

        let content = v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .child(top)
            .child(
                v_flex()
                    .px(px(8.))
                    .pt(px(6.))
                    .gap(px(2.))
                    .child(
                        row("sidebar-open".into(), Icons::FolderOpen, "Open file")
                            .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
                    )
                    .child(
                        row("sidebar-new".into(), Icons::FilePlus, "New file")
                            .on_click(cx.listener(|this, _, window, cx| this.on_new(&NewFile, window, cx))),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .children(library),
            )
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(p.border)
                    .p(px(8.))
                    .child(
                        row("sidebar-settings".into(), Icons::Settings, "Settings")
                            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                    ),
            );

        Some(
            div()
                .id("sidebar")
                .h_full()
                .flex_none()
                .w(px(SIDEBAR_WIDTH * reveal))
                .overflow_hidden()
                .bg(p.surface)
                .border_r_1()
                .border_color(p.border.opacity(reveal))
                .child(div().h_full().opacity(reveal).child(content))
                .into_any_element(),
        )
    }

    /// The header beside the sidebar: the file and where it lives on the
    /// left, the save button and the Preview / Edit switch on the right.
    pub(super) fn render_sidebar_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let dirty = self.doc.as_ref().is_some_and(Doc::is_dirty);
        let name = self.doc.as_ref().map(Doc::name).unwrap_or_else(|| "markview".into());
        let full = self.doc.as_ref().and_then(|doc| doc.path.clone());
        TitleBar::new()
            .h(px(HEADER_HEIGHT))
            .pl(px(if self.sidebar_open { 16. } else { 8. }))
            .bg(p.bg)
            .border_b_0()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .h_full()
                    .pr(px(6.))
                    .gap(px(10.))
                    .when(!self.sidebar_open, |this| {
                        this.child(Self::icon_button(
                            "sidebar-show",
                            Icons::PanelLeftOpen,
                            "Show sidebar",
                            Some(Box::new(ToggleSidebar)),
                            cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)),
                            false,
                        ))
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .when(dirty, |this| {
                                this.child(div().size(px(7.)).flex_none().rounded_full().bg(p.accent))
                            })
                            .child(match full {
                                // The name alone; the full path on hover, and a
                                // click copies it, as in the top bar.
                                Some(full) => {
                                    let shown = full.display().to_string();
                                    let tip = shown.clone();
                                    div()
                                        .id("sidebar-header-name")
                                        .flex_none()
                                        .max_w(px(260.))
                                        .truncate()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .cursor_pointer()
                                        .child(name)
                                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(shown.clone()));
                                            window.push_notification(markview_markdown::toast::done("File path copied"), cx);
                                        })
                                        .into_any_element()
                                }
                                None => div()
                                    .id("sidebar-header-name")
                                    .flex_none()
                                    .max_w(px(260.))
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(name)
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Kept in markview as a draft. Save to make it a file.").build(window, cx)
                                    })
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .when(dirty, |this| {
                                this.child(Self::icon_button(
                                    "sidebar-header-save",
                                    Icons::Save,
                                    "Save",
                                    Some(Box::new(Save)),
                                    cx.listener(|this, _, window, cx| this.save(false, window, cx)),
                                    false,
                                ))
                            })
                            .when(self.doc.is_some(), |this| {
                                let sidebar = if self.sidebar_open { px(SIDEBAR_WIDTH) } else { px(0.) };
                                this.child(self.mode_tabs(Self::roomy(window.viewport_size().width - sidebar), window, cx))
                            }),
                    ),
            )
    }
}
