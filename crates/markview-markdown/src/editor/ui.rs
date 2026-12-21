//! Shared presentation helpers: icons, popover surfaces, toolbar buttons.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    ParentElement as _,
    Animation, AnimationExt as _, AnyElement, App, Div, ElementId,
    InteractiveElement as _, IntoElement, SharedString, Styled as _, div, hsla, px,
};

use super::theme::ActiveEditorTheme;

/// An icon from the bundled Lucide set, named the way the Tiptap template
/// names them (`heading-1`, `list-ordered`, …).
#[derive(Clone, Copy)]
pub struct Lucide(pub &'static str);

impl gpui_kit::assets::IconNamed for Lucide {
    fn path(self) -> SharedString {
        format!("icons/{}.svg", self.0).into()
    }
}

pub fn icon(name: &'static str, size: gpui_kit::Pixels, color: gpui_kit::Hsla) -> impl IntoElement {
    gpui_kit::svg()
        .path(Lucide(name).path_string())
        .size(size)
        .flex_none()
        .text_color(color)
}

impl Lucide {
    fn path_string(self) -> SharedString {
        format!("icons/{}.svg", self.0).into()
    }
}

/// The popover surface shared by the slash menu, toolbar and link editor.
///
/// This is the framework's own popup treatment — the one Select, Combobox and
/// the menus use — so the editor's surfaces cannot drift away from the ones
/// beside them.
pub fn popover_surface(cx: &App) -> Div {
    let p = crate::theme::Palette::current(cx);
    div()
        .relative()
        .overflow_hidden()
        .bg(p.surface_overlay)
        .text_color(p.text)
        .rounded(px(crate::theme::RADIUS_CARD))
        .border_1()
        .border_color(p.floating_border())
        .shadow(p.floating_shadows())
        .when(p.dark, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(p.specular_rim()),
            )
        })
        .p(cx.editor_theme().rems(0.375))
}

/// How long a floating surface takes to ease in.
const POP_IN: Duration = Duration::from_millis(90);

/// The entrance every floating surface shares: a short fade with a few
/// pixels of travel toward where it rests (negative comes down from above,
/// positive rises from below). The animation is keyed by `id`, so it plays
/// when the surface appears and not on each repaint. Reduced motion shows it
/// at rest.
pub fn pop_in(id: impl Into<ElementId>, surface: Div, travel: f32, cx: &App) -> AnyElement {
    if cx.editor_theme().reduce_motion {
        return surface.into_any_element();
    }
    surface
        .with_animation(
            id,
            Animation::new(POP_IN).with_easing(gpui_kit::base::animation::ease_out_cubic),
            move |surface, delta| {
                surface
                    .mt(px(travel * (1. - delta)))
                    .opacity(delta)
            },
        )
        .into_any_element()
}

/// A row in a menu: fixed height, hover fill, concentric radius.
pub fn menu_row(selected: bool, cx: &App) -> Div {
    let theme = cx.editor_theme();
    let p = crate::theme::Palette::current(cx);
    let row = div()
        .h(theme.rems(2.))
        .px(theme.rems(0.5))
        .flex()
        .items_center()
        .gap(theme.rems(0.5))
        .rounded(px(crate::theme::RADIUS_PILL))
        .cursor_pointer()
        .text_size(theme.ui_text_size);
    if selected {
        row.bg(p.secondary_container)
            .text_color(p.on_secondary_container)
    } else {
        row.hover(move |this| this.bg(p.ink(0.05)))
    }
}

/// A toolbar button: 28px circular disc, ghost by default, distinct active pill disc.
pub fn toolbar_button(id: impl Into<gpui_kit::ElementId>, active: bool, cx: &App) -> gpui_kit::Stateful<Div> {
    let p = crate::theme::Palette::current(cx);
    let (active_bg, active_fg, active_ring) = if p.dark {
        (p.surface_overlay, p.accent, hsla(0., 0., 1., 0.14))
    } else {
        (p.bg, p.on_primary_container, p.on_primary_container.opacity(0.14))
    };
    let button = div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::theme::RADIUS_PILL))
        .cursor_pointer();
    if active {
        button
            .bg(active_bg)
            .text_color(active_fg)
            .border_1()
            .border_color(active_ring)
    } else {
        button
            .text_color(p.on_primary_container)
            .hover(move |this| this.bg(p.on_primary_container.opacity(0.10)))
    }
}
