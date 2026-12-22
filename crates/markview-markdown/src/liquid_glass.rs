//! Liquid Glass popover surface for `markview-markdown`'s floating menus,
//! popovers, selection toolbar, and right-click context menu.
//!
//! Calibrated from `unzoid/liquid-glass` `regular` floating menu optics and
//! `rust-glass` `Material::THICK`: frosted backdrop, gentle inner edge
//! refraction, zero outside-border dispersion, crisp rim highlight, and a
//! readable translucent veil over dense Markdown text.

use gpui_kit::*;

/// GPUI element that paints a GPU-rendered Liquid Glass backdrop behind a
/// floating popover, menu, or toolbar using `window.paint_liquid_glass`.
pub struct LiquidGlassPopoverSurface {
    radius: f32,
    dark: bool,
}

impl LiquidGlassPopoverSurface {
    pub fn new(radius: f32, dark: bool) -> Self {
        Self { radius, dark }
    }
}

impl IntoElement for LiquidGlassPopoverSurface {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiquidGlassPopoverSurface {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let w = bounds.size.width.as_f32().max(0.0);
        let h = bounds.size.height.as_f32().max(0.0);
        if w < 1.0 || h < 1.0 {
            return;
        }

        let x = bounds.origin.x.as_f32();
        let y = bounds.origin.y.as_f32();
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let half = [w * 0.5, h * 0.5];
        let min_dim = w.min(h);
        let r = self.radius.clamp(0.0, half[0].min(half[1]));

        let inner_height = 18.0_f32.min(0.25 * min_dim);
        let shadow_radius = 28.0_f32;
        let shadow_y = 10.0_f32;
        let grow = shadow_radius * 2.0 + shadow_y.abs() + 3.0;

        let (face_lo, face_hi) = if self.dark {
            (0.04, 0.34)
        } else {
            (0.58, 0.96)
        };
        let darkness = if self.dark { 1.0 } else { 0.0 };

        let padded_bounds = Bounds {
            origin: point(px(x - grow), px(y - grow)),
            size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let glass = LiquidGlass {
            shapes: vec![LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [r, r],
                power: 2.83,
                tint_a: 0.0,
                tint: [1.0, 1.0, 1.0, 0.0],
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount: 16.0,
            inner_height,
            outer_amount: 0.0,
            outer_height: 0.0,
            dispersion: 0.0,
            blur: 10.5,
            magnify: 1.0,
            opacity: 1.0,
            face_lo,
            face_hi,
            saturation: 1.35,
            light_bend: 0.0,
            rim: 0.62,
            rim_width: 0.9,
            dark_edge: 0.06,
            light_spill: 0.12,
            inner_glow: 0.08,
            inner_shadow: 0.04,
            brightness: 1.0,
            rim_base: 0.28,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow: 0.20,
            shadow_radius,
            shadow_y,
            shadow_tint: 0.10,
            glow_pos: [cx, cy],
            glow: 0.0,
            glow_radius: (w.max(h) * 0.5).clamp(22.0, 70.0),
            dark: self.dark,
            ..LiquidGlass::default()
        };

        window.paint_liquid_glass(padded_bounds, glass);
    }
}

/// Absolutely positioned Liquid Glass backdrop for floating popovers and menus.
///
/// Renders [`LiquidGlassPopoverSurface`] behind sibling content, topped with a
/// subtle translucent tint veil (`rgba(250, 250, 252, 0.55)` light /
/// `rgba(28, 28, 32, 0.47)` dark) and a crisp 1px hairline border
/// (`white @ 0.45` light / `white @ 0.14` dark) so text remains ultra-readable
/// over dense Markdown.
pub fn glass_popover_backdrop(radius: f32, dark: bool) -> AnyElement {
    let veil = if dark {
        rgba(0x1c1c2078)
    } else {
        rgba(0xfafafc8c)
    };
    let border = if dark {
        rgba(0xffffff24)
    } else {
        rgba(0xffffff73)
    };

    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .overflow_hidden()
        .child(LiquidGlassPopoverSurface::new(radius, dark))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .bg(veil)
                .border_1()
                .border_color(border),
        )
        .into_any_element()
}

/// Temporarily overrides `Theme::global_mut(cx).popover` to transparent while
/// laying out, prepainting, and painting a `PopupMenu`.
///
/// `PopupMenu::render()` unconditionally applies `.popover_style(cx)`, which
/// paints an opaque `.bg(cx.theme().popover)`. Scoped swapping here lets a
/// Liquid Glass backdrop show through cleanly without modifying `vendor/` or
/// affecting tooltips, command palette, notifications, or search popovers.
struct TransparentPopoverMenu {
    inner: AnyElement,
}

impl TransparentPopoverMenu {
    fn new(inner: AnyElement) -> Self {
        Self { inner }
    }
}

impl IntoElement for TransparentPopoverMenu {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TransparentPopoverMenu {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let prev = component::Theme::global_mut(cx).popover;
        component::Theme::global_mut(cx).popover = transparent_black();
        let layout_id = self.inner.request_layout(window, cx);
        component::Theme::global_mut(cx).popover = prev;
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let prev = component::Theme::global_mut(cx).popover;
        component::Theme::global_mut(cx).popover = transparent_black();
        self.inner.prepaint(window, cx);
        component::Theme::global_mut(cx).popover = prev;
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let prev = component::Theme::global_mut(cx).popover;
        component::Theme::global_mut(cx).popover = transparent_black();
        self.inner.paint(window, cx);
        component::Theme::global_mut(cx).popover = prev;
    }
}

/// Wraps a `PopupMenu` (or other `.popover_style(cx)` element) so its outer
/// background renders transparent over a [`glass_popover_backdrop`].
pub fn transparent_popup_menu(inner: AnyElement) -> AnyElement {
    TransparentPopoverMenu::new(inner).into_any_element()
}
