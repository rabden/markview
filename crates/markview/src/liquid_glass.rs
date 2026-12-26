//! 1:1 port of `MasterKPG/rust-glass` Liquid Glass physics, optical material
//! mapping, floating TabBar, and Toggle switch for GPUI (`window.paint_liquid_glass`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::accesskit::{Role, Toggled};
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::assets::Icons;
use crate::theme::Palette;

// ---------------------------------------------------------------------------
// Math & color helpers (1:1 from rust-glass geometry.rs / color.rs / press.rs)
// ---------------------------------------------------------------------------

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[allow(dead_code)]
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Convert a GPUI `Hsla` color to linear RGBA `[r, g, b, a]` for the Liquid Glass shader.
#[inline]
pub fn hsla_to_linear(color: Hsla) -> [f32; 4] {
    let rgba = color.to_rgb();
    // rust-glass shades in perceptual sRGB space directly.
    [rgba.r, rgba.g, rgba.b, rgba.a]
}

#[inline]
pub fn mix_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let ra = a.to_rgb();
    let rb = b.to_rgb();
    Rgba {
        r: lerp(ra.r, rb.r, t),
        g: lerp(ra.g, rb.g, t),
        b: lerp(ra.b, rb.b, t),
        a: lerp(ra.a, rb.a, t),
    }
    .into()
}

/// Elastic rubber-band overscroll (`rust-glass/src/widgets/press.rs`).
#[inline]
pub fn rubber_band(distance: f32, limit: f32) -> f32 {
    let limit = limit.max(0.001);
    let a = distance.abs() * 0.55;
    distance.signum() * (1.0 - 1.0 / (a / limit + 1.0)) * limit
}

// ---------------------------------------------------------------------------
// Springs & thumb kinematics (1:1 from rust-glass animation.rs / widgets/thumb.rs)
// ---------------------------------------------------------------------------

/// Precision for positions and sizes in logical points (`rust-glass/src/animation.rs`).
pub const POINTS: f32 = 0.35;

/// Damped harmonic oscillator tuning in SwiftUI convention (`rust-glass/src/animation.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub response: f32,
    pub damping: f32,
}

impl Tuning {
    pub const fn new(response: f32, damping: f32) -> Self {
        Self { response, damping }
    }
    /// Fast and without overshoot. For color and opacity.
    #[allow(dead_code)]
    pub const SNAP: Tuning = Tuning::new(0.22, 1.0);
    /// Default for position and size.
    #[allow(dead_code)]
    pub const SMOOTH: Tuning = Tuning::new(0.38, 0.86);
    /// Lifts, presses and stretches.
    #[allow(dead_code)]
    pub const PRESS: Tuning = Tuning::new(0.36, 0.62);
    /// A clear wobble, for menus and drops.
    #[allow(dead_code)]
    pub const BOUNCY: Tuning = Tuning::new(0.48, 0.68);
}

/// Exact closed-form damped spring integrator (`rust-glass/src/animation.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    started: bool,
}

impl Spring {
    pub const PRECISION: f32 = 0.015;

    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            started: true,
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.velocity = 0.0;
        self.started = true;
    }

    pub fn at_rest(&self, target: f32) -> bool {
        (self.value - target).abs() < Self::PRECISION && self.velocity.abs() < Self::PRECISION
    }

    pub fn step(&mut self, target: f32, tuning: Tuning, dt: f32) -> bool {
        self.step_within(target, tuning, dt, Self::PRECISION)
    }

    pub fn step_within(&mut self, target: f32, tuning: Tuning, dt: f32, precision: f32) -> bool {
        if !self.started {
            *self = Spring::new(target);
            return false;
        }
        let w = std::f32::consts::TAU / tuning.response.max(0.01);
        let z = tuning.damping.clamp(0.05, 1.0);
        let x0 = self.value - target;
        let v0 = self.velocity;
        let (x, v, reach) = if z > 0.999 {
            let c = v0 + w * x0;
            let e = (-w * dt).exp();
            let (x, v) = ((x0 + c * dt) * e, (v0 - w * c * dt) * e);
            (x, v, x.abs() + (v + w * x).abs() / (std::f32::consts::E * w))
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            let (x, v) = (
                e * (x0 * c + b * s),
                e * (v0 * c - (z * w * b + wd * x0) * s),
            );
            (x, v, x.hypot((v + z * w * x) / wd))
        };
        self.value = target + x;
        self.velocity = v;
        if reach < precision {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

/// How a droplet gives way to acceleration (`rust-glass/src/widgets/thumb.rs`).
#[derive(Clone, Copy, Debug)]
pub struct ThumbFlex {
    pub chase: Tuning,
    pub amount: f32,
    pub at: f32,
    pub width: f32,
    pub settle: Tuning,
}

impl ThumbFlex {
    /// Switch/slider thumbs, fitted to `rust-glass` reference footage.
    pub const THUMB: ThumbFlex = ThumbFlex {
        chase: Tuning::new(0.628, 0.5),
        amount: 0.159,
        at: 2.4,
        width: 1.0,
        settle: Tuning::new(0.36, 0.76),
    };

    /// Tab bar blob, fitted to iOS 27 clips: stretches wide as it lands and settles without wobble.
    pub const BLOB: ThumbFlex = ThumbFlex {
        chase: Tuning::new(0.42, 0.90),
        amount: 0.16,
        at: 2.3,
        width: 1.0,
        settle: Tuning::new(0.20, 0.95),
    };

    /// Segmented control lens: crisp lift/morph snap on tap and fast settle on release.
    pub const SEGMENTED: ThumbFlex = ThumbFlex {
        chase: Tuning::new(0.628, 0.5),
        amount: 0.159,
        at: 2.4,
        width: 1.0,
        settle: Tuning::new(0.22, 0.88),
    };

    pub fn liquid(self, liquidity: f32) -> ThumbFlex {
        let l = liquidity.clamp(0.0, 1.0);
        let (amount, response, damping) = if l <= 0.5 {
            let t = l / 0.5;
            (
                self.amount * t,
                lerp(0.25, self.chase.response, t),
                lerp(1.0, self.chase.damping, t),
            )
        } else {
            let t = (l - 0.5) / 0.5;
            (
                self.amount * (1.0 + 0.6 * t),
                self.chase.response * (1.0 + 1.4 * t),
                self.chase.damping * (1.0 - 0.35 * t),
            )
        };
        ThumbFlex {
            chase: Tuning::new(response, damping),
            amount,
            ..self
        }
    }
}

/// Droplet state shared by the tab bar blob and switch thumb.
#[derive(Clone, Copy, Debug, Default)]
pub struct Thumb {
    pub pos: Spring,
    pub lift: Spring,
    chase: Spring,
}

#[derive(Clone, Copy, Debug)]
pub struct ThumbFrame {
    pub size: [f32; 2],
    pub base: [f32; 2],
    pub lift: f32,
    pub bend: f32,
    pub moving: bool,
}

impl Thumb {
    pub fn step(
        &mut self,
        target: f32,
        follow: Tuning,
        raised: bool,
        rest: [f32; 2],
        lifted: [f32; 2],
        dt: f32,
        reduce_motion: bool,
        liquidity: f32,
    ) -> ThumbFrame {
        let k = (rest[1] / 24.0).clamp(1.0, 3.0);
        let flex = ThumbFlex {
            at: ThumbFlex::THUMB.at * k,
            ..ThumbFlex::THUMB
        }
        .liquid(liquidity);
        self.step_flex(target, follow, raised, rest, lifted, flex, dt, reduce_motion)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_flex(
        &mut self,
        target: f32,
        follow: Tuning,
        raised: bool,
        rest: [f32; 2],
        lifted: [f32; 2],
        flex: ThumbFlex,
        dt: f32,
        reduce_motion: bool,
    ) -> ThumbFrame {
        if reduce_motion {
            self.pos = Spring::new(target);
            self.lift = Spring::new(if raised { 1.0 } else { 0.0 });
            self.chase = Spring::new(0.0);
            let lift = self.lift.value;
            let size = [lerp(rest[0], lifted[0], lift), lerp(rest[1], lifted[1], lift)];
            return ThumbFrame {
                size,
                base: size,
                lift,
                bend: 0.0,
                moving: false,
            };
        }
        let mut moving = self.pos.step_within(target, follow, dt, POINTS);
        let far = (self.pos.value - target).abs() > rest[0] * 0.18;
        let up = raised || (far && self.lift.value > 0.3);
        let t = if up { Tuning::new(0.27, 0.72) } else { flex.settle };
        moving |= self.lift.step(up as u32 as f32, t, dt);
        let lift = self.lift.value.max(0.0);
        let base = [lerp(rest[0], lifted[0], lift), lerp(rest[1], lifted[1], lift)];
        let stretch =
            base[0].max(base[1]) * flex.amount / (flex.at * 1000.0) * (0.2 + 0.8 * lift.min(1.0));
        let rate = std::f32::consts::TAU / flex.chase.response.max(0.01);
        let precision = POINTS / (stretch * rate).max(1e-6);
        moving |= self
            .chase
            .step_within(self.pos.velocity, flex.chase, dt, precision);
        let u = self.chase.velocity / 1000.0;
        let s = flex.amount * (u / flex.at).tanh();
        let w = 1.0 + s * (0.2 + 0.8 * lift.min(1.0));
        ThumbFrame {
            size: [base[0] * w.powf(flex.width), base[1] / w],
            base,
            lift,
            bend: (self.pos.velocity / 1800.0).clamp(-0.35, 0.35),
            moving,
        }
    }
}

/// Drag grab offset helper (`rust-glass/src/widgets/thumb.rs`).
#[derive(Clone, Copy, Debug, Default)]
struct Grab {
    off: f32,
    on: bool,
    press_origin_x: f32,
    moved: bool,
}

impl Grab {
    fn begin(&mut self, pointer_x: f32, ox: f32, current_pos: f32, limit: f32) {
        self.press_origin_x = pointer_x;
        self.moved = false;
        self.on = true;
        self.off = if (pointer_x - ox - current_pos).abs() < limit * 2.5 {
            pointer_x - ox - current_pos
        } else {
            0.0
        };
    }

    fn drag_to(&mut self, pointer_x: f32, ox: f32, lo: f32, hi: f32, limit: f32) -> f32 {
        if (pointer_x - self.press_origin_x).abs() > 4.0 {
            self.moved = true;
        }
        let x = pointer_x - ox - self.off;
        let clamped = x.clamp(lo, hi);
        clamped + rubber_band(x - clamped, limit)
    }

    fn end(&mut self) -> bool {
        let was_moved = self.moved;
        self.on = false;
        self.moved = false;
        was_moved
    }
}

// ---------------------------------------------------------------------------
// Material & Corner (1:1 from rust-glass material.rs + paint.rs)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    #[allow(dead_code)]
    Radius(f32),
    Capsule,
    Stretched {
        base: [f32; 2],
        power: f32,
    },
    #[allow(dead_code)]
    Circular(f32),
}

impl Corner {
    pub fn resolve(self, size: [f32; 2]) -> ([f32; 2], f32) {
        let half = size[0].min(size[1]) * 0.5;
        match self {
            Corner::Capsule => {
                let rx = (half * 1.16).min(size[0] * 0.5);
                let ry = (half * 1.16).min(size[1] * 0.5);
                let k = ((size[0].max(size[1]) / size[0].min(size[1]).max(0.1)) - 1.0)
                    .clamp(0.0, 0.3)
                    / 0.3;
                ([lerp(half, rx, k), lerp(half, ry, k)], lerp(2.0, 2.18, k))
            }
            Corner::Stretched { base, power } => {
                let (r, _) = Corner::Capsule.resolve(base);
                (
                    [
                        r[0] * size[0] / base[0].max(0.1),
                        r[1] * size[1] / base[1].max(0.1),
                    ],
                    power,
                )
            }
            Corner::Radius(r) => {
                let want = r * 1.35;
                let room = (half - r).max(0.0) / (want - r).max(0.01);
                let k = room.clamp(0.0, 1.0);
                let rr = lerp(r.min(half), want, k).max(0.01);
                ([rr, rr], lerp(2.0, 2.83, k))
            }
            Corner::Circular(r) => {
                let rr = r.min(half);
                ([rr, rr], 2.0)
            }
        }
    }
}

/// Exact optical parameters from `rust-glass/src/material.rs`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub refraction: f32,
    pub depth: f32,
    pub outer_refraction: f32,
    pub outer_depth: f32,
    pub pinch: f32,
    pub pinch_width: f32,
    pub sideways: f32,
    pub dispersion: f32,
    pub corner_dispersion: f32,
    pub blur: f32,
    pub magnify: f32,
    pub light_range: (f32, f32),
    pub dark_range: (f32, f32),
    pub saturation: f32,
    pub rim: f32,
    pub rim_width: f32,
    pub rim_base: f32,
    pub dark_edge: f32,
    pub light_spill: f32,
    pub inner_glow: f32,
    pub inner_shadow: f32,
    pub shadow: f32,
    pub shadow_radius: f32,
    pub shadow_y: f32,
    pub shadow_tint: f32,
    /// Linear RGBA tint (`None` for clear untinted glass).
    pub tint: Option<[f32; 4]>,
    pub tint_follow: f32,
    pub glass_tint_response: f32,
    pub liquidity: f32,
}

impl Material {
    /// Controls and bars (`Material::REGULAR`).
    pub const REGULAR: Material = Material {
        refraction: 17.0,
        depth: 13.0,
        outer_refraction: 3.0,
        outer_depth: 4.0,
        pinch: 0.0,
        pinch_width: 20.0,
        sideways: 0.0,
        dispersion: 0.10,
        corner_dispersion: 0.0,
        blur: 4.2,
        magnify: 1.0,
        light_range: (0.62, 1.0),
        dark_range: (0.06, 0.52),
        saturation: 1.45,
        rim: 0.198,
        rim_width: 0.85,
        rim_base: 0.0,
        dark_edge: 0.38,
        light_spill: 0.18,
        inner_glow: 0.099,
        inner_shadow: 0.0,
        shadow: 0.012,
        shadow_radius: 2.2,
        shadow_y: 7.0,
        shadow_tint: 0.0,
        tint: None,
        tint_follow: 1.0,
        glass_tint_response: 1.0,
        liquidity: 0.5,
    };

    /// Clear glass (`Material::CLEAR`).
    #[allow(dead_code)]
    pub const CLEAR: Material = Material {
        refraction: 24.0,
        depth: 18.0,
        outer_refraction: 4.0,
        outer_depth: 4.0,
        dispersion: 0.20,
        blur: 0.5,
        light_range: (0.10, 1.0),
        dark_range: (0.04, 0.92),
        saturation: 1.25,
        rim: 0.85,
        inner_glow: 0.12,
        inner_shadow: 0.07,
        ..Material::REGULAR
    };

    /// Refracting thumb lens (`Material::LENS`).
    pub const LENS: Material = Material {
        refraction: 20.0,
        depth: 9.4,
        outer_refraction: 6.0,
        outer_depth: 1.6,
        dispersion: 0.17,
        blur: 0.0,
        light_range: (0.15, 1.0),
        dark_range: (0.06, 1.0),
        saturation: 1.06,
        rim: 1.0,
        rim_width: 0.75,
        rim_base: 0.06,
        dark_edge: 0.92,
        light_spill: 0.0,
        inner_glow: 0.20,
        inner_shadow: 0.09,
        shadow: 0.17,
        shadow_radius: 9.0,
        shadow_y: 5.0,
        shadow_tint: 0.95,
        glass_tint_response: 0.0,
        ..Material::REGULAR
    };

    /// Lifted tab bar blob (`Material::BLOB`).
    pub const BLOB: Material = Material {
        refraction: 24.0,
        depth: 8.0,
        outer_refraction: 0.0,
        outer_depth: 2.0,
        pinch: 6.0,
        pinch_width: 26.0,
        dispersion: 1.2,
        corner_dispersion: 0.3,
        light_range: (0.0, 1.0),
        dark_range: (0.0, 1.0),
        magnify: 1.14,
        saturation: 1.05,
        rim: 0.55,
        rim_width: 0.6,
        rim_base: 0.12,
        dark_edge: 0.0,
        inner_glow: 0.05,
        inner_shadow: 0.0,
        shadow: 0.13,
        shadow_radius: 11.0,
        shadow_y: 5.0,
        shadow_tint: 0.2,
        ..Material::LENS
    };

    /// Label refraction pass inside the tab bar blob (`Material::BLOB_LABELS`).
    pub const BLOB_LABELS: Material = Material {
        refraction: 23.0,
        depth: 16.0,
        outer_refraction: 0.0,
        pinch: 0.0,
        sideways: 0.5,
        dispersion: 0.18,
        corner_dispersion: 0.0,
        magnify: 1.0,
        saturation: 1.0,
        inner_glow: 0.0,
        shadow: 0.0,
        ..Material::BLOB
    };

    pub fn scaled(mut self, k: f32) -> Material {
        self.refraction *= k;
        self.depth *= k;
        self.outer_refraction *= k;
        self.outer_depth *= k;
        self.pinch *= k;
        self.pinch_width *= k;
        self.rim_width *= k.max(1.0).sqrt();
        self.shadow_radius *= k;
        self.shadow_y *= k;
        self
    }

    pub fn lerp(&self, other: &Material, t: f32) -> Material {
        let o = other;
        let l = |a: f32, b: f32| lerp(a, b, t);
        let l2 = |a: (f32, f32), b: (f32, f32)| (l(a.0, b.0), l(a.1, b.1));
        Material {
            refraction: l(self.refraction, o.refraction),
            depth: l(self.depth, o.depth),
            outer_refraction: l(self.outer_refraction, o.outer_refraction),
            outer_depth: l(self.outer_depth, o.outer_depth),
            pinch: l(self.pinch, o.pinch),
            pinch_width: l(self.pinch_width, o.pinch_width),
            sideways: l(self.sideways, o.sideways),
            dispersion: l(self.dispersion, o.dispersion),
            corner_dispersion: l(self.corner_dispersion, o.corner_dispersion),
            blur: l(self.blur, o.blur),
            magnify: l(self.magnify, o.magnify),
            light_range: l2(self.light_range, o.light_range),
            dark_range: l2(self.dark_range, o.dark_range),
            saturation: l(self.saturation, o.saturation),
            rim: l(self.rim, o.rim),
            rim_width: l(self.rim_width, o.rim_width),
            rim_base: l(self.rim_base, o.rim_base),
            dark_edge: l(self.dark_edge, o.dark_edge),
            light_spill: l(self.light_spill, o.light_spill),
            inner_glow: l(self.inner_glow, o.inner_glow),
            inner_shadow: l(self.inner_shadow, o.inner_shadow),
            shadow: l(self.shadow, o.shadow),
            shadow_radius: l(self.shadow_radius, o.shadow_radius),
            shadow_y: l(self.shadow_y, o.shadow_y),
            shadow_tint: l(self.shadow_tint, o.shadow_tint),
            tint: match (self.tint, o.tint) {
                (None, None) => None,
                (Some(a), Some(b)) => Some([l(a[0], b[0]), l(a[1], b[1]), l(a[2], b[2]), l(a[3], b[3])]),
                (Some(a), None) => Some([a[0], a[1], a[2], a[3] * (1.0 - t)]),
                (None, Some(b)) => Some([b[0], b[1], b[2], b[3] * t]),
            },
            tint_follow: l(self.tint_follow, o.tint_follow),
            glass_tint_response: l(self.glass_tint_response, o.glass_tint_response),
            liquidity: l(self.liquidity, o.liquidity),
        }
    }
}

/// One shape inside a `LiquidGlass` draw call, in logical coordinates.
#[derive(Clone, Copy, Debug)]
pub struct GlassShapeSpec {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub corner: Corner,
    pub tint: Option<[f32; 4]>,
}

/// Convert a `rust-glass` `Material` + shape into GPUI `LiquidGlass` + padded logical bounds.
///
/// Mirrors `rust-glass/src/paint.rs` lines 540–633 in logical coordinates (`window.paint_liquid_glass`
/// applies `scale_factor()` and `content_mask()` automatically).
#[allow(clippy::too_many_arguments)]
pub fn material_to_liquid_glass(
    shapes_spec: &[GlassShapeSpec],
    material: Material,
    fuse: f32,
    presence: f32,
    darkness: f32,
    brightness: f32,
    light_bend: f32,
    glow: Option<([f32; 2], f32)>,
) -> (Bounds<Pixels>, LiquidGlass) {
    let presence = presence.clamp(0.0, 1.0);
    let d = darkness.clamp(0.0, 1.0);
    let m = material;

    let mut min_half = f32::MAX;
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;

    let mut shapes = Vec::with_capacity(shapes_spec.len());
    for sh in shapes_spec {
        let sx = sh.size[0].max(0.5);
        let sy = sh.size[1].max(0.5);
        let (rad, power) = sh.corner.resolve([sx, sy]);
        let half = [sx * 0.5, sy * 0.5];
        min_half = min_half.min(half[0].min(half[1]));
        min_x = min_x.min(sh.center[0] - half[0]);
        min_y = min_y.min(sh.center[1] - half[1]);
        max_x = max_x.max(sh.center[0] + half[0]);
        max_y = max_y.max(sh.center[1] + half[1]);
        let raw_tint = sh.tint.or(m.tint).unwrap_or([0.0, 0.0, 0.0, 0.0]);
        // Avoid dragging neighbouring fused shapes towards black when alpha is 0.
        let tint = if raw_tint[3] <= 0.0 {
            let fallback = m.tint.unwrap_or([1.0, 1.0, 1.0, 0.0]);
            [fallback[0], fallback[1], fallback[2], 0.0]
        } else {
            raw_tint
        };
        shapes.push(LiquidGlassShape {
            center: sh.center,
            half,
            radius: rad,
            power,
            tint_a: tint[3],
            tint,
        });
    }

    if shapes.is_empty() {
        return (Bounds::default(), LiquidGlass::default());
    }

    let max_depth = min_half * 0.98;
    let k = (max_depth / m.depth.max(0.1)).min(1.0);
    let depth = m.depth * k;
    let refraction = m.refraction * k.max(0.35) * presence;

    let lo = lerp(m.light_range.0, m.dark_range.0, d);
    let hi = lerp(m.light_range.1, m.dark_range.1, d);
    let grow = m.shadow_radius * 2.5 + m.shadow_y.abs() + 3.0 + fuse * 0.3;

    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    let cx = min_x + w * 0.5;
    let cy = min_y + h * 0.5;

    let (glow_pos, glow_strength) = glow.unwrap_or(([cx, cy], 0.0));
    let glow_radius = (w.max(h) * 0.5).clamp(22.0, 70.0);

    let padded_bounds = Bounds {
        origin: point(px(min_x - grow), px(min_y - grow)),
        size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
    };

    let glass = LiquidGlass {
        shapes,
        tint: [m.sideways, m.corner_dispersion, d, m.tint_follow],
        fuse,
        inner_amount: refraction,
        inner_height: depth,
        outer_amount: m.outer_refraction * k * presence,
        outer_height: m.outer_depth * k * presence,
        dispersion: m.dispersion,
        blur: m.blur * presence.sqrt(),
        magnify: lerp(1.0, m.magnify, presence),
        opacity: presence,
        face_lo: lo,
        face_hi: hi,
        saturation: m.saturation,
        light_bend,
        rim: (m.rim * lerp(1.0, 0.275 / 0.198, d)).min(1.0),
        rim_width: m.rim_width,
        dark_edge: (m.dark_edge * lerp(1.0, 0.46 / 0.38, d)).min(0.9),
        light_spill: m.light_spill * presence,
        inner_glow: m.inner_glow * lerp(1.0, 0.0825 / 0.099, d),
        inner_shadow: m.inner_shadow,
        brightness,
        rim_base: m.rim_base,
        pinch: m.pinch * k * presence,
        pinch_width: m.pinch_width * k,
        origin: [cx, cy],
        shadow: m.shadow.min(0.6) * presence,
        shadow_radius: m.shadow_radius,
        shadow_y: m.shadow_y,
        shadow_tint: m.shadow_tint,
        glow_pos,
        glow: glow_strength * presence,
        glow_radius,
        dark: d > 0.5,
        ..LiquidGlass::default()
    };

    (padded_bounds, glass)
}

// ---------------------------------------------------------------------------
// Custom GPUI Element calling `window.paint_liquid_glass(padded_bounds, glass)`
// ---------------------------------------------------------------------------

/// Custom element that paints a `LiquidGlass` surface in exact paint order,
/// refracting whatever GPUI painted underneath it.
pub struct LiquidGlassSurface {
    build: Box<dyn FnOnce(Bounds<Pixels>, &Window) -> (Bounds<Pixels>, LiquidGlass)>,
}

impl LiquidGlassSurface {
    pub fn new(
        build: impl FnOnce(Bounds<Pixels>, &Window) -> (Bounds<Pixels>, LiquidGlass) + 'static,
    ) -> Self {
        Self {
            build: Box::new(build),
        }
    }
}

impl IntoElement for LiquidGlassSurface {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiquidGlassSurface {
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
        // Swap out the FnOnce closure for a no-op? Better: paint runs once per Element instance.
        let build = std::mem::replace(
            &mut self.build,
            Box::new(|_, _| (Bounds::default(), LiquidGlass::default())),
        );
        let (padded_bounds, glass) = build(bounds, window);
        if !glass.shapes.is_empty() && glass.opacity > 0.001 {
            window.paint_liquid_glass(padded_bounds, glass);
        }
    }
}

// ---------------------------------------------------------------------------
// 1:1 `LiquidGlassTabBar` (rust-glass/src/widgets/tab_bar.rs)
// ---------------------------------------------------------------------------

/// One item in a `LiquidGlassTabBar`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct GlassTab {
    pub icon: Icons,
    pub label: &'static str,
}

/// Persistent spring & pointer state for a `LiquidGlassTabBar`.
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct LiquidGlassTabBarState {
    thumb: Thumb,
    press: Spring,
    glow: Spring,
    glow_at: [f32; 2],
    grab: Grab,
    dragged: Option<f32>,
    held: bool,
    last_selected: Option<usize>,
    last_frame: Option<Instant>,
    origin_x: f32,
    center_y: f32,
}

#[allow(dead_code)]
impl LiquidGlassTabBarState {
    fn dt(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_frame = Some(now);
        dt.clamp(1.0 / 240.0, 1.0 / 20.0)
    }

    pub fn is_animating(&self) -> bool {
        self.last_frame.is_some()
    }

    fn reset_clock(&mut self) {
        self.last_frame = None;
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
struct TabBarMetrics {
    pitch: f32,
    pill: [f32; 2],
    pad: f32,
    blob: [f32; 2],
    show_labels: bool,
    size: [f32; 2],
}

#[allow(dead_code)]
impl TabBarMetrics {
    fn for_count(n: usize, compact: bool, scale: f32) -> Self {
        let n = n.max(1);
        let k = scale;
        let (pitch, pill, pad, blob, show_labels) = if compact {
            (58.0 * k, [66.0 * k, 42.0 * k], 4.0 * k, [82.0 * k, 56.0 * k], false)
        } else {
            // Proportioned 1:1 to rust-glass TabBar (pitch 77, pill 86x54, pad 4, blob 112x77)
            // widened slightly so all 5 Settings labels ("Appearance", "Reading", etc.) breathe.
            (92.0 * k, [100.0 * k, 50.0 * k], 4.0 * k, [122.0 * k, 68.0 * k], true)
        };
        let width = pitch * (n - 1) as f32 + pill[0] + pad * 2.0;
        let height = pill[1] + pad * 2.0;
        Self {
            pitch,
            pill,
            pad,
            blob,
            show_labels,
            size: [width, height],
        }
    }

    fn at(&self, i: usize) -> f32 {
        self.pad + self.pill[0] * 0.5 + self.pitch * i as f32
    }

    fn nearest(&self, x: f32, n: usize) -> usize {
        (((x - self.at(0)) / self.pitch).round().max(0.0) as usize).min(n.saturating_sub(1))
    }
}

/// Render a 1:1 `rust-glass` floating Liquid Glass Tab Bar.
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub fn liquid_glass_tab_bar(
    id: impl Into<ElementId>,
    state_rc: Rc<RefCell<LiquidGlassTabBarState>>,
    tabs: &[GlassTab],
    selected: usize,
    compact: bool,
    nav_focus: &[FocusHandle],
    keyboard_nav: bool,
    key_context: &'static str,
    p: &Palette,
    window: &mut Window,
    cx: &App,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let n = tabs.len().max(1);
    let selected = selected.min(n - 1);
    let k = p.ui_scale();
    let m = TabBarMetrics::for_count(n, compact, k);
    let darkness = if p.dark { 1.0 } else { 0.0 };
    let accent = if darkness > 0.5 {
        mix_hsla(p.accent, gpui_kit::white(), 0.15)
    } else {
        p.accent
    };
    let on_select = Rc::new(on_select);

    let (drop_center_x, drop_size, drop_base, lift, bend, press, glow_val, glow_at, moving) = {
        let mut st = state_rc.borrow_mut();
        let dt = st.dt();

        if st.last_selected != Some(selected) {
            if st.last_selected.is_some() && st.thumb.lift.value < 0.3 {
                st.thumb.lift.value = 0.31;
            }
            st.last_selected = Some(selected);
        }

        let target = st.dragged.unwrap_or_else(|| m.at(selected));
        let follow = if st.dragged.is_some() && !st.held {
            Tuning::new(0.12, 0.94)
        } else if st.dragged.is_some() {
            Tuning::new(0.12, 0.94)
        } else {
            Tuning::new(0.30, 0.90)
        };
        let held = st.held;
        let flex = ThumbFlex::BLOB.liquid(Material::BLOB.liquidity);
        let f = st.thumb.step_flex(
            target,
            follow,
            held,
            m.pill,
            m.blob,
            flex,
            dt,
            p.reduce_motion,
        );

        let press_target = if held { 1.0 } else { 0.0 };
        let glow_target = if held { 1.0 } else { 0.0 };
        let (press_moving, glow_moving) = if p.reduce_motion {
            st.press.snap(press_target);
            st.glow.snap(glow_target);
            (false, false)
        } else {
            let press_moving = st.press.step(
                press_target,
                Tuning::new(0.30, 0.74),
                dt,
            );
            let glow_moving = st.glow.step(
                glow_target,
                if held {
                    Tuning::new(0.16, 1.0)
                } else {
                    Tuning::new(0.50, 1.0)
                },
                dt,
            );
            (press_moving, glow_moving)
        };

        let moving = f.moving || press_moving || glow_moving;
        if !moving {
            st.reset_clock();
        }
        (
            st.thumb.pos.value,
            f.size,
            f.base,
            f.lift.clamp(0.0, 1.0),
            f.bend,
            st.press.value.max(0.0),
            st.glow.value.clamp(0.0, 1.0),
            st.glow_at,
            moving,
        )
    };

    if moving {
        window.request_animation_frame();
    }

    let (sx, sy) = if p.reduce_motion {
        (1.0, 1.0)
    } else {
        (1.0 + 0.040 * press, 1.0 + 0.030 * press)
    };
    let bar_w = m.size[0] * sx;
    let bar_h = m.size[1] * sy;
    let to_x = |x: f32| m.size[0] * 0.5 + (x - m.size[0] * 0.5) * sx;
    let drop_x = to_x(drop_center_x);
    let drop_round = Corner::Stretched {
        base: drop_base,
        power: lerp(2.18, 2.3, lift),
    };

    // Subtle veil keeps labels readable while preserving pure clear refraction when lifted.
    let rest_pill_alpha = lerp(0.09, 0.50, darkness) * (1.0 - lift * 1.5).max(0.0);
    let rest_pill_color = gpui_kit::black().opacity(rest_pill_alpha);

    let bar_glass_layer = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        let cx = bx + bw * 0.5;
        let cy = by + bh * 0.5;
        let glow_pt = [cx + glow_at[0], cy + glow_at[1]];
        let glow = (glow_val > 0.002).then_some((glow_pt, glow_val * lerp(0.5, 0.2, darkness)));
        let shape = GlassShapeSpec {
            center: [cx, cy],
            size: [bar_w, bar_h],
            corner: Corner::Capsule,
            tint: None,
        };
        material_to_liquid_glass(
            &[shape],
            Material::REGULAR.scaled(k),
            12.0 * k,
            1.0,
            darkness,
            0.03 * press,
            0.0,
            glow,
        )
    });

    let lens_glass_layer = (lift > 0.005).then(|| {
        LiquidGlassSurface::new(move |bounds, _window| {
            let bx = f32::from(bounds.origin.x);
            let by = f32::from(bounds.origin.y);
            let bw = f32::from(bounds.size.width);
            let bh = f32::from(bounds.size.height);
            let cx = bx + bw * 0.5;
            let cy = by + bh * 0.5;
            let lx = bx + drop_x;
            let glow_pt = [cx + glow_at[0], cy + glow_at[1]];
            let glow =
                (glow_val > 0.002).then_some((glow_pt, glow_val * lerp(0.45, 0.12, darkness)));
            let shape = GlassShapeSpec {
                center: [lx, cy],
                size: drop_size,
                corner: drop_round,
                tint: None,
            };
            material_to_liquid_glass(
                &[shape],
                Material::BLOB.scaled(k),
                12.0 * k,
                lift,
                darkness,
                0.0,
                bend,
                glow,
            )
        })
    });

    let warp_glass_layer = (lift > 0.005).then(|| {
        LiquidGlassSurface::new(move |bounds, _window| {
            let bx = f32::from(bounds.origin.x);
            let by = f32::from(bounds.origin.y);
            let bh = f32::from(bounds.size.height);
            let cy = by + bh * 0.5;
            let lx = bx + drop_x;
            let shape = GlassShapeSpec {
                center: [lx, cy],
                size: drop_size,
                corner: drop_round,
                tint: None,
            };
            material_to_liquid_glass(
                &[shape],
                Material::BLOB_LABELS.scaled(k),
                12.0 * k,
                lift,
                darkness,
                0.0,
                bend,
                None,
            )
        })
    });

    let base_text = p.text_muted;
    let active_idx = m.nearest(drop_center_x, n);

    let tab_items = tabs.iter().enumerate().map(|(ix, tab)| {
        let is_selected = ix == selected;
        let is_under_lens = ix == active_idx;
        let dist = ((drop_center_x - m.at(ix)) / m.pitch).abs();
        let under = (1.0 - dist).clamp(0.0, 1.0);
        let fg = mix_hsla(base_text, accent, under);
        let handle = nav_focus.get(ix);
        let focused = handle.is_some_and(|h| h.is_focused(window));
        let cx_local = to_x(m.at(ix));

        div()
            .id(SharedString::from(format!("section-{}", tab.label)))
            .when_some(handle, |el, h| {
                let stop = h.clone().tab_index(0).tab_stop(is_selected);
                el.track_focus(&stop)
            })
            .key_context(key_context)
            .role(Role::Tab)
            .aria_selected(is_selected)
            .aria_label(tab.label)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .absolute()
            .left(px(cx_local - m.pill[0] * 0.5))
            .top(px((m.size[1] - m.pill[1]) * 0.5))
            .w(px(m.pill[0]))
            .h(px(m.pill[1]))
            .rounded_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(if m.show_labels { 2.0 * k } else { 0.0 }))
            .cursor_pointer()
            .text_color(fg)
            .when(focused && keyboard_nav, |el| {
                el.border_2().border_color(accent)
            })
            .child(
                Icon::new(tab.icon)
                    .size(px(if m.show_labels { 17.5 * k } else { 19.0 * k }))
                    .text_color(fg),
            )
            .when(m.show_labels, |el| {
                el.child(
                    div()
                        .text_size(p.ui_px(10.5))
                        .font_weight(if is_under_lens {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .line_height(p.ui_px(12.0))
                        .text_color(fg)
                        .child(tab.label),
                )
            })
    });

    // Track geometry in window coords for accurate drag math.
    let st_bounds = state_rc.clone();
    let measure = canvas(
        move |bounds, _, _| {
            let mut st = st_bounds.borrow_mut();
            st.origin_x = f32::from(bounds.origin.x);
            st.center_y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();

    let st_down = state_rc.clone();
    let st_move = state_rc.clone();
    let st_up = state_rc.clone();
    let st_up_out = state_rc.clone();
    let on_sel_up = on_select.clone();
    let on_sel_up_out = on_select;
    let _ = cx;

    div()
        .id(id)
        .role(Role::TabList)
        .aria_label("Settings sections")
        .relative()
        .flex_none()
        .w(px(m.size[0]))
        .h(px(m.size[1]))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _cx| {
            let mut st = st_down.borrow_mut();
            let px_x = f32::from(ev.position.x);
            let px_y = f32::from(ev.position.y);
            let origin_x = st.origin_x;
            let center_y = st.center_y;
            let pos_val = st.thumb.pos.value;
            let cx_win = origin_x + m.size[0] * 0.5;
            st.held = true;
            st.grab.begin(px_x, origin_x, pos_val, 10.0 * k);
            st.glow_at = [
                (px_x - cx_win).clamp(-m.size[0] * 0.5, m.size[0] * 0.5),
                (px_y - center_y).clamp(-m.size[1] * 0.5, m.size[1] * 0.5),
            ];
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, m.at(0), m.at(n - 1), 10.0 * k));
            window.refresh();
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, _cx| {
            let mut st = st_move.borrow_mut();
            if !st.held || !st.grab.on {
                return;
            }
            let px_x = f32::from(ev.position.x);
            let px_y = f32::from(ev.position.y);
            let origin_x = st.origin_x;
            let center_y = st.center_y;
            let cx_win = origin_x + m.size[0] * 0.5;
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, m.at(0), m.at(n - 1), 10.0 * k));
            st.glow_at = [
                (px_x - cx_win).clamp(-m.size[0] * 0.5, m.size[0] * 0.5),
                (px_y - center_y).clamp(-m.size[1] * 0.5, m.size[1] * 0.5),
            ];
            window.refresh();
        })
        .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            let target_ix = {
                let mut st = st_up.borrow_mut();
                if !st.held {
                    return;
                }
                st.held = false;
                let moved = st.grab.end();
                let pos_x = st.dragged.take().unwrap_or(st.thumb.pos.value);
                let px_local = f32::from(ev.position.x) - st.origin_x;
                let ix = if moved {
                    m.nearest(pos_x, n)
                } else {
                    m.nearest(px_local, n)
                };
                if st.thumb.lift.value < 0.3 {
                    st.thumb.lift.value = 0.31;
                }
                ix
            };
            window.refresh();
            on_sel_up(target_ix, window, cx);
        })
        .on_mouse_up_out(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            let target_ix = {
                let mut st = st_up_out.borrow_mut();
                if !st.held {
                    return;
                }
                st.held = false;
                let moved = st.grab.end();
                let pos_x = st.dragged.take().unwrap_or(st.thumb.pos.value);
                let px_local = f32::from(ev.position.x) - st.origin_x;
                let ix = if moved {
                    m.nearest(pos_x, n)
                } else {
                    m.nearest(px_local, n)
                };
                if st.thumb.lift.value < 0.3 {
                    st.thumb.lift.value = 0.31;
                }
                ix
            };
            window.refresh();
            on_sel_up_out(target_ix, window, cx);
        })
        .child(measure)
        // Layer 1: frosted regular glass bar track
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(bar_glass_layer),
        )
        // Subtle border ring for crisp separation on flat solid dialog backgrounds
        .child(
            div()
                .absolute()
                .left(px((m.size[0] - bar_w) * 0.5))
                .top(px((m.size[1] - bar_h) * 0.5))
                .w(px(bar_w))
                .h(px(bar_h))
                .rounded_full()
                .bg(if p.dark {
                    p.ink(0.06)
                } else {
                    gpui_kit::white().opacity(0.32)
                })
                .border_1()
                .border_color(if p.dark {
                    gpui_kit::white().opacity(0.14)
                } else {
                    gpui_kit::white().opacity(0.55)
                }),
        )
        // Layer 2: flat rest pill shade fading out as the optical lens lifts
        .when(rest_pill_alpha > 0.002, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(drop_x - drop_size[0] * 0.5))
                    .top(px((m.size[1] - drop_size[1]) * 0.5))
                    .w(px(drop_size[0]))
                    .h(px(drop_size[1]))
                    .rounded_full()
                    .bg(rest_pill_color),
            )
        })
        // Layer 3: tab icons & labels (painted underneath the refracting blob)
        .children(tab_items)
        // Layer 4: lifted clear refracting Liquid Glass blob lens
        .when_some(lens_glass_layer, |el, lens| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(lens),
            )
        })
        // Layer 5: subtle label refraction pass inside the blob
        .when_some(warp_glass_layer, |el, warp| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(warp),
            )
        })
        .into_any_element()
}

// ---------------------------------------------------------------------------
// 1:1 `LiquidGlassSwitch` (rust-glass/src/widgets/toggle.rs + thumb.rs)
// ---------------------------------------------------------------------------

/// Persistent spring & drag state for a `LiquidGlassSwitch`.
#[derive(Debug, Default)]
pub struct LiquidGlassSwitchState {
    thumb: Thumb,
    grab: Grab,
    dragged: Option<f32>,
    held: bool,
    last_on: Option<bool>,
    well: Spring,
    hang_until: Option<Instant>,
    last_frame: Option<Instant>,
    origin_x: f32,
}

impl LiquidGlassSwitchState {
    fn dt(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_frame = Some(now);
        dt.clamp(1.0 / 240.0, 1.0 / 20.0)
    }

    fn reset_clock(&mut self) {
        self.last_frame = None;
    }
}

/// Render a 1:1 `rust-glass` Liquid Glass Switch (`60x27` scaled by `scale`).
///
/// At rest the thumb is a crisp frosted/white pill; when pressed, dragged, or
/// toggling it lifts and morphs into a clear refracting Liquid Glass lens
/// (`Material::LENS`) with velocity-driven stretch and spring snap.
#[allow(clippy::too_many_arguments)]
pub fn liquid_glass_switch(
    id: impl Into<ElementId>,
    state_rc: Rc<RefCell<LiquidGlassSwitchState>>,
    on: bool,
    disabled: bool,
    accent: Hsla,
    label: &'static str,
    scale: f32,
    p: &Palette,
    window: &mut Window,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let k = scale;
    // Exact unzoid/liquid-glass Switch dimensions: 63x28 track, 37x24 rest thumb, 58x38.33 lifted lens.
    let track_size = [63.0 * k, 28.0 * k];
    let rest = [37.0 * k, 24.0 * k];
    let lifted = [58.0 * k, (115.0 / 3.0) * k];
    let pad = 2.0 * k;
    let x0 = pad + rest[0] * 0.5;
    let x1 = track_size[0] - pad - rest[0] * 0.5;
    let mid = (x0 + x1) * 0.5;
    let darkness = if p.dark { 1.0 } else { 0.0 };
    let _ = accent;

    let (pos_x, thumb_size, lift, bend, well_t, moving) = {
        let mut st = state_rc.borrow_mut();
        let dt = st.dt();
        let now = Instant::now();

        if st.last_on != Some(on) {
            if st.last_on.is_none() {
                st.well.snap(if on { 1.0 } else { 0.0 });
            } else {
                // 220ms minimum lift hang timer so quick clicks glide under a full glass lens.
                st.hang_until = Some(now + Duration::from_millis(220));
                if st.thumb.lift.value < 0.3 {
                    st.thumb.lift.value = 0.32;
                }
            }
            st.last_on = Some(on);
        }

        let home = if on { x1 } else { x0 };
        let moved = st.grab.moved;
        let target = st.dragged.filter(|_| moved).unwrap_or(home);
        // unzoid/liquid-glass travel spring: critically damped response 0.30 / zeta 1.0 (no overshoot).
        let follow = if st.dragged.is_some() && moved {
            Tuning::new(0.14, 0.92)
        } else {
            Tuning::new(0.30, 1.0)
        };
        let hanging = st.hang_until.is_some_and(|until| now < until);
        if !hanging {
            st.hang_until = None;
        }
        let lifted_now = (st.held || hanging) && !disabled;

        // Decoupled well-fade spring: ON response 0.28 / zeta 1.0, OFF response 0.24 / zeta 1.0.
        let preview_on = if st.held && moved {
            target > mid
        } else {
            on
        };
        let well_target = if preview_on { 1.0 } else { 0.0 };
        let well_tuning = if preview_on {
            Tuning::new(0.28, 1.0)
        } else {
            Tuning::new(0.24, 1.0)
        };
        if p.reduce_motion {
            st.well.snap(well_target);
        } else {
            st.well.step(well_target, well_tuning, dt);
        }
        let well_moving = !st.well.at_rest(well_target);

        let f = st.thumb.step(
            target,
            follow,
            lifted_now,
            rest,
            lifted,
            dt,
            p.reduce_motion,
            Material::LENS.liquidity,
        );
        let moving = f.moving || well_moving;
        if !moving {
            st.reset_clock();
        }
        (
            st.thumb.pos.value,
            f.size,
            f.lift.clamp(0.0, 1.0),
            f.bend,
            st.well.value.clamp(0.0, 1.0),
            moving,
        )
    };

    if moving {
        window.request_animation_frame();
    }

    // Exact unzoid/liquid-glass Switch colors: off #e9e9ea / #59595e, on #34c759 / #30d158.
    let off_color: Hsla = if p.dark {
        Rgba { r: 0x59 as f32 / 255.0, g: 0x59 as f32 / 255.0, b: 0x5e as f32 / 255.0, a: 1.0 }.into()
    } else {
        Rgba { r: 0xe9 as f32 / 255.0, g: 0xe9 as f32 / 255.0, b: 0xea as f32 / 255.0, a: 1.0 }.into()
    };
    let on_base: Hsla = if p.dark {
        Rgba { r: 0x30 as f32 / 255.0, g: 0xd1 as f32 / 255.0, b: 0x58 as f32 / 255.0, a: 1.0 }.into()
    } else {
        Rgba { r: 0x34 as f32 / 255.0, g: 0xc7 as f32 / 255.0, b: 0x59 as f32 / 255.0, a: 1.0 }.into()
    };
    let on_color = on_base.opacity(well_t);
    let knob_hsla = if p.dark {
        Rgba { r: 0.94, g: 0.95, b: 0.97, a: 1.0 }.into()
    } else {
        gpui_kit::white()
    };
    let knob_linear = hsla_to_linear(knob_hsla);

    // Exact rust-glass thumb_glass() material lerp: solid white knob at rest -> clear LENS when lifted.
    let lens_layer = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let cy = by + f32::from(bounds.size.height) * 0.5;
        let lens = Material::LENS.scaled(k);
        let mut rest_mat = lens;
        rest_mat.refraction = 0.0;
        rest_mat.outer_refraction = 0.0;
        rest_mat.dispersion = 0.0;
        rest_mat.blur = 9.0;
        rest_mat.inner_glow = 0.0;
        rest_mat.inner_shadow = 0.0;
        rest_mat.dark_edge = 0.0;
        rest_mat.rim = if darkness > 0.5 { 0.26 } else { 0.20 };
        rest_mat.rim_base = 0.0;
        rest_mat.rim_width = 0.85;
        rest_mat.inner_glow = if darkness > 0.5 { 0.04 } else { 0.05 };
        rest_mat.light_spill = 0.0;
        rest_mat.light_spill = 0.0;
        rest_mat.shadow = if darkness > 0.5 { 0.09 } else { 0.035 };
        rest_mat.shadow_radius = if darkness > 0.5 { 7.0 * k } else { 5.5 * k };
        rest_mat.shadow_y = if darkness > 0.5 { 2.0 * k } else { 1.0 * k };
        rest_mat.shadow_tint = 0.0;
        rest_mat.tint = Some(knob_linear);
        rest_mat.tint_follow = 0.0;

        let mut mat = rest_mat.lerp(&lens, lift);
        // Knob turns clear early in the lift while the lens keeps growing.
        let tint_alpha = (1.0 - lift * 1.35).max(0.0).powf(1.2);
        mat.tint = Some([
            knob_linear[0],
            knob_linear[1],
            knob_linear[2],
            knob_linear[3] * tint_alpha,
        ]);
        mat.tint_follow = 0.0;
        mat.blur = lerp(9.0, lens.blur, (lift * 1.1).min(1.0));

        let shape = GlassShapeSpec {
            center: [bx + pos_x, cy],
            size: thumb_size,
            corner: Corner::Capsule,
            tint: None,
        };
        material_to_liquid_glass(&[shape], mat, 12.0, 1.0, darkness, 0.0, bend, None)
    });

    let st_bounds = state_rc.clone();
    let measure = canvas(
        move |bounds, _, _| {
            st_bounds.borrow_mut().origin_x = f32::from(bounds.origin.x);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();

    let on_toggle = Rc::new(on_toggle);
    let st_down = state_rc.clone();
    let st_move = state_rc.clone();
    let st_up = state_rc.clone();
    let st_up_out = state_rc.clone();
    let on_toggle_up = on_toggle.clone();
    let on_toggle_out = on_toggle;

    // Fallback subtle white knob fill fading out identically to mat.tint so the knob
    // also looks razor-sharp even in software/non-refraction contexts.
    let knob_fill_alpha = (1.0 - lift * 1.35).max(0.0).powf(1.2);

    h_flex()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .relative()
        .flex_none()
        .w(px(track_size[0]))
        .h(px(track_size[1]))
        .items_center()
        .when(disabled, |el| el.opacity(0.45))
        .when(!disabled, |el| el.cursor_pointer())
        .when(!disabled, |el| {
            el.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _cx| {
                let mut st = st_down.borrow_mut();
                let px_x = f32::from(ev.position.x);
                let origin_x = st.origin_x;
                let pos_val = st.thumb.pos.value;
                st.held = true;
                st.grab.begin(px_x, origin_x, pos_val, 12.0 * k);
                st.dragged = Some(st.grab.drag_to(px_x, origin_x, x0, x1, 12.0 * k));
                window.refresh();
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, window, _cx| {
                let mut st = st_move.borrow_mut();
                if !st.held || !st.grab.on {
                    return;
                }
                let px_x = f32::from(ev.position.x);
                let origin_x = st.origin_x;
                st.dragged = Some(st.grab.drag_to(px_x, origin_x, x0, x1, 12.0 * k));
                window.refresh();
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                let next = {
                    let mut st = st_up.borrow_mut();
                    if !st.held {
                        return;
                    }
                    st.held = false;
                    let moved = st.grab.end();
                    let pos = st.dragged.take().unwrap_or(st.thumb.pos.value);
                    let next = if moved { pos > mid } else { !on };
                    if next != on && st.thumb.lift.value < 0.3 {
                        st.thumb.lift.value = 0.31;
                    }
                    next
                };
                window.refresh();
                on_toggle_up(next, window, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                let next = {
                    let mut st = st_up_out.borrow_mut();
                    if !st.held {
                        return;
                    }
                    st.held = false;
                    let moved = st.grab.end();
                    let pos = st.dragged.take().unwrap_or(st.thumb.pos.value);
                    let next = if moved { pos > mid } else { !on };
                    if next != on && st.thumb.lift.value < 0.3 {
                        st.thumb.lift.value = 0.31;
                    }
                    next
                };
                window.refresh();
                on_toggle_out(next, window, cx);
            })
        })
        .child(measure)
        // Recessed translucent OFF track + smooth ON accent fill cross-fade
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_full()
                .bg(off_color),
        )
        .when(well_t > 0.002, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded_full()
                    .bg(on_color),
            )
        })
        // Soft white knob fill fading away early in the lift so the track refracts cleanly
        .when(knob_fill_alpha > 0.02, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(pos_x - thumb_size[0] * 0.5))
                    .top(px((track_size[1] - thumb_size[1]) * 0.5))
                    .w(px(thumb_size[0]))
                    .h(px(thumb_size[1]))
                    .rounded_full()
                    .bg(knob_hsla.opacity(knob_fill_alpha)),
            )
        })
        // Refracting Liquid Glass lens thumb painted on top of the track
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(lens_layer),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// 1:1 `LiquidGlassSegmented` (rust-glass/src/widgets/segmented.rs)
// ---------------------------------------------------------------------------

/// Persistent spring & drag state for a `LiquidGlassSegmented` control.
#[derive(Debug, Default)]
pub struct LiquidGlassSegmentedState {
    thumb: Thumb,
    cell_w: Spring,
    grab: Grab,
    dragged: Option<f32>,
    held: bool,
    last_selected: Option<usize>,
    last_frame: Option<Instant>,
    origin_x: f32,
}

impl LiquidGlassSegmentedState {
    fn dt(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_frame = Some(now);
        dt.clamp(1.0 / 240.0, 1.0 / 20.0)
    }

    fn reset_clock(&mut self) {
        self.last_frame = None;
    }
}

/// Render a 1:1 `rust-glass` Liquid Glass Segmented control (`widgets/segmented.rs`).
///
/// The track is a subtle translucent capsule (`h = 34.0 * k`). At rest the
/// selected segment sits on a crisp frosted/white platter (`knob`) inside the
/// track; when tapped or dragged it lifts into a clear refracting Liquid Glass
/// lens (`Material::LENS` with `segmented.rs` overrides: `tint = None`,
/// `blur = 0.0`, `refraction * 0.72`, `depth * 0.55`, `dispersion * 0.06`,
/// `dark_edge * 0.10`, `inner_glow * 1.9`, `shadow * 0.48`, `saturation = 1.0`),
/// refracting the platter and labels right through the lens.
#[allow(clippy::too_many_arguments)]
pub fn liquid_glass_segmented(
    id: impl Into<ElementId>,
    state_rc: Rc<RefCell<LiquidGlassSegmentedState>>,
    aria_label: &'static str,
    labels: &[&'static str],
    selected: usize,
    scale: f32,
    choice_focus: &[FocusHandle],
    keyboard_nav: bool,
    key_context: &'static str,
    p: &Palette,
    window: &mut Window,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let k = scale;
    let h = 34.0 * k;
    let font = 12.8 * k;
    let n = labels.len().max(1);
    let selected = selected.min(n - 1);
    let darkness = if p.dark { 1.0 } else { 0.0 };

    // Equal-width cells matching rust-glass Segmented default (`natural.max() * n`),
    // sized comfortably so every label (e.g. "Extra wide") stays on a single line.
    let natural_max = labels
        .iter()
        .map(|l| (l.chars().count() as f32 * 7.6 + 34.0) * k)
        .fold(64.0 * k, f32::max);
    let cell_w_target = natural_max;
    let total_w = cell_w_target * n as f32;
    let cell_center = move |i: usize| (i as f32 + 0.5) * cell_w_target;
    let first = cell_center(0);
    let last = cell_center(n - 1);
    let nearest = move |x: f32| -> usize {
        (0..n)
            .min_by(|a, b| {
                let da = (cell_center(*a) - x).abs();
                let db = (cell_center(*b) - x).abs();
                da.total_cmp(&db)
            })
            .unwrap_or(0)
    };

    let ppp = window.scale_factor().max(1.0);
    let inset = (0.5 * k * ppp).round().max(1.0) / ppp;

    let (pos_x, thumb_size, lift, bend, moving) = {
        let mut st = state_rc.borrow_mut();
        let dt = st.dt();

        if st.last_selected != Some(selected) {
            if st.last_selected.is_some() && st.thumb.lift.value < 0.3 {
                // Tap: hop into the lens for the trip (`segmented.rs` line 157).
                st.thumb.lift.value = 0.31;
            }
            st.last_selected = Some(selected);
        }

        let target = st.dragged.unwrap_or_else(|| cell_center(selected));
        let hover_cell = nearest(target);
        let cw_moving = if p.reduce_motion {
            st.cell_w = Spring::new(cell_w_target);
            false
        } else {
            let _ = hover_cell;
            st.cell_w.step(cell_w_target, Tuning::new(0.25, 1.0), dt)
        };
        let cw = st.cell_w.value.max(1.0);

        let rest = [cw, h - 2.0 * inset];
        let lifted = [cw * 1.06 + 4.0 * k, h * 1.18];
        let held = st.held;
        let follow = if held && st.dragged.is_some() && st.grab.moved {
            Tuning::new(0.16, 0.85)
        } else {
            Tuning::new(0.24, 0.86)
        };
        let fk = (rest[1] / 24.0).clamp(1.0, 3.0);
        let flex = ThumbFlex {
            at: ThumbFlex::SEGMENTED.at * fk,
            ..ThumbFlex::SEGMENTED
        }
        .liquid(Material::LENS.liquidity);
        let f = st.thumb.step_flex(
            target,
            follow,
            held,
            rest,
            lifted,
            flex,
            dt,
            p.reduce_motion,
        );
        let moving = f.moving || cw_moving;
        if !moving {
            st.reset_clock();
        }
        (
            st.thumb.pos.value,
            f.size,
            f.lift.clamp(0.0, 1.0),
            f.bend,
            moving,
        )
    };

    if moving {
        window.request_animation_frame();
    }

    let knob_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white().opacity(0.11)
    } else {
        gpui_kit::white().opacity(0.86)
    };
    let track_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white().opacity(0.06)
    } else {
        gpui_kit::black().opacity(0.055)
    };
    let text_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white()
    } else {
        gpui_kit::black()
    };
    let quiet_hsla: Hsla = p.text_muted.opacity(0.78);
    // Resting glass tint fades out smoothly as the clear refracting lens lifts.
    let platter_alpha = (1.0 - lift * 1.4).max(0.0);

    let lens_layer = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let cy = by + f32::from(bounds.size.height) * 0.5;
        let lens = Material::LENS.scaled(k);
        let mut rest_mat = lens;
        rest_mat.refraction = 0.0;
        rest_mat.depth = 0.0;
        rest_mat.outer_refraction = 0.0;
        rest_mat.dispersion = 0.0;
        rest_mat.blur = 0.0;
        rest_mat.magnify = 1.0;
        rest_mat.inner_glow = 0.06;
        rest_mat.inner_shadow = 0.02;
        rest_mat.dark_edge = 0.0;
        rest_mat.rim = if darkness > 0.5 { 0.26 } else { 0.20 };
        rest_mat.rim_base = 0.0;
        rest_mat.rim_width = 0.85;
        rest_mat.inner_glow = if darkness > 0.5 { 0.04 } else { 0.05 };
        rest_mat.light_spill = 0.0;
        rest_mat.light_spill = 0.0;
        rest_mat.shadow = if darkness > 0.5 { 0.09 } else { 0.035 };
        rest_mat.shadow_radius = if darkness > 0.5 { 7.0 * k } else { 5.5 * k };
        rest_mat.shadow_y = if darkness > 0.5 { 2.0 * k } else { 1.0 * k };
        rest_mat.shadow_tint = 0.0;
        rest_mat.tint = None;
        rest_mat.tint_follow = 0.0;

        let mut lifted_mat = lens;
        lifted_mat.outer_refraction = 0.0;
        lifted_mat.dark_edge = 0.0;
        lifted_mat.dispersion = 0.02;
        lifted_mat.blur = 0.0;
        lifted_mat.magnify = 1.14;
        lifted_mat.refraction *= 0.70;
        lifted_mat.depth *= 0.56;
        lifted_mat.inner_glow *= 1.35;
        lifted_mat.shadow = if darkness > 0.5 { 0.16 } else { 0.055 };
        lifted_mat.shadow_radius = if darkness > 0.5 { 10.0 * k } else { 8.0 * k };
        lifted_mat.shadow_y = if darkness > 0.5 { 3.5 * k } else { 2.5 * k };
        lifted_mat.shadow_tint = 0.18;

        let mut mat = rest_mat.lerp(&lifted_mat, lift);
        mat.tint = None;
        mat.saturation = 1.08;
        mat.light_range.0 = 0.0;
        mat.dark_range.0 = 0.0;
        mat.tint_follow = 0.0;

        let shape = GlassShapeSpec {
            center: [bx + pos_x, cy],
            size: thumb_size,
            corner: Corner::Capsule,
            tint: None,
        };
        material_to_liquid_glass(&[shape], mat, 12.0, 1.0, darkness, 0.0, bend, None)
    });

    let st_bounds = state_rc.clone();
    let measure = canvas(
        move |bounds, _, _| {
            st_bounds.borrow_mut().origin_x = f32::from(bounds.origin.x);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();

    let on_select = Rc::new(on_select);
    let st_down = state_rc.clone();
    let st_move = state_rc.clone();
    let st_up = state_rc.clone();
    let st_up_out = state_rc.clone();
    let on_sel_up = on_select.clone();
    let on_sel_out = on_select;
    let accent = p.accent;

    let label_items = labels.iter().enumerate().map(|(ix, label)| {
        let is_selected = ix == selected;
        let cx_local = cell_center(ix);
        let dist = ((pos_x - cx_local) / cell_w_target.max(1.0)).abs();
        let under = (1.0 - dist).clamp(0.0, 1.0);
        let fg = mix_hsla(quiet_hsla, text_hsla, under);
        let handle = choice_focus.get(ix);
        let focused = handle.is_some_and(|h| h.is_focused(window));

        div()
            .id(SharedString::from(format!("{aria_label}-{ix}")))
            .when_some(handle, |el, h| {
                let stop = h.clone().tab_index(0).tab_stop(is_selected);
                el.track_focus(&stop)
            })
            .key_context(key_context)
            .role(Role::RadioButton)
            .aria_label(*label)
            .aria_toggled(if is_selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .relative()
            .w(px(cell_w_target))
            .h(px(h))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_size(px(font))
            .font_weight(if under > 0.5 {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .when(focused && keyboard_nav, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(-2.0))
                        .rounded_full()
                        .border_2()
                        .border_color(accent),
                )
            })
            .child(*label)
    });

    h_flex()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label(aria_label)
        .relative()
        .flex_none()
        .w(px(total_w))
        .h(px(h))
        .rounded_full()
        .bg(track_hsla)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _cx| {
            let mut st = st_down.borrow_mut();
            let px_x = f32::from(ev.position.x);
            let origin_x = st.origin_x;
            let pos_val = st.thumb.pos.value;
            st.held = true;
            st.grab.begin(px_x, origin_x, pos_val, 8.0 * k);
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, first, last, 8.0 * k));
            window.refresh();
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, _cx| {
            let mut st = st_move.borrow_mut();
            if !st.held || !st.grab.on {
                return;
            }
            let px_x = f32::from(ev.position.x);
            let origin_x = st.origin_x;
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, first, last, 8.0 * k));
            window.refresh();
        })
        .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            finish_segmented_press(&st_up, ev, selected, nearest, window, cx, &on_sel_up);
        })
        .on_mouse_up_out(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            finish_segmented_press(&st_up_out, ev, selected, nearest, window, cx, &on_sel_out);
        })
        .child(measure)
        // Layer 1: thumb platter painted below the labels (`segmented.rs` line 198).
        .child(
            div()
                .absolute()
                .left(px(pos_x - thumb_size[0] * 0.5))
                .top(px((h - thumb_size[1]) * 0.5))
                .w(px(thumb_size[0]))
                .h(px(thumb_size[1]))
                .rounded_full()
                .bg(knob_hsla.opacity(platter_alpha)),
        )
        // Layer 2: sharp labels rendered on top of the platter and refracted by the lens.
        .children(label_items)
        // Layer 3: clear refracting Liquid Glass lens painted on top (`segmented.rs` line 205).
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(lens_layer),
        )
        .into_any_element()
}

fn finish_segmented_press(
    state_rc: &Rc<RefCell<LiquidGlassSegmentedState>>,
    ev: &MouseUpEvent,
    selected: usize,
    nearest: impl Fn(f32) -> usize,
    window: &mut Window,
    cx: &mut App,
    on_select: &Rc<impl Fn(usize, &mut Window, &mut App) + 'static>,
) {
    let target_ix = {
        let mut st = state_rc.borrow_mut();
        if !st.held {
            return;
        }
        st.held = false;
        let moved = st.grab.end();
        let pos_x = st.dragged.take().unwrap_or(st.thumb.pos.value);
        let px_local = f32::from(ev.position.x) - st.origin_x;
        let ix = if moved {
            nearest(pos_x)
        } else {
            nearest(px_local)
        };
        if ix != selected && st.thumb.lift.value < 0.3 {
            st.thumb.lift.value = 0.31;
        }
        ix
    };
    window.refresh();
    on_select(target_ix, window, cx);
}

// ---------------------------------------------------------------------------
// Frosted Liquid Glass Menu / Popover Backdrop
// ---------------------------------------------------------------------------

/// Calm frosted Liquid Glass backdrop for menus, dropdowns, and popovers.
///
/// Renders behind menu content via `.absolute().inset_0()` inside a
/// `.relative().rounded(px(radius)).overflow_hidden()` container, with a
/// subtle translucent veil and crisp 1px hairline border modulated by
/// `presence` (`0.0..=1.0`).

/// Persistent press-spring + press-bloom state for `unzoid/liquid-glass` `GlassButton`.
#[derive(Debug, Default)]
pub struct LiquidGlassButtonState {
    held: bool,
    scale: Spring,
    light: Spring,
    last_frame: Option<Instant>,
}

impl LiquidGlassButtonState {
    fn dt(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_frame = Some(now);
        dt.clamp(1.0 / 240.0, 1.0 / 20.0)
    }

    pub fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    pub fn step(&mut self, reduce_motion: bool) -> (f32, f32, bool) {
        let dt = self.dt();
        let scale_target = if self.held { 1.18 } else { 1.0 };
        let light_target = if self.held { 1.0 } else { 0.0 };
        if self.scale.value == 0.0 {
            self.scale.snap(1.0);
        }
        if reduce_motion {
            self.scale.snap(scale_target);
            self.light.snap(light_target);
            self.last_frame = None;
            return (self.scale.value, self.light.value, false);
        }
        // unzoid/liquid-glass flexSize compact springs:
        // pressed: response 0.262, zeta 0.625; release: response 0.40, zeta 0.75.
        let s_tune = if self.held {
            Tuning::new(0.262, 0.625)
        } else {
            Tuning::new(0.40, 0.75)
        };
        let l_tune = if self.held {
            Tuning::new(0.10, 1.0)
        } else {
            Tuning::new(0.26, 1.0)
        };
        self.scale.step(scale_target, s_tune, dt);
        self.light.step(light_target, l_tune, dt);
        let moving = !self.scale.at_rest(scale_target) || !self.light.at_rest(light_target);
        if !moving {
            self.last_frame = None;
        }
        (self.scale.value.clamp(0.85, 1.35), self.light.value.clamp(0.0, 1.0), moving)
    }
}

/// Exact 1:1 `unzoid/liquid-glass` `GlassButton` (`Material::REGULAR`, capsule)
/// Liquid Glass backdrop with optional press growth scale & screen-like press bloom.
pub fn glass_button_backdrop_animated(dark: bool, scale: f32, press_light: f32) -> AnyElement {
    let darkness = if dark { 1.0 } else { 0.0 };
    let scale = scale.clamp(0.85, 1.35);
    let press_light = press_light.clamp(0.0, 1.0);

    let surface = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width).max(1.0) * scale;
        let h = f32::from(bounds.size.height).max(1.0) * scale;
        let cx = bx + f32::from(bounds.size.width) * 0.5;
        let cy = by + f32::from(bounds.size.height) * 0.5;
        let half = [w * 0.5, h * 0.5];
        let min_half = half[0].min(half[1]);
        let shorter = w.min(h);

        // Exact unzoid/liquid-glass bezel: min(20, shorter * 0.25) -> 8px on 32x32 circle (no bottom over-spread)
        let inner_height = (shorter * 0.25).min(20.0).max(2.0);
        let inner_amount = (inner_height * 1.15).min(18.0);
        let outer_amount = 0.0;
        let outer_height = 1.0;

        // Compact control shadow: tight, clean lift without smudging the bottom rim
        let panel_t = ((shorter - 64.0) / 96.0).clamp(0.0, 1.0);
        let shadow = if dark { lerp(0.07, 0.09, panel_t) } else { lerp(0.022, 0.032, panel_t) };
        let shadow_radius = if dark { lerp(4.0, 9.0, panel_t) } else { lerp(5.0, 9.0, panel_t) };
        let shadow_y = if dark { lerp(2.0, 4.5, panel_t) } else { lerp(1.0, 2.5, panel_t) };
        let grow = (shadow_radius * 2.5 + shadow_y.abs() + 6.0).max(16.0);

        let (face_lo, face_hi) = if dark { (0.08, 0.52) } else { (0.62, 1.0) };
        let rr = min_half.max(0.01);
        // Slightly brighter neutral glass tint for crisp separation on dark/light surfaces
        let btn_tint = if dark {
            [0.24, 0.24, 0.28, 0.46]
        } else {
            [0.97, 0.97, 0.99, 0.56]
        };

        let padded_bounds = Bounds {
            origin: point(px(cx - half[0] - grow), px(cy - half[1] - grow)),
            size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let glass = LiquidGlass {
            shapes: vec![LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [rr, rr],
                power: 2.0,
                tint_a: btn_tint[3],
                tint: btn_tint,
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount,
            inner_height,
            outer_amount,
            outer_height,
            dispersion: 0.0,
            blur: 8.0,
            magnify: 1.0 + (scale - 1.0).max(0.0) * 0.55,
            opacity: 1.0,
            face_lo,
            face_hi,
            saturation: if dark { 1.25 } else { 1.2 },
            light_bend: 0.0,
            rim: if dark { 0.24 } else { 0.19 },
            rim_width: 0.85,
            dark_edge: if dark { 0.36 } else { 0.11 },
            light_spill: 0.0,
            inner_glow: if dark { 0.042 } else { 0.055 },
            inner_shadow: 0.0,
            brightness: press_light * if dark { 0.18 } else { 0.30 },
            rim_base: 0.0,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow,
            shadow_radius,
            shadow_y,
            shadow_tint: 0.0,
            glow_pos: [cx, cy],
            glow: 0.0,
            glow_radius: (w.max(h) * 0.5).clamp(16.0, 48.0),
            dark,
            ..LiquidGlass::default()
        };

        (padded_bounds, glass)
    });

    div()
        .absolute()
        .inset_0()
        .child(surface)
        .into_any_element()
}

/// Crystal-clear optical press lens painted on top of a button's icon while pressed/lifted.
/// Returns `None` at rest/hover (`scale <= 1.003`) for zero GPU overhead.
pub fn glass_button_press_lens(dark: bool, scale: f32, press_light: f32) -> Option<AnyElement> {
    if scale <= 1.003 {
        return None;
    }
    let darkness = if dark { 1.0 } else { 0.0 };
    let scale = scale.clamp(0.85, 1.35);
    let press_light = press_light.clamp(0.0, 1.0);
    let press_t = ((scale - 1.0) / 0.18).clamp(0.0, 1.0);

    let surface = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width).max(1.0) * scale;
        let h = f32::from(bounds.size.height).max(1.0) * scale;
        let cx = bx + f32::from(bounds.size.width) * 0.5;
        let cy = by + f32::from(bounds.size.height) * 0.5;
        let half = [w * 0.5, h * 0.5];
        let min_half = half[0].min(half[1]);
        let shorter = w.min(h);

        let inner_height = (shorter * 0.22).min(14.0).max(2.0);
        let inner_amount = inner_height * 0.55 * press_t;
        let outer_amount = 0.0;
        let outer_height = 1.0;
        let grow = 8.0;
        let rr = min_half.max(0.01);

        let padded_bounds = Bounds {
            origin: point(px(cx - half[0] - grow), px(cy - half[1] - grow)),
            size: size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let glass = LiquidGlass {
            shapes: vec![LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [rr, rr],
                power: 2.0,
                tint_a: 0.0,
                tint: [0.0, 0.0, 0.0, 0.0],
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount,
            inner_height,
            outer_amount,
            outer_height,
            dispersion: 0.02 * press_t,
            blur: 0.0,
            magnify: 1.0 + (scale - 1.0).max(0.0) * 0.72,
            opacity: press_t,
            face_lo: 0.0,
            face_hi: 1.0,
            saturation: 1.05,
            light_bend: 0.0,
            rim: (if dark { 0.30 } else { 0.24 }) * press_t,
            rim_width: 0.85,
            dark_edge: 0.0,
            light_spill: 0.0,
            inner_glow: (if dark { 0.05 } else { 0.06 }) * press_t,
            inner_shadow: 0.0,
            brightness: press_light * press_t * if dark { 0.06 } else { 0.10 },
            rim_base: 0.0,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow: 0.0,
            shadow_radius: 0.0,
            shadow_y: 0.0,
            shadow_tint: 0.0,
            glow_pos: [cx, cy],
            glow: 0.0,
            glow_radius: (w.max(h) * 0.5).clamp(16.0, 48.0),
            dark,
            ..LiquidGlass::default()
        };

        (padded_bounds, glass)
    });

    Some(
        div()
            .absolute()
            .inset_0()
            .child(surface)
            .into_any_element(),
    )
}

pub fn glass_icon_button_backdrop(dark: bool) -> AnyElement {
    glass_button_backdrop_animated(dark, 1.0, 0.0)
}

/// Liquid Glass search / text input capsule: slight refraction, soft blur,
/// translucent tint wash, crisp iOS 27+ specular rim, and compact drop shadow.
pub fn glass_input_backdrop(radius: f32, dark: bool, focused: bool) -> AnyElement {
    let darkness = if dark { 1.0 } else { 0.0 };

    let surface = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width).max(1.0);
        let h = f32::from(bounds.size.height).max(1.0);
        let mat = Material {
            refraction: 10.0,
            depth: 10.0,
            outer_refraction: 1.5,
            outer_depth: 2.0,
            pinch: 0.0,
            pinch_width: 10.0,
            sideways: 0.0,
            dispersion: 0.0,
            corner_dispersion: 0.0,
            blur: 6.5,
            magnify: 1.015,
            light_range: (0.68, 1.0),
            dark_range: (0.06, 0.44),
            saturation: if dark { 1.15 } else { 1.12 },
            rim: if focused { 0.34 } else if dark { 0.22 } else { 0.32 },
            rim_width: 0.85,
            rim_base: if focused { 0.08 } else { 0.0 },
            dark_edge: if dark { 0.32 } else { 0.17 },
            light_spill: 0.06,
            inner_glow: if focused { 0.065 } else { 0.045 },
            inner_shadow: 0.0,
            shadow: if dark { 0.09 } else { 0.038 },
            shadow_radius: if dark { 9.0 } else { 6.0 },
            shadow_y: if dark { 2.5 } else { 1.5 },
            shadow_tint: 0.0,
            tint: Some(if dark {
                [0.16, 0.16, 0.19, if focused { 0.42 } else { 0.34 }]
            } else {
                [0.97, 0.975, 0.99, if focused { 0.56 } else { 0.46 }]
            }),
            tint_follow: 0.0,
            glass_tint_response: 1.0,
            liquidity: 0.35,
        };
        let shape = GlassShapeSpec {
            center: [bx + w * 0.5, by + h * 0.5],
            size: [w, h],
            corner: Corner::Radius(radius.min(w * 0.5).min(h * 0.5)),
            tint: None,
        };
        material_to_liquid_glass(&[shape], mat, 0.0, 1.0, darkness, if focused { 0.025 } else { 0.0 }, 0.0, None)
    });

    div()
        .absolute()
        .inset_0()
        .child(surface)
        .into_any_element()
}

/// Material 3 Expressive + Liquid Glass backdrop for Settings option cards:
/// subtle frosted refraction, soft drop shadow, crisp specular rim, and smooth
/// spring-interpolated accent wash as `selection` moves from 0.0 to 1.0.
pub fn glass_option_card_backdrop(
    radius: f32,
    dark: bool,
    selection: f32,
    accent: Hsla,
) -> AnyElement {
    let sel = selection.clamp(0.0, 1.0);
    let darkness = if dark { 1.0 } else { 0.0 };
    let accent_rgba: Rgba = accent.into();
    let tint = if dark {
        [
            lerp(0.17, 0.15 + accent_rgba.r * 0.20, sel),
            lerp(0.175, 0.15 + accent_rgba.g * 0.20, sel),
            lerp(0.21, 0.18 + accent_rgba.b * 0.20, sel),
            lerp(0.38, 0.54, sel),
        ]
    } else {
        [
            lerp(0.985, 0.90 + accent_rgba.r * 0.08, sel),
            lerp(0.988, 0.90 + accent_rgba.g * 0.08, sel),
            lerp(0.996, 0.93 + accent_rgba.b * 0.08, sel),
            lerp(0.66, 0.76, sel),
        ]
    };

    let surface = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width).max(1.0);
        let h = f32::from(bounds.size.height).max(1.0);
        let mat = Material {
            refraction: 10.0,
            depth: 10.0,
            outer_refraction: 1.5,
            outer_depth: 2.0,
            pinch: 0.0,
            pinch_width: 10.0,
            sideways: 0.0,
            dispersion: 0.0,
            corner_dispersion: 0.0,
            blur: 7.5,
            magnify: 1.01,
            light_range: (0.68, 1.0),
            dark_range: (0.06, 0.44),
            saturation: if dark { 1.18 } else { 1.12 },
            rim: if dark { lerp(0.19, 0.30, sel) } else { lerp(0.15, 0.22, sel) },
            rim_width: 0.85,
            rim_base: lerp(0.0, 0.06, sel),
            dark_edge: if dark { 0.30 } else { 0.07 },
            light_spill: 0.05,
            inner_glow: lerp(0.03, 0.055, sel),
            inner_shadow: 0.0,
            shadow: if dark {
                lerp(0.08, 0.13, sel)
            } else {
                lerp(0.015, 0.028, sel)
            },
            shadow_radius: if dark {
                lerp(9.0, 12.0, sel)
            } else {
                lerp(7.0, 10.0, sel)
            },
            shadow_y: if dark {
                lerp(2.0, 3.0, sel)
            } else {
                lerp(1.0, 2.0, sel)
            },
            shadow_tint: 0.0,
            tint: Some(tint),
            tint_follow: 0.0,
            glass_tint_response: 1.0,
            liquidity: 0.35,
        };
        let shape = GlassShapeSpec {
            center: [bx + w * 0.5, by + h * 0.5],
            size: [w, h],
            corner: Corner::Radius(radius.min(w * 0.5).min(h * 0.5)),
            tint: None,
        };
        material_to_liquid_glass(
            &[shape],
            mat,
            0.0,
            1.0,
            darkness,
            lerp(0.0, 0.02, sel),
            0.0,
            None,
        )
    });

    div()
        .absolute()
        .inset_0()
        .child(surface)
        .into_any_element()
}

pub fn glass_menu_backdrop(radius: f32, dark: bool, presence: f32) -> AnyElement {
    let presence = presence.clamp(0.0, 1.0);
    let darkness = if dark { 1.0 } else { 0.0 };

    let surface = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let w = f32::from(bounds.size.width).max(1.0);
        let h = f32::from(bounds.size.height).max(1.0);
        // Exact 1:1 unzoid/liquid-glass floating panel shadow + rim + frost tokens
        let mat = Material {
            refraction: 28.0,
            depth: 20.0,
            outer_refraction: 3.0,
            outer_depth: 4.0,
            pinch: 0.0,
            pinch_width: 20.0,
            sideways: 0.0,
            dispersion: 0.0,
            corner_dispersion: 0.0,
            blur: 12.0,
            magnify: 1.0,
            light_range: (0.64, 1.0),
            dark_range: (0.08, 0.48),
            saturation: if dark { 1.25 } else { 1.2 },
            rim: 0.22,
            rim_width: 0.85,
            rim_base: 0.0,
            dark_edge: if dark { 0.34 } else { 0.14 },
            light_spill: 0.10,
            inner_glow: 0.055,
            inner_shadow: 0.0,
            shadow: if dark { 0.13 } else { 0.042 },
            shadow_radius: 20.0,
            shadow_y: if dark { 6.0 } else { 4.5 },
            shadow_tint: 0.0,
            tint: Some(if dark {
                [0.14, 0.14, 0.17, 0.72]
            } else {
                [0.97, 0.97, 0.985, 0.76]
            }),
            tint_follow: 0.0,
            glass_tint_response: 1.0,
            liquidity: 0.5,
        };
        let shape = GlassShapeSpec {
            center: [bx + w * 0.5, by + h * 0.5],
            size: [w, h],
            corner: Corner::Radius(radius),
            tint: None,
        };
        material_to_liquid_glass(&[shape], mat, 0.0, presence, darkness, 0.0, 0.0, None)
    });

    div()
        .absolute()
        .inset_0()
        .child(surface)
        .into_any_element()
}

/// Compact Liquid Glass segmented control for topbar mode tabs (`Preview | Edit`).
///
/// Reuses `LiquidGlassSegmentedState` and the refined zero-rainbow, crisp-spring
/// segmented lens engine (`h = 28.0 * k`, `lifted.1 = h * 1.18`,
/// `ThumbFlex::SEGMENTED`, `follow = 0.16/0.85` drag / `0.24/0.86` tap).
/// Supports both labeled (`Preview | Edit`) and icon-only compact layouts.
#[allow(clippy::too_many_arguments)]
pub fn liquid_glass_mode_tabs(
    id: impl Into<ElementId>,
    state_rc: Rc<RefCell<LiquidGlassSegmentedState>>,
    items: &[(Icons, &'static str)],
    selected: usize,
    labeled: bool,
    scale: f32,
    p: &Palette,
    window: &Window,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let k = scale;
    let h = 28.0 * k;
    let font_sz = 12.2 * k;
    let icon_sz = 13.5 * k;
    let gap = 5.0 * k;
    let n = items.len().max(1);
    let selected = selected.min(n - 1);
    let darkness = if p.dark { 1.0 } else { 0.0 };

    let cell_w_target = if labeled {
        let font = Font {
            family: p.font_sans.clone(),
            weight: FontWeight::MEDIUM,
            ..Font::default()
        };
        let widest = items
            .iter()
            .map(|(_, label)| {
                let run = TextRun {
                    len: label.len(),
                    font: font.clone(),
                    color: p.text,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(SharedString::from(*label), px(font_sz), &[run], None)
                    .width
                    .as_f32()
            })
            .fold(0.0_f32, f32::max);
        (icon_sz + gap + widest + 24.0 * k).ceil().max(64.0 * k)
    } else {
        34.0 * k
    };
    let total_w = cell_w_target * n as f32;
    let cell_center = move |i: usize| (i as f32 + 0.5) * cell_w_target;
    let first = cell_center(0);
    let last = cell_center(n - 1);
    let nearest = move |x: f32| -> usize {
        (0..n)
            .min_by(|a, b| {
                let da = (cell_center(*a) - x).abs();
                let db = (cell_center(*b) - x).abs();
                da.total_cmp(&db)
            })
            .unwrap_or(0)
    };

    let ppp = window.scale_factor().max(1.0);
    let inset = (0.5 * k * ppp).round().max(1.0) / ppp;

    let (pos_x, thumb_size, lift, bend, moving) = {
        let mut st = state_rc.borrow_mut();
        let dt = st.dt();

        if st.last_selected != Some(selected) {
            if st.last_selected.is_some() && st.thumb.lift.value < 0.3 {
                st.thumb.lift.value = 0.31;
            }
            st.last_selected = Some(selected);
        }

        let target = st.dragged.unwrap_or_else(|| cell_center(selected));
        let prev_cw = st.cell_w.value;
        st.cell_w = Spring::new(cell_w_target);
        let cw_moving = false;
        if (prev_cw - cell_w_target).abs() > 0.5 && !st.held && st.dragged.is_none() {
            st.thumb.pos = Spring::new(cell_center(selected));
        }
        let cw = st.cell_w.value.max(1.0);

        let rest = [cw, h - 2.0 * inset];
        let lifted = [cw * 1.06 + 4.0 * k, h * 1.18];
        let held = st.held;
        let follow = if held && st.dragged.is_some() && st.grab.moved {
            Tuning::new(0.16, 0.85)
        } else {
            Tuning::new(0.24, 0.86)
        };
        let fk = (rest[1] / 24.0).clamp(1.0, 3.0);
        let flex = ThumbFlex {
            at: ThumbFlex::SEGMENTED.at * fk,
            ..ThumbFlex::SEGMENTED
        }
        .liquid(Material::LENS.liquidity);
        let f = st
            .thumb
            .step_flex(target, follow, held, rest, lifted, flex, dt, p.reduce_motion);
        let moving = f.moving || cw_moving;
        if !moving {
            st.reset_clock();
        }
        (
            st.thumb.pos.value,
            f.size,
            f.lift.clamp(0.0, 1.0),
            f.bend,
            moving,
        )
    };

    if moving {
        window.request_animation_frame();
    }

    let knob_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white().opacity(0.11)
    } else {
        gpui_kit::white().opacity(0.86)
    };
    let track_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white().opacity(0.06)
    } else {
        gpui_kit::black().opacity(0.055)
    };
    let text_hsla: Hsla = if darkness > 0.5 {
        gpui_kit::white()
    } else {
        gpui_kit::black()
    };
    let quiet_hsla: Hsla = p.text_muted.opacity(0.78);
    let platter_alpha = (1.0 - lift * 1.4).max(0.0);

    let lens_layer = LiquidGlassSurface::new(move |bounds, _window| {
        let bx = f32::from(bounds.origin.x);
        let by = f32::from(bounds.origin.y);
        let cy = by + f32::from(bounds.size.height) * 0.5;
        let lens = Material::LENS.scaled(k);
        let mut rest_mat = lens;
        rest_mat.refraction = 0.0;
        rest_mat.depth = 0.0;
        rest_mat.outer_refraction = 0.0;
        rest_mat.dispersion = 0.0;
        rest_mat.blur = 0.0;
        rest_mat.magnify = 1.0;
        rest_mat.inner_glow = 0.06;
        rest_mat.inner_shadow = 0.02;
        rest_mat.dark_edge = 0.0;
        rest_mat.rim = if darkness > 0.5 { 0.26 } else { 0.20 };
        rest_mat.rim_base = 0.0;
        rest_mat.rim_width = 0.85;
        rest_mat.inner_glow = if darkness > 0.5 { 0.04 } else { 0.05 };
        rest_mat.light_spill = 0.0;
        rest_mat.light_spill = 0.0;
        rest_mat.shadow = if darkness > 0.5 { 0.09 } else { 0.035 };
        rest_mat.shadow_radius = if darkness > 0.5 { 7.0 * k } else { 5.5 * k };
        rest_mat.shadow_y = if darkness > 0.5 { 2.0 * k } else { 1.0 * k };
        rest_mat.shadow_tint = 0.0;
        rest_mat.tint = None;
        rest_mat.tint_follow = 0.0;

        let mut lifted_mat = lens;
        lifted_mat.outer_refraction = 0.0;
        lifted_mat.dark_edge = 0.0;
        lifted_mat.dispersion = 0.02;
        lifted_mat.blur = 0.0;
        lifted_mat.magnify = 1.12;
        lifted_mat.refraction *= 0.70;
        lifted_mat.depth *= 0.56;
        lifted_mat.inner_glow *= 1.35;
        lifted_mat.shadow = if darkness > 0.5 { 0.16 } else { 0.055 };
        lifted_mat.shadow_radius = if darkness > 0.5 { 10.0 * k } else { 8.0 * k };
        lifted_mat.shadow_y = if darkness > 0.5 { 3.5 * k } else { 2.5 * k };
        lifted_mat.shadow_tint = 0.18;

        let mut mat = rest_mat.lerp(&lifted_mat, lift);
        mat.tint = None;
        mat.saturation = 1.08;
        mat.light_range.0 = 0.0;
        mat.dark_range.0 = 0.0;
        mat.tint_follow = 0.0;

        let shape = GlassShapeSpec {
            center: [bx + pos_x, cy],
            size: thumb_size,
            corner: Corner::Capsule,
            tint: None,
        };
        material_to_liquid_glass(&[shape], mat, 12.0, 1.0, darkness, 0.0, bend, None)
    });

    let st_bounds = state_rc.clone();
    let measure = canvas(
        move |bounds, _, _| {
            st_bounds.borrow_mut().origin_x = f32::from(bounds.origin.x);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();

    let on_select = Rc::new(on_select);
    let st_down = state_rc.clone();
    let st_move = state_rc.clone();
    let st_up = state_rc.clone();
    let st_up_out = state_rc.clone();
    let on_sel_up = on_select.clone();
    let on_sel_out = on_select;

    let tab_items = items.iter().enumerate().map(|(ix, (icon, label))| {
        let is_selected = ix == selected;
        let cx_local = cell_center(ix);
        let dist = ((pos_x - cx_local) / cell_w_target.max(1.0)).abs();
        let under = (1.0 - dist).clamp(0.0, 1.0);
        let fg = mix_hsla(quiet_hsla, text_hsla, under);

        div()
            .id(("mode-tab", ix))
            .role(Role::RadioButton)
            .aria_label(*label)
            .aria_toggled(if is_selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .relative()
            .w(px(cell_w_target))
            .h(px(h))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(gap))
            .rounded_full()
            .text_size(px(font_sz))
            .font_weight(if under > 0.5 {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .child(Icon::new(*icon).size(px(icon_sz)).text_color(fg))
            .when(labeled, |el| el.child(*label))
    });

    h_flex()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label("Mode")
        .relative()
        .flex_none()
        .w(px(total_w))
        .h(px(h))
        .rounded_full()
        .bg(track_hsla)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let mut st = st_down.borrow_mut();
            let px_x = f32::from(ev.position.x);
            let origin_x = st.origin_x;
            let pos_val = st.thumb.pos.value;
            st.held = true;
            st.grab.begin(px_x, origin_x, pos_val, 8.0 * k);
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, first, last, 8.0 * k));
            window.refresh();
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, _cx| {
            let mut st = st_move.borrow_mut();
            if !st.held || !st.grab.on {
                return;
            }
            let px_x = f32::from(ev.position.x);
            let origin_x = st.origin_x;
            st.dragged = Some(st.grab.drag_to(px_x, origin_x, first, last, 8.0 * k));
            window.refresh();
        })
        .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            finish_segmented_press(&st_up, ev, selected, nearest, window, cx, &on_sel_up);
        })
        .on_mouse_up_out(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            finish_segmented_press(&st_up_out, ev, selected, nearest, window, cx, &on_sel_out);
        })
        .child(measure)
        .child(
            div()
                .absolute()
                .left(px(pos_x - thumb_size[0] * 0.5))
                .top(px((h - thumb_size[1]) * 0.5))
                .w(px(thumb_size[0]))
                .h(px(thumb_size[1]))
                .rounded_full()
                .bg(knob_hsla.opacity(platter_alpha)),
        )
        .children(tab_items)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(lens_layer),
        )
        .into_any_element()
}
