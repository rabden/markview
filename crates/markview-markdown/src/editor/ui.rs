//! Shared presentation helpers: icons, popover surfaces, toolbar buttons.

use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Div, ElementId,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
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
    let radius = crate::theme::RADIUS_CARD;
    div()
        .relative()
        .child(crate::liquid_glass::glass_popover_backdrop(radius, p.dark))
        .text_color(p.text)
        .rounded(px(radius))
        .p(cx.editor_theme().ui_rems(0.375))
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
    let selected_bg = if p.dark {
        gpui_kit::hsla(0.0, 0.0, 1.0, 0.11)
    } else {
        gpui_kit::hsla(0.0, 0.0, 0.0, 0.09)
    };
    let hover_bg = if p.dark {
        gpui_kit::hsla(0.0, 0.0, 1.0, 0.07)
    } else {
        gpui_kit::hsla(0.0, 0.0, 0.0, 0.06)
    };
    let row = div()
        .flex_none()
        .h(theme.ui_rems(2.))
        .px(theme.ui_rems(0.5))
        .flex()
        .items_center()
        .gap(theme.ui_rems(0.5))
        .rounded(px(crate::theme::RADIUS_PILL))
        .cursor_pointer()
        .text_size(theme.ui_text_size);
    if selected {
        row.bg(selected_bg).text_color(p.text)
    } else {
        row.hover(move |this| this.bg(hover_bg))
    }
}

/// A toolbar button: 28px rounded button, neutral ghost by default, tonal active fill.
pub fn toolbar_button(id: impl Into<gpui_kit::ElementId>, active: bool, cx: &App) -> gpui_kit::Stateful<Div> {
    let p = crate::theme::Palette::current(cx);
    let button = div()
        .id(id)
        .size(p.ui_px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(p.ui_px(7.0))
        .cursor_pointer();
    if active {
        button
            .bg(p.secondary_container)
            .text_color(p.on_secondary_container)
    } else {
        button
            .text_color(p.text)
            .hover(move |this| this.bg(p.element_hover))
    }
}
