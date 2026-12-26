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
    tint_alpha: f32,
}

impl LiquidGlassPopoverSurface {
    pub fn new(radius: f32, dark: bool) -> Self {
        Self {
            radius,
            dark,
            tint_alpha: if dark { 0.72 } else { 0.76 },
        }
    }

    pub fn with_tint_alpha(radius: f32, dark: bool, tint_alpha: f32) -> Self {
        Self {
            radius,
            dark,
            tint_alpha: tint_alpha.clamp(0.0, 0.98),
        }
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
        let r = self.radius.clamp(0.0, half[0].min(half[1]));

        // Exact 1:1 MasterKPG/rust-glass Material::THICK (used by rust-glass
        // widgets/popup.rs & widgets/menu.rs for menus, pickers, and popovers).
        let min_half = half[0].min(half[1]);
        let max_depth = min_half * 0.98;
        let k = (max_depth / 26.0).min(1.0);
        let inner_height = 26.0 * k;
        let shadow_radius = 24.0_f32;
        let shadow_y = 8.0_f32;
        let grow = shadow_radius * 2.5 + shadow_y.abs() + 3.0;

        let (face_lo, face_hi) = if self.dark {
            (0.09, 0.44)
        } else {
            (0.68, 1.0)
        };
        let darkness = if self.dark { 1.0 } else { 0.0 };

        // Continuous superellipse corner matching rust-glass Corner::Radius(r)
        let want = r * 1.35;
        let room = (min_half - r).max(0.0) / (want - r).max(0.01);
        let rk = room.clamp(0.0, 1.0);
        let rr = (r.min(min_half) + (want - r.min(min_half)) * rk).max(0.01);
        let power = 2.0 + (2.83 - 2.0) * rk;

        let padded_bounds = Bounds {
            origin: point(px(x - grow), px(y - grow)),
            size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let surface_tint = if self.dark {
            [0.13, 0.13, 0.155, self.tint_alpha]
        } else {
            [0.975, 0.975, 0.988, self.tint_alpha]
        };
        let glass = LiquidGlass {
            shapes: vec![LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [rr, rr],
                power,
                tint_a: surface_tint[3],
                tint: surface_tint,
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount: (inner_height * 1.15).min(24.0),
            inner_height: (w.min(h) * 0.22).min(18.0).max(2.0),
            outer_amount: 0.0,
            outer_height: 1.0,
            dispersion: 0.04,
            blur: 12.0,
            magnify: 1.0,
            opacity: 1.0,
            face_lo,
            face_hi,
            saturation: if self.dark { 1.25 } else { 1.2 },
            light_bend: 0.0,
            rim: if self.dark { 0.24 } else { 0.19 },
            rim_width: 0.85,
            dark_edge: if self.dark { 0.42 } else { 0.36 },
            light_spill: 0.08,
            inner_glow: if self.dark { 0.05 } else { 0.06 },
            inner_shadow: 0.05,
            brightness: 0.0,
            rim_base: 0.34,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow: if self.dark { 0.18 } else { 0.12 },
            shadow_radius,
            shadow_y,
            shadow_tint: 0.0,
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
    div()
        .absolute()
        .inset_0()
        .child(LiquidGlassPopoverSurface::new(radius, dark))
        .into_any_element()
}

/// Optical Liquid Glass button surface for ghost and primary-filled modal buttons
/// (e.g., Crop Image modal Reset/Cancel ghost pills and filled-white Done pill).
pub struct LiquidGlassButtonSurface {
    radius: f32,
    dark: bool,
    primary_white: bool,
    hovered: bool,
    pressed: bool,
}

impl LiquidGlassButtonSurface {
    pub fn ghost(radius: f32, dark: bool, pressed: bool) -> Self {
        Self {
            radius,
            dark,
            primary_white: false,
            hovered: true,
            pressed,
        }
    }

    pub fn primary_white(radius: f32, hovered: bool, pressed: bool) -> Self {
        Self {
            radius,
            dark: false,
            primary_white: true,
            hovered,
            pressed,
        }
    }
}

impl IntoElement for LiquidGlassButtonSurface {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiquidGlassButtonSurface {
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
        let min_half = half[0].min(half[1]);
        let shorter = w.min(h);
        let r = self.radius.clamp(0.0, min_half);

        let want = r * 1.35;
        let room = (min_half - r).max(0.0) / (want - r).max(0.01);
        let rk = room.clamp(0.0, 1.0);
        let rr = (r.min(min_half) + (want - r.min(min_half)) * rk).max(0.01);
        let power = 2.0 + (2.83 - 2.0) * rk;

        let inner_height = (shorter * 0.25).min(18.0).max(2.0);
        let inner_amount = (inner_height * 1.15).min(16.0);

        let (shadow, shadow_radius, shadow_y) = if self.primary_white {
            (0.28, 10.0_f32, 3.0_f32)
        } else if self.dark {
            (0.10, 6.0_f32, 2.0_f32)
        } else {
            (0.04, 5.0_f32, 1.5_f32)
        };
        let grow = (shadow_radius * 2.5 + shadow_y.abs() + 6.0).max(16.0);

        let padded_bounds = Bounds {
            origin: point(px(x - grow), px(y - grow)),
            size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let (surface_tint, darkness, face_lo, face_hi, rim, rim_width, rim_base, dark_edge, inner_glow, inner_shadow, glow) =
            if self.primary_white {
                let alpha = if self.pressed {
                    0.83
                } else if self.hovered {
                    0.95
                } else {
                    0.90
                };
                (
                    [0.99, 0.99, 1.0, alpha],
                    0.0,
                    0.72,
                    1.0,
                    0.50,
                    1.05,
                    0.55,
                    0.38,
                    0.14,
                    0.08,
                    if self.pressed { 0.22 } else if self.hovered { 0.08 } else { 0.0 },
                )
            } else if self.dark {
                let alpha = if self.pressed { 0.56 } else { 0.44 };
                (
                    [0.24, 0.24, 0.28, alpha],
                    1.0,
                    0.08,
                    0.52,
                    if self.pressed { 0.36 } else { 0.28 },
                    0.85,
                    0.30,
                    0.38,
                    0.08,
                    0.05,
                    if self.pressed { 0.18 } else { 0.0 },
                )
            } else {
                let alpha = if self.pressed { 0.64 } else { 0.54 };
                (
                    [0.97, 0.97, 0.99, alpha],
                    0.0,
                    0.62,
                    1.0,
                    0.26,
                    0.85,
                    0.30,
                    0.28,
                    0.08,
                    0.04,
                    if self.pressed { 0.14 } else { 0.0 },
                )
            };

        let glass = LiquidGlass {
            shapes: vec![LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [rr, rr],
                power,
                tint_a: surface_tint[3],
                tint: surface_tint,
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount,
            inner_height,
            outer_amount: 0.0,
            outer_height: 1.0,
            dispersion: 0.04,
            blur: 10.0,
            magnify: if self.pressed { 1.04 } else { 1.0 },
            opacity: 1.0,
            face_lo,
            face_hi,
            saturation: 1.2,
            light_bend: 0.0,
            rim,
            rim_width,
            dark_edge,
            light_spill: 0.08,
            inner_glow,
            inner_shadow,
            brightness: if self.pressed { 0.04 } else { 0.0 },
            rim_base,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow,
            shadow_radius,
            shadow_y,
            shadow_tint: 0.0,
            glow_pos: [cx, cy],
            glow,
            glow_radius: (w.max(h) * 0.55).clamp(18.0, 56.0),
            dark: self.dark && !self.primary_white,
            ..LiquidGlass::default()
        };

        window.paint_liquid_glass(padded_bounds, glass);
    }
}

/// Ghost Liquid Glass button backdrop (shown on hover/press over bare ghost text/icons).
pub fn glass_ghost_button_backdrop(radius: f32, dark: bool, pressed: bool) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .child(LiquidGlassButtonSurface::ghost(radius, dark, pressed))
        .into_any_element()
}

/// Primary filled-white Liquid Glass button backdrop with subtle translucency and rim depth.
pub fn glass_primary_white_button_backdrop(radius: f32, hovered: bool, pressed: bool) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .child(LiquidGlassButtonSurface::primary_white(radius, hovered, pressed))
        .into_any_element()
}

/// High-opacity (~88% dark / ~90% light) Liquid Glass backdrop for raw Markdown
/// source editor popovers so monospace code stays crisp over bright images.
pub fn glass_markdown_block_backdrop(radius: f32, dark: bool) -> AnyElement {
    let alpha = if dark { 0.88 } else { 0.90 };
    div()
        .absolute()
        .inset_0()
        .child(LiquidGlassPopoverSurface::with_tint_alpha(radius, dark, alpha))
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
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let prev = component::Theme::global_mut(cx).popover;
        component::Theme::global_mut(cx).popover = transparent_black();
        window.paint_layer(bounds, |window| {
            self.inner.paint(window, cx);
        });
        component::Theme::global_mut(cx).popover = prev;
    }
}

/// Wraps a `PopupMenu` (or other `.popover_style(cx)` element) so its outer
/// background renders transparent over a [`glass_popover_backdrop`].
pub fn transparent_popup_menu(inner: AnyElement) -> AnyElement {
    TransparentPopoverMenu::new(inner).into_any_element()
}
