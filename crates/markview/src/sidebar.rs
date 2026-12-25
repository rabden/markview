//! The sidebar layout, after zeron's: a sidebar with open and new and the
//! library, beside a slim header that holds
//! the file name and the Preview / Edit switch. Chosen in Settings →
//! Appearance → Layout; the document itself is laid out exactly as in the top
//! bar layout.
//!
//! A child module of `workspace`, so it reaches the workspace's own state.

use gpui_kit::component::tooltip::{ManagedTooltipExt as _, Tooltip};
use gpui_kit::component::{Icon, IconName, Placement, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Doc, HEADER_HEIGHT, NewFile, Open, OpenSettings, Save, ToggleSidebar, Workspace};
use crate::assets::Icons;
use crate::motion::{self, MotionTarget};
use crate::settings::Settings;
use crate::theme::{Palette, RADIUS_PILL};
use gpui_ce_motion::Motion;

/// zeron's sidebar width.
pub(super) const SIDEBAR_WIDTH: f32 = 260.0;
/// Below this content width (excluding client-side shadow paddings), the
/// sidebar floats over the document as a drawer so the main pane stays usable.
const SIDEBAR_DOCK_MIN_WIDTH: f32 = 880.0;

#[derive(Default)]
struct GhostIconButtonState {
    hovered: bool,
    pressed: bool,
    btn: crate::liquid_glass::LiquidGlassButtonState,
}

struct SplitButtonState {
    hovered: bool,
    pressed: bool,
    focus: FocusHandle,
    btn: crate::liquid_glass::LiquidGlassButtonState,
}

impl SplitButtonState {
    fn new(cx: &mut App) -> Self {
        Self {
            hovered: false,
            pressed: false,
            focus: cx.focus_handle(),
            btn: crate::liquid_glass::LiquidGlassButtonState::default(),
        }
    }
}

/// 34×34 circular Ghost Liquid Glass icon button for sidebar topbar chrome.
/// Completely bare at rest; the Liquid Glass backdrop appears on hover or press.
fn topbar_icon_button(
    id: &'static str,
    icon: Icons,
    tooltip_text: &'static str,
    action: Option<Box<dyn Action>>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
    p: &Palette,
) -> AnyElement {
    let state = window.use_keyed_state(
        SharedString::from(format!("topbar-ghost-btn-{id}")),
        cx,
        |_, _| GhostIconButtonState::default(),
    );
    let (hovered, pressed, scale, light, moving) = state.update(cx, |s, _| {
        let (scale, light, moving) = s.btn.step(p.reduce_motion);
        (s.hovered, s.pressed, scale, light, moving)
    });
    if moving {
        window.request_animation_frame();
    }
    let show_glass = hovered || pressed;
    let fg = if show_glass { p.text } else { p.text_muted };
    let action = std::rc::Rc::new(action);
    let state_hover = state.clone();
    let state_down = state.clone();
    let state_up = state.clone();
    let state_up_out = state.clone();
    let state_click = state.clone();

    let button = h_flex()
        .id(id)
        .relative()
        .flex_none()
        .w(px(34.))
        .h(px(34.))
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .text_color(fg)
        // Ghost Liquid Glass: completely bare at rest; glass backdrop appears on hover/press.
        .when(show_glass, |el| {
            el.child(crate::liquid_glass::glass_button_backdrop_animated(
                p.dark, scale, light,
            ))
        })
        .on_hover(move |h: &bool, _, cx| {
            let hovered = *h;
            state_hover.update(cx, |s, cx| {
                if s.hovered != hovered {
                    s.hovered = hovered;
                    if !hovered {
                        s.pressed = false;
                        s.btn.set_held(false);
                    }
                    cx.notify();
                }
            });
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            state_down.update(cx, |s, cx| {
                s.pressed = true;
                s.btn.set_held(true);
                cx.notify();
            });
            window.refresh();
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            state_up.update(cx, |s, cx| {
                s.pressed = false;
                s.btn.set_held(false);
                cx.notify();
            });
            window.refresh();
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            state_up_out.update(cx, |s, cx| {
                s.pressed = false;
                s.btn.set_held(false);
                cx.notify();
            });
            window.refresh();
        })
        .on_click(move |ev, window, cx| {
            state_click.update(cx, |s, cx| {
                if s.pressed {
                    s.pressed = false;
                    s.btn.set_held(false);
                    cx.notify();
                }
            });
            on_click(ev, window, cx);
        })
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(16.5))),
        )
        .when(show_glass, |el| {
            el.when_some(
                crate::liquid_glass::glass_button_press_lens(p.dark, scale, light),
                |el, lens| el.child(lens),
            )
        });

    // Keep managed_tooltip_at on an outer wrapper because it installs its own
    // `.on_hover(...)`, which would otherwise overwrite the button's hover handler.
    div()
        .id(SharedString::from(format!("{id}-tip")))
        .flex_none()
        .managed_tooltip_at(Placement::Bottom, move |window, cx| {
            let mut tip = Tooltip::new(tooltip_text);
            if let Some(act) = action.as_deref() {
                tip = tip.action(act, None);
            }
            tip.build(window, cx)
        })
        .child(button)
        .into_any_element()
}

#[derive(Clone, Copy)]
enum WindowControlKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl WindowControlKind {
    fn id(self) -> &'static str {
        match self {
            Self::Minimize => "window-minimize",
            Self::Maximize => "window-maximize",
            Self::Restore => "window-restore",
            Self::Close => "window-close",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Minimize => IconName::WindowMinimize,
            Self::Maximize => IconName::WindowMaximize,
            Self::Restore => IconName::WindowRestore,
            Self::Close => IconName::WindowClose,
        }
    }

    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    #[allow(dead_code)]
    fn tooltip_text(self) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::Restore => "Restore",
            Self::Close => "Close",
        }
    }
}

/// Platform-native window control button for Linux CSD & Windows.
fn window_control_button(
    kind: WindowControlKind,
    id_prefix: &'static str,
    group_name: &'static str,
    p: &Palette,
) -> AnyElement {
    let is_windows = cfg!(target_os = "windows");
    let is_linux = cfg!(target_os = "linux");
    let is_close = matches!(kind, WindowControlKind::Close);
    let traffic_light = is_linux
        && p.window_controls_style == crate::theme::WindowControlsStyle::TrafficLight;
    let _tooltip_text = kind.tooltip_text();
    let btn_id: SharedString = format!("{id_prefix}-{}", kind.id()).into();

    if traffic_light {
        let (dot_bg, dot_border, dot_active, glyph_fg): (Hsla, Hsla, Hsla, Hsla) = match kind {
            WindowControlKind::Close => (
                rgb(0xff5f57).into(),
                rgb(0xe0443e).into(),
                rgb(0xbf4943).into(),
                rgb(0x4d0000).into(),
            ),
            WindowControlKind::Minimize => (
                rgb(0xfebc2e).into(),
                rgb(0xd89e24).into(),
                rgb(0xbf8e22).into(),
                rgb(0x995700).into(),
            ),
            WindowControlKind::Maximize | WindowControlKind::Restore => (
                rgb(0x28c840).into(),
                rgb(0x1aab29).into(),
                rgb(0x1d9730).into(),
                rgb(0x006500).into(),
            ),
        };
        return h_flex()
            .id(btn_id)
            .flex_none()
            .w(px(13.))
            .h(px(13.))
            .rounded_full()
            .bg(gpui_kit::linear_gradient(
                180.0,
                gpui_kit::linear_color_stop(dot_bg, 0.0),
                gpui_kit::linear_color_stop(dot_border, 1.0),
            ))
            .border_1()
            .border_color(dot_border.opacity(if p.dark { 0.45 } else { 0.72 }))
            .items_center()
            .justify_center()
            .cursor_default()
            .active(move |style| style.bg(dot_active))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                match kind {
                    WindowControlKind::Minimize => window.minimize_window(),
                    WindowControlKind::Maximize | WindowControlKind::Restore => window.zoom_window(),
                    WindowControlKind::Close => window.remove_window(),
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .group_hover(group_name, |s| s.opacity(1.0))
                    .text_color(glyph_fg)
                    .child(
                        svg()
                            .path(match kind {
                                WindowControlKind::Close => "icons/traffic-close.svg",
                                WindowControlKind::Minimize => "icons/traffic-minimize.svg",
                                WindowControlKind::Maximize => "icons/traffic-maximize.svg",
                                WindowControlKind::Restore => "icons/traffic-restore.svg",
                            })
                            .size(px(8.5))
                            .text_color(glyph_fg),
                    ),
            )
            .into_any_element();
    }

    let fg = p.text_muted;
    let (rest_bg, hover_bg, hover_fg, active_bg, active_fg, icon_size) = if is_windows {
        let close_hover: Hsla = rgb(0xc42b1c).into();
        let close_active: Hsla = rgb(0xb5271a).into();
        let white: Hsla = rgb(0xffffff).into();
        (
            gpui_kit::transparent_black(),
            if is_close { close_hover } else { p.element_hover },
            if is_close { white } else { p.text },
            if is_close { close_active } else { p.element_active },
            if is_close { white } else { p.text },
            px(14.),
        )
    } else {
        (
            p.ink(if p.dark { 0.075 } else { 0.055 }),
            if is_close {
                p.danger.opacity(0.16)
            } else {
                p.ink(if p.dark { 0.14 } else { 0.10 })
            },
            if is_close { p.danger } else { p.text },
            if is_close {
                p.danger.opacity(0.24)
            } else {
                p.ink(if p.dark { 0.20 } else { 0.14 })
            },
            if is_close { p.danger } else { p.text },
            px(14.5),
        )
    };

    h_flex()
        .id(btn_id)
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_default()
        .bg(rest_bg)
        .text_color(fg)
        .when(is_windows, |el| el.w(px(46.)).h_full().rounded_none())
        .when(!is_windows, |el| el.w(px(28.)).h(px(28.)).rounded_full())
        .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
        .active(move |style| style.bg(active_bg).text_color(active_fg))
        .when(is_windows, |el| el.window_control_area(kind.area()))
        .when(is_linux, |el| {
            el.on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                match kind {
                    WindowControlKind::Minimize => window.minimize_window(),
                    WindowControlKind::Maximize | WindowControlKind::Restore => window.zoom_window(),
                    WindowControlKind::Close => window.remove_window(),
                }
            })
        })
        .child(Icon::new(kind.icon()).size(icon_size))
        .into_any_element()
}

/// Platform-appropriate window controls inside the 44px sheet header or sidebar top.
/// Preserves native traffic lights on macOS and avoids duplicating server-side
/// decorations on Linux.
fn render_window_controls(
    id_prefix: &'static str,
    window: &Window,
    p: &Palette,
) -> Option<AnyElement> {
    if cfg!(target_os = "macos") || cfg!(target_family = "wasm") {
        return None;
    }

    #[cfg(target_os = "linux")]
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return None;
    }

    let is_windows = cfg!(target_os = "windows");
    let is_linux = cfg!(target_os = "linux");
    let on_left = is_linux
        && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
    let traffic_light = is_linux
        && p.window_controls_style == crate::theme::WindowControlsStyle::TrafficLight;
    let supported = window.window_controls();
    let group_name = if id_prefix == "sidebar-top" {
        "sidebar-top-traffic-lights"
    } else {
        "sidebar-header-traffic-lights"
    };

    let min_btn = supported
        .minimize
        .then(|| window_control_button(WindowControlKind::Minimize, id_prefix, group_name, p));
    let max_btn = supported.maximize.then(|| {
        let kind = if window.is_maximized() {
            WindowControlKind::Restore
        } else {
            WindowControlKind::Maximize
        };
        window_control_button(kind, id_prefix, group_name, p)
    });
    let close_btn = window_control_button(WindowControlKind::Close, id_prefix, group_name, p);

    let row = h_flex()
        .id(SharedString::from(format!("{id_prefix}-window-controls")))
        .when(traffic_light, |el| el.group(group_name))
        .flex_none()
        .items_center()
        .when(is_windows, |el| el.h_full().gap(px(0.)))
        .when(!is_windows && traffic_light, |el| el.gap(px(8.)))
        .when(!is_windows && !traffic_light, |el| el.gap(px(6.)));

    let row = if on_left {
        row.child(close_btn).children(min_btn).children(max_btn)
    } else {
        row.children(min_btn).children(max_btn).child(close_btn)
    };

    Some(row.into_any_element())
}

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
    /// Inner corner radii of the window frame (non-zero on untiled Linux CSD).
    pub corners: Corners<Pixels>,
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
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        SidebarFrame {
            mounted,
            overlay,
            reveal,
            docked_width,
            settled_docked_width,
            corners,
        }
    }

    /// The sidebar panel: fixed-width content anchored to its divider edge
    /// inside an animated clipping wrapper so nothing wraps or slices from the
    /// right. Renders inline when docked, or as a shadowed drawer over a scrim
    /// on narrow windows.
    pub(super) fn render_sidebar(
        &mut self,
        sidebar: SidebarFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !sidebar.mounted {
            return None;
        }
        let reveal = sidebar.reveal;
        let corners = sidebar.corners;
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

        let controls_on_left = cfg!(target_os = "linux")
            && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
        let sidebar_left_controls = if controls_on_left {
            render_window_controls("sidebar-top", window, &p)
        } else {
            None
        };
        let top = h_flex()
            .id("sidebar-top")
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .px(px(12.))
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
            .child(match sidebar_left_controls {
                Some(controls) => controls,
                None => div().flex_1().into_any_element(),
            });

        let new_state = window.use_keyed_state(
            SharedString::from("sidebar-new-split-state"),
            cx,
            |_, cx| SplitButtonState::new(cx),
        );
        let (new_hovered, new_pressed, new_scale, new_light, new_moving, new_focus) =
            new_state.update(cx, |s, _| {
                let (scale, light, moving) = s.btn.step(p.reduce_motion);
                (s.hovered, s.pressed, scale, light, moving, s.focus.clone())
            });
        let new_focused = new_focus.is_focused(window);
        let open_state = window.use_keyed_state(
            SharedString::from("sidebar-open-split-state"),
            cx,
            |_, cx| SplitButtonState::new(cx),
        );
        let (open_hovered, open_pressed, open_scale, open_light, open_moving, open_focus) =
            open_state.update(cx, |s, _| {
                let (scale, light, moving) = s.btn.step(p.reduce_motion);
                (s.hovered, s.pressed, scale, light, moving, s.focus.clone())
            });
        let open_focused = open_focus.is_focused(window);
        if new_moving || open_moving {
            window.request_animation_frame();
        }

        let new_bg = if new_pressed {
            crate::select::mix(p.primary_container, p.on_primary_container, if p.dark { 0.18 } else { 0.15 })
        } else if new_hovered {
            crate::select::mix(p.primary_container, p.on_primary_container, if p.dark { 0.11 } else { 0.09 })
        } else {
            p.primary_container
        };
        let new_border = if new_pressed {
            p.on_primary_container.opacity(if p.dark { 0.38 } else { 0.30 })
        } else if new_hovered {
            p.on_primary_container.opacity(if p.dark { 0.28 } else { 0.22 })
        } else {
            p.on_primary_container.opacity(if p.dark { 0.10 } else { 0.12 })
        };
        let new_inner_r = if new_pressed { 14.0 } else if new_hovered { 9.0 } else { 6.0 };
        let new_active_bg = crate::select::mix(p.primary_container, p.on_primary_container, if p.dark { 0.20 } else { 0.17 });
        let new_active_border = p.on_primary_container.opacity(if p.dark { 0.42 } else { 0.34 });

        let open_rest_bg = p.ink(if p.dark { 0.06 } else { 0.075 });
        let open_bg = if open_pressed {
            p.secondary_container.opacity(if p.dark { 0.85 } else { 0.78 })
        } else if open_hovered {
            crate::select::mix(p.shell_bg, p.text, if p.dark { 0.11 } else { 0.085 })
        } else {
            open_rest_bg
        };
        let open_border = if open_pressed {
            p.accent.opacity(if p.dark { 0.38 } else { 0.32 })
        } else if open_hovered {
            p.ink(if p.dark { 0.24 } else { 0.18 })
        } else {
            p.border.opacity(if p.dark { 0.32 } else { 0.45 })
        };
        let open_inner_r = if open_pressed { 14.0 } else if open_hovered { 9.0 } else { 6.0 };
        let open_active_bg = p.secondary_container.opacity(if p.dark { 0.90 } else { 0.84 });
        let open_active_border = p.accent.opacity(if p.dark { 0.45 } else { 0.38 });
        let focus_ring = p.accent;

        let new_hover_state = new_state.clone();
        let new_down_state = new_state.clone();
        let new_up_state = new_state.clone();
        let new_up_out_state = new_state.clone();
        let new_click_state = new_state.clone();

        let open_hover_state = open_state.clone();
        let open_down_state = open_state.clone();
        let open_up_state = open_state.clone();
        let open_up_out_state = open_state.clone();
        let open_click_state = open_state.clone();

        let content = v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .rounded_tl(corners.top_left)
            .rounded_bl(corners.bottom_left)
            .bg(p.shell_bg)
            .child(top)
            .child(
                h_flex()
                    .px(px(12.))
                    .pt(px(2.))
                    .pb(px(4.))
                    .gap(px(2.))
                    .items_center()
                    .child(
                        div()
                            .id("sidebar-new-tip")
                            .flex_1()
                            .min_w_0()
                            .managed_tooltip_at(Placement::Bottom, |window, cx| {
                                Tooltip::new("New Markdown file")
                                    .action(&NewFile, None)
                                    .build(window, cx)
                            })
                            .child(
                                h_flex()
                                    .id("sidebar-new")
                                    .relative()
                                    .w_full()
                                    .min_w_0()
                                    .h(px(36.))
                                    .px(px(12.))
                                    .gap(px(6.))
                                    .items_center()
                                    .justify_center()
                                    .rounded_l(px(18.))
                                    .rounded_r(px(new_inner_r))
                                    .border_1()
                                    .border_color(new_border)
                                    .bg(new_bg)
                                    .text_color(p.on_primary_container)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .track_focus(&new_focus)
                                    .when(new_focused, |el| el.border_color(focus_ring))
                                    .active(move |style| {
                                        style
                                            .bg(new_active_bg)
                                            .border_color(new_active_border)
                                            .rounded_r(px(14.))
                                    })
                                    .on_hover(move |h: &bool, _, cx| {
                                        let hovered = *h;
                                        new_hover_state.update(cx, |s, cx| {
                                            if s.hovered != hovered {
                                                s.hovered = hovered;
                                                if !hovered {
                                                    s.pressed = false;
                                                    s.btn.set_held(false);
                                                }
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        cx.stop_propagation();
                                        new_down_state.update(cx, |s, cx| {
                                            s.pressed = true;
                                            s.btn.set_held(true);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                                        new_up_state.update(cx, |s, cx| {
                                            s.pressed = false;
                                            s.btn.set_held(false);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                                        new_up_out_state.update(cx, |s, cx| {
                                            s.pressed = false;
                                            s.btn.set_held(false);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .child(
                                        Icon::new(Icons::FilePlus)
                                            .flex_none()
                                            .size(px(15.))
                                            .text_color(p.on_primary_container),
                                    )
                                    .child(div().truncate().child("New file"))
                                    .when_some(
                                        crate::liquid_glass::glass_button_press_lens(
                                            p.dark, new_scale, new_light,
                                        ),
                                        |el, lens| el.child(lens),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        new_click_state.update(cx, |s, cx| {
                                            if s.pressed {
                                                s.pressed = false;
                                                s.btn.set_held(false);
                                                cx.notify();
                                            }
                                        });
                                        this.on_new(&NewFile, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("sidebar-open-tip")
                            .flex_none()
                            .managed_tooltip_at(Placement::Bottom, |window, cx| {
                                Tooltip::new("Open Markdown file")
                                    .action(&Open, None)
                                    .build(window, cx)
                            })
                            .child(
                                h_flex()
                                    .id("sidebar-open")
                                    .relative()
                                    .h(px(36.))
                                    .px(px(12.))
                                    .gap(px(6.))
                                    .items_center()
                                    .justify_center()
                                    .rounded_l(px(open_inner_r))
                                    .rounded_r(px(18.))
                                    .border_1()
                                    .border_color(open_border)
                                    .bg(open_bg)
                                    .text_color(p.text)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .track_focus(&open_focus)
                                    .when(open_focused, |el| el.border_color(focus_ring))
                                    .active(move |style| {
                                        style
                                            .bg(open_active_bg)
                                            .border_color(open_active_border)
                                            .rounded_l(px(14.))
                                    })
                                    .on_hover(move |h: &bool, _, cx| {
                                        let hovered = *h;
                                        open_hover_state.update(cx, |s, cx| {
                                            if s.hovered != hovered {
                                                s.hovered = hovered;
                                                if !hovered {
                                                    s.pressed = false;
                                                    s.btn.set_held(false);
                                                }
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        cx.stop_propagation();
                                        open_down_state.update(cx, |s, cx| {
                                            s.pressed = true;
                                            s.btn.set_held(true);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                                        open_up_state.update(cx, |s, cx| {
                                            s.pressed = false;
                                            s.btn.set_held(false);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                                        open_up_out_state.update(cx, |s, cx| {
                                            s.pressed = false;
                                            s.btn.set_held(false);
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                                    .child(
                                        Icon::new(Icons::FolderOpen)
                                            .flex_none()
                                            .size(px(15.))
                                            .text_color(p.text),
                                    )
                                    .child("Open")
                                    .when_some(
                                        crate::liquid_glass::glass_button_press_lens(
                                            p.dark, open_scale, open_light,
                                        ),
                                        |el, lens| el.child(lens),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        open_click_state.update(cx, |s, cx| {
                                            if s.pressed {
                                                s.pressed = false;
                                                s.btn.set_held(false);
                                                cx.notify();
                                            }
                                        });
                                        this.open_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .child(
                        h_flex()
                            .id("sidebar-search-trigger")
                            .relative()
                            .w_full()
                            .h(px(32.))
                            .px(px(12.))
                            .gap(px(9.))
                            .items_center()
                            .rounded(px(RADIUS_PILL))
                            .when(self.palette_open, |el| {
                                el.border_1().border_color(p.accent.opacity(0.45))
                            })
                            .child(crate::liquid_glass::glass_input_backdrop(
                                16.0,
                                p.dark,
                                self.palette_open,
                            ))
                            .text_size(px(13.))
                            .text_color(p.text_faint)
                            .cursor_pointer()
                            .hover({
                                let hover = p.ink(if p.dark { 0.05 } else { 0.04 });
                                move |style| style.bg(hover)
                            })
                            .active(|style| style.opacity(0.88))
                            .child(Icon::new(Icons::Search).flex_none().size(px(15.)).text_color(p.text_faint))
                            .child(div().flex_1().min_w_0().truncate().child("Search library…"))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(p.ink(0.06))
                                    .font_family(p.font_mono.clone())
                                    .text_size(px(10.5))
                                    .text_color(p.text_muted)
                                    .child(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }),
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
                            .px(px(4.))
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
                    .border_color(p.border.opacity(0.35))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        row("sidebar-settings".into(), Icons::Settings, "Settings")
                            .h(px(34.))
                            .active(|style| style.opacity(0.82))
                            .managed_tooltip_at(Placement::Right, |window, cx| {
                                Tooltip::new("Settings")
                                    .action(&OpenSettings, None)
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                    ),
            );

        let content_opacity = (0.35 + 0.65 * reveal).clamp(0.0, 1.0);
        let border_alpha = (reveal * 2.0).clamp(0.0, 1.0);
        let offset_x = -SIDEBAR_WIDTH * (1.0 - reveal);

        if sidebar.overlay {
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
                            .rounded_tl(corners.top_left)
                            .rounded_tr(corners.top_right)
                            .rounded_bl(corners.bottom_left)
                            .rounded_br(corners.bottom_right)
                            .bg(hsla(0.0, 0.0, 0.0, (if p.dark { 0.45 } else { 0.18 }) * reveal))
                            .when(self.sidebar_open, |scrim| {
                                scrim.occlude().on_mouse_down(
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
                            .rounded_tl(corners.top_left)
                            .rounded_bl(corners.bottom_left)
                            .when(reveal < 0.99, |el| el.overflow_hidden())
                            .bg(p.shell_bg)
                            .border_r_1()
                            .border_color(p.border.opacity(0.65 * border_alpha))
                            .shadow(p.elevation_popover())
                            .occlude()
                            .child(div().size_full().opacity(content_opacity).child(content)),
                    )
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("sidebar")
                .relative()
                .h_full()
                .flex_none()
                .w(px(SIDEBAR_WIDTH * reveal))
                .rounded_tl(corners.top_left)
                .rounded_bl(corners.bottom_left)
                .when(reveal < 0.99, |el| el.overflow_hidden())
                .bg(p.shell_bg)
                .border_r_1()
                .border_color(p.border.opacity((if p.dark { 0.45 } else { 0.65 }) * border_alpha))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(offset_x))
                        .w(px(SIDEBAR_WIDTH))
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let dirty = self.doc.as_ref().is_some_and(Doc::is_dirty);
        let name = self.doc.as_ref().map(Doc::name).unwrap_or_else(|| "markview".into());
        let full = self.doc.as_ref().and_then(|doc| doc.path.clone());
        let effective_reveal = if sidebar.overlay { 0.0 } else { sidebar.reveal };
        // Crossfade the reopen button in only after the drawer has nearly cleared,
        // so two panel toggle buttons are never visible at the same time.
        let show_toggle_t = ((0.35 - effective_reveal) / 0.35).clamp(0.0, 1.0);
        let pad_left = 12.0 + 4.0 * effective_reveal;
        let settled_pane_w = (content_width - px(sidebar.settled_docked_width)).max(px(0.));
        let roomy = Self::roomy(settled_pane_w);
        let name_hover = p.element_hover;

        let controls_on_left = cfg!(target_os = "linux")
            && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
        let window_controls = render_window_controls("sidebar-header", window, &p);
        let (left_controls, right_controls) = if controls_on_left {
            // Show left controls in the main pane header only when the sidebar is collapsed/overlay
            let left = if show_toggle_t > 0.01 { window_controls } else { None };
            (left, None)
        } else {
            (None, window_controls)
        };
        let fixed_toggle_clearance = if controls_on_left {
            if left_controls.is_some() { 44.0 } else { 112.0 }
        } else {
            44.0
        };
        let toggle_clearance = if sidebar.overlay {
            fixed_toggle_clearance
        } else {
            (1.0 - sidebar.reveal) * fixed_toggle_clearance
        };
        let pad_right = if right_controls.is_some() {
            if cfg!(target_os = "windows") { 0.0 } else { 10.0 }
        } else {
            14.0
        };
        let is_web = cfg!(target_family = "wasm");
        let is_linux = cfg!(target_os = "linux");
        let is_macos = cfg!(target_os = "macos");
        let is_client_decorated = matches!(window.window_decorations(), Decorations::Client { .. });

        let entity = cx.entity().downgrade();
        let save_btn = if dirty {
            let entity = entity.clone();
            Some(topbar_icon_button(
                "sidebar-header-save",
                Icons::Save,
                "Save",
                Some(Box::new(Save)),
                move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| this.save(false, window, cx));
                },
                window,
                cx,
                &p,
            ))
        } else {
            None
        };
        let settings_btn = if show_toggle_t > 0.01 {
            Some(topbar_icon_button(
                "sidebar-header-settings",
                Icons::Settings,
                "Settings",
                Some(Box::new(OpenSettings)),
                move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| this.open_settings(window, cx));
                },
                window,
                cx,
                &p,
            ))
        } else {
            None
        };

        h_flex()
            .id("sidebar-header")
            .occlude()
            .flex_none()
            .w_full()
            .min_w_0()
            .h(px(HEADER_HEIGHT))
            .pl(px(pad_left))
            .pr(px(pad_right))
            .gap(px(10.))
            .items_center()
            .justify_between()
            .rounded_tr(corners.top_right)
            .when(sidebar.reveal < 0.01, |el| el.rounded_tl(corners.top_left))
            .when(!is_web, |el| el.window_control_area(WindowControlArea::Drag))
            .when(is_linux && is_client_decorated, |el| {
                el.on_mouse_down(MouseButton::Right, |ev, window, _| {
                    window.show_window_menu(ev.position);
                })
            })
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.sidebar_drag = false))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, _| {
                    if event.click_count == 2 {
                        this.sidebar_drag = false;
                        if is_linux {
                            window.zoom_window();
                        } else if is_macos {
                            window.titlebar_double_click();
                        }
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
            .children(left_controls)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(toggle_clearance))
                    .gap(px(10.))
                    .items_center()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .when(self.doc.is_some(), |this| {
                                this.child(match full {
                                    // Interactive pill: hover wash + trailing Copy icon,
                                    // compact path tooltip, click copies full path.
                                    Some(full) => {
                                        let shown = full.display().to_string();
                                        let compact = match (
                                            full.parent().and_then(|d| d.file_name()),
                                            full.file_name(),
                                        ) {
                                            (Some(parent), Some(file)) => {
                                                format!("…/{}/{}", parent.to_string_lossy(), file.to_string_lossy())
                                            }
                                            (_, Some(file)) => file.to_string_lossy().to_string(),
                                            _ => shown.clone(),
                                        };
                                        let tip = if self.path_copied {
                                            "Path copied".to_string()
                                        } else {
                                            format!("{compact} · Click to copy")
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
                                            .when(dirty, |el| {
                                                el.child(div().size(px(7.)).flex_none().rounded_full().bg(p.accent))
                                            })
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
                                            .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                                                Tooltip::new(tip.clone()).build(window, cx)
                                            })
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
                                        .px(px(8.))
                                        .py(px(3.))
                                        .gap(px(6.))
                                        .items_center()
                                        .when(dirty, |el| {
                                            el.child(div().size(px(7.)).flex_none().rounded_full().bg(p.accent))
                                        })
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
                                                .px(px(7.))
                                                .py(px(1.5))
                                                .rounded(px(RADIUS_PILL))
                                                .bg(p.ink(0.06))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_muted)
                                                .child("Draft"),
                                        )
                                        .when(self.doc.is_some(), |el| {
                                            el.managed_tooltip_at(Placement::Bottom, |window, cx| {
                                                Tooltip::new("Kept in markview as a draft. Save to make it a file.")
                                                    .build(window, cx)
                                            })
                                        })
                                        .into_any_element(),
                                })
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .items_center()
                            .gap(px(12.))
                            .when(roomy && self.doc.is_some() && self.word_count > 0, |this| {
                                let words = self.word_count;
                                let mins = self.reading_mins;
                                let stats_tip = format!("{words} words · ~{mins} min read (220 wpm)");
                                this.child(
                                    h_flex()
                                        .id("sidebar-reading-stats")
                                        .flex_none()
                                        .items_center()
                                        .text_size(px(12.0))
                                        .text_color(p.text_muted)
                                        .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                                            Tooltip::new(stats_tip.clone()).build(window, cx)
                                        })
                                        .child(format!("~{mins} min · {words} w")),
                                )
                            })
                            .when_some(save_btn, |this, btn| this.child(btn))
                            .when(self.doc.is_some(), |this| {
                                this.child(self.mode_tabs(roomy, window, cx))
                            })
                            .when_some(settings_btn, |this, btn| {
                                this.child(
                                    h_flex()
                                        .flex_none()
                                        .w(px(34.0 * show_toggle_t))
                                        .h(px(34.))
                                        .items_center()
                                        .justify_center()
                                        .when(show_toggle_t < 0.99, |el| el.overflow_hidden())
                                        .opacity(show_toggle_t)
                                        .child(btn),
                                )
                            }),
                    ),
            )
            .children(right_controls)
    }
}
