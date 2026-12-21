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

use super::{Doc, HEADER_HEIGHT, NewFile, Open, OpenSettings, Save, ToggleSidebar, Workspace};
use crate::assets::Icons;
use crate::motion::{self, MotionTarget};
use crate::settings::Settings;
use crate::theme::{Palette, RADIUS_PILL, RADIUS_SHEET};
use gpui_ce_motion::Motion;

/// zeron's sidebar width.
pub(super) const SIDEBAR_WIDTH: f32 = 260.0;
/// Below this content width (excluding client-side shadow paddings), the
/// sidebar floats over the document as a drawer so the main pane stays usable.
const SIDEBAR_DOCK_MIN_WIDTH: f32 = 880.0;

/// Per-frame snapshot of the sidebar animation, sampled once before layout so
/// the sidebar, header, main pane, and outline rail stay strictly in sync.
#[derive(Clone, Copy)]
pub(super) struct SidebarFrame {
    pub mounted: bool,
    pub overlay: bool,
    /// Clamped reveal progress: `0.0` (hidden) ..= `1.0` (fully open).
    pub reveal: f32,
    /// Width occupied in the root horizontal split (`0.0` in overlay mode).
    pub docked_width: f32,
    /// Final docked width once the spring settles (for wrapping text once).
    pub settled_docked_width: f32,
}

impl Workspace {
    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        let mut settings = Settings::load();
        settings.sidebar_open = self.sidebar_open;
        settings.save();
        cx.notify();
    }

    /// Dismiss the floating overlay drawer on narrow windows without altering
    /// the user's saved desktop `sidebar_open` preference.
    pub(super) fn close_sidebar_overlay(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_open {
            self.sidebar_open = false;
            cx.notify();
        }
    }

    pub(super) fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        if Palette::of(cx).layout == crate::settings::Layout::Sidebar {
            self.toggle_sidebar(cx);
        }
    }

    /// Sample the sidebar's critically damped spring once for this render frame.
    /// No `.initial(...)` is set, so launching with `sidebar_open == true` starts
    /// settled open instead of sliding in on startup.
    pub(super) fn sample_sidebar(
        &mut self,
        content_width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SidebarFrame {
        let reduced = motion::reduced_motion(cx);
        let overlay = f32::from(content_width) < SIDEBAR_DOCK_MIN_WIDTH;
        let target = if self.sidebar_open { 1.0 } else { 0.0 };
        let frame = self.sidebar_motion.sample(
            Motion::new(MotionTarget::default().x(target)).transition(motion::drawer()),
            reduced,
        );
        let reveal = frame.target().x_px().clamp(0.0, 1.0);
        let animating = frame.is_animating();
        if animating {
            window.request_animation_frame();
            cx.notify();
        }
        let mounted = self.sidebar_open || reveal > 0.002;
        self.sidebar_animating = mounted && animating && !overlay;
        let docked_width = if overlay { 0.0 } else { SIDEBAR_WIDTH * reveal };
        let settled_docked_width = if overlay || !self.sidebar_open { 0.0 } else { SIDEBAR_WIDTH };
        SidebarFrame {
            mounted,
            overlay,
            reveal,
            docked_width,
            settled_docked_width,
        }
    }

    /// The sidebar panel: fixed-width content anchored to its divider edge
    /// inside an animated clipping wrapper so nothing wraps or slices from the
    /// right. Renders inline when docked, or as a shadowed drawer over a scrim
    /// on narrow windows.
    pub(super) fn render_sidebar(
        &mut self,
        sidebar: SidebarFrame,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !sidebar.mounted {
            return None;
        }
        let reveal = sidebar.reveal;
        let p = Palette::of(cx).clone();

        let row = |id: SharedString, icon: Icons, label: &'static str| {
            let hover = p.element_hover;
            h_flex()
                .id(id)
                .h(px(32.))
                .px(px(12.))
                .gap(px(9.))
                .rounded(px(RADIUS_PILL))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(p.text)
                .hover(move |style| style.bg(hover))
                .active(|style| style.opacity(0.84))
                .child(Icon::new(icon).flex_none().size(px(15.)).text_color(p.text_muted))
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let library = (!self.library.is_empty() || !self.drafts.is_empty()).then(|| self.library_list(false, cx));
        let scroll_y = f32::from(self.sidebar_scroll.offset().y);
        let max_scroll = f32::from(self.sidebar_scroll.max_offset().y);
        let top_alpha = (-scroll_y / 16.0).clamp(0.0, 1.0);
        let bottom_alpha = ((max_scroll + scroll_y) / 16.0).clamp(0.0, 1.0);

        let top = h_flex()
            .id("sidebar-top")
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .px(px(8.))
            .items_center()
            .justify_between()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, _| {
                    if event.click_count == 2 {
                        this.sidebar_drag = false;
                        #[cfg(target_os = "linux")]
                        window.zoom_window();
                        #[cfg(target_os = "macos")]
                        window.titlebar_double_click();
                    } else {
                        this.sidebar_drag = event.click_count == 1;
                    }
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
                &p,
            ));

        let open_hover = p.element_hover;
        let open_active = p.secondary_container.opacity(0.75);
        let content = v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .bg(p.shell_bg)
            .child(top)
            .child(
                h_flex()
                    .px(px(12.))
                    .pt(px(6.))
                    .pb(px(6.))
                    .gap(px(2.))
                    .items_center()
                    .child(
                        h_flex()
                            .id("sidebar-new")
                            .flex_1()
                            .min_w_0()
                            .h(px(40.))
                            .px(px(14.))
                            .gap(px(8.))
                            .items_center()
                            .justify_center()
                            .rounded_l(px(20.))
                            .rounded_r(px(8.))
                            .bg(p.primary_container)
                            .text_color(p.on_primary_container)
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.92))
                            .active(|style| style.opacity(0.88).rounded_r(px(12.)))
                            .tooltip(|window, cx| {
                                Tooltip::new("New Markdown file")
                                    .action(&NewFile, None)
                                    .build(window, cx)
                            })
                            .child(Icon::new(Icons::FilePlus).flex_none().size(px(16.)).text_color(p.on_primary_container))
                            .child(div().truncate().child("New file"))
                            .on_click(cx.listener(|this, _, window, cx| this.on_new(&NewFile, window, cx))),
                    )
                    .child(
                        h_flex()
                            .id("sidebar-open")
                            .flex_none()
                            .h(px(40.))
                            .px(px(14.))
                            .gap(px(6.))
                            .items_center()
                            .justify_center()
                            .rounded_l(px(8.))
                            .rounded_r(px(20.))
                            .bg(p.surface_raised)
                            .text_color(p.text)
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(move |style| style.bg(open_hover))
                            .active(move |style| style.bg(open_active).rounded_l(px(12.)))
                            .tooltip(|window, cx| {
                                Tooltip::new("Open Markdown file")
                                    .action(&Open, None)
                                    .build(window, cx)
                            })
                            .child(Icon::new(Icons::FolderOpen).flex_none().size(px(15.)).text_color(p.text))
                            .child("Open")
                            .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
                    ),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(2.))
                    .pb(px(6.))
                    .child(
                        h_flex()
                            .id("sidebar-search-trigger")
                            .w_full()
                            .h(px(34.))
                            .px(px(10.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(RADIUS_PILL))
                            .bg(p.surface_raised.opacity(if p.dark { 0.80 } else { 0.90 }))
                            .border_1()
                            .border_color(p.border.opacity(0.45))
                            .text_size(px(12.5))
                            .text_color(p.text_faint)
                            .cursor_pointer()
                            .hover({
                                let hover = p.element_hover;
                                let hover_border = p.accent.opacity(0.35);
                                move |style| style.bg(hover).border_color(hover_border)
                            })
                            .active(|style| style.opacity(0.86))
                            .child(Icon::new(Icons::Search).flex_none().size(px(13.)).text_color(p.text_faint))
                            .child(div().flex_1().min_w_0().truncate().child("Search library…"))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(p.shell_bg.opacity(0.85))
                                    .border_1()
                                    .border_color(p.border.opacity(0.5))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_muted)
                                    .child("Ctrl+K"),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("sidebar-scroll")
                            .size_full()
                            .overflow_hidden()
                            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
                            .children(library),
                    )
                    .when(top_alpha > 0.01, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(18.))
                                .opacity(top_alpha)
                                .bg(linear_gradient(
                                    180.0,
                                    linear_color_stop(p.shell_bg, 0.0),
                                    linear_color_stop(p.shell_bg.opacity(0.0), 1.0),
                                )),
                        )
                    })
                    .when(bottom_alpha > 0.01, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(18.))
                                .opacity(bottom_alpha)
                                .bg(linear_gradient(
                                    0.0,
                                    linear_color_stop(p.shell_bg, 0.0),
                                    linear_color_stop(p.shell_bg.opacity(0.0), 1.0),
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(p.border.opacity(0.45))
                    .p(px(8.))
                    .child(
                        row("sidebar-settings".into(), Icons::Settings, "Settings")
                            .active(|style| style.opacity(0.82))
                            .tooltip(|window, cx| {
                                Tooltip::new("Settings")
                                    .action(&OpenSettings, None)
                                    .build(window, cx)
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(p.font_mono.clone())
                                    .text_size(px(10.5))
                                    .text_color(p.text_faint.opacity(0.85))
                                    .child("Ctrl+,"),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                    ),
            );

        let content_opacity = (0.35 + 0.65 * reveal).clamp(0.0, 1.0);
        let border_alpha = (reveal * 2.0).clamp(0.0, 1.0);

        if sidebar.overlay {
            let offset_x = -SIDEBAR_WIDTH * (1.0 - reveal);
            return Some(
                div()
                    .id("sidebar-overlay-host")
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .id("sidebar-scrim")
                            .absolute()
                            .inset_0()
                            .bg(hsla(0.0, 0.0, 0.0, (if p.dark { 0.45 } else { 0.18 }) * reveal))
                            .when(self.sidebar_open, |scrim| {
                                scrim.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.close_sidebar_overlay(cx)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("sidebar")
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(offset_x))
                            .w(px(SIDEBAR_WIDTH))
                            .overflow_hidden()
                            .bg(p.shell_bg)
                            .border_r_1()
                            .border_color(p.border.opacity(0.65 * border_alpha))
                            .shadow(vec![
                                BoxShadow::new(px(6.), px(0.), hsla(0., 0., 0., (if p.dark { 0.44 } else { 0.14 }) * reveal))
                                    .blur_radius(px(28.)),
                                BoxShadow::new(px(1.), px(0.), hsla(0., 0., 0., (if p.dark { 0.28 } else { 0.06 }) * reveal))
                                    .blur_radius(px(6.)),
                            ])
                            .occlude()
                            .child(div().size_full().opacity(content_opacity).child(content)),
                    )
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("sidebar")
                .h_full()
                .flex_none()
                .w(px(SIDEBAR_WIDTH * reveal))
                .overflow_hidden()
                .flex()
                .justify_end()
                .bg(p.shell_bg)
                .child(
                    div()
                        .flex_none()
                        .w(px(SIDEBAR_WIDTH))
                        .h_full()
                        .opacity(content_opacity)
                        .child(content),
                )
                .into_any_element(),
        )
    }

    /// The header beside the sidebar: the file name on the left, the save
    /// button, Preview / Edit switch, and (when collapsed) Settings on the right.
    pub(super) fn render_sidebar_header(
        &self,
        sidebar: SidebarFrame,
        content_width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let dirty = self.doc.as_ref().is_some_and(Doc::is_dirty);
        let name = self.doc.as_ref().map(Doc::name).unwrap_or_else(|| "markview".into());
        let full = self.doc.as_ref().and_then(|doc| doc.path.clone());
        let effective_reveal = if sidebar.overlay { 0.0 } else { sidebar.reveal };
        // Crossfade the reopen button in only after the drawer has nearly cleared,
        // so two panel toggle buttons are never visible at the same time.
        let show_toggle_t = ((0.35 - effective_reveal) / 0.35).clamp(0.0, 1.0);
        let pad_left = 14.0 + 2.0 * effective_reveal;
        let settled_pane_w = (content_width - px(sidebar.settled_docked_width)).max(px(0.));
        let roomy = Self::roomy(settled_pane_w);
        let scroll_y = self
            .editor
            .as_ref()
            .map_or(0.0, |e| e.read(cx).scroll_offset_y());
        let elev_t = (scroll_y / 28.0).clamp(0.0, 1.0);
        let header_bg = crate::select::mix(p.bg, p.surface_raised, 0.35 * elev_t);
        let header_border = p.border.opacity(0.55 * elev_t);
        let name_hover = p.element_hover;

        TitleBar::new()
            .h(px(HEADER_HEIGHT))
            .pl(px(pad_left))
            .rounded_t(px(RADIUS_SHEET))
            .bg(header_bg)
            .border_b_1()
            .border_color(header_border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .h_full()
                    .pr(px(14.))
                    .gap(px(10.))
                    .when(show_toggle_t > 0.01, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .opacity(show_toggle_t)
                                .child(Self::icon_button(
                                    "sidebar-show",
                                    Icons::PanelLeftOpen,
                                    "Show sidebar",
                                    Some(Box::new(ToggleSidebar)),
                                    cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)),
                                    false,
                                    &p,
                                )),
                        )
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .when(dirty, |this| {
                                this.child(div().size(px(7.)).flex_none().rounded_full().bg(p.accent))
                            })
                            .child(match full {
                                // Interactive pill: hover wash + trailing Copy icon,
                                // full path tooltip, click copies it.
                                Some(full) => {
                                    let shown = full.display().to_string();
                                    let tip = if self.path_copied {
                                        "Path copied".to_string()
                                    } else {
                                        shown.clone()
                                    };
                                    let copied = self.path_copied;
                                    let group: SharedString = "sidebar-header-name-pill".into();
                                    h_flex()
                                        .id("sidebar-header-name")
                                        .group(group.clone())
                                        .min_w_0()
                                        .max_w(px(340.))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .gap(px(6.))
                                        .items_center()
                                        .rounded(px(RADIUS_PILL))
                                        .cursor_pointer()
                                        .when(copied, |style| style.bg(p.success.opacity(0.10)))
                                        .when(!copied, |style| style.hover(move |style| style.bg(name_hover)))
                                        .active(|style| style.opacity(0.84))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.text)
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .when(!copied, |el| {
                                                    el.opacity(0.0).group_hover(group, |style| style.opacity(1.0))
                                                })
                                                .child(
                                                    Icon::new(if copied { Icons::Check } else { Icons::Copy })
                                                        .size(px(12.))
                                                        .text_color(if copied { p.success } else { p.text_faint }),
                                                ),
                                        )
                                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.copy_doc_path(shown.clone(), window, cx);
                                        }))
                                        .into_any_element()
                                }
                                None => h_flex()
                                    .id("sidebar-header-name")
                                    .min_w_0()
                                    .max_w(px(340.))
                                    .gap(px(7.))
                                    .items_center()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(name),
                                    )
                                    .when(self.doc.is_some(), |el| {
                                        el.child(
                                            div()
                                                .flex_none()
                                                .px(px(7.))
                                                .py(px(1.5))
                                                .rounded(px(RADIUS_PILL))
                                                .bg(p.secondary_container.opacity(0.85))
                                                .border_1()
                                                .border_color(p.border.opacity(0.6))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.on_secondary_container)
                                                .child("Draft"),
                                        )
                                    })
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
                            .gap(px(6.))
                            .when(roomy && self.doc.is_some() && self.word_count > 0, |this| {
                                let words = self.word_count;
                                let mins = self.reading_mins;
                                let stats_tip = format!("{words} words · ~{mins} min read (220 wpm)");
                                this.child(
                                    h_flex()
                                        .id("sidebar-reading-stats")
                                        .flex_none()
                                        .h(px(24.))
                                        .px(px(9.))
                                        .items_center()
                                        .rounded(px(RADIUS_PILL))
                                        .bg(p.ink(0.035))
                                        .border_1()
                                        .border_color(p.border.opacity(0.45))
                                        .text_size(px(11.5))
                                        .text_color(p.text_faint)
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(stats_tip.clone()).build(window, cx)
                                        })
                                        .child(format!("~{mins} min · {words} w")),
                                )
                            })
                            .when(dirty, |this| {
                                this.child(Self::icon_button(
                                    "sidebar-header-save",
                                    Icons::Save,
                                    "Save",
                                    Some(Box::new(Save)),
                                    cx.listener(|this, _, window, cx| this.save(false, window, cx)),
                                    false,
                                    &p,
                                ))
                            })
                            .when(self.doc.is_some(), |this| {
                                this.child(self.mode_tabs(roomy, window, cx))
                            })
                            .when(show_toggle_t > 0.01, |this| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .opacity(show_toggle_t)
                                        .child(Self::icon_button(
                                            "sidebar-header-settings",
                                            Icons::Settings,
                                            "Settings",
                                            Some(Box::new(OpenSettings)),
                                            cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                                            false,
                                            &p,
                                        )),
                                )
                            }),
                    ),
            )
    }
}
